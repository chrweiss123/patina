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
use std::collections::{HashMap, HashSet};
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
use crate::plugin::layout::Layout;
use crate::plugin::ui::{self, Align, ButtonStyle, Color, Event, Line, PanelAction, Sort, Tree};
use crate::plugin::{CallError, Right};
use crate::plugin_app::{file, Kind, Plugin};
use crate::plugin_display::{color_pill, color_text};
use crate::plugin_layout_view::{self, LayoutMsg, LayoutState};
use crate::plugin_view_app::Place;
use crate::sidebar::{self, Content, Panel};
use crate::theme::{self, dim, ButtonKind};
use crate::{fonts, hosts, updater, App, Message, Win};

/// The pause after typing in a filter field before the plugin hears it.
const DEBOUNCE: Duration = Duration::from_millis(300);
/// Events that may wait while a call runs (more are dropped, the oldest first).
pub(crate) const MAX_QUEUE: usize = 32;
/// Rows laid out above and below the visible ones.
const OVERSCAN: usize = 8;
/// The height assumed for a table before it reports its own.
const FIRST_HEIGHT: f32 = 1600.0;
/// The most a table inside a row or section takes (top-level tables fill the sidebar).
const NESTED_HEIGHT: f32 = 320.0;
/// The most a form beside a table takes before it scrolls (a shorter one takes its own height).
const FORM_MAX_HEIGHT: f32 = 360.0;
/// The narrowest a table column gets while there is room (unscaled pixels): enough for a short
/// badge or number; a column is as wide as its widest cell or title (up to its share).
const MIN_COLUMN: f32 = 24.0;
/// The inner padding of a badge on each side (as `overlay::chip`).
const BADGE_PADDING: f32 = 10.0;

/// The height of one table line (unscaled pixels).
fn line_height() -> f32 {
    dim::scaled(28.0)
}

/// The height of a line of `table`: two lines high when a cell has a second line (API 4).
fn row_height(table: &ui::Table) -> f32 {
    if table.tall {
        dim::scaled(44.0)
    } else {
        line_height()
    }
}

/// The plugin sidebar of one window.
#[derive(Default)]
pub struct State {
    /// The sidebar shown (or last shown, while another panel is open).
    pub open: Option<Open>,
    /// The plugin and sidebar opened last (for the shortcut).
    pub last: Option<(String, String)>,
    /// The drag on the sidebar's left edge (see `plugin_sidebar_width.rs`).
    pub resize: crate::plugin_sidebar_width::Resize,
}

/// One plugin sidebar and what the user did in it: one instance of the view (the sidebar of a
/// window, or a pane; see `plugin_view_app.rs`). The calls are not the instance's: all
/// instances of one plugin view share them (`plugin_view_app::Channel`) and show the same tree.
#[derive(Default)]
pub struct Open {
    pub plugin: String,
    pub panel: String,
    /// The plugin's tree, shared with the other instances of the view (the view's channel
    /// holds it too, see `plugin_view_app::Channel`).
    pub tree: Option<Arc<Tree>>,
    /// API 5: the plugin's layout tree instead, shared the same way.
    pub layout: Option<Arc<crate::plugin::layout::Layout>>,
    /// Why the last answer was not used.
    pub error: Option<String>,
    /// Makes the ids of its widgets its own ("" for the sidebar), so that scrolling or focusing
    /// in one instance never moves another.
    pub(crate) scope: String,
    /// The width its body was last laid out in (a pane; 0 before it was drawn, and for the
    /// sidebar, whose width is known): rows chosen with the keyboard are scrolled into view
    /// with it.
    pub(crate) width: std::cell::Cell<f32>,
    /// What the user did in the layout tree (API 5), kept by id and key across new trees.
    pub layout_state: LayoutState,
    pub tables: HashMap<String, TableState>,
    pub forms: HashMap<String, FormState>,
    /// The number of the last filter edit (only the last one is sent after the pause).
    pub filter_edit: u64,
    /// API 4: the `form_change` of the last typing in a form, sent after the pause unless a
    /// newer edit (its number) or another event of the form came first.
    form_typed: Option<(u64, Event)>,
    form_edit: u64,
}

impl Open {
    pub(crate) fn new(plugin: &str, panel: &str) -> Self {
        Open {
            plugin: plugin.to_owned(),
            panel: panel.to_owned(),
            ..Open::default()
        }
    }

    pub(crate) fn is(&self, plugin: &str, panel: &str) -> bool {
        self.plugin == plugin && self.panel == panel
    }

    /// Shows `tree`, keeping what the user did in its tables and forms.
    pub(crate) fn adopt(&mut self, tree: Arc<Tree>) {
        let mut ids = Vec::new();
        walk_forms(&tree, &mut |id, _| ids.push(id.to_owned()));
        let forms = ids
            .iter()
            .filter_map(|id| Some((id.as_str(), tree.form(id)?)))
            .collect();
        self.keep(tree.tables(), forms);
        self.tree = Some(tree);
        // A panel tree replaces a layout (API 5).
        self.layout = None;
        self.layout_state = LayoutState::scoped(&self.scope);
        self.error = None;
    }

    /// Shows the view's one layout tree `layout` (API 5; shared by all instances, see
    /// `plugin_view_app::Channel`), keeping what the user did by id and key; the items in
    /// `reopened` (list, key) take the `open` their update set. Returns the lists whose scroll
    /// position is to be restored.
    pub(crate) fn adopt_layout(
        &mut self,
        layout: Arc<Layout>,
        reopened: &[(String, String)],
    ) -> Vec<(String, f32)> {
        self.layout_state.forget(reopened.to_vec());
        let restore = self.layout_state.refresh(&layout);
        let (tables, forms) = plugin_layout_view::tables_and_forms(&layout);
        let forms = forms
            .into_iter()
            .map(|form| (form.id.as_str(), form))
            .collect();
        self.keep(tables, forms);
        self.layout = Some(layout);
        // A layout replaces a panel tree.
        self.tree = None;
        self.error = None;
        restore
    }

    /// Keeps what the user did in `tables` and `forms` (by id); the state of the others goes.
    fn keep(
        &mut self,
        shown: Vec<&ui::Table>,
        shown_forms: Vec<(&str, &crate::plugin::form::Form)>,
    ) {
        let mut tables = HashMap::new();
        for table in shown {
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
            if table.expandable {
                state.expanded.retain(|key| table.row(key).is_some());
            } else {
                state.expanded.clear();
            }
            state.lines = ui::arrange(table, state.sort, &state.filter, &state.collapsed);
            state.widest = widest(table);
            tables.insert(table.id.clone(), state);
        }
        let mut forms = HashMap::new();
        for (id, form) in shown_forms {
            let state = match self.forms.remove(id) {
                Some(mut state) => {
                    state.refresh(form);
                    state
                }
                None => FormState::new(form),
            };
            forms.insert(id.to_owned(), state);
        }
        self.tables = tables;
        self.forms = forms;
    }

    /// Table `id` of the tree or layout shown.
    fn table(&self, id: &str) -> Option<&ui::Table> {
        table_in(&self.tree, &self.layout, id)
    }

    /// Arranges the lines of table `id` again (after its order, filter or groups changed).
    fn rearrange(&mut self, id: &str) {
        let (Some(table), Some(state)) = (
            table_in(&self.tree, &self.layout, id),
            self.tables.get_mut(id),
        ) else {
            return;
        };
        state.lines = ui::arrange(table, state.sort, &state.filter, &state.collapsed);
    }
}

/// Table `id` of `tree` or of `layout` (API 5).
fn table_in<'a>(
    tree: &'a Option<Arc<Tree>>,
    layout: &'a Option<Arc<Layout>>,
    id: &str,
) -> Option<&'a ui::Table> {
    if let Some(tree) = tree {
        return tree.table(id);
    }
    let (tables, _) = plugin_layout_view::tables_and_forms(layout.as_ref()?);
    tables.into_iter().find(|table| table.id == id)
}

