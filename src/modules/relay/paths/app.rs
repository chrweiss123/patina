// SPDX-License-Identifier: GPL-3.0-or-later
//! Patina's paths in the running window: `relays.toml`, the window's remote end (while the
//! window runs, it holds the window lock, so the session service leaves remote access to it),
//! the pairing rendezvous for the devices part, and the "Relays" sections of the settings page.
//!
//! Nothing here reaches the network unless the user registered a relay or gave a direct
//! address: no relay is preset, and without one the timer does not even run.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::{Subscription, Task};
use patina_relay::codes::hex;
use zeroize::Zeroizing;

use super::access::{AccessStore, Credentials};
use super::client::{Connector, OuterLayer};
use super::links::{Mux, PathsLinks, Table};
use super::outgoing::Dialer;
use super::page::{self, Request, Toggle};
use super::policy::RemoteRules;
use super::relay::RelayConnector;
use super::relays::{self, DeviceRoute, Mode, Paths, Relay, RelayFingerprint};
use super::remote_end::{NotStarted, RemoteEnd, WindowLock};
use super::rendezvous::RelayRendezvous;
use super::shells::ShellService;
use crate::i18n::{count_text, fill, tr};
use crate::remote::devices::access::Registry;
use crate::remote::share::hub::Links;
use crate::{App, Message};

/// How often the window looks at its remote end.
const TICK: Duration = Duration::from_secs(2);
/// How long the window waits before it tries again to start a remote end that could not start.
const RETRY: Duration = Duration::from_secs(20);
/// How often the window that runs remote access looks whether the KEM key is due for renewal.
const KEM_CHECK: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Tick,
    /// A relay was redeemed (its access key is in the keyring): add it to the list.
    Added(Result<Relay, String>),
    /// The fingerprint of a relay added by hand.
    Probed(Result<(RelayFingerprint, OuterLayer), String>),
    Done(Result<String, String>),
    /// A relay management job finished (`remote::team`).
    Team(crate::remote::team::app::Msg),
    /// What a removed relay's management job left is deleted (its job token).
    TeamCleaned(u64),
    /// A relay is removed (its management data deleted: the token of that deletion).
    Removed(u64, Result<String, String>),
    /// The redeem for this fingerprint ended (its access key is stored, or not).
    Redeemed(RelayFingerprint, Result<Relay, String>),
}

pub(crate) struct State {
    pub(crate) paths: Paths,
    file: Option<PathBuf>,
    end: Option<RemoteEnd>,
    /// A remote end that is stopping (the next one starts once it is gone).
    stopping: Option<std::thread::JoinHandle<()>>,
    /// What the running remote end was started with (a change restarts it).
    started: Option<(Paths, RemoteRules)>,
    lock: Option<WindowLock>,
    /// The last try to take the window lock failed: another window runs remote access, so
    /// the devices are changed there (this window's page only shows them).
    other_window: bool,
    connector: Arc<dyn Connector>,
    pub(crate) store: Arc<dyn AccessStore>,
    /// Relay management of the registered relays.
    pub(crate) team: crate::remote::team::app::Manager,
    /// The relay added by hand and its code, while its fingerprint waits for the user.
    probing: Option<(Relay, Zeroizing<String>)>,
    /// The relays whose redeem runs (it stores their access key): such a relay is not
    /// removed meanwhile, so a removal never deletes a key stored after it started.
    pub(crate) adding: Vec<RelayFingerprint>,
    status: Option<(String, bool)>,
    next_try: Instant,
    /// The relays the pairing rendezvous was made for.
    rendezvous_for: Option<Vec<String>>,
    /// The device key was read from the keyring once (without asking), with the window lock.
    keys_read: bool,
    /// When this window last looked whether the KEM key is due for renewal.
    kem_checked: Option<Instant>,
    /// The connections of live sharing.
    pub(crate) table: Arc<Table>,
}

/// The relays in effect: the policy's first, then the user's, without the forbidden ones.
fn allowed(paths: &Paths, rules: &RemoteRules) -> Vec<Relay> {
    rules
        .effective(&paths.relays)
        .into_iter()
        .filter(|r| rules.check_relay(r).is_ok())
        .collect()
}

