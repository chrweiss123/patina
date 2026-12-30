// SPDX-License-Identifier: GPL-3.0-or-later
//! The VPN of a pane in the running application (see `vpn/`): the profiles of `vpn.toml`, the
//! "VPN" settings page (import, remove), the context menu and palette entries, starting and
//! ending the tunnel of a pane, and its pill in the pane header.
//!
//! "VPN for this pane" replaces the pane's shell, while it waits at its prompt, by a new one in
//! the same folder that runs inside the VPN namespace (through the start helper, see
//! `vpn/ns.rs`); "Turn off VPN for this pane" replaces it again by a plain one. A VPN shell
//! always runs in Patina (never in the session service): the tunnel ends with the pane or
//! with Patina. New panes and splits never inherit a VPN.

use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use iced::{Element, Task};

use crate::i18n::{count_text, fill, tr};
use crate::persist_sock::SeqSocket;
use crate::session::{PaneId, Shell};
use crate::theme::PillKind;
use crate::vpn::engine::{self, Config, State as EngineState};
use crate::vpn::keys::KeyStore;
use crate::vpn::ns::{self, Setup, Warning};
use crate::vpn::{conf, file, Profile};
use crate::{settings_vpn, App, Message};

/// The keyring of the session (tests: none, unless a test sets a store).
#[cfg(not(test))]
fn new_store() -> Arc<dyn KeyStore> {
    Arc::new(crate::keyring::Keyring::session())
}

#[cfg(test)]
fn new_store() -> Arc<dyn KeyStore> {
    Arc::new(crate::vpn::keys::MemoryStore::default())
}

/// The VPN state of the application.
pub(crate) struct State {
    /// `vpn.toml` (`None`: no config folder, as in tests).
    path: Option<PathBuf>,
    pub(crate) profiles: Vec<Profile>,
    keys: Arc<dyn KeyStore>,
    /// What the keyring work in the background must keep (see [`Keep`]).
    keep: Arc<Keep>,
    /// While a VPN shell is being started: the helper's end of the socket and its setup.
    launch: Option<Launch>,
}

struct Launch {
    helper: SeqSocket,
    setup: String,
}

/// What the keyring work in the background must keep: the names of the profiles there are and
/// of those whose keys an import put into the keyring before its profile is stored. A removal
/// looks at it when it runs, so it never removes the keys of a profile that came back since
/// it was planned.
#[derive(Default)]
struct Keep {
    names: Mutex<Kept>,
    /// One keyring change at a time: an import's keys and its name go in together.
    turn: Mutex<()>,
}

#[derive(Default)]
struct Kept {
    profiles: Vec<String>,
    importing: Vec<String>,
}

impl Keep {
    fn names(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.names
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn holds(&self, name: &str) -> bool {
        let kept = self.names();
        kept.profiles
            .iter()
            .chain(&kept.importing)
            .any(|kept| kept == name)
    }
}

impl State {
    /// Reads `vpn.toml` next to the config file; a problem becomes a notice.
    pub(crate) fn at(config_path: Option<&Path>, notices: &mut Vec<String>) -> State {
        let path = config_path.map(file::path_beside);
        let profiles = path
            .as_deref()
            .map(|path| read(path, notices))
            .unwrap_or_default();
        let mut state = State {
            path,
            profiles: Vec::new(),
            keys: new_store(),
            keep: Arc::default(),
            launch: None,
        };
        state.set_profiles(profiles);
        state
    }

    /// Takes `profiles` as the profiles there are.
    fn set_profiles(&mut self, profiles: Vec<Profile>) {
        self.keep.names().profiles = profiles.iter().map(|p| p.name.clone()).collect();
        self.profiles = profiles;
    }

    /// The profiles the policy lets a pane use.
    fn allowed(&self) -> Vec<&Profile> {
        let policy = crate::policy::current();
        self.profiles
            .iter()
            .filter(|profile| crate::vpn::allowed::check(policy, "vpn.start", profile).is_ok())
            .collect()
    }
}

fn read(path: &Path, notices: &mut Vec<String>) -> Vec<Profile> {
    match file::load(path) {
        Ok(Some(parsed)) => {
            if parsed.dropped > 0 {
                notices.push(count_text(
                    parsed.dropped,
                    "vpn.toml: 1 profile or line could not be read and is ignored.",
                    "vpn.toml: {count} profiles or lines could not be read and are ignored.",
                ));
            }
            if let Some(version) = parsed.newer {
                notices.push(crate::formats::newer_notice(
                    crate::formats::Kind::Vpn,
                    version,
                ));
            }
            parsed.profiles
        }
        Ok(None) => Vec::new(),
        // The config folder is unusable: loading the config file tells that already.
        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => Vec::new(),
        Err(error) => {
            notices.push(fill(
                tr("vpn.toml could not be read: {error}"),
                &[("error", &error.to_string())],
            ));
            Vec::new()
        }
    }
}

/// The VPN of one pane.
pub(crate) struct PaneVpn {
    pub(crate) name: String,
    phase: Arc<Mutex<Phase>>,
    /// The failure was told in a notice already.
    told: bool,
}

enum Phase {
    /// The helper sets up the namespace.
    Starting,
    Running(engine::Handle, Vec<Warning>),
    Failed(String),
}

/// What the pane header shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) label: String,
    pub(crate) kind: PillKind,
    pub(crate) details: String,
}

impl PaneVpn {
    /// A pane VPN that failed with `error` (for the presentation coverage).
    #[cfg(test)]
    pub(crate) fn failed(name: &str, error: &str) -> PaneVpn {
        PaneVpn {
            name: name.to_owned(),
            phase: Arc::new(Mutex::new(Phase::Failed(error.to_owned()))),
            told: true,
        }
    }