/// Form `id` of `tree` or of `layout` (API 5).
fn form_in<'a>(
    tree: &'a Option<Arc<Tree>>,
    layout: &'a Option<Arc<Layout>>,
    id: &str,
) -> Option<&'a crate::plugin::form::Form> {
    if let Some(tree) = tree {
        return tree.form(id);
    }
    let (_, forms) = plugin_layout_view::tables_and_forms(layout.as_ref()?);
    forms.into_iter().find(|form| form.id == id)
}

impl<'a> plugin_layout_view::Host<'a, Message> for Open {
    fn table(&'a self, table: &'a ui::Table, fill: bool, width: f32) -> Element<'a, Message> {
        table_view(
            self,
            table,
            fill.then(|| dim::scaled(TABLE_MIN_HEIGHT)),
            width,
        )
    }

    fn form(&'a self, form: &'a crate::plugin::form::Form) -> Element<'a, Message> {
        match self.forms.get(&form.id) {
            Some(state) => {
                let id = form.id.clone();
                crate::plugin_form_view::view(form, state)
                    .map(move |message| panel_message(Msg::Form(id.clone(), FormMessage(message))))
            }
            None => Space::new().into(),
        }
    }
}

fn layout_message(message: LayoutMsg) -> Message {
    panel_message(Msg::Layout(message))
}

/// The layout tree shown in `open` (API 5), about `width` pixels wide (the sidebar, a pane).
pub(crate) fn plugin_layout_body(open: &Open, width: f32) -> Option<Element<'_, Message>> {
    let layout = open.layout.as_ref()?;
    Some(plugin_layout_view::view(
        layout,
        &open.layout_state,
        width,
        open,
        layout_message,
    ))
}

fn layout_ticks_fast() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(Duration::from_secs(1), || layout_message(LayoutMsg::Tick))
}

fn layout_ticks_slow() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(Duration::from_secs(30), || layout_message(LayoutMsg::Tick))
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
    /// The keys of the unfolded rows (API 4, `Table::expandable`).
    pub expanded: HashSet<String>,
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
    /// Unfold or fold a row of a table (API 4).
    Expand(String, String),
    /// The pause after the typing `u64` in a form is over (API 4).
    FormDue(u64),
    /// A table was scrolled: its offset and height in pixels.
    Scrolled(String, u32, u32),
    /// A message of the form `String`.
    Form(String, FormMessage),
    /// A message of the layout tree (API 5).
    Layout(LayoutMsg),
    /// The drag on the sidebar's left edge.
    Resize(crate::plugin_sidebar_width::Msg),
}