impl State {
    /// Redeems `code` at `relay` off the UI thread and stores its access key – unless a
    /// removal of that relay (same fingerprint) is still running: its deletion must never hit
    /// a key stored after it started, so the add waits for it to end.
    fn redeem(&mut self, relay: Relay, code: Zeroizing<String>) -> Task<Message> {
        if self.team.removing(&relay.fingerprint) {
            let why = tr("This relay is still being removed; try again in a moment.");
            return Task::done(Message::RemotePaths(Msg::Added(Err(why.to_owned()))));
        }
        let fingerprint = relay.fingerprint.clone();
        self.adding.push(fingerprint.clone());
        let (connector, store) = (Arc::clone(&self.connector), Arc::clone(&self.store));
        Task::perform(
            crate::updater::blocking(move || redeem(&*connector, &*store, relay, &code)),
            move |r| Message::RemotePaths(Msg::Redeemed(fingerprint, r.and_then(|inner| inner))),
        )
    }

    /// Reads `relays.toml` next to the config file (problems become notices).
    pub(crate) fn at(config_file: Option<&Path>, notices: &mut Vec<String>) -> State {
        let file = config_file.map(relays::path_beside);
        let paths = match file.as_deref().map(relays::load) {
            Some(Ok(Some(parsed))) => {
                if parsed.dropped > 0 {
                    notices.push(count_text(
                        parsed.dropped,
                        "relays.toml: 1 entry could not be read and is ignored.",
                        "relays.toml: {count} entries could not be read and are ignored.",
                    ));
                }
                if let Some(version) = parsed.newer {
                    notices.push(crate::formats::newer_notice(
                        crate::formats::Kind::Relays,
                        version,
                    ));
                }
                parsed.paths
            }
            // The config folder is unusable: loading the config file tells that already.
            Some(Err(e)) if e.kind() == std::io::ErrorKind::NotADirectory => Paths::default(),
            Some(Err(_)) => {
                notices.push(tr("relays.toml could not be read.").to_owned());
                Paths::default()
            }
            _ => Paths::default(),
        };
        State {
            paths,
            file,
            end: None,
            stopping: None,
            started: None,
            lock: None,
            other_window: false,
            connector: Arc::new(RelayConnector),
            store: super::access::session_store(),
            team: crate::remote::team::app::Manager::default(),
            probing: None,
            adding: Vec::new(),
            status: None,
            next_try: Instant::now(),
            rendezvous_for: None,
            keys_read: false,
            kem_checked: None,
            table: Arc::default(),
        }
    }

    /// Another window holds the window lock: the devices are changed there.
    pub(crate) fn elsewhere(&self) -> bool {
        self.lock.is_none() && self.other_window
    }

    /// Live sharing's transport on these paths.
    pub(crate) fn links(&self, registry: &Registry) -> Box<dyn Links> {
        Box::new(PathsLinks {
            table: Arc::clone(&self.table),
            registry: registry.clone(),
        })
    }

    /// Whether anything is set up that needs the timer (a relay or a direct path).
    fn configured(&self, rules: &RemoteRules) -> bool {
        !allowed(&self.paths, rules).is_empty()
            || (rules.check_direct().is_ok()
                && (self.paths.direct.enabled
                    || self.paths.devices.iter().any(|d| d.direct.is_some())))
    }

    /// Makes outgoing connections, while the remote end runs.
    pub(crate) fn dialer(&self) -> Option<Dialer> {
        self.end.as_ref().map(RemoteEnd::dialer)
    }

    fn save(&mut self) -> Result<(), String> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        relays::save(file, &self.paths)
            .map(|_| ())
            .map_err(|_| tr("relays.toml could not be saved.").to_owned())
    }

    /// A free name for a relay at `host`.
    fn free_name(&self, wanted: &str) -> String {
        let base: String = wanted
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .take(32)
            .collect();
        let base = if relays::name_ok(&base) {
            base
        } else {
            "relay".to_owned()
        };
        let taken = |n: &str| self.paths.relays.iter().any(|r| r.name == n);
        if !taken(&base) {
            return base;
        }
        (2..)
            .map(|i| format!("{base}-{i}"))
            .find(|n| !taken(n))
            .unwrap_or(base)
    }
}

pub(crate) fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::RemotePaths(Msg::Tick))
}

fn rules() -> RemoteRules {
    RemoteRules::current()
}

