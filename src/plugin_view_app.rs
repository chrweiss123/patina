// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin views as a pane or a tab ("Open as pane", "Open as tab"; plugin API 3 and later,
//! right `panel`, nothing more than the sidebar needs).
//!
//! A plugin view (one sidebar a plugin declares) can be shown in any number of places at once:
//! the plugin sidebar of each window and any number of panes. Each place is an instance
//! (`plugin_panel_app::Open`): it keeps what the user did in it (scroll positions, the selected
//! row, unfolded rows, filter and form texts), while the view has one tree, held by its
//! [`Channel`] and shown by every instance: an answer to an event of one instance changes it
//! once for all of them (an API 5 `update` applies to the tree the plugin sent last, whichever
//! instance asked), and a further instance shows it at once. The calls are the channel's too:
//! one queue per plugin view, so calls of one view never overlap, however many instances.
//!
//! Every new instance (and the sidebar each time it is shown, as before) sends `open`: for the
//! plugin `open` means "show what you hold now", so the answer refreshes every instance, and a
//! view shown in a pane after a long time is never stale. Calls of one view wait for each other,
//! so the extra `open` costs one call, never a flood (a waiting `open` is not queued twice).
//!
//! A pane of a plugin view has no terminal: its session is idle (no process, no PTY, `write`
//! does nothing) and never runs (`Status::Disconnected`), and the app keeps it out of what needs
//! a terminal: keys go to the view's widgets and only shortcuts pass, nothing is ever written to
//! a session, it is never part of a broadcast, search, recording, input editor or watch, and the
//! actions of plugin answers that type into a pane or open a pane beside one use the terminal
//! focused last instead. The session keeps it (`session_state::ViewSnap`) and brings it back;
//! it then reads the view again, or shows why it cannot (plugin missing or switched off).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, mouse_area, row};
use iced::{Element, Length, Padding, Task};

use crate::i18n::tr;
use crate::icons::Glyph;
use crate::plugin::actlog::Outcome;
use crate::plugin::api::OutputError;
use crate::plugin::layout::{self, Change, Layout};
use crate::plugin::ui::{Event, Tree};
use crate::plugin::Right;
use crate::plugin_layout_view;
use crate::plugin_panel_app::{self, panel_message, Open, MAX_QUEUE};
use crate::present_view::text;
use crate::session::Session;
use crate::session_state::ViewSnap;
use crate::theme::{self, dim, PaneKind};
use crate::{
    cell_pixels, connection, grid_size_of, sidebar, App, GridSize, Message, Pane, PaneCtx, PaneId,
    Tab,
};

/// Where an instance of a plugin view is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The plugin sidebar of the acting window.
    Sidebar,
    /// A pane (of the acting window).
    Pane(PaneId),
}

impl Place {
    /// `message` as a message of the instance at this place.
    pub(crate) fn message(self, message: plugin_panel_app::Msg) -> Message {
        match self {
            Place::Sidebar => panel_message(message),
            Place::Pane(pane) => Message::PluginView(Msg::Pane(pane, message)),
        }
    }
}

/// An event waiting for its call, and who caused it.
pub(crate) struct Queued {
    pub event: Event,
    /// The user caused it (a click, opening the view from the palette, …); false: a plugin's
    /// own answer (`open_panel`) or Patina itself (a view restored, the plugins loaded again).
    /// Only the answer to an event of the user may act for the user (see
    /// [`Queued::user_started`]).
    pub by_user: bool,
}

impl Queued {
    /// Whether the answer may act for the user: run a command, open a host, type into the
    /// input editor, ask for a file, open settings or another view (`Event::user_started`,
    /// and the user caused it).
    pub(crate) fn user_started(&self) -> bool {
        self.by_user && self.event.user_started()
    }

    /// Whether it is a click of the user in the view (only then may the answer copy).
    pub(crate) fn clicked(&self) -> bool {
        self.by_user && self.event.clicked()
    }
}