pub(crate) fn panel_message(message: Msg) -> Message {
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
    pub(crate) fn plugin_panel_refusal(&self, plugin: &str, panel: &str) -> Option<String> {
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

    /// Shows sidebar `panel` of `plugin` because an answer of the plugin asks for it
    /// (`open_panel` from a command, menu entry, shortcut, card button or another sidebar). The
    /// user did not ask for it: the answer to its `open` only shows the view (no command, host,
    /// input, file dialog, settings, clipboard or further sidebar), so a plugin's answers never
    /// call each other without end. A view shown already somewhere is brought up, not read.
    pub(crate) fn open_plugin_panel_unasked(&mut self, plugin: &str, panel: &str) -> Task<Message> {
        self.show_plugin_panel(plugin, panel, true)
    }

    /// [`App::open_plugin_panel`]; `unasked`: a plugin's answer asks for it (see
    /// [`App::open_plugin_panel_unasked`]).
    fn show_plugin_panel(&mut self, plugin: &str, panel: &str, unasked: bool) -> Task<Message> {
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
        if unasked && self.plugin_view_open_anywhere(plugin, panel) {
            return self.plugin_view_bring(plugin, panel);
        }
        self.focus_sidebar(Panel::Plugin);
        if !self
            .w
            .plugin_panel
            .open
            .as_ref()
            .is_some_and(|open| open.is(plugin, panel))
        {
            // What another instance of the view shows is shown at once.
            self.w.plugin_panel.open =
                Some(self.plugin_view_instance(plugin, panel, String::new()));
        }
        self.w.plugin_panel.last = Some((plugin.to_owned(), panel.to_owned()));
        let call = if unasked {
            self.plugin_channels
                .entry(plugin, panel)
                .push_unasked(Event::Open);
            self.plugin_panel_next(plugin, panel)
        } else {
            self.plugin_panel_event(Event::Open)
        };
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

    /// `refresh_panel` in an answer of `plugin` (API 5, such as a timer's): view `panel` is
    /// read again where it is open, with a `refresh` the user did not start (its answer only
    /// shows the view). One waiting refresh replaces another; no instance open: nothing.
    pub(crate) fn plugin_refresh_panel(&mut self, plugin: &str, panel: &str) -> Task<Message> {
        if !self.plugin_view_open_anywhere(plugin, panel) {
            return Task::none();
        }
        self.plugin_channels
            .entry(plugin, panel)
            .push_unasked(Event::Refresh);
        self.plugin_panel_next(plugin, panel)
    }

    /// The sidebar panel was shown again (`toggle_sidebar`): it is read again.
    pub(crate) fn plugin_panel_opened(&mut self) -> Task<Message> {
        self.plugin_panel_event(Event::Open)
    }

    /// Hands `event` to the plugin of the shown sidebar: now, or after the call that runs.
    fn plugin_panel_event(&mut self, event: Event) -> Task<Message> {
        self.plugin_panel_event_at(Place::Sidebar, event)
    }

    /// Hands `event` of the instance at `place` to the plugin: now, or after the call of the
    /// view that runs (one queue for all instances of a view).
    pub(crate) fn plugin_panel_event_at(&mut self, place: Place, event: Event) -> Task<Message> {
        let Some((plugin, panel)) = self
            .plugin_open(place)
            .map(|open| (open.plugin.clone(), open.panel.clone()))
        else {
            return Task::none();
        };
        self.plugin_channels.entry(&plugin, &panel).push(event);
        self.plugin_panel_next(&plugin, &panel)
    }

    /// Starts the call for the next waiting event of view `panel` of `plugin`, unless one runs.
    pub(crate) fn plugin_panel_next(&mut self, plugin: &str, panel: &str) -> Task<Message> {
        let Some(channel) = self.plugin_channels.get(plugin, panel) else {
            return Task::none();
        };
        if channel.calling.is_some() || channel.queue.is_empty() {
            return Task::none();
        }
        if let Some(why) = self.plugin_panel_refusal(plugin, panel) {
            self.plugin_channels.entry(plugin, panel).queue.clear();
            for open in self.plugin_instances_mut(plugin, panel) {
                open.error = Some(why.clone());
            }
            return Task::none();
        }
        let number = self.plugin_channels.number();
        let channel = self.plugin_channels.entry(plugin, panel);
        let Some(queued) = channel.queue.pop_front() else {
            return Task::none();
        };
        #[cfg(test)]
        channel.sent.push(queued.event.clone());
        channel.calling = Some(number);
        channel.calling_user = queued.user_started();
        channel.calling_click = queued.clicked();
        channel.calling_redirect = !queued.by_user && matches!(queued.event, Event::Open);
        let event = queued.event;
        let call = Call::Panel {
            panel: panel.to_owned(),
            event,
        };
        let Some(exchange) = self.plugin_exchange(plugin, &call) else {
            // No runtime (tests, or the plugins were switched off): the call stays "running"
            // for the tests to answer, and the view says so.
            return Task::none();
        };
        let load = self.plugins.generation;
        let (plugin, panel) = (plugin.to_owned(), panel.to_owned());
        // Not tied to a window: the instances of the view may be in any of them (and the
        // window that asked may be gone), so the queue never hangs.
        Task::perform(exchange, move |result| {
            panel_message(Msg::Answer {
                call: number,
                plugin: plugin.clone(),
                panel: panel.clone(),
                load,
                result: Arc::new(result),
            })
        })
    }

    /// A call of a view failed: its instances show `message`, the next event goes out.
    fn plugin_panel_failed(
        &mut self,
        plugin: &str,
        panel: &str,
        message: String,
        failure: bool,
    ) -> Task<Message> {
        for open in self.plugin_instances_mut(plugin, panel) {
            open.error = Some(message.clone());
        }
        let failed = self.plugin_failed(plugin, Kind::Panel, None, &message, failure);
        Task::batch([failed, self.plugin_panel_next(plugin, panel)])
    }

    fn plugin_panel_answer(
        &mut self,
        call: u64,
        plugin: &str,
        panel: &str,
        load: u64,
        result: &Result<Vec<u8>, CallError>,
    ) -> Task<Message> {
        let Some(channel) = self
            .plugin_channels
            .get_mut(plugin, panel)
            .filter(|channel| channel.calling == Some(call))
        else {
            return Task::none();
        };
        channel.calling = None;
        let user = channel.calling_user;
        let click = channel.calling_click;
        let redirect = channel.calling_redirect;
        // No instance shows the view any more: its answer is not wanted (as before, when the
        // sidebar showed another one).
        if !self.plugin_view_open_anywhere(plugin, panel) {
            if let Some(channel) = self.plugin_channels.get_mut(plugin, panel) {
                channel.queue.clear();
            }
            return Task::none();
        }
        let running = self.plugins.find_running(plugin);
        let Some((api, min)) = running
            .filter(|found| load == self.plugins.generation && found.may(Right::Panel))
            .map(|found| {
                let manifest = &found.installed.manifest;
                (manifest.api, manifest.timer_min_interval)
            })
        else {
            return self.plugin_panel_next(plugin, panel);
        };
        let parsed = match result {
            // A file to save or open (API 3) only from an event the user started.
            Ok(bytes) => ui::parse_answer(bytes, api).and_then(|answer| {
                let ask = file::ask_of(api, Kind::Panel, user, bytes)?;
                // The timers it starts, changes or stops, as in any API 3 answer (one that gets
                // them wrong is refused whole); applied below, once the tree is accepted.
                let specs = crate::plugin::timer::parse(bytes, min)?;
                Ok((answer, ask, specs))
            }),
            Err(CallError::Cancelled) => {
                self.plugins
                    .record(plugin, Right::Panel, None, Outcome::Refused);
                return self.plugin_panel_next(plugin, panel);
            }
            Err(error) => {
                return self.plugin_panel_failed(
                    plugin,
                    panel,
                    error.message(),
                    error.is_plugin_failure(),
                )
            }
        };
        let (answer, ask, specs) = match parsed {
            Ok(parsed) => parsed,
            Err(error) => {
                let failure = matches!(error, OutputError::Invalid(_));
                return self.plugin_panel_failed(plugin, panel, error.message(), failure);
            }
        };
        // The one tree of the view, changed once (an API 5 `update` applies to the tree the
        // plugin sent last, whichever instance asked); one that breaks the rules is refused whole.
        let shared = match self.plugin_view_change(plugin, panel, answer.tree, answer.layout) {
            Ok(shared) => shared,
            Err(error) => return self.plugin_panel_failed(plugin, panel, error.message(), true),
        };
        // The timers only now: an answer refused for its tree (an `update` that does not apply)
        // changes none of them. The tree is shown only if they are taken as well.
        let timers = self.plugins.find_mut(plugin).map_or(Ok(()), |found| {
            found.timers.apply(specs, std::time::Instant::now())
        });
        if let Err(error) = timers {
            let failure = matches!(error, OutputError::Invalid(_));
            return self.plugin_panel_failed(plugin, panel, error.message(), failure);
        }
        if let Some(found) = self.plugins.find_mut(plugin) {
            found.failures.record(false);
        }
        self.plugins.record(plugin, Right::Panel, None, Outcome::Ok);
        // Every instance of the view shows it (each keeps what the user did in it, and its
        // lists scroll back to where they were).
        let scrolled = self.plugin_view_share(plugin, panel, shared);
        let actions = self.plugin_panel_actions(plugin, answer.actions, user, click, redirect);
        let ask = match ask {
            Some(ask) => self.plugin_file_ask(plugin, None, ask),
            None => Task::none(),
        };
        Task::batch([
            actions,
            ask,
            scrolled,
            self.plugin_panel_next(plugin, panel),
        ])
    }

    /// A message of the layout tree of the instance at `place`: its events go to the plugin
    /// like any other (through the view's one queue).
    fn plugin_layout_message(&mut self, place: Place, message: LayoutMsg) -> Task<Message> {
        let Some(open) = self.plugin_open_mut(place) else {
            return Task::none();
        };
        let Some(layout) = open.layout.clone() else {
            return Task::none();
        };
        let effect = plugin_layout_view::update(&mut open.layout_state, &layout, message);
        let mut tasks = Vec::new();
        if let Some((due, pause)) = effect.due {
            tasks.push(Task::perform(
                updater::blocking(move || {
                    std::thread::sleep(Duration::from_millis(u64::from(pause)));
                }),
                move |_| place.message(Msg::Layout(due.clone())),
            ));
        }
        for event in effect.events {
            tasks.push(self.plugin_panel_event_at(place, Event::Layout(event)));
        }
        Task::batch(tasks)
    }

    /// The tick of the `since` ages of a layout shown in a sidebar or a pane (API 5): once a
    /// second while the newest is under a minute old, else every 30 seconds; none without a
    /// `since`.
    pub(crate) fn plugin_layout_subscription(&self) -> iced::Subscription<Message> {
        let now = plugin_layout_view::unix_now();
        let every = self
            .windows()
            .flat_map(|win| {
                let sidebar = win
                    .plugin_panel
                    .open
                    .as_ref()
                    .filter(|_| win.sidebar.shows(Panel::Plugin));
                let panes = win
                    .tab()
                    .panes
                    .iter()
                    .filter_map(|(_, pane)| pane.plugin_view.as_deref());
                sidebar.into_iter().chain(panes)
            })
            .filter_map(|open| {
                open.layout.as_ref()?;
                plugin_layout_view::tick_every(open.layout_state.newest_since, now)
            })
            .min();
        match every {
            Some(every) if every <= Duration::from_secs(1) => {
                iced::Subscription::run(layout_ticks_fast)
            }
            Some(_) => iced::Subscription::run(layout_ticks_slow),
            None => iced::Subscription::none(),
        }
    }

    /// Does what a sidebar's answer asks for; `user`: the answer is to an event the user
    /// started (only then may it open a host or a sidebar, run a command or put a line into the
    /// input editor); `redirect`: the answer is to an `open` that an `open_panel` asked for (it
    /// may not send the user on again, so two sidebars never open each other without end);
    /// `click`: to a click in the sidebar (only then may it copy, not when it opens).
    fn plugin_panel_actions(
        &mut self,
        plugin: &str,
        actions: Vec<PanelAction>,
        user: bool,
        click: bool,
        redirect: bool,
    ) -> Task<Message> {
        let mut tasks = Vec::new();
        for action in actions {
            tasks.push(match action {
                PanelAction::OpenHost {
                    name,
                    user: login,
                    connect,
                    target,
                    live,
                } if user => {
                    self.plugin_panel_open_host(plugin, name, login, connect, target, live)
                }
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
                PanelAction::OpenPanel(id) if user => self.open_plugin_panel_unasked(plugin, &id),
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
                // API 4. Its own settings page only after something the user started, the
                // clipboard only after a click in the sidebar (as its consent text says).
                PanelAction::OpenSettings if user => {
                    self.plugins.record(plugin, Right::Panel, None, Outcome::Ok);
                    self.open_settings();
                    let name = plugin.to_owned();
                    Task::batch([
                        self.settings_message(crate::settings_ui::Message::Select(
                            crate::settings_ui::Category::Plugins,
                        )),
                        self.settings_message(crate::settings_ui::Message::Plugins(
                            crate::settings_plugins::Msg::OpenSettings(name),
                        )),
                    ])
                }
                PanelAction::Copy(text)
                    if click
                        && self
                            .plugins
                            .find(plugin)
                            .is_some_and(|found| found.may(Right::Clipboard)) =>
                {
                    self.plugins
                        .record(plugin, Right::Clipboard, None, Outcome::Ok);
                    self.copy_to_clipboard(text)
                }
                PanelAction::OpenSettings => {
                    self.plugins
                        .record(plugin, Right::Panel, None, Outcome::Refused);
                    Task::none()
                }
                PanelAction::Copy(_) => {
                    log::info!("plugins: {plugin} asked to copy without a click in its sidebar or the right; refused");
                    self.plugins
                        .record(plugin, Right::Clipboard, None, Outcome::Refused);
                    Task::none()
                }
                // A sidebar call never carries what a pane shows (`plugin_publish` checks the
                // right and the rate).
                PanelAction::Publish { channel, data } => {
                    self.plugin_publish(plugin, &channel, data);
                    Task::none()
                }
                // API 5: only the plugin's own settings page shows it.
                PanelAction::SettingsFooter(footer) => {
                    self.plugin_settings_footer(plugin, footer);
                    Task::none()
                }
            });
        }
        Task::batch(tasks)
    }

    /// A pane to a host, the way of the host picker (`App::open_hosts_to` checks the host again
    /// and starts ssh or tsh with an argument vector), at `target`; `live`: protected as a live
    /// host whatever its name.
    fn plugin_panel_open_host(
        &mut self,
        plugin: &str,
        name: String,
        user: Option<String>,
        connect: hosts::Connect,
        target: ui::Target,
        live: bool,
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
        // Beside a terminal, never beside a plugin view (a tab of plugin views only: there).
        if target != ui::Target::Tab {
            self.plugin_view_to_terminal();
        }
        let before = self.focused().id;
        let place = match target {
            ui::Target::Pane => Some(iced::widget::pane_grid::Axis::Vertical),
            ui::Target::Split => Some(iced::widget::pane_grid::Axis::Horizontal),
            ui::Target::Tab => None,
        };
        let title = host.name.clone();
        let task = self.open_hosts_to(title, vec![host], None, place, live);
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
        // A plugin view has no input editor: the terminal focused last gets the line.
        let terminal = self.plugin_view_to_terminal();
        let pane = self.focused().id;
        if !terminal || self.focused().is_tunnel() {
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
        self.plugin_panel_message_at(Place::Sidebar, message)
    }

    /// A message of the instance at `place` (the plugin's answers go to all instances).
    pub(crate) fn plugin_panel_message_at(&mut self, place: Place, message: Msg) -> Task<Message> {
        match message {
            Msg::Answer {
                call,
                plugin,
                panel,
                load,
                result,
            } => return self.plugin_panel_answer(call, &plugin, &panel, load, &result),
            Msg::Layout(message) => return self.plugin_layout_message(place, message),
            Msg::Reload => return self.plugin_panel_event_at(place, Event::Open),
            Msg::Resize(message) => return self.plugin_sidebar_resize(message),
            Msg::Click(id) => {
                let known = self
                    .plugin_open(place)
                    .and_then(|open| open.tree.as_ref())
                    .is_some_and(|tree| tree.has_button(&id));
                if known {
                    return self.plugin_panel_event_at(place, Event::Click { id });
                }
            }
            Msg::Sort(table, column) => {
                let Some(open) = self.plugin_open_mut(place) else {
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
            Msg::Select(table, row) => return self.plugin_panel_select(place, table, row),
            Msg::RowAction(table, row, action) => {
                let offered = self
                    .plugin_open(place)
                    .and_then(|open| open.table(&table))
                    .and_then(|found| {
                        let row = found.row(&row)?;
                        Some(
                            found
                                .actions_of(row)
                                .iter()
                                .any(|a| a.id == action && !a.look.disabled),
                        )
                    })
                    .unwrap_or(false);
                if offered {
                    return self
                        .plugin_panel_event_at(place, Event::RowAction { table, row, action });
                }
            }
            Msg::Filter(table, text) => {
                let Some(open) = self.plugin_open_mut(place) else {
                    return Task::none();
                };
                // A late edit from the field of an older tree: this table has no field now.
                let (search, events) = table_in(&open.tree, &open.layout, &table)
                    .map_or((false, false), |found| (found.search, found.filter_events));
                let Some(state) = open.tables.get_mut(&table).filter(|_| search) else {
                    return Task::none();
                };
                state.filter = text.chars().take(ui::MAX_TEXT).collect();
                state.offset = 0.0;
                open.rearrange(&table);
                // The table itself to the top too: its rows are laid out from there now.
                let top = scroll_table(&open.scope, &table, 0.0);
                if events {
                    open.filter_edit += 1;
                    let edit = open.filter_edit;
                    return Task::batch([
                        top,
                        Task::perform(
                            updater::blocking(|| std::thread::sleep(DEBOUNCE)),
                            move |_| place.message(Msg::FilterDue(table.clone(), edit)),
                        ),
                    ]);
                }
                return top;
            }
            Msg::FilterDue(table, edit) => {
                let Some(open) = self.plugin_open(place) else {
                    return Task::none();
                };
                if open.filter_edit != edit {
                    return Task::none();
                }
                let Some(text) = open.tables.get(&table).map(|state| state.filter.clone()) else {
                    return Task::none();
                };
                return self.plugin_panel_event_at(place, Event::Filter { table, text });
            }
            Msg::Group(table, group) => {
                let Some(open) = self.plugin_open_mut(place) else {
                    return Task::none();
                };
                if let Some(state) = open.tables.get_mut(&table) {
                    if !state.collapsed.remove(&group) {
                        state.collapsed.insert(group);
                    }
                    open.rearrange(&table);
                }
            }
            Msg::Expand(table, row) => {
                let Some(open) = self.plugin_open_mut(place) else {
                    return Task::none();
                };
                let known = table_in(&open.tree, &open.layout, &table)
                    .is_some_and(|found| found.expandable && found.row(&row).is_some());
                if let Some(state) = open.tables.get_mut(&table).filter(|_| known) {
                    if !state.expanded.remove(&row) {
                        state.expanded.insert(row);
                    }
                }
            }
            Msg::FormDue(edit) => {
                let Some(open) = self.plugin_open_mut(place) else {
                    return Task::none();
                };
                if open
                    .form_typed
                    .as_ref()
                    .is_some_and(|(due, _)| *due == edit)
                {
                    if let Some((_, event)) = open.form_typed.take() {
                        return self.plugin_panel_event_at(place, event);
                    }
                }
            }
            Msg::Scrolled(table, offset, height) => {
                if let Some(state) = self
                    .plugin_open_mut(place)
                    .and_then(|open| open.tables.get_mut(&table))
                {
                    state.offset = offset as f32;
                    state.height = height as f32;
                }
            }
            Msg::Form(id, FormMessage(message)) => {
                let v4 = self.plugin_open(place).is_some_and(|open| {
                    self.plugins
                        .find(&open.plugin)
                        .is_some_and(|plugin| plugin.installed.manifest.api >= 4)
                });
                let Some(open) = self.plugin_open_mut(place) else {
                    return Task::none();
                };
                let (Some(form), Some(state)) = (
                    form_in(&open.tree, &open.layout, &id),
                    open.forms.get_mut(&id),
                ) else {
                    return Task::none();
                };
                let typed = matches!(message, FormMsg::Edit(..));
                let Some(event) = state.update(form, message) else {
                    return Task::none();
                };
                let event = Event::Form(event);
                // API 4: typing reaches the plugin after a pause, not with every key.
                let change = matches!(&event, Event::Form(value)
                    if value.get("event") == Some(&serde_json::Value::from("form_change")));
                // The typing waiting in another form goes out now: this event lacks its values.
                let form_of = |event: &Event| match event {
                    Event::Form(value) => value.get("form").cloned(),
                    _ => None,
                };
                let other = open
                    .form_typed
                    .take_if(|(_, waiting)| form_of(waiting) != form_of(&event))
                    .map(|(_, waiting)| waiting);
                let first =
                    other.map_or_else(Task::none, |other| self.plugin_panel_event_at(place, other));
                let Some(open) = self.plugin_open_mut(place) else {
                    return first;
                };
                if v4 && typed && change {
                    open.form_edit += 1;
                    let edit = open.form_edit;
                    open.form_typed = Some((edit, event));
                    return Task::batch([
                        first,
                        Task::perform(
                            updater::blocking(|| std::thread::sleep(DEBOUNCE)),
                            move |_| place.message(Msg::FormDue(edit)),
                        ),
                    ]);
                }
                // Anything else of the form says more than the typing before it.
                open.form_typed = None;
                return Task::batch([first, self.plugin_panel_event_at(place, event)]);
            }
        }
        Task::none()
    }

    /// Selects `row` of `table` and tells the plugin (unless it was selected already).
    fn plugin_panel_select(&mut self, place: Place, table: String, row: String) -> Task<Message> {
        let sidebar = self.plugin_sidebar_body_width(&self.w);
        let Some(open) = self.plugin_open_mut(place) else {
            return Task::none();
        };
        let Some(found) =
            table_in(&open.tree, &open.layout, &table).filter(|found| found.row(&row).is_some())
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
        // The instance's own width (a pane's as last drawn, else the sidebar's).
        let width = Some(open.width.get())
            .filter(|width| *width > 0.0 && place != Place::Sidebar)
            .unwrap_or(sidebar);
        let scroll = scroll_to_selected(&open.scope, found, state, width);
        Task::batch([
            scroll,
            self.plugin_panel_event_at(place, Event::Select { table, row }),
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
        self.plugin_panel_key_at(Place::Sidebar, key, modifiers)
    }

    /// [`App::plugin_panel_key`] for the instance at `place` (the sidebar or a pane).
    pub(crate) fn plugin_panel_key_at(
        &mut self,
        place: Place,
        key: &Key,
        modifiers: Modifiers,
    ) -> Option<Task<Message>> {
        if modifiers.control() || modifiers.alt() || modifiers.logo() {
            return None;
        }
        if matches!(key, Key::Named(Named::F5)) {
            return Some(self.plugin_panel_event_at(place, Event::Open));
        }
        let open = self.plugin_open(place)?;
        // API 5: Tab and Shift+Tab step through the text fields of the layout.
        if let (Key::Named(Named::Tab), Some(layout)) = (key, open.layout.as_ref()) {
            let ids = plugin_layout_view::input_ids(&open.scope, layout);
            let forward = !modifiers.shift();
            return Some(
                iced::advanced::widget::operate(crate::focus::focused_text_field()).then(
                    move |current| {
                        let at = current.and_then(|id| ids.iter().position(|known| *known == id));
                        let next = match (at, forward) {
                            (_, _) if ids.is_empty() => return Task::none(),
                            (None, true) => 0,
                            (None, false) => ids.len() - 1,
                            (Some(at), true) => (at + 1) % ids.len(),
                            (Some(at), false) => (at + ids.len() - 1) % ids.len(),
                        };
                        iced::widget::operation::focus(ids[next].clone())
                    },
                ),
            );
        }
        let table = open.tree.as_ref()?.tables().into_iter().next()?;
        let state = open.tables.get(&table.id)?;
        // Typing goes into the filter even when no row matches (any more).
        if let (Key::Character(typed), true) = (key, table.search) {
            let filter = format!("{}{typed}", state.filter);
            let id = table.id.clone();
            let scope = open.scope.clone();
            return Some(Task::batch([
                self.plugin_panel_message_at(place, Msg::Filter(id.clone(), filter)),
                iced::widget::operation::focus(filter_id(&scope, &id)),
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
        Some(self.plugin_panel_select(place, id, row))
    }

    /// What the sidebar shows for a plugin sidebar.
    pub(crate) fn plugin_panel_view<'a>(&'a self, win: &'a Win) -> Content<'a> {
        let Some(open) = win.plugin_panel.open.as_ref() else {
            return Content {
                title: tr("Plugin sidebar").to_owned(),
                buttons: Vec::new(),
                body: overlay::hint(tr("No plugin offers a sidebar.")),
                hint: tr("Esc terminal").to_owned(),
            };
        };
        let mut buttons = vec![sidebar::header_button(
            Glyph::Clock,
            tr("Read again"),
            panel_message(Msg::Reload),
        )];
        buttons.extend(crate::plugin_view_app::header_buttons(open));
        Content {
            title: self.plugin_panel_title(open),
            buttons,
            body: self.plugin_panel_body(
                open,
                self.plugin_sidebar_body_width(win),
                crate::plugin_sidebar_width::body_height(win.window_height),
            ),
            hint: if open.layout.is_some() {
                tr("Tab next field · F5 read again · Esc terminal")
            } else {
                tr("↑↓ choose · F5 read again · Esc terminal")
            }
            .to_owned(),
        }
    }

    /// The title of a plugin view: its own, and its plugin's unless they are the same.
    pub(crate) fn plugin_panel_title(&self, open: &Open) -> String {
        let lang = crate::i18n::language();
        self.plugins
            .find(&open.plugin)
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
            .unwrap_or_else(|| tr("Plugin sidebar").to_owned())
    }

    /// Why the instance `open` cannot be read now (English, for `tr`), unless a refused call
    /// says the same already.
    pub(crate) fn plugin_panel_unavailable(&self, open: &Open) -> Option<&'static str> {
        panel_unavailable(self.plugins.find(&open.plugin))
            .filter(|why| open.error.as_deref() != Some(tr(why)))
    }

    /// The body of instance `open` in `width` × `height` (the sidebar and panes draw the same;
    /// its messages are the sidebar's, a pane maps them to its own).
    pub(crate) fn plugin_panel_body<'a>(
        &'a self,
        open: &'a Open,
        width: f32,
        height: f32,
    ) -> Element<'a, Message> {
        panel_body(
            open,
            self.plugin_panel_unavailable(open),
            self.plugin_channels.calling(&open.plugin, &open.panel),
            width,
            height,
        )
    }
}

/// The least height a table directly in the sidebar keeps beside other parts (unscaled).
const TABLE_MIN_HEIGHT: f32 = 200.0;

/// The body of a sidebar tree of API 3 and 4 (and of a sidebar that has none yet): why it
/// cannot be read (`unavailable`, English for `tr`), the last error, and its elements laid out
/// in `width` × `height` logical pixels (the height may be an estimate).
///
/// Without a table the body scrolls as a whole. Tables scroll themselves and fill the height;
/// then every run of other parts between them scrolls on its own, at most a share of `height`
/// that leaves each table [`TABLE_MIN_HEIGHT`], and a table never draws outside its room. So
/// nothing is laid out past the body's bounds (it would draw over the key hint below it).
pub(crate) fn panel_body<'a>(
    open: &'a Open,
    unavailable: Option<&'static str>,
    loading: bool,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    // API 5: the layout tree takes the room left below the notes and lays itself out.
    if let Some(layout) = plugin_layout_body(open, width) {
        let mut parts = notes(open, unavailable, loading);
        parts.push(layout);
        return column(parts)
            .spacing(dim::space_s())
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    let tables = open.tree.as_ref().map_or(0, |tree| {
        tree.elements
            .iter()
            .filter(|element| matches!(element, ui::Element::Table(_)))
            .count()
    });
    if tables == 0 {
        let parts = notes(open, unavailable, loading).into_iter().chain(
            open.tree
                .iter()
                .flat_map(|tree| tree.elements.chunk_by(both_buttons))
                .map(|group| group_view(open, group, None, width)),
        );
        return scrollable(column(parts).spacing(dim::space_s()).width(Length::Fill))
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fill)
            .into();
    }
    filled_body(open, unavailable, loading, width, height, tables)
}

/// The hints above the elements: why the sidebar cannot be read, the last error, loading.
fn notes<'a>(
    open: &'a Open,
    unavailable: Option<&'static str>,
    loading: bool,
) -> Vec<Element<'a, Message>> {
    let t = theme::tokens();
    let mut parts: Vec<Element<'a, Message>> = Vec::new();
    if let Some(why) = unavailable {
        parts.push(overlay::hint_colored(tr(why), t.copper_text));
    }
    if let Some(error) = &open.error {
        parts.push(overlay::hint_colored(error.clone(), t.copper_text));
    }
    if open.tree.is_none() && open.layout.is_none() && loading {
        parts.push(overlay::hint(tr("Loading…")));
    }
    parts
}

/// The body of a tree with `tables` tables directly in it, `height` high (see [`panel_body`]).
fn filled_body<'a>(
    open: &'a Open,
    unavailable: Option<&'static str>,
    loading: bool,
    width: f32,
    height: f32,
    tables: usize,
) -> Element<'a, Message> {
    let Some(tree) = open.tree.as_ref() else {
        return Space::new().into();
    };
    let groups: Vec<&'a [ui::Element]> = tree.elements.chunk_by(both_buttons).collect();
    let is_table = |group: &[ui::Element]| matches!(group, [ui::Element::Table(_)]);
    // The runs of other parts (the notes count as one before the first element).
    let mut runs = usize::from(!notes(open, unavailable, loading).is_empty());
    let mut in_run = false;
    for group in &groups {
        if is_table(group) {
            in_run = false;
        } else if !in_run {
            runs += 1;
            in_run = true;
        }
    }
    let gaps = dim::space_s() * (tables + runs).saturating_sub(1) as f32;
    let room = (height - gaps).max(0.0);
    let table_min = dim::scaled(TABLE_MIN_HEIGHT).min(room / tables as f32);
    let budget = (room - table_min * tables as f32).max(0.0);
    let run_max = budget / runs.max(1) as f32;
    // What a table has at least: its share of what the runs leave.
    let table_room = (room - budget) / tables as f32;
    let mut parts: Vec<Element<'a, Message>> = Vec::new();
    let mut run: Vec<Element<'a, Message>> = notes(open, unavailable, loading);
    let flush = |run: &mut Vec<Element<'a, Message>>, parts: &mut Vec<Element<'a, Message>>| {
        if run.is_empty() {
            return;
        }
        let list = scrollable(column(std::mem::take(run)).spacing(dim::space_s()))
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style);
        parts.push(container(list).max_height(run_max).into());
    };
    for group in groups {
        match group {
            [ui::Element::Table(_)] => {
                flush(&mut run, &mut parts);
                parts.push(group_view(open, group, Some(table_room), width));
            }
            // A form scrolls itself too, as high as its fields up to a limit.
            [element @ ui::Element::Form { id, .. }] => run.push(
                container(
                    scrollable(element_view(open, element, None, width))
                        .id(form_scroll_id(&open.scope, id))
                        .direction(theme::scroll_vertical())
                        .style(theme::scrollbar_style),
                )
                .max_height(dim::scaled(FORM_MAX_HEIGHT))
                .into(),
            ),
            _ => run.push(group_view(open, group, None, width)),
        }
    }
    flush(&mut run, &mut parts);
    column(parts)
        .spacing(dim::space_s())
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Why a shown sidebar of `plugin` (`None`: removed meanwhile) cannot be read now, if it cannot
/// (the English text for `tr`).
pub(crate) fn panel_unavailable(plugin: Option<&Plugin>) -> Option<&'static str> {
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
fn scroll_to_selected(
    scope: &str,
    table: &ui::Table,
    state: &mut TableState,
    width: f32,
) -> Task<Message> {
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
    let height = row_height(table);
    // Unfolded rows above it are taller.
    let top = state.lines[..at]
        .iter()
        .map(|line| extent(table, state, line, height, width))
        .sum::<f32>();
    let view = state.view_height();
    let offset = if top < state.offset {
        top
    } else if top + height > state.offset + view {
        top + height - view
    } else {
        return Task::none();
    };
    state.offset = offset;
    scroll_table(scope, &table.id, offset)
}

/// Scrolls `table` so that `y` is at its top.
fn scroll_table(scope: &str, table: &str, y: f32) -> Task<Message> {
    iced::widget::operation::scroll_to(
        scroll_id(scope, table),
        iced::widget::operation::AbsoluteOffset {
            x: None,
            y: Some(y),
        },
    )
}

fn filter_id(scope: &str, table: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("plugin-panel-filter-{scope}{table}"))
}

fn form_scroll_id(scope: &str, form: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("plugin-panel-form-{scope}{form}"))
}

fn scroll_id(scope: &str, table: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("plugin-panel-table-{scope}{table}"))
}

