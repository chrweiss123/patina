// SPDX-License-Identifier: GPL-3.0-or-later
//! Live sharing in the application: the "Share pane…" entry of the pane menu and the palette,
//! the "Remote access" sidebar panel (share form, shares, offers, watched panes, the security
//! status of every connection with its questions, the emergency stop), the bar in a shared or
//! watched pane, the read-only tab of a watched pane, and the end of guests on screen lock and
//! idle. The rules are the hub's (`hub.rs`); this file only connects them to panes and views.
//!
//! The transport and the device store come in as [`Links`] and [`Devices`] (the paths and
//! devices parts of remote access: `remote/paths/links.rs`, [`RegistryDevices`]).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::present_view::text;
use crate::remote::paths::links::LinkEvent;
use iced::widget::{button, column, container, row, scrollable, space};
use iced::{Element, Length, Task};
use patina_link::{Fingerprint, Rights, TrustLevel};

pub use super::command::Msg;
use super::hub::{Device, Devices, Effect, Env, Hub, InviteState, Links};
use super::lock::Watcher;
use super::registry::{RegistryDevices, ShareControl};
use super::screen::{self, Snapshot, Typed};
use super::status;
use crate::i18n::{count_text, fill, tr};
use crate::modules::broadcast::ring::Origin;
use crate::overlay::{self, BarKind};
use crate::session::{PaneId, Session, VirtualPort};
use crate::sidebar::{Content, Panel};
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{App, Message, Pane, Win};

/// How often the screens and the input of shares and watched panes are looked at.
const TICK: Duration = Duration::from_millis(50);
/// Most bytes of a watched tab's input kept between two ticks (more is typing nobody needs).
const MAX_PENDING_INPUT: usize = 64 * 1024;

/// The share form in the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub pane: PaneId,
    pub chosen: Vec<Fingerprint>,
    pub guest: bool,
    pub error: Option<String>,
}

/// The read-only tab's far end: a thread writes the drawing into its terminal, another
/// collects what its terminal sends (keys, pastes) for the next tick.
struct ViewPort {
    draw: mpsc::Sender<Vec<u8>>,
    input: Arc<Mutex<Vec<u8>>>,
    /// Kept open while the view lives (closing it would end the tab's terminal).
    _end: UnixStream,
    size: Option<(u16, u16)>,
}

