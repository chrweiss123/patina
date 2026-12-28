// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin sidebars in the app (plugin API 3, right `panel`; the tree and its rules are in
//! `plugin/ui.rs`): one panel of the sidebar (`sidebar::Panel::Plugin`) that shows one of the
//! sidebars a plugin declares, drawn in Patina's own style.
//!
//! Opening a sidebar (its palette entry, Ctrl+Shift+Alt+G, or `App::open_plugin_panel` for the
//! notices and the header) calls the plugin with the event `open`; every click, selection, row
//! action, filter text and form change becomes an event of the next `panel` call. One call runs
//! at a time per window; events that come meanwhile wait (a newer selection, filter text or form
//! change replaces the waiting one), so a slow plugin is never flooded. An answer may replace
//! the tree and ask for actions: open a pane to a host (the way of the host picker: the host is
//! validated again, ssh or tsh starts without a shell, the live-host protection applies to what
//! is typed there), put a line into the input editor of the focused pane (never Enter, and only
//! after something the user started, so selecting or typing never replaces their line), run one
//! of the plugin's own palette commands (with that command's rights) or show another of its
//! sidebars. The right was confirmed at install; nothing here asks again.
//!
//! Tables keep their order, filter, selection, folded groups and scroll position across new
//! trees (by table id), and arrange their rows only when one of these or the tree changes. Only
//! the rows in view (and a few around them) are laid out, so a table of many thousand rows
//! scrolls as smoothly as a short one. Everything the plugin sent is shown through the masking
//! of presentation mode.

use crate::present_view::{text, text_input};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, mouse_area, row, scrollable, Space};
use iced::{Element, Length, Task};

use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::overlay;
use crate::palette_entries::{self, PluginCommandInfo, Powerful};
use crate::plugin::actlog::Outcome;
use crate::plugin::api::{Call, OutputError};
use crate::plugin::form::{FormMsg, FormState};
use crate::plugin::ui::{self, Align, ButtonStyle, Color, Event, Line, PanelAction, Sort, Tree};
use crate::plugin::{CallError, Right};
use crate::plugin_app::{file, Kind, Plugin};
use crate::sidebar::{self, Content, Panel};
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{fonts, hosts, updater, App, Message, Win};

/// The pause after typing in a filter field before the plugin hears it.
const DEBOUNCE: Duration = Duration::from_millis(300);
/// Events that may wait while a call runs (more are dropped, the oldest first).
const MAX_QUEUE: usize = 32;
/// Rows laid out above and below the visible ones.
const OVERSCAN: usize = 8;
/// The height assumed for a table before it reports its own.
const FIRST_HEIGHT: f32 = 1600.0;
/// The most a table inside a row or section takes (top-level tables fill the sidebar).
const NESTED_HEIGHT: f32 = 320.0;
/// The most a form beside a table takes before it scrolls (a shorter one takes its own height).
const FORM_MAX_HEIGHT: f32 = 360.0;
/// The narrowest a table column gets while there is room (unscaled pixels).
const MIN_COLUMN: f32 = 48.0;
/// The inner padding of a badge on each side (as `overlay::chip`).
const BADGE_PADDING: f32 = 10.0;

/// The height of one table line (unscaled pixels).
fn line_height() -> f32 {
    dim::scaled(28.0)
}

/// The plugin sidebar of one window.
#[derive(Default)]
pub struct State {
    /// The sidebar shown (or last shown, while another panel is open).
    pub open: Option<Open>,
    /// The plugin and sidebar opened last (for the shortcut).
    pub last: Option<(String, String)>,
    /// The number of the next call.
    next_call: u64,
}

/// One plugin sidebar and what the user did in it.
#[derive(Default)]
pub struct Open {
    pub plugin: String,
    pub panel: String,
    pub tree: Option<Tree>,
    /// Why the last answer was not used.
    pub error: Option<String>,
    /// The call that runs (its number): answers of other calls are dropped.
    pub calling: Option<u64>,
    /// The event of that call was started by the user (`Event::user_started`).
    pub calling_user: bool,
    /// The waiting `open` comes from an `open_panel` in an answer.
    redirected: bool,
    /// The call that runs is that `open`: its answer may not send the user on again.
    calling_redirect: bool,
    pub queue: VecDeque<Event>,
    pub tables: HashMap<String, TableState>,
    pub forms: HashMap<String, FormState>,
    /// The number of the last filter edit (only the last one is sent after the pause).
    pub filter_edit: u64,
    /// Tests: every event handed to the plugin.
    #[cfg(test)]
    pub sent: Vec<Event>,
}

impl Open {
    fn new(plugin: &str, panel: &str) -> Self {
        Open {
            plugin: plugin.to_owned(),
            panel: panel.to_owned(),
            ..Open::default()
        }
    }

    fn is(&self, plugin: &str, panel: &str) -> bool {
        self.plugin == plugin && self.panel == panel
    }

    /// Queues `event` (it replaces a waiting one of the same kind, see `Event::replaces`).
    fn push(&mut self, event: Event) {
        self.queue.retain(|older| !event.replaces(older));
        if self.queue.len() == MAX_QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(event);
    }

    /// Shows `tree`, keeping what the user did in its tables and forms.
    fn adopt(&mut self, tree: Tree) {
        let mut tables = HashMap::new();
        for table in tree.tables() {
            let mut state = self.tables.remove(&table.id).unwrap_or_default();
            // What the plugin asks for counts when it changes; otherwise the user's choice stays.
            if state.plugin_sort != table.sort || state.lines.is_empty() && state.sort.is_none() {
                state.sort = table.sort;
            }
            if state.plugin_selected != table.selected {
                state.selected = table.selected.clone();
            }
            state.plugin_sort = table.sort;
            state.plugin_selected = table.selected.clone();
            // Without its field a filter could be neither seen nor cleared.
            if !table.search {
                state.filter.clear();
            }
            if state
                .selected
                .as_deref()
                .is_some_and(|key| table.row(key).is_none())
            {
                state.selected = None;
            }
            state.lines = ui::arrange(table, state.sort, &state.filter, &state.collapsed);
            state.widest = widest(table);
            tables.insert(table.id.clone(), state);
        }
        let mut forms = HashMap::new();
        walk_forms(&tree, &mut |id, form| {
            let state = match self.forms.remove(id) {
                Some(mut state) => {
                    state.refresh(form);
                    state
                }
                None => FormState::new(form),
            };
            forms.insert(id.to_owned(), state);
        });
        self.tables = tables;
        self.forms = forms;
        self.tree = Some(tree);
        self.error = None;
    }

    /// Arranges the lines of table `id` again (after its order, filter or groups changed).
    fn rearrange(&mut self, id: &str) {
        let (Some(tree), Some(state)) = (&self.tree, self.tables.get_mut(id)) else {
            return;
        };
        if let Some(table) = tree.table(id) {
            state.lines = ui::arrange(table, state.sort, &state.filter, &state.collapsed);
        }
    }
}