/// The colour of the theme for `color` (text).
fn text_color(color: Color) -> iced::Color {
    color_text(color)
}

fn button_kind(style: ButtonStyle) -> ButtonKind {
    match style {
        ButtonStyle::Secondary => ButtonKind::Secondary,
        ButtonStyle::Primary => ButtonKind::Primary,
        ButtonStyle::Danger => ButtonKind::Copper,
    }
}

/// A button or row action: its style, or (API 4) its variant and colour; a dimmed one has no
/// click.
fn action_button<'a>(
    label: &'a str,
    style: ButtonStyle,
    look: ui::Look,
    message: Message,
) -> Element<'a, Message> {
    let press = (!look.disabled).then_some(message);
    let Some(color) = look.color else {
        let kind = match (look.variant, style) {
            (ui::Variant::Solid, _) => button_kind(style),
            (ui::Variant::Ghost, _) => ButtonKind::Ghost,
            (ui::Variant::Soft, ButtonStyle::Danger) => ButtonKind::SoftCopper,
            (ui::Variant::Soft, _) => ButtonKind::Soft,
        };
        return overlay::compact_action(label, kind, press);
    };
    let (soft, strong) = theme::pill_colors(color_pill(color));
    let variant = look.variant;
    let disabled = press.is_none();
    button(
        container(
            text(label)
                .size(dim::font_ui())
                .font(fonts::UI_SEMIBOLD)
                .wrapping(text::Wrapping::None),
        )
        .center_y(Length::Fill),
    )
    .padding([0.0, dim::space_l()])
    .height(Length::Fixed(dim::scaled(30.0)))
    .on_press_maybe(press)
    .style(move |_, status| {
        let t = theme::tokens();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (fill, label) = match variant {
            ui::Variant::Solid => (strong, t.window),
            ui::Variant::Soft => (soft, strong),
            ui::Variant::Ghost => (iced::Color::TRANSPARENT, strong),
        };
        let fill = if hovered && variant != ui::Variant::Solid {
            soft
        } else {
            fill
        };
        let alpha = if disabled { 0.45 } else { 1.0 };
        button::Style {
            background: Some(iced::Background::Color(iced::Color {
                a: fill.a * alpha,
                ..fill
            })),
            text_color: iced::Color {
                a: label.a * alpha,
                ..label
            },
            border: iced::Border {
                radius: dim::radius_button().into(),
                ..iced::Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn badge<'a>(label: impl text::IntoFragment<'a>, color: Color) -> Element<'a, Message> {
    overlay::chip(label, color_pill(color))
}

/// A badge or tile with an id (API 4): a click is a `click` event.
fn clickable<'a>(content: Element<'a, Message>, id: &Option<String>) -> Element<'a, Message> {
    match id {
        Some(id) => button(content)
            .padding(0)
            .on_press(panel_message(Msg::Click(id.clone())))
            .style(theme::button_style_with_radius(
                ButtonKind::Ghost,
                dim::radius_button(),
            ))
            .into(),
        None => content,
    }
}