impl ViewPort {
    fn start(port: VirtualPort) -> std::io::Result<ViewPort> {
        let mut reader = port.peer.try_clone()?;
        let mut writer = port.peer;
        let input = Arc::new(Mutex::new(Vec::new()));
        let collected = input.clone();
        std::thread::Builder::new()
            .name("patina-share-in".into())
            .spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(count @ 1..) = reader.read(&mut buffer) {
                    let mut pending = collected.lock().unwrap_or_else(|e| e.into_inner());
                    if pending.len() + count <= MAX_PENDING_INPUT {
                        pending.extend_from_slice(&buffer[..count]);
                    }
                }
            })?;
        let (draw, drawing) = mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new()
            .name("patina-share-out".into())
            .spawn(move || {
                while let Ok(bytes) = drawing.recv() {
                    if writer.write_all(&bytes).is_err() {
                        break;
                    }
                }
            })?;
        Ok(ViewPort {
            draw,
            input,
            _end: port.end,
            size: None,
        })
    }

    fn take_input(&self) -> Vec<u8> {
        std::mem::take(&mut *self.input.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Live sharing's part of the application.
pub struct State {
    pub hub: Hub,
    pub links: Box<dyn Links>,
    pub devices: Box<dyn Devices>,
    /// What the registry tells about connections it ended.
    control: Arc<ShareControl>,
    pub form: Option<Form>,
    ports: HashMap<PaneId, ViewPort>,
    lock: Option<Watcher>,
    /// The user's last typing in Patina (idle guests end).
    last_typed: Instant,
}

impl State {
    /// On the registry of the paired devices (its control registered) and the transport.
    pub fn new(registry: &crate::remote::devices::access::Registry, links: Box<dyn Links>) -> Self {
        let control = Arc::new(ShareControl::default());
        registry.add_control(control.clone());
        Self {
            hub: Hub::default(),
            links,
            devices: Box::new(RegistryDevices::new(registry.clone())),
            control,
            form: None,
            ports: HashMap::new(),
            lock: None,
            last_typed: Instant::now(),
        }
    }
}

impl State {
    /// Whether `pane` is the read-only tab of a watched pane (it is kept nowhere: not in the
    /// session, not among the closed tabs).
    pub fn is_view(&self, pane: PaneId) -> bool {
        self.hub.view_of(pane).is_some() || self.ports.contains_key(&pane)
    }
}

fn share_msg(msg: Msg) -> Message {
    Message::Share(msg)
}

impl App {
    /// Runs `f` on the hub with the transport, the device store, the policy and the time, and
    /// carries out what it leaves to do.
    fn share_run<R>(&mut self, f: impl FnOnce(&mut Hub, &mut Env<'_>) -> R) -> (R, Task<Message>) {
        let policy = crate::remote::share::policy::SharePolicy::current();
        let state = &mut self.share;
        let mut env = Env {
            links: &mut *state.links,
            devices: &mut *state.devices,
            policy: &policy,
            now: crate::clock::now_secs(),
            effects: Vec::new(),
        };
        let out = f(&mut state.hub, &mut env);
        let effects = env.effects;
        let task = self.share_apply(effects);
        (out, task)
    }

    pub(crate) fn share_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Tick => return self.share_tick(),
            // Nothing opens while the module is off (the commands and the menu are gone as well).
            Msg::Open(_) if !self.relay_on() => return Task::none(),
            Msg::Open(pane) => {
                // A pane already shared gets more viewers this way.
                let pane = pane.unwrap_or_else(|| self.focused().id);
                // Nor a shell of a paired device: its sharing is that device's decision.
                if self.share.is_view(pane) || self.remote_shells_shows(pane) {
                    self.show_toast(tr("A watched pane cannot be shared again.").to_owned());
                    return Task::none();
                }
                if !crate::remote::share::policy::SharePolicy::current().sharing {
                    self.show_toast(super::hub::Refusal::Policy.text());
                    return Task::none();
                }
                self.share.form = Some(Form {
                    pane,
                    chosen: Vec::new(),
                    guest: false,
                    error: None,
                });
                return self.share_show_panel();
            }
            Msg::Choose(peer, on) => {
                if let Some(form) = &mut self.share.form {
                    form.chosen.retain(|p| *p != peer);
                    if on {
                        form.chosen.push(peer);
                    }
                }
            }
            Msg::Guest(on) => {
                if let Some(form) = &mut self.share.form {
                    form.guest = on;
                }
            }
            Msg::CancelForm => self.share.form = None,
            Msg::Start => return self.share_start(),
            Msg::CopyCode(share, invite) => {
                let code = self
                    .share
                    .hub
                    .shares
                    .iter()
                    .find(|s| s.id == share)
                    .and_then(|s| s.invites.iter().find(|i| i.id == invite))
                    .map(|i| i.code.to_string());
                if let Some(code) = code {
                    return self.copy_code_to_clipboard(code);
                }
            }
            Msg::ConfirmInvite(invite, matches) => {
                if let Err(why) = self.share.devices.confirm_invite(invite, matches) {
                    self.show_toast(why);
                }
            }
            Msg::CancelInvite(share, invite) => {
                return self
                    .share_run(|hub, env| hub.cancel_invite(share, invite, env))
                    .1;
            }
            Msg::Typing(share, conn, allowed) => {
                let (result, task) =
                    self.share_run(|hub, env| hub.set_typing(share, conn, allowed, env));
                if let Err(refusal) = result {
                    self.show_toast(refusal.text());
                }
                return task;
            }
            Msg::Remove(share, conn) => {
                return self
                    .share_run(|hub, env| hub.remove_viewer(share, conn, env))
                    .1
            }
            Msg::End(share) => return self.share_run(|hub, env| hub.end_share(share, env)).1,
            Msg::EndPane(pane) => {
                if let Some(id) = self.share.hub.share_of(pane).map(|s| s.id) {
                    return self.share_run(|hub, env| hub.end_share(id, env)).1;
                }
            }
            Msg::Accept(index) => return self.share_run(|hub, env| hub.accept_offer(index, env)).1,
            Msg::Decline(index) => {
                return self.share_run(|hub, env| hub.decline_offer(index, env)).1
            }
            Msg::Leave(pane) => {
                // The tab closes; the next tick sees it gone and leaves the share.
                let mut task = Task::none();
                self.for_each_window(|app| {
                    if let Some((index, handle)) = app.share_locate(pane) {
                        task = app.close_pane_at(index, handle);
                    }
                });
                return task;
            }
            Msg::Answer(index, keep) => {
                return self.share_run(|hub, env| hub.answer(index, keep, env)).1
            }
            Msg::EmergencyStop => {
                self.share.form = None;
                let views: Vec<PaneId> = self.share.ports.keys().copied().collect();
                let task = self.share_run(|hub, env| hub.emergency_stop(env)).1;
                // The read-only tabs stay with their last screen; their far ends go.
                for pane in views {
                    self.share.ports.remove(&pane);
                }
                return task;
            }
            Msg::ShowPanel => return self.share_show_panel(),
        }
        Task::none()
    }

    /// The tab and pane handle of `pane` in the acting window.
    fn share_locate(&self, pane: PaneId) -> Option<(usize, PaneId)> {
        self.w.tabs.iter().enumerate().find_map(|(index, tab)| {
            tab.panes
                .iter()
                .find(|(_, p)| p.id == pane)
                .map(|(handle, _)| (index, handle))
        })
    }

    fn share_show_panel(&mut self) -> Task<Message> {
        if !self.w.sidebar.shows(Panel::Remote) {
            return self.toggle_sidebar(Panel::Remote);
        }
        Task::none()
    }

    /// The share form's "Share".
    fn share_start(&mut self) -> Task<Message> {
        let Some(form) = self.share.form.clone() else {
            return Task::none();
        };
        let Some(pane) = self.any_pane(form.pane) else {
            self.share.form = None;
            return Task::none();
        };
        let title = Self::pane_label(pane);
        let flagged = self.share_hint(pane).is_some();
        let guest = form.guest.then_some(self.settings.sharing.guest_minutes);
        self.share.last_typed = Instant::now();
        let (result, task) = self
            .share_run(|hub, env| hub.share(form.pane, &title, &form.chosen, guest, flagged, env));
        match result {
            Ok(_) => self.share.form = None,
            Err(refusal) => {
                if let Some(form) = &mut self.share.form {
                    form.error = Some(refusal.text());
                }
            }
        }
        task
    }

    /// Why sharing `pane` needs a second thought: a host from the hint patterns, or a VPN.
    pub(crate) fn share_hint(&self, pane: &Pane) -> Option<String> {
        let settings = &self.settings.sharing;
        let pattern = settings.hint_hosts.trim();
        if !pattern.is_empty() {
            let host = [
                pane.host.clone(),
                pane.foreground_connection().map(|seen| seen.host),
                pane.prompt.current().map(|identity| identity.host.clone()),
            ]
            .into_iter()
            .flatten()
            .find(|host| crate::guard::is_live(host, pattern));
            if let Some(host) = host {
                return Some(fill(
                    tr("This pane is connected to {host}, which matches your hint patterns."),
                    &[("host", &self.present_text(host))],
                ));
            }
        }
        // With the policy against flagged panes, a VPN flags a pane whatever the user's switch.
        let vpn_flags = settings.hint_vpn
            || !crate::remote::share::policy::SharePolicy::current().share_flagged;
        if vpn_flags && pane.vpn.is_some() {
            return Some(tr("This pane is attached to a VPN.").to_owned());
        }
        None
    }

    /// The user typed in Patina (guests end after a while without).
    pub(crate) fn share_typed(&mut self) {
        self.share.last_typed = Instant::now();
    }

    /// The pane menu's entry: `Some(shared)` while sharing is possible for `pane`.
    pub(crate) fn share_menu_entry(&self, pane: PaneId) -> Option<bool> {
        (self.relay_on()
            && crate::remote::share::policy::SharePolicy::current().sharing
            && !self.share.is_view(pane)
            && !self.remote_shells_shows(pane))
        .then(|| self.share.hub.share_of(pane).is_some())
    }

    pub(crate) fn share_subscription(&self) -> iced::Subscription<Message> {
        if !self.relay_on() {
            return iced::Subscription::none();
        }
        if self.share.hub.active()
            || !self.share.links.connections().is_empty()
            || self.remote_paths.table.busy()
        {
            iced::Subscription::run(ticks)
        } else {
            iced::Subscription::none()
        }
    }

    /// The regular step: screen lock and idle end guests, the watched tabs' input goes out and
    /// closed ones leave, the shared screens go to their viewers.
    fn share_tick(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        let rendezvous = self.remote_devices.rendezvous();
        self.share.devices.set_rendezvous(rendezvous);
        // What arrived on the connections, and which of them closed.
        for event in self.remote_paths.table.take_events() {
            tasks.push(match event {
                LinkEvent::Received(conn, bytes) => {
                    self.share_run(|hub, env| hub.receive(conn, &bytes, env)).1
                }
                LinkEvent::Closed(conn) => self.share_run(|hub, env| hub.closed(conn, env)).1,
            });
        }
        // Connections the registry ended (blocked, removed, expired, stopped).
        for conn in self.share.control.take() {
            tasks.push(self.share_run(|hub, env| hub.closed(conn, env)).1);
        }
        if self.share.hub.has_guests() {
            #[cfg(not(test))]
            let lock = self.share.lock.get_or_insert_with(Watcher::start);
            #[cfg(test)]
            let lock = self.share.lock.as_ref();
            #[cfg(test)]
            let locked = lock.is_some_and(Watcher::take);
            #[cfg(not(test))]
            let locked = lock.take();
            let idle = Duration::from_secs(u64::from(self.settings.sharing.idle_minutes) * 60);
            let reason = if locked {
                Some("screen locked")
            } else if self.share.last_typed.elapsed() >= idle {
                Some("idle")
            } else {
                None
            };
            if let Some(reason) = reason {
                tasks.push(self.share_run(|hub, env| hub.end_guests(reason, env)).1);
            }
        }
        // The watched tabs: gone ones leave, the others send their input and their size.
        let panes: Vec<PaneId> = self.share.ports.keys().copied().collect();
        for pane in panes {
            let view = self.share.hub.view_of(pane).map(|v| v.id);
            let size = self.any_pane(pane).map(|p| {
                let size = p.session.window_size();
                (size.num_cols, size.num_lines)
            });
            let (Some(_), Some(size)) = (view, size) else {
                self.share.ports.remove(&pane);
                if let Some(view) = view {
                    tasks.push(self.share_run(|hub, env| hub.leave_view(view, env)).1);
                }
                continue;
            };
            let Some(port) = self.share.ports.get_mut(&pane) else {
                continue;
            };
            let input = port.take_input();
            let resized = port.size.replace(size) != Some(size);
            if !input.is_empty() {
                let (sent, task) = self.share_run(|hub, env| hub.view_input(pane, &input, env));
                tasks.push(task);
                if !sent {
                    self.share_view_only_hint(pane);
                }
            }
            if resized {
                tasks.push(
                    self.share_run(|hub, env| hub.view_resized(pane, size, env))
                        .1,
                );
            }
        }
        // Views whose tab never opened or closed before it had a port.
        let orphans: Vec<u64> = self
            .share
            .hub
            .views
            .iter()
            .filter(|v| v.pane.is_some_and(|p| self.any_pane(p).is_none()))
            .map(|v| v.id)
            .collect();
        for view in orphans {
            tasks.push(self.share_run(|hub, env| hub.leave_view(view, env)).1);
        }
        // A shared pane that became flagged (it connected to a hint host, got a VPN) ends its
        // share while the policy forbids sharing flagged panes.
        if !crate::remote::share::policy::SharePolicy::current().share_flagged {
            let flagged: Vec<u32> = (self.share.hub.shares.iter())
                .filter(|s| {
                    self.any_pane(s.pane)
                        .is_some_and(|p| self.share_hint(p).is_some())
                })
                .map(|s| s.id)
                .collect();
            for share in flagged {
                tasks.push(self.share_run(|hub, env| hub.end_share(share, env)).1);
                self.show_toast(super::hub::Refusal::Flagged.text());
            }
        }
        // The shared screens, masked while presentation mode is on.
        let masker = self.present_masker();
        let snapshots: HashMap<PaneId, Snapshot> = self
            .share
            .hub
            .shares
            .iter()
            .filter(|s| s.viewers.iter().any(|v| v.watching))
            .filter_map(|s| {
                let pane = self.any_pane(s.pane)?;
                let term = pane.session.term.lock();
                Some((s.pane, screen::snapshot(&term, masker)))
            })
            .collect();
        tasks.push(
            self.share_run(|hub, env| hub.tick(env, &mut |pane| snapshots.get(&pane).cloned()))
                .1,
        );
        Task::batch(tasks)
    }

    /// Typing into a watched pane without the grant: a short hint (once per tab).
    fn share_view_only_hint(&mut self, pane: PaneId) {
        let ended = self.share.hub.view_of(pane).is_some_and(|v| v.ended);
        self.show_toast(
            if ended {
                tr("The shared pane was ended.")
            } else {
                tr("View only: the sharer has not allowed you to type.")
            }
            .to_owned(),
        );
    }

    /// Carries out the hub's effects.
    fn share_apply(&mut self, effects: Vec<Effect>) -> Task<Message> {
        let mut tasks = Vec::new();
        for effect in effects {
            match effect {
                Effect::Input { pane, typed } => self.share_input(pane, typed),
                Effect::OpenView { view, title, from } => {
                    tasks.push(self.share_open_view(view, &title, &from));
                }
                Effect::Draw { pane, bytes } => {
                    if let Some(port) = self.share.ports.get(&pane) {
                        let _ = port.draw.send(bytes);
                    }
                }
                Effect::Notice(text) => self.show_toast(text),
                Effect::Attention => {
                    if !self.w.sidebar.shows(Panel::Remote) {
                        self.show_sidebar(Panel::Remote);
                    }
                }
                Effect::Note { pane, text } => {
                    if let Some(pane) = self.any_pane(pane) {
                        pane.session.recording_note(text);
                    }
                }
            }
        }
        Task::batch(tasks)
    }

    /// Granted input of a viewer: the way of typed keys and pastes in the window of the
    /// shared pane, to that pane only (never a broadcast), with the live-host guard and the
    /// paste checks.
    fn share_input(&mut self, pane: PaneId, typed: Typed) {
        self.for_each_window(|app| {
            if app.pane_by_id(pane).is_none() {
                return;
            }
            match &typed {
                Typed::Keys(bytes) => {
                    app.send_input_to(&[pane], bytes, Origin::Typed(pane));
                }
                Typed::Paste(text) => {
                    let text = app.clean_pasted(text.clone());
                    let text: String = text
                        .chars()
                        .filter(|&c| !crate::keys::dropped_from_paste(c))
                        .collect();
                    app.send_input_to(&[pane], text.as_bytes(), Origin::Paste(pane));
                }
            }
        });
    }

    /// Opens the read-only tab of an accepted offer.
    fn share_open_view(&mut self, view: u64, title: &str, from: &str) -> Task<Message> {
        if self.pane_limit_reached() {
            return self.share_run(|hub, env| hub.leave_view(view, env)).1;
        }
        let id = self.next_id;
        let size = crate::grid_size_of(&self.focused().session);
        let made = Session::virtual_pane(
            id,
            size,
            crate::cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        )
        .and_then(|(session, port)| Ok((session, ViewPort::start(port)?)));
        let (session, port) = match made {
            Ok(made) => made,
            Err(error) => {
                log::warn!("a watched pane could not be opened: {}", error.kind());
                return self.share_run(|hub, env| hub.leave_view(view, env)).1;
            }
        };
        self.next_id += 1;
        let mut pane = Pane::new(id, session);
        pane.name = Some(fill(tr("{name} (shared)"), &[("name", from)]));
        let panes = crate::pages::Panes::new(pane.id, pane);
        let mut tab = self.new_tab_of(panes);
        tab.title = Some(fill(tr("Shared: {title}"), &[("title", title)]));
        tab.shared_view = true;
        self.w.tabs.push(tab);
        self.select_tab(self.w.tabs.len() - 1);
        self.share.ports.insert(id, port);
        self.share_run(|hub, env| hub.view_opened(view, id, env)).1
    }

    /// The bar above a shared or watched pane: who watches and who may type, or whose pane
    /// it is and whether one may type; one click ends it.
    pub(crate) fn share_bar<'a>(
        &'a self,
        pane: PaneId,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let bar: Element<'a, Message> = if let Some(share) = self.share.hub.share_of(pane) {
            let watching: Vec<&str> = share
                .viewers
                .iter()
                .filter(|v| v.watching)
                .map(|v| v.name.as_str())
                .collect();
            let typing: Vec<&str> = share
                .viewers
                .iter()
                .filter(|v| v.watching && v.may_type)
                .map(|v| v.name.as_str())
                .collect();
            let mut line = if watching.is_empty() {
                tr("Shared · nobody watches yet").to_owned()
            } else {
                fill(
                    tr("Shared · watching: {names}"),
                    &[("names", &watching.join(", "))],
                )
            };
            if !typing.is_empty() {
                line.push_str(&fill(
                    tr(" · may type: {names}"),
                    &[("names", &typing.join(", "))],
                ));
            }
            let kind = if typing.is_empty() {
                PillKind::Verdigris
            } else {
                PillKind::Live
            };
            overlay::bar(
                overlay::bar_row(
                    row![
                        overlay::pill(tr("Live"), kind),
                        text(line).size(dim::font_ui()).width(Length::Fill)
                    ]
                    .spacing(dim::space_s())
                    .align_y(iced::Alignment::Center)
                    .into(),
                    vec![
                        overlay::compact_action(
                            tr("Manage"),
                            ButtonKind::Ghost,
                            Some(share_msg(Msg::ShowPanel)),
                        ),
                        overlay::compact_action(
                            tr("End sharing"),
                            ButtonKind::Danger,
                            Some(share_msg(Msg::EndPane(pane))),
                        ),
                    ],
                ),
                BarKind::Accent,
            )
            .into()
        } else if let Some(view) = self.share.hub.view_of(pane) {
            let line = if view.ended {
                fill(tr("{name} ended sharing"), &[("name", &view.name)])
            } else if view.may_type {
                fill(
                    tr("Shared by {name} · you may type"),
                    &[("name", &view.name)],
                )
            } else {
                fill(tr("Shared by {name} · view only"), &[("name", &view.name)])
            };
            overlay::bar(
                overlay::bar_row(
                    text(line).size(dim::font_ui()).width(Length::Fill).into(),
                    vec![overlay::compact_action(
                        tr("Leave"),
                        ButtonKind::Secondary,
                        Some(share_msg(Msg::Leave(pane))),
                    )],
                ),
                BarKind::Neutral,
            )
            .into()
        } else {
            return content;
        };
        column![bar, content].spacing(dim::space_xs()).into()
    }

    /// The "Remote access" sidebar panel.
    pub(crate) fn share_panel<'a>(&'a self, _win: &'a Win) -> Content<'a> {
        let state = &self.share;
        let hub = &state.hub;
        let mut rows: Vec<Element<'a, Message>> = vec![overlay::action(
            tr("Emergency stop"),
            ButtonKind::Danger,
            Some(share_msg(Msg::EmergencyStop)),
        )];
        rows.push(overlay::hint(tr(
            "Ends every remote connection, share and guest access at once.",
        )));
        if let Some(form) = &state.form {
            rows.push(overlay::divider());
            self.share_form_rows(form, &mut rows);
        }
        // Offers.
        for (index, offer) in hub.offers.iter().enumerate() {
            rows.push(overlay::divider());
            rows.push(
                text(fill(
                    tr("“{name}” wants to share “{title}” with you."),
                    &[("name", &offer.name), ("title", &offer.title)],
                ))
                .size(dim::font_ui())
                .into(),
            );
            rows.push(
                row![
                    overlay::compact_action(
                        tr("Watch"),
                        ButtonKind::Primary,
                        Some(share_msg(Msg::Accept(index)))
                    ),
                    overlay::compact_action(
                        tr("Decline"),
                        ButtonKind::Secondary,
                        Some(share_msg(Msg::Decline(index)))
                    ),
                ]
                .spacing(dim::space_s())
                .into(),
            );
        }
        // My shares.
        if !hub.shares.is_empty() {
            rows.push(overlay::section_label(tr("Shared panes")));
        }
        let now = crate::clock::now_secs();
        for share in &hub.shares {
            rows.push(
                row![
                    text(share.title.clone())
                        .size(dim::font_ui())
                        .font(crate::fonts::UI_SEMIBOLD)
                        .width(Length::Fill),
                    overlay::compact_action(
                        tr("End sharing"),
                        ButtonKind::Danger,
                        Some(share_msg(Msg::End(share.id)))
                    ),
                ]
                .spacing(dim::space_s())
                .align_y(iced::Alignment::Center)
                .into(),
            );
            for invite in &share.invites {
                let cancel = || {
                    overlay::compact_action(
                        tr("Cancel"),
                        ButtonKind::Secondary,
                        Some(share_msg(Msg::CancelInvite(share.id, invite.id))),
                    )
                };
                match self.share.devices.invite_state(invite.id) {
                    InviteState::Waiting => {}
                    InviteState::Compare(digits) => {
                        rows.push(text(tr("A guest answered the code. Compare these digits with the guest's screen:")).size(dim::font_ui()).into());
                        rows.push(
                            text(digits)
                                .size(dim::font_ui() * 1.4)
                                .font(crate::fonts::TERMINAL_FONT)
                                .into(),
                        );
                        rows.push(
                            row![
                                overlay::compact_action(
                                    tr("They match"),
                                    ButtonKind::Primary,
                                    Some(share_msg(Msg::ConfirmInvite(invite.id, true)))
                                ),
                                overlay::compact_action(
                                    tr("They differ"),
                                    ButtonKind::Danger,
                                    Some(share_msg(Msg::ConfirmInvite(invite.id, false)))
                                ),
                            ]
                            .spacing(dim::space_s())
                            .into(),
                        );
                        continue;
                    }
                    InviteState::Paired(_) => {
                        rows.push(
                            row![
                                container(overlay::hint(tr(
                                    "Guest paired: it joins once its connection is allowed."
                                )))
                                .width(Length::Fill),
                                cancel(),
                            ]
                            .spacing(dim::space_s())
                            .align_y(iced::Alignment::Center)
                            .into(),
                        );
                        continue;
                    }
                    InviteState::Failed(why) => {
                        rows.push(
                            row![
                                container(overlay::hint_colored(why, theme::tokens().live_text))
                                    .width(Length::Fill),
                                cancel(),
                            ]
                            .spacing(dim::space_s())
                            .align_y(iced::Alignment::Center)
                            .into(),
                        );
                        continue;
                    }
                }
                let code = zeroize::Zeroizing::new(if self.present_masker().is_some() {
                    "••••-••••-••••".to_owned()
                } else {
                    invite.code.to_string()
                });
                let left = invite.until.saturating_sub(now).div_ceil(60) as usize;
                rows.push(
                    row![
                        column![
                            text(fill(
                                tr("One-time code: {code}"),
                                &[("code", code.as_str())]
                            ))
                            .size(dim::font_ui())
                            .font(crate::fonts::TERMINAL_FONT),
                            overlay::hint(count_text(
                                left,
                                "valid for 1 more minute, for one guest",
                                "valid for {count} more minutes, for one guest",
                            )),
                        ]
                        .width(Length::Fill),
                        overlay::compact_action(
                            tr("Copy"),
                            ButtonKind::Secondary,
                            Some(share_msg(Msg::CopyCode(share.id, invite.id)))
                        ),
                    ]
                    .spacing(dim::space_s())
                    .align_y(iced::Alignment::Center)
                    .into(),
                );
            }
            for viewer in &share.viewers {
                let what = match (viewer.watching, viewer.may_type) {
                    (false, _) => tr("offered"),
                    (true, false) => tr("watching"),
                    (true, true) => tr("watching, may type"),
                };
                let mut name = row![text(viewer.name.clone()).size(dim::font_ui())]
                    .spacing(dim::space_xs())
                    .align_y(iced::Alignment::Center);
                if viewer.guest {
                    name = name.push(overlay::pill(tr("Guest"), PillKind::Copper));
                }
                let typing = (!viewer.may_type).then(|| {
                    overlay::compact_action(
                        tr("Allow typing"),
                        ButtonKind::Secondary,
                        viewer
                            .watching
                            .then(|| share_msg(Msg::Typing(share.id, viewer.conn, true))),
                    )
                });
                let stop = viewer.may_type.then(|| {
                    overlay::compact_action(
                        tr("Stop typing"),
                        ButtonKind::Copper,
                        Some(share_msg(Msg::Typing(share.id, viewer.conn, false))),
                    )
                });
                rows.push(
                    column![
                        row![name, space::horizontal(), overlay::hint(what)]
                            .align_y(iced::Alignment::Center),
                        row![]
                            .push(typing)
                            .push(stop)
                            .push(overlay::compact_action(
                                tr("Remove"),
                                ButtonKind::Ghost,
                                Some(share_msg(Msg::Remove(share.id, viewer.conn))),
                            ))
                            .spacing(dim::space_s()),
                    ]
                    .spacing(dim::space_xs())
                    .into(),
                );
            }
        }
        // Watched panes.
        if !hub.views.is_empty() {
            rows.push(overlay::section_label(tr("Watched panes")));
        }
        for view in &hub.views {
            let what = if view.ended {
                tr("ended")
            } else if view.may_type {
                tr("you may type")
            } else {
                tr("view only")
            };
            rows.push(
                row![
                    column![
                        text(fill(
                            tr("“{title}” of {name}"),
                            &[("title", &view.title), ("name", &view.name)]
                        ))
                        .size(dim::font_ui()),
                        overlay::hint(what),
                    ]
                    .width(Length::Fill),
                    overlay::compact_action(
                        tr("Leave"),
                        ButtonKind::Secondary,
                        view.pane.map(|p| share_msg(Msg::Leave(p)))
                    ),
                ]
                .spacing(dim::space_s())
                .align_y(iced::Alignment::Center)
                .into(),
            );
        }
        // Connections and their security status.
        let statuses = status::statuses(hub, &*state.links, &*state.devices);
        rows.push(overlay::section_label(tr("Connections")));
        if statuses.is_empty() {
            rows.push(overlay::hint(tr("No remote connections.")));
        }
        for status in &statuses {
            status_rows(status, &mut rows);
        }
        let body = scrollable(column(rows).spacing(dim::space_s()))
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fill)
            .into();
        Content {
            title: tr("Remote access").to_owned(),
            buttons: Vec::new(),
            body,
            hint: tr("Esc terminal").to_owned(),
        }
    }

    fn share_form_rows<'a>(&'a self, form: &'a Form, rows: &mut Vec<Element<'a, Message>>) {
        let pane = self.any_pane(form.pane);
        let title = pane.map(Self::pane_label).unwrap_or_default();
        rows.push(
            text(fill(tr("Share “{title}”"), &[("title", &title)]))
                .size(dim::font_ui())
                .font(crate::fonts::UI_SEMIBOLD)
                .into(),
        );
        let policy = crate::remote::share::policy::SharePolicy::current();
        if let Some(hint) = pane.and_then(|pane| self.share_hint(pane)) {
            rows.push(overlay::hint_colored(hint, theme::tokens().copper_text));
            if !policy.share_flagged {
                rows.push(overlay::hint_colored(
                    super::hub::Refusal::Flagged.text(),
                    theme::tokens().live_text,
                ));
            }
        }
        rows.push(overlay::hint(tr(
            "Viewers see what this pane shows (masked in presentation mode). Nobody may type until you allow it.",
        )));
        let now = crate::clock::now_secs();
        let devices: Vec<Device> = self
            .share
            .devices
            .devices()
            .into_iter()
            .filter(|d| d.grant.level != TrustLevel::Guest)
            .collect();
        if devices.is_empty() {
            rows.push(overlay::hint(tr(
                "No paired devices yet (Settings → Remote access).",
            )));
        }
        for device in devices {
            let allowed = device.grant.effective(now).contains(Rights::VIEW);
            let chosen = form.chosen.contains(&device.fingerprint);
            let level = match device.grant.level {
                TrustLevel::Own => tr("own device"),
                TrustLevel::Trusted => tr("trusted"),
                TrustLevel::Guest => tr("guest"),
            };
            let label = row![
                overlay::checkbox_mark(chosen),
                text(device.name.clone()).size(dim::font_ui()),
                overlay::hint(if allowed { level } else { tr("may not watch") }),
            ]
            .spacing(dim::space_s())
            .align_y(iced::Alignment::Center);
            rows.push(
                button(label)
                    .on_press_maybe(
                        allowed.then(|| share_msg(Msg::Choose(device.fingerprint, !chosen))),
                    )
                    .padding([dim::space_xs(), dim::space_s()])
                    .width(Length::Fill)
                    .style(overlay::row_style(chosen, dim::radius_button()))
                    .into(),
            );
        }
        if policy.guest_sharing {
            let label = row![
                overlay::checkbox_mark(form.guest),
                text(count_text(
                    self.settings.sharing.guest_minutes as usize,
                    "Invite a guest with a one-time code (view only, 1 minute)",
                    "Invite a guest with a one-time code (view only, {count} minutes)",
                ))
                .size(dim::font_ui()),
            ]
            .spacing(dim::space_s())
            .align_y(iced::Alignment::Center);
            rows.push(
                button(label)
                    .on_press(share_msg(Msg::Guest(!form.guest)))
                    .padding([dim::space_xs(), dim::space_s()])
                    .width(Length::Fill)
                    .style(overlay::row_style(form.guest, dim::radius_button()))
                    .into(),
            );
        }
        if let Some(error) = &form.error {
            rows.push(overlay::hint_colored(
                error.clone(),
                theme::tokens().live_text,
            ));
        }
        rows.push(
            row![
                overlay::compact_action(
                    tr("Share"),
                    ButtonKind::Primary,
                    (!form.chosen.is_empty() || form.guest).then(|| share_msg(Msg::Start))
                ),
                overlay::compact_action(
                    tr("Cancel"),
                    ButtonKind::Secondary,
                    Some(share_msg(Msg::CancelForm))
                ),
            ]
            .spacing(dim::space_s())
            .into(),
        );
    }
}

