// SPDX-License-Identifier: GPL-3.0-or-later
//! "Connect with tmux": tmux on an ssh host, attached in control mode (see `tmux_link.rs`),
//! its windows as tabs and its panes as panes.
//!
//! A tmux pane is a normal `Pane` whose session has no process (`Session::virtual_pane`):
//! what is typed goes through `App::send_input` and `Session::write` like into every pane (the
//! live host guard, the paste question, broadcast and evidence logs apply), and leaves as
//! `send-keys -H` through the link. tmux decides the layout: each layout it reports arranges
//! the tab and sizes the terminals; Patina tells tmux how much room it has
//! (`refresh-client -C`).
//!
//! Closing a tmux pane or tab detaches (the session keeps running on the host); the tabs stay,
//! ended, with "Reconnect (R)". tmux tabs are kept nowhere (session, crash recovery, layouts,
//! closed tabs): tmux itself keeps them, and Reconnect brings them back.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::pages::Axis;
use iced::futures::channel::mpsc::UnboundedReceiver;
use iced::Task;

use crate::connection::{self, Launch};
use crate::hosts::{self, Connect};
use crate::i18n::{fill, tr};
use crate::palette_entries::TmuxInfo;
use crate::session::{GridSize, PaneId, Session};
use crate::titlebar::TabId;
use crate::tmux_cm::{Command as TmuxCommand, PaneLine};
use crate::tmux_layout::{self, ApplyError, Cell};
use crate::tmux_link::{self, End, Link, LinkEvent, PanePort, WindowInfo};
use crate::windows::WinKey;
use crate::{editor_app, guard, policy, App, Message, Pane};

/// Names a tmux connection while Patina runs.
pub(crate) type LinkId = u64;

/// The tmux pane a Patina pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaneRef {
    pub link: LinkId,
    pub pane: u32,
}

/// The tmux window a Patina tab shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabRef {
    pub link: LinkId,
    pub window: u32,
}

/// The client size is sent again only when it changed by this many cells (or a resize of the
/// window forces it): rounding by one cell must not make tmux and Patina chase each other.
const SIZE_STEP: u16 = 2;

/// Largest side of a tmux pane's terminal: its scrollback grows with its width, so a flood into
/// a pane of tmux's largest size (10,000 cells) would cost gigabytes. A larger pane (another
/// client of tmux on a huge screen) is shown cut to this size.
const MAX_PANE_SIDE: u16 = 1000;

/// The terminal grid of a tmux pane of `columns` × `lines` cells.
fn virtual_grid(columns: u16, lines: u16) -> GridSize {
    GridSize {
        columns: usize::from(columns.min(MAX_PANE_SIDE)),
        lines: usize::from(lines.min(MAX_PANE_SIDE)),
    }
}

/// The tmux connections of the app.
#[derive(Default)]
pub(crate) struct Tmux {
    links: BTreeMap<LinkId, LinkState>,
    next: LinkId,
    /// Tests: the fake ssh started instead of ssh (without one a test starts nothing).
    #[cfg(test)]
    pub(crate) fake_ssh: Option<std::path::PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// ssh runs; tmux has not answered yet.
    Starting,
    Attached,
    /// The link ended; its tabs stay (ended) until Reconnect or until they are closed.
    Detached,
}

/// One tmux connection.
struct LinkState {
    launch: Launch,
    /// The window its tabs are made in.
    window: WinKey,
    /// Counts the links started for it: events of an earlier one are ignored.
    generation: u32,
    phase: Phase,
    link: Option<Link>,
    /// By tmux pane: the Patina pane that shows it and its port.
    ports: HashMap<u32, (PaneId, PanePort)>,
    /// The panes whose content was asked for since the link started.
    captured: HashSet<u32>,
    /// The last layout of each tmux window.
    layouts: HashMap<u32, Cell>,
    /// The client size last sent.
    last_size: Option<(u16, u16)>,
    /// The next client size is sent even if it hardly changed.
    force_size: bool,
    /// The first window list since the link started was handled (it selects tmux's active
    /// window).
    listed: bool,
    /// The tab of a window opened from Patina is selected when it comes.
    select_new: bool,
    /// The link was started with Patina's shared-connection options (it ends with that
    /// connection).
    shared: bool,
    /// Tests: the link's events, handed over by `App::tmux_pump`.
    #[cfg(test)]
    events: Option<UnboundedReceiver<LinkEvent>>,
}

impl LinkState {
    fn new(launch: Launch, window: WinKey) -> Self {
        Self {
            launch,
            window,
            generation: 0,
            phase: Phase::Starting,
            link: None,
            ports: HashMap::new(),
            captured: HashSet::new(),
            layouts: HashMap::new(),
            last_size: None,
            force_size: true,
            listed: false,
            select_new: false,
            shared: false,
            #[cfg(test)]
            events: None,
        }
    }

    /// The link while it runs.
    fn live(&self) -> Option<&Link> {
        self.link.as_ref().filter(|_| self.phase != Phase::Detached)
    }
}

/// What a link reports, for the app.
#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Link {
        link: LinkId,
        generation: u32,
        event: LinkEvent,
    },
}

/// The tab title of a tmux window.
fn tab_title(name: &str, window: u32) -> String {
    let name = crate::session::sanitize_title(name);
    let name = if name.trim().is_empty() {
        format!("@{window}")
    } else {
        name
    };
    fill(tr("{name} (tmux)"), &[("name", &name)])
}

/// A size in cells for tmux (it takes 1..=10000; Patina asks for at most 1000).
fn cells(count: usize, least: u16) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX).clamp(least, 1000)
}

/// Where the events of a link go: a stream of app messages (tests keep the receiver and pump
/// it themselves, see `App::tmux_pump`).
fn events_task(
    state: &mut LinkState,
    link: LinkId,
    generation: u32,
    events: UnboundedReceiver<LinkEvent>,
) -> Task<Message> {
    #[cfg(test)]
    {
        let _ = (link, generation);
        state.events = Some(events);
        Task::none()
    }
    #[cfg(not(test))]
    {
        use iced::futures::StreamExt;
        let _ = state;
        Task::stream(events.map(move |event| {
            Message::Tmux(Msg::Link {
                link,
                generation,
                event,
            })
        }))
    }
}

impl App {
    /// The window a link's message is for: the one with its tabs, else the one it was started
    /// in, else the current one.
    pub(crate) fn tmux_window(&self, msg: &Msg) -> WinKey {
        let Msg::Link { link, .. } = msg;
        self.windows()
            .find(|win| {
                win.tabs
                    .iter()
                    .any(|tab| tab.tmux.is_some_and(|r| r.link == *link))
            })
            .map(|win| win.key)
            .or_else(|| {
                let key = self.tmux.links.get(link)?.window;
                self.win(key).map(|win| win.key)
            })
            .unwrap_or(self.current)
    }

    /// What the palette offers (`None` while the policy forbids the tmux integration).
    pub(crate) fn tmux_palette(&self) -> Option<TmuxInfo> {
        if !policy::current().tmux_allowed() {
            return None;
        }
        let tab_phase = self
            .tab()
            .tmux
            .and_then(|r| self.tmux.links.get(&r.link))
            .map(|state| state.phase);
        let host = self
            .focused()
            .launch
            .as_ref()
            .filter(|launch| launch.connect == Connect::Ssh);
        let host_phase = host
            .and_then(|launch| self.tmux_link_for(launch))
            .and_then(|id| self.tmux.links.get(&id))
            .map(|state| state.phase);
        Some(TmuxInfo {
            connect: host
                .filter(|_| host_phase.is_none())
                .map(|launch| hosts::printable(&launch.title())),
            reconnect: tab_phase == Some(Phase::Detached) || host_phase == Some(Phase::Detached),
            attached_tab: tab_phase == Some(Phase::Attached),
        })
    }

    /// The link to the same host and user as `launch`.
    fn tmux_link_for(&self, launch: &Launch) -> Option<LinkId> {
        self.tmux
            .links
            .iter()
            .find(|(_, state)| state.launch == *launch)
            .map(|(id, _)| *id)
    }

    /// "Connect with tmux": attaches to the tmux session `patina` on the focused pane's ssh
    /// host (made there by tmux if it does not exist).
    pub(crate) fn tmux_connect(&mut self) -> Task<Message> {
        if !policy::current().tmux_allowed() {
            self.add_notice(
                tr("The system policy does not allow the tmux integration.").to_owned(),
            );
            return Task::none();
        }
        let Some(launch) = self.focused().launch.clone() else {
            self.add_notice(
                tr("Connect with tmux works from a pane opened for an ssh host.").to_owned(),
            );
            return Task::none();
        };
        if launch.connect != Connect::Ssh {
            self.add_notice(tr("The tmux integration works with ssh hosts only.").to_owned());
            return Task::none();
        }
        let host = hosts::printable(&launch.title());
        if let Some(id) = self.tmux_link_for(&launch) {
            if self.tmux.links.get(&id).map(|state| state.phase) == Some(Phase::Detached) {
                return self.tmux_reconnect(id);
            }
            if let Some(index) = self
                .w
                .tabs
                .iter()
                .position(|tab| tab.tmux.is_some_and(|r| r.link == id))
            {
                self.select_tab(index);
            }
            self.show_toast(fill(
                tr("Already connected to tmux on {host}."),
                &[("host", &host)],
            ));
            return Task::none();
        }
        let size = crate::grid_size_of(&self.focused().session);
        let id = self.tmux.next;
        self.tmux.next += 1;
        self.tmux
            .links
            .insert(id, LinkState::new(launch, self.w.key));
        let task = self.tmux_start(id);
        let waits = self.waits_for_stop(crate::sshmux_app::Waiter::Link(id));
        if let Some(link) = self.tmux.links.get(&id).and_then(LinkState::live) {
            // tmux lays out for 80×24 until it hears otherwise.
            link.size(cells(size.columns, 10), cells(size.lines, 5));
        }
        if waits || self.tmux_link(id).is_some() {
            self.show_toast(fill(
                tr("Connecting to tmux on {host}…"),
                &[("host", &host)],
            ));
        }
        task
    }