fn walk_forms(tree: &Tree, visit: &mut dyn FnMut(&str, &crate::plugin::form::Form)) {
    fn inner(elements: &[ui::Element], visit: &mut dyn FnMut(&str, &crate::plugin::form::Form)) {
        for element in elements {
            match element {
                ui::Element::Form { id, form } => visit(id, form),
                ui::Element::Row(children) | ui::Element::Section { children, .. } => {
                    inner(children, visit)
                }
                _ => {}
            }
        }
    }
    inner(&tree.elements, visit);
}

/// What the user did in one table.
#[derive(Default)]
pub struct TableState {
    pub sort: Option<Sort>,
    pub filter: String,
    pub selected: Option<String>,
    pub collapsed: HashSet<String>,
    /// The lines as shown (cached: `ui::arrange`).
    pub lines: Vec<Line>,
    /// The scroll position and visible height (pixels), as the table last reported them.
    pub offset: f32,
    pub height: f32,
    /// The widest cell of each column, in em of the text: its plain texts and its badges.
    pub widest: Vec<(f32, f32)>,
    /// The order and selection of the plugin's last tree.
    plugin_sort: Option<Sort>,
    plugin_selected: Option<String>,
}

impl TableState {
    /// The table's last reported height, or [`FIRST_HEIGHT`] before it reported one.
    fn view_height(&self) -> f32 {
        if self.height > 0.0 {
            self.height
        } else {
            FIRST_HEIGHT
        }
    }
}

/// A message of a form. `sidebar::Msg` compares messages; a form's message never needs to
/// (and `form.rs` need not promise it can), so two of them never count as equal.
#[derive(Clone, Debug)]
pub struct FormMessage(pub FormMsg);

impl PartialEq for FormMessage {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

impl Eq for FormMessage {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// The answer of call `call` of `plugin`'s sidebar `panel`, made under the load `load`.
    Answer {
        call: u64,
        plugin: String,
        panel: String,
        load: u64,
        result: Arc<Result<Vec<u8>, CallError>>,
    },
    /// Read the sidebar again.
    Reload,
    /// A button (its id).
    Click(String),
    /// A click on a column's title: sort by it (or turn the order round).
    Sort(String, usize),
    /// A row of a table was chosen.
    Select(String, String),
    /// An action of a row: table, row, action.
    RowAction(String, String, String),
    /// The filter field of a table changed.
    Filter(String, String),
    /// The pause after the filter edit `u64` of a table is over.
    FilterDue(String, u64),
    /// Fold or unfold a group of a table.
    Group(String, String),
    /// A table was scrolled: its offset and height in pixels.
    Scrolled(String, u32, u32),
    /// A message of the form `String`.
    Form(String, FormMessage),
}

fn panel_message(message: Msg) -> Message {
    Message::Sidebar(sidebar::Msg::PluginPanel(message))
}

impl App {
    /// The sidebars of the running plugins with the right `panel`, for the palette.
    pub(crate) fn plugin_panel_entries(&self) -> Vec<PluginCommandInfo> {
        let lang = crate::i18n::language();
        self.plugins
            .list
            .iter()
            .filter(|plugin| plugin.may(Right::Panel))
            .flat_map(|plugin| {
                plugin
                    .installed
                    .manifest
                    .panels
                    .iter()
                    .map(move |panel| PluginCommandInfo {
                        plugin: plugin.name().to_owned(),
                        plugin_title: plugin.title().to_owned(),
                        id: panel.id.clone(),
                        title: panel.title_in(lang).to_owned(),
                        powerful: Powerful::No,
                        panel: true,
                    })
            })
            .collect()
    }

    /// Why sidebar `panel` of `plugin` cannot be shown now, if it cannot.
    fn plugin_panel_refusal(&self, plugin: &str, panel: &str) -> Option<String> {
        // A plugin removed meanwhile: its call would never be made, nor answered.
        let Some(found) = self.plugins.find(plugin) else {
            return Some(tr("This plugin is not installed.").to_owned());
        };
        let declared = found
            .installed
            .manifest
            .panels
            .iter()
            .any(|def| def.id == panel);
        if found.may(Right::Panel) && declared {
            None
        } else {
            Some(fill(
                tr("Plugin “{plugin}” cannot show this sidebar now."),
                &[("plugin", found.title())],
            ))
        }
    }

    /// Shows sidebar `panel` of `plugin` in the current window (with the keyboard) and asks the
    /// plugin what it holds; one already shown is read again. For the palette, the shortcut,
    /// the notices and the header element of plugins.
    pub(crate) fn open_plugin_panel(&mut self, plugin: &str, panel: &str) -> Task<Message> {
        self.show_plugin_panel(plugin, panel, false)
    }

    /// [`App::open_plugin_panel`]; `redirect`: an `open_panel` in an answer asks for it (the
    /// answer to its `open` may not send the user on once more).
    fn show_plugin_panel(&mut self, plugin: &str, panel: &str, redirect: bool) -> Task<Message> {
        if self.plugins.find(plugin).is_none() {
            self.show_toast(tr("This plugin is not installed.").to_owned());
            return Task::none();
        }
        if let Some(why) = self.plugin_panel_refusal(plugin, panel) {
            self.plugins
                .record(plugin, Right::Panel, None, Outcome::Refused);
            self.show_toast(why);
            return Task::none();
        }
        self.focus_sidebar(Panel::Plugin);
        let state = &mut self.w.plugin_panel;
        if !state
            .open
            .as_ref()
            .is_some_and(|open| open.is(plugin, panel))
        {
            state.open = Some(Open::new(plugin, panel));
        }
        if let Some(open) = state.open.as_mut() {
            open.redirected = redirect;
        }
        state.last = Some((plugin.to_owned(), panel.to_owned()));
        let call = self.plugin_panel_event(Event::Open);
        Task::batch([crate::focus::release_text(), call])
    }

    /// The palette entry of a sidebar: shows it, or hides it when it is shown.
    pub(crate) fn toggle_plugin_panel(&mut self, plugin: &str, panel: &str) -> Task<Message> {
        if self.plugin_panel_shown(plugin, panel) {
            self.close_sidebar();
            return Task::none();
        }
        self.open_plugin_panel(plugin, panel)
    }

    fn plugin_panel_shown(&self, plugin: &str, panel: &str) -> bool {
        self.w.sidebar.shows(Panel::Plugin)
            && self
                .w
                .plugin_panel
                .open
                .as_ref()
                .is_some_and(|open| open.is(plugin, panel))
    }

