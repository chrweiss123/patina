// SPDX-License-Identifier: GPL-3.0-or-later
//! SSH tunnels in the running application: the file `tunnels.toml` (read at start, saved after
//! a change on the settings page, read again after a hand edit), the hosts the settings page
//! offers, and the tunnels that run.
//!
//! A tunnel runs as `ssh -N` in a pane of its own, the console: a login, a password or a host key
//! question is answered there. It opens below the focused pane when the tunnel starts and hides
//! once the tunnel is active; hidden ("parked") it keeps running. Tunnels belong to the whole
//! application, not to a tab: closing the tab or window of a console hides it. A console never
//! joins a broadcast, plugins and rules never type into it, and it is never kept in the session
//! or the layouts. Nothing starts a tunnel but a click; quitting Patina stops them all.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::pages::Axis;
use crate::session::Shell;
use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::i18n::{count_text, fill, tr};
use crate::session::PaneId;
use crate::tunnel_list::{self, Msg};
use crate::tunnels::file as tunnel_file;
use crate::tunnels::status::{self, Phase, Reason};
use crate::tunnels::{argv, probe, Kind, Tunnel};
use crate::{
    config, connection, failures, focus, netwatch, palette_entries, policy, settings_tunnels,
    settings_ui, tabmenu, titlebar, updater, App, Message, Pane, Session, TermEvent,
};

/// How long the ssh of a tunnel must keep running after its login before it counts as active
/// when its port cannot be seen listening (remote tunnels: the port is on the other side).
const LOGIN_GRACE: Duration = if cfg!(test) {
    Duration::ZERO
} else {
    Duration::from_secs(2)
};
/// How long a tunnel asked to stop may take before its processes are killed.
const STOP_GRACE: Duration = Duration::from_secs(3);
/// How often a starting or stopping tunnel is looked at.
const TICK: Duration = Duration::from_millis(500);
/// The share of the split the pane above a console keeps.
const CONSOLE_RATIO: f32 = 0.72;
/// Lines of a console read for the reason of a failure.
const TAIL: usize = 30;
/// A look at the network older than this is no baseline for the next one (the housekeeping
/// timer stopped meanwhile).
const NET_BASELINE_MAX_AGE: Duration =
    Duration::from_secs(3 * crate::HOUSEKEEPING_INTERVAL.as_secs());

/// The tunnels that run (or failed and are still shown), and the consoles that are hidden.
#[derive(Default)]
pub(crate) struct Tunnels {
    /// By the key of the tunnel's name (`tunnels::name_key`).
    live: BTreeMap<String, Live>,
    /// Hidden consoles: their ssh keeps running.
    parked: Vec<Pane>,
    /// The question before quitting with running tunnels was answered with "Quit".
    pub(crate) quit_confirmed: bool,
    /// The network as it was last seen, and when (`None` while nothing is watched).
    net: Option<(Instant, netwatch::NetState)>,
    /// Tests: the fake ssh that is started instead of the real one. Without it nothing starts.
    #[cfg(test)]
    pub(crate) fake_ssh: Option<PathBuf>,
    /// Tests: what the socket table says about every listen port (`None`: it cannot be read).
    #[cfg(test)]
    pub(crate) fake_listening: Option<bool>,
}

/// A started tunnel.
pub(crate) struct Live {
    /// The tunnel as it was started (a change on the settings page applies at the next start).
    pub(crate) tunnel: Tunnel,
    /// Its console, in a tab or hidden; `None` once it is gone.
    pub(crate) pane: Option<PaneId>,
    pub(crate) phase: Phase,
    /// It was active once (an end then means the connection was lost).
    was_active: bool,
    /// When ssh said it logged in.
    logged_in: Option<Instant>,
    /// When it was asked to stop, and whether it was killed since.
    stop_sent: Option<Instant>,
    killed: bool,
    /// The last lines of its console when it failed.
    pub(crate) detail: Vec<String>,
    /// The pane that had the focus before the console took it.
    return_focus: Option<PaneId>,
    /// The network or a VPN went away while it ran: it may be broken.
    pub(crate) at_risk: Option<netwatch::Cause>,
    /// Reconnect was clicked while it ran: it starts again once it has stopped.
    restart_after_stop: bool,
}

impl Tunnels {
    /// Hidden consoles whose ssh holds a PTY (they count against the pane limit).
    pub(crate) fn parked_live(&self) -> usize {
        self.parked
            .iter()
            .filter(|pane| pane.session.has_process())
            .count()
    }

    /// Whether the hidden console `id` belongs here.
    pub(crate) fn owns(&self, id: PaneId) -> bool {
        self.parked.iter().any(|pane| pane.id == id)
    }

    /// The tunnel whose console is `id`.
    fn key_of(&self, id: PaneId) -> Option<String> {
        self.live
            .iter()
            .find(|(_, live)| live.pane == Some(id))
            .map(|(key, _)| key.clone())
    }

    /// The tunnel `name` while it is started (or failed and still shown).
    pub(crate) fn get(&self, name: &str) -> Option<&Live> {
        self.live.get(&crate::tunnels::name_key(name))
    }

    /// How many tunnels run (starting, active or stopping).
    pub(crate) fn running(&self) -> usize {
        self.live
            .values()
            .filter(|live| live.phase.is_running())
            .count()
    }

    /// Whether a tunnel is starting or stopping (the tick then runs).
    pub(crate) fn ticking(&self) -> bool {
        self.live
            .values()
            .any(|live| matches!(live.phase, Phase::Starting | Phase::Stopping))
    }
}

/// Ticks while a tunnel starts or stops.
pub(crate) fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::TunnelTick)
}

/// "listen → target" (or the listen address of a SOCKS tunnel), as shown in hints.
fn forward_text(tunnel: &Tunnel) -> String {
    match tunnel.target_text() {
        Some(target) => format!("{} → {}", tunnel.listen_text(), target),
        None => tunnel.listen_text(),
    }
}

/// The name of a tunnel for a hint (control characters made visible).
fn shown_name(tunnel: &Tunnel) -> String {
    crate::hosts::printable_max(tunnel.name.trim(), crate::tunnels::MAX_NAME_CHARS)
}

/// Reads `tunnels.toml` next to the config file (none without one: tests) into `settings` at
/// start; what is wrong with it becomes `notices`. The path to save to and watch.
pub(crate) fn load_at_start(
    config_path: Option<&Path>,
    settings: &mut config::Settings,
    notices: &mut Vec<String>,
) -> Option<PathBuf> {
    let path = config_path.map(tunnel_file::path_beside)?;
    match tunnel_file::reload_from(&path) {
        tunnel_file::Reload::Loaded(loaded) => {
            if let Some(line) = &loaded.log {
                log::warn!("{line}");
            }
            settings.tunnels = loaded.set;
            notices.extend(loaded.notices);
        }
        tunnel_file::Reload::Unusable(notice) => notices.push(notice),
        tunnel_file::Reload::Missing => {}
    }
    Some(path)
}

impl App {
    /// Writes `tunnels.toml`, like `save_rules` does for the rules.
    pub(crate) fn save_tunnels(&mut self) {
        let Some(path) = self.tunnels_file.path.clone() else {
            return;
        };
        if self.skip_save_if_edited(config::SavedFile::Tunnels) {
            return;
        }
        let omitted = tunnel_file::serialize_capped(&self.settings.tunnels).1;
        match tunnel_file::save(
            &path,
            &self.settings.tunnels,
            &mut self.tunnels_file.backups,
        ) {
            Ok(saved) => {
                self.tunnels_file.mark_saved();
                if omitted > 0 {
                    log::warn!("the tunnels file is full: {omitted} tunnel(s) were not written");
                    self.add_notice(count_text(
                        omitted,
                        "The tunnels file is full: 1 tunnel was not saved.",
                        "The tunnels file is full: {count} tunnels were not saved.",
                    ));
                }
                if let Some(notice) = saved.notice(config::SavedFile::Tunnels) {
                    self.add_notice(notice);
                }
            }
            Err(err) => {
                log::warn!("tunnels could not be saved: {}", err.log_reason());
                self.add_notice(err.notice(config::SavedFile::Tunnels));
            }
        }
    }

    /// Re-reads `tunnels.toml` if it was changed by someone else (hand edits). Running tunnels
    /// are not touched: a change applies when a tunnel is started again.
    pub(crate) fn reload_tunnels(&mut self) {
        let Some(path) = self.tunnels_file.take_change() else {
            return;
        };
        match tunnel_file::reload_from(&path) {
            // Deleted: the tunnels stay until the next save recreates the file.
            tunnel_file::Reload::Missing => {}
            tunnel_file::Reload::Unusable(notice) => self.add_notice(notice),
            tunnel_file::Reload::Loaded(loaded) => {
                if let Some(line) = &loaded.log {
                    log::warn!("{line}");
                }
                for notice in loaded.notices {
                    self.add_notice(notice);
                }
                if loaded.set != self.settings.tunnels {
                    self.settings.tunnels = loaded.set;
                    self.dialog_reload();
                }
            }
        }
    }

    /// The hand edit of `tunnels.toml` that a save found (see `skip_save_if_edited`).
    pub(crate) fn tunnels_edited_on_disk(&mut self) {
        log::info!(
            "the tunnels file changed on disk before a save; it is reloaded and the save is skipped"
        );
        self.reload_tunnels();
        self.add_notice(
            tr("The tunnels file was changed on disk and has been reloaded. Please repeat your change.")
                .to_owned(),
        );
    }

    /// Loads the ssh hosts of `~/.ssh/config` and the host lists for the Tunnels page, once
    /// each time the page is opened (in the background; never in tests).
    pub(crate) fn tunnel_hosts_task(&mut self) -> Task<Message> {
        let wanted = self
            .settings_dialog
            .as_mut()
            .is_some_and(|dialog| dialog.tunnels.take_hosts_wanted());
        if !wanted || cfg!(test) {
            return Task::none();
        }
        let config::Hosts {
            ssh_config, lists, ..
        } = self.settings.hosts;
        let hosts = settings_tunnels::ssh_hosts(self.inventory.rows(ssh_config, lists).0);
        Task::done(Message::Settings(settings_ui::Message::Tunnels(
            settings_tunnels::Msg::Hosts(hosts),
        )))
    }
}