    /// The shared-connection options of the host's panes for the tmux link: the same decision
    /// host panes get (policy, settings, exceptions, the ssh configuration), so the link joins
    /// the host's shared connection when one is used, and needs no login of its own then.
    fn tmux_sharing_options(&self, launch: &Launch) -> Vec<String> {
        match self.sharing_decision(launch) {
            crate::sshmux::Decision::Share(options) => options,
            crate::sshmux::Decision::Own(_) => Vec::new(),
        }
    }

    /// The target of a running tmux link that was started over Patina's shared connection and
    /// may use the same master as `launch` (`sshmux::may_share`): it detaches when that
    /// connection ends.
    pub(crate) fn tmux_on_shared_connection(&self, launch: &Launch) -> Option<String> {
        self.tmux
            .links
            .values()
            .find(|state| {
                state.shared
                    && state.phase != Phase::Detached
                    && crate::sshmux::may_share(&state.launch, launch)
            })
            .map(|state| hosts::printable(&state.launch.title()))
    }

    /// The launches of the running links started over Patina's shared connection.
    pub(crate) fn tmux_shared_launches(&self) -> Vec<Launch> {
        self.tmux
            .links
            .values()
            .filter(|state| state.shared && state.phase != Phase::Detached)
            .map(|state| state.launch.clone())
            .collect()
    }

    /// The stop of a suspect shared connection ended (`sshmux_app.rs`): the link `id` that
    /// waited for it starts now, unless it was closed or started meanwhile.
    pub(crate) fn tmux_start_after_stop(&mut self, id: LinkId) -> Task<Message> {
        let waiting = self
            .tmux
            .links
            .get(&id)
            .is_some_and(|state| state.live().is_none());
        if !waiting {
            return Task::none();
        }
        let task = self.tmux_start(id);
        if self.tab().tmux.is_some_and(|r| r.link == id) {
            self.tmux_area_changed(self.w.active);
        }
        task
    }

    /// Starts the link `id` (again): its ports are attached to it. A link that cannot start
    /// gives a notice; its tabs stay ended. Over a shared connection that may have died with
    /// the network it waits for that connection's stop first.
    fn tmux_start(&mut self, id: LinkId) -> Task<Message> {
        let Some(launch) = self.tmux.links.get(&id).map(|state| state.launch.clone()) else {
            return Task::none();
        };
        if let Some(task) = self.stop_suspect_first(crate::sshmux_app::Waiter::Link(id), &launch) {
            return task;
        }
        let sharing = self.tmux_sharing_options(&launch);
        let shared = !sharing.is_empty();
        if shared {
            self.note_shared(&launch);
        }
        let started = tmux_link::argv(&launch, &sharing).and_then(|(program, args)| {
            let program = self.tmux_program(program)?;
            Link::start(&program, &args).map_err(|err| hosts::printable(&err.to_string()))
        });
        match started {
            Ok((link, events)) => {
                let Some(state) = self.tmux.links.get_mut(&id) else {
                    return Task::none();
                };
                state.generation += 1;
                state.phase = Phase::Starting;
                state.shared = shared;
                state.captured.clear();
                state.listed = false;
                state.last_size = None;
                state.force_size = true;
                for (pane, (_, port)) in &state.ports {
                    port.attach(link.sender());
                    link.add_feed(*pane, port.feed());
                }
                state.link = Some(link);
                let generation = state.generation;
                log::info!("tmux link started");
                self.tmux_set_status(id, connection::Status::Running);
                let Some(state) = self.tmux.links.get_mut(&id) else {
                    return Task::none();
                };
                events_task(state, id, generation, events)
            }
            Err(error) => {
                log::warn!("tmux link could not start");
                self.add_notice(fill(
                    tr("Could not connect with tmux to {host}: {error}"),
                    &[
                        ("host", &hosts::printable(&launch.title())),
                        ("error", &error),
                    ],
                ));
                self.tmux_settle(id);
                Task::none()
            }
        }
    }

    /// The program the link starts: ssh as `hosts::command` names it.
    #[cfg(not(test))]
    fn tmux_program(&self, program: String) -> Result<String, String> {
        Ok(program)
    }

    /// Tests: the fake ssh, never the real one.
    #[cfg(test)]
    fn tmux_program(&self, _program: String) -> Result<String, String> {
        self.tmux
            .fake_ssh
            .as_ref()
            .map(|path| path.display().to_string())
            .ok_or_else(|| "tests start no ssh".to_owned())
    }

    /// The link `id` is over: with tabs left it waits for Reconnect (its panes ended), else it
    /// is forgotten.
    fn tmux_settle(&mut self, id: LinkId) {
        if self.tmux_has_tabs(id) {
            if let Some(state) = self.tmux.links.get_mut(&id) {
                state.phase = Phase::Detached;
                state.link = None;
                state.captured.clear();
                for (_, port) in state.ports.values() {
                    port.detach();
                }
            }
            self.tmux_set_status(id, connection::Status::Ended { code: None });
        } else {
            self.tmux.links.remove(&id);
        }
    }

    /// Whether a window has a tab of the link `id`.
    fn tmux_has_tabs(&self, id: LinkId) -> bool {
        self.windows()
            .flat_map(|win| &win.tabs)
            .any(|tab| tab.tmux.is_some_and(|r| r.link == id))
    }

    /// Sets the status of every pane of the link `id` (Ended shows the bar with Reconnect).
    fn tmux_set_status(&mut self, id: LinkId, status: connection::Status) {
        for tab in crate::windows::all_tabs_mut(&mut self.w, &mut self.parked) {
            for (_, pane) in tab.panes.iter_mut() {
                if pane.tmux.is_some_and(|r| r.link == id) && pane.status != status {
                    pane.status = status;
                    pane.line.reset();
                    pane.cache.clear();
                }
            }
        }
    }

    /// The link `id` while it runs.
    fn tmux_link(&self, id: LinkId) -> Option<&Link> {
        self.tmux.links.get(&id).and_then(LinkState::live)
    }

    /// The index in the acting window of the tab of tmux window `window`.
    fn tmux_tab_index(&self, link: LinkId, window: u32) -> Option<usize> {
        self.w
            .tabs
            .iter()
            .position(|tab| tab.tmux == Some(TabRef { link, window }))
    }

    /// An event of a link.
    pub(crate) fn tmux_message(&mut self, msg: Msg) -> Task<Message> {
        let Msg::Link {
            link,
            generation,
            event,
        } = msg;
        if self
            .tmux
            .links
            .get(&link)
            .is_none_or(|state| state.generation != generation)
        {
            return Task::none();
        }
        match event {
            LinkEvent::Ready { version } => {
                let Some(state) = self.tmux.links.get_mut(&link) else {
                    return Task::none();
                };
                state.phase = Phase::Attached;
                let host = hosts::printable(&state.launch.title());
                log::info!("tmux link attached (tmux {version})");
                self.show_toast(fill(tr("Connected to tmux on {host}."), &[("host", &host)]));
            }
            LinkEvent::Windows { windows, more } => return self.tmux_windows(link, &windows, more),
            LinkEvent::Panes(list) => self.tmux_panes(link, &list),
            LinkEvent::Layout { window, layout } => {
                return self.tmux_layout_changed(link, window, layout)
            }
            LinkEvent::WindowClosed(window) => {
                if let Some(state) = self.tmux.links.get_mut(&link) {
                    state.layouts.remove(&window);
                }
                if let Some(index) = self.tmux_tab_index(link, window) {
                    let id = self.w.tabs[index].id;
                    self.tmux_drop_tab(id);
                }
            }
            LinkEvent::WindowRenamed { window, name } => {
                if let Some(index) = self.tmux_tab_index(link, window) {
                    self.w.tabs[index].title = Some(tab_title(&name, window));
                }
            }
            LinkEvent::Ended(end) => self.tmux_ended(link, &end),
        }
        Task::none()
    }