/// The calls of one plugin view, shared by all its instances.
#[derive(Default)]
pub(crate) struct Channel {
    /// The call that runs (its number): answers of other calls are dropped.
    pub calling: Option<u64>,
    /// The event of that call was started by the user ([`Queued::user_started`]).
    pub calling_user: bool,
    /// That event was a click of the user in the view ([`Queued::clicked`]): only then may it
    /// copy.
    pub calling_click: bool,
    /// The call that runs is an `open` the user did not cause (a plugin's `open_panel`, a
    /// restored view): its answer may not send the user on to another view.
    pub calling_redirect: bool,
    pub queue: VecDeque<Queued>,
    /// The view's one tree as the plugin sent it last (every instance shows this one; API 5
    /// updates apply to it). Kept after the last instance closed: the plugin's next answer may
    /// build on it.
    pub tree: Option<Arc<Tree>>,
    /// API 5: the view's layout tree instead of `tree`.
    pub layout: Option<Arc<Layout>>,
    /// Tests: every event handed to the plugin.
    #[cfg(test)]
    pub sent: Vec<Event>,
}

impl Channel {
    /// Queues `event` of the user (it replaces a waiting one of the same kind, see
    /// `Event::replaces`).
    pub(crate) fn push(&mut self, event: Event) {
        self.queue_event(event, true);
    }

    /// Queues `event` that the user did not cause (a plugin's answer, Patina itself): its
    /// answer may only show the view, never act for the user.
    pub(crate) fn push_unasked(&mut self, event: Event) {
        self.queue_event(event, false);
    }

    fn queue_event(&mut self, event: Event, by_user: bool) {
        // One that replaces a waiting event of the user stays the user's (an `open` the user
        // asked for is still the user's when a plugin asks for one too).
        let mut by_user = by_user;
        self.queue.retain(|older| {
            let replaced = event.replaces(&older.event);
            by_user |= replaced && older.by_user;
            !replaced
        });
        if self.queue.len() == MAX_QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(Queued { event, by_user });
    }
}

/// The channels of all plugin views, by plugin and view.
#[derive(Default)]
pub(crate) struct Channels {
    map: HashMap<(String, String), Channel>,
    /// The number of the next call.
    next_call: u64,
}

impl Channels {
    pub(crate) fn get(&self, plugin: &str, panel: &str) -> Option<&Channel> {
        self.map.get(&(plugin.to_owned(), panel.to_owned()))
    }

    pub(crate) fn get_mut(&mut self, plugin: &str, panel: &str) -> Option<&mut Channel> {
        self.map.get_mut(&(plugin.to_owned(), panel.to_owned()))
    }

    pub(crate) fn entry(&mut self, plugin: &str, panel: &str) -> &mut Channel {
        self.map
            .entry((plugin.to_owned(), panel.to_owned()))
            .or_default()
    }

    /// The number of a new call.
    pub(crate) fn number(&mut self) -> u64 {
        let number = self.next_call;
        self.next_call += 1;
        number
    }

    /// Whether a call of the view runs or one waits to be made.
    pub(crate) fn calling(&self, plugin: &str, panel: &str) -> bool {
        self.get(plugin, panel)
            .is_some_and(|channel| channel.calling.is_some() || !channel.queue.is_empty())
    }

    /// The views with an event waiting and no call running.
    fn due(&self) -> Vec<(String, String)> {
        self.map
            .iter()
            .filter(|(_, channel)| channel.calling.is_none() && !channel.queue.is_empty())
            .map(|(key, _)| key.clone())
            .collect()
    }
}