    pub(crate) fn shown(&self) -> Shown {
        let label = fill(tr("VPN: {name}"), &[("name", &self.name)]);
        let phase = self.phase.lock();
        let (state, kind, mut lines) = match phase.as_deref() {
            Ok(Phase::Starting) => (Some(tr("starting…")), PillKind::Neutral, Vec::new()),
            Ok(Phase::Running(handle, warnings)) => {
                let status = handle.status();
                let traffic = fill(
                    tr("Sent {sent}, received {received}."),
                    &[
                        ("sent", &bytes(status.sent)),
                        ("received", &bytes(status.received)),
                    ],
                );
                let mut lines: Vec<String> =
                    warnings.iter().map(|w| w.message().to_owned()).collect();
                let (state, kind, line) = match status.state {
                    EngineState::Connecting => (
                        Some(tr("connecting…")),
                        PillKind::Neutral,
                        tr("Waiting for the handshake with the peer."),
                    ),
                    EngineState::Connected => (
                        None,
                        if warnings.is_empty() {
                            PillKind::Verdigris
                        } else {
                            PillKind::Copper
                        },
                        tr("Connected: the handshake with the peer succeeded."),
                    ),
                    EngineState::NoAnswer => (
                        Some(tr("no answer")),
                        PillKind::Live,
                        tr("Handshake failed: the peer does not answer (wrong endpoint, blocked UDP or keys the peer does not know). Nothing leaves this pane meanwhile."),
                    ),
                    EngineState::Failed(_) => (
                        Some(tr("stopped")),
                        PillKind::Live,
                        tr("The tunnel stopped; this pane has no network."),
                    ),
                };
                lines.insert(0, line.to_owned());
                lines.push(traffic);
                (state, kind, lines)
            }
            Ok(Phase::Failed(reason)) => (Some(tr("error")), PillKind::Live, vec![reason.clone()]),
            Err(_) => (Some(tr("error")), PillKind::Live, Vec::new()),
        };
        let label = match state {
            Some(state) => format!("{label} · {state}"),
            None => label,
        };
        lines.insert(
            0,
            fill(tr("WireGuard profile “{name}”"), &[("name", &self.name)]),
        );
        Shown {
            label,
            kind,
            details: lines.join("\n"),
        }
    }

    /// The failure to tell once in a notice, if there is a new one.
    fn failure(&mut self) -> Option<String> {
        if self.told {
            return None;
        }
        let reason = match self.phase.lock().as_deref() {
            Ok(Phase::Failed(reason)) => reason.clone(),
            Ok(Phase::Running(handle, _)) => match handle.status().state {
                EngineState::Failed(_) => {
                    tr("The tunnel stopped; this pane has no network.").to_owned()
                }
                _ => return None,
            },
            _ => return None,
        };
        self.told = true;
        Some(fill(
            tr("VPN “{name}”: {reason}"),
            &[("name", &self.name), ("reason", &reason)],
        ))
    }
}

/// "1.2 MB".
fn bytes(count: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = count as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{count} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// The header pill of a pane with a VPN, with its details as tooltip.
pub(crate) fn header<'a, M: 'a>(vpn: &PaneVpn) -> Element<'a, M> {
    let shown = vpn.shown();
    crate::tip::tip(
        crate::overlay::pill(&shown.label, shown.kind),
        shown.details,
        crate::tip::Position::Bottom,
    )
}

/// Everything the tunnel needs once its shell runs, taken once (it holds the keys).
#[derive(Clone)]
pub(crate) struct Prepared(Arc<Mutex<Option<Result<Config, String>>>>);

#[derive(Clone)]
pub(crate) enum Msg {
    /// The context menu's entry: "Turn off VPN for this pane", else the palette with the
    /// profiles for the pane (it gets the focus).
    Menu(PaneId),
    /// Start `profile` for the focused pane.
    Start(String),
    /// "Turn off VPN for this pane".
    Off(PaneId),
    /// The keys and endpoints of `profile` for `pane` are ready (or why not).
    Prepared(PaneId, String, Prepared),
    /// The status of the tunnels (once a second while a pane has one).
    Tick,
    /// An import finished (the page's outcome).
    Imported(Arc<Result<(Profile, usize), String>>),
    /// Removing the keys of a profile failed.
    KeysLeft(String),
}

/// The ticks while a pane has a VPN.
pub(crate) fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(std::time::Duration::from_secs(1), || {
        Message::Vpn(Msg::Tick)
    })
}

/// The start helper: Patina itself (tests: a shell that only ends, which counts as a helper
/// that did not report).
fn helper_program() -> (String, Vec<String>) {
    if cfg!(test) {
        ("/bin/sh".into(), vec!["-c".into(), "exit 0".into()])
    } else {
        ("/proc/self/exe".into(), Vec::new())
    }
}

/// `start_pane`'s hook: while a VPN shell is being started, the program becomes the start
/// helper with the program after it, and the shell must run in Patina (`true`).
pub(crate) fn wrap(state: &State, program: Option<Shell>) -> (Option<Shell>, bool) {
    let Some(launch) = &state.launch else {
        return (program, false);
    };
    let shell = program.unwrap_or_else(|| {
        Shell::new(
            crate::shellint::login_shell().unwrap_or_else(|| "/bin/sh".to_owned()),
            Vec::new(),
        )
    });
    let (helper, mut args) = helper_program();
    args.extend([
        ns::ARG.to_owned(),
        launch.helper.as_raw_fd().to_string(),
        launch.setup.clone(),
        "--".to_owned(),
        shell.program,
    ]);
    args.extend(shell.args);
    (Some(Shell::new(helper, args)), true)
}