    /// The windows of the session: tabs for new ones (after the link's last tab), the layout
    /// for known ones, and the tabs of windows that are gone close. Then the panes are listed
    /// (for their content).
    fn tmux_windows(&mut self, link: LinkId, windows: &[WindowInfo], more: bool) -> Task<Message> {
        let Some(state) = self.tmux.links.get_mut(&link) else {
            return Task::none();
        };
        let first = !std::mem::replace(&mut state.listed, true);
        let select_new = std::mem::take(&mut state.select_new);
        for info in windows {
            state.layouts.insert(info.id, info.layout.clone());
        }
        if more && first {
            self.add_notice(fill(
                tr("tmux has more than {count} windows; the others are not shown."),
                &[("count", &tmux_link::MAX_WINDOWS.to_string())],
            ));
        }
        let mut tasks = Vec::new();
        let mut short = false;
        let mut added = None;
        for info in windows {
            match self.tmux_tab_index(link, info.id) {
                Some(index) => {
                    let (task, complete) = self.tmux_apply_layout(index, link, &info.layout);
                    tasks.push(task);
                    short |= !complete;
                    if let Some(index) = self.tmux_tab_index(link, info.id) {
                        self.w.tabs[index].title = Some(tab_title(&info.name, info.id));
                    }
                }
                None => match self.tmux_build_tab(link, info) {
                    Some(task) => {
                        tasks.push(task);
                        added = Some(info.id);
                    }
                    None => short = true,
                },
            }
        }
        let listed: HashSet<u32> = windows.iter().map(|info| info.id).collect();
        let gone: Vec<TabId> = self
            .w
            .tabs
            .iter()
            .filter(|tab| {
                tab.tmux
                    .is_some_and(|r| r.link == link && !listed.contains(&r.window))
            })
            .map(|tab| tab.id)
            .collect();
        for id in gone {
            self.tmux_drop_tab(id);
        }
        if short {
            self.add_notice(
                tr("Patina's pane limit is reached: not every tmux pane can be shown.").to_owned(),
            );
        }
        let shown = if first {
            windows.iter().find(|info| info.active).map(|info| info.id)
        } else if select_new {
            added
        } else {
            None
        };
        if let Some(index) = shown.and_then(|window| self.tmux_tab_index(link, window)) {
            self.select_tab(index);
        }
        if let Some(link) = self.tmux_link(link) {
            link.sender().send(TmuxCommand::ListPanes);
        }
        Task::batch(tasks)
    }

    /// A tab for the tmux window `info`, one pane per tmux pane (`None`: one could not be
    /// made, the pane limit; the others are dropped again).
    fn tmux_build_tab(&mut self, link: LinkId, info: &WindowInfo) -> Option<Task<Message>> {
        let tree = tmux_layout::tree(&info.layout);
        let sizes: HashMap<u32, (u16, u16)> = info
            .layout
            .panes()
            .into_iter()
            .map(|(pane, columns, lines)| (pane, (columns, lines)))
            .collect();
        // The panes count against the pane limit while the tab is built.
        let unplaced = self.recovery.unplaced;
        let mut made = Vec::new();
        let config = tmux_layout::configuration(&tree, &mut |pane| {
            let (columns, lines) = sizes.get(&pane).copied()?;
            let size = virtual_grid(columns, lines);
            let new = self.tmux_spawn(link, pane, size)?;
            self.count_unplaced(&new);
            made.push(new.id);
            Some(new)
        });
        self.recovery.unplaced = unplaced;
        let Some(config) = config else {
            // The panes made are gone with the configuration; so are their ports.
            if let Some(state) = self.tmux.links.get_mut(&link) {
                forget_ports(state, |owner| made.contains(&owner));
            }
            return None;
        };
        let panes = crate::pages::Panes::from_configuration(config, &|pane: &Pane| pane.id)?;
        let mut tab = self.new_tab_of(panes);
        tab.tmux = Some(TabRef {
            link,
            window: info.id,
        });
        tab.title = Some(tab_title(&info.name, info.id));
        // After the link's last tab, else after the visible one (never among pinned tabs).
        let after = self
            .w
            .tabs
            .iter()
            .rposition(|tab| tab.tmux.is_some_and(|r| r.link == link))
            .unwrap_or(self.w.active);
        let at = (after + 1).clamp(self.pinned_count(), self.w.tabs.len());
        self.w.tabs.insert(at, tab);
        if at <= self.w.active {
            self.w.active += 1;
        }
        let tasks: Vec<_> = made
            .into_iter()
            .map(|id| self.auto_record_if_due(id))
            .collect();
        Some(Task::batch(tasks))
    }

    /// A pane for tmux pane `pane` of the link (its terminal `size` as tmux has it), fed and
    /// typed into through the link. `None` at the pane limit or if it cannot be made.
    fn tmux_spawn(&mut self, link: LinkId, pane: u32, size: GridSize) -> Option<Pane> {
        let host = self.tmux.links.get(&link)?.launch.host.clone();
        if self.pane_limit_reached() {
            return None;
        }
        let id = self.next_id;
        let made = Session::virtual_pane(
            id,
            size,
            crate::cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        )
        .and_then(|(session, port)| {
            Ok((
                session,
                PanePort::bind(port.peer, port.end, port.restored, pane)?,
            ))
        });
        let (session, port) = match made {
            Ok(made) => made,
            Err(err) => {
                log::warn!("a tmux pane could not be made: {}", err.kind());
                return None;
            }
        };
        self.next_id += 1;
        // Images as in every pane of a host.
        session.set_remote(true);
        let mut new = Pane::new(id, session);
        new.editor = editor_app::PaneEditor::for_new_pane(self.settings.editor.enabled);
        new.live = guard::is_live(&host, &self.settings.broadcast.live_pattern);
        new.note = self.note_for(Some(host.as_str()));
        new.host = Some(host);
        new.tmux = Some(PaneRef { link, pane });
        let state = self.tmux.links.get_mut(&link)?;
        if let Some(link) = state.live() {
            port.attach(link.sender());
            link.add_feed(pane, port.feed());
        }
        state.captured.remove(&pane);
        // A pane tmux moved to another window: the old Patina pane loses its port (it ends).
        state.ports.insert(pane, (id, port));
        Some(new)
    }

    /// The panes of the session: those not filled yet ask for their content.
    fn tmux_panes(&mut self, link: LinkId, list: &[PaneLine]) {
        let Some(state) = self.tmux.links.get_mut(&link) else {
            return;
        };
        let Some(live) = state
            .link
            .as_ref()
            .filter(|_| state.phase != Phase::Detached)
        else {
            return;
        };
        for line in list {
            // Only panes of windows it knows (a window still coming is listed again).
            if state.layouts.contains_key(&line.window)
                && state.ports.contains_key(&line.id)
                && state.captured.insert(line.id)
            {
                live.capture(line.id, line.info);
            }
        }
    }

    /// tmux changed the layout of `window` (a split, a pane gone, a resize).
    fn tmux_layout_changed(&mut self, link: LinkId, window: u32, layout: Cell) -> Task<Message> {
        if let Some(state) = self.tmux.links.get_mut(&link) {
            state.layouts.insert(window, layout.clone());
        }
        // A new window comes with the window list (`%window-add` asks for it).
        let Some(index) = self.tmux_tab_index(link, window) else {
            return Task::none();
        };
        let (task, complete) = self.tmux_apply_layout(index, link, &layout);
        if !complete {
            self.add_notice(
                tr("Patina's pane limit is reached: not every tmux pane can be shown.").to_owned(),
            );
        }
        if let Some(link) = self.tmux_link(link) {
            link.sender().send(TmuxCommand::ListPanes);
        }
        task
    }