/// What an answer makes of a view's one tree.
pub(crate) enum Shared {
    /// It stays (the answer had no tree).
    Keep,
    /// A new tree of elements (API 3 and 4, or `panel` in API 5).
    Tree(Arc<Tree>),
    /// A new or updated layout tree (API 5), and the list items (list, key) whose `open` the
    /// update set (each instance forgets the user's choice for them).
    Layout(Arc<Layout>, Vec<(String, String)>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// A message of the plugin view in pane `PaneId`.
    Pane(PaneId, plugin_panel_app::Msg),
    /// A click into the plugin view of a pane: it gets the focus.
    Focus(PaneId),
    /// Close the pane of a plugin view (its header button).
    Close(PaneId),
    /// Show view `panel` of `plugin` in a new pane beside the focused one, or a new tab.
    Open {
        plugin: String,
        panel: String,
        tab: bool,
    },
}

/// The buttons beside a plugin view's title in the sidebar: open it as a pane or a tab.
pub(crate) fn header_buttons<'a>(open: &Open) -> Vec<Element<'a, Message>> {
    let message = |tab| {
        Message::PluginView(Msg::Open {
            plugin: open.plugin.clone(),
            panel: open.panel.clone(),
            tab,
        })
    };
    vec![
        sidebar::header_button(Glyph::SplitBeside, tr("Open as pane"), message(false)),
        sidebar::header_button(Glyph::Plus, tr("Open as tab"), message(true)),
    ]
}

/// Maps the messages of a view (made for the sidebar) to those of the pane `pane`.
fn to_pane(pane: PaneId, message: Message) -> Message {
    match message {
        Message::Sidebar(sidebar::Msg::PluginPanel(inner)) => {
            Message::PluginView(Msg::Pane(pane, inner))
        }
        other => other,
    }
}

impl Pane {
    /// Whether the pane shows a plugin view (no terminal; see `plugin_view_app.rs`).
    pub(crate) fn is_plugin_view(&self) -> bool {
        self.plugin_view.is_some()
    }
}

impl App {
    /// The instance of a plugin view at `place` in the acting window.
    pub(crate) fn plugin_open(&self, place: Place) -> Option<&Open> {
        match place {
            Place::Sidebar => self.w.plugin_panel.open.as_ref(),
            Place::Pane(id) => self.w.pane_by_id(id)?.plugin_view.as_deref(),
        }
    }

    pub(crate) fn plugin_open_mut(&mut self, place: Place) -> Option<&mut Open> {
        match place {
            Place::Sidebar => self.w.plugin_panel.open.as_mut(),
            Place::Pane(id) => self.pane_mut(id)?.plugin_view.as_deref_mut(),
        }
    }

    /// Every instance of view `panel` of `plugin`, in every window: the sidebars (also one
    /// hidden for another panel of the sidebar) and the panes.
    pub(crate) fn plugin_instances_mut(&mut self, plugin: &str, panel: &str) -> Vec<&mut Open> {
        let mut found = Vec::new();
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            if let Some(open) = win
                .plugin_panel
                .open
                .as_mut()
                .filter(|open| open.is(plugin, panel))
            {
                found.push(open);
            }
            for tab in &mut win.tabs {
                for (_, pane) in tab.panes.iter_mut() {
                    if let Some(open) = pane
                        .plugin_view
                        .as_deref_mut()
                        .filter(|open| open.is(plugin, panel))
                    {
                        found.push(open);
                    }
                }
            }
        }
        found
    }

    /// Every instance of a plugin view, in every window.
    fn plugin_instances(&self) -> impl Iterator<Item = (&Open, bool)> {
        self.windows().flat_map(|win| {
            let sidebar = win.plugin_panel.open.iter().map(|open| (open, false));
            let panes = win.tabs.iter().flat_map(|tab| {
                tab.panes
                    .iter()
                    .filter_map(|(_, pane)| pane.plugin_view.as_deref().map(|open| (open, true)))
            });
            sidebar.chain(panes)
        })
    }

    /// Brings up view `panel` of `plugin` where it is open already, without reading it again:
    /// the sidebar of this window, else a pane of this window (its tab is shown). Open only in
    /// another window: that window keeps it, nothing moves here.
    pub(crate) fn plugin_view_bring(&mut self, plugin: &str, panel: &str) -> Task<Message> {
        let in_sidebar = self
            .w
            .plugin_panel
            .open
            .as_ref()
            .is_some_and(|open| open.is(plugin, panel));
        if in_sidebar {
            self.focus_sidebar(crate::sidebar::Panel::Plugin);
            return crate::focus::release_text();
        }
        let pane = self.w.tabs.iter().find_map(|tab| {
            tab.panes.iter().find_map(|(_, pane)| {
                pane.plugin_view
                    .as_deref()
                    .filter(|open| open.is(plugin, panel))
                    .map(|_| pane.id)
            })
        });
        if let Some((index, _)) = pane.and_then(|pane| self.locate(pane)) {
            self.select_tab(index);
            if let Some(pane) = pane {
                self.plugin_view_focus(pane);
            }
            return crate::focus::release_text();
        }
        Task::none()
    }

    /// Whether view `panel` of `plugin` has an instance anywhere.
    pub(crate) fn plugin_view_open_anywhere(&self, plugin: &str, panel: &str) -> bool {
        self.plugin_instances()
            .any(|(open, _)| open.is(plugin, panel))
    }