// The tunnels that run.
impl App {
    /// A button of the tunnel list or of a console's bar (every start is a click).
    pub(crate) fn tunnel_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Close => return self.close_tunnel_list(),
            Msg::ShowAll => {
                if let Some(state) = self.w.tunnel_list.as_mut() {
                    state.host = None;
                    state.focus = focus::Ring::default();
                    focus::clear(focus::Scope::Tunnels);
                }
            }
            Msg::Settings => {
                let close = self.close_tunnel_list();
                self.open_settings();
                let page = self
                    .settings_message(settings_ui::Message::Select(settings_ui::Category::Tunnels));
                return Task::batch([close, page]);
            }
            // The console opens (a login may wait there): the list closes.
            Msg::Start(name) => {
                let close = self.close_tunnel_list_if_open();
                return Task::batch([close, self.start_tunnel(&name)]);
            }
            Msg::Reconnect(name) => {
                let close = self.close_tunnel_list_if_open();
                return Task::batch([close, self.reconnect_tunnel(&name)]);
            }
            Msg::Stop(name) => self.stop_tunnel(&crate::tunnels::name_key(&name)),
            Msg::Console(name) => {
                let close = self.close_tunnel_list_if_open();
                self.show_console(&crate::tunnels::name_key(&name));
                return close;
            }
            Msg::Hide(name) => self.hide_console(&crate::tunnels::name_key(&name)),
            Msg::Dismiss(name) => {
                let key = crate::tunnels::name_key(&name);
                if self
                    .tunnels
                    .live
                    .get(&key)
                    .is_some_and(|live| !live.phase.is_running())
                {
                    self.drop_console(&key);
                    self.tunnels.live.remove(&key);
                }
            }
        }
        Task::none()
    }

    /// Tells the Tunnels page of the open settings which tunnels run (a change applies to them
    /// at their next start).
    /// Gives every window the pills its header shows next to the meter, so the tab strip's
    /// geometry (`Win::strip`) makes the same room for them as the header does.
    pub(crate) fn sync_header_pills(&mut self) {
        let pills = (self.automatic_pill(), self.tunnel_pill());
        for win in self.windows_mut() {
            win.header_pills = pills;
        }
    }

    pub(crate) fn sync_tunnel_page(&mut self) {
        let Some(dialog) = self.settings_dialog.as_mut() else {
            return;
        };
        let running: Vec<String> = self
            .tunnels
            .live
            .iter()
            .filter(|(_, live)| live.phase.is_running())
            .map(|(key, _)| key.clone())
            .collect();
        if dialog.tunnels.running != running {
            dialog.tunnels.running = running;
        }
    }

    /// Reconnect: a failed tunnel starts again; one that runs (it may be broken after a network
    /// loss) is stopped and started again once it has stopped.
    fn reconnect_tunnel(&mut self, name: &str) -> Task<Message> {
        let key = crate::tunnels::name_key(name);
        let running = self
            .tunnels
            .live
            .get(&key)
            .is_some_and(|live| matches!(live.phase, Phase::Starting | Phase::Active));
        if !running {
            return self.start_tunnel(name);
        }
        if let Some(live) = self.tunnels.live.get_mut(&key) {
            live.restart_after_stop = true;
        }
        self.stop_tunnel(&key);
        // Its ssh was gone already: nothing to wait for.
        if self.tunnels.live.contains_key(&key) {
            Task::none()
        } else {
            self.start_tunnel(name)
        }
    }

    /// Whether the network is watched: while a tunnel starts or runs, or a host connection runs.
    pub(crate) fn net_watch_wanted(&self) -> bool {
        self.tunnels
            .live
            .values()
            .any(|live| matches!(live.phase, Phase::Starting | Phase::Active))
            || self.windows().any(|win| {
                win.tabs.iter().any(|tab| {
                    tab.panes
                        .iter()
                        .any(|(_, pane)| pane.launch.is_some() && pane.status.is_running())
                })
            })
    }

    /// Housekeeping: looks at the network in the background while it is watched (never in
    /// tests: they send `Message::NetProbed`). The first look is what later ones compare with.
    pub(crate) fn net_probe_task(&mut self) -> Task<Message> {
        if !self.net_watch_wanted() {
            self.tunnels.net = None;
            return Task::none();
        }
        if cfg!(test) {
            return Task::none();
        }
        let globs = self.settings.meter.vpn_interfaces.clone();
        let by_type = self.settings.meter.vpn_by_type;
        Task::perform(
            updater::blocking(move || netwatch::probe(&crate::meter::fs::RealFs, &globs, by_type)),
            |result| Message::NetProbed(result.ok()),
        )
    }

    /// A look at the network: when it or a VPN went away, the tunnels that start or run and the
    /// running host connections are marked as perhaps broken (each with Reconnect), and a hint
    /// says so. Nothing is restarted.
    pub(crate) fn net_probed(&mut self, state: netwatch::NetState) -> Task<Message> {
        self.net_probed_at(state, Instant::now())
    }

    /// [`App::net_probed`] at `now`. A look older than a few housekeeping rounds (the timer
    /// stopped meanwhile) is no baseline: the new one becomes it.
    fn net_probed_at(&mut self, state: netwatch::NetState, now: Instant) -> Task<Message> {
        let previous = self.tunnels.net.replace((now, state.clone()));
        let Some((_, old)) =
            previous.filter(|(at, _)| now.saturating_duration_since(*at) <= NET_BASELINE_MAX_AGE)
        else {
            return Task::none();
        };
        let Some(cause) = netwatch::lost(&old, &state) else {
            return Task::none();
        };
        self.suspect_shared_connections();
        let mut marked = 0;
        for live in self.tunnels.live.values_mut() {
            if matches!(live.phase, Phase::Starting | Phase::Active) {
                live.at_risk = Some(cause.clone());
                marked += 1;
            }
        }
        for win in self.windows_mut() {
            for tab in &mut win.tabs {
                for (_, pane) in tab.panes.iter_mut() {
                    // A serial console does not go over the network.
                    let networked = pane
                        .launch
                        .as_ref()
                        .is_some_and(|launch| launch.connect != crate::hosts::Connect::Serial);
                    if networked && pane.status.is_running() {
                        pane.net_warning = Some(cause.clone());
                        pane.cache.clear();
                        marked += 1;
                    }
                }
            }
        }
        if marked > 0 {
            log::warn!("the network or a VPN went away; {marked} connection(s) marked");
            let text = cause.text(&self.settings.meter.vpn_names);
            self.show_toast(fill(
                tr("{cause} SSH tunnels and connections may be broken."),
                &[("cause", &text)],
            ));
        }
        Task::none()
    }

    /// Opens the list of the tunnels, of those over `host` when it is given.
    pub(crate) fn open_tunnel_list(&mut self, host: Option<String>) -> Task<Message> {
        if !self.tunnels_on() {
            return Task::none();
        }
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(focus::Scope::Tunnels);
        self.w.tunnel_list = Some(tunnel_list::State::new(host));
        self.release_if_text_focused()
    }

    fn close_tunnel_list(&mut self) -> Task<Message> {
        self.w.tunnel_list = None;
        focus::clear(focus::Scope::Tunnels);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    fn close_tunnel_list_if_open(&mut self) -> Task<Message> {
        if self.w.tunnel_list.is_some() {
            self.close_tunnel_list()
        } else {
            Task::none()
        }
    }

    /// Keys while the tunnel list is open.
    pub(crate) fn tunnel_list_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some(state) = self.w.tunnel_list.as_mut() else {
            return Task::none();
        };
        match tunnel_list::key(state, key, modifiers) {
            Some(message) => self.tunnel_message(message),
            None => Task::none(),
        }
    }

    /// Why the tunnel cannot start now (the policy, a problem of its settings), if it cannot.
    fn start_refusal(tunnel: &Tunnel) -> Option<String> {
        crate::tunnels::allowed::check(policy::current(), tunnel.kind, &tunnel.bind)
            .err()
            .map(|refusal| refusal.message())
            .or_else(|| tunnel.problem.as_ref().map(|problem| problem.message()))
    }

    /// The rows of the tunnel list: the tunnels of the settings (over `host` only, when it is
    /// given), then those that run but are no longer in the settings.
    pub(crate) fn tunnel_rows(&self, host: Option<&str>) -> Vec<tunnel_list::Row> {
        let wanted =
            |tunnel: &Tunnel| host.is_none_or(|host| tunnel_list::same_host(&tunnel.host, host));
        let row = |tunnel: &Tunnel, orphan: bool| {
            let live = self.tunnels.get(&tunnel.name);
            let at_risk = live
                .filter(|live| matches!(live.phase, Phase::Starting | Phase::Active))
                .and_then(|live| live.at_risk.as_ref());
            let reason = match live.map(|live| &live.phase) {
                Some(Phase::Failed(reason)) => Some(reason.text()),
                Some(_) => at_risk.map(|cause| {
                    fill(
                        tr("{cause} The tunnel may be broken."),
                        &[("cause", &cause.text(&self.settings.meter.vpn_names))],
                    )
                }),
                None => Self::start_refusal(tunnel),
            };
            tunnel_list::Row {
                name: tunnel.name.clone(),
                summary: tunnel.summary(),
                shown: tunnel_list::Shown::of(live.map(|live| &live.phase)),
                reason,
                detail: live
                    .filter(|live| matches!(live.phase, Phase::Failed(_)))
                    .map(|live| live.detail.clone())
                    .unwrap_or_default(),
                startable: Self::start_refusal(tunnel).is_none(),
                console: live
                    .and_then(|live| live.pane)
                    .is_some_and(|id| self.tunnel_pane(id).is_some()),
                orphan,
                at_risk: at_risk.is_some(),
            }
        };
        let mut rows: Vec<tunnel_list::Row> = self
            .settings
            .tunnels
            .list
            .iter()
            .filter(|tunnel| wanted(tunnel))
            .map(|tunnel| row(tunnel, false))
            .collect();
        rows.extend(
            self.tunnels
                .live
                .values()
                .filter(|live| self.settings.tunnels.get(&live.tunnel.name).is_none())
                .filter(|live| wanted(&live.tunnel))
                .map(|live| row(&live.tunnel, true)),
        );
        rows
    }

    /// The tunnels pill of the header bar: while tunnels are allowed and there are any.
    pub(crate) fn tunnel_pill(&self) -> Option<titlebar::TunnelPill> {
        if !self.tunnels_on()
            || !crate::tunnels::allowed::any(policy::current())
            || (self.settings.tunnels.list.is_empty() && self.tunnels.live.is_empty())
        {
            return None;
        }
        let phases = || self.tunnels.live.values().map(|live| &live.phase);
        let orphans = self
            .tunnels
            .live
            .values()
            .filter(|live| self.settings.tunnels.get(&live.tunnel.name).is_none())
            .count();
        Some(titlebar::TunnelPill {
            active: phases().filter(|phase| **phase == Phase::Active).count(),
            total: self.settings.tunnels.list.len() + orphans,
            alert: self.tunnels.live.values().any(|live| {
                matches!(live.phase, Phase::Failed(_))
                    || (live.at_risk.is_some() && live.phase.is_running())
            }),
            starting: phases().any(|phase| matches!(phase, Phase::Starting | Phase::Stopping)),
        })
    }

    /// The tunnels as the command palette offers them (none while the policy allows none).
    pub(crate) fn palette_tunnels(&self) -> Vec<palette_entries::TunnelInfo> {
        if !self.tunnels_on() || !crate::tunnels::allowed::any(policy::current()) {
            return Vec::new();
        }
        self.settings
            .tunnels
            .list
            .iter()
            .take(crate::tunnels::MAX_TUNNELS)
            .map(|tunnel| palette_entries::TunnelInfo {
                name: tunnel.name.clone(),
                summary: tunnel.summary(),
                shown: tunnel_list::Shown::of(
                    self.tunnels.get(&tunnel.name).map(|live| &live.phase),
                ),
                allowed: Self::start_refusal(tunnel).is_none(),
            })
            .collect()
    }

    /// The pane the context menu offers "SSH tunnels…" for: while tunnels are allowed and some
    /// are set up.
    pub(crate) fn tunnel_menu_entry(&self, id: PaneId) -> Option<PaneId> {
        (self.tunnels_on()
            && crate::tunnels::allowed::any(policy::current())
            && !self.settings.tunnels.list.is_empty())
        .then_some(id)
    }

    /// "SSH tunnels…" of the context menu: the list of the tunnels over the pane's host when
    /// it is a host pane with some, else of all.
    pub(crate) fn open_tunnels_for_pane(&mut self, id: PaneId) -> Task<Message> {
        let host = self
            .any_pane(id)
            .and_then(|pane| pane.launch.as_ref())
            .map(|launch| launch.host.clone())
            .filter(|host| {
                self.settings
                    .tunnels
                    .list
                    .iter()
                    .any(|tunnel| tunnel_list::same_host(&tunnel.host, host))
            });
        self.open_tunnel_list(host)
    }

    /// Before Patina ends while tunnels run: the question, unless it was answered already.
    /// `tabs`: the tabs whose closing ends Patina (none: the window closes); `ended`: those of
    /// them whose shell ended (Cancel gives them a new one).
    pub(crate) fn tunnel_quit_guard(
        &mut self,
        tabs: Vec<titlebar::TabId>,
        ended: Vec<titlebar::TabId>,
    ) -> Option<Task<Message>> {
        let running = self.tunnels.running();
        if running == 0 || self.tunnels.quit_confirmed {
            return None;
        }
        let mut pending = tabmenu::PendingClose::new(tabs, tabmenu::CloseWhy::Tunnels(running));
        pending.ended = ended;
        Some(self.ask_close(pending))
    }

    /// R or Enter in the console of a tunnel that failed: R starts it again, Enter and Escape
    /// close the console (the tunnel stays in the list as failed).
    pub(crate) fn tunnel_console_key(
        &mut self,
        name: &str,
        status: connection::Status,
        key: &Key,
        modifiers: Modifiers,
    ) -> Task<Message> {
        match connection::key_command(status, key, modifiers) {
            connection::KeyCommand::Reconnect => self.start_tunnel(name),
            connection::KeyCommand::Close => {
                let id = self.focused().id;
                let task = self.tunnel_message(Msg::Dismiss(name.to_owned()));
                // A console that could not be taken out (the last pane of its tab) closes.
                if self.focused().id == id {
                    return Task::batch([task, self.close_pane(self.tab().focus())]);
                }
                task
            }
            connection::KeyCommand::Connect | connection::KeyCommand::Nothing => Task::none(),
        }
    }

    /// Starts the tunnel `name` of the settings (only ever after a click): its console opens
    /// below the focused pane and gets the focus. One that runs already is left alone; one that
    /// cannot start is shown as failed, with the reason.
    pub(crate) fn start_tunnel(&mut self, name: &str) -> Task<Message> {
        // Every start goes through here (list, palette, reconnect, restart): none while off.
        if !self.tunnels_on() {
            return Task::none();
        }
        let key = crate::tunnels::name_key(name);
        let Some(tunnel) = self.settings.tunnels.get(name).cloned() else {
            return Task::none();
        };
        if self
            .tunnels
            .live
            .get(&key)
            .is_some_and(|live| live.phase.is_running())
        {
            return Task::none();
        }
        // The console of the failed start before goes.
        self.drop_console(&key);
        self.tunnels.live.remove(&key);
        // The engine decides (and logs); the command builder checks the same policy again.
        let engine_ok = crate::rights_app::allowed("tunnel.start", Some(tunnel.kind.id()))
            && crate::rights_app::allowed(
                "tunnel.listen",
                Some(&crate::tunnels::allowed::bind_resource(&tunnel.bind)),
            );
        if !engine_ok {
            let refusal =
                crate::tunnels::allowed::check(policy::current(), tunnel.kind, &tunnel.bind)
                    .err()
                    .map_or_else(
                        || tr("The system policy does not allow SSH tunnels.").to_owned(),
                        |refusal| refusal.message(),
                    );
            return self.tunnel_not_started(key, tunnel, Reason::Refused(refusal));
        }
        let (program, args) = match argv::command(&tunnel, policy::current()) {
            Ok(command) => command,
            Err(refusal) => {
                return self.tunnel_not_started(key, tunnel, Reason::Refused(refusal.message()))
            }
        };
        if let Some(reason) = self.listen_problem(&tunnel) {
            return self.tunnel_not_started(key, tunnel, reason);
        }
        // Tests start the fake ssh, never the real one.
        #[cfg(test)]
        let program = match &self.tunnels.fake_ssh {
            Some(fake) => {
                let _ = program;
                fake.display().to_string()
            }
            None => {
                let reason = Reason::NotStarted("no fake ssh in this test".to_owned());
                return self.tunnel_not_started(key, tunnel, reason);
            }
        };
        // Its ssh holds a PTY like a pane: the same limit (see `recovery_app.rs`).
        if self.pane_limit_reached() {
            let reason = Reason::NotStarted(fill(
                tr("There are already {count} panes, the most possible here."),
                &[("count", &self.live_pane_count().to_string())],
            ));
            return self.tunnel_not_started(key, tunnel, reason);
        }
        let size = crate::half_grid(&self.focused().session, Axis::Horizontal);
        let id = self.next_id;
        let session = match Session::start(
            id,
            Some(Shell::new(program, args)),
            None,
            size,
            crate::cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
            &[],
        ) {
            Ok(session) => session,
            Err(error) => {
                let reason = Reason::NotStarted(error.to_string());
                return self.tunnel_not_started(key, tunnel, reason);
            }
        };
        self.next_id += 1;
        let mut pane = Pane::new(id, session);
        pane.name = crate::panename::sanitize_name(&fill(
            tr("Tunnel “{name}”"),
            &[("name", &shown_name(&tunnel))],
        ));
        pane.launched = true;
        pane.tunnel = Some(tunnel.name.clone());
        let return_focus = Some(self.focused().id);
        log::info!("tunnel started ({})", tunnel.kind.id());
        self.insert_console(pane);
        self.tunnels.live.insert(
            key,
            Live {
                tunnel,
                pane: Some(id),
                phase: Phase::Starting,
                was_active: false,
                logged_in: None,
                stop_sent: None,
                killed: false,
                detail: Vec::new(),
                return_focus,
                at_risk: None,
                restart_after_stop: false,
            },
        );
        Task::none()
    }

    /// Why a local or SOCKS tunnel cannot listen where it should: another running tunnel or
    /// another program listens there, or the address is not one of this computer. A remote
    /// tunnel listens on the other side, which is not checked.
    fn listen_problem(&self, tunnel: &Tunnel) -> Option<Reason> {
        if tunnel.kind == Kind::Remote {
            return None;
        }
        let bind = crate::tunnels::parse_bind(&tunnel.bind)?;
        let clash = self.tunnels.live.values().find(|live| {
            let other = &live.tunnel;
            live.phase.is_running()
                && other.kind != Kind::Remote
                && other.listen == tunnel.listen
                // ssh's IPv6 listeners are IPv6 only: a wildcard clashes only within its family.
                && crate::tunnels::parse_bind(&other.bind).is_some_and(|other| {
                    other == bind
                        || (other.is_ipv4() == bind.is_ipv4()
                            && (other.is_unspecified() || bind.is_unspecified()))
                })
        });
        if let Some(live) = clash {
            return Some(Reason::InUseByTunnel(live.tunnel.name.clone()));
        }
        match probe::port_free(bind, tunnel.listen) {
            probe::PortCheck::Free => None,
            // The check binds `::` for both families; ssh binds it for IPv6 only, so an IPv4
            // program on the port is no clash. A real one is reported by ssh (port busy).
            probe::PortCheck::InUse if bind.is_ipv6() && bind.is_unspecified() => None,
            probe::PortCheck::InUse => Some(Reason::PortBusy(tunnel.listen_text())),
            probe::PortCheck::Privileged => Some(Reason::PortPrivileged(tunnel.listen)),
            probe::PortCheck::NotLocal => Some(Reason::AddressNotLocal(
                crate::hosts::printable_max(&tunnel.bind, 64),
            )),
            probe::PortCheck::Other(error) => Some(Reason::NotStarted(error)),
        }
    }

    /// A tunnel that could not start: shown as failed, with a hint.
    fn tunnel_not_started(&mut self, key: String, tunnel: Tunnel, reason: Reason) -> Task<Message> {
        log::info!("a tunnel could not start ({})", tunnel.kind.id());
        self.show_toast(fill(
            tr("Tunnel “{name}” failed: {reason}"),
            &[("name", &shown_name(&tunnel)), ("reason", &reason.text())],
        ));
        self.tunnels.live.insert(
            key,
            Live {
                tunnel,
                pane: None,
                phase: Phase::Failed(reason),
                was_active: false,
                logged_in: None,
                stop_sent: None,
                killed: false,
                detail: Vec::new(),
                return_focus: None,
                at_risk: None,
                restart_after_stop: false,
            },
        );
        Task::none()
    }

    /// Asks the tunnel `key` to stop (its processes get SIGTERM, SIGKILL after `STOP_GRACE`);
    /// a failed one is forgotten.
    pub(crate) fn stop_tunnel(&mut self, key: &str) {
        let Some(live) = self.tunnels.live.get(key) else {
            return;
        };
        match live.phase {
            Phase::Starting | Phase::Active => {}
            Phase::Stopping => {
                // The last click was Stop: no restart after a Reconnect's stop.
                if let Some(live) = self.tunnels.live.get_mut(key) {
                    live.restart_after_stop = false;
                }
                return;
            }
            Phase::Failed(_) => {
                self.drop_console(key);
                self.tunnels.live.remove(key);
                return;
            }
        }
        let signalled = live
            .pane
            .and_then(|id| self.tunnel_pane(id))
            .is_some_and(|pane| pane.session.signal_group(libc::SIGTERM));
        if !signalled {
            // Its ssh is gone already (its end is on the way, or the console is gone).
            if live.pane.and_then(|id| self.tunnel_pane(id)).is_none() {
                self.tunnels.live.remove(key);
                return;
            }
        }
        log::info!("tunnel stopping");
        if let Some(live) = self.tunnels.live.get_mut(key) {
            live.phase = Phase::Stopping;
            live.stop_sent = Some(Instant::now());
        }
    }

    /// Asks every tunnel to stop, as their "Stop" buttons do (the module went off): the timer
    /// runs until they are gone, and kills one that does not end in time.
    pub(crate) fn stop_tunnels_gently(&mut self) {
        let keys: Vec<String> = self.tunnels.live.keys().cloned().collect();
        for key in keys {
            self.stop_tunnel(&key);
        }
    }

    /// Stops every tunnel at once (Patina ends): their process groups get SIGTERM, and the
    /// consoles' terminals hang up when they are dropped.
    pub(crate) fn stop_all_tunnels(&mut self) {
        let mut count = 0;
        for live in self.tunnels.live.values() {
            if !live.phase.is_running() {
                continue;
            }
            if let Some(pane) = live.pane.and_then(|id| self.tunnel_pane(id)) {
                if pane.session.signal_group(libc::SIGTERM) {
                    count += 1;
                }
            }
        }
        if count > 0 {
            log::info!("{count} tunnel(s) stopped");
        }
        self.tunnels.live.clear();
        self.tunnels.parked.clear();
    }

    /// Looks at the tunnels that start or stop: one whose port listens, or whose ssh logged in
    /// a moment ago and still runs, is active; one that does not stop in time is killed.
    pub(crate) fn tunnel_tick(&mut self) -> Task<Message> {
        let now = Instant::now();
        let keys: Vec<String> = self.tunnels.live.keys().cloned().collect();
        for key in keys {
            let Some(live) = self.tunnels.live.get(&key) else {
                continue;
            };
            let Some(pane) = live.pane.and_then(|id| self.tunnel_pane(id)) else {
                continue;
            };
            // Its end is on the way.
            if pane.session.exit().is_some() {
                continue;
            }
            match live.phase {
                Phase::Starting => {
                    // A local or SOCKS tunnel is up when its port listens; the login line counts
                    // only when the socket table cannot be read, and for remote tunnels (their
                    // port is on the other side). Known limit: any program listening on the
                    // port counts (the socket is not matched to this ssh).
                    let listening = self.tunnel_listening(&live.tunnel);
                    let jumps: Vec<String> = live
                        .tunnel
                        .jump
                        .iter()
                        .filter_map(|hop| crate::tunnels::parse_hop(hop))
                        .map(|hop| hop.host)
                        .collect();
                    let logged_in = live.logged_in.or_else(|| {
                        status::authenticated(&pane.session.tail_lines(TAIL), &jumps).then_some(now)
                    });
                    let after_login =
                        logged_in.is_some_and(|at| now.duration_since(at) >= LOGIN_GRACE);
                    let up = listening.unwrap_or(after_login);
                    if let Some(live) = self.tunnels.live.get_mut(&key) {
                        live.logged_in = logged_in;
                    }
                    if up {
                        self.tunnel_active(&key);
                    }
                }
                Phase::Stopping => {
                    let late = !live.killed
                        && live
                            .stop_sent
                            .is_some_and(|sent| now.duration_since(sent) >= STOP_GRACE);
                    if late {
                        pane.session.signal_group(libc::SIGKILL);
                        log::warn!("a tunnel did not stop in time and was killed");
                        if let Some(live) = self.tunnels.live.get_mut(&key) {
                            live.killed = true;
                        }
                    }
                }
                Phase::Active | Phase::Failed(_) => {}
            }
        }
        Task::none()
    }

    /// Whether the port of the local or SOCKS `tunnel` listens (`None`: a remote tunnel, or the
    /// socket table cannot be read).
    fn tunnel_listening(&self, tunnel: &Tunnel) -> Option<bool> {
        if tunnel.kind == Kind::Remote {
            return None;
        }
        let bind = crate::tunnels::parse_bind(&tunnel.bind)?;
        #[cfg(test)]
        {
            let _ = bind;
            self.tunnels.fake_listening
        }
        #[cfg(not(test))]
        probe::listening(&crate::meter::fs::RealFs, bind, tunnel.listen)
    }

    /// The tunnel `key` is up: a hint says so, its console hides and the focus goes back to
    /// where it was.
    fn tunnel_active(&mut self, key: &str) {
        let Some(live) = self.tunnels.live.get_mut(key) else {
            return;
        };
        live.phase = Phase::Active;
        live.was_active = true;
        // A network loss seen while it started came before it was up: no longer at risk.
        live.at_risk = None;
        let (tunnel, back, console) = (live.tunnel.clone(), live.return_focus.take(), live.pane);
        // The focus goes back only if it is still in the console (the user may have moved on).
        let had_focus = console.is_some_and(|id| self.focused().id == id);
        log::info!("tunnel active ({})", tunnel.kind.id());
        self.show_toast(fill(
            tr("Tunnel “{name}” is active: {forward}"),
            &[
                ("name", &shown_name(&tunnel)),
                ("forward", &forward_text(&tunnel)),
            ],
        ));
        self.hide_console(key);
        if let Some(handle) = back
            .filter(|_| had_focus)
            .and_then(|id| self.visible_handle(id))
        {
            self.set_focus(handle);
        }
    }

    /// The handle of the pane `id` in the visible tab of the acting window.
    fn visible_handle(&self, id: PaneId) -> Option<PaneId> {
        self.tab()
            .panes
            .iter()
            .find(|(_, pane)| pane.id == id)
            .map(|(handle, _)| handle)
    }

    /// An event of a console: the hidden ones are handled here (nothing draws them), the end
    /// of every console too. `None`: an event of another pane, or one a console in a tab gets
    /// like any pane.
    pub(crate) fn tunnel_term_event(
        &mut self,
        id: PaneId,
        event: &TermEvent,
    ) -> Option<Task<Message>> {
        let parked = self.tunnels.owns(id);
        let key = self.tunnels.key_of(id);
        if !parked && key.is_none() {
            return None;
        }
        match event {
            TermEvent::Exit(code) => Some(self.console_exited(id, key, *code)),
            TermEvent::Wakeup if parked => {
                let dead = self
                    .tunnels
                    .parked
                    .iter()
                    .find(|pane| pane.id == id)
                    .is_some_and(|pane| {
                        pane.session.wakeup_handled();
                        pane.session.take_dead_loop()
                    });
                Some(if dead {
                    self.console_exited(id, key, None)
                } else {
                    Task::none()
                })
            }
            TermEvent::PtyWrite(text) if parked => {
                if let Some(pane) = self.tunnels.parked.iter().find(|pane| pane.id == id) {
                    pane.session.write_answer(text.clone().into_bytes());
                }
                Some(Task::none())
            }
            _ if parked => Some(Task::none()),
            _ => None,
        }
    }

    /// The ssh of the console `id` ended (`key`: its tunnel). A tunnel asked to stop is gone, with
    /// its console; any other is failed, with the reason from what its console showed last. A
    /// console in a tab stays there with that text; a hidden one is dropped at the plain end that
    /// follows the exit code (its last lines are kept with the tunnel).
    fn console_exited(
        &mut self,
        id: PaneId,
        key: Option<String>,
        code: Option<i32>,
    ) -> Task<Message> {
        let Some(key) = key else {
            // A hidden console whose tunnel is gone.
            self.tunnels.parked.retain(|pane| pane.id != id);
            return Task::none();
        };
        let Some(live) = self.tunnels.live.get(&key) else {
            return Task::none();
        };
        if live.phase == Phase::Stopping {
            log::info!("tunnel stopped");
            let restart = live.restart_after_stop.then(|| live.tunnel.name.clone());
            self.drop_console(&key);
            self.tunnels.live.remove(&key);
            // Reconnect after a network loss: started again (the click was the start).
            return match restart {
                Some(name) => self.start_tunnel(&name),
                None => Task::none(),
            };
        }
        let (tail, recorded) = match self.tunnel_pane(id) {
            Some(pane) => (
                failures::clean_tail(pane.session.tail_lines(TAIL)),
                pane.session.exit().flatten(),
            ),
            None => (Vec::new(), None),
        };
        let code = code.or(recorded);
        let reason = status::classify(&tail, code, live.was_active, &live.tunnel.listen_text());
        let first = live.phase.is_running();
        let tunnel = live.tunnel.clone();
        let was_active = live.was_active;
        let mut detail: Vec<String> = tail
            .iter()
            .filter(|line| !line.is_empty())
            .cloned()
            .collect();
        let excess = detail.len().saturating_sub(failures::TAIL_LINES);
        detail.drain(..excess);
        if let Some(live) = self.tunnels.live.get_mut(&key) {
            // The plain end that follows the exit code only brings the last output.
            if first || !detail.is_empty() {
                live.detail = detail;
                live.phase = Phase::Failed(reason.clone());
            }
        }
        // A console in a tab shows that it ended: R starts the tunnel again, Enter closes it.
        if first && !self.tunnels.owns(id) {
            if let Some(pane) = self.any_pane_mut(id) {
                pane.status = connection::Status::Ended { code };
                pane.cache.clear();
            }
        }
        if first {
            log::warn!("a tunnel ended ({})", tunnel.kind.id());
            self.show_toast(if was_active {
                fill(
                    tr("Tunnel “{name}” lost its connection."),
                    &[("name", &shown_name(&tunnel))],
                )
            } else {
                fill(
                    tr("Tunnel “{name}” failed: {reason}"),
                    &[("name", &shown_name(&tunnel)), ("reason", &reason.text())],
                )
            });
        }
        // A hidden console is not needed once its last output is read (the plain end after the
        // exit code): its text is kept.
        if !first && self.tunnels.owns(id) {
            self.tunnels.parked.retain(|pane| pane.id != id);
            if let Some(live) = self.tunnels.live.get_mut(&key) {
                live.pane = None;
            }
        }
        Task::none()
    }

    /// The console `id`, hidden or in a tab of any window.
    fn tunnel_pane(&self, id: PaneId) -> Option<&Pane> {
        self.tunnels
            .parked
            .iter()
            .find(|pane| pane.id == id)
            .or_else(|| self.any_pane(id))
    }

    /// Puts `console` below the focused pane of the visible tab and focuses it (never into a
    /// broadcast).
    fn insert_console(&mut self, console: Pane) {
        let tab = self.tab_mut();
        if tab.panes.maximized().is_some() {
            tab.panes.restore();
        }
        let focus = tab.focus();
        let handle = console.id;
        if tab
            .panes
            .split_ratio(Axis::Horizontal, focus, handle, console, CONSOLE_RATIO)
            .is_ok()
        {
            tab.panes.iter().for_each(|(_, pane)| pane.cache.clear());
            self.set_focus(handle);
        }
    }

    /// Shows the hidden console of the tunnel `key` below the focused pane; one in a tab of
    /// this window gets the focus, one in another window moves here.
    fn show_console(&mut self, key: &str) {
        let Some(id) = self.tunnels.live.get(key).and_then(|live| live.pane) else {
            return;
        };
        if let Some(at) = self.tunnels.parked.iter().position(|pane| pane.id == id) {
            let console = self.tunnels.parked.remove(at);
            console.session.wakeup_handled();
            console.cache.clear();
            let back = Some(self.focused().id);
            if let Some(live) = self.tunnels.live.get_mut(key) {
                live.return_focus = back;
            }
            self.insert_console(console);
        } else if let Some((index, handle)) = self.locate(id) {
            self.select_tab(index);
            self.set_focus(handle);
        } else if let Some(console) = self.take_console(id) {
            // In a tab of another window: it moves here, as a hidden one would.
            let back = Some(self.focused().id);
            if let Some(live) = self.tunnels.live.get_mut(key) {
                live.return_focus = back;
            }
            console.cache.clear();
            self.insert_console(console);
        }
    }

    /// Hides the console of the tunnel `key` (its ssh keeps running).
    fn hide_console(&mut self, key: &str) {
        let Some(id) = self.tunnels.live.get(key).and_then(|live| live.pane) else {
            return;
        };
        if let Some(console) = self.take_console(id) {
            self.tunnels.parked.push(console);
        }
    }

    /// Drops the console of the tunnel `key`, hidden or in a tab (a running ssh hangs up).
    fn drop_console(&mut self, key: &str) {
        let Some(id) = self
            .tunnels
            .live
            .get_mut(key)
            .and_then(|live| live.pane.take())
        else {
            return;
        };
        self.tunnels.parked.retain(|pane| pane.id != id);
        drop(self.take_console(id));
    }

    /// Takes the console `id` out of the tab it is in, in any window (never the last pane of a
    /// tab: that one stays).
    fn take_console(&mut self, id: PaneId) -> Option<Pane> {
        let key = self.owner_of(id)?;
        let back = self.w.key;
        if !self.make_acting(key) {
            return None;
        }
        let taken = self
            .locate(id)
            .and_then(|(index, handle)| self.take_pane_here(index, handle));
        self.make_acting(back);
        taken
    }

    /// Takes pane `handle` out of tab `index` of the acting window, unless it is the tab's last.
    fn take_pane_here(&mut self, index: usize, handle: PaneId) -> Option<Pane> {
        let tab = self.w.tabs.get_mut(index)?;
        if tab.panes.len() <= 1 {
            return None;
        }
        let (pane, _) = tab.panes.close(handle)?;
        tab.panes.iter().for_each(|(_, pane)| pane.cache.clear());
        Some(pane)
    }

    /// Before pane `handle` of tab `index` closes: a running tunnel's console is hidden
    /// instead (`true`), and consoles that would be left alone in the tab are hidden first.
    pub(crate) fn tunnel_before_close(&mut self, index: usize, handle: PaneId) -> bool {
        let Some(tab) = self.w.tabs.get(index) else {
            return false;
        };
        let running = |pane: &Pane| {
            pane.is_tunnel()
                && self
                    .tunnels
                    .key_of(pane.id)
                    .and_then(|key| self.tunnels.live.get(&key))
                    .is_some_and(|live| live.phase.is_running())
        };
        let running_console = tab.panes.get(handle).is_some_and(running);
        // A console of a tunnel that is not running closes: the tunnel forgets it.
        let ended_console = tab
            .panes
            .get(handle)
            .filter(|pane| pane.is_tunnel() && !running(pane))
            .map(|pane| pane.id);
        let lone_consoles = tab.panes.len() > 1
            && tab.panes.get(handle).is_some_and(|pane| !pane.is_tunnel())
            && tab
                .panes
                .iter()
                .filter(|(other, _)| *other != handle)
                .all(|(_, pane)| pane.is_tunnel());
        if running_console {
            if let Some(console) = self.take_pane_here(index, handle) {
                self.tunnels.parked.push(console);
                return true;
            }
        }
        if let Some(key) = ended_console.and_then(|id| self.tunnels.key_of(id)) {
            if let Some(live) = self.tunnels.live.get_mut(&key) {
                live.pane = None;
            }
        }
        if lone_consoles {
            self.park_consoles(index);
        }
        false
    }

    /// Hides the consoles of tab `index` of the acting window (it closes, or moves away): the
    /// tunnels run on. A console that is the tab's last pane cannot be taken out; it goes with
    /// the tab, and so does its tunnel.
    pub(crate) fn park_consoles(&mut self, index: usize) {
        loop {
            let Some(tab) = self.w.tabs.get(index) else {
                return;
            };
            let Some(handle) = tab
                .panes
                .iter()
                .find(|(_, pane)| pane.is_tunnel())
                .map(|(handle, _)| handle)
            else {
                return;
            };
            let id = tab.panes.get(handle).map(|pane| pane.id);
            match self.take_pane_here(index, handle) {
                Some(console) => {
                    // A console of a tunnel that is gone has nothing to show.
                    if self.tunnels.key_of(console.id).is_some() {
                        self.tunnels.parked.push(console);
                    }
                }
                None => {
                    if let Some(key) = id.and_then(|id| self.tunnels.key_of(id)) {
                        log::info!("a tunnel ends with the last pane of its tab");
                        self.tunnels.live.remove(&key);
                    }
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use crate::test_dir::TempDir;
    use crate::tunnels::file as tunnel_file;
    use crate::{test_env, Message};

    const EXAMPLE: &str = include_str!("../../../fuzz/corpus/tunnels_toml/basic-seed");

    #[test]
    fn the_file_is_read_at_start_saved_after_a_change_and_reloaded_after_a_hand_edit() {
        let dir = TempDir::new();
        let config_file = dir.0.join("patina").join("config.toml");
        std::fs::create_dir_all(config_file.parent().unwrap()).unwrap();
        let file = tunnel_file::path_beside(&config_file);
        std::fs::write(&file, EXAMPLE).unwrap();
        let mut app = test_env::app_with_config(&dir.0);
        assert_eq!(app.tunnels_file.path.as_deref(), Some(file.as_path()));
        assert_eq!(app.settings.tunnels.list.len(), 3);
        assert_eq!(app.settings.tunnels.list[0].name, "Postgres prod");
        // A change from the settings page is written, private.
        let mut settings = app.settings.clone();
        settings.tunnels.list[1].listen = 1081;
        let _ = app.update(Message::settings_changed(settings));
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("listen = 1081"), "{written}");
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // Nothing of it in the config file.
        assert!(!config_file.exists());
        // Our own write is not read again as an outside change.
        let before = app.settings.clone();
        app.reload_tunnels();
        assert_eq!(app.settings, before);
        // A hand edit is read again by the poll.
        std::fs::write(
            &file,
            "[[tunnel]]\nname = \"By hand\"\nkind = \"socks\"\nhost = \"h\"\nlisten = 1080\n",
        )
        .unwrap();
        app.tunnels_file.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.settings.tunnels.list.len(), 1);
        assert_eq!(app.settings.tunnels.list[0].name, "By hand");
        // A broken file keeps the tunnels and says so.
        std::fs::write(&file, "nonsense\n").unwrap();
        app.tunnels_file.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.settings.tunnels.list[0].name, "By hand");
        assert!(
            app.notices.iter().any(|n| n.contains("tunnels file")),
            "{:?}",
            app.notices
        );
    }

    // The tunnels that run, with a fake ssh (never the real one, never the network).

    use std::net::TcpListener;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use super::Msg;
    use crate::session::PaneId;
    use crate::tunnels::status::{Phase, Reason};
    use crate::tunnels::{argv, check_set, Kind, Tunnel};
    use crate::{App, TermEvent};

    /// Records its arguments next to itself, then acts by the host (the last argument).
    const FAKE_SSH: &str = r#"#!/bin/sh
out="$(dirname "$0")/args"; : > "$out"
for a in "$@"; do printf '%s\n' "$a" >> "$out"; done
for a in "$@"; do host="$a"; done
case "$host" in
  auth-fail) echo "tester@auth-fail: Permission denied (publickey)." >&2; exit 255 ;;
  no-such) echo "ssh: Could not resolve hostname no-such: Name or service not known" >&2; exit 255 ;;
  quiet) exec sleep 600 ;;
  *) echo "Authenticated to $host ([127.0.0.1]:22) using \"publickey\"." >&2; exec sleep 600 ;;
