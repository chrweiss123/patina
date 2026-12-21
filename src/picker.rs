// SPDX-License-Identifier: GPL-3.0-or-later
//! The host quick picker (Ctrl+Shift+H): a modal search over the hosts of all
//! enabled sources, with multi-selection and an optional user.
//!
//! This module holds the picker's state, its pure rules (filtering, highlight,
//! selection, group name, the typed host) and its view. `main.rs` opens it,
//! loads the hosts on a background thread and starts the chosen hosts through
//! `App::open_hosts`, which validates every host again and runs ssh/tsh
//! directly, without a shell.
//!
//! It also holds the rule that turns the foreground process of a pane into a
//! history entry (`seen_connection`, `connection_to_record`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, center, column, container, mouse_area, opaque, responsive, row, scrollable, text, text_input};
use iced::{Background, Border, Color, Element, Length, Size};

use crate::colors::{self, to_iced};
use crate::hosts::{self, Connect, Host, SourceId};
use crate::i18n::{fill, tr};

/// Most rows shown at once (the best matches); keeps typing fast with many hosts.
pub const MAX_ROWS: usize = 200;
/// Height of one row in the list.
pub const ROW_HEIGHT: f32 = 30.0;
/// Rows moved by PageUp / PageDown.
const PAGE_ROWS: isize = 10;
/// Two clicks on the same row within this time open it.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Source id of the row offered for a typed host name.
pub const SOURCE_TYPED: &str = "typed";

const PANEL_WIDTH: f32 = 620.0;
const PANEL_HEIGHT: f32 = 480.0;
const PANEL_MARGIN: f32 = 24.0;

/// Messages of the picker's widgets.
#[derive(Clone, Debug)]
pub enum Msg {
    /// Text of the search field changed.
    Query(String),
    /// Text of the user field changed.
    User(String),
    /// Result of the background load: load id, then hosts and per-source
    /// errors (or the error of the load itself).
    Loaded(u64, Result<(Vec<Host>, Vec<String>), String>),
    /// Click on a row (index into the shown rows).
    Click(usize),
    /// The list was scrolled: offset and visible height.
    Scrolled { offset: f32, height: f32 },
    /// The "Connect" button.
    Connect,
    /// "Cancel" or a click beside the panel.
    Close,
}

/// What a key does in the picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCommand {
    /// Move the highlight by this many rows.
    Move(isize),
    /// Toggle the highlighted row's selection, then move by this many rows.
    Toggle(isize),
    Open,
    Close,
}

/// The picker's keys: Up/Down (PageUp/PageDown) move, Tab (Shift+Tab) toggles the
/// selection and moves down (up), Enter opens, Escape closes. Everything else
/// belongs to the input fields.
pub fn key_command(key: &Key, modifiers: Modifiers) -> Option<KeyCommand> {
    if modifiers.control() || modifiers.alt() {
        return None;
    }
    let Key::Named(named) = key else {
        return None;
    };
    Some(match named {
        Named::ArrowUp => KeyCommand::Move(-1),
        Named::ArrowDown => KeyCommand::Move(1),
        Named::PageUp => KeyCommand::Move(-PAGE_ROWS),
        Named::PageDown => KeyCommand::Move(PAGE_ROWS),
        Named::Tab if modifiers.shift() => KeyCommand::Toggle(-1),
        Named::Tab => KeyCommand::Toggle(1),
        Named::Enter => KeyCommand::Open,
        Named::Escape => KeyCommand::Close,
        _ => return None,
    })
}

/// Hosts to open, as `App::open_hosts` takes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    /// Group name (ignored for a single host).
    pub name: String,
    pub hosts: Vec<Host>,
    /// User override; `None` leaves it to the host or ssh.
    pub user: Option<String>,
}