impl App {
    pub(crate) fn vpn_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Menu(pane) => {
                if self
                    .pane_by_id(pane)
                    .is_some_and(|found| found.vpn.is_some())
                {
                    return self.vpn_message(Msg::Off(pane));
                }
                match self.locate(pane) {
                    Some((index, handle)) if index == self.w.active => self.set_focus(handle),
                    _ => return Task::none(),
                }
                self.open_palette(Some(crate::palette_entries::Kind::Vpn))
            }
            Msg::Start(name) => {
                let pane = self.focused().id;
                self.vpn_start(pane, &name)
            }
            Msg::Off(pane) => {
                if let Err(why) = self.vpn_pane_free(pane) {
                    self.add_notice(why.to_owned());
                    return Task::none();
                }
                self.vpn_replace(pane).1
            }
            Msg::Prepared(pane, name, prepared) => {
                let taken = prepared.0.lock().ok().and_then(|mut slot| slot.take());
                match taken {
                    Some(Ok(config)) => self.vpn_launch(pane, &name, config),
                    Some(Err(why)) => {
                        self.add_notice(fill(
                            tr("VPN “{name}”: {reason}"),
                            &[("name", &name), ("reason", &why)],
                        ));
                        Task::none()
                    }
                    None => Task::none(),
                }
            }
            Msg::Tick => {
                let mut notices = Vec::new();
                for pane in self
                    .windows_mut()
                    .flat_map(|win| win.tabs.iter_mut())
                    .flat_map(|tab| tab.panes.iter_mut().map(|(_, pane)| pane))
                {
                    if let Some(notice) = pane.vpn.as_mut().and_then(PaneVpn::failure) {
                        notices.push(notice);
                    }
                }
                for notice in notices {
                    self.add_notice(notice);
                }
                Task::none()
            }
            Msg::Imported(result) => {
                let mut task = Task::none();
                let (text, error) = match result.as_ref() {
                    Ok((profile, skipped)) => {
                        let mut text = fill(
                            tr("Imported the profile “{name}”; its keys are in the keyring."),
                            &[("name", &profile.name)],
                        );
                        if *skipped > 0 {
                            text.push(' ');
                            text.push_str(&count_text(
                                *skipped,
                                "1 wg-quick setting was skipped (Patina never runs commands from a profile).",
                                "{count} wg-quick settings were skipped (Patina never runs commands from a profile).",
                            ));
                        }
                        let stored = self.vpn_store_profile(profile.clone());
                        let mut kept = self.vpn.keep.names();
                        if let Some(at) = kept.importing.iter().position(|n| *n == profile.name) {
                            kept.importing.remove(at);
                        }
                        drop(kept);
                        match stored {
                            Ok(()) => (text, false),
                            Err(why) => {
                                // The keys are in the keyring, but no profile holds them.
                                task = self.vpn_forget_keys(vec![profile.name.clone()]);
                                (why, true)
                            }
                        }
                    }
                    Err(why) => (why.clone(), true),
                };
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.vpn.finished(text, error);
                }
                self.vpn_page_refresh();
                task
            }
            Msg::KeysLeft(why) => {
                self.add_notice(fill(
                    tr("The keys could not be removed from the keyring: {error}"),
                    &[("error", &why)],
                ));
                Task::none()
            }
        }
    }

    /// Why a pane cannot get (or lose) a VPN now; `Ok` when it can.
    fn vpn_pane_free(&self, pane: PaneId) -> Result<(), &'static str> {
        let Some(found) = self.pane_by_id(pane) else {
            return Err(tr("The pane is gone."));
        };
        if !found.is_local_shell() {
            return Err(tr(
                "Only a local shell can get a VPN, not a host pane or a console.",
            ));
        }
        if found.tmux.is_some() {
            return Err(tr(
                "Only a local shell can get a VPN, not a host pane or a console.",
            ));
        }
        if found.session.foreground_job().is_some() {
            return Err(tr("A program is running in the pane: finish it first, the pane's shell is started anew."));
        }
        Ok(())
    }

    /// Checks and the keys (in the background: the keyring may ask), then the launch.
    fn vpn_start(&mut self, pane: PaneId, name: &str) -> Task<Message> {
        if !self.tunnels_on() {
            return Task::none();
        }
        let Some(profile) = self.vpn.profiles.iter().find(|p| p.name == name).cloned() else {
            return Task::none();
        };
        let checked = crate::rights_app::allowed("vpn.start", Some(&profile.name))
            .then_some(())
            .ok_or_else(|| crate::vpn::allowed::Refusal::Disabled.message().to_owned())
            .and_then(|()| {
                crate::vpn::allowed::check(crate::policy::current(), "vpn.start", &profile)
                    .map_err(|refusal| refusal.message().to_owned())
            })
            .and_then(|()| ns::check_system().map_err(|failure| failure.message().to_owned()))
            .and_then(|()| self.vpn_pane_free(pane).map_err(str::to_owned));
        if let Err(why) = checked {
            self.add_notice(fill(
                tr("VPN “{name}”: {reason}"),
                &[("name", &profile.name), ("reason", &why)],
            ));
            return Task::none();
        }
        let keys = self.vpn.keys.clone();
        let name = profile.name.clone();
        Task::perform(
            crate::updater::blocking(move || prepare(keys.as_ref(), &profile)),
            move |result| {
                let result = result.and_then(|inner| inner);
                Message::Vpn(Msg::Prepared(
                    pane,
                    name.clone(),
                    Prepared(Arc::new(Mutex::new(Some(result)))),
                ))
            },
        )
    }

    /// Replaces the pane's shell by one inside the VPN of `name` and starts the tunnel for it.
    fn vpn_launch(&mut self, pane: PaneId, name: &str, config: Config) -> Task<Message> {
        let Some(profile) = self.vpn.profiles.iter().find(|p| p.name == name).cloned() else {
            return Task::none();
        };
        if let Err(why) = self.vpn_pane_free(pane) {
            self.add_notice(why.to_owned());
            return Task::none();
        }
        // Only the helper's own report counts (`ns::receive_report`).
        let pair = SeqSocket::pair()
            .and_then(|(patina, helper)| patina.pass_credentials().map(|()| (patina, helper)));
        let (patina, helper) = match pair {
            Ok(pair) => pair,
            Err(error) => {
                self.add_notice(error.to_string());
                return Task::none();
            }
        };
        // Only the helper may inherit its end (it closes it before the shell starts).
        // SAFETY: plain fcntl on a descriptor this process owns.
        unsafe { libc::fcntl(helper.as_raw_fd(), libc::F_SETFD, 0) };
        self.vpn.launch = Some(Launch {
            helper,
            setup: Setup::of(&profile).to_arg(),
        });
        let (new_id, task) = self.vpn_replace(pane);
        // Closes Patina's copy of the helper's end.
        self.vpn.launch = None;
        // The helper is the pane's process itself (the shell replaces it later).
        let started = new_id.and_then(|id| Some((id, self.pane_by_id(id)?.session.child_pid()?)));
        let Some((new_id, helper_pid)) = started else {
            self.add_notice(tr("The VPN shell could not be started.").to_owned());
            return task;
        };
        let phase = Arc::new(Mutex::new(Phase::Starting));
        let shared = phase.clone();
        let spawned = std::thread::Builder::new()
            .name("vpn-start".to_owned())
            .spawn(move || {
                let next = match ns::receive_report(&patina, helper_pid) {
                    Ok((device, warnings)) => match engine::start(device, config) {
                        Ok(handle) => Phase::Running(handle, warnings),
                        Err(error) => Phase::Failed(error.to_string()),
                    },
                    Err(failure) => Phase::Failed(failure.message().to_owned()),
                };
                if let Ok(mut slot) = shared.lock() {
                    *slot = next;
                }
                // Without the pane this was the last reference: the engine stops here.
            });
        if spawned.is_err() {
            if let Ok(mut slot) = phase.lock() {
                *slot = Phase::Failed(tr("The VPN could not be started.").to_owned());
            }
        }
        // Without an environment (tests) nothing can be known about the ssh configuration.
        if self.mux.env.is_some() && self.mux.sharing() != crate::hosts::ssh_config::Sharing::Unset
        {
            self.add_notice(fill(
                tr("VPN “{name}”: your ssh configuration shares connections (ControlMaster, ControlPath or ControlPersist). An ssh in this pane can use a connection that is open outside it and so go past the VPN; start it there with “ssh -o ControlPath=none”."),
                &[("name", &profile.name)],
            ));
        }
        if let Some(pane) = self.pane_mut(new_id) {
            pane.vpn = Some(PaneVpn {
                name: profile.name,
                phase,
                told: false,
            });
        }
        task
    }

    /// A new plain shell in the place of `pane`'s (inside a VPN while one is being launched):
    /// the new pane's id (`None`: no shell could start) and the task of an ended recording.
    fn vpn_replace(&mut self, pane: PaneId) -> (Option<PaneId>, Task<Message>) {
        match self.w.locate(pane) {
            Some((index, handle)) => self.replace_local_shell(index, handle),
            None => (None, Task::none()),
        }
    }

    /// Puts `profile` into `vpn.toml` (in the place of one with its name).
    fn vpn_store_profile(&mut self, profile: Profile) -> Result<(), String> {
        let mut profiles = self.vpn.profiles.clone();
        if let Some(slot) = profiles.iter_mut().find(|p| p.name == profile.name) {
            *slot = profile;
        } else if profiles.len() >= file::MAX_PROFILES {
            return Err(tr("There are too many VPN profiles; remove one first.").to_owned());
        } else {
            profiles.push(profile);
        }
        self.vpn_save(profiles)
    }

    fn vpn_save(&mut self, profiles: Vec<Profile>) -> Result<(), String> {
        let Some(path) = self.vpn.path.clone() else {
            // Tests without a config folder keep the profiles in memory.
            self.vpn.set_profiles(profiles);
            return Ok(());
        };
        match file::save(&path, &profiles) {
            Ok(_) => {
                self.vpn.set_profiles(profiles);
                Ok(())
            }
            Err(error) => Err(fill(
                tr("The VPN profiles could not be saved: {error}"),
                &[("error", &error.log_reason())],
            )),
        }
    }

    /// A request of the "VPN" settings page.
    pub(crate) fn vpn_request(&mut self, request: settings_vpn::Request) -> Task<Message> {
        match request {
            settings_vpn::Request::Import(path) => {
                let keys = self.vpn.keys.clone();
                let keep = self.vpn.keep.clone();
                let names: Vec<String> = self.vpn.profiles.iter().map(|p| p.name.clone()).collect();
                Task::perform(
                    crate::updater::blocking(move || import(keys.as_ref(), &keep, &path, &names)),
                    |result| Message::Vpn(Msg::Imported(Arc::new(result.and_then(|inner| inner)))),
                )
            }
            settings_vpn::Request::Remove(name) => {
                let profiles: Vec<Profile> = self
                    .vpn
                    .profiles
                    .iter()
                    .filter(|p| p.name != name)
                    .cloned()
                    .collect();
                let (text, error) = match self.vpn_save(profiles) {
                    Ok(()) => (
                        fill(tr("Removed the profile “{name}”."), &[("name", &name)]),
                        false,
                    ),
                    Err(why) => (why, true),
                };
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.vpn.finished(text, error);
                }
                self.vpn_page_refresh();
                if error {
                    return Task::none();
                }
                self.vpn_forget_keys(vec![name])
            }
        }
    }

    /// Takes `profiles`, already saved to `vpn.toml` (by an import of settings), as the VPN
    /// profiles, and removes the keys of the profiles that are gone from the keyring: nothing
    /// else could ever remove them. How many profiles are gone, and the task that removes them.
    pub(crate) fn vpn_take_profiles(&mut self, profiles: &[Profile]) -> (usize, Task<Message>) {
        let gone: Vec<String> = self
            .vpn
            .profiles
            .iter()
            .map(|profile| profile.name.clone())
            .collect();
        self.vpn.set_profiles(profiles.to_vec());
        self.vpn_page_refresh();
        let gone = orphaned(gone, &self.vpn.profiles);
        (gone.len(), self.vpn_forget_keys(gone))
    }

    /// Removes the keys of the profiles `names` from the keyring, in the background (the keyring
    /// may ask); a failure becomes a notice. The keys of a profile that is there are never
    /// touched.
    fn vpn_forget_keys(&self, names: Vec<String>) -> Task<Message> {
        let names = orphaned(names, &self.vpn.profiles);
        if names.is_empty() {
            return Task::none();
        }
        let keys = self.vpn.keys.clone();
        let keep = self.vpn.keep.clone();
        Task::perform(
            crate::updater::blocking(move || forget(keys.as_ref(), &keep, &names)),
            |result| match result.and_then(|inner| inner) {
                Ok(()) => Message::Vpn(Msg::Tick),
                Err(why) => Message::Vpn(Msg::KeysLeft(why)),
            },
        )
    }

    /// The "VPN" page shows the profiles as they are now, and why no VPN can start.
    pub(crate) fn vpn_page_refresh(&mut self) {
        let blocked = if !crate::vpn::allowed::enabled(crate::policy::current(), "vpn.start") {
            Some(crate::vpn::allowed::Refusal::Disabled.message().to_owned())
        } else {
            ns::check_system()
                .err()
                .map(|failure| failure.message().to_owned())
        };
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.vpn.show(&self.vpn.profiles);
            dialog.vpn.blocked = blocked;
        }
    }

    /// The context menu entry for `pane`: `Some(true)` "Turn off VPN for this pane", `Some(false)`
    /// "VPN for this pane…", `None` none (no allowed profile, not a local shell, policy).
    pub(crate) fn vpn_menu_entry(&self, pane: PaneId) -> Option<bool> {
        if !self.tunnels_on() {
            return None;
        }
        let found = self.pane_by_id(pane)?;
        if found.vpn.is_some() {
            return Some(true);
        }
        (crate::vpn::allowed::enabled(crate::policy::current(), "vpn.start")
            && !self.vpn.allowed().is_empty()
            && found.is_local_shell()
            && found.tmux.is_none())
        .then_some(false)
    }

    /// The palette's VPN entries for the focused pane: the allowed profiles, and whether it
    /// has a VPN to turn off.
    pub(crate) fn palette_vpn(&self) -> (Vec<String>, Option<PaneId>) {
        let pane = self.focused().id;
        match self.vpn_menu_entry(pane) {
            Some(true) => (Vec::new(), Some(pane)),
            Some(false) => (
                self.vpn.allowed().iter().map(|p| p.name.clone()).collect(),
                None,
            ),
            None => (Vec::new(), None),
        }
    }

    /// `vpn.toml`, for export and import.
    pub(crate) fn vpn_file(&self) -> Option<PathBuf> {
        self.vpn.path.clone()
    }

    /// The module `tunnels` went off: every pane in a VPN gets a plain shell again, whatever runs
    /// in it (the VPN ends with the old shell), and a launch that is being prepared is dropped.
    /// The tasks are those of the recordings that ended with the old shells.
    pub(crate) fn vpn_stop_all(&mut self) -> Vec<Task<Message>> {
        self.vpn.launch = None;
        let mut tasks = Vec::new();
        let mut ended = 0;
        self.for_each_window(|app| {
            let panes: Vec<PaneId> = app
                .w
                .tabs
                .iter()
                .flat_map(|tab| tab.panes.iter())
                .filter(|(_, pane)| pane.vpn.is_some())
                .map(|(_, pane)| pane.id)
                .collect();
            for pane in panes {
                let (new, task) = app.vpn_replace(pane);
                ended += usize::from(new.is_some());
                tasks.push(task);
            }
        });
        if ended > 0 {
            let message = if ended == 1 {
                "notice-vpn-ended-one"
            } else {
                "notice-vpn-ended"
            };
            let text = self.modules.shown_count(
                &patina_ids::ModuleId(super::ID.to_owned()),
                &patina_ids::MsgRef::new(message),
                ended,
            );
            self.add_notice(text);
        }
        tasks
    }

    /// The ticks run while a pane has a VPN.
    pub(crate) fn vpn_subscription(&self) -> iced::Subscription<Message> {
        let any = self
            .windows()
            .flat_map(|win| win.tabs.iter())
            .flat_map(|tab| tab.panes.iter())
            .any(|(_, pane)| pane.vpn.is_some());
        if any {
            iced::Subscription::run(ticks)
        } else {
            iced::Subscription::none()
        }
    }
}