esac
"#;

    fn fake_ssh(dir: &Path) -> std::path::PathBuf {
        let path = dir.join("ssh");
        std::fs::write(&path, FAKE_SSH).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn tunnel(name: &str, kind: Kind, host: &str, listen: u16) -> Tunnel {
        let target = kind.has_target();
        Tunnel {
            name: name.to_owned(),
            kind,
            host: host.to_owned(),
            listen,
            target: target.then(|| "db.internal".to_owned()),
            target_port: target.then_some(5432),
            ..Tunnel::default()
        }
    }

    /// A port of 127.0.0.1 that was free a moment ago.
    fn free_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    }

    /// An application with these tunnels and the fake ssh in `dir`.
    fn app_with(dir: &TempDir, list: Vec<Tunnel>) -> App {
        let mut app = test_env::app();
        app.settings.tunnels.list = list;
        check_set(&mut app.settings.tunnels);
        app.tunnels.fake_ssh = Some(fake_ssh(&dir.0));
        app
    }

    fn wait_until(mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    fn phase(app: &App, name: &str) -> Option<Phase> {
        app.tunnels.get(name).map(|live| live.phase.clone())
    }

    fn console(app: &App, name: &str) -> PaneId {
        app.tunnels.get(name).and_then(|live| live.pane).unwrap()
    }

    fn start(app: &mut App, name: &str) {
        let _ = app.update(Message::Tunnel(Msg::Start(name.to_owned())));
    }

    /// Ticks until the tunnel is active.
    fn until_active(app: &mut App, name: &str) -> bool {
        wait_until(|| {
            let _ = app.update(Message::TunnelTick);
            phase(app, name) == Some(Phase::Active)
        })
    }

    /// Waits for the console's ssh to end (and its last words), then delivers the ends as
    /// alacritty reports them.
    fn deliver_end(app: &mut App, id: PaneId, words: &str) {
        assert!(wait_until(|| app.tunnel_pane(id).is_some_and(|pane| {
            pane.session.exit().is_some()
                && pane
                    .session
                    .tail_lines(10)
                    .iter()
                    .any(|line| line.contains(words))
        })));
        let code = app
            .tunnel_pane(id)
            .and_then(|pane| pane.session.exit())
            .flatten();
        let _ = app.update(Message::Term(id, TermEvent::Exit(code)));
        let _ = app.update(Message::Term(id, TermEvent::Exit(None)));
    }

    fn recorded(dir: &TempDir) -> Option<Vec<String>> {
        let text = std::fs::read_to_string(dir.0.join("args")).ok()?;
        Some(text.lines().map(str::to_owned).collect())
    }

    #[test]
    fn the_fake_ssh_gets_exactly_the_built_arguments() {
        let dir = TempDir::new();
        let mut db = tunnel("db", Kind::Local, "db-bastion", free_port());
        db.user = Some("deploy".into());
        db.jump = vec![
            "jump1.example.org".into(),
            "admin@jump2.example.org:2222".into(),
        ];
        let expected = argv::command(&db, &crate::policy::Policy::unrestricted())
            .unwrap()
            .1;
        let mut app = app_with(&dir, vec![db]);
        start(&mut app, "db");
        assert_eq!(phase(&app, "db"), Some(Phase::Starting));
        assert!(wait_until(
            || recorded(&dir).is_some_and(|args| args.len() == expected.len())
        ));
        assert_eq!(recorded(&dir).unwrap(), expected);
        assert!(expected.iter().any(|arg| arg == "-J") && expected.iter().any(|arg| arg == "--"));
        // A second click on a running tunnel starts nothing.
        let panes = app.tab().panes.len();
        start(&mut app, "db");
        assert_eq!(app.tab().panes.len(), panes);
    }

    #[test]
    fn a_remote_tunnel_is_active_after_the_login_and_a_local_one_when_its_port_listens() {
        let dir = TempDir::new();
        let port = free_port();
        let mut app = app_with(
            &dir,
            vec![
                tunnel("share", Kind::Remote, "demo", 8080),
                tunnel("quiet", Kind::Local, "quiet", port),
            ],
        );
        start(&mut app, "share");
        assert!(until_active(&mut app, "share"));
        assert!(app
            .w
            .toast
            .as_ref()
            .is_some_and(|toast| toast.text.contains("share")));
        start(&mut app, "quiet");
        for _ in 0..3 {
            let _ = app.update(Message::TunnelTick);
        }
        // No login line and nothing listens yet.
        assert_eq!(phase(&app, "quiet"), Some(Phase::Starting));
        // The socket table says its port listens.
        app.tunnels.fake_listening = Some(true);
        assert!(until_active(&mut app, "quiet"));
        assert_eq!(app.tunnels.running(), 2);
    }

    #[test]
    fn a_local_tunnel_whose_port_does_not_listen_stays_starting_after_a_login_line() {
        let dir = TempDir::new();
        // The fake ssh prints a login line for this host (as a jump host's verbose helper may).
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Local, "db", free_port())]);
        app.tunnels.fake_listening = Some(false);
        start(&mut app, "db");
        let id = console(&app, "db");
        assert!(wait_until(|| app.tunnel_pane(id).is_some_and(|pane| pane
            .session
            .tail_lines(10)
            .iter()
            .any(|line| line.contains("Authenticated to")))));
        for _ in 0..3 {
            let _ = app.update(Message::TunnelTick);
        }
        assert_eq!(phase(&app, "db"), Some(Phase::Starting));
        // Unreadable table: the login line counts again.
        app.tunnels.fake_listening = None;
        assert!(until_active(&mut app, "db"));
    }

    #[test]
    fn the_focus_goes_back_only_from_the_console_and_a_loss_while_starting_is_forgotten() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "quiet", 8080)]);
        let first = app.focused().id;
        app.split_focused(crate::pages::Axis::Vertical);
        let second = app.focused().id;
        assert_ne!(first, second);
        let first_handle = app.visible_handle(first).unwrap();
        app.set_focus(first_handle);
        start(&mut app, "db");
        let id = console(&app, "db");
        assert_eq!(app.focused().id, id);
        // A network loss while it starts.
        let _ = app.update(net(true, &["wg0"]));
        let _ = app.update(net(true, &[]));
        assert!(app.tunnels.get("db").unwrap().at_risk.is_some());
        // The user moves on to the other pane, then the tunnel comes up.
        let second_handle = app.visible_handle(second).unwrap();
        app.set_focus(second_handle);
        app.tunnel_active(&crate::tunnels::name_key("db"));
        assert_eq!(
            app.focused().id,
            second,
            "the focus stays where the user put it"
        );
        assert!(app.tunnels.owns(id));
        assert!(
            app.tunnels.get("db").unwrap().at_risk.is_none(),
            "it came up after the loss"
        );
    }

    #[test]
    fn a_wildcard_listen_address_clashes_only_within_its_family() {
        let dir = TempDir::new();
        let port = free_port();
        let mut v4 = tunnel("v4", Kind::Socks, "db", port);
        v4.bind = "127.0.0.1".into();
        let mut v6 = tunnel("v6", Kind::Socks, "db", port);
        v6.bind = "::".into();
        let mut any4 = tunnel("any4", Kind::Socks, "db", port);
        any4.bind = "0.0.0.0".into();
        let mut app = app_with(&dir, vec![v4, v6, any4]);
        start(&mut app, "v4");
        start(&mut app, "v6");
        assert!(
            !matches!(
                phase(&app, "v6"),
                Some(Phase::Failed(Reason::InUseByTunnel(_)))
            ),
            "{:?}",
            phase(&app, "v6")
        );
        start(&mut app, "any4");
        assert_eq!(
            phase(&app, "any4"),
            Some(Phase::Failed(Reason::InUseByTunnel("v4".into())))
        );
    }

    #[test]
    fn consoles_are_never_recorded() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "quiet", 8080)]);
        start(&mut app, "db");
        let id = console(&app, "db");
        assert!(!App::can_record(app.pane_by_id(id).unwrap()));
        let _ = app.start_recording(id);
        assert!(!app.pane_by_id(id).unwrap().session.is_recording());
    }

    #[test]
    fn console_from_the_list_moves_a_console_of_another_window_here() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "quiet", 8080)]);
        start(&mut app, "db");
        let id = console(&app, "db");
        let first = app.w.key;
        let second = app.open_window_for_test();
        assert_ne!(first, second);
        let _ = app.update(Message::Tunnel(Msg::Console("db".into())));
        assert_eq!(app.w.key, second);
        assert!(
            app.locate(id).is_some(),
            "the console is in this window now"
        );
        assert_eq!(app.focused().id, id);
        assert!(app.make_acting(first));
        assert!(app.locate(id).is_none());
        assert_eq!(app.tab().panes.len(), 1);
    }

    #[test]
    fn a_quit_answer_for_a_close_that_did_not_quit_is_not_kept() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "web1", 8080)]);
        start(&mut app, "db");
        assert!(until_active(&mut app, "db"));
        // Closing the last window asks; another window comes while the question is open.
        let first = app.w.key;
        let _ = app.request_close_window();
        assert!(app.w.pending_close.is_some());
        let second = app.open_window_for_test();
        let _ = app.update(crate::windows::for_window(
            first,
            Message::CloseConfirm(tabmenu::CloseMsg::Confirm),
        ));
        // Only the first window closed; the tunnel runs on, and the answer is gone.
        assert_eq!(app.w.key, second);
        assert!(app.parked.is_empty());
        assert_eq!(app.tunnels.running(), 1);
        assert!(!app.tunnels.quit_confirmed);
        let _ = app.request_close_window();
        assert!(matches!(
            app.w.pending_close.as_ref().map(|pending| &pending.why),
            Some(tabmenu::CloseWhy::Tunnels(1))
        ));
    }

    #[test]
    fn cancel_after_the_last_shell_ended_with_tunnels_running_gives_a_new_shell() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "web1", 8080)]);
        start(&mut app, "db");
        assert!(until_active(&mut app, "db"));
        let shell = app.focused().id;
        assert!(app
            .pane_by_id(shell)
            .unwrap()
            .session
            .signal_group(libc::SIGKILL));
        assert!(wait_until(|| app
            .pane_by_id(shell)
            .is_some_and(|pane| pane.session.exit().is_some())));
        let _ = app.close_tab(0);
        let pending = app.w.pending_close.as_ref().expect("the question");
        assert!(matches!(pending.why, tabmenu::CloseWhy::Tunnels(1)));
        assert_eq!(pending.ended, [app.tab().id]);
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert_eq!(app.w.tabs.len(), 1);
        let pane = app.focused();
        assert!(pane.session.exit().is_none(), "a new shell runs");
        assert_eq!(app.tunnels.running(), 1);
    }

    /// Leaves one tab holding a single host pane (a stand-in program instead of ssh) whose
    /// connection ended and is kept as "Ended" (the default); its id.
    fn ended_host_tab(app: &mut App) -> PaneId {
        app.launch_program = Some(Shell::new(
            test_env::sh(),
            vec!["-c".to_owned(), "exec sleep 600".to_owned()],
        ));
        let host = crate::hosts::Host {
            name: "web1".to_owned(),
            user: None,
            source: crate::hosts::SourceId::History,
            connect: crate::hosts::Connect::Ssh,
        };
        // One host splits the focused pane; the local shell beside it closes.
        let shell = app.focused().id;
        let _ = app.open_hosts("g".to_owned(), vec![host], None);
        let id = app.focused().id;
        assert_ne!(id, shell);
        assert!(app.focused().launch.is_some());
        let (_, handle) = app.locate(shell).unwrap();
        let _ = app.close_pane(handle);
        assert_eq!((app.w.tabs.len(), app.tab().panes.len()), (1, 1));
        let session = &app.pane_by_id(id).unwrap().session;
        assert!(session.signal_group(libc::SIGKILL));
        assert!(wait_until(|| app
            .pane_by_id(id)
            .is_some_and(|pane| pane.session.exit().is_some())));
        let code = app
            .pane_by_id(id)
            .and_then(|pane| pane.session.exit())
            .flatten();
        let _ = app.update(Message::Term(id, TermEvent::Exit(code)));
        let _ = app.update(Message::Term(id, TermEvent::Exit(None)));
        assert!(matches!(
            app.pane_by_id(id).unwrap().status,
            connection::Status::Ended { .. }
        ));
        id
    }

    #[test]
    fn cancel_in_the_quit_question_keeps_an_ended_host_pane() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "web1", 8080)]);
        start(&mut app, "db");
        assert!(until_active(&mut app, "db"));
        let host = ended_host_tab(&mut app);
        let _ = app.close_tab(0);
        let pending = app.w.pending_close.as_ref().expect("the question");
        assert!(matches!(pending.why, tabmenu::CloseWhy::Tunnels(1)));
        assert!(pending.ended.is_empty(), "no local shell to replace");
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert!(app.w.pending_close.is_none());
        // The host pane stays as it was: its output and its Reconnect.
        let pane = app.pane_by_id(host).expect("the same pane");
        assert!(pane.launch.is_some());
        assert!(matches!(pane.status, connection::Status::Ended { .. }));
        assert_eq!(app.tunnels.running(), 1);
    }

    #[test]
    fn cancel_in_the_quit_question_never_replaces_a_starting_console() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "quiet", 8080)]);
        let host = ended_host_tab(&mut app);
        // The console of a tunnel that waits at its login comes beside it, with the focus.
        start(&mut app, "db");
        let id = console(&app, "db");
        assert_eq!(app.focused().id, id);
        assert_eq!(phase(&app, "db"), Some(Phase::Starting));
        let _ = app.close_tab(0);
        assert!(app.w.pending_close.is_some());
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert!(app.locate(id).is_some(), "the console stays");
        assert_eq!(console(&app, "db"), id);
        assert_eq!(phase(&app, "db"), Some(Phase::Starting));
        assert!(app
            .pane_by_id(host)
            .is_some_and(|pane| pane.launch.is_some()));
    }

    #[test]
    fn a_protected_tab_with_a_console_still_offers_a_new_shell() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "quiet", 8080)]);
        app.tab_mut().protected = true;
        let shell = app.focused().id;
        start(&mut app, "db");
        let id = console(&app, "db");
        assert_eq!(app.tab().panes.len(), 2);
        // Both ends of the shell, as alacritty reports them: the second one turns the plain
        // protected question into the one that offers a new shell.
        let _ = app.update(Message::Term(shell, TermEvent::Exit(Some(0))));
        let _ = app.update(Message::Term(shell, TermEvent::Exit(None)));
        assert!(matches!(
            app.w.pending_close.as_ref().map(|pending| &pending.why),
            Some(tabmenu::CloseWhy::Ended(_))
        ));
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        let new = app.focused().id;
        assert_ne!(new, shell);
        assert!(app.focused().is_local_shell(), "never the console");
        assert!(app.locate(id).is_none(), "the console is parked");
        assert_eq!(console(&app, "db"), id);
        assert_eq!(phase(&app, "db"), Some(Phase::Starting));
    }

    #[test]
    fn a_refused_login_and_an_unknown_host_are_named() {
        let dir = TempDir::new();
        let mut app = app_with(
            &dir,
            vec![
                tunnel("a", Kind::Socks, "auth-fail", free_port()),
                tunnel("b", Kind::Socks, "no-such", free_port()),
            ],
        );
        start(&mut app, "a");
        let id = console(&app, "a");
        deliver_end(&mut app, id, "Permission denied");
        assert_eq!(phase(&app, "a"), Some(Phase::Failed(Reason::AuthFailed)));
        assert!(app.tunnels.get("a").unwrap().detail[0].contains("Permission denied"));
        // The console stays in its tab with what ssh said.
        assert!(app.locate(id).is_some());
        start(&mut app, "b");
        // Starting again closed the console of the failed start before.
        let id = console(&app, "b");
        deliver_end(&mut app, id, "Could not resolve");
        assert_eq!(phase(&app, "b"), Some(Phase::Failed(Reason::HostUnknown)));
        // Start again after a failure: a fresh console, the old one gone.
        let old = console(&app, "a");
        start(&mut app, "a");
        assert!(app.locate(old).is_none());
        assert_eq!(phase(&app, "a"), Some(Phase::Starting));
        let _ = app.update(Message::Tunnel(Msg::Stop("a".into())));
        // A failed tunnel can be dismissed.
        let _ = app.update(Message::Tunnel(Msg::Dismiss("b".into())));
        assert!(app.tunnels.get("b").is_none());
    }

    #[test]
    fn a_port_in_use_refuses_the_start_without_running_ssh() {
        let dir = TempDir::new();
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Local, "db", port)]);
        let panes = app.tab().panes.len();
        start(&mut app, "db");
        assert!(matches!(
            phase(&app, "db"),
            Some(Phase::Failed(Reason::PortBusy(_)))
        ));
        assert_eq!(app.tab().panes.len(), panes);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(recorded(&dir), None);
        drop(held);
        // Another tunnel on the same address of a running one is refused too.
        let port = free_port();
        let mut app = app_with(
            &dir,
            vec![
                tunnel("one", Kind::Local, "db", port),
                tunnel("two", Kind::Socks, "db", port),
            ],
        );
        start(&mut app, "one");
        start(&mut app, "two");
        assert_eq!(
            phase(&app, "two"),
            Some(Phase::Failed(Reason::InUseByTunnel("one".into())))
        );
    }

    #[test]
    fn an_option_in_a_host_name_never_reaches_ssh() {
        let dir = TempDir::new();
        let pwned = dir.0.join("pwned");
        let text = format!(
            "[[tunnel]]\nname = \"evil\"\nkind = \"socks\"\nhost = \"-oProxyCommand=touch {}\"\nlisten = 1080\n",
            pwned.display()
        );
        let set = tunnel_file::parse(&text).set;
        assert!(set.list[0].problem.is_some());
        let mut app = app_with(&dir, Vec::new());
        app.settings.tunnels = set.clone();
        start(&mut app, "evil");
        assert!(matches!(
            phase(&app, "evil"),
            Some(Phase::Failed(Reason::Refused(_)))
        ));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(recorded(&dir), None);
        assert!(!pwned.exists());
        // Built by hand, past the file's checks: still refused.
        let mut hand = set.list[0].clone();
        hand.problem = None;
        assert!(argv::command(&hand, &crate::policy::Policy::unrestricted()).is_err());
    }

    #[test]
    fn stop_ends_the_processes_and_forgets_the_tunnel() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Socks, "db", free_port())]);
        start(&mut app, "db");
        assert!(until_active(&mut app, "db"));
        let id = console(&app, "db");
        let pid = app
            .tunnel_pane(id)
            .and_then(|pane| pane.session.child_pid())
            .unwrap();
        let _ = app.update(Message::Tunnel(Msg::Stop("db".into())));
        assert_eq!(phase(&app, "db"), Some(Phase::Stopping));
        assert!(app.tunnels.ticking());
        // The hidden console's ssh ends (and is reaped) within the grace time.
        assert!(wait_until(|| app
            .tunnel_pane(id)
            .is_some_and(|pane| pane.session.exit().is_some())));
        let pid = libc::pid_t::try_from(pid).unwrap();
        let gone = || {
            // SAFETY: signal 0 sends nothing; it only checks whether the process exists.
            unsafe { libc::kill(pid, 0) != 0 }
        };
        assert!(wait_until(gone));
        let _ = app.update(Message::Term(id, TermEvent::Exit(None)));
        assert_eq!(phase(&app, "db"), None);
        assert!(!app.tunnels.owns(id));
    }

    #[test]
    fn switching_the_tunnels_module_off_stops_the_tunnels_and_nothing_starts_again() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Socks, "db", free_port())]);
        start(&mut app, "db");
        assert!(until_active(&mut app, "db"));
        let id = console(&app, "db");
        let pid = app
            .tunnel_pane(id)
            .and_then(|pane| pane.session.child_pid())
            .unwrap();
        let _ = app.switch_module("tunnels", false);
        let _ = app.take_command_tasks();
        // Asked to stop like the "Stop" button does; the timer runs until it is gone.
        assert_eq!(phase(&app, "db"), Some(Phase::Stopping));
        assert!(app.tunnels.ticking());
        assert!(wait_until(|| app
            .tunnel_pane(id)
            .is_some_and(|pane| pane.session.exit().is_some())));
        let pid = libc::pid_t::try_from(pid).unwrap();
        // SAFETY: signal 0 sends nothing; it only checks whether the process exists.
        assert!(wait_until(|| unsafe { libc::kill(pid, 0) != 0 }));
        let _ = app.update(Message::Term(id, TermEvent::Exit(None)));
        assert_eq!(phase(&app, "db"), None);
        // Nothing starts again, whichever way it is asked; nothing of it is shown.
        let panes = app.tab().panes.len();
        start(&mut app, "db");
        let _ = app.update(Message::Tunnel(Msg::Reconnect("db".into())));
        let _ = app.run_palette_command(Command::TunnelStart("db".into()));
        assert_eq!(phase(&app, "db"), None);
        assert_eq!(app.tab().panes.len(), panes);
        let _ = app.run_user_command("tunnels.list");
        assert!(app.open_tunnel_list(None).units() == 0 && app.w.tunnel_list.is_none());
        assert!(app.tunnel_pill().is_none());
        assert!(app.palette_tunnels().is_empty());
        assert_eq!(app.tunnel_menu_entry(app.focused().id), None);
        assert!(!palette_ids(&app).iter().any(|id| id.starts_with("tunnel")));
        // The tunnels are data: they stay, and start again when the module is back.
        assert_eq!(app.settings.tunnels.list.len(), 1);
        let _ = app.switch_module("tunnels", true);
        start(&mut app, "db");
        assert_eq!(phase(&app, "db"), Some(Phase::Starting));
    }

    #[test]
    fn the_console_opens_below_hides_and_comes_back_and_never_joins_a_broadcast() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "db", 8080)]);
        let first = app.focused().id;
        start(&mut app, "db");
        let id = console(&app, "db");
        assert_eq!(app.tab().panes.len(), 2);
        assert_eq!(app.focused().id, id, "the console has the focus");
        // Never in the session, never in a broadcast.
        let snap = App::tab_snap(app.tab());
        assert_eq!(snap.leaf_count(), 1);
        let ids: Vec<PaneId> = app.tab().panes.iter().map(|(_, pane)| pane.id).collect();
        let _ = app.start_ring(&ids, true);
        assert!(app.pane_by_id(id).unwrap().ring.is_none());
        assert!(app.pane_by_id(first).unwrap().ring.is_some());
        // Active: it hides, the focus goes back.
        assert!(until_active(&mut app, "db"));
        assert_eq!(app.tab().panes.len(), 1);
        assert_eq!(app.focused().id, first);
        assert!(app.tunnels.owns(id));
        // A hidden console's output is handled without a window.
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        let _ = app.update(Message::Tunnel(Msg::Console("db".into())));
        assert_eq!(app.tab().panes.len(), 2);
        let _ = app.update(Message::Tunnel(Msg::Hide("db".into())));
        assert_eq!(app.tab().panes.len(), 1);
        // Closing a running tunnel's console hides it.
        let _ = app.update(Message::Tunnel(Msg::Console("db".into())));
        let handle = app.tab().focus();
        let _ = app.close_pane(handle);
        assert_eq!(app.tab().panes.len(), 1);
        assert!(app.tunnels.owns(id));
        // A tab that closes hides the console in it; the tunnel runs on.
        app.new_tab();
        assert_eq!(app.w.tabs.len(), 2);
        let _ = app.update(Message::Tunnel(Msg::Console("db".into())));
        assert_eq!(app.tab().panes.len(), 2);
        let _ = app.close_tab(app.w.active);
        assert_eq!(app.w.tabs.len(), 1);
        assert!(app.tunnels.owns(id));
        assert_eq!(phase(&app, "db"), Some(Phase::Active));
        // Closing the other pane of a tab never leaves the console alone in it.
        app.new_tab();
        let _ = app.update(Message::Tunnel(Msg::Console("db".into())));
        let other = app
            .tab()
            .panes
            .iter()
            .find(|(_, pane)| pane.id != id)
            .map(|(handle, _)| handle)
            .unwrap();
        let _ = app.close_pane_now(app.w.active, other);
        assert_eq!(app.w.tabs.len(), 1);
        assert!(app.tunnels.owns(id));
        assert_eq!(phase(&app, "db"), Some(Phase::Active));
        assert!(app.tab().panes.iter().all(|(_, pane)| !pane.is_tunnel()));
    }

    #[test]
    fn a_tunnel_counts_against_the_pane_limit_also_while_its_console_is_hidden() {
        let dir = TempDir::new();
        let mut app = app_with(
            &dir,
            vec![
                tunnel("db", Kind::Remote, "db", 8080),
                tunnel("web", Kind::Remote, "web", 8081),
            ],
        );
        crate::recovery_app::PANE_LIMIT.with(|limit| limit.set(Some(2)));
        start(&mut app, "db");
        assert!(until_active(&mut app, "db"));
        // Its console hides once it is active; its ssh still holds a PTY.
        assert_eq!(app.tab().panes.len(), 1);
        assert_eq!(app.live_pane_count(), 2);
        start(&mut app, "web");
        assert!(matches!(
            phase(&app, "web"),
            Some(Phase::Failed(Reason::NotStarted(_)))
        ));
        // Nor does a pane start.
        let _ = app.run_action(crate::keymap::Action::NewTab);
        crate::recovery_app::PANE_LIMIT.with(|limit| limit.set(None));
        assert_eq!(app.w.tabs.len(), 1);
        app.stop_all_tunnels();
    }

    #[test]
    fn nothing_starts_without_the_fake_ssh_in_tests() {
        let mut app = test_env::app();
        app.settings.tunnels.list = vec![tunnel("db", Kind::Socks, "db", free_port())];
        start(&mut app, "db");
        // NotStarted, or the port check first if another test took the free port meanwhile:
        // either way nothing runs.
        assert!(
            matches!(phase(&app, "db"), Some(Phase::Failed(_))),
            "{:?}",
            phase(&app, "db")
        );
        assert_eq!(app.tab().panes.len(), 1);
    }

    // The ways to the tunnels: the header pill, the list, the palette, the menu, the console's
    // bar and keys, and the question before quitting.

    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use crate::palette_entries::{self, Command};
    use crate::tunnel_list::Shown;
    use crate::{menu, policy, tabmenu, titlebar};

    fn press(app: &mut App, key: Key, text: Option<&str>) {
        let _ = app.update(test_env::key_press(key, Modifiers::empty(), text));
    }

    fn palette_ids(app: &App) -> Vec<String> {
        palette_entries::build(&app.palette_snapshot())
            .into_iter()
            .filter(|entry| entry.kind == palette_entries::Kind::Tunnel)
            .map(|entry| entry.id)
            .collect()
    }

    #[test]
    fn the_header_pill_opens_the_list_whose_buttons_start_and_stop() {
        let dir = TempDir::new();
        let mut app = app_with(
            &dir,
            vec![
                tunnel("db", Kind::Remote, "web1", 8080),
                tunnel("proxy", Kind::Socks, "web2", free_port()),
            ],
        );
        let pill = app.tunnel_pill().unwrap();
        assert_eq!((pill.active, pill.total, pill.alert), (0, 2, false));
        let _ = app.update(Message::Title(titlebar::Event::OpenTunnels));
        assert!(app.w.tunnel_list.is_some());
        let rows = app.tunnel_rows(None);
        assert_eq!(rows.len(), 2);
        assert!(rows
            .iter()
            .all(|row| row.shown == Shown::Stopped && row.startable && !row.orphan));
        // Start closes the list: the console with a possible login is in view.
        let _ = app.update(Message::Tunnel(Msg::Start("db".into())));
        assert!(app.w.tunnel_list.is_none());
        assert!(app.focused().is_tunnel());
        assert!(until_active(&mut app, "db"));
        assert_eq!(app.tunnel_pill().unwrap().active, 1);
        let _ = app.update(Message::Title(titlebar::Event::OpenTunnels));
        let rows = app.tunnel_rows(None);
        assert_eq!(rows[0].shown, Shown::Active);
        assert!(rows[0].console);
        // Stop keeps the list open; Escape closes it.
        let _ = app.update(Message::Tunnel(Msg::Stop("db".into())));
        assert!(app.w.tunnel_list.is_some());
        assert_eq!(phase(&app, "db"), Some(Phase::Stopping));
        press(&mut app, Key::Named(Named::Escape), None);
        assert!(app.w.tunnel_list.is_none());
        // A running tunnel taken out of the settings is listed as such, with Stop only.
        start(&mut app, "proxy");
        app.settings
            .tunnels
            .list
            .retain(|tunnel| tunnel.name != "proxy");
        let rows = app.tunnel_rows(None);
        let orphan = rows.iter().find(|row| row.name == "proxy").unwrap();
        assert!(orphan.orphan);
        // The filter by host.
        let rows = app.tunnel_rows(Some("WEB1"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "db");
    }

    #[test]
    fn the_palette_starts_and_stops_tunnels_and_the_menu_opens_their_list() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "web1", 8080)]);
        assert_eq!(palette_ids(&app), ["cmd:tunnels.list", "tunnel:start:db"]);
        let _ = app.run_palette_command(Command::TunnelStart("db".into()));
        assert_eq!(phase(&app, "db"), Some(Phase::Starting));
        assert_eq!(palette_ids(&app), ["cmd:tunnels.list", "tunnel:stop:db"]);
        let _ = app.run_palette_command(Command::TunnelStop("db".into()));
        assert_eq!(phase(&app, "db"), Some(Phase::Stopping));
        let _ = app.run_user_command("tunnels.list");
        assert!(app.w.tunnel_list.as_ref().unwrap().host.is_none());
        let _ = app.update(Message::Tunnel(Msg::Close));
        assert!(app.w.tunnel_list.is_none());
        // The context menu: "SSH tunnels…" for a pane.
        let id = app.focused().id;
        assert_eq!(app.tunnel_menu_entry(id), Some(id));
        let _ = app.update(Message::Menu(menu::Message::Tunnels(id)));
        assert!(app.w.tunnel_list.is_some());
    }

    #[test]
    fn the_context_menu_offers_tunnels_only_while_some_are_set_up_and_allowed() {
        let dir = TempDir::new();
        let open = |app: &mut App| {
            let id = app.focused().id;
            let _ = app.update(Message::View(
                id,
                crate::view::ViewEvent::ContextMenu {
                    position: iced::Point::new(10.0, 20.0),
                    block: None,
                },
            ));
            app.w.menu.take().expect("the menu opens")
        };
        let mut app = app_with(&dir, Vec::new());
        let state = open(&mut app);
        assert_eq!(state.tunnels, None);
        assert!(menu::extras(&state)
            .iter()
            .all(|extra| !matches!(extra.message, menu::Message::Tunnels(_))));
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "web1", 8080)]);
        let id = app.focused().id;
        let state = open(&mut app);
        assert!(menu::extras(&state)
            .iter()
            .any(|extra| extra.message == menu::Message::Tunnels(id)));
        policy::set_policy_for_test(policy::Policy::strictest());
        assert_eq!(open(&mut app).tunnels, None);
    }

    #[test]
    fn a_policy_without_tunnels_hides_every_way_to_them() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "web1", 8080)]);
        policy::set_policy_for_test(policy::Policy::strictest());
        assert!(app.tunnel_pill().is_none());
        assert!(palette_ids(&app).is_empty());
        assert_eq!(app.tunnel_menu_entry(app.focused().id), None);
        let rows = app.tunnel_rows(None);
        assert!(!rows[0].startable);
        assert!(rows[0].reason.as_deref().unwrap().contains("policy"));
        start(&mut app, "db");
        assert!(matches!(
            phase(&app, "db"),
            Some(Phase::Failed(Reason::Refused(_)))
        ));
        assert_eq!(app.tab().panes.len(), 1);
        policy::set_policy_for_test(policy::Policy::unrestricted());
    }

    #[test]
    fn a_failed_console_shows_it_ended_and_r_starts_the_tunnel_again() {
        let dir = TempDir::new();
        let mut app = app_with(
            &dir,
            vec![tunnel("a", Kind::Socks, "auth-fail", free_port())],
        );
        start(&mut app, "a");
        let id = console(&app, "a");
        deliver_end(&mut app, id, "Permission denied");
        assert!(!app.pane_by_id(id).unwrap().status.is_running());
        assert_eq!(app.focused().id, id);
        press(&mut app, Key::Character("r".into()), Some("r"));
        let again = console(&app, "a");
        assert_ne!(again, id);
        assert!(app.locate(id).is_none(), "the old console is gone");
        deliver_end(&mut app, again, "Permission denied");
        // Enter closes the console; the tunnel is forgotten.
        assert_eq!(app.focused().id, again);
        press(&mut app, Key::Named(Named::Enter), None);
        assert!(app.locate(again).is_none());
        assert_eq!(phase(&app, "a"), None);
        assert_eq!(app.tab().panes.len(), 1);
    }

    #[test]
    fn quitting_with_running_tunnels_asks_once_and_stops_them() {
        let dir = TempDir::new();
        let mut app = app_with(
            &dir,
            vec![
                tunnel("one", Kind::Remote, "web1", 8080),
                tunnel("two", Kind::Remote, "web2", 8081),
            ],
        );
        start(&mut app, "one");
        start(&mut app, "two");
        assert!(until_active(&mut app, "one") && until_active(&mut app, "two"));
        let pid = app
            .tunnel_pane(console(&app, "one"))
            .and_then(|pane| pane.session.child_pid())
            .unwrap();
        let _ = app.request_close_window();
        assert_eq!(
            app.w
                .pending_close
                .as_ref()
                .map(|pending| pending.why.clone()),
            Some(tabmenu::CloseWhy::Tunnels(2))
        );
        // Cancel: everything runs on.
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert!(app.w.pending_close.is_none());
        assert_eq!(app.tunnels.running(), 2);
        // Closing the last tab asks too.
        let _ = app.close_tab(0);
        assert!(matches!(
            app.w.pending_close.as_ref().map(|pending| &pending.why),
            Some(tabmenu::CloseWhy::Tunnels(2))
        ));
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert_eq!(app.w.tabs.len(), 1);
        // "Quit Patina": the tunnels stop with it.
        let _ = app.request_close_window();
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Confirm));
        assert!(app.tunnels.quit_confirmed);
        assert_eq!(app.tunnels.running(), 0);
        let pid = libc::pid_t::try_from(pid).unwrap();
        assert!(wait_until(|| {
            // SAFETY: signal 0 sends nothing; it only checks whether the process exists.
            unsafe { libc::kill(pid, 0) != 0 }
        }));
    }

    // A network loss: marked, never restarted by itself.

    use std::collections::BTreeSet;

    use crate::session::Shell;

    use crate::connection;
    use crate::netwatch::{Cause, NetState};

    fn net(online: bool, vpns: &[&str]) -> Message {
        Message::NetProbed(Some(NetState {
            online,
            vpns: vpns
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<BTreeSet<_>>(),
        }))
    }

    #[test]
    fn a_network_loss_marks_tunnels_and_connections_and_restarts_nothing() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "web1", 8080)]);
        // A host pane whose (re)connection is a harmless script, never ssh.
        app.launch_program = Some(Shell::new(
            test_env::sh(),
            vec!["-c".to_owned(), "exec sleep 600".to_owned()],
        ));
        let host = app.focused().id;
        app.pane_mut(host).unwrap().launch = Some(connection::Launch {
            extras: Default::default(),
            host: "web1".to_owned(),
            user: None,
            connect: crate::hosts::Connect::Ssh,
        });
        assert!(app.net_watch_wanted());
        start(&mut app, "db");
        assert!(until_active(&mut app, "db"));
        let console_id = console(&app, "db");
        let tunnel_pid = app
            .tunnel_pane(console_id)
            .and_then(|pane| pane.session.child_pid());
        // The first look is what later ones are compared with.
        let _ = app.update(net(true, &["wg0"]));
        assert!(app.tunnels.get("db").unwrap().at_risk.is_none());
        let _ = app.update(net(true, &["wg0", "tun0"]));
        assert!(app.pane_by_id(host).unwrap().net_warning.is_none());
        // The VPN goes down: marked, with a hint.
        let _ = app.update(net(true, &["tun0"]));
        let cause = Some(Cause::VpnDown("wg0".into()));
        assert_eq!(app.tunnels.get("db").unwrap().at_risk, cause);
        assert_eq!(app.pane_by_id(host).unwrap().net_warning, cause);
        assert!(app
            .w
            .toast
            .as_ref()
            .is_some_and(|toast| toast.text.contains("wg0")));
        assert!(app.tunnel_pill().unwrap().alert);
        let rows = app.tunnel_rows(None);
        assert!(rows[0].at_risk);
        assert!(rows[0].reason.as_deref().unwrap().contains("wg0"));
        // Nothing restarted by itself.
        assert_eq!(phase(&app, "db"), Some(Phase::Active));
        assert_eq!(console(&app, "db"), console_id);
        assert_eq!(
            app.tunnel_pane(console_id)
                .and_then(|pane| pane.session.child_pid()),
            tunnel_pid
        );
        // Dismiss takes the pane's bar away; Reconnect starts its connection again.
        let _ = app.update(Message::Connection(connection::Msg::Dismiss(host)));
        assert!(app.pane_by_id(host).unwrap().net_warning.is_none());
        let before = app.pane_by_id(host).unwrap().session.child_pid();
        let _ = app.update(Message::Connection(connection::Msg::ReconnectRunning(host)));
        assert_ne!(app.pane_by_id(host).unwrap().session.child_pid(), before);
        assert!(app.pane_by_id(host).unwrap().status.is_running());
        // Reconnect of the tunnel: it stops, then starts again.
        let _ = app.update(Message::Tunnel(Msg::Reconnect("db".into())));
        assert_eq!(phase(&app, "db"), Some(Phase::Stopping));
        assert!(wait_until(|| app
            .tunnel_pane(console_id)
            .is_some_and(|pane| pane.session.exit().is_some())));
        let _ = app.update(Message::Term(console_id, TermEvent::Exit(None)));
        assert_eq!(phase(&app, "db"), Some(Phase::Starting));
        assert_ne!(console(&app, "db"), console_id);
        assert!(app.tunnels.get("db").unwrap().at_risk.is_none());
        // Offline after online is a loss too.
        let _ = app.update(net(false, &[]));
        assert_eq!(app.tunnels.get("db").unwrap().at_risk, Some(Cause::Offline));
    }

    #[test]
    fn an_old_look_at_the_network_is_no_baseline() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "web1", 8080)]);
        start(&mut app, "db");
        assert!(until_active(&mut app, "db"));
        let state = |vpns: &[&str]| NetState {
            online: true,
            vpns: vpns.iter().map(|name| (*name).to_owned()).collect(),
        };
        let now = Instant::now();
        let long_ago = now.checked_sub(Duration::from_secs(3600)).unwrap();
        let _ = app.net_probed_at(state(&["wg0"]), long_ago);
        // Hours later (the timer stopped meanwhile): the new look becomes the baseline.
        let _ = app.net_probed_at(state(&[]), now);
        assert!(app.tunnels.get("db").unwrap().at_risk.is_none());
        // A recent one compares.
        let _ = app.net_probed_at(state(&["wg0"]), now);
        let _ = app.net_probed_at(state(&[]), now + Duration::from_secs(3));
        assert!(app.tunnels.get("db").unwrap().at_risk.is_some());
    }

    #[test]
    fn the_tab_strip_makes_room_for_the_tunnel_pill() {
        let dir = TempDir::new();
        let mut app = app_with(&dir, vec![tunnel("db", Kind::Remote, "web1", 8080)]);
        // The pill only takes room beyond two narrowest tabs: enough tabs to fill the strip.
        for _ in 0..7 {
            let _ = app.run_action(crate::keymap::Action::NewTab);
        }
        app.sync_header_pills();
        assert!(app.w.header_pills.1.is_some());
        let pills = app.w.header_pills;
        let shrinks = (300..2000).step_by(10).any(|width| {
            app.w.window_width = width as f32;
            app.w.header_pills = (None, None);
            let without = app.w.strip();
            app.w.header_pills = pills;
            let with = app.w.strip();
            assert!(with.viewport <= without.viewport, "{with:?} {without:?}");
            with.viewport < without.viewport
        });
        assert!(shrinks);
        // Every message keeps it in step.
        app.w.header_pills = (None, None);
        let _ = app.update(Message::TunnelTick);
        assert!(app.w.header_pills.1.is_some());
    }
}