/// The open picker.
#[derive(Debug)]
pub struct Picker {
    /// Identifiers of the input fields and the list (focus, scrolling).
    pub search_id: iced::widget::Id,
    pub user_id: iced::widget::Id,
    pub list_id: iced::widget::Id,
    /// Id of the load this picker waits for; older results are ignored.
    pub load_id: u64,
    pub query: String,
    pub user: String,
    /// All hosts of all sources; `None` while they are loading.
    hosts: Option<Vec<Host>>,
    /// One line per source that could not be loaded.
    pub errors: Vec<String>,
    /// The shown rows: the typed host (if any), then the best matches.
    rows: Vec<Host>,
    /// Whether `rows[0]` is the typed host.
    typed_row: bool,
    /// Index of the highlighted row.
    pub highlight: usize,
    /// Selected hosts, in the order they were selected.
    selected: Vec<Host>,
    last_click: Option<(usize, Instant)>,
    /// Scroll offset and visible height of the list.
    viewport: (f32, f32),
}

/// Ids for the background loads.
static NEXT_LOAD: AtomicU64 = AtomicU64::new(1);

impl Picker {
    pub fn new() -> Self {
        let mut picker = Self {
            search_id: iced::widget::Id::unique(),
            user_id: iced::widget::Id::unique(),
            list_id: iced::widget::Id::unique(),
            load_id: NEXT_LOAD.fetch_add(1, Ordering::Relaxed),
            query: String::new(),
            user: String::new(),
            hosts: None,
            errors: Vec::new(),
            rows: Vec::new(),
            typed_row: false,
            highlight: 0,
            selected: Vec::new(),
            last_click: None,
            viewport: (0.0, 10.0 * ROW_HEIGHT),
        };
        picker.refilter();
        picker
    }

    pub fn loading(&self) -> bool {
        self.hosts.is_none()
    }

    /// The shown rows.
    pub fn rows(&self) -> &[Host] {
        &self.rows
    }

    /// Whether the first row is the typed host.
    pub fn has_typed_row(&self) -> bool {
        self.typed_row
    }

    pub fn selected(&self) -> &[Host] {
        &self.selected
    }

    pub fn is_selected(&self, host: &Host) -> bool {
        self.selected.contains(host)
    }

    /// Takes the result of the background load (only the one this picker waits for).
    pub fn loaded(&mut self, load_id: u64, result: Result<(Vec<Host>, Vec<String>), String>) {
        if load_id != self.load_id {
            return;
        }
        match result {
            Ok((hosts, errors)) => {
                self.hosts = Some(hosts);
                self.errors = errors;
            }
            Err(error) => {
                self.hosts = Some(Vec::new());
                self.errors = vec![error];
            }
        }
        let highlighted = self.rows.get(self.highlight).cloned();
        self.refilter();
        // Keep the highlight on the same host if it is still there.
        self.highlight = highlighted.and_then(|host| self.rows.iter().position(|row| *row == host)).unwrap_or(0);
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.refilter();
        self.highlight = 0;
    }

    fn refilter(&mut self) {
        let all: &[Host] = self.hosts.as_deref().unwrap_or(&[]);
        let typed = typed_host(&self.query, all);
        self.typed_row = typed.is_some();
        let matches = hosts::search(&self.query, all);
        self.rows = typed.into_iter().chain(matches.into_iter().cloned()).take(MAX_ROWS).collect();
        self.highlight = self.highlight.min(self.rows.len().saturating_sub(1));
    }

    /// Moves the highlight, staying within the rows.
    pub fn move_highlight(&mut self, delta: isize) {
        let last = self.rows.len().saturating_sub(1);
        self.highlight = self.highlight.saturating_add_signed(delta).min(last);
    }

    /// Selects a row or removes it from the selection.
    pub fn toggle(&mut self, index: usize) {
        let Some(host) = self.rows.get(index) else {
            return;
        };
        match self.selected.iter().position(|known| known == host) {
            Some(position) => {
                self.selected.remove(position);
            }
            None => self.selected.push(host.clone()),
        }
    }

    /// A click on a row: highlights it and toggles its selection. Returns `true`
    /// for the second click of a double click, which opens the row.
    pub fn click(&mut self, index: usize, now: Instant) -> bool {
        let double = self
            .last_click
            .is_some_and(|(last, at)| last == index && now.saturating_duration_since(at) <= DOUBLE_CLICK);
        self.highlight = index.min(self.rows.len().saturating_sub(1));
        if double {
            self.last_click = None;
            // The first click selected (or unselected) it; undo that.
            self.toggle(index);
            return true;
        }
        self.last_click = Some((index, now));
        self.toggle(index);
        false
    }