    /// Ctrl+Shift+Alt+G: hides a plugin sidebar that is shown; otherwise shows the one shown
    /// last, or the only one there is, or lets the palette offer them all.
    pub(crate) fn plugin_panel_shortcut(&mut self) -> Task<Message> {
        if self.w.sidebar.shows(Panel::Plugin) {
            self.close_sidebar();
            return Task::none();
        }
        let entries = self.plugin_panel_entries();
        let last = self.w.plugin_panel.last.clone().filter(|(plugin, panel)| {
            entries
                .iter()
                .any(|entry| entry.plugin == *plugin && entry.id == *panel)
        });
        if let Some((plugin, panel)) = last {
            return self.open_plugin_panel(&plugin, &panel);
        }
        match entries.as_slice() {
            [] => {
                self.show_toast(tr("No plugin offers a sidebar.").to_owned());
                Task::none()
            }
            [only] => {
                let (plugin, panel) = (only.plugin.clone(), only.id.clone());
                self.open_plugin_panel(&plugin, &panel)
            }
            _ => self.open_palette(Some(palette_entries::Kind::Plugin)),
        }
    }

    /// The sidebar panel was shown again (`toggle_sidebar`): it is read again.
    pub(crate) fn plugin_panel_opened(&mut self) -> Task<Message> {
        self.plugin_panel_event(Event::Open)
    }

    /// Hands `event` to the plugin of the shown sidebar: now, or after the call that runs.
    fn plugin_panel_event(&mut self, event: Event) -> Task<Message> {
        let Some(open) = self.w.plugin_panel.open.as_mut() else {
            return Task::none();
        };
        open.push(event);
        self.plugin_panel_next()
    }

    /// Starts the call for the next waiting event, unless one runs.
    fn plugin_panel_next(&mut self) -> Task<Message> {
        let Some(open) = self.w.plugin_panel.open.as_ref() else {
            return Task::none();
        };
        if open.calling.is_some() || open.queue.is_empty() {
            return Task::none();
        }
        let (plugin, panel) = (open.plugin.clone(), open.panel.clone());
        if let Some(why) = self.plugin_panel_refusal(&plugin, &panel) {
            if let Some(open) = self.w.plugin_panel.open.as_mut() {
                open.queue.clear();
                open.error = Some(why);
            }
            return Task::none();
        }
        let state = &mut self.w.plugin_panel;
        let number = state.next_call;
        state.next_call += 1;
        let Some(open) = state.open.as_mut() else {
            return Task::none();
        };
        let Some(event) = open.queue.pop_front() else {
            return Task::none();
        };
        #[cfg(test)]
        open.sent.push(event.clone());
        open.calling = Some(number);
        open.calling_user = event.user_started();
        open.calling_redirect =
            matches!(event, Event::Open) && std::mem::take(&mut open.redirected);
        let call = Call::Panel {
            panel: panel.clone(),
            event,
        };
        let Some(exchange) = self.plugin_exchange(&plugin, &call) else {
            // No runtime (tests, or the plugins were switched off): the call stays "running"
            // for the tests to answer, and the view says so.
            return Task::none();
        };
        let key = self.w.key;
        let load = self.plugins.generation;
        Task::perform(exchange, move |result| {
            Message::For(
                key,
                Box::new(panel_message(Msg::Answer {
                    call: number,
                    plugin: plugin.clone(),
                    panel: panel.clone(),
                    load,
                    result: Arc::new(result),
                })),
            )
        })
    }

    /// A call of the open sidebar failed: its hint shows `message`, the next event goes out.
    fn plugin_panel_failed(
        &mut self,
        plugin: &str,
        message: String,
        failure: bool,
    ) -> Task<Message> {
        if let Some(open) = self.w.plugin_panel.open.as_mut() {
            open.error = Some(message.clone());
        }
        let failed = self.plugin_failed(plugin, Kind::Panel, None, &message, failure);
        Task::batch([failed, self.plugin_panel_next()])
    }

    fn plugin_panel_answer(
        &mut self,
        call: u64,
        plugin: &str,
        panel: &str,
        load: u64,
        result: &Result<Vec<u8>, CallError>,
    ) -> Task<Message> {
        let Some(open) = self.w.plugin_panel.open.as_mut() else {
            return Task::none();
        };
        if !open.is(plugin, panel) || open.calling != Some(call) {
            return Task::none();
        }
        open.calling = None;
        let user = open.calling_user;
        let redirect = open.calling_redirect;
        let running = self.plugins.find_running(plugin);
        let Some((api, min)) = running
            .filter(|found| load == self.plugins.generation && found.may(Right::Panel))
            .map(|found| {
                let manifest = &found.installed.manifest;
                (manifest.api, manifest.timer_min_interval)
            })
        else {
            return self.plugin_panel_next();
        };
        let parsed = match result {
            // A file to save or open (API 3) only from an event the user started.
            Ok(bytes) => ui::parse_answer(bytes).and_then(|answer| {
                let ask = file::ask_of(api, Kind::Panel, user, bytes)?;
                // The timers it starts, changes or stops, as in any API 3 answer (one that gets
                // them wrong is refused whole).
                let specs = crate::plugin::timer::parse(bytes, min)?;
                if let Some(found) = self.plugins.find_mut(plugin) {
                    found.timers.apply(specs, std::time::Instant::now())?;
                }
                Ok((answer, ask))
            }),
            Err(CallError::Cancelled) => {
                self.plugins
                    .record(plugin, Right::Panel, None, Outcome::Refused);
                return self.plugin_panel_next();
            }
            Err(error) => {
                return self.plugin_panel_failed(plugin, error.message(), error.is_plugin_failure())
            }
        };
        let (answer, ask) = match parsed {
            Ok(parsed) => parsed,
            Err(error) => {
                let failure = matches!(error, OutputError::Invalid(_));
                return self.plugin_panel_failed(plugin, error.message(), failure);
            }
        };
        if let Some(found) = self.plugins.find_mut(plugin) {
            found.failures.record(false);
        }
        self.plugins.record(plugin, Right::Panel, None, Outcome::Ok);
        if let Some(open) = self.w.plugin_panel.open.as_mut() {
            match answer.tree {
                Some(tree) => open.adopt(tree),
                None => open.error = None,
            }
        }
        let actions = self.plugin_panel_actions(plugin, answer.actions, user, redirect);
        let ask = match ask {
            Some(ask) => self.plugin_file_ask(plugin, None, ask),
            None => Task::none(),
        };
        Task::batch([actions, ask, self.plugin_panel_next()])
    }