/// The keys from the keyring and the resolved endpoints (a background thread).
fn prepare(keys: &dyn KeyStore, profile: &Profile) -> Result<Config, String> {
    let secrets = match keys.get(&profile.name, profile.peers.len()) {
        Ok(Some(secrets)) => secrets,
        Ok(None) => {
            return Err(
                tr("No keys are saved for this profile; import its .conf file again.").to_owned(),
            )
        }
        Err(error) => return Err(error.message()),
    };
    Config::of(profile, &secrets).map_err(|error| match error {
        engine::ConfigError::BadKey => {
            tr("The profile has a damaged key; import its .conf file again.").to_owned()
        }
        engine::ConfigError::Resolve(_) => {
            tr("The host name of a peer's endpoint could not be resolved.").to_owned()
        }
    })
}

/// Of `names`, those no profile of `profiles` has. Names compare exactly, as the items of the
/// keyring do (a profile "Office" never keeps the keys of "office" alive, nor the other way).
fn orphaned(mut names: Vec<String>, profiles: &[Profile]) -> Vec<String> {
    names.retain(|name| !profiles.iter().any(|profile| &profile.name == name));
    names.sort();
    names.dedup();
    names
}

/// Removes the keys of `names` from `keys` (a background thread), unless `keep` holds the name
/// now. Each is tried; the first error is the outcome.
fn forget(keys: &dyn KeyStore, keep: &Keep, names: &[String]) -> Result<(), String> {
    let _turn = keep
        .turn
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut outcome = Ok(());
    for name in names.iter().filter(|name| !keep.holds(name)) {
        if let Err(error) = keys.delete(name) {
            log::warn!("the keys of a VPN profile stay in the keyring: {error:?}");
            if outcome.is_ok() {
                outcome = Err(error.message());
            }
        }
    }
    outcome
}