    /// The trimmed user field; `None` when empty.
    pub fn user_override(&self) -> Option<&str> {
        Some(self.user.trim()).filter(|user| !user.is_empty())
    }

    /// The user field is empty or a valid user name.
    pub fn user_ok(&self) -> bool {
        self.user_override().is_none_or(hosts::validate_user)
    }

    /// What Enter opens: the selection, or the highlighted row without one.
    /// `None` without a host or with an invalid user.
    pub fn open_request(&self) -> Option<Open> {
        if !self.user_ok() {
            return None;
        }
        let hosts = if self.selected.is_empty() {
            vec![self.rows.get(self.highlight)?.clone()]
        } else {
            self.selected.clone()
        };
        Some(Open { name: group_name(&hosts), hosts, user: self.user_override().map(str::to_owned) })
    }

    /// What a double click on row `index` opens: that host alone.
    pub fn open_row(&self, index: usize) -> Option<Open> {
        let host = self.rows.get(index)?.clone();
        if !self.user_ok() {
            return None;
        }
        Some(Open { name: group_name(std::slice::from_ref(&host)), hosts: vec![host], user: self.user_override().map(str::to_owned) })
    }

    /// Scroll offset and visible height of the list, as last known.
    pub fn viewport(&self) -> (f32, f32) {
        self.viewport
    }

    pub fn scrolled(&mut self, offset: f32, height: f32) {
        self.viewport = (offset, height);
    }

    /// The scroll offset that brings the highlighted row into view, if it is not.
    pub fn scroll_target(&self) -> Option<f32> {
        let (offset, height) = self.viewport;
        let top = self.highlight as f32 * ROW_HEIGHT;
        if top < offset {
            Some(top)
        } else if top + ROW_HEIGHT > offset + height {
            Some((top + ROW_HEIGHT - height).max(0.0))
        } else {
            None
        }
    }
}

/// Name of a group of hosts: the list name when all come from the same host
/// list, otherwise "Hosts (N)".
pub fn group_name(hosts: &[Host]) -> String {
    if let Some(SourceId::List(name)) = hosts.first().map(|host| &host.source) {
        if hosts.iter().all(|host| matches!(&host.source, SourceId::List(other) if other == name)) {
            return name.clone();
        }
    }
    fill(tr("Hosts ({count})"), &[("count", &hosts.len().to_string())])
}

/// The row offered for what was typed: `host` or `user@host` with a valid
/// host (and user) name that no source knows (with that user). `None` otherwise.
pub fn typed_host(query: &str, known: &[Host]) -> Option<Host> {
    let query = query.trim();
    let (user, name) = match query.rsplit_once('@') {
        Some((user, name)) => (Some(user), name),
        None => (None, query),
    };
    if !hosts::validate_host(name) || user.is_some_and(|user| !hosts::validate_user(user)) {
        return None;
    }
    let exists = known.iter().any(|host| host.name.eq_ignore_ascii_case(name) && (user.is_none() || host.user.as_deref() == user));
    if exists {
        return None;
    }
    Some(Host {
        name: name.to_owned(),
        user: user.map(str::to_owned),
        source: SourceId::Other { id: SOURCE_TYPED.to_owned(), label: tr("typed").to_owned() },
        connect: Connect::Ssh,
    })
}

/// Loads the hosts of the enabled built-in sources. Blocks (files, `tsh` with
/// a timeout): only ever called on a background thread.
pub fn load(ssh_config: bool, lists: bool, history: bool, teleport: bool) -> (Vec<Host>, Vec<String>) {
    let registry = hosts::Registry::with_builtin(|id| match id {
        hosts::SOURCE_SSH => ssh_config,
        hosts::SOURCE_LISTS => lists,
        hosts::SOURCE_HISTORY => history,
        hosts::SOURCE_TELEPORT => teleport,
        _ => false,
    });
    let loaded = registry.load();
    (loaded.hosts, loaded.errors.iter().map(hosts::SourceError::notice).collect())
}