/// Tiles side by side, wrapping: the value large in its colour, the label small below.
fn tiles<'a>(items: &'a [ui::Tile]) -> Element<'a, Message> {
    let t = theme::tokens();
    row(items.iter().map(|tile| {
        let (soft, _) = theme::pill_colors(color_pill(tile.color));
        let body = column![
            text(tile.value.as_str())
                .size(dim::font_heading())
                .font(fonts::UI_SEMIBOLD)
                .color(text_color(tile.color))
                .wrapping(text::Wrapping::None),
            text(tile.label.as_str())
                .size(dim::font_small())
                .color(t.text_tertiary)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(dim::space_xxs());
        let card = container(body)
            .padding([dim::space_s(), dim::space_m()])
            .style(move |_| container::Style {
                background: Some(iced::Background::Color(soft)),
                border: iced::Border {
                    radius: dim::radius_button().into(),
                    ..iced::Border::default()
                },
                ..container::Style::default()
            });
        clickable(card.into(), &tile.id)
    }))
    .spacing(dim::space_xs())
    .wrap()
    .into()
}

fn both_buttons(a: &ui::Element, b: &ui::Element) -> bool {
    matches!(a, ui::Element::Button(_)) && matches!(b, ui::Element::Button(_))
}

/// A run of elements from `chunk_by(both_buttons)`: one element, or buttons that follow each
/// other side by side (they wrap only when the room runs out). `top` and `width`: see
/// [`element_view`].
fn group_view<'a>(
    open: &'a Open,
    group: &'a [ui::Element],
    top: Option<f32>,
    width: f32,
) -> Element<'a, Message> {
    match group {
        [element] => element_view(open, element, top, width),
        buttons => row(buttons
            .iter()
            .map(|button| element_view(open, button, None, width)))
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

/// One element of the tree, `width` logical pixels wide at most. `top`: directly in the
/// sidebar, with the least height a table there has (it fills the height).
fn element_view<'a>(
    open: &'a Open,
    element: &'a ui::Element,
    top: Option<f32>,
    width: f32,
) -> Element<'a, Message> {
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
        ui::Element::Badges(items) => row(items
            .iter()
            .map(|item| clickable(badge(&item.text, item.color), &item.id)))
        .spacing(dim::space_xs())
        .wrap()
        .into(),
        ui::Element::Tiles(items) => tiles(items),
        ui::Element::Properties(items) => properties(items),
        ui::Element::Row(children) => row(children
            .iter()
            .map(|child| element_view(open, child, None, width)))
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
                    .map(|group| group_view(open, group, None, width)),
            );
            column(parts).spacing(dim::space_xs()).into()
        }
        ui::Element::Divider => overlay::divider(),
        ui::Element::Button(item) => action_button(
            item.label.as_str(),
            item.style,
            item.look,
            panel_message(Msg::Click(item.id.clone())),
        ),
        ui::Element::Table(table) => table_view(open, table, top, width),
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
/// selected row's details and actions; `top`: see [`element_view`].
fn table_view<'a>(
    open: &'a Open,
    table: &'a ui::Table,
    top: Option<f32>,
    width: f32,
) -> Element<'a, Message> {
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
            .id(filter_id(&open.scope, &table.id))
            .on_input(move |value| panel_message(Msg::Filter(id.clone(), value)))
            .size(dim::font_ui())
            .padding([dim::space_s(), dim::space_m()])
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()))
            .into(),
        );
    }
    let widths = column_widths(table, &state.widest, width);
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
    // Room for the colour mark of the rows (and their ▸), so the titles stand above their cells.
    let mut header =
        row(std::iter::once(Space::new().width(dim::scaled(MARK)).into()).chain(header))
            .spacing(dim::space_xs())
            .padding([0.0, dim::space_s()]);
    if table.expandable {
        header = header.push(Space::new().width(dim::scaled(UNFOLD)));
    }
    parts.push(header.into());
    let total = state.lines.len();
    if table.rows.is_empty() {
        parts.push(overlay::hint(
            table.empty.as_deref().unwrap_or(tr("Nothing to show.")),
        ));
    } else if total == 0 {
        parts.push(overlay::hint(tr("No row matches the filter.")));
    }
    let height = row_height(table);
    let (first, last, above, below) = window(table, state, height, width);
    let mut lines: Vec<Element<'a, Message>> = Vec::with_capacity(last - first + 2);
    lines.push(Space::new().height(Length::Fixed(above)).into());
    for line in &state.lines[first..last] {
        lines.push(line_view(table, state, line, height, &widths, width));
    }
    lines.push(Space::new().height(Length::Fixed(below)).into());
    let id = table.id.clone();
    let list = scrollable(column(lines))
        .id(scroll_id(&open.scope, &table.id))
        .direction(theme::scroll_vertical())
        .style(theme::scrollbar_style)
        .on_scroll(move |viewport| {
            let offset = viewport.absolute_offset().y.max(0.0) as u32;
            let height = viewport.bounds().height.max(0.0) as u32;
            panel_message(Msg::Scrolled(id.clone(), offset, height))
        });
    // Nested, a table is as high as its rows up to a limit, so a short one leaves no gap.
    parts.push(if top.is_some() {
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
    // Unfolding rows show their details in place.
    if let Some(row) = state
        .selected
        .as_deref()
        .and_then(|key| table.row(key))
        .filter(|_| !table.expandable)
    {
        if let Some(detail) = detail_view(table, row) {
            // Directly in the sidebar, the details leave most of the table's room to its rows.
            parts.push(match top {
                Some(room) => container(
                    scrollable(detail)
                        .direction(theme::scroll_vertical())
                        .style(theme::scrollbar_style),
                )
                .max_height((room * 0.4).max(dim::scaled(60.0)))
                .into(),
                None => detail,
            });
        }
    }
    let content = column(parts).spacing(dim::space_xs());
    if top.is_some() {
        // Its rows give way first; what still does not fit is cut, never drawn below it.
        container(content.height(Length::Fill))
            .height(Length::Fill)
            .clip(true)
            .into()
    } else {
        content.into()
    }
}

/// The width of the colour mark at the start of a row (unscaled pixels).
const MARK: f32 = 3.0;
/// The width of the ▸ at the end of a row that unfolds (unscaled pixels).
const UNFOLD: f32 = 20.0;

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
            let mut em = crate::titlebar::text_width(&cell.text, 1.0);
            // API 4: a second line (smaller) and bold text.
            if let Some(sub) = &cell.sub {
                em = em.max(crate::titlebar::text_width(sub, 1.0));
            }
            if cell.style.bold || cell.style.mono {
                em *= 1.1;
            }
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

/// The widths of the columns of `table` drawn `width` logical pixels wide (see [`widths_in`]).
fn column_widths(table: &ui::Table, widest: &[(f32, f32)], width: f32) -> Widths {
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
    // The room without the padding and mark of a row, the gaps beside the mark and between
    // the cells, and the room of the ▸ of rows that unfold.
    let unfold = if table.expandable {
        dim::scaled(UNFOLD) + dim::space_xs()
    } else {
        0.0
    };
    let room = width
        - 2.0 * dim::space_s()
        - dim::scaled(MARK)
        - dim::space_xs() * table.columns.len() as f32
        - unfold;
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

/// Whether `row` of `table` has something to unfold (API 4).
fn unfolds(table: &ui::Table, row: &ui::Row) -> bool {
    table.expandable && !(row.detail.is_empty() && table.actions_of(row).is_empty())
}

/// The most lines a value of an unfolded row wraps to (the rest is cut).
const VALUE_LINES: usize = 6;

/// The height of a line of small text.
fn small_line() -> f32 {
    (dim::font_small() * 1.3).ceil()
}

/// The room inside an unfolded row of a table drawn `width` wide.
fn unfolded_room(width: f32) -> f32 {
    (width - 2.0 * dim::space_l()).max(0.0)
}

/// The width of one field of the grid of an unfolded row of `table` in `room`.
fn field_width(table: &ui::Table, room: f32) -> f32 {
    let columns = usize::from(table.detail_columns.max(1));
    ((room - dim::space_s() * (columns - 1) as f32) / columns as f32).max(1.0)
}

/// The lines `value` wraps to in `room` (estimated a little wide, so it is never cut early;
/// at most [`VALUE_LINES`]).
fn value_lines(value: &str, room: f32) -> usize {
    let text = crate::present_view::shown(value);
    let wide = crate::titlebar::text_width(&text, dim::font_small()) * 1.15;
    ((wide / room.max(1.0)).ceil() as usize).clamp(1, VALUE_LINES)
}

/// The height of a line of the field grid: the labels, then the values (as many lines as the
/// longest one wraps to).
fn field_line_height(line: &[ui::Property], room: f32) -> f32 {
    let lines = line
        .iter()
        .map(|item| value_lines(&item.value, room))
        .max()
        .unwrap_or(1);
    small_line() * (1 + lines) as f32 + dim::space_xxs()
}

/// The width of an action button (as `overlay::compact_action` draws it).
fn action_width(label: &str) -> f32 {
    crate::titlebar::text_width(label, dim::font_ui()) * 1.08 + 2.0 * dim::space_l()
}

/// The lines the buttons `labels` take side by side in `room`, wrapping where it runs out.
fn button_lines<'a>(labels: impl IntoIterator<Item = &'a str>, room: f32) -> usize {
    let (mut lines, mut used) = (0, 0.0);
    for label in labels {
        let width = action_width(label);
        if lines == 0 || used + dim::space_xs() + width > room {
            lines += 1;
            used = width;
        } else {
            used += dim::space_xs() + width;
        }
    }
    lines
}

/// The height an unfolded row adds below its line in a table drawn `width` wide: its fields
/// in `detail_columns` columns (the label above the value, values wrapping) and its actions
/// (wrapping onto more lines when the room runs out).
fn unfolded_height(table: &ui::Table, row: &ui::Row, width: f32) -> f32 {
    let room = unfolded_room(width);
    let field = field_width(table, room);
    let columns = usize::from(table.detail_columns.max(1));
    let fields: f32 = row
        .detail
        .chunks(columns)
        .map(|line| field_line_height(line, field))
        .sum();
    let lines = row.detail.len().div_ceil(columns);
    let actions = table.actions_of(row);
    let action_lines = button_lines(actions.iter().map(|action| action.label.as_str()), room);
    let parts = lines + usize::from(action_lines > 0);
    let gaps = parts.saturating_sub(1) + 2;
    fields
        + action_lines as f32 * dim::scaled(30.0)
        + action_lines.saturating_sub(1) as f32 * dim::space_xs()
        + gaps as f32 * dim::space_s()
}

/// The height of `line` of `table`: an unfolded row is taller by its details, as
/// `line_view` draws it (a row kept unfolded that has nothing to unfold any more is not).
fn extent(table: &ui::Table, state: &TableState, line: &Line, height: f32, width: f32) -> f32 {
    match line {
        Line::Row(index) => {
            let row = &table.rows[*index];
            if state.expanded.contains(&row.key) && unfolds(table, row) {
                height + unfolded_height(table, row, width)
            } else {
                height
            }
        }
        Line::Group { .. } => height,
    }
}

/// The lines of `table` to lay out (`first..last`) and the room above and below them: those in
/// view and [`OVERSCAN`] more on each side. Unfolded rows are taller than `height`.
fn window(
    table: &ui::Table,
    state: &TableState,
    height: f32,
    width: f32,
) -> (usize, usize, f32, f32) {
    let total = state.lines.len();
    if state.expanded.is_empty() {
        let (first, last) = visible_range(state, total, height);
        return (
            first,
            last,
            first as f32 * height,
            (total - last) as f32 * height,
        );
    }
    let extent = |line: &Line| extent(table, state, line, height, width);
    let room = OVERSCAN as f32 * height;
    let (top, bottom) = (
        state.offset - room,
        state.offset + state.view_height() + room,
    );
    let (mut first, mut last) = (None, total);
    let (mut y, mut above, mut shown) = (0.0, 0.0, 0.0);
    for (index, line) in state.lines.iter().enumerate() {
        let next = y + extent(line);
        if first.is_none() && next > top {
            first = Some(index);
            above = y;
        }
        if first.is_some() && last == total && y >= bottom {
            last = index;
            shown = y;
        }
        y = next;
    }
    let first = first.unwrap_or(total);
    if first == total {
        above = y;
    }
    if last == total {
        shown = y;
    }
    (first, last.max(first), above, (y - shown).max(0.0))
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
    width: f32,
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
                    cell_view(cell, room)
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
            let unfolds = unfolds(table, item);
            let expanded = unfolds && state.expanded.contains(&item.key);
            let mut line = row![mark, cells]
                .spacing(dim::space_xs())
                .align_y(iced::Alignment::Center);
            if unfolds {
                line = line.push(
                    button(
                        text(if expanded { "▾" } else { "▸" })
                            .size(dim::font_small())
                            .color(t.text_tertiary),
                    )
                    .padding([0.0, dim::space_xs()])
                    .width(dim::scaled(UNFOLD))
                    .on_press(panel_message(Msg::Expand(
                        table.id.clone(),
                        item.key.clone(),
                    )))
                    .style(theme::button_style_with_radius(
                        ButtonKind::Ghost,
                        dim::radius_small(),
                    )),
                );
            } else if table.expandable {
                // The same room as the ▸ of other rows, so the columns stay below their titles.
                line = line.push(Space::new().width(dim::scaled(UNFOLD)));
            }
            let body = button(line)
                .on_press(choose.clone())
                .width(Length::Fill)
                .height(Length::Fixed(height))
                .padding([0.0, dim::space_s()])
                .style(overlay::row_style(selected, dim::radius_button()));
            // A right click selects the row too: its actions are below the table.
            let body = mouse_area(body).on_right_press(choose);
            if !expanded {
                return body.into();
            }
            column![body, unfolded_view(table, item, width)].into()
        }
    }
}