    /// A new instance of view `panel` of `plugin` (`scope`: its widget ids, see `Open::scope`)
    /// showing at once what another instance shows.
    pub(crate) fn plugin_view_instance(&self, plugin: &str, panel: &str, scope: String) -> Open {
        let mut open = Open::new(plugin, panel);
        open.layout_state = plugin_layout_view::LayoutState::scoped(&scope);
        open.scope = scope;
        if let Some(channel) = self.plugin_channels.get(plugin, panel) {
            if let Some(tree) = &channel.tree {
                open.adopt(tree.clone());
            }
            if let Some(layout) = &channel.layout {
                // A new instance starts at the top of its lists: nothing to scroll back.
                let _ = open.adopt_layout(layout.clone(), &[]);
            }
        }
        // Why another instance cannot be read says the same here.
        open.error = self
            .plugin_instances()
            .find(|(other, _)| other.is(plugin, panel))
            .and_then(|(other, _)| other.error.clone());
        open
    }

    /// What `tree` or `layout` of an answer makes of the one tree of view `panel` of `plugin`:
    /// an update is applied to a copy of the layout tree the plugin sent last, all or nothing.
    /// `Err`: why the answer is refused (the tree stays as it was).
    pub(crate) fn plugin_view_change(
        &self,
        plugin: &str,
        panel: &str,
        tree: Option<Tree>,
        layout: Option<Change>,
    ) -> Result<Shared, OutputError> {
        match (tree, layout) {
            (Some(tree), _) => Ok(Shared::Tree(Arc::new(tree))),
            (None, Some(Change::Full(layout))) => Ok(Shared::Layout(Arc::new(*layout), Vec::new())),
            (None, Some(Change::Update(patches))) => {
                let Some(current) = self
                    .plugin_channels
                    .get(plugin, panel)
                    .and_then(|channel| channel.layout.as_deref())
                else {
                    return Err(layout::update_without_layout());
                };
                let reopened = plugin_layout_view::upserted_open(&patches);
                let mut next = current.clone();
                layout::apply(&mut next, patches).map_err(OutputError::Invalid)?;
                Ok(Shared::Layout(Arc::new(next), reopened))
            }
            (None, None) => Ok(Shared::Keep),
        }
    }

    /// Makes `shared` the one tree of view `panel` of `plugin` and shows it in every instance
    /// (each keeps what the user did in it). The task scrolls the lists of every instance back
    /// to where they were.
    pub(crate) fn plugin_view_share(
        &mut self,
        plugin: &str,
        panel: &str,
        shared: Shared,
    ) -> Task<Message> {
        let channel = self.plugin_channels.entry(plugin, panel);
        match &shared {
            Shared::Keep => {}
            Shared::Tree(tree) => {
                channel.tree = Some(tree.clone());
                channel.layout = None;
            }
            Shared::Layout(layout, _) => {
                channel.layout = Some(layout.clone());
                channel.tree = None;
            }
        }
        let mut scrolls = Vec::new();
        for open in self.plugin_instances_mut(plugin, panel) {
            match &shared {
                Shared::Keep => open.error = None,
                Shared::Tree(tree) => open.adopt(tree.clone()),
                Shared::Layout(layout, reopened) => {
                    for (list, offset) in open.adopt_layout(layout.clone(), reopened) {
                        scrolls.push(iced::widget::operation::scroll_to(
                            plugin_layout_view::list_scroll_id(&open.scope, &list),
                            iced::widget::operation::AbsoluteOffset {
                                x: None,
                                y: Some(offset),
                            },
                        ));
                    }
                }
            }
        }
        Task::batch(scrolls)
    }

    /// A plugin view has the focus: the terminal focused last in the visible tab gets it
    /// (otherwise the first terminal of the tab). False: the tab has no terminal; the focus
    /// stays. True also when a terminal had the focus already.
    pub(crate) fn plugin_view_to_terminal(&mut self) -> bool {
        let focused = self.focused().id;
        let Some(target) = self.plugin_view_terminal(focused) else {
            return false;
        };
        if target != focused {
            if let Some((_, handle)) = self.locate(target) {
                self.set_focus(handle);
            }
        }
        true
    }