/// An ssh or `tsh ssh` connection running in a pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub host: String,
    pub user: Option<String>,
    pub connect: Connect,
}

/// The connection a pane's foreground command line stands for, if any.
pub fn seen_connection(argv: &[String]) -> Option<Seen> {
    let (host, user) = hosts::ssh_destination(argv)?;
    let program = std::path::Path::new(argv.first()?).file_name()?.to_str()?;
    let connect = if program == "tsh" { Connect::Tsh } else { Connect::Ssh };
    Some(Seen { host, user, connect })
}

/// Records each connection of a pane once: `last` is what was seen in the pane
/// before, `current` what runs now. Returns the connection to add to the
/// history (a new one) and remembers it; when the connection ends, the next one
/// counts as new again, even to the same host.
pub fn connection_to_record(last: &mut Option<Seen>, current: Option<Seen>) -> Option<Seen> {
    if *last == current {
        return None;
    }
    *last = current.clone();
    current
}

fn panel_size(window: Size) -> Size {
    Size::new(
        PANEL_WIDTH.min((window.width - 2.0 * PANEL_MARGIN).max(0.0)),
        PANEL_HEIGHT.min((window.height - 2.0 * PANEL_MARGIN).max(0.0)),
    )
}

fn field_style(_theme: &iced::Theme, status: text_input::Status) -> text_input::Style {
    let palette = colors::palette();
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: Background::Color(to_iced(palette.background)),
        border: Border {
            color: to_iced(if focused { palette.accent } else { palette.border_inactive }),
            width: 1.0,
            radius: 3.0.into(),
        },
        icon: to_iced(palette.text_muted),
        placeholder: to_iced(palette.text_muted),
        value: to_iced(palette.foreground),
        selection: to_iced(palette.selection),
    }
}

fn action_button<'a>(label: &'static str, message: Option<Msg>, primary: bool) -> Element<'a, Msg> {
    button(text(tr(label)).size(14))
        .padding([4, 14])
        .on_press_maybe(message)
        .style(move |_theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let disabled = matches!(status, button::Status::Disabled);
            let palette = colors::palette();
            let background = match (primary, hovered) {
                (true, _) if disabled => palette.surface_hover,
                (true, _) => palette.accent,
                (false, false) => palette.surface,
                (false, true) => palette.surface_hover,
            };
            let text_color = match (primary, disabled) {
                (_, true) => palette.text_disabled,
                (true, false) => palette.background,
                (false, false) => palette.foreground,
            };
            let border = if hovered { palette.foreground } else { palette.border_inactive };
            button::Style {
                background: Some(Background::Color(to_iced(background))),
                text_color: to_iced(text_color),
                border: Border { color: to_iced(border), width: 1.0, radius: 3.0.into() },
                ..button::Style::default()
            }
        })
        .into()
}

/// The small source tag at the end of a row.
fn tag<'a>(label: String) -> Element<'a, Msg> {
    container(text(label).size(11).color(to_iced(colors::palette().text_muted)))
        .padding([1, 6])
        .style(|_theme| container::Style {
            border: Border { color: to_iced(colors::palette().border_inactive), width: 1.0, radius: 3.0.into() },
            ..container::Style::default()
        })
        .into()
}