    /// Arranges tab `index` as `layout`: new tmux panes get panes, gone ones close, the
    /// terminals get tmux's sizes. Returns the evidence log tasks of new panes, and whether
    /// every pane could be shown.
    fn tmux_apply_layout(
        &mut self,
        index: usize,
        link: LinkId,
        layout: &Cell,
    ) -> (Task<Message>, bool) {
        let tree = tmux_layout::tree(layout);
        let wanted = layout.panes();
        let present: HashSet<u32> = self.w.tabs[index]
            .panes
            .iter()
            .filter_map(|(_, pane)| pane.tmux.map(|r| r.pane))
            .collect();
        let wanted_ids: HashSet<u32> = wanted.iter().map(|(pane, _, _)| *pane).collect();
        let going: Vec<PaneId> = self.w.tabs[index]
            .panes
            .iter()
            .filter(|(_, pane)| pane.tmux.is_some_and(|r| !wanted_ids.contains(&r.pane)))
            .map(|(_, pane)| pane.id)
            .collect();
        let mut fresh = HashMap::new();
        let mut made = Vec::new();
        for &(pane, columns, lines) in &wanted {
            if present.contains(&pane) {
                continue;
            }
            let size = virtual_grid(columns, lines);
            if let Some(new) = self.tmux_spawn(link, pane, size) {
                made.push(new.id);
                fresh.insert(pane, new);
            }
        }
        let focused = self.w.tabs[index]
            .panes
            .get(self.w.tabs[index].focus())
            .map(|pane| pane.id);
        // A pane that could not be made (the pane limit) leaves the tab as it is.
        let complete = wanted
            .iter()
            .all(|(pane, _, _)| present.contains(pane) || fresh.contains_key(pane));
        let mut dropped = Vec::new();
        if complete {
            // Panes about to go: their evidence logs end, the rules forget them.
            for id in going {
                let _ = self.stop_recording(id);
                self.rules.runtime.pane_closed(id);
            }
            let id_of = |pane: &Pane| pane.tmux.map_or(u32::MAX, |r| r.pane);
            match tmux_layout::apply(
                &mut self.w.tabs[index].panes,
                &tree,
                id_of,
                |pane: &Pane| pane.id,
                &mut fresh,
            ) {
                Ok(gone) => dropped = gone,
                Err(ApplyError::Missing(pane)) => {
                    log::debug!("tmux layout: pane %{pane} is missing");
                }
                Err(ApplyError::NoKeeper) => {
                    // Not one pane stays: a new grid of the fresh panes.
                    let config = tmux_layout::configuration(&tree, &mut |pane| fresh.remove(&pane));
                    let new = config.and_then(|config| {
                        crate::pages::Panes::from_configuration(config, &|pane: &Pane| pane.id)
                    });
                    if let Some(mut new) = new {
                        new.set_tab(self.w.tabs[index].id);
                        let old = std::mem::replace(&mut self.w.tabs[index].panes, new);
                        dropped.extend(old.into_values());
                    }
                }
            }
        }
        // Panes that are no tmux panes never belong here: they move to a tab of their own.
        let mut forget: HashSet<PaneId> = fresh.values().map(|pane| pane.id).collect();
        for pane in dropped {
            if pane.tmux.is_none() {
                self.tmux_rehome(pane);
            } else {
                forget.insert(pane.id);
            }
        }
        made.retain(|id| !forget.contains(id));
        drop(fresh);
        if let Some(state) = self.tmux.links.get_mut(&link) {
            forget_ports(state, |owner| forget.contains(&owner));
        }
        let metrics = self.metrics;
        let sizes: HashMap<u32, (u16, u16)> = wanted
            .iter()
            .map(|(pane, columns, lines)| (*pane, (*columns, *lines)))
            .collect();
        let tab = &mut self.w.tabs[index];
        for (_, pane) in tab.panes.iter_mut() {
            let Some(&(columns, lines)) = pane.tmux.and_then(|r| sizes.get(&r.pane)) else {
                continue;
            };
            let current = pane.session.window_size();
            let grid = virtual_grid(columns, lines);
            if (
                usize::from(current.num_cols),
                usize::from(current.num_lines),
            ) != (grid.columns, grid.lines)
            {
                let own = pane.metrics(metrics);
                pane.resize_grid(grid, own);
            }
            pane.cache.clear();
        }
        let handle = focused
            .and_then(|id| tab.panes.iter().find(|(_, pane)| pane.id == id))
            .or_else(|| tab.panes.iter().next())
            .map(|(handle, _)| handle);
        if let Some(handle) = handle {
            tab.panes.set_focus(handle);
        }
        let tasks: Vec<_> = made
            .into_iter()
            .map(|id| self.auto_record_if_due(id))
            .collect();
        (Task::batch(tasks), complete)
    }

    /// A pane that is no tmux pane but ended up in a tmux tab gets a tab of its own.
    fn tmux_rehome(&mut self, pane: Pane) {
        let panes = crate::pages::Panes::new(pane.id, pane);
        let tab = self.new_tab_of(panes);
        self.w.tabs.push(tab);
    }

    /// Puts `pane` into a tab of its own when the visible tab is a tmux tab (tmux arranges
    /// those); gives it back otherwise.
    pub(crate) fn tmux_keep_out(&mut self, pane: Pane) -> Option<Pane> {
        if self.tab().tmux.is_none() {
            return Some(pane);
        }
        self.tmux_rehome(pane);
        self.select_tab(self.w.tabs.len() - 1);
        None
    }

    /// Takes the tab `id` of a tmux window away (the window closed, or is gone from tmux's
    /// list). The window's last tab gives way to a fresh shell first.
    fn tmux_drop_tab(&mut self, id: TabId) {
        if self.w.tabs.len() == 1 {
            self.new_tab();
        }
        let Some(index) = self.tab_index(id) else {
            return;
        };
        if self.w.tabs.len() == 1 {
            // No shell could start: the tab stays, ended.
            for (_, pane) in self.w.tabs[index].panes.iter_mut() {
                pane.status = connection::Status::Ended { code: None };
                pane.cache.clear();
            }
            return;
        }
        let ids: Vec<PaneId> = self.w.tabs[index]
            .panes
            .iter()
            .map(|(_, pane)| pane.id)
            .collect();
        for id in ids {
            self.rules.runtime.pane_closed(id);
        }
        self.stop_recordings_in_tab(index);
        drop(self.detach_tab(index));
        self.prune_input_lines();
        self.tmux_prune_links();
    }

    /// The link ended: says why, and its tabs wait for Reconnect (ended).
    fn tmux_ended(&mut self, link: LinkId, end: &End) {
        let Some(state) = self.tmux.links.get(&link) else {
            return;
        };
        let host = hosts::printable(&state.launch.title());
        let ready = state.phase == Phase::Attached;
        log::info!("tmux link ended: {}", end.kind());
        let host_only = [("host", host.as_str())];
        let (mut text, notice) = match end {
            End::NoTmux => (
                fill(
                    tr("tmux is not installed on {host}. Patina never installs anything on a host."),
                    &host_only,
                ),
                true,
            ),
            End::TooOld(version) => (
                fill(
                    tr("tmux {version} on {host} is too old: the tmux integration needs tmux 3.2 or newer."),
                    &[("version", version.as_str()), ("host", host.as_str())],
                ),
                true,
            ),
            End::NoAnswer => (
                fill(
                    tr("tmux on {host} did not answer. The tmux integration needs tmux 3.2 or newer."),
                    &host_only,
                ),
                true,
            ),
            End::Failed {
                message: Some(message),
                ..
            } => (
                fill(
                    tr("Could not connect with tmux to {host}: {error}"),
                    &[("host", host.as_str()), ("error", message.as_str())],
                ),
                true,
            ),
            End::Failed { message: None, .. } => (
                fill(tr("Could not connect with tmux to {host}."), &host_only),
                true,
            ),
            End::Exited {
                requested: true, ..
            } => (
                fill(
                    tr("Detached from tmux on {host}. The tmux session keeps running there."),
                    &host_only,
                ),
                false,
            ),
            // Another tmux client detached this one: the session runs on.
            End::Exited {
                reason: Some(reason),
                ..
            } if reason.starts_with("detached") => (
                fill(
                    tr("Detached from tmux on {host}. The tmux session keeps running there."),
                    &host_only,
                ),
                true,
            ),
            // tmux gives no reason (3.6 sends a bare `%exit` for a detach by another client,
            // the end of the session and `kill-server` alike): say only what is known.
            End::Exited { .. } => (
                fill(tr("tmux on {host} closed the connection."), &host_only),
                true,
            ),
            End::Lost => (
                fill(tr("The connection to tmux on {host} was lost."), &host_only),
                true,
            ),
            End::Protocol => (
                fill(
                    tr("tmux on {host} sent data Patina cannot read; the connection was closed."),
                    &host_only,
                ),
                true,
            ),
        };
        // ssh gave up before tmux answered: without a key, an agent or a shared connection it
        // cannot log in (it never asks for a password here).
        if !ready
            && matches!(
                end,
                End::Failed {
                    code: Some(255),
                    ..
                }
            )
        {
            text += " ";
            text += tr("Connecting with tmux needs a key, an agent or a shared connection: Patina cannot ask for a password here.");
        }
        if notice {
            self.add_notice(text);
        } else {
            self.show_toast(text);
        }
        self.tmux_settle(link);
    }

    /// Reconnect of the link `id`: the same tabs and panes show the session again.
    pub(crate) fn tmux_reconnect(&mut self, id: LinkId) -> Task<Message> {
        if !policy::current().tmux_allowed() {
            self.add_notice(
                tr("The system policy does not allow the tmux integration.").to_owned(),
            );
            return Task::none();
        }
        let Some(state) = self.tmux.links.get(&id) else {
            return Task::none();
        };
        if state.phase != Phase::Detached {
            return Task::none();
        }
        let host = hosts::printable(&state.launch.title());
        let task = self.tmux_start(id);
        if self.tmux_link(id).is_some() || self.waits_for_stop(crate::sshmux_app::Waiter::Link(id))
        {
            self.show_toast(fill(
                tr("Connecting to tmux on {host}…"),
                &[("host", &host)],
            ));
            if self.tab().tmux.is_some_and(|r| r.link == id) {
                self.tmux_area_changed(self.w.active);
            }
        }
        task
    }

    /// R or "Reconnect" in an ended tmux pane.
    pub(crate) fn tmux_reconnect_pane(&mut self, id: PaneId) -> Option<Task<Message>> {
        let link = self.pane_by_id(id)?.tmux?.link;
        Some(self.tmux_reconnect(link))
    }

    /// "Reconnect tmux": the link of the visible tab, else that of the focused host pane.
    pub(crate) fn tmux_reconnect_focused(&mut self) -> Task<Message> {
        let link = self.tab().tmux.map(|r| r.link).or_else(|| {
            let launch = self.focused().launch.as_ref()?;
            self.tmux_link_for(launch)
        });
        match link {
            Some(link) => self.tmux_reconnect(link),
            None => Task::none(),
        }
    }