/// Redeems `code` at `relay` (pinned) and keeps the access key with the address key this
/// device has there already, else a fresh one. Kept, the address and its takeover guard stay
/// the same: a connection with the old access key that is still open is taken over at once.
pub(super) fn redeem(
    connector: &dyn Connector,
    store: &dyn AccessStore,
    relay: Relay,
    code: &str,
) -> Result<Relay, String> {
    let (key, _outer) = connector.redeem(&relay, code).map_err(|e| e.message())?;
    let credentials = match store.get(&relay.fingerprint, true) {
        Ok(Some(old)) => Credentials {
            access_key: key,
            address_key: old.address_key,
        },
        _ => Credentials::new(key),
    };
    store
        .set(&relay.fingerprint, &credentials)
        .map_err(|e| e.message())?;
    Ok(relay)
}

impl App {
    pub(crate) fn remote_paths_subscription(&self) -> Subscription<Message> {
        if self.relay_on()
            && (self.remote_paths.configured(&rules()) || self.remote_paths.end.is_some())
        {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }

    /// The module `relay` went off: the remote end of this window stops (every relay connection
    /// and every direct listener with it, never waited for on the UI thread), the connections of
    /// sharing are reset and the device key is read again only when the module comes back.
    pub(crate) fn remote_paths_halt(&mut self) {
        let state = &mut self.remote_paths;
        if let Some(end) = state.end.take() {
            state.table.set_dialer(None);
            state.stopping = end.halt();
        }
        state.table.reset();
        state.started = None;
        state.status = None;
        state.keys_read = false;
        state.rendezvous_for = None;
        self.remote_paths_refresh();
    }

    pub(crate) fn remote_paths_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            // Never starts anything while the module is off (the timer does not run then).
            Msg::Tick if !self.relay_on() => return Task::none(),
            Msg::Tick => return self.remote_paths_tick(),
            Msg::Team(done) => return self.remote_team_finished(done),
            Msg::TeamCleaned(token) => self.remote_team_cleaned(token),
            Msg::Removed(token, result) => {
                self.remote_team_cleaned(token);
                self.remote_paths_finished(result);
            }
            Msg::Redeemed(fingerprint, result) => {
                let adding = &mut self.remote_paths.adding;
                if let Some(i) = adding.iter().position(|f| *f == fingerprint) {
                    adding.remove(i);
                }
                return self.remote_paths_message(Msg::Added(result));
            }
            Msg::Added(Ok(relay)) => {
                let state = &mut self.remote_paths;
                let name = relay.name.clone();
                state.paths.relays.retain(|r| r.name != relay.name);
                // A relay the policy sets stays in the policy; only the key was needed.
                if !rules().is_preset(&relay.name) {
                    state.paths.relays.push(relay);
                }
                let result = state
                    .save()
                    .map(|()| fill(tr("The relay “{name}” was added."), &[("name", &name)]));
                self.remote_paths_finished(result);
            }
            Msg::Added(Err(why)) | Msg::Done(Err(why)) => self.remote_paths_finished(Err(why)),
            Msg::Done(Ok(text)) => self.remote_paths_finished(Ok(text)),
            Msg::Probed(result) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    let page = &mut dialog.remote_paths;
                    page.busy = false;
                    match result {
                        Ok((fingerprint, outer)) => {
                            if let Some((relay, _)) = &mut self.remote_paths.probing {
                                relay.fingerprint = fingerprint.clone();
                            }
                            page.probed = Some(page::Probed {
                                fingerprint: fingerprint.as_str().to_owned(),
                                outer: outer_text(&outer),
                                pq: outer.pq,
                            });
                        }
                        Err(why) => {
                            self.remote_paths.probing = None;
                            page.result = Some((why, true));
                        }
                    }
                }
            }
        }
        self.remote_paths_refresh();
        Task::none()
    }

    fn remote_paths_finished(&mut self, result: Result<String, String>) {
        let (text, error) = match result {
            Ok(text) => (text, false),
            Err(text) => (text, true),
        };
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.remote_paths.finished(text, error);
            dialog.remote_paths.probed = None;
            if !error {
                dialog.remote_paths.hand = page::Hand::default();
                dialog.remote_paths.hand_open = false;
            }
        }
        self.remote_paths.probing = None;
        // The next tick restarts the remote end with the new list.
        self.remote_paths.next_try = Instant::now();
    }

    /// Starts, restarts or stops the window's remote end, and keeps the pairing rendezvous.
    fn remote_paths_tick(&mut self) -> Task<Message> {
        let rules = rules();
        let registry = self.remote_devices.registry().clone();
        let state = &mut self.remote_paths;
        // The pairing meets on the allowed relays.
        let relays = allowed(&state.paths, &rules);
        let names: Vec<String> = relays.iter().map(|r| r.name.clone()).collect();
        if state.rendezvous_for.as_ref() != Some(&names) {
            let rendezvous: Option<Arc<dyn crate::remote::devices::pairing::Rendezvous>> =
                (!relays.is_empty()).then(|| {
                    Arc::new(RelayRendezvous {
                        relays: relays.clone(),
                        connector: Arc::clone(&state.connector),
                        store: Arc::clone(&state.store),
                    }) as Arc<_>
                });
            self.remote_devices.set_rendezvous(rendezvous);
            self.remote_paths.rendezvous_for = Some(names);
        }
        let state = &mut self.remote_paths;
        let set_up = state.configured(&rules) && registry.fingerprint().is_some();
        // Only the process that runs the remote end reads the device key: the window reads it
        // (once, without asking the keyring) after it took the window lock.
        if set_up
            && registry.identity().is_none()
            && !state.keys_read
            && state.end.is_none()
            && state.stopping.is_none()
            && Instant::now() >= state.next_try
        {
            if let Err(why) = take_lock(state) {
                state.next_try = Instant::now() + RETRY;
                state.status = Some((not_started_text(&why).to_owned(), true));
                self.remote_paths_refresh();
                return Task::none();
            }
            state.keys_read = true;
            return Task::perform(
                crate::updater::blocking(move || registry.unlock(false)),
                |_| Message::RemotePaths(Msg::Tick),
            );
        }
        let wanted = set_up && registry.identity().is_some();
        // Only the window that runs remote access renews the KEM key: the session service
        // never changes this device's keys.
        let renew = (state.end.is_some()
            && state.kem_checked.is_none_or(|at| at.elapsed() >= KEM_CHECK))
        .then(|| {
            state.kem_checked = Some(Instant::now());
            let registry = registry.clone();
            Task::perform(
                crate::updater::blocking(move || {
                    if let Err(why) = registry.renew_kem_key(crate::clock::now_secs()) {
                        log::warn!("remote access: {why}");
                    }
                }),
                |_| Message::RemotePaths(Msg::Tick),
            )
        });
        let current = Some((state.paths.clone(), rules.clone()));
        if state.end.is_some() && (!wanted || state.started != current) {
            if let Some(end) = state.end.take() {
                state.table.set_dialer(None);
                // Never waited for on the UI thread (a relay may still be connecting).
                state.stopping = end.halt();
                // Its sessions are gone: the sharing learns it.
                state.table.reset();
            }
            state.started = None;
            state.next_try = Instant::now();
        }
        if state.stopping.as_ref().is_some_and(|h| h.is_finished()) {
            state.stopping = None;
        }
        if wanted
            && state.end.is_none()
            && state.stopping.is_none()
            && Instant::now() >= state.next_try
        {
            state.next_try = Instant::now() + RETRY;
            state.status = Some(match start_window_end(state, &rules, registry) {
                Ok(()) => (
                    tr("Remote access is running in this window.").to_owned(),
                    false,
                ),
                Err(why) => (not_started_text(&why).to_owned(), true),
            });
        } else if !wanted {
            state.status = None;
        }
        self.remote_paths_refresh();
        renew.unwrap_or_else(Task::none)
    }

    /// The page shows the relays, the switches and the paths to the paired devices.
    pub(crate) fn remote_paths_refresh(&mut self) {
        let rules = rules();
        let registry = self.remote_devices.registry().clone();
        let state = &self.remote_paths;
        let Some(dialog) = &mut self.settings_dialog else {
            return;
        };
        let page = &mut dialog.remote_paths;
        let status = state
            .end
            .as_ref()
            .and_then(|e| e.dialer().running.pool.as_ref().map(|p| p.status()));
        let mut rows = Vec::new();
        for relay in rules.effective(&state.paths.relays) {
            let refused = rules
                .check_relay(&relay)
                .err()
                .map(|r| r.message().to_owned());
            let current = status.as_ref().and_then(|s| {
                s.iter()
                    .find(|(n, _)| *n == relay.name)
                    .map(|(_, st)| st.clone())
            });
            let (mut text, warn) = relay_state(current.as_ref());
            if let Some(super::pool::RelayState::Down { error, .. }) = &current {
                if super::relay::is_access_denied(error) && state.team.forwarding_off(&relay.name) {
                    text = crate::remote::team::view::forwarding_off_text();
                }
            }
            rows.push(page::RelayRow {
                address: format!("{}:{} ({})", relay.host, relay.port, mode_label(relay.mode)),
                fingerprint: relay.fingerprint.short().to_owned(),
                state: text,
                warn,
                preset: rules.is_preset(&relay.name),
                refused,
                name: relay.name,
            });
        }
        page.relays = rows;
        // Device rows: keep what the user is typing for devices that are still there.
        let devices: Vec<page::DeviceRow> = registry
            .list()
            .into_iter()
            .map(|d| {
                let key = hex(&d.fingerprint.0);
                let route = state.paths.route(&key);
                page.devices
                    .iter()
                    .find(|row| row.device == key)
                    .cloned()
                    .unwrap_or_else(|| page::DeviceRow {
                        name: d.name.clone(),
                        relays: route.map(|r| r.relays.join(", ")).unwrap_or_default(),
                        direct: route
                            .and_then(|r| r.direct)
                            .map(|a| a.to_string())
                            .unwrap_or_default(),
                        device: key,
                    })
            })
            .collect();
        page.devices = devices;
        page.reachable = state.paths.reachable;
        page.while_closed = state.paths.while_closed;
        page.direct = state.paths.direct.enabled;
        page.direct_locked = rules.check_direct().is_err();
        if page.listen.is_empty() {
            page.listen = state
                .paths
                .direct
                .listen
                .iter()
                .map(|a| a.to_string())
                .collect::<Vec<_>>()
                .join(", ");
        }
        page.off = !rules.enabled();
        page.only_preset = rules.only_preset();
        page.status = state.status.clone();
        self.remote_team_refresh();
    }

    /// A request of the "Relays" sections.
    pub(crate) fn remote_paths_request(&mut self, request: Request) -> Task<Message> {
        if let Request::Team(request) = request {
            return self.remote_team_request(request);
        }
        let rules = rules();
        let state = &mut self.remote_paths;
        let mut changed = false;
        let task = match request {
            Request::AddInvite(line) => {
                let Some(invite) = relays::parse_invite(&line) else {
                    return Task::done(Message::RemotePaths(Msg::Added(Err(tr(
                        "This is not an invitation line of patina-relay.",
                    )
                    .to_owned()))));
                };
                // A relay the policy sets keeps its name there.
                let name = rules
                    .preset()
                    .iter()
                    .find(|p| p.fingerprint == invite.fingerprint)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| state.free_name(&invite.host));
                let relay = Relay {
                    name,
                    host: invite.host,
                    port: invite.port,
                    mode: invite.mode,
                    path: invite.path,
                    fingerprint: invite.fingerprint,
                };
                if let Err(refusal) = rules.check_relay(&relay) {
                    return Task::done(Message::RemotePaths(Msg::Added(Err(refusal
                        .message()
                        .to_owned()))));
                }
                let code = invite.code;
                state.redeem(relay, code)
            }
            Request::Probe(hand) => {
                let port = hand.port.parse::<u16>().ok().filter(|p| *p != 0);
                let relay = Relay {
                    name: hand.name.trim().to_owned(),
                    host: hand.host.clone(),
                    port: port.unwrap_or(0),
                    mode: hand.mode,
                    path: if hand.mode == Mode::Tls {
                        "/".into()
                    } else {
                        hand.path.clone()
                    },
                    fingerprint: RelayFingerprint::parse(&"0".repeat(64)).expect("64 hex digits"),
                };
                let code = Zeroizing::new(hand.code.trim().to_owned());
                let problem = if !relay.valid() {
                    Some(tr("Name, host, port or path are not usable."))
                } else if state.paths.relay(&relay.name).is_some() {
                    Some(tr("A relay with this name exists already."))
                } else if code.is_empty() {
                    Some(tr("The one-time code is missing."))
                } else {
                    None
                };
                if let Some(problem) = problem {
                    return Task::done(Message::RemotePaths(Msg::Probed(Err(problem.to_owned()))));
                }
                if let Err(refusal) = rules.check_probe(&relay) {
                    let why = refusal.message().to_owned();
                    return Task::done(Message::RemotePaths(Msg::Probed(Err(why))));
                }
                state.probing = Some((relay.clone(), code));
                let connector = Arc::clone(&state.connector);
                Task::perform(
                    crate::updater::blocking(move || {
                        connector.probe(&relay).map_err(|e| e.message())
                    }),
                    |r| Message::RemotePaths(Msg::Probed(r.and_then(|inner| inner))),
                )
            }
            Request::Pin => {
                let Some((relay, code)) = state.probing.take() else {
                    return Task::none();
                };
                if let Err(refusal) = rules.check_relay(&relay) {
                    return Task::done(Message::RemotePaths(Msg::Added(Err(refusal
                        .message()
                        .to_owned()))));
                }
                state.redeem(relay, code)
            }
            Request::CancelProbe => {
                state.probing = None;
                Task::none()
            }
            Request::Remove(name) => {
                let Some(relay) = state.paths.relay(&name).cloned() else {
                    return Task::none();
                };
                // Its redeem would store a key that this removal then deletes, or the other way
                // round: one after the other.
                if state.adding.contains(&relay.fingerprint) {
                    let why = tr("This relay is being added right now; try again in a moment.");
                    return Task::done(Message::RemotePaths(Msg::Done(Err(why.to_owned()))));
                }
                state.paths.remove_relay(&name);
                changed = true;
                let (cleanup, token) = state.team.forget(&relay);
                self.library.relay.forget(&name);
                let store = Arc::clone(&state.store);
                Task::perform(
                    crate::updater::blocking(move || {
                        // The relay's management data goes with it (pins, storage key, cache).
                        cleanup();
                        store
                            .delete(&relay.fingerprint)
                            .map(|()| {
                                fill(tr("The relay “{name}” was removed."), &[("name", &name)])
                            })
                            .map_err(|e| e.message())
                    }),
                    // Also when the task died: the relay must not stay held.
                    move |r| Message::RemotePaths(Msg::Removed(token, r.and_then(|inner| inner))),
                )
            }
            Request::Up(name) => {
                if let Some(i) = state.paths.relays.iter().position(|r| r.name == name) {
                    if i > 0 {
                        state.paths.relays.swap(i - 1, i);
                        changed = true;
                    }
                }
                Task::none()
            }
            Request::Set(toggle, on) => {
                match toggle {
                    Toggle::Reachable => state.paths.reachable = on,
                    Toggle::WhileClosed => state.paths.while_closed = on,
                    Toggle::Direct => state.paths.direct.enabled = on,
                }
                changed = true;
                Task::none()
            }
            Request::Listen(list) => {
                if let Some(bad) = list.iter().find(|a| !relays::listen_ok(a)) {
                    return Task::done(Message::RemotePaths(Msg::Done(Err(fill(
                        tr("{address} cannot be listened on: never all interfaces, and a port is needed."),
                        &[("address", &bad.to_string())],
                    )))));
                }
                // More would be dropped as a whole when relays.toml is read again.
                if list.len() > relays::MAX_LISTEN {
                    return Task::done(Message::RemotePaths(Msg::Done(Err(fill(
                        tr("At most {count} listen addresses."),
                        &[("count", &relays::MAX_LISTEN.to_string())],
                    )))));
                }
                state.paths.direct.listen = list;
                changed = true;
                Task::none()
            }
            Request::Route {
                device,
                relays,
                direct,
            } => {
                state.paths.devices.retain(|d| d.device != device);
                if !relays.is_empty() || direct.is_some() {
                    state.paths.devices.push(DeviceRoute {
                        device,
                        relays,
                        direct,
                    });
                }
                changed = true;
                Task::none()
            }
            Request::Team(_) => Task::none(),
        };
        if changed {
            if let Err(why) = state.save() {
                return Task::done(Message::RemotePaths(Msg::Done(Err(why))));
            }
            state.next_try = Instant::now();
        }
        self.remote_paths_refresh();
        task
    }
}