    /// Does what a sidebar's answer asks for; `user`: the answer is to an event the user
    /// started (only then may it open a host or a sidebar, run a command or put a line into the
    /// input editor); `redirect`: the answer is to an `open` that an `open_panel` asked for (it
    /// may not send the user on again, so two sidebars never open each other without end).
    fn plugin_panel_actions(
        &mut self,
        plugin: &str,
        actions: Vec<PanelAction>,
        user: bool,
        redirect: bool,
    ) -> Task<Message> {
        let mut tasks = Vec::new();
        for action in actions {
            tasks.push(match action {
                PanelAction::OpenHost {
                    name,
                    user: login,
                    connect,
                } if user => self.plugin_panel_open_host(plugin, name, login, connect),
                // A selection or a filter text never starts a connection.
                PanelAction::OpenHost { .. } => {
                    self.plugins
                        .record(plugin, Right::Panel, None, Outcome::Refused);
                    Task::none()
                }
                PanelAction::Input(text) if user => self.plugin_panel_input(plugin, &text),
                // Selecting or typing in the sidebar never replaces what the user typed.
                PanelAction::Input(_) => {
                    let pane = self.focused().id;
                    self.plugins
                        .record(plugin, Right::Panel, Some(pane), Outcome::Refused);
                    Task::none()
                }
                PanelAction::Command(id) if user => self.run_plugin_command(plugin, &id),
                PanelAction::Command(_) => {
                    self.plugins
                        .record(plugin, Right::Palette, None, Outcome::Refused);
                    Task::none()
                }
                // The sidebar shown already: reading it again could ask without end.
                PanelAction::OpenPanel(id) if self.plugin_panel_shown(plugin, &id) => Task::none(),
                PanelAction::OpenPanel(id) if redirect => {
                    log::info!("plugins: {plugin} sent the user on from a sidebar it was sent to ({id}); not followed");
                    self.plugins
                        .record(plugin, Right::Panel, None, Outcome::Refused);
                    Task::none()
                }
                PanelAction::OpenPanel(id) if user => self.show_plugin_panel(plugin, &id, true),
                // Its `open` would count as the user's.
                PanelAction::OpenPanel(_) => {
                    self.plugins
                        .record(plugin, Right::Panel, None, Outcome::Refused);
                    Task::none()
                }
                // The ways of every other API 3 answer, with their rights and rate limits.
                PanelAction::Notice(notice) => {
                    self.plugin_notice(plugin, notice);
                    Task::none()
                }
                PanelAction::Header(header) => {
                    self.plugin_header(plugin, header);
                    Task::none()
                }
                PanelAction::Notify(desktop) => {
                    self.plugin_notify(plugin, desktop);
                    Task::none()
                }
            });
        }
        Task::batch(tasks)
    }

    /// A pane to a host, the way of the host picker (`App::open_hosts` checks the host again
    /// and starts ssh or tsh with an argument vector).
    fn plugin_panel_open_host(
        &mut self,
        plugin: &str,
        name: String,
        user: Option<String>,
        connect: hosts::Connect,
    ) -> Task<Message> {
        let Some(label) = self.plugins.find(plugin).map(|p| p.title().to_owned()) else {
            return Task::none();
        };
        let host = hosts::Host {
            name,
            user,
            source: hosts::SourceId::Other {
                id: crate::plugin::api::source_id(plugin),
                label,
            },
            connect,
        };
        let before = self.focused().id;
        let task = self.open_hosts(String::new(), vec![host], None);
        let opened = self.focused().id != before;
        self.plugins.record(
            plugin,
            Right::Panel,
            opened.then_some(self.focused().id),
            Outcome::Ok,
        );
        if !opened {
            return task;
        }
        // A new pane opened: the keyboard goes to it.
        self.w.sidebar.focused = false;
        Task::batch([crate::focus::release_text(), task])
    }

    /// A line into the input editor of the focused pane (switched on for it if needed); never
    /// Enter, so nothing reaches the program before the user sends it with the editor's checks.
    fn plugin_panel_input(&mut self, plugin: &str, line: &str) -> Task<Message> {
        let pane = self.focused().id;
        if self.focused().is_tunnel() {
            self.plugins
                .record(plugin, Right::Panel, Some(pane), Outcome::Refused);
            return Task::none();
        }
        let switched = if self.focused().editor.is_none() {
            self.toggle_editor(pane)
        } else {
            Task::none()
        };
        self.editor_insert(pane, line, true);
        self.plugins
            .record(plugin, Right::Panel, Some(pane), Outcome::Ok);
        self.w.sidebar.focused = false;
        Task::batch([switched, self.editor_refocus(pane)])
    }