/// Reads a `.conf` file, checks it against the policy and puts its keys into the keyring (a
/// background thread). The profile (named after the file) and how many keys were skipped.
/// `names`: the profiles there are; with no room for one more, the keys are not stored (no
/// profile could ever remove them again).
fn import(
    keys: &dyn KeyStore,
    keep: &Keep,
    path: &Path,
    names: &[String],
) -> Result<(Profile, usize), String> {
    if !crate::vpn::allowed::enabled(crate::policy::current(), "vpn.import") {
        return Err(crate::vpn::allowed::Refusal::Disabled.message().to_owned());
    }
    let text = crate::config::read_bounded(path, conf::MAX_FILE_BYTES as u64)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| tr("The file does not exist.").to_owned())?;
    let mut imported = conf::parse(&text).map_err(|error| error.text())?;
    imported.profile.name = profile_name(path);
    if names.len() >= file::MAX_PROFILES && !names.contains(&imported.profile.name) {
        return Err(tr("There are too many VPN profiles; remove one first.").to_owned());
    }
    crate::vpn::allowed::check(crate::policy::current(), "vpn.import", &imported.profile)
        .map_err(|refusal| refusal.message().to_owned())?;
    let _turn = keep
        .turn
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    keys.set(&imported.profile.name, &imported.secrets)
        .map_err(|error| error.message())?;
    // Kept from removals until the app has stored the profile (`Msg::Imported`).
    keep.names().importing.push(imported.profile.name.clone());
    Ok((imported.profile, imported.skipped))
}