/// Takes the window lock (kept while the window runs).
fn take_lock(state: &mut State) -> Result<(), NotStarted> {
    if state.lock.is_none() {
        let dir = crate::instance::socket_dir(std::env::var_os("XDG_RUNTIME_DIR"))
            .map_err(|_| NotStarted::NoPath)?;
        // The session service only looks at the lock for a moment.
        state.lock = WindowLock::take(&dir, Duration::from_millis(200));
        state.other_window = state.lock.is_none();
        if state.other_window {
            return Err(NotStarted::OtherWindow);
        }
    }
    Ok(())
}

/// Starts the window's remote end (taking the window lock first).
fn start_window_end(
    state: &mut State,
    rules: &RemoteRules,
    registry: crate::remote::devices::access::Registry,
) -> Result<(), NotStarted> {
    take_lock(state)?;
    let socket =
        crate::persist_client::socket_path().unwrap_or_else(|| PathBuf::from("/nonexistent"));
    let end = RemoteEnd::start(
        &state.paths,
        rules,
        registry,
        Box::new(Mux::new(
            ShellService::new(socket),
            Arc::clone(&state.table),
        )),
        true,
        Arc::clone(&state.connector),
        Arc::clone(&state.store),
    )?;
    for (addr, why) in &end.direct_failed {
        log::warn!("direct path: cannot listen on {addr}: {why}");
    }
    state.table.set_dialer(Some(end.dialer()));
    state.end = Some(end);
    state.started = Some((state.paths.clone(), rules.clone()));
    Ok(())
}