    pub(crate) fn plugin_panel_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Answer {
                call,
                plugin,
                panel,
                load,
                result,
            } => return self.plugin_panel_answer(call, &plugin, &panel, load, &result),
            Msg::Reload => return self.plugin_panel_event(Event::Open),
            Msg::Click(id) => {
                let known = self
                    .w
                    .plugin_panel
                    .open
                    .as_ref()
                    .and_then(|open| open.tree.as_ref())
                    .is_some_and(|tree| tree.has_button(&id));
                if known {
                    return self.plugin_panel_event(Event::Click { id });
                }
            }
            Msg::Sort(table, column) => {
                let Some(open) = self.w.plugin_panel.open.as_mut() else {
                    return Task::none();
                };
                if let Some(state) = open.tables.get_mut(&table) {
                    state.sort = Some(match state.sort {
                        Some(sort) if sort.column == column => Sort {
                            column,
                            descending: !sort.descending,
                        },
                        _ => Sort {
                            column,
                            descending: false,
                        },
                    });
                    open.rearrange(&table);
                }
            }
            Msg::Select(table, row) => return self.plugin_panel_select(table, row),
            Msg::RowAction(table, row, action) => {
                let offered = self
                    .w
                    .plugin_panel
                    .open
                    .as_ref()
                    .and_then(|open| open.tree.as_ref()?.table(&table))
                    .and_then(|found| {
                        let row = found.row(&row)?;
                        Some(found.actions_of(row).iter().any(|a| a.id == action))
                    })
                    .unwrap_or(false);
                if offered {
                    return self.plugin_panel_event(Event::RowAction { table, row, action });
                }
            }
            Msg::Filter(table, text) => {
                let Some(open) = self.w.plugin_panel.open.as_mut() else {
                    return Task::none();
                };
                // A late edit from the field of an older tree: this table has no field now.
                let (search, events) = open
                    .tree
                    .as_ref()
                    .and_then(|tree| tree.table(&table))
                    .map_or((false, false), |found| (found.search, found.filter_events));
                let Some(state) = open.tables.get_mut(&table).filter(|_| search) else {
                    return Task::none();
                };
                state.filter = text.chars().take(ui::MAX_TEXT).collect();
                state.offset = 0.0;
                open.rearrange(&table);
                // The table itself to the top too: its rows are laid out from there now.
                let top = scroll_table(&table, 0.0);
                if events {
                    open.filter_edit += 1;
                    let edit = open.filter_edit;
                    return Task::batch([
                        top,
                        Task::perform(
                            updater::blocking(|| std::thread::sleep(DEBOUNCE)),
                            move |_| panel_message(Msg::FilterDue(table.clone(), edit)),
                        ),
                    ]);
                }
                return top;
            }
            Msg::FilterDue(table, edit) => {
                let Some(open) = self.w.plugin_panel.open.as_ref() else {
                    return Task::none();
                };
                if open.filter_edit != edit {
                    return Task::none();
                }
                let Some(text) = open.tables.get(&table).map(|state| state.filter.clone()) else {
                    return Task::none();
                };
                return self.plugin_panel_event(Event::Filter { table, text });
            }
            Msg::Group(table, group) => {
                let Some(open) = self.w.plugin_panel.open.as_mut() else {
                    return Task::none();
                };
                if let Some(state) = open.tables.get_mut(&table) {
                    if !state.collapsed.remove(&group) {
                        state.collapsed.insert(group);
                    }
                    open.rearrange(&table);
                }
            }
            Msg::Scrolled(table, offset, height) => {
                if let Some(state) = self
                    .w
                    .plugin_panel
                    .open
                    .as_mut()
                    .and_then(|open| open.tables.get_mut(&table))
                {
                    state.offset = offset as f32;
                    state.height = height as f32;
                }
            }
            Msg::Form(id, FormMessage(message)) => {
                let Some(open) = self.w.plugin_panel.open.as_mut() else {
                    return Task::none();
                };
                let (Some(tree), Some(state)) = (open.tree.as_ref(), open.forms.get_mut(&id))
                else {
                    return Task::none();
                };
                let Some(form) = tree.form(&id) else {
                    return Task::none();
                };
                if let Some(event) = state.update(form, message) {
                    return self.plugin_panel_event(Event::Form(event));
                }
            }
        }
        Task::none()
    }

    /// Selects `row` of `table` and tells the plugin (unless it was selected already).
    fn plugin_panel_select(&mut self, table: String, row: String) -> Task<Message> {
        let Some(open) = self.w.plugin_panel.open.as_mut() else {
            return Task::none();
        };
        let Some(found) = open
            .tree
            .as_ref()
            .and_then(|tree| tree.table(&table))
            .filter(|found| found.row(&row).is_some())
        else {
            return Task::none();
        };
        let Some(state) = open.tables.get_mut(&table) else {
            return Task::none();
        };
        if state.selected.as_deref() == Some(row.as_str()) {
            return Task::none();
        }
        state.selected = Some(row.clone());
        let scroll = scroll_to_selected(found, state);
        Task::batch([
            scroll,
            self.plugin_panel_event(Event::Select { table, row }),
        ])
    }

    /// The panel's keys while the sidebar has the keyboard: Up, Down, Page Up, Page Down, Home
    /// and End choose a row of the first table, F5 reads the sidebar again, typed text goes
    /// into the first table's filter field. `None`: not one of them.
    pub(crate) fn plugin_panel_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
    ) -> Option<Task<Message>> {
        if modifiers.control() || modifiers.alt() || modifiers.logo() {
            return None;
        }
        if matches!(key, Key::Named(Named::F5)) {
            return Some(self.plugin_panel_event(Event::Open));
        }
        let open = self.w.plugin_panel.open.as_ref()?;
        let table = open.tree.as_ref()?.tables().into_iter().next()?;
        let state = open.tables.get(&table.id)?;
        // Typing goes into the filter even when no row matches (any more).
        if let (Key::Character(typed), true) = (key, table.search) {
            let filter = format!("{}{typed}", state.filter);
            let id = table.id.clone();
            return Some(Task::batch([
                self.plugin_panel_message(Msg::Filter(id.clone(), filter)),
                iced::widget::operation::focus(filter_id(&id)),
            ]));
        }
        let rows: Vec<usize> = state
            .lines
            .iter()
            .filter_map(|line| match line {
                Line::Row(index) => Some(*index),
                Line::Group { .. } => None,
            })
            .collect();
        let at = state
            .selected
            .as_deref()
            .and_then(|key| rows.iter().position(|&index| table.rows[index].key == key));
        let last = rows.len().checked_sub(1)?;
        let next = match key {
            Key::Named(Named::ArrowUp) => at.map_or(0, |at| at.saturating_sub(1)),
            Key::Named(Named::ArrowDown) => at.map_or(0, |at| (at + 1).min(last)),
            Key::Named(Named::PageUp) => at.map_or(0, |at| at.saturating_sub(10)),
            Key::Named(Named::PageDown) => at.map_or(0, |at| (at + 10).min(last)),
            Key::Named(Named::Home) => 0,
            Key::Named(Named::End) => last,
            _ => return None,
        };
        let (id, row) = (table.id.clone(), table.rows[rows[next]].key.clone());
        Some(self.plugin_panel_select(id, row))
    }

    /// What the sidebar shows for a plugin sidebar.
    pub(crate) fn plugin_panel_view<'a>(&'a self, win: &'a Win) -> Content<'a> {
        let t = theme::tokens();
        let Some(open) = win.plugin_panel.open.as_ref() else {
            return Content {
                title: tr("Plugin sidebar").to_owned(),
                buttons: Vec::new(),
                body: overlay::hint(tr("No plugin offers a sidebar.")),
                hint: tr("Esc terminal").to_owned(),
            };
        };
        let found = self.plugins.find(&open.plugin);
        let lang = crate::i18n::language();
        let title = found
            .and_then(|plugin| {
                let def = plugin
                    .installed
                    .manifest
                    .panels
                    .iter()
                    .find(|def| def.id == open.panel)?;
                let panel = def.title_in(lang);
                // A sidebar named like its plugin says the name once.
                Some(if panel == plugin.title() {
                    panel.to_owned()
                } else {
                    format!("{panel} · {}", plugin.title())
                })
            })
            .unwrap_or_else(|| tr("Plugin sidebar").to_owned());
        let mut parts: Vec<Element<'a, Message>> = Vec::new();
        // A refused call already says the same.
        if let Some(why) =
            panel_unavailable(found).filter(|why| open.error.as_deref() != Some(tr(why)))
        {
            parts.push(overlay::hint_colored(tr(why), t.copper_text));
        }
        if let Some(error) = &open.error {
            parts.push(overlay::hint_colored(error.clone(), t.copper_text));
        }
        let mut fills = false;
        match &open.tree {
            None if open.calling.is_some() => parts.push(overlay::hint(tr("Loading…"))),
            None => {}
            Some(tree) => {
                fills = tree
                    .elements
                    .iter()
                    .any(|element| matches!(element, ui::Element::Table(_)));
                for group in tree.elements.chunk_by(both_buttons) {
                    // Beside a table nothing scrolls as a whole: a form scrolls itself, as high
                    // as its fields up to a limit, so it leaves the rest to the tables.
                    parts.push(match group {
                        [element @ ui::Element::Form { id, .. }] if fills => container(
                            scrollable(element_view(open, element, true))
                                .id(form_scroll_id(id))
                                .direction(theme::scroll_vertical())
                                .style(theme::scrollbar_style),
                        )
                        .max_height(dim::scaled(FORM_MAX_HEIGHT))
                        .into(),
                        _ => group_view(open, group, true),
                    });
                }
            }
        }
        let content = column(parts).spacing(dim::space_s()).width(Length::Fill);
        // Tables scroll themselves and share the height; anything else scrolls as a whole.
        let body: Element<'a, Message> = if fills {
            content.height(Length::Fill).into()
        } else {
            scrollable(content)
                .direction(theme::scroll_vertical())
                .style(theme::scrollbar_style)
                .height(Length::Fill)
                .into()
        };
        Content {
            title,
            buttons: vec![sidebar::header_button(
                Glyph::Clock,
                tr("Read again"),
                panel_message(Msg::Reload),
            )],
            body,
            hint: tr("↑↓ choose · F5 read again · Esc terminal").to_owned(),
        }
    }
}