/// The selection mark at the start of a row: a small box, filled when selected.
fn mark<'a>(selected: bool) -> Element<'a, Msg> {
    container(iced::widget::Space::new())
        .width(Length::Fixed(12.0))
        .height(Length::Fixed(12.0))
        .style(move |_theme| {
            let palette = colors::palette();
            container::Style {
                background: selected.then_some(Background::Color(to_iced(palette.accent))),
                border: Border {
                    color: to_iced(if selected { palette.accent } else { palette.border_inactive }),
                    width: 1.0,
                    radius: 2.0.into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

impl Picker {
    fn row_view(&self, index: usize, host: &Host) -> Element<'_, Msg> {
        let highlighted = index == self.highlight;
        let selected = self.is_selected(host);
        let typed = self.has_typed_row() && index == 0;
        let palette = colors::palette();
        let name = if typed { fill(tr("Connect to {host}"), &[("host", &host.target())]) } else { host.name.clone() };
        let mut line = row![mark(selected), text(name).size(14)].spacing(10).align_y(iced::Alignment::Center);
        if let (Some(user), false) = (&host.user, typed) {
            line = line.push(text(user.clone()).size(13).color(to_iced(palette.text_muted)));
        }
        let source = match &host.source {
            SourceId::SshConfig => "ssh".to_owned(),
            other => other.label(),
        };
        line = line.push(iced::widget::space::horizontal()).push(tag(source));
        button(line)
            .width(Length::Fill)
            .height(Length::Fixed(ROW_HEIGHT))
            .padding([4, 10])
            .on_press(Msg::Click(index))
            .style(move |_theme, status| {
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                let palette = colors::palette();
                let background = if highlighted {
                    Some(Background::Color(to_iced(palette.tab_active)))
                } else {
                    hovered.then_some(Background::Color(to_iced(palette.surface_hover)))
                };
                button::Style {
                    background,
                    text_color: to_iced(palette.foreground),
                    border: Border {
                        color: if highlighted { to_iced(palette.accent) } else { Color::TRANSPARENT },
                        width: if highlighted { 1.0 } else { 0.0 },
                        radius: 3.0.into(),
                    },
                    ..button::Style::default()
                }
            })
            .into()
    }

    fn panel(&self, size: Size) -> Element<'_, Msg> {
        let palette = colors::palette();
        let muted = to_iced(palette.text_muted);
        let search = text_input(tr("Search hosts"), &self.query)
            .id(self.search_id.clone())
            .on_input(Msg::Query)
            .size(14)
            .padding([5, 8])
            .width(Length::Fill)
            .style(field_style);
        let user = text_input(tr("User (optional)"), &self.user)
            .id(self.user_id.clone())
            .on_input(Msg::User)
            .size(14)
            .padding([5, 8])
            .width(Length::Fixed(170.0))
            .style(field_style);
        let title = text(tr("Connect to host")).size(18);
        let mut content = column![title, row![search, user].spacing(8)].spacing(10);

        let mut status: Vec<Element<'_, Msg>> = Vec::new();
        if self.loading() {
            status.push(text(tr("Loading hosts…")).size(12).color(muted).into());
        }
        for error in &self.errors {
            status.push(text(error.clone()).size(12).color(muted).into());
        }
        if !self.user_ok() {
            status.push(text(tr("Invalid user name")).size(12).color(to_iced(palette.danger)).into());
        }
        if !status.is_empty() {
            content = content.push(column(status).spacing(2));
        }

        let list: Element<'_, Msg> = if self.rows().is_empty() && !self.loading() {
            container(text(tr("No matching hosts")).size(14).color(muted)).padding(10).height(Length::Fill).into()
        } else {
            let rows = column(self.rows().iter().enumerate().map(|(index, host)| self.row_view(index, host))).spacing(0);
            scrollable(container(rows).padding(iced::Padding { right: 12.0, ..iced::Padding::ZERO }).width(Length::Fill))
                .id(self.list_id.clone())
                .on_scroll(|viewport| Msg::Scrolled { offset: viewport.absolute_offset().y, height: viewport.bounds().height })
                .height(Length::Fill)
                .into()
        };
        content = content.push(list);

        let hint = text(tr("↑↓ move · Tab select · Enter connect · Esc close")).size(12).color(muted);
        let count: Element<'_, Msg> = if self.selected().is_empty() {
            iced::widget::Space::new().into()
        } else {
            text(fill(tr("{count} selected"), &[("count", &self.selected().len().to_string())])).size(13).into()
        };
        let can_open = self.open_request().is_some();
        let footer = row![
            hint,
            iced::widget::space::horizontal(),
            count,
            action_button("Cancel", Some(Msg::Close), false),
            action_button("Connect", can_open.then_some(Msg::Connect), true)
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center);
        content = content.push(footer);

        container(content.padding(16))
            .width(Length::Fixed(size.width))
            .height(Length::Fixed(size.height))
            .style(move |_theme| container::Style {
                background: Some(Background::Color(to_iced(palette.surface))),
                text_color: Some(to_iced(palette.foreground)),
                border: Border { color: to_iced(palette.accent), width: 1.0, radius: 6.0.into() },
                ..container::Style::default()
            })
            .into()
    }

    /// The modal picker over the whole window.
    pub fn view(&self) -> Element<'_, Msg> {
        responsive(move |window| {
            let panel = opaque(self.panel(panel_size(window)));
            let backdrop = container(center(panel)).width(Length::Fill).height(Length::Fill).style(|_theme| container::Style {
                background: Some(Background::Color(Color { a: 0.45, ..Color::BLACK })),
                ..container::Style::default()
            });
            // A click beside the panel closes it; `opaque` keeps everything below inert.
            opaque(mouse_area(backdrop).on_press(Msg::Close))
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str, user: Option<&str>, source: SourceId) -> Host {
        Host { name: name.to_owned(), user: user.map(str::to_owned), source, connect: Connect::Ssh }
    }

    fn list(name: &str) -> SourceId {
        SourceId::List(name.to_owned())
    }

    fn loaded_picker(hosts: Vec<Host>) -> Picker {
        let mut picker = Picker::new();
        let id = picker.load_id;
        picker.loaded(id, Ok((hosts, Vec::new())));
        picker
    }

    fn sample() -> Vec<Host> {
        vec![
            host("web01", None, SourceId::History),
            host("dns-live-01", Some("root"), list("DNS live")),
            host("dns-live-02", None, list("DNS live")),
            host("dns-test-01", None, SourceId::SshConfig),
            host("mail", Some("admin"), SourceId::Teleport),
        ]
    }

    fn names(picker: &Picker) -> Vec<&str> {
        picker.rows().iter().map(|h| h.name.as_str()).collect()
    }

    #[test]
    fn loading_then_filtering() {
        let mut picker = Picker::new();
        assert!(picker.loading());
        assert!(picker.rows().is_empty());
        // A result for another (older) load is ignored.
        picker.loaded(picker.load_id + 1000, Ok((sample(), Vec::new())));
        assert!(picker.loading());
        let id = picker.load_id;
        picker.loaded(id, Ok((sample(), vec!["Teleport: not logged in".into()])));
        assert!(!picker.loading());
        assert_eq!(picker.errors, ["Teleport: not logged in"]);
        assert_eq!(names(&picker), ["web01", "dns-live-01", "dns-live-02", "dns-test-01", "mail"]);
        // "dns" is itself a valid host name no source knows: offered first.
        picker.set_query("dns".into());
        assert_eq!(names(&picker), ["dns", "dns-live-01", "dns-live-02", "dns-test-01"]);
        assert!(picker.has_typed_row());
        picker.set_query("live 02".into());
        assert!(!picker.has_typed_row());
        assert_eq!(names(&picker), ["dns-live-02"]);
        // A failed load is an error line, not a crash.
        let mut failed = Picker::new();
        let id = failed.load_id;
        failed.loaded(id, Err("aborted".into()));
        assert!(!failed.loading() && failed.rows().is_empty());
        assert_eq!(failed.errors, ["aborted"]);
    }

    #[test]
    fn rows_are_capped() {
        let many: Vec<Host> = (0..500).map(|i| host(&format!("h{i}"), None, SourceId::History)).collect();
        let picker = loaded_picker(many);
        assert_eq!(picker.rows().len(), MAX_ROWS);
    }

    #[test]
    fn highlight_moves_within_the_rows() {
        let mut picker = loaded_picker(sample());
        assert_eq!(picker.highlight, 0);
        picker.move_highlight(-1);
        assert_eq!(picker.highlight, 0);
        picker.move_highlight(2);
        assert_eq!(picker.highlight, 2);
        picker.move_highlight(100);
        assert_eq!(picker.highlight, 4);
        // A new query starts at the top again.
        picker.set_query("d".into());
        assert_eq!(picker.highlight, 0);
        picker.set_query("nothing-matches-this-x".into());
        assert_eq!(picker.highlight, 0);
        picker.move_highlight(1);
        assert_eq!(picker.highlight, 0);
    }

    #[test]
    fn selection_toggles_and_decides_what_opens() {
        let mut picker = loaded_picker(sample());
        // Without a selection Enter opens the highlighted host.
        picker.move_highlight(3);
        let open = picker.open_request().unwrap();
        assert_eq!(open.hosts.len(), 1);
        assert_eq!(open.hosts[0].name, "dns-test-01");
        assert_eq!(open.user, None);

        picker.toggle(1);
        picker.toggle(2);
        picker.toggle(0);
        picker.toggle(0);
        assert_eq!(picker.selected().len(), 2);
        // The selection survives a new query, also for hosts no longer shown.
        picker.set_query("mail".into());
        picker.toggle(0);
        let open = picker.open_request().unwrap();
        let chosen: Vec<&str> = open.hosts.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(chosen, ["dns-live-01", "dns-live-02", "mail"]);
        assert_eq!(open.name, "Hosts (3)");
        // Out of range: nothing.
        picker.toggle(99);
        assert_eq!(picker.selected().len(), 3);
    }

    #[test]
    fn user_field_overrides_and_must_be_valid() {
        let mut picker = loaded_picker(sample());
        picker.user = "  deploy ".into();
        assert_eq!(picker.open_request().unwrap().user.as_deref(), Some("deploy"));
        picker.user = "   ".into();
        assert_eq!(picker.open_request().unwrap().user, None);
        for bad in ["-oProxyCommand=x", "a b", "$(id)"] {
            picker.user = bad.into();
            assert!(!picker.user_ok());
            assert!(picker.open_request().is_none(), "{bad}");
            assert!(picker.open_row(0).is_none(), "{bad}");
        }
    }

    #[test]
    fn group_names() {
        let a = host("a", None, list("DNS live"));
        let b = host("b", None, list("DNS live"));
        let c = host("c", None, list("Other"));
        let d = host("d", None, SourceId::History);
        assert_eq!(group_name(&[a.clone(), b.clone()]), "DNS live");
        assert_eq!(group_name(&[a.clone(), c]), "Hosts (2)");
        assert_eq!(group_name(&[a, b, d.clone()]), "Hosts (3)");
        assert_eq!(group_name(&[d.clone(), d]), "Hosts (2)");
        assert_eq!(group_name(&[]), "Hosts (0)");
    }

    #[test]
    fn typed_host_row() {
        let mut picker = loaded_picker(sample());
        picker.set_query("db7.example.org".into());
        assert!(picker.has_typed_row());
        assert_eq!(picker.rows()[0].name, "db7.example.org");
        assert_eq!(picker.rows()[0].source.id(), SOURCE_TYPED);
        let open = picker.open_request().unwrap();
        assert_eq!(open.hosts[0].name, "db7.example.org");
        // Known hosts are not offered again (case-insensitive).
        picker.set_query("WEB01".into());
        assert!(!picker.has_typed_row());
        assert_eq!(names(&picker), ["web01"]);
        // user@host for a known host without that user is offered.
        picker.set_query("root@web01".into());
        assert!(picker.has_typed_row());
        assert_eq!(picker.rows()[0].user.as_deref(), Some("root"));
        picker.set_query("root@dns-live-01".into());
        assert!(!picker.has_typed_row());
        // Invalid queries never become a host.
        for bad in ["-oProxyCommand=sh", "a b", "a;b", "$(id)", "host:22", "-l@x", "bad user@x", "", "   "] {
            assert!(typed_host(bad, &[]).is_none(), "{bad:?}");
        }
        // While loading, a typed host can be opened right away.
        let mut loading = Picker::new();
        loading.set_query("new-host".into());
        assert_eq!(names(&loading), ["new-host"]);
        assert!(loading.open_request().is_some());
    }

    #[test]
    fn click_toggles_and_double_click_opens_the_row() {
        let mut picker = loaded_picker(sample());
        let t0 = Instant::now();
        assert!(!picker.click(2, t0));
        assert_eq!(picker.highlight, 2);
        assert_eq!(picker.selected().len(), 1);
        // Same row again quickly: a double click, the row opens and the selection is as before.
        assert!(picker.click(2, t0 + Duration::from_millis(200)));
        assert!(picker.selected().is_empty());
        assert_eq!(picker.open_row(2).unwrap().hosts[0].name, "dns-live-02");
        // Slow second click or another row: plain toggles.
        assert!(!picker.click(1, t0 + Duration::from_secs(5)));
        assert!(!picker.click(1, t0 + Duration::from_secs(10)));
        assert!(!picker.click(3, t0 + Duration::from_millis(10_100)));
        assert_eq!(picker.selected().len(), 1);
    }

    #[test]
    fn keys() {
        let none = Modifiers::empty();
        assert_eq!(key_command(&Key::Named(Named::ArrowDown), none), Some(KeyCommand::Move(1)));
        assert_eq!(key_command(&Key::Named(Named::ArrowUp), none), Some(KeyCommand::Move(-1)));
        assert_eq!(key_command(&Key::Named(Named::Tab), none), Some(KeyCommand::Toggle(1)));
        assert_eq!(key_command(&Key::Named(Named::Tab), Modifiers::SHIFT), Some(KeyCommand::Toggle(-1)));
        assert_eq!(key_command(&Key::Named(Named::Enter), none), Some(KeyCommand::Open));
        assert_eq!(key_command(&Key::Named(Named::Escape), none), Some(KeyCommand::Close));
        // Typing and the input fields' own keys are not picker commands.
        assert_eq!(key_command(&Key::Named(Named::Space), none), None);
        assert_eq!(key_command(&Key::Character("a".into()), none), None);
        assert_eq!(key_command(&Key::Named(Named::Backspace), none), None);
        assert_eq!(key_command(&Key::Named(Named::Tab), Modifiers::CTRL), None);
    }

    #[test]
    fn scrolling_keeps_the_highlight_visible() {
        let many: Vec<Host> = (0..50).map(|i| host(&format!("h{i}"), None, SourceId::History)).collect();
        let mut picker = loaded_picker(many);
        picker.scrolled(0.0, 5.0 * ROW_HEIGHT);
        assert_eq!(picker.scroll_target(), None);
        picker.move_highlight(5);
        assert_eq!(picker.scroll_target(), Some(ROW_HEIGHT));
        picker.scrolled(10.0 * ROW_HEIGHT, 5.0 * ROW_HEIGHT);
        assert_eq!(picker.scroll_target(), Some(5.0 * ROW_HEIGHT));
    }

    fn argv(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn connections_are_recognised() {
        assert_eq!(
            seen_connection(&argv("ssh -l root web01")),
            Some(Seen { host: "web01".into(), user: Some("root".into()), connect: Connect::Ssh })
        );
        assert_eq!(
            seen_connection(&argv("/usr/bin/tsh ssh node1")),
            Some(Seen { host: "node1".into(), user: None, connect: Connect::Tsh })
        );
        assert_eq!(seen_connection(&argv("bash")), None);
        assert_eq!(seen_connection(&argv("ssh -- -oProxyCommand=x")), None);
        assert_eq!(seen_connection(&[]), None);
    }

    #[test]
    fn each_connection_is_recorded_once() {
        let web = Some(Seen { host: "web01".into(), user: None, connect: Connect::Ssh });
        let db = Some(Seen { host: "db".into(), user: Some("root".into()), connect: Connect::Ssh });
        let mut last = None;
        // Nothing runs: nothing to record.
        assert_eq!(connection_to_record(&mut last, None), None);
        // A new connection is recorded once, not on every tick.
        assert_eq!(connection_to_record(&mut last, web.clone()), web);
        assert_eq!(connection_to_record(&mut last, web.clone()), None);
        assert_eq!(connection_to_record(&mut last, web.clone()), None);
        // Another host straight away (ssh from ssh's shell is not seen; a new ssh is).
        assert_eq!(connection_to_record(&mut last, db.clone()), db);
        // After the connection ended, the same host counts again.
        assert_eq!(connection_to_record(&mut last, None), None);
        assert_eq!(last, None);
        assert_eq!(connection_to_record(&mut last, db.clone()), db);
    }
}