    /// The terminal that stands for pane `pane` when plugins act on it: the pane itself, or for
    /// a plugin view the terminal of its tab focused last (else the tab's first terminal).
    pub(crate) fn plugin_view_terminal(&self, pane: PaneId) -> Option<PaneId> {
        let (index, _) = self.locate(pane)?;
        let tab = &self.w.tabs[index];
        let terminal = |found: &&Pane| !found.is_plugin_view() && !found.is_tunnel();
        if tab
            .ordered_panes()
            .any(|found| found.id == pane && !found.is_plugin_view())
        {
            return Some(pane);
        }
        let last = self.w.terminal_focus;
        tab.ordered_panes()
            .find(|found| Some(found.id) == last && terminal(found))
            .or_else(|| tab.ordered_panes().find(terminal))
            .map(|found| found.id)
    }

    /// A pane for view `panel` of `plugin`: an idle terminal that never runs, of `size`.
    /// `None` at the limit of panes.
    fn plugin_view_pane(&mut self, size: GridSize, plugin: &str, panel: &str) -> Option<Pane> {
        // No process, no PTY: only the most panes in all count (see `recovery_app.rs`).
        if self.idle_pane_limit_reached() {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let session = Session::idle(
            id,
            size,
            cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        );
        let open = self.plugin_view_instance(plugin, panel, format!("pane-{id}-"));
        let mut pane = Pane::new(id, session);
        // Not a shell: nothing follows its foreground, nothing may type into it.
        pane.launched = true;
        pane.status = connection::Status::Disconnected;
        pane.title = self.plugin_panel_title(&open);
        pane.plugin_view = Some(Box::new(open));
        Some(pane)
    }

    /// "Open as pane" and "Open as tab": shows view `panel` of `plugin` in a new pane beside the
    /// focused one (`tab`: in a new tab), with the keyboard, and reads it again.
    pub(crate) fn open_plugin_view(
        &mut self,
        plugin: &str,
        panel: &str,
        tab: bool,
    ) -> Task<Message> {
        if let Some(why) = self.plugin_panel_refusal(plugin, panel) {
            self.plugins
                .record(plugin, Right::Panel, None, Outcome::Refused);
            self.show_toast(why);
            return Task::none();
        }
        let size = grid_size_of(&self.focused().session);
        let Some(pane) = self.plugin_view_pane(size, plugin, panel) else {
            return Task::none();
        };
        let id = pane.id;
        if tab {
            let (panes, focus) = iced::widget::pane_grid::State::new(pane);
            let tab = self.new_tab_of(panes, focus);
            self.w.tabs.push(tab);
            self.select_tab(self.w.tabs.len() - 1);
        } else {
            self.split_in(iced::widget::pane_grid::Axis::Vertical, pane);
        }
        // tmux keeps its tabs to itself: the pane may have gone to a tab of its own, or nowhere.
        if self.locate(id).is_none() {
            return Task::none();
        }
        self.w.sidebar.focused = false;
        self.w.input_line_focused = false;
        let call = self.plugin_panel_event_at(Place::Pane(id), Event::Open);
        Task::batch([crate::focus::release_text(), call])
    }

    /// A pane as the session kept it (`view`), showing the plugin view again: its `open` goes
    /// out once the plugin is there (see [`App::plugin_views_due`]); a plugin missing or
    /// switched off is said in the pane.
    pub(crate) fn plugin_view_restored(
        &mut self,
        size: GridSize,
        view: &ViewSnap,
        name: Option<String>,
    ) -> Option<Pane> {
        let mut pane = self.plugin_view_pane(size, &view.plugin, &view.panel)?;
        pane.name = name.as_deref().and_then(crate::panename::sanitize_name);
        // A known plugin's title (the list may not be loaded yet: then its ids).
        if pane.title == tr("Plugin sidebar") {
            pane.title = format!("{} · {}", view.panel, view.plugin);
        }
        // Patina reads it, not the user: its answer only shows the view.
        self.plugin_channels
            .entry(&view.plugin, &view.panel)
            .push_unasked(Event::Open);
        Some(pane)
    }

    /// The plugins were loaded (again): every plugin view in a pane reads its view again (a
    /// plugin updated or switched on shows what it holds now). The sidebars stay as they were.
    pub(crate) fn plugin_views_loaded(&mut self) {
        let views: Vec<(String, String)> = self
            .plugin_instances()
            .filter(|(_, pane)| *pane)
            .map(|(open, _)| (open.plugin.clone(), open.panel.clone()))
            .collect();
        let mut titles = HashMap::new();
        for (plugin, panel) in views {
            self.plugin_channels
                .entry(&plugin, &panel)
                .push_unasked(Event::Open);
            let title = self.plugin_panel_title(&Open::new(&plugin, &panel));
            titles.insert((plugin, panel), title);
        }
        // A pane restored before the plugins were listed gets its view's title now.
        for tab in crate::windows::all_tabs_mut(&mut self.w, &mut self.parked) {
            for (_, pane) in tab.panes.iter_mut() {
                let Some(open) = pane.plugin_view.as_deref() else {
                    continue;
                };
                let key = (open.plugin.clone(), open.panel.clone());
                if let Some(title) = titles.get(&key).filter(|t| *t != tr("Plugin sidebar")) {
                    pane.title.clone_from(title);
                }
            }
        }
    }

    /// Starts the calls of plugin views that wait with no call running (restored panes) once
    /// their plugin is listed; after every message (cheap: a few views at most).
    pub(crate) fn plugin_views_due(&mut self) -> Task<Message> {
        let due = self.plugin_channels.due();
        if due.is_empty() {
            return Task::none();
        }
        let mut tasks = Vec::new();
        for (plugin, panel) in due {
            if self.plugins.find(&plugin).is_none() {
                continue;
            }
            if !self.plugin_view_open_anywhere(&plugin, &panel) {
                if let Some(channel) = self.plugin_channels.get_mut(&plugin, &panel) {
                    channel.queue.clear();
                }
                continue;
            }
            tasks.push(self.plugin_panel_next(&plugin, &panel));
        }
        Task::batch(tasks)
    }

    pub(crate) fn plugin_view_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Open { plugin, panel, tab } => self.open_plugin_view(&plugin, &panel, tab),
            Msg::Focus(id) => {
                self.plugin_view_focus(id);
                Task::none()
            }
            Msg::Close(id) => {
                let Some((index, handle)) = self.locate(id) else {
                    return Task::none();
                };
                if !self.w.tabs[index]
                    .panes
                    .get(handle)
                    .is_some_and(Pane::is_plugin_view)
                {
                    return Task::none();
                }
                self.close_pane_at(index, handle)
            }
            Msg::Pane(id, message) => {
                if self
                    .pane_by_id(id)
                    .is_none_or(|pane| !pane.is_plugin_view())
                {
                    return Task::none();
                }
                // Only what the user did in the view gives it the focus: never an answer, a pause,
                // a tick or a scroll position (iced reports one by itself when a list's size
                // changes), or a plugin could take the keyboard from the terminal.
                if by_user(&message) {
                    self.plugin_view_focus(id);
                }
                self.plugin_panel_message_at(Place::Pane(id), message)
            }
        }
    }

    /// The pane of a plugin view `id` gets the focus (in the visible tab), the sidebar loses it.
    fn plugin_view_focus(&mut self, id: PaneId) {
        let Some((index, handle)) = self.locate(id) else {
            return;
        };
        if index != self.w.active {
            return;
        }
        self.set_focus(handle);
        self.w.sidebar.focused = false;
        self.w.input_line_focused = false;
    }

    /// A key while the focused pane shows a plugin view: the view's keys (rows, F5, typing into
    /// the filter); shortcuts pass (`None`), except those that type into a terminal; every
    /// other key ends here, so nothing typed reaches a session.
    pub(crate) fn plugin_view_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Option<Task<Message>> {
        let pane = self.focused();
        if !pane.is_plugin_view() {
            return None;
        }
        let id = pane.id;
        if let Some(action) = self
            .key_action(key, modifiers, text)
            .filter(|action| self.shortcut_applies(*action))
        {
            // A key that types into a terminal has nothing to type into here.
            return action.shell_bytes().map(|_| Task::none());
        }
        if let Some(task) = self.plugin_panel_key_at(Place::Pane(id), key, modifiers) {
            return Some(task);
        }
        // Esc: back to the terminal of the tab used last, as from the sidebar (a field of the
        // view gives up the keyboard). A tab of plugin views only keeps the focus.
        if matches!(key, Key::Named(Named::Escape)) && modifiers.is_empty() {
            if self.plugin_view_to_terminal() {
                return Some(crate::focus::release_text());
            }
            return Some(Task::none());
        }
        // The shortcut of a plugin command (API 4).
        if !matches!(key, Key::Named(Named::Escape)) && self.open_field().is_none() {
            if let Some(task) = self.plugin_shortcut_key(key, modifiers, text) {
                return Some(task);
            }
        }
        Some(Task::none())
    }

    /// The content of the pane of a plugin view: a small header (title, read again, close)
    /// over the view's content, in the rounded pane frame.
    pub(crate) fn plugin_view_content<'a>(
        &'a self,
        tab: &'a Tab,
        ctx: &PaneCtx,
        pane: &'a Pane,
        open: &'a Open,
        focused: bool,
    ) -> Element<'a, Message> {
        let id = pane.id;
        let title = text(self.plugin_panel_title(open))
            .size(dim::font_ui())
            .font(crate::fonts::UI_SEMIBOLD)
            .wrapping(iced::widget::text::Wrapping::None);
        // The title moves the pane (as a terminal's name does) while there are others.
        let press = if ctx.several && tab.panes.maximized().is_none() {
            Message::PaneDragPress(id)
        } else {
            Message::PluginView(Msg::Focus(id))
        };
        let title = mouse_area(container(title).width(Length::Fill).clip(true)).on_press(press);
        let mut header = row![title]
            .spacing(dim::space_xs())
            .align_y(iced::Alignment::Center);
        // Maximised: the way back to the other panes (a terminal has its pill for it).
        if tab.panes.maximized().is_some() {
            header = header.push(sidebar::header_button(
                Glyph::Restore,
                tr("Restore"),
                Message::PaneRestore,
            ));
        }
        let header = header
            .push(sidebar::header_button(
                Glyph::Clock,
                tr("Read again"),
                Message::PluginView(Msg::Pane(id, plugin_panel_app::Msg::Reload)),
            ))
            .push(sidebar::header_button(
                Glyph::Close,
                tr("Close pane"),
                Message::PluginView(Msg::Close(id)),
            ));
        // The body lays itself out in the room the pane really has (tables size their columns
        // and keep the selected row in view with it).
        let body = iced::widget::responsive(move |size| {
            open.width.set(size.width);
            self.plugin_panel_body(open, size.width, size.height)
                .map(move |message| to_pane(id, message))
        });
        let content = column![header, crate::overlay::divider(), body]
            .spacing(dim::space_s())
            .width(Length::Fill)
            .height(Length::Fill);
        let kind = if focused && ctx.several {
            PaneKind::Active
        } else {
            PaneKind::Normal
        };
        let framed = container(content)
            .padding(Padding {
                top: crate::pane_padding_y(),
                bottom: crate::pane_padding_y(),
                left: crate::pane_padding_x(),
                right: crate::pane_padding_x(),
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::pane_style_in(kind, None));
        // A click anywhere in it (not taken by a control) gives it the focus.
        mouse_area(framed)
            .on_press(Message::PluginView(Msg::Focus(id)))
            .into()
    }
}

/// Whether `message` of a view can only come from the user (a click, typing, a choice, a key),
/// so it may give the view the keyboard.
fn by_user(message: &plugin_panel_app::Msg) -> bool {
    use crate::plugin_layout_view::LayoutMsg;
    use plugin_panel_app::Msg;
    match message {
        Msg::Reload
        | Msg::Click(_)
        | Msg::Sort(..)
        | Msg::Select(..)
        | Msg::RowAction(..)
        | Msg::Filter(..)
        | Msg::Group(..)
        | Msg::Expand(..)
        | Msg::Form(..) => true,
        Msg::Layout(message) => matches!(
            message,
            LayoutMsg::Click(_)
                | LayoutMsg::Remove(_)
                | LayoutMsg::Section(_)
                | LayoutMsg::Item(..)
                | LayoutMsg::Input(..)
                | LayoutMsg::Pick(..)
                | LayoutMsg::Cycle(..)
        ),
        Msg::Answer { .. }
        | Msg::FilterDue(..)
        | Msg::FormDue(_)
        | Msg::Scrolled(..)
        | Msg::Resize(_) => false,
    }
}

#[cfg(test)]
pub(crate) mod tests;