/// Why a shown sidebar of `plugin` (`None`: removed meanwhile) cannot be read now, if it cannot
/// (the English text for `tr`).
fn panel_unavailable(plugin: Option<&Plugin>) -> Option<&'static str> {
    let Some(plugin) = plugin else {
        return Some("This plugin is not installed.");
    };
    if plugin.may(Right::Panel) {
        return None;
    }
    Some(if plugin.state != crate::plugin_app::State::Running {
        "The plugin is not running."
    } else if !crate::policy::current().right_allowed(Right::Panel) {
        "The system policy does not allow plugin sidebars."
    } else {
        "The plugin may no longer show sidebars (Settings → Plugins)."
    })
}

/// Keeps the selected row of `table` in view (the scroll position is set here too, so the
/// rows around it are laid out at once).
fn scroll_to_selected(table: &ui::Table, state: &mut TableState) -> Task<Message> {
    let Some(key) = state.selected.as_deref() else {
        return Task::none();
    };
    let Some(at) = state
        .lines
        .iter()
        .position(|line| matches!(line, Line::Row(index) if table.rows[*index].key == key))
    else {
        return Task::none();
    };
    let height = line_height();
    let top = at as f32 * height;
    let view = state.view_height();
    let offset = if top < state.offset {
        top
    } else if top + height > state.offset + view {
        top + height - view
    } else {
        return Task::none();
    };
    state.offset = offset;
    scroll_table(&table.id, offset)
}

/// Scrolls `table` so that `y` is at its top.
fn scroll_table(table: &str, y: f32) -> Task<Message> {
    iced::widget::operation::scroll_to(
        scroll_id(table),
        iced::widget::operation::AbsoluteOffset {
            x: None,
            y: Some(y),
        },
    )
}

fn filter_id(table: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("plugin-panel-filter-{table}"))
}

fn form_scroll_id(form: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("plugin-panel-form-{form}"))
}

fn scroll_id(table: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("plugin-panel-table-{table}"))
}

/// The colour of the theme for `color` (text).
fn text_color(color: Color) -> iced::Color {
    let t = theme::tokens();
    match color {
        Color::Default => t.text,
        Color::Dim => t.text_tertiary,
        Color::Accent | Color::Success => t.verdigris_text,
        Color::Warning => t.copper_text,
        Color::Danger => t.live_text,
        Color::Info => t.info_text,
    }
}

fn pill_kind(color: Color) -> PillKind {
    match color {
        Color::Default | Color::Dim => PillKind::Neutral,
        Color::Accent | Color::Success => PillKind::Verdigris,
        Color::Warning => PillKind::Copper,
        Color::Danger => PillKind::Live,
        Color::Info => PillKind::Info,
    }
}

fn button_kind(style: ButtonStyle) -> ButtonKind {
    match style {
        ButtonStyle::Secondary => ButtonKind::Secondary,
        ButtonStyle::Primary => ButtonKind::Primary,
        ButtonStyle::Danger => ButtonKind::Copper,
    }
}

fn badge<'a>(label: impl text::IntoFragment<'a>, color: Color) -> Element<'a, Message> {
    overlay::chip(label, pill_kind(color))
}

fn both_buttons(a: &ui::Element, b: &ui::Element) -> bool {
    matches!(a, ui::Element::Button(_)) && matches!(b, ui::Element::Button(_))
}

/// A run of elements from `chunk_by(both_buttons)`: one element, or buttons that follow each
/// other side by side (they wrap only when the room runs out).
fn group_view<'a>(open: &'a Open, group: &'a [ui::Element], top: bool) -> Element<'a, Message> {
    match group {
        [element] => element_view(open, element, top),
        buttons => row(buttons
            .iter()
            .map(|button| element_view(open, button, false)))
        .spacing(dim::space_xs())
        .wrap()
        .into(),
    }
}

fn properties<'a>(items: &'a [ui::Property]) -> Element<'a, Message> {
    let t = theme::tokens();
    column(items.iter().map(|item| {
        row![
            text(&item.label)
                .size(dim::font_small())
                .color(t.text_tertiary)
                .width(Length::FillPortion(2)),
            text(&item.value)
                .size(dim::font_small())
                .color(text_color(item.color))
                .width(Length::FillPortion(3)),
        ]
        .spacing(dim::space_s())
        .into()
    }))
    .spacing(dim::space_xs())
    .into()
}

/// One element of the tree; `top`: directly in the sidebar (a table there fills the height).
fn element_view<'a>(open: &'a Open, element: &'a ui::Element, top: bool) -> Element<'a, Message> {
    match element {
        ui::Element::Text {
            text: body,
            style,
            color,
        } => {
            let label = text(body.as_str()).color(text_color(*color));
            match style {
                ui::TextStyle::Body => label.size(dim::font_ui()),
                ui::TextStyle::Title => label.size(dim::font_ui()).font(fonts::UI_SEMIBOLD),
                ui::TextStyle::Dim => label
                    .size(dim::font_small())
                    .color(theme::tokens().text_tertiary),
                ui::TextStyle::Mono => label.size(dim::font_small()).font(fonts::TERMINAL_FONT),
            }
            .into()
        }
        ui::Element::Badges(items) => row(items.iter().map(|item| badge(&item.text, item.color)))
            .spacing(dim::space_xs())
            .wrap()
            .into(),
        ui::Element::Properties(items) => properties(items),
        ui::Element::Row(children) => row(children
            .iter()
            .map(|child| element_view(open, child, false)))
        .spacing(dim::space_xs())
        .align_y(iced::Alignment::Center)
        .wrap()
        .into(),
        ui::Element::Section { title, children } => {
            let mut parts: Vec<Element<'a, Message>> = Vec::new();
            if let Some(title) = title {
                parts.push(overlay::section_label(title));
            }
            parts.extend(
                children
                    .chunk_by(both_buttons)
                    .map(|group| group_view(open, group, false)),
            );
            column(parts).spacing(dim::space_xs()).into()
        }
        ui::Element::Divider => overlay::divider(),
        ui::Element::Button(item) => overlay::compact_action(
            item.label.as_str(),
            button_kind(item.style),
            Some(panel_message(Msg::Click(item.id.clone()))),
        ),
        ui::Element::Table(table) => table_view(open, table, top),
        ui::Element::Form { id, form } => match open.forms.get(id) {
            Some(state) => {
                let id = id.clone();
                crate::plugin_form_view::view(form, state)
                    .map(move |message| panel_message(Msg::Form(id.clone(), FormMessage(message))))
            }
            None => Space::new().into(),
        },
    }
}