    /// "Detach from tmux" in a tmux tab.
    pub(crate) fn tmux_detach_focused(&mut self) {
        if let Some(link) = self.tab().tmux.and_then(|r| self.tmux_link(r.link)) {
            link.detach();
        }
    }

    /// "New tmux window" in a tmux tab: its tab comes with tmux's answer.
    pub(crate) fn tmux_new_window(&mut self) {
        let Some(id) = self.tab().tmux.map(|r| r.link) else {
            return;
        };
        if let Some(state) = self.tmux.links.get_mut(&id) {
            if let Some(link) = state.live() {
                link.sender().send(TmuxCommand::NewWindow);
                state.select_new = true;
            }
        }
    }

    /// The split shortcuts in a tmux tab split the focused tmux pane (tmux makes the pane and
    /// reports the new layout). True if the visible tab is a tmux tab (then nothing else
    /// happens).
    pub(crate) fn tmux_split(&mut self, axis: Axis) -> bool {
        let Some(tab) = self.tab().tmux else {
            return false;
        };
        match (self.tmux_link(tab.link), self.focused().tmux) {
            (Some(link), Some(pane)) => link.sender().send(TmuxCommand::Split {
                pane: pane.pane,
                right: axis == Axis::Vertical,
            }),
            _ => self.show_toast(tr("Not available in tmux tabs.").to_owned()),
        }
        true
    }

    /// Closing a pane of a running tmux connection detaches it instead (the session keeps
    /// running on the host): true then. Ended tmux panes close as usual.
    pub(crate) fn tmux_intercept_close_pane(&mut self, index: usize, handle: PaneId) -> bool {
        let Some(r) = self
            .w
            .tabs
            .get(index)
            .and_then(|tab| tab.panes.get(handle))
            .and_then(|pane| pane.tmux)
        else {
            return false;
        };
        match self.tmux_link(r.link) {
            Some(link) => {
                link.detach();
                true
            }
            None => false,
        }
    }

    /// The tabs of `ids` that close as usual: those of a running tmux connection detach it
    /// instead.
    pub(crate) fn tmux_intercept_close_tabs(&mut self, ids: Vec<TabId>) -> Vec<TabId> {
        let mut keep = Vec::new();
        let mut detached = HashSet::new();
        for id in ids {
            let link = self
                .tab_index(id)
                .and_then(|index| self.w.tabs[index].tmux)
                .map(|r| r.link);
            match link.and_then(|link| self.tmux_link(link).map(|live| (link, live))) {
                Some((link, live)) => {
                    if detached.insert(link) {
                        live.detach();
                    }
                }
                None => keep.push(id),
            }
        }
        keep
    }

    /// The panes of tab `index` got new areas: the client size tmux lays out for follows
    /// (from the visible tab of a running connection only).
    pub(crate) fn tmux_area_changed(&mut self, index: usize) {
        if index != self.w.active {
            return;
        }
        let Some(r) = self.w.tabs.get(index).and_then(|tab| tab.tmux) else {
            return;
        };
        let metrics = self.metrics;
        let tab = &self.w.tabs[index];
        let Some(state) = self.tmux.links.get_mut(&r.link) else {
            return;
        };
        if state.phase == Phase::Detached {
            return;
        }
        let Some(layout) = state.layouts.get(&r.window) else {
            return;
        };
        let cells_of = |id: u32| -> Option<(u16, u16)> {
            let pane = tab
                .panes
                .iter()
                .map(|(_, pane)| pane)
                .find(|pane| pane.tmux.is_some_and(|t| t.pane == id))?;
            if pane.area.width < 1.0 || pane.area.height < 1.0 {
                return None;
            }
            let grid = crate::grid_size(pane.area, pane.metrics(metrics));
            Some((cells(grid.columns, 1), cells(grid.lines, 1)))
        };
        let Some((columns, lines)) = tmux_layout::client_size(layout, cells_of) else {
            return;
        };
        let changed = state.force_size
            || state.last_size.is_none_or(|(c, l)| {
                c.abs_diff(columns) >= SIZE_STEP || l.abs_diff(lines) >= SIZE_STEP
            });
        if !changed {
            return;
        }
        state.force_size = false;
        state.last_size = Some((columns, lines));
        if let Some(link) = state.live() {
            link.size(columns, lines);
        }
    }

    /// The window or the cell size changed: the next client size is sent even if it hardly
    /// changed.
    pub(crate) fn tmux_force_size(&mut self) {
        for state in self.tmux.links.values_mut() {
            state.force_size = true;
        }
    }

    /// Ports whose pane is gone go; a link without tabs (that is not still coming up) is
    /// detached and forgotten.
    pub(crate) fn tmux_prune_links(&mut self) {
        if self.tmux.links.is_empty() {
            return;
        }
        let mut alive: HashSet<PaneId> = HashSet::new();
        let mut with_tabs: HashSet<LinkId> = HashSet::new();
        for tab in self.windows().flat_map(|win| &win.tabs) {
            if let Some(r) = tab.tmux {
                with_tabs.insert(r.link);
            }
            alive.extend(tab.panes.iter().map(|(_, pane)| pane.id));
        }
        let mut idle = Vec::new();
        for (id, state) in &mut self.tmux.links {
            forget_ports(state, |owner| !alive.contains(&owner));
            let settled = match state.phase {
                Phase::Starting => false,
                Phase::Attached => state.listed,
                Phase::Detached => true,
            };
            if settled && !with_tabs.contains(id) {
                idle.push(*id);
            }
        }
        for id in idle {
            if let Some(state) = self.tmux.links.remove(&id) {
                if let Some(link) = state.live() {
                    link.detach();
                }
                log::info!("tmux link without tabs closed");
            }
        }
    }

    /// Quit: every link ends (the sessions keep running on their hosts).
    pub(crate) fn tmux_kill_all(&mut self) {
        for state in self.tmux.links.values() {
            if let Some(link) = &state.link {
                link.kill();
            }
        }
        self.tmux.links.clear();
    }

    /// Moving panes or tabs, divider drags and the like in a tmux tab: tmux arranges it, so a
    /// short hint says no (true). False in other tabs.
    pub(crate) fn tmux_guard(&mut self) -> bool {
        if self.tab().tmux.is_none() {
            return false;
        }
        self.show_toast(tr("Not available in tmux tabs.").to_owned());
        true
    }

    /// The host of the link `id` as its panes' bar names it.
    pub(crate) fn tmux_title(&self, id: LinkId) -> String {
        self.tmux
            .links
            .get(&id)
            .map(|state| hosts::printable(&state.launch.title()))
            .unwrap_or_default()
    }
}

/// Takes away the ports of the Patina panes `gone` says, with their feeds.
fn forget_ports(state: &mut LinkState, gone: impl Fn(PaneId) -> bool) {
    let panes: Vec<u32> = state
        .ports
        .iter()
        .filter(|(_, (owner, _))| gone(*owner))
        .map(|(pane, _)| *pane)
        .collect();
    for pane in panes {
        state.ports.remove(&pane);
        state.captured.remove(&pane);
        if let Some(link) = state.live() {
            link.remove_feed(pane);
        }
    }
}

#[cfg(test)]
impl App {
    /// Tests: hands the events that arrived to the app (through `update`, as the stream
    /// does); whether there were any.
    pub(crate) fn tmux_pump(&mut self) -> bool {
        let mut arrived = Vec::new();
        for (id, state) in &mut self.tmux.links {
            if let Some(events) = &mut state.events {
                while let Ok(event) = events.try_recv() {
                    arrived.push(Msg::Link {
                        link: *id,
                        generation: state.generation,
                        event,
                    });
                }
            }
        }
        let any = !arrived.is_empty();
        for msg in arrived {
            let _ = self.update(Message::Tmux(msg));
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use super::*;
    use crate::keymap::Action;
    use crate::palette_entries::Command;
    use crate::policy::Policy;
    use crate::test_dir::TempDir;
    use crate::test_env::key_press as press;

    #[test]
    fn huge_tmux_panes_get_a_terminal_of_bounded_size() {
        // Scrollback grows with the width: a flood into a pane of tmux's 10,000 columns would
        // cost gigabytes.
        assert_eq!(
            virtual_grid(10_000, 5_000),
            GridSize {
                columns: 1000,
                lines: 1000,
            }
        );
        assert_eq!(
            virtual_grid(80, 24),
            GridSize {
                columns: 80,
                lines: 24,
            }
        );
    }

    /// A layout as tmux writes it (with its checksum).
    fn layout(body: &str) -> String {
        format!("{:04x},{body}", crate::tmux_cm::checksum(body))
    }

    /// Writes the program `body` as `ssh` into `dir`.
    fn script(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("ssh");
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    /// A fake ssh with tmux in control mode behind it: it records its arguments and every
    /// command, answers each command with one block (the windows and panes from the files
    /// `windows` and `panes`, a capture with a fixed line) and sends what a test puts into
    /// `push` (notifications) between its answers. While the file `deaf` exists it answers
    /// nothing (a connection that broke without ssh noticing); with the file `quit` the next
    /// command makes it leave with a bare `%exit`, as tmux 3.6 does.
    fn fake_tmux(dir: &Path) -> PathBuf {
        let body = format!(
            r#"D='{dir}'
for a in "$@"; do printf '%s\n' "$a"; done > "$D/args"
rm -f "$D/stop"
printf '%%begin 1 1 0\n%%end 1 1 0\n%%session-changed $1 patina\n'
(
  while [ ! -e "$D/stop" ]; do
    if [ -e "$D/push" ]; then
      mv "$D/push" "$D/push.sent" && cat "$D/push.sent"
    fi
    sleep 0.05
  done
) &
n=10
while IFS= read -r line; do
  n=$((n+1))
  printf '%s\n' "$line" >> "$D/commands"
  [ -e "$D/deaf" ] && continue
  if [ -e "$D/quit" ]; then printf '%%exit\n'; touch "$D/stop"; exit 0; fi
  case "$line" in
    display-message*) body='3.4' ;;
    list-windows*) body=$(cat "$D/windows") ;;
    list-panes*) body=$(cat "$D/panes") ;;
    capture-pane*) body='hello from tmux' ;;
    *) body='' ;;
  esac
  if [ -n "$body" ]; then
    printf '%%begin 1 %d 1\n%s\n%%end 1 %d 1\n' "$n" "$body" "$n"
  else
    printf '%%begin 1 %d 1\n%%end 1 %d 1\n' "$n" "$n"
  fi
  case "$line" in
    detach-client*) printf '%%exit\n'; touch "$D/stop"; exit 0 ;;
  esac