/// The profile name for a file: its name without `.conf`, with what a name may not hold left
/// out ("profile" when nothing is left).
fn profile_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name: String = stem
        .chars()
        .filter(|c| c.is_alphanumeric() || " _.+=-".contains(*c))
        .take(crate::vpn::MAX_NAME_CHARS)
        .collect();
    let name = name.trim().to_owned();
    if file::name_ok(&name) {
        name
    } else {
        "profile".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet_app() -> App {
        let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        App::with_shell(Some(shell)).0
    }

    const CONF: &str = "[Interface]\nPrivateKey = yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=\nAddress = 10.8.0.2/24\n\n[Peer]\nPublicKey = xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=\nEndpoint = 127.0.0.1:51820\nAllowedIPs = 0.0.0.0/0\n";

    #[test]
    fn profile_names_come_from_the_file_name() {
        assert_eq!(profile_name(Path::new("/x/office.conf")), "office");
        assert_eq!(profile_name(Path::new("/x/wg0 (home).conf")), "wg0 home");
        assert_eq!(profile_name(Path::new("/x/$$$.conf")), "profile");
    }

    #[test]
    fn an_import_puts_the_keys_into_the_store_and_never_into_the_file() {
        let dir = crate::test_dir::TempDir::new();
        let path = dir.path().join("office.conf");
        std::fs::write(&path, CONF).unwrap();
        let store = crate::vpn::keys::MemoryStore::default();
        let (profile, skipped) = import(&store, &Keep::default(), &path, &[]).unwrap();
        assert_eq!((profile.name.as_str(), skipped), ("office", 0));
        assert!(store.get("office", 1).unwrap().is_some());
        let written = file::serialize(&[profile]);
        assert!(!written.contains("yAnz5TF"));
        assert!(import(&store, &Keep::default(), &dir.path().join("none.conf"), &[]).is_err());
        // Without room for another profile its keys never reach the keyring (nothing could
        // remove them); a profile of the same name is still replaced.
        let full: Vec<String> = (0..file::MAX_PROFILES).map(|n| format!("p{n}")).collect();
        std::fs::write(dir.path().join("lab.conf"), CONF).unwrap();
        assert!(import(
            &store,
            &Keep::default(),
            &dir.path().join("lab.conf"),
            &full
        )
        .is_err());
        assert_eq!(store.get("lab", 1), Ok(None));
        let mut with_office = full.clone();
        with_office[0] = "office".to_owned();
        assert!(import(&store, &Keep::default(), &path, &with_office).is_ok());
    }

    fn named(name: &str) -> Profile {
        Profile {
            name: name.to_owned(),
            ..crate::vpn::file::tests::sample()
        }
    }

    /// Only the keys of names no profile has are removed; names compare exactly, like the
    /// items of the keyring.
    #[test]
    fn only_keys_no_profile_holds_are_orphaned() {
        let names = ["office", "Office", "lab", "lab", "home"].map(str::to_owned);
        let now = [named("office"), named("home")];
        assert_eq!(orphaned(names.to_vec(), &now), ["Office", "lab"]);
        assert!(orphaned(Vec::new(), &now).is_empty());
    }

    /// An import of settings that replaces the VPN profiles: the keys of those that are gone
    /// leave the keyring, those of the profiles that stay are kept (the fake Secret Service).
    #[test]
    fn an_import_that_removes_profiles_removes_their_keys() {
        let mut app = quiet_app();
        app.vpn.profiles = vec![named("office"), named("lab"), named("Home")];
        let (gone, _task) = app.vpn_take_profiles(&[named("office"), named("home")]);
        assert_eq!(gone, 2);
        assert_eq!(app.vpn.profiles, [named("office"), named("home")]);
        let (gone, _task) = app.vpn_take_profiles(&[named("office"), named("home")]);
        assert_eq!(gone, 0, "nothing gone, nothing removed");

        let Some(bus) = crate::keyring::tests::start(true) else {
            return;
        };
        let keyring = crate::keyring::Keyring::at(&bus.address);
        let secrets = crate::vpn::Secrets {
            private_key: [5; 32],
            preshared: vec![None],
        };
        for name in ["office", "lab", "Home", "home"] {
            keyring.set(name, &secrets).unwrap();
        }
        let before = ["office", "lab", "Home"].map(str::to_owned).to_vec();
        let gone = orphaned(before, &[named("office"), named("home")]);
        forget(&keyring, &Keep::default(), &gone).unwrap();
        assert_eq!(keyring.get("lab", 1), Ok(None));
        assert_eq!(keyring.get("Home", 1), Ok(None));
        assert_eq!(keyring.get("office", 1), Ok(Some(secrets.clone())));
        assert_eq!(keyring.get("home", 1), Ok(Some(secrets)));
    }

    /// Which keys are orphaned is decided when the removal runs: a profile that came back
    /// meanwhile (a `.conf` import of the same name), or whose keys an import has put into the
    /// keyring before its profile is stored, keeps them.
    #[test]
    fn keys_are_orphaned_when_the_removal_runs_not_when_it_was_planned() {
        let mut app = quiet_app();
        let secrets = crate::vpn::Secrets {
            private_key: [7; 32],
            preshared: vec![None],
        };
        app.vpn.profiles = vec![named("lab"), named("home"), named("old")];
        for name in ["lab", "home", "old"] {
            app.vpn.keys.set(name, &secrets).unwrap();
        }
        // An import of settings removes all three; the removal is planned, not run yet.
        let (gone, _task) = app.vpn_take_profiles(&[]);
        assert_eq!(gone, 3);
        // Before it runs: "lab" is imported again from its file and stored ...
        let dir = crate::test_dir::TempDir::new();
        std::fs::write(dir.path().join("lab.conf"), CONF).unwrap();
        let imported = import(
            app.vpn.keys.as_ref(),
            &app.vpn.keep,
            &dir.path().join("lab.conf"),
            &[],
        );
        let _ = app.update(Message::Vpn(Msg::Imported(Arc::new(imported))));
        assert_eq!(app.vpn.profiles, [named_like_conf("lab")]);
        // ... and "home" is being imported: its keys are in, its profile not yet.
        std::fs::write(dir.path().join("home.conf"), CONF).unwrap();
        import(
            app.vpn.keys.as_ref(),
            &app.vpn.keep,
            &dir.path().join("home.conf"),
            &[],
        )
        .unwrap();
        let names = ["home", "lab", "old"].map(str::to_owned);
        forget(app.vpn.keys.as_ref(), &app.vpn.keep, &names).unwrap();
        assert!(app.vpn.keys.get("lab", 1).unwrap().is_some());
        assert!(app.vpn.keys.get("home", 1).unwrap().is_some());
        assert_eq!(app.vpn.keys.get("old", 1), Ok(None));
    }

    /// The profile a `.conf` file with [`CONF`] gives under `name`.
    fn named_like_conf(name: &str) -> Profile {
        let mut profile = conf::parse(CONF).unwrap().profile;
        profile.name = name.to_owned();
        profile
    }

    /// Each name is tried; the first failure is the outcome.
    #[test]
    fn forgetting_keys_tries_every_profile() {
        struct Failing(crate::vpn::keys::MemoryStore);
        impl KeyStore for Failing {
            fn get(
                &self,
                profile: &str,
                peers: usize,
            ) -> Result<Option<crate::vpn::Secrets>, crate::plugin::secret::SecretError>
            {
                self.0.get(profile, peers)
            }
            fn set(
                &self,
                profile: &str,
                secrets: &crate::vpn::Secrets,
            ) -> Result<(), crate::plugin::secret::SecretError> {
                self.0.set(profile, secrets)
            }
            fn delete(&self, profile: &str) -> Result<(), crate::plugin::secret::SecretError> {
                if profile == "a" {
                    return Err(crate::plugin::secret::SecretError::Locked);
                }
                self.0.delete(profile)
            }
        }
        let store = Failing(crate::vpn::keys::MemoryStore::default());
        let secrets = crate::vpn::Secrets {
            private_key: [6; 32],
            preshared: vec![None],
        };
        store.set("a", &secrets).unwrap();
        store.set("b", &secrets).unwrap();
        assert!(forget(&store, &Keep::default(), &["a".to_owned(), "b".to_owned()]).is_err());
        assert_eq!(store.get("b", 1), Ok(None));
        assert!(store.get("a", 1).unwrap().is_some());
    }

    #[test]
    fn the_menu_offers_a_vpn_only_with_profiles_and_the_policy() {
        let mut app = quiet_app();
        let id = app.focused().id;
        assert_eq!(app.vpn_menu_entry(id), None);
        app.vpn.profiles.push(crate::vpn::file::tests::sample());
        assert_eq!(app.vpn_menu_entry(id), Some(false));
        assert_eq!(app.palette_vpn(), (vec!["office".to_owned()], None));
        crate::policy::set_policy_for_test(crate::policy::Policy::denying(&["vpn.*"]));
        assert_eq!(app.vpn_menu_entry(id), None);
        assert_eq!(app.palette_vpn(), (Vec::new(), None));
    }

    /// An ssh configuration that shares connections gets a notice when the VPN starts (an ssh
    /// in the pane would use a connection open outside); one without gets none.
    #[test]
    fn a_vpn_start_warns_when_the_ssh_configuration_shares_connections() {
        let started = |config: &str| {
            let home = crate::test_dir::TempDir::new();
            let ssh = home.0.join(".ssh");
            std::fs::create_dir_all(&ssh).unwrap();
            std::fs::write(ssh.join("config"), config).unwrap();
            let mut app = quiet_app();
            app.mux.env = Some(crate::sshmux_app::Env {
                runtime: None,
                roots: vec![crate::hosts::ssh_config::Root {
                    file: ssh.join("config"),
                    bases: vec![ssh],
                }],
                homes: vec![home.0.clone()],
            });
            app.vpn.profiles.push(crate::vpn::file::tests::sample());
            let config = Config {
                private_key: [1; 32],
                peers: Vec::new(),
                bind: None,
            };
            let old = app.focused().id;
            let _ = app.vpn_message(Msg::Prepared(
                old,
                "office".into(),
                Prepared(Arc::new(Mutex::new(Some(Ok(config))))),
            ));
            app.notices
                .iter()
                .any(|notice| notice.contains("ControlPath=none"))
        };
        assert!(started(
            "Host *\n    ControlMaster auto\n    ControlPath ~/.ssh/cm-%C\n"
        ));
        assert!(!started("Host web\n    User admin\n"));
    }

    /// The pane gets a new shell through the helper (in tests a shell that only ends): the
    /// header says so, and the missing report becomes the reason.
    #[test]
    fn starting_replaces_the_shell_and_the_header_shows_the_vpn() {
        let mut app = quiet_app();
        let profile = crate::vpn::file::tests::sample();
        app.vpn.profiles.push(profile.clone());
        let old = app.focused().id;
        let secrets = crate::vpn::Secrets {
            private_key: [1; 32],
            preshared: vec![Some([2; 32])],
        };
        let config = Config {
            private_key: secrets.private_key,
            peers: Vec::new(),
            bind: None,
        };
        let _ = app.vpn_message(Msg::Prepared(
            old,
            "office".into(),
            Prepared(Arc::new(Mutex::new(Some(Ok(config))))),
        ));
        let pane = app.focused();
        assert_ne!(pane.id, old);
        let vpn = pane.vpn.as_ref().expect("the pane has a VPN");
        assert!(vpn.shown().label.starts_with("VPN: office"));
        assert!(app.vpn.launch.is_none());
        // The helper's end of the socket is inheritable while its shell starts: a program
        // another thread (another test) starts in that moment keeps it open, and the missing
        // report then shows only when that program ends, at the latest after the report's
        // timeout.
        let until =
            std::time::Instant::now() + ns::REPORT_TIMEOUT + std::time::Duration::from_secs(5);
        while !matches!(vpn.phase.lock().as_deref(), Ok(Phase::Failed(_)))
            && std::time::Instant::now() < until
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(vpn.shown().label, "VPN: office · error");
        assert!(vpn.shown().details.contains("did not report back"));
        // "Turn off" gives a plain shell again.
        let id = app.focused().id;
        assert_eq!(app.vpn_menu_entry(id), Some(true));
        let _ = app.vpn_message(Msg::Off(id));
        assert!(app.focused().vpn.is_none());
    }

    #[test]
    fn the_helper_wraps_the_shell_while_a_launch_is_prepared() {
        let mut notices = Vec::new();
        let mut state = State::at(None, &mut notices);
        let plain = Shell::new("bash".into(), vec!["-l".into()]);
        assert!(!wrap(&state, Some(plain.clone())).1);
        let (_patina, helper) = SeqSocket::pair().unwrap();
        let fd = helper.as_raw_fd().to_string();
        state.launch = Some(Launch {
            helper,
            setup: "a=;r=;m=1420;d=;s=".into(),
        });
        let (wrapped, local) = wrap(&state, Some(plain));
        let wrapped = wrapped.unwrap();
        assert!(local);
        assert_eq!(
            wrapped.args[2..],
            [ns::ARG, &fd, "a=;r=;m=1420;d=;s=", "--", "bash", "-l"]
        );
    }
}