/// A table: its filter field, the column titles (a click sorts), the lines in view and the
/// selected row's details and actions.
fn table_view<'a>(open: &'a Open, table: &'a ui::Table, top: bool) -> Element<'a, Message> {
    let t = theme::tokens();
    let Some(state) = open.tables.get(&table.id) else {
        return Space::new().into();
    };
    let mut parts: Vec<Element<'a, Message>> = Vec::new();
    if table.search {
        let id = table.id.clone();
        parts.push(
            text_input(
                table.placeholder.as_deref().unwrap_or(tr("Filter")),
                &state.filter,
            )
            .id(filter_id(&table.id))
            .on_input(move |value| panel_message(Msg::Filter(id.clone(), value)))
            .size(dim::font_ui())
            .padding([dim::space_s(), dim::space_m()])
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()))
            .into(),
        );
    }
    let widths = column_widths(table, &state.widest);
    let header = table.columns.iter().enumerate().map(|(index, column)| {
        let arrow = match state.sort {
            Some(sort) if sort.column == index && sort.descending => " ↓",
            Some(sort) if sort.column == index => " ↑",
            _ => "",
        };
        let room = widths.px[index] - 2.0 * dim::space_xs() - title_width(arrow);
        let label = text(format!("{}{arrow}", fit_shown(&column.title, room)))
            .size(dim::font_small())
            .font(fonts::UI_SEMIBOLD)
            .color(t.text_secondary)
            .wrapping(text::Wrapping::None);
        let head = button(label)
            .padding([dim::space_xxs(), dim::space_xs()])
            .width(widths.length(index))
            .style(overlay::row_style(false, dim::radius_small()))
            .on_press_maybe(
                column
                    .sortable
                    .then(|| panel_message(Msg::Sort(table.id.clone(), index))),
            );
        head.into()
    });
    // Room for the colour mark of the rows, so the titles stand above their cells.
    let header = row(std::iter::once(Space::new().width(dim::scaled(MARK)).into()).chain(header))
        .spacing(dim::space_xs())
        .padding([0.0, dim::space_s()]);
    parts.push(header.into());
    let total = state.lines.len();
    if table.rows.is_empty() {
        parts.push(overlay::hint(
            table.empty.as_deref().unwrap_or(tr("Nothing to show.")),
        ));
    } else if total == 0 {
        parts.push(overlay::hint(tr("No row matches the filter.")));
    }
    let height = line_height();
    let (first, last) = visible_range(state, total, height);
    let mut lines: Vec<Element<'a, Message>> = Vec::with_capacity(last - first + 2);
    lines.push(
        Space::new()
            .height(Length::Fixed(first as f32 * height))
            .into(),
    );
    for line in &state.lines[first..last] {
        lines.push(line_view(table, state, line, height, &widths));
    }
    lines.push(
        Space::new()
            .height(Length::Fixed((total - last) as f32 * height))
            .into(),
    );
    let id = table.id.clone();
    let list = scrollable(column(lines))
        .id(scroll_id(&table.id))
        .direction(theme::scroll_vertical())
        .style(theme::scrollbar_style)
        .on_scroll(move |viewport| {
            let offset = viewport.absolute_offset().y.max(0.0) as u32;
            let height = viewport.bounds().height.max(0.0) as u32;
            panel_message(Msg::Scrolled(id.clone(), offset, height))
        });
    // Nested, a table is as high as its rows up to a limit, so a short one leaves no gap.
    parts.push(if top {
        list.height(Length::Fill).into()
    } else {
        container(list)
            .max_height(dim::scaled(NESTED_HEIGHT))
            .into()
    });
    if total > 0 && rows_shown(state) != table.rows.len() {
        parts.push(overlay::hint(fill(
            tr("{shown} of {count}"),
            &[
                ("shown", &rows_shown(state).to_string()),
                ("count", &table.rows.len().to_string()),
            ],
        )));
    }
    if let Some(row) = state.selected.as_deref().and_then(|key| table.row(key)) {
        if let Some(detail) = detail_view(table, row) {
            parts.push(detail);
        }
    }
    let content = column(parts).spacing(dim::space_xs());
    if top {
        content.height(Length::Fill).into()
    } else {
        content.into()
    }
}

/// The width of the colour mark at the start of a row (unscaled pixels).
const MARK: f32 = 3.0;

/// The widths of a table's columns in pixels, and the column that takes the rest of the room.
#[derive(Debug)]
struct Widths {
    px: Vec<f32>,
    rest: usize,
}

impl Widths {
    /// The rest column fills, so the estimate of the room never leaves a gap at the end.
    fn length(&self, index: usize) -> Length {
        if index == self.rest {
            Length::Fill
        } else {
            Length::Fixed(self.px.get(index).copied().unwrap_or_default())
        }
    }
}

/// The widest cell of each column of `table`, in em: its plain texts and its badges.
fn widest(table: &ui::Table) -> Vec<(f32, f32)> {
    let mut widest = vec![(0.0_f32, 0.0_f32); table.columns.len()];
    for row in &table.rows {
        for (cell, widest) in row.cells.iter().zip(&mut widest) {
            let em = crate::titlebar::text_width(&cell.text, 1.0);
            if cell.badge {
                widest.1 = widest.1.max(em);
            } else {
                widest.0 = widest.0.max(em);
            }
        }
    }
    widest
}

/// The estimated width of `content` in the size of the table texts.
fn title_width(content: &str) -> f32 {
    crate::titlebar::text_width(content, dim::font_small())
}

/// `content` as shown (masked while presenting, so a cut never splits a name the masking would
/// have found), cut with "…" at its end to `room` pixels in the size of the table texts.
fn fit_shown(content: &str, room: f32) -> String {
    let shown = crate::present_view::shown(content);
    crate::titlebar::fit_title(&shown, room.max(0.0), dim::font_small())
}

/// The widths of the columns of `table` in the sidebar (see [`widths_in`]).
fn column_widths(table: &ui::Table, widest: &[(f32, f32)]) -> Widths {
    let size = dim::font_small();
    let natural: Vec<f32> = table
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let (plain, badge) = widest.get(index).copied().unwrap_or_default();
            let badge = if badge > 0.0 {
                badge * size + 2.0 * dim::scaled(BADGE_PADDING)
            } else {
                0.0
            };
            let title = title_width(&column.title) + title_width(" ↓") + 2.0 * dim::space_xs();
            (plain * size).max(badge).max(title)
        })
        .collect();
    let text: Vec<bool> = (0..table.columns.len())
        .map(|index| widest.get(index).is_some_and(|(plain, _)| *plain > 0.0))
        .collect();
    // The sidebar without its padding, the padding and mark of a row and the gaps beside the
    // mark and between the cells.
    let room = dim::scaled(sidebar::WIDTH)
        - 2.0 * (dim::space_l() + dim::space_s())
        - dim::scaled(MARK)
        - dim::space_xs() * table.columns.len() as f32;
    widths_in(
        &table.columns,
        &natural,
        &text,
        room,
        dim::scaled(MIN_COLUMN),
    )
}