fn not_started_text(why: &NotStarted) -> &'static str {
    match why {
        NotStarted::Policy => tr("The system policy switched remote access off."),
        NotStarted::NoIdentity => {
            tr("This device has no remote access keys yet, or the keyring is locked.")
        }
        NotStarted::NoPath => tr("No relay and no direct path to use."),
        NotStarted::OtherWindow => tr("Another Patina window runs remote access."),
    }
}

fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Tls => tr("TLS"),
        Mode::Wss => tr("WebSocket"),
        Mode::Proxy => tr("Behind a reverse proxy"),
    }
}

/// The outer layer for the user: the key exchange and whether it is post-quantum.
fn outer_text(outer: &OuterLayer) -> String {
    let group = outer.group.clone().unwrap_or_else(|| "?".into());
    if outer.pq {
        fill(
            tr("Post-quantum connection ({group})"),
            &[("group", &group)],
        )
    } else {
        fill(
            tr("Not post-quantum ({group}): the connection to the relay could be recorded now and broken later."),
            &[("group", &group)],
        )
    }
}

fn relay_state(state: Option<&super::pool::RelayState>) -> (String, bool) {
    use super::pool::RelayState;
    match state {
        None => (tr("Not in use").to_owned(), false),
        Some(RelayState::Connecting) => (tr("Connecting…").to_owned(), false),
        Some(RelayState::Connected { outer }) => (
            fill(tr("Connected · {outer}"), &[("outer", &outer_text(outer))]),
            !outer.pq,
        ),
        Some(RelayState::Down { error, .. }) => (
            fill(tr("Not connected: {why}"), &[("why", &error.message())]),
            true,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::devices::app::Msg as DevicesMsg;

    #[test]
    fn only_the_window_that_holds_the_window_lock_reads_the_device_key() {
        // In its own process: other tests of this one may hold the window lock of the shared
        // runtime folder for a moment.
        if !crate::test_env::alone(
            "modules::relay::paths::app::tests::only_the_window_that_holds_the_window_lock_reads_the_device_key",
        ) {
            return;
        }
        // A private runtime folder of its own (CI containers have none); this process runs
        // only this test, so setting the variable touches no other test.
        let runtime = crate::test_dir::TempDir::new();
        std::fs::set_permissions(
            runtime.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        std::env::set_var("XDG_RUNTIME_DIR", runtime.path());
        let mut app = crate::test_env::app();
        let registry = app.remote_devices.registry().clone();
        registry
            .install_identity(crate::remote::paths::endpoint::tests::copy(0))
            .unwrap();
        registry.forget_keys();
        // The devices part never reads the key on its own.
        assert_eq!(app.remote_devices_message(DevicesMsg::Tick).units(), 0);
        // Without a remote end to run, the window does not read it either.
        assert_eq!(app.remote_paths_message(Msg::Tick).units(), 0);
        // With one, it takes the window lock first, then reads the key once.
        app.remote_paths
            .paths
            .relays
            .push(super::super::relays::tests::relay("home"));
        assert_eq!(app.remote_paths_message(Msg::Tick).units(), 1);
        assert!(app.remote_paths.lock.is_some());
        assert_eq!(app.remote_paths_message(Msg::Tick).units(), 0);
    }

    #[test]
    fn switching_the_relay_module_off_stops_the_remote_end_and_its_listener() {
        use std::net::TcpStream;
        let name = "modules::relay::paths::app::tests::switching_the_relay_module_off_stops_the_remote_end_and_its_listener";
        if !crate::test_env::alone(name) {
            return;
        }
        let runtime = crate::test_dir::TempDir::new();
        std::fs::set_permissions(
            runtime.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        std::env::set_var("XDG_RUNTIME_DIR", runtime.path());
        let mut app = crate::test_env::app();
        app.remote_devices
            .registry()
            .install_identity(crate::remote::paths::endpoint::tests::copy(0))
            .unwrap();
        // A free port of this machine; only loopback is ever listened on.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        app.remote_paths.paths = Paths {
            reachable: true,
            direct: relays::Direct {
                enabled: true,
                listen: vec![format!("127.0.0.1:{port}").parse().unwrap()],
            },
            ..Paths::default()
        };
        let wait = |what: &str, mut done: Box<dyn FnMut() -> bool>| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !done() {
                assert!(Instant::now() < deadline, "{what}");
                std::thread::sleep(Duration::from_millis(25));
            }
        };
        let _ = app.remote_paths_message(Msg::Tick);
        assert!(app.remote_paths.end.is_some(), "the remote end runs");
        wait(
            "the listener is up",
            Box::new(move || TcpStream::connect(("127.0.0.1", port)).is_ok()),
        );

        let _ = app.switch_module("relay", false);
        assert!(app.remote_paths.end.is_none());
        wait(
            "the listener is gone",
            Box::new(move || TcpStream::connect(("127.0.0.1", port)).is_err()),
        );
        // Not started again by a tick, nor by the subscription; the settings stay.
        let _ = app.remote_paths_message(Msg::Tick);
        assert!(app.remote_paths.end.is_none());
        assert!(!app.remote_paths.keys_read);
        assert!(app.remote_paths.paths.direct.enabled && app.remote_paths.paths.reachable);
    }

    #[test]
    fn an_invitation_is_refused_without_touching_the_list_when_it_is_not_one() {
        let mut app = crate::test_env::app();
        app.open_settings();
        let _ = app.remote_paths_request(Request::AddInvite(Zeroizing::new("hello".into())));
        assert!(app.remote_paths.paths.relays.is_empty());
        // No relay: nothing runs, nothing connects.
        assert!(!app.remote_paths.configured(&rules()));
        let _ = app.remote_paths_message(Msg::Tick);
        assert!(app.remote_paths.end.is_none());
    }

    #[test]
    fn switches_and_routes_are_kept_and_unusable_listen_addresses_refused() {
        let mut app = crate::test_env::app();
        app.open_settings();
        let _ = app.remote_paths_request(Request::Set(Toggle::Reachable, true));
        assert!(app.remote_paths.paths.reachable);
        let _ = app.remote_paths_request(Request::Listen(vec!["0.0.0.0:7450".parse().unwrap()]));
        assert!(app.remote_paths.paths.direct.listen.is_empty());
        let _ = app.remote_paths_request(Request::Listen(vec!["127.0.0.1:7450".parse().unwrap()]));
        assert_eq!(app.remote_paths.paths.direct.listen.len(), 1);
        let many: Vec<_> = (0..=relays::MAX_LISTEN as u16)
            .map(|i| std::net::SocketAddr::from(([127, 0, 0, 1], 7000 + i)))
            .collect();
        let _ = app.remote_paths_request(Request::Listen(many));
        assert_eq!(
            app.remote_paths.paths.direct.listen.len(),
            1,
            "more than the cap is refused"
        );
        let device = "ab".repeat(32);
        let _ = app.remote_paths_request(Request::Route {
            device: device.clone(),
            relays: Vec::new(),
            direct: Some("192.168.1.20:7450".parse().unwrap()),
        });
        assert!(app.remote_paths.paths.route(&device).is_some());
        let _ = app.remote_paths_request(Request::Route {
            device: device.clone(),
            relays: Vec::new(),
            direct: None,
        });
        assert!(app.remote_paths.paths.route(&device).is_none());
    }
}