/// A cell's text in its colour and style (API 4: bold, dimmed, monospace, a second line).
fn cell_view<'a>(cell: &ui::Cell, room: f32) -> Element<'a, Message> {
    let t = theme::tokens();
    let mut first = text(fit_shown(&cell.text, room))
        .size(dim::font_small())
        .color(if cell.style.dim {
            t.text_tertiary
        } else {
            text_color(cell.color)
        })
        .wrapping(text::Wrapping::None);
    if cell.style.mono {
        first = first.font(fonts::TERMINAL_FONT);
    } else if cell.style.bold {
        first = first.font(fonts::UI_SEMIBOLD);
    }
    match &cell.sub {
        None => first.into(),
        Some(sub) => column![
            first,
            text(fit_shown(sub, room))
                .size(dim::font_caption())
                .color(t.text_tertiary)
                .wrapping(text::Wrapping::None),
        ]
        .into(),
    }
}

/// An unfolded row (API 4) of a table drawn `width` wide: its fields in a grid of
/// `detail_columns` columns (the label small and dim above the value, values wrapping) and its
/// actions (wrapping), exactly as high as `unfolded_height` says (the table lays out its lines
/// by that height).
fn unfolded_view<'a>(table: &'a ui::Table, row: &'a ui::Row, width: f32) -> Element<'a, Message> {
    let t = theme::tokens();
    let columns = usize::from(table.detail_columns.max(1));
    let room = unfolded_room(width);
    let field = field_width(table, room);
    let mut parts: Vec<Element<'a, Message>> = row
        .detail
        .chunks(columns)
        .map(|line| {
            let height = field_line_height(line, field);
            let mut cells: Vec<Element<'a, Message>> = line
                .iter()
                .map(|item| {
                    let value = container(
                        text(item.value.as_str())
                            .size(dim::font_small())
                            .color(text_color(item.color))
                            .wrapping(text::Wrapping::WordOrGlyph),
                    )
                    .max_height(small_line() * value_lines(&item.value, field) as f32)
                    .clip(true);
                    column![
                        text(item.label.as_str())
                            .size(dim::font_small())
                            .color(t.text_tertiary)
                            .wrapping(text::Wrapping::None),
                        value,
                    ]
                    .spacing(dim::space_xxs())
                    .width(Length::FillPortion(1))
                    .clip(true)
                    .into()
                })
                .collect();
            cells.resize_with(columns, || {
                Space::new().width(Length::FillPortion(1)).into()
            });
            iced::widget::Row::with_children(cells)
                .spacing(dim::space_s())
                .height(Length::Fixed(height))
                .into()
        })
        .collect();
    let actions = table.actions_of(row);
    if !actions.is_empty() {
        parts.push(action_row(table, row, actions));
    }
    container(column(parts).spacing(dim::space_s()))
        .padding([dim::space_s(), dim::space_l()])
        .width(Length::Fill)
        .height(Length::Fixed(unfolded_height(table, row, width)))
        .clip(true)
        .into()
}

/// The actions of `row` side by side, wrapping onto more lines when the room runs out.
fn action_row<'a>(
    table: &'a ui::Table,
    row: &'a ui::Row,
    actions: Vec<&'a ui::RowAction>,
) -> Element<'a, Message> {
    iced::widget::Row::with_children(actions.into_iter().map(|action| {
        action_button(
            action.label.as_str(),
            action.style,
            action.look,
            panel_message(Msg::RowAction(
                table.id.clone(),
                row.key.clone(),
                action.id.clone(),
            )),
        )
    }))
    .spacing(dim::space_xs())
    .wrap()
    .into()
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
        parts.push(action_row(table, row, actions));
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