done
touch "$D/stop"
"#,
            dir = dir.display()
        );
        script(dir, &body)
    }

    /// Two windows: "shell" (active) with %1 and %2 side by side, "logs" with %3.
    fn two_windows(dir: &Path) {
        let shell = layout("100x30,0,0{50x30,0,0,1,49x30,51,0,2}");
        let logs = layout("100x30,0,0,3");
        std::fs::write(
            dir.join("windows"),
            format!("@1 1 {shell} shell\n@2 0 {logs} logs"),
        )
        .unwrap();
        std::fs::write(
            dir.join("panes"),
            "%1 @1 0 0 0 0 0\n%2 @1 0 0 0 0 0\n%3 @2 0 0 0 0 0",
        )
        .unwrap();
    }

    /// Notifications for the fake to send (after the ones before were sent).
    fn push(dir: &Path, lines: &str) {
        wait(|| !dir.join("push").exists(), "the last push");
        let staged = dir.join("push.new");
        std::fs::write(&staged, lines).unwrap();
        std::fs::rename(&staged, dir.join("push")).unwrap();
    }

    fn wait(done: impl Fn() -> bool, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Hands the link's events to the app until `done` (at most 10 s).
    fn pump_until(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(app) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {:?}",
                app.notices
            );
            if !app.tmux_pump() {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    fn commands(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("commands")).unwrap_or_default()
    }

    /// The bytes typed into tmux pane `pane`, as hex, in order.
    fn keys_of(dir: &Path, pane: u32) -> Vec<String> {
        let prefix = format!("send-keys -t %{pane} -H ");
        commands(dir)
            .lines()
            .filter_map(|line| line.strip_prefix(&prefix))
            .flat_map(|hex| hex.split(' ').map(str::to_owned).collect::<Vec<_>>())
            .collect()
    }

    fn launch(connect: Connect) -> Launch {
        Launch {
            host: "web01".to_owned(),
            user: Some("tester".to_owned()),
            connect,
        }
    }

    /// An app whose focused pane was opened for the ssh host web01 (as tester), with the fake
    /// `ssh` in place of ssh.
    fn host_app(ssh: PathBuf) -> App {
        let mut app = crate::test_env::app();
        app.tmux.fake_ssh = Some(ssh);
        let pane = app.focused_mut();
        pane.launch = Some(launch(Connect::Ssh));
        pane.host = Some("web01".to_owned());
        app
    }

    fn tmux_tabs(app: &App) -> Vec<String> {
        app.w
            .tabs
            .iter()
            .filter(|tab| tab.tmux.is_some())
            .map(|tab| tab.title.clone().unwrap_or_default())
            .collect()
    }

    fn screen_has(app: &App, id: PaneId, text: &str) -> bool {
        app.pane_by_id(id)
            .is_some_and(|pane| pane.session.visible_text().contains(text))
    }

    /// Connects through the fake and waits until both windows are tabs and every pane shows
    /// its captured content.
    fn connected(dir: &Path) -> App {
        two_windows(dir);
        let mut app = host_app(fake_tmux(dir));
        let _ = app.run_palette_command(Command::TmuxConnect);
        pump_until(&mut app, "the tabs", |app| tmux_tabs(app).len() == 2);
        let ids: Vec<PaneId> = app
            .w
            .tabs
            .iter()
            .filter(|tab| tab.tmux.is_some())
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane.id))
            .collect();
        assert_eq!(ids.len(), 3);
        pump_until(&mut app, "the captured content", |app| {
            ids.iter().all(|id| screen_has(app, *id, "hello from tmux"))
        });
        app
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            let s = c.to_string();
            let _ = app.update(press(
                Key::Character(s.as_str().into()),
                Modifiers::empty(),
                Some(&s),
            ));
        }
    }

    fn enter(app: &mut App) {
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::empty(), None));
    }

    #[test]
    fn tmux_missing_on_the_host_gives_a_notice_and_no_tab() {
        let dir = TempDir::for_programs();
        let ssh = script(
            &dir,
            &format!(
                "for a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}/args'\nexit 120\n",
                dir.display()
            ),
        );
        let mut app = host_app(ssh);
        let tabs = app.w.tabs.len();
        let _ = app.run_palette_command(Command::TmuxConnect);
        pump_until(&mut app, "the end of the link", |app| {
            app.tmux.links.is_empty()
        });
        assert!(
            app.notices.iter().any(|notice| notice
                == "tmux is not installed on tester@web01. Patina never installs anything on a host."),
            "{:?}",
            app.notices
        );
        assert_eq!(app.w.tabs.len(), tabs, "no tab was added");
        // ssh got exactly the link's arguments: no shell, the host after `--`, the fixed
        // remote command.
        let (_, args) = tmux_link::argv(&launch(Connect::Ssh), &[]).unwrap();
        let expected: String = args.iter().map(|arg| format!("{arg}\n")).collect();
        assert_eq!(std::fs::read_to_string(dir.join("args")).unwrap(), expected);
        // Nothing is offered as connected; connecting again is.
        let info = app.tmux_palette().expect("allowed");
        assert_eq!(info.connect.as_deref(), Some("tester@web01"));
        assert!(!info.reconnect && !info.attached_tab);
    }

    #[test]
    fn windows_become_tabs_and_typing_goes_through_tmux() {
        let dir = TempDir::for_programs();
        let mut app = connected(&dir);
        assert_eq!(tmux_tabs(&app), ["shell (tmux)", "logs (tmux)"]);
        // tmux's active window is shown; its panes have tmux's sizes and no process.
        assert_eq!(app.tab().title.as_deref(), Some("shell (tmux)"));
        let sizes: Vec<(u16, u16)> = app
            .tab()
            .ordered_panes()
            .map(|pane| {
                let size = pane.session.window_size();
                (size.num_cols, size.num_lines)
            })
            .collect();
        assert_eq!(sizes, [(50, 30), (49, 30)]);
        let pane = app.focused();
        assert_eq!(pane.tmux.map(|r| r.pane), Some(1));
        assert_eq!(pane.host.as_deref(), Some("web01"));
        assert!(pane.launch.is_none() && pane.session.is_virtual());
        // tmux tabs are kept nowhere: the session has the host pane's tab only.
        assert_eq!(app.snapshot().tabs.len(), 1);
        assert!(app.tmux_palette().is_some_and(|info| info.attached_tab));
        // Typing leaves as hex through send-keys, for the focused tmux pane.
        type_text(&mut app, "ls");
        enter(&mut app);
        wait(|| keys_of(&dir, 1) == ["6c", "73", "0d"], "the typed keys");
        assert!(keys_of(&dir, 2).is_empty());
        // Output tmux sends shows in its pane.
        let id = app.focused().id;
        push(&dir, "%output %1 out-from-tmux\\015\\012\n");
        pump_until(&mut app, "the output", |app| {
            screen_has(app, id, "out-from-tmux")
        });
        // A pane added in tmux appears in its tab; a renamed window renames its tab; a
        // closed window takes its tab away.
        let logs = layout("100x30,0,0[100x15,0,0,3,100x14,0,16,4]");
        std::fs::write(
            dir.join("panes"),
            "%1 @1 0 0 0 0 0\n%2 @1 0 0 0 0 0\n%3 @2 0 0 0 0 0\n%4 @2 0 0 0 0 0",
        )
        .unwrap();
        push(&dir, &format!("%layout-change @2 {logs} {logs} *\n"));
        pump_until(&mut app, "the new pane", |app| {
            app.w
                .tabs
                .iter()
                .any(|tab| tab.tmux.is_some_and(|r| r.window == 2) && tab.panes.len() == 2)
        });
        // The capture follows tmux's pane list, which the app has to take first.
        pump_until(&mut app, "its capture", |_| {
            commands(&dir).contains("capture-pane -p -e -J -t %4")
        });
        push(&dir, "%window-renamed @1 editor\n");
        pump_until(&mut app, "the new name", |app| {
            tmux_tabs(app).first().map(String::as_str) == Some("editor (tmux)")
        });
        push(&dir, "%window-close @2\n");
        pump_until(&mut app, "the closed window", |app| {
            tmux_tabs(app).len() == 1
        });
        // A window opened from Patina comes as a tab.
        let shell = layout("100x30,0,0{50x30,0,0,1,49x30,51,0,2}");
        let more = layout("100x30,0,0,5");
        std::fs::write(
            dir.join("windows"),
            format!("@1 0 {shell} editor\n@3 1 {more} new"),
        )
        .unwrap();
        let _ = app.run_palette_command(Command::TmuxNewWindow);
        wait(|| commands(&dir).contains("new-window\n"), "new-window");
        push(&dir, "%window-add @3\n");
        pump_until(&mut app, "the new window", |app| {
            app.tab().title.as_deref() == Some("new (tmux)")
        });
    }

    #[test]
    fn live_hosts_and_broadcast_apply_to_tmux_panes() {
        let dir = TempDir::for_programs();
        two_windows(&dir);
        let mut app = host_app(fake_tmux(&dir));
        app.settings.broadcast.live_pattern = "web*".to_owned();
        let _ = app.run_palette_command(Command::TmuxConnect);
        pump_until(&mut app, "the tabs", |app| tmux_tabs(app).len() == 2);
        assert!(app.focused().live, "web01 is a live host");
        // A dangerous command is held back at Enter: tmux gets the text, not the Enter.
        type_text(&mut app, "rm -rf /tmp/patina-none");
        enter(&mut app);
        assert!(app.w.pending_run.is_some());
        wait(|| keys_of(&dir, 1).len() == 23, "the typed text");
        std::thread::sleep(Duration::from_millis(200));
        assert!(!keys_of(&dir, 1).contains(&"0d".to_owned()));
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        // A broadcast over the tab types into both tmux panes.
        app.settings.broadcast.live_pattern = String::new();
        for (_, pane) in app.tab_mut().panes.iter_mut() {
            pane.live = false;
        }
        let _ =
            app.run_palette_command(Command::Broadcast(crate::broadcast_menu::Choice::AllInTab));
        type_text(&mut app, "x");
        wait(
            || {
                keys_of(&dir, 1).last().map(String::as_str) == Some("78")
                    && keys_of(&dir, 2) == ["78"]
            },
            "the broadcast keys",
        );
    }

    #[test]
    fn closing_detaches_and_r_reconnects_the_same_panes() {
        let dir = TempDir::for_programs();
        let mut app = connected(&dir);
        let ids = |app: &App| -> Vec<PaneId> {
            let mut ids: Vec<PaneId> = app
                .w
                .tabs
                .iter()
                .filter(|tab| tab.tmux.is_some())
                .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane.id))
                .collect();
            ids.sort_unstable();
            ids
        };
        let before = ids(&app);
        // Closing a pane detaches: nothing closes, the panes end with Reconnect.
        let _ = app.close_pane(app.tab().focus());
        wait(|| commands(&dir).contains("detach-client"), "the detach");
        pump_until(&mut app, "the detached panes", |app| {
            !app.focused().status.is_running()
        });
        assert_eq!(ids(&app), before);
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Detached from tmux on tester@web01. The tmux session keeps running there.")
        );
        assert!(app.tmux_palette().is_some_and(|info| info.reconnect));
        // Typing into an ended pane sends nothing.
        let typed = keys_of(&dir, 1).len();
        // R reconnects: the same panes show the session again, filled anew.
        let captures = commands(&dir).matches("capture-pane").count();
        let _ = app.update(press(
            Key::Character("r".into()),
            Modifiers::empty(),
            Some("r"),
        ));
        pump_until(&mut app, "the reconnect", |app| {
            app.tmux
                .links
                .values()
                .any(|state| state.phase == Phase::Attached)
        });
        pump_until(&mut app, "the new captures", |_| {
            commands(&dir).matches("capture-pane").count() == captures + 3
        });
        assert_eq!(ids(&app), before);
        assert!(app.focused().status.is_running());
        assert_eq!(keys_of(&dir, 1).len(), typed, "R was no input");
        // Closing the tab of an ended connection closes it.
        let _ = app.run_palette_command(Command::TmuxDetach);
        pump_until(&mut app, "the detach", |app| {
            !app.focused().status.is_running()
        });
        let tab = app.tab().id;
        let _ = app.close_tabs_checked(vec![tab]);
        assert!(app.tab_index(tab).is_none());
        assert_eq!(tmux_tabs(&app).len(), 1);
    }

    #[test]
    fn splits_go_to_tmux_and_moving_is_refused() {
        let dir = TempDir::for_programs();
        let mut app = connected(&dir);
        let _ = app.run_action(Action::SplitBeside);
        wait(
            || commands(&dir).contains("split-window -h -t %1\n"),
            "the split",
        );
        assert_eq!(app.tab().panes.len(), 2, "no pane of Patina's own");
        let _ = app.run_action(Action::SplitBelow);
        wait(
            || commands(&dir).contains("split-window -v -t %1\n"),
            "the split",
        );
        // tmux's new layout brings the pane.
        let shell = layout("100x30,0,0{50x30,0,0[50x15,0,0,1,50x14,0,16,6],49x30,51,0,2}");
        push(&dir, &format!("%layout-change @1 {shell} {shell} *\n"));
        pump_until(&mut app, "the third pane", |app| app.tab().panes.len() == 3);
        let order: Vec<u32> = app
            .tab()
            .ordered_panes()
            .filter_map(|pane| pane.tmux.map(|r| r.pane))
            .collect();
        assert_eq!(order, [1, 6, 2]);
        // Moving the tab, maximising and copying are not for tmux tabs.
        let tab = app.tab().id;
        let count = app.w.tabs.len();
        let _ = app.move_tab_to(tab, None, None);
        assert_eq!(app.w.tabs.len(), count);
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Not available in tmux tabs.")
        );
        app.toggle_maximise();
        assert!(app.tab().panes.maximized().is_none());
        app.duplicate_tab(app.w.active);
        assert_eq!(app.w.tabs.len(), count);
    }

    #[test]
    fn evidence_logs_record_tmux_panes() {
        let dir = TempDir::for_programs();
        let mut app = connected(&dir);
        app.recording_env = crate::recorder::Env {
            home: Some(dir.join("home")),
            xdg_config_home: Some(dir.join("config")),
            xdg_documents_dir: Some(dir.join("docs")),
        };
        let id = app.focused().id;
        let _ = app.run_palette_command(Command::Action(crate::keymap::Action::ToggleEvidenceLog));
        let path = app
            .pane_by_id(id)
            .and_then(|pane| pane.recording.as_ref())
            .map(|recording| recording.path.clone())
            .expect("the tmux pane records");
        push(&dir, "%output %1 evidence-ok\\015\\012\n");
        pump_until(&mut app, "the output", |app| {
            screen_has(app, id, "evidence-ok")
        });
        let _ = app.run_palette_command(Command::Action(crate::keymap::Action::ToggleEvidenceLog));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("evidence-ok"), "{text}");
    }

    /// An evidence log started on its own for the host (`auto_hosts`) as the tmux tabs are
    /// made gets what the panes print from then on, never the old screen captured at attach.
    #[test]
    fn an_automatic_evidence_log_leaves_the_captured_screen_out() {
        let dir = TempDir::for_programs();
        two_windows(&dir);
        let mut app = host_app(fake_tmux(&dir));
        app.recording_env = crate::recorder::Env {
            home: Some(dir.join("home")),
            xdg_config_home: Some(dir.join("config")),
            xdg_documents_dir: Some(dir.join("docs")),
        };
        app.settings.recording.auto_hosts = "web01".to_owned();
        let _ = app.run_palette_command(Command::TmuxConnect);
        pump_until(&mut app, "the tabs", |app| tmux_tabs(app).len() == 2);
        let id = app
            .w
            .tabs
            .iter()
            .filter(|tab| tab.tmux.is_some())
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
            .find(|pane| pane.tmux.is_some_and(|r| r.pane == 1))
            .map(|pane| pane.id)
            .expect("the pane of %1");
        let path = app
            .pane_by_id(id)
            .and_then(|pane| pane.recording.as_ref())
            .map(|recording| recording.path.clone())
            .expect("recorded from the start");
        pump_until(&mut app, "the captured content", |app| {
            screen_has(app, id, "hello from tmux")
        });
        push(&dir, "%output %1 evidence-ok\\015\\012\n");
        pump_until(&mut app, "the output", |app| {
            screen_has(app, id, "evidence-ok")
        });
        let _ = app.stop_recording(id);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("evidence-ok"), "{text}");
        assert!(!text.contains("hello from tmux"), "{text}");
    }

    #[test]
    fn the_policy_and_other_panes_refuse_tmux() {
        let dir = TempDir::for_programs();
        let mut app = host_app(script(&dir, "exit 0\n"));
        policy::set_policy_for_test(Policy {
            tmux: false,
            ..Policy::unrestricted()
        });
        assert_eq!(app.tmux_palette(), None);
        let _ = app.run_palette_command(Command::TmuxConnect);
        assert!(app.tmux.links.is_empty());
        assert_eq!(
            app.notices.last().map(String::as_str),
            Some("The system policy does not allow the tmux integration.")
        );
        policy::set_policy_for_test(Policy::unrestricted());
        app.focused_mut().launch = Some(launch(Connect::Tsh));
        assert_eq!(
            app.tmux_palette().map(|info| info.connect),
            Some(None),
            "not offered for tsh"
        );
        let _ = app.run_palette_command(Command::TmuxConnect);
        assert_eq!(
            app.notices.last().map(String::as_str),
            Some("The tmux integration works with ssh hosts only.")
        );
        app.focused_mut().launch = None;
        let _ = app.run_palette_command(Command::TmuxConnect);
        assert_eq!(
            app.notices.last().map(String::as_str),
            Some("Connect with tmux works from a pane opened for an ssh host.")
        );
        assert!(app.tmux.links.is_empty());
    }

    /// "Disconnect shared connection" also ends the tmux link that joined that connection: the
    /// question counts it and says it detaches. A link with a login of its own is not named.
    #[test]
    fn disconnect_shared_connection_counts_the_tmux_link_over_it() {
        use std::os::unix::fs::DirBuilderExt;
        for share_link in [true, false] {
            let dir = TempDir::for_programs();
            two_windows(&dir);
            let home = TempDir::new();
            let dot_ssh = home.0.join(".ssh");
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&dot_ssh)
                .unwrap();
            let runtime = TempDir::sub("rt");
            let mut app = host_app(fake_tmux(&dir));
            app.mux.env = Some(crate::sshmux_app::Env {
                runtime: Some(runtime.0.clone().into()),
                roots: vec![crate::hosts::ssh_config::Root {
                    file: dot_ssh.join("config"),
                    bases: vec![dot_ssh.clone()],
                }],
                homes: vec![home.0.clone()],
            });
            app.mux.dir_limit = Some(4096);
            // The host pane runs over the shared connection.
            let host = app.focused().id;
            app.focused_mut().shared = true;
            app.settings.hosts.share_connections = share_link;
            let _ = app.run_palette_command(Command::TmuxConnect);
            pump_until(&mut app, "the tabs", |app| tmux_tabs(app).len() == 2);
            app.settings.hosts.share_connections = true;
            let _ = app.update(Message::Sharing(crate::sshmux_app::Msg::Disconnect(host)));
            let pending = app.w.pending_group.clone().expect("asks first");
            assert_eq!(pending.panes, [host], "{share_link}");
            if share_link {
                assert_eq!(pending.running, 2);
                assert_eq!(pending.tmux.as_deref(), Some("tester@web01"));
            } else {
                assert_eq!(pending.running, 1);
                assert_eq!(pending.tmux, None);
            }
            let _ = app.view();
            let _ = app.update(Message::GroupConfirm(crate::tabmenu::CloseMsg::Cancel));
            assert!(app.w.pending_group.is_none());
        }
    }

    #[test]
    fn the_link_joins_the_shared_connection_host_panes_use() {
        use std::os::unix::fs::DirBuilderExt;
        let dir = TempDir::for_programs();
        let ssh = script(
            &dir,
            &format!(
                "for a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}/args'\nexit 120\n",
                dir.display()
            ),
        );
        // A home whose ssh configuration leaves sharing to Patina, a private runtime folder.
        let home = TempDir::new();
        let dot_ssh = home.0.join(".ssh");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dot_ssh)
            .unwrap();
        std::fs::write(dot_ssh.join("config"), "Host web01\n    User deploy\n").unwrap();
        let runtime = TempDir::sub("rt");
        let mut app = host_app(ssh);
        app.mux.env = Some(crate::sshmux_app::Env {
            runtime: Some(runtime.0.clone().into()),
            roots: vec![crate::hosts::ssh_config::Root {
                file: dot_ssh.join("config"),
                bases: vec![dot_ssh.clone()],
            }],
            homes: vec![home.0.clone()],
        });
        app.mux.dir_limit = Some(4096);
        let connect = |app: &mut App| -> Vec<String> {
            let _ = std::fs::remove_file(dir.join("args"));
            let _ = app.run_palette_command(Command::TmuxConnect);
            pump_until(app, "the end of the link", |app| app.tmux.links.is_empty());
            std::fs::read_to_string(dir.join("args"))
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect()
        };
        // Sharing on: the link gets the options host panes get, in front of its own.
        let shared = crate::sshmux::options(
            &runtime.0.join("patina").join("ssh"),
            app.settings.hosts.share_keep_seconds,
        );
        let (_, own) = tmux_link::argv(&launch(Connect::Ssh), &[]).unwrap();
        let args = connect(&mut app);
        assert_eq!(args, [shared.clone(), own.clone()].concat());
        // Off in the settings or forbidden by the policy: the link logs in on its own.
        app.settings.hosts.share_connections = false;
        assert_eq!(connect(&mut app), own);
        app.settings.hosts.share_connections = true;
        policy::set_policy_for_test(Policy {
            connection_sharing: false,
            ..Policy::unrestricted()
        });
        assert_eq!(connect(&mut app), own);
        policy::set_policy_for_test(Policy::unrestricted());
        // The network went away while the host pane used the shared connection: the link
        // waits for `ssh -O stop` of that connection (it may be dead) before it starts.
        app.mux.fake_ssh = app.tmux.fake_ssh.clone();
        app.focused_mut().shared = true;
        app.suspect_shared_connections();
        let _ = std::fs::remove_file(dir.join("args"));
        let _ = app.run_palette_command(Command::TmuxConnect);
        let id = *app.tmux.links.keys().next().expect("the link");
        assert!(app.waits_for_stop(crate::sshmux_app::Waiter::Link(id)));
        assert!(app.tmux_link(id).is_none(), "not started yet");
        assert!(!dir.join("args").exists());
        let key = crate::sshmux::key(&launch(Connect::Ssh));
        let _ = app.update(Message::Sharing(crate::sshmux_app::Msg::StoppedSuspect(
            key,
        )));
        pump_until(&mut app, "the end of the link", |app| {
            app.tmux.links.is_empty()
        });
        let args: Vec<String> = std::fs::read_to_string(dir.join("args"))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(args, [shared, own].concat());
    }

    #[test]
    fn a_tmux_that_stops_answering_is_ended_after_the_detach() {
        let dir = TempDir::for_programs();
        let mut app = connected(&dir);
        std::fs::write(dir.join("deaf"), "").unwrap();
        let tab = app.tab().id;
        let _ = app.close_tabs_checked(vec![tab]);
        wait(|| commands(&dir).contains("detach-client"), "the detach");
        pump_until(&mut app, "the ended panes", |app| {
            !app.focused().status.is_running()
        });
        assert!(app.tab_index(tab).is_some(), "the tab stays");
        assert_eq!(
            app.notices.last().map(String::as_str),
            Some("The connection to tmux on tester@web01 was lost.")
        );
        assert!(app.tmux_palette().is_some_and(|info| info.reconnect));
        // R attaches again.
        std::fs::remove_file(dir.join("deaf")).unwrap();
        let _ = app.update(press(
            Key::Character("r".into()),
            Modifiers::empty(),
            Some("r"),
        ));
        pump_until(&mut app, "the reconnect", |app| {
            app.tmux
                .links
                .values()
                .any(|state| state.phase == Phase::Attached)
        });
    }

    #[test]
    fn switching_the_session_inside_tmux_takes_the_tabs_along() {
        let dir = TempDir::for_programs();
        let mut app = connected(&dir);
        let work = layout("100x30,0,0,7");
        std::fs::write(dir.join("windows"), format!("@5 1 {work} work-shell")).unwrap();
        std::fs::write(dir.join("panes"), "%7 @5 0 0 0 0 0").unwrap();
        let lists = commands(&dir).matches("list-windows").count();
        // `tmux switch-client -t work` typed in a pane moves Patina's client.
        push(&dir, "%session-changed $2 work\n");
        pump_until(&mut app, "the other session's windows", |app| {
            tmux_tabs(app) == ["work-shell (tmux)"]
        });
        assert_eq!(commands(&dir).matches("list-windows").count(), lists + 1);
        pump_until(&mut app, "the capture of its pane", |_| {
            commands(&dir).contains("capture-pane -p -e -J -t %7")
        });
    }

    #[test]
    fn an_exit_without_a_reason_does_not_claim_the_session_ended() {
        let dir = TempDir::for_programs();
        let mut app = connected(&dir);
        std::fs::write(dir.join("quit"), "").unwrap();
        let _ = app.run_palette_command(Command::TmuxNewWindow);
        pump_until(&mut app, "the end of the link", |app| {
            !app.focused().status.is_running()
        });
        assert_eq!(
            app.notices.last().map(String::as_str),
            Some("tmux on tester@web01 closed the connection.")
        );
        assert!(app.tmux_palette().is_some_and(|info| info.reconnect));
    }
}