/// The rows of one connection's status; red with its questions on a deviation.
fn status_rows<'a>(status: &status::Status, rows: &mut Vec<Element<'a, Message>>) {
    let t = theme::tokens();
    // A mark before a property: a tick in verdigris when it holds, a cross in red when not.
    let marked = |ok: bool, label: String| -> Element<'a, Message> {
        let (name, tint) = if ok {
            (crate::ui::Name::Check, t.verdigris_text)
        } else {
            (crate::ui::Name::Close, t.live_text)
        };
        row![
            crate::ui::icon(name, 14.0, tint),
            text(label).size(dim::font_small())
        ]
        .spacing(dim::space_xs())
        .align_y(iced::Alignment::Center)
        .into()
    };
    let mut lines: Vec<Element<'a, Message>> = vec![row![
        text(status.name.clone())
            .size(dim::font_ui())
            .font(crate::fonts::UI_SEMIBOLD)
            .width(Length::Fill),
        overlay::pill(
            if status.red {
                tr("Check")
            } else {
                tr("Secure")
            },
            if status.red {
                PillKind::Live
            } else {
                PillKind::Verdigris
            }
        ),
    ]
    .align_y(iced::Alignment::Center)
    .into()];
    let line =
        |label: String| -> Element<'a, Message> { text(label).size(dim::font_small()).into() };
    lines.push(marked(true, tr("End-to-end encrypted").to_owned()));
    lines.push(match status.post_quantum {
        Some(algorithms) => marked(
            true,
            fill(
                tr("Post-quantum: {algorithms}"),
                &[("algorithms", algorithms)],
            ),
        ),
        None => marked(false, tr("Not post-quantum").to_owned()),
    });
    lines.push(line(fill(
        tr("Peer verified: {fingerprint}"),
        &[("fingerprint", &status.fingerprint)],
    )));
    lines.push(line(fill(tr("Path: {path}"), &[("path", &status.path)])));
    let outer = fill(tr("Outer layer: {outer}"), &[("outer", &status.outer)]);
    lines.push(if status.outer_pq == Some(false) {
        overlay::hint_colored(outer, t.live_text)
    } else {
        line(outer)
    });
    if let Some(next) = &status.next_rekey {
        lines.push(line(fill(tr("Next key update: {when}"), &[("when", next)])));
    }
    for &(index, deviation) in &status.questions {
        lines.push(overlay::hint_colored(
            status::question(deviation).to_owned(),
            t.live_text,
        ));
        lines.push(
            row![
                overlay::compact_action(
                    tr("Continue"),
                    ButtonKind::Secondary,
                    Some(share_msg(Msg::Answer(index, true)))
                ),
                overlay::compact_action(
                    tr("Disconnect"),
                    ButtonKind::Danger,
                    Some(share_msg(Msg::Answer(index, false)))
                ),
            ]
            .spacing(dim::space_s())
            .into(),
        );
    }
    let red = status.red;
    rows.push(
        container(column(lines).spacing(dim::space_xxs()))
            .padding(dim::space_s())
            .width(Length::Fill)
            .style(move |_| {
                let t = theme::tokens();
                iced::widget::container::Style {
                    border: iced::Border {
                        color: if red { t.live_text } else { t.line },
                        width: dim::border_width(),
                        radius: dim::radius_card().into(),
                    },
                    ..iced::widget::container::Style::default()
                }
            })
            .into(),
    );
}

fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::Share(Msg::Tick))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::hub::fake::{fingerprint, FakeDevices, FakeLinks};
    use super::super::hub::{ConnId, GuestInvite};
    use super::super::proto::ShareMsg;
    use super::*;

    /// Shared fakes: the test keeps a handle, the application owns the boxes.
    #[derive(Clone, Default)]
    pub(crate) struct Shared(pub Arc<Mutex<(FakeLinks, FakeDevices)>>);

    impl Links for Shared {
        fn open(&mut self, peer: &Fingerprint) -> Option<ConnId> {
            self.0.lock().unwrap().0.open(peer)
        }
        fn send(&mut self, conn: ConnId, payload: &[u8]) -> bool {
            self.0.lock().unwrap().0.send(conn, payload)
        }
        fn close(&mut self, conn: ConnId) {
            self.0.lock().unwrap().0.close(conn)
        }
        fn close_all(&mut self) {
            self.0.lock().unwrap().0.close_all()
        }
        fn facts(&self, conn: ConnId) -> Option<super::super::hub::ConnectionFacts> {
            self.0.lock().unwrap().0.facts(conn)
        }
        fn connections(&self) -> Vec<ConnId> {
            self.0.lock().unwrap().0.connections()
        }
    }

    impl Devices for Shared {
        fn device(&self, peer: &Fingerprint) -> Option<Device> {
            self.0.lock().unwrap().1.device(peer)
        }
        fn devices(&self) -> Vec<Device> {
            self.0.lock().unwrap().1.devices()
        }
        fn invite_guest(&mut self, until: u64) -> Result<GuestInvite, String> {
            self.0.lock().unwrap().1.invite_guest(until)
        }
        fn allows(&self, conn: ConnId, peer: &Fingerprint, right: Rights, now: u64) -> bool {
            self.0.lock().unwrap().1.allows(conn, peer, right, now)
        }
        fn invite_state(&self, id: u64) -> InviteState {
            self.0.lock().unwrap().1.invite_state(id)
        }
        fn confirm_invite(&mut self, id: u64, matches: bool) -> Result<(), String> {
            self.0.lock().unwrap().1.confirm_invite(id, matches)
        }
        fn cancel_invite(&mut self, id: u64) {
            self.0.lock().unwrap().1.cancel_invite(id)
        }
        fn end_guest_grants(&mut self) {
            self.0.lock().unwrap().1.end_guest_grants()
        }
        fn end_all(&mut self) {
            self.0.lock().unwrap().1.end_all()
        }
        fn accept_peer_key(&mut self, peer: &Fingerprint) {
            self.0.lock().unwrap().1.accept_peer_key(peer)
        }
        fn record(&mut self, entry: &str) {
            self.0.lock().unwrap().1.record(entry)
        }
    }

    /// Every part of the panel and the bar with `sample` as names and titles (presentation
    /// mode coverage, see `present_cover.rs`).
    pub(crate) fn show_sample(app: &mut App, sample: &str) {
        let shared = wired(app);
        {
            let mut both = shared.0.lock().unwrap();
            both.1.devices[0].name = sample.to_owned();
            both.0.open(&fingerprint(1));
            let facts = both.0.conns.get_mut(&1).unwrap();
            facts.path = super::super::hub::PathKind::Relay(sample.to_owned());
            facts.peer_key_changed = true;
        }
        let pane = app.focused().id;
        app.focused_mut().name = Some(sample.to_owned());
        let _ = app.update(Message::Share(Msg::Open(Some(pane))));
        let _ = app.update(Message::Share(Msg::Choose(fingerprint(1), true)));
        let _ = app.update(Message::Share(Msg::Start));
        let id = app.share.hub.shares[0].id;
        let accept = ShareMsg::Accept { share: id }.encode();
        let _ = app.share_run(|hub, env| hub.receive(1, &accept, env));
        let offer = ShareMsg::Offer {
            share: 9,
            title: sample.to_owned(),
        }
        .encode();
        let _ = app.share_run(|hub, env| hub.receive(1, &offer, env));
        let _ = app.share_run(|hub, env| hub.tick(env, &mut |_| None::<Snapshot>));
        app.share.form = Some(Form {
            pane,
            chosen: Vec::new(),
            guest: false,
            error: Some(sample.to_owned()),
        });
        let _ = app.share_show_panel();
    }

    fn wired(app: &mut App) -> Shared {
        let shared = Shared::default();
        {
            let mut both = shared.0.lock().unwrap();
            both.1.with(1, TrustLevel::Own, Rights::ALL, None);
        }
        app.share.links = Box::new(shared.clone());
        app.share.devices = Box::new(shared.clone());
        shared
    }

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn sent(shared: &Shared) -> Vec<(ConnId, ShareMsg)> {
        shared.0.lock().unwrap().0.take()
    }

    #[test]
    fn sharing_a_pane_sends_its_masked_screen_and_guarded_input() {
        let mut app = crate::test_env::app();
        let shared = wired(&mut app);
        let pane = app.focused().id;
        let _ = app.update(Message::Share(Msg::Open(Some(pane))));
        assert!(app.w.sidebar.shows(Panel::Remote));
        let _ = app.update(Message::Share(Msg::Choose(fingerprint(1), true)));
        let _ = app.update(Message::Share(Msg::Start));
        assert!(app.share.form.is_none(), "{:?}", app.share.form);
        let offer = sent(&shared);
        let id = match &offer[..] {
            [(1, ShareMsg::Offer { share, .. })] => *share,
            other => panic!("{other:?}"),
        };
        // The viewer accepts; with presentation mode on, the screen goes masked.
        let accept = ShareMsg::Accept { share: id }.encode();
        let _ = app.share_run(|hub, env| hub.receive(1, &accept, env));
        app.focused()
            .session
            .write(b"echo 'ssh root@10.20.30.40'\r".to_vec());
        wait("output shown", || {
            app.focused().session.visible_text().contains("10.20.30.40")
        });
        app.settings.presentation.mask =
            crate::modules::case::evidence::redact::Category::ALL.to_vec();
        let _ = app.present_toggle();
        assert!(app.present_masker().is_some());
        let _ = app.update(Message::Share(Msg::Tick));
        let screens: Vec<String> = sent(&shared)
            .into_iter()
            .filter_map(|(_, m)| match m {
                ShareMsg::Screen(s) => Some(s.lines.into_iter().map(|l| l.1.text).collect()),
                _ => None,
            })
            .collect();
        let all = screens.concat();
        assert!(all.contains("ssh root@"), "{all}");
        assert!(!all.contains("10.20.30.40"), "{all}");
        // The bar says it is shared.
        assert!(app.share.hub.share_of(pane).is_some());
        // Keys without the grant do nothing; with it they reach the shell.
        let keys = ShareMsg::Keys {
            share: id,
            bytes: b"echo granted-$((40+2))\r".to_vec(),
        }
        .encode();
        let (_, task) = app.share_run(|hub, env| hub.receive(1, &keys, env));
        drop(task);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!app.focused().session.visible_text().contains("granted-42"));
        let _ = app.update(Message::Share(Msg::Typing(id, 1, true)));
        let _ = app.share_run(|hub, env| hub.receive(1, &keys, env));
        wait("granted input arrived", || {
            app.focused().session.visible_text().contains("granted-42")
        });
        // The emergency stop ends everything.
        let _ = app.update(Message::Share(Msg::EmergencyStop));
        assert!(!app.share.hub.active());
        assert!(shared.0.lock().unwrap().0.conns.is_empty());
        let log = shared.0.lock().unwrap().1.log.clone();
        assert!(log.iter().any(|l| l.contains("may type")), "{log:?}");
        assert!(log.last().unwrap().starts_with("Emergency stop"));
    }

    #[test]
    fn switching_the_relay_module_off_ends_shares_and_offers_and_nothing_opens_again() {
        let mut app = crate::test_env::app();
        let shared = wired(&mut app);
        let pane = app.focused().id;
        let _ = app.update(Message::Share(Msg::Open(Some(pane))));
        let _ = app.update(Message::Share(Msg::Choose(fingerprint(1), true)));
        let _ = app.update(Message::Share(Msg::Start));
        let id = app.share.hub.shares[0].id;
        let accept = ShareMsg::Accept { share: id }.encode();
        let _ = app.share_run(|hub, env| hub.receive(1, &accept, env));
        let offer = ShareMsg::Offer {
            share: 4,
            title: "deploy".into(),
        }
        .encode();
        let _ = app.share_run(|hub, env| hub.receive(1, &offer, env));
        assert!(app.share.hub.active());
        assert!(!app.share.hub.offers.is_empty());
        assert!(!shared.0.lock().unwrap().0.conns.is_empty());

        let _ = app.switch_module("relay", false);
        let _ = app.take_command_tasks();
        // The share, the offer and the connections ended; the form is gone.
        assert!(!app.share.hub.active());
        assert!(app.share.hub.offers.is_empty());
        assert!(shared.0.lock().unwrap().0.conns.is_empty());
        assert!(app.share.form.is_none());
        // Nothing opens, even when a stale message arrives; no timer runs.
        let _ = app.update(Message::Share(Msg::Open(Some(pane))));
        assert!(app.share.form.is_none());
        assert_eq!(app.share_menu_entry(pane), None);
        // The module back on: sharing works again.
        let _ = app.switch_module("relay", true);
        let _ = app.update(Message::Share(Msg::Open(Some(pane))));
        assert!(app.share.form.is_some());
    }

    #[test]
    fn the_policy_keeps_flagged_panes_unshared_whatever_the_hint_settings() {
        let mut app = crate::test_env::app();
        let _shared = wired(&mut app);
        crate::policy::set_policy_for_test(crate::policy::Policy::denying(&["share.flagged"]));
        let pane = app.focused().id;
        let share = |app: &mut App| {
            let _ = app.update(Message::Share(Msg::Open(Some(pane))));
            let _ = app.update(Message::Share(Msg::Choose(fingerprint(1), true)));
            let _ = app.update(Message::Share(Msg::Start));
            app.share.form = None;
            app.share.hub.share_of(pane).is_some()
        };
        // A pane with a VPN, the user's VPN hint switched off.
        app.settings.sharing.hint_vpn = false;
        app.focused_mut().vpn = Some(crate::vpn_app::PaneVpn::failed("office", "no answer"));
        assert!(!share(&mut app), "a VPN pane was shared");
        app.focused_mut().vpn = None;
        // A shared pane that connects to a hint host later stops being shared.
        app.settings.sharing.hint_hosts = "prod-*".into();
        assert!(share(&mut app));
        app.focused_mut().host = Some("prod-db".into());
        let _ = app.update(Message::Share(Msg::Tick));
        assert!(app.share.hub.share_of(pane).is_none(), "still shared");
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    }

    #[test]
    fn a_watched_pane_opens_read_only_and_draws() {
        let mut app = crate::test_env::app();
        let shared = wired(&mut app);
        shared.0.lock().unwrap().0.open(&fingerprint(1));
        let offer = ShareMsg::Offer {
            share: 4,
            title: "deploy".into(),
        }
        .encode();
        let _ = app.share_run(|hub, env| hub.receive(1, &offer, env));
        assert!(
            app.w.sidebar.shows(Panel::Remote),
            "an offer shows the panel"
        );
        let tabs = app.w.tabs.len();
        let _ = app.update(Message::Share(Msg::Accept(0)));
        assert_eq!(app.w.tabs.len(), tabs + 1);
        let pane = app.focused().id;
        assert!(app.share.is_view(pane));
        assert!(app.tab().shared_view);
        let snap = Snapshot {
            cols: 20,
            lines: vec![
                super::super::proto::Line {
                    text: "remote text".into(),
                    runs: Vec::new(),
                };
                2
            ],
            cursor: Some((0, 1)),
            modes: 0,
        };
        for part in screen::updates(4, None, &snap) {
            let bytes = ShareMsg::Screen(part).encode();
            let _ = app.share_run(|hub, env| hub.receive(1, &bytes, env));
        }
        wait("drawn", || {
            app.focused().session.visible_text().contains("remote text")
        });
        // Typing without the grant sends nothing.
        sent(&shared);
        app.focused().session.write(b"ls\r".to_vec());
        std::thread::sleep(Duration::from_millis(200));
        let _ = app.update(Message::Share(Msg::Tick));
        assert!(!sent(&shared)
            .iter()
            .any(|(_, m)| matches!(m, ShareMsg::Keys { .. })));
        // Closing the tab leaves the share.
        let _ = app.update(Message::Share(Msg::Leave(pane)));
        let _ = app.update(Message::Share(Msg::Tick));
        assert!(app.share.hub.views.is_empty());
        assert!(sent(&shared).contains(&(1, ShareMsg::Leave { share: 4 })));
    }

    #[test]
    fn screen_lock_and_idle_end_guests() {
        let mut app = crate::test_env::app();
        let shared = wired(&mut app);
        let pane = app.focused().id;
        let _ = app.update(Message::Share(Msg::Open(Some(pane))));
        let _ = app.update(Message::Share(Msg::Guest(true)));
        let _ = app.update(Message::Share(Msg::Start));
        assert!(app.share.hub.has_guests());
        let (watcher, flag) = Watcher::for_tests();
        app.share.lock = Some(watcher);
        let _ = app.update(Message::Share(Msg::Tick));
        assert!(app.share.hub.has_guests(), "nothing happened yet");
        flag.store(true, std::sync::atomic::Ordering::Release);
        let _ = app.update(Message::Share(Msg::Tick));
        assert!(!app.share.hub.has_guests());
        assert_eq!(shared.0.lock().unwrap().1.guests_ended, 1);
        // Idle: no typing for longer than the limit.
        let _ = app.update(Message::Share(Msg::Open(Some(pane))));
        let _ = app.update(Message::Share(Msg::Guest(true)));
        let _ = app.update(Message::Share(Msg::Start));
        app.share.last_typed = Instant::now() - Duration::from_secs(16 * 60);
        let _ = app.update(Message::Share(Msg::Tick));
        assert!(!app.share.hub.has_guests());
        let log = shared.0.lock().unwrap().1.log.clone();
        assert!(
            log.contains(&"Guest access ended (idle)".to_owned()),
            "{log:?}"
        );
    }
}