/// Every column as wide as its widest cell (at least `min`, at most its share of `room` by its
/// weight), but the last text column (left-aligned and not only badges) takes what is left.
/// When that would be less than `min`, the other columns shrink evenly to make room for it.
fn widths_in(
    columns: &[ui::Column],
    natural: &[f32],
    text: &[bool],
    room: f32,
    min: f32,
) -> Widths {
    let left = |index: &usize| columns[*index].align == Align::Left;
    let rest = (0..columns.len())
        .rev()
        .find(|index| left(index) && text.get(*index).copied().unwrap_or(false))
        .or_else(|| (0..columns.len()).rev().find(left))
        .unwrap_or(columns.len().saturating_sub(1));
    let weights = columns
        .iter()
        .map(|column| f32::from(column.width))
        .sum::<f32>()
        .max(1.0);
    let mut px: Vec<f32> = columns
        .iter()
        .zip(natural)
        .map(|(column, natural)| {
            let share = room * f32::from(column.width) / weights;
            natural.min(share).max(min)
        })
        .collect();
    if px.is_empty() {
        return Widths { px, rest };
    }
    let others: f32 = px
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != rest)
        .map(|(_, width)| width)
        .sum();
    if room - others < min && others > 0.0 {
        let scale = ((room - min) / others).max(0.0);
        for (index, width) in px.iter_mut().enumerate() {
            if index != rest {
                *width *= scale;
            }
        }
        px[rest] = min.min(room).max(0.0);
    } else {
        px[rest] = room - others;
    }
    Widths { px, rest }
}

fn rows_shown(state: &TableState) -> usize {
    state
        .lines
        .iter()
        .filter(|line| matches!(line, Line::Row(_)))
        .count()
}

/// The lines to lay out: those in view (by the table's last reported scroll position and
/// height) and [`OVERSCAN`] more on each side.
fn visible_range(state: &TableState, total: usize, height: f32) -> (usize, usize) {
    let view = state.view_height();
    let first = ((state.offset / height) as usize)
        .saturating_sub(OVERSCAN)
        .min(total);
    let count = (view / height).ceil() as usize + 2 * OVERSCAN;
    (first, (first + count).min(total))
}

fn line_view<'a>(
    table: &'a ui::Table,
    state: &'a TableState,
    line: &'a Line,
    height: f32,
    widths: &Widths,
) -> Element<'a, Message> {
    let t = theme::tokens();
    match line {
        Line::Group {
            name,
            count,
            collapsed,
        } => {
            let label = row![
                text(if *collapsed { "▸" } else { "▾" })
                    .size(dim::font_small())
                    .color(t.text_tertiary),
                text(if name.is_empty() {
                    tr("Other")
                } else {
                    name.as_str()
                })
                .size(dim::font_small())
                .font(fonts::UI_SEMIBOLD)
                .wrapping(text::Wrapping::None)
                .width(Length::Fill),
                text(count.to_string())
                    .size(dim::font_small())
                    .color(t.text_tertiary),
            ]
            .spacing(dim::space_xs())
            .align_y(iced::Alignment::Center);
            button(label)
                .on_press(panel_message(Msg::Group(table.id.clone(), name.clone())))
                .width(Length::Fill)
                .height(Length::Fixed(height))
                .padding([0.0, dim::space_s()])
                .style(overlay::row_style(false, dim::radius_button()))
                .into()
        }
        Line::Row(index) => {
            let item = &table.rows[*index];
            let selected = state.selected.as_deref() == Some(item.key.as_str());
            let mark = container(Space::new())
                .width(Length::Fixed(dim::scaled(MARK)))
                .height(Length::Fixed(height * 0.6))
                .style(move |_| container::Style {
                    background: (item.color != Color::Default)
                        .then(|| iced::Background::Color(text_color(item.color))),
                    border: iced::Border {
                        radius: dim::scaled(2.0).into(),
                        ..iced::Border::default()
                    },
                    ..container::Style::default()
                });
            let columns = table.columns.iter().zip(&item.cells).enumerate();
            let cells = row(columns.map(|(index, (column, cell))| {
                let room = widths.px[index];
                let content: Element<'a, Message> = if cell.badge && !cell.text.is_empty() {
                    badge(
                        fit_shown(&cell.text, room - 2.0 * dim::scaled(BADGE_PADDING)),
                        cell.color,
                    )
                } else {
                    text(fit_shown(&cell.text, room))
                        .size(dim::font_small())
                        .color(text_color(cell.color))
                        .wrapping(text::Wrapping::None)
                        .into()
                };
                let width = widths.length(index);
                let place = container(content).width(width).clip(true);
                match column.align {
                    Align::Left => place.align_left(width),
                    Align::Right => place.align_right(width),
                }
                .into()
            }))
            .spacing(dim::space_xs())
            .align_y(iced::Alignment::Center);
            let choose = panel_message(Msg::Select(table.id.clone(), item.key.clone()));
            let body = button(
                row![mark, cells]
                    .spacing(dim::space_xs())
                    .align_y(iced::Alignment::Center),
            )
            .on_press(choose.clone())
            .width(Length::Fill)
            .height(Length::Fixed(height))
            .padding([0.0, dim::space_s()])
            .style(overlay::row_style(selected, dim::radius_button()));
            // A right click selects the row too: its actions are below the table.
            mouse_area(body).on_right_press(choose).into()
        }
    }
}

/// The details and actions of the selected row, if it has any.
fn detail_view<'a>(table: &'a ui::Table, row: &'a ui::Row) -> Option<Element<'a, Message>> {
    let actions = table.actions_of(row);
    if row.detail.is_empty() && actions.is_empty() {
        return None;
    }
    let mut parts: Vec<Element<'a, Message>> = Vec::new();
    if !row.detail.is_empty() {
        parts.push(properties(&row.detail));
    }
    if !actions.is_empty() {
        parts.push(
            iced::widget::Row::with_children(actions.into_iter().map(|action| {
                overlay::compact_action(
                    action.label.as_str(),
                    button_kind(action.style),
                    Some(panel_message(Msg::RowAction(
                        table.id.clone(),
                        row.key.clone(),
                        action.id.clone(),
                    ))),
                )
            }))
            .spacing(dim::space_xs())
            .wrap()
            .into(),
        );
    }
    Some(
        overlay::inset(column(parts).spacing(dim::space_s()))
            .padding(dim::space_m())
            .width(Length::Fill)
            .into(),
    )
}

#[cfg(test)]
pub(crate) mod tests;
