// SPDX-License-Identifier: GPL-3.0-or-later
//! The card "Evidence logs": the logs in the folder (newest first) with a search by text, host
//! and period, and for one log the export (Markdown or text, the whole log or chosen commands,
//! redacted as ticked, with a preview) to the clipboard or a file. The work runs in the
//! background (see `evidence_app.rs`); this is the card's state and view. The files are only
//! read, never changed.
//!
//! The export view shows only texts of the export's own rendering: the preview, the commands
//! to choose and the log's name are redacted as ticked, by the same redaction as the export,
//! and the placeholders are marked. "Show original briefly" shows the texts without redaction
//! only while it is held; it never changes what is copied or saved.

use crate::present_view::{span, text, text_input};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{
    button as iced_button, column, container, mouse_area, responsive, rich_text, row, scrollable,
    Id,
};
use iced::{Element, Length, Task};

use crate::evidence::export::{self, Format, Marked, Rendered};
use crate::evidence::format::{self, LogKind, Millis, Part};
use crate::evidence::redact::Category;
use crate::evidence::store::{self, Found, Summary};
use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::i18n::{count_text, fill, tr};
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Commands offered one by one in the export (a log with more is exported whole).
pub const MAX_PART_ROWS: usize = 200;

/// The periods the list can be limited to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    #[default]
    All,
    Day,
    Week,
    Month,
    /// The days typed into the two fields.
    Custom,
}

impl Period {
    pub const ALL: [Period; 5] = [
        Period::All,
        Period::Day,
        Period::Week,
        Period::Month,
        Period::Custom,
    ];

    fn label(self) -> &'static str {
        match self {
            Period::All => tr("All"),
            Period::Day => tr("24 hours"),
            Period::Week => tr("7 days"),
            Period::Month => tr("30 days"),
            Period::Custom => tr("Custom period"),
        }
    }
}

/// What the user does on the card.
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Close,
    Text(String),
    Host(String),
    Period(Period),
    From(String),
    To(String),
    /// Show the log in a pane (a copy of it).
    Open(PathBuf),
    /// The export view of a log.
    Export(PathBuf),
    /// Back from the export to the list.
    Back,
    Format(Format),
    LineTimes(bool),
    Redact(Category, bool),
    /// All parts of the log, or none.
    Whole(bool),
    /// One part (index into `format::parts`).
    Part(usize, bool),
    Copy,
    Save,
    /// "Show original briefly" held (true) or let go (false).
    Reveal(bool),
}

/// The logs of the folder as far as they are known.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Listing {
    #[default]
    Loading,
    Ready(Arc<Vec<Summary>>),
    Failed(String),
}

/// The export view of one log.
#[derive(Debug)]
pub struct ExportView {
    pub path: PathBuf,
    /// The file name, as shown.
    pub name: String,
    /// The log, once read (or why it could not be read).
    pub log: Option<Result<Arc<format::Log>, String>>,
    /// Its commands and the output between them.
    pub parts: Vec<Part>,
    /// The chosen parts (`None`: all).
    pub chosen: Option<BTreeSet<usize>>,
    pub format: Format,
    pub line_times: bool,
    pub redact: BTreeSet<Category>,
    /// The export with the current choices, once rendered.
    pub rendered: Option<Arc<Rendered>>,
    /// Counts the renderings; only the newest one's result is taken.
    pub generation: u64,
    /// Set to stop the running rendering (a newer one replaced it, or the view closed).
    pub cancel: Arc<AtomicBool>,
    pub preview_id: Id,
    /// The newest rendering with the log's name as shown: its commands and name stay in the
    /// list while the next one runs, as long as it hides at least what is ticked now.
    pub shown: Option<Shown>,
    /// "Show original briefly" is held (never saved; off when the view opens).
    pub reveal: bool,
    /// The export without redaction, while `reveal` (only shown, never copied or saved).
    pub original: Option<Arc<Rendered>>,
    /// Counts the renderings of the original; only the newest one's result is taken.
    pub original_generation: u64,
    /// Set to stop the running rendering of the original.
    pub original_cancel: Arc<AtomicBool>,
}

/// A rendering of the export, with the categories it redacted and the log's name as shown.
#[derive(Debug)]
pub struct Shown {
    pub redact: BTreeSet<Category>,
    pub name: String,
    pub rendered: Arc<Rendered>,
}

impl Drop for ExportView {
    fn drop(&mut self) {
        // A rendering still running for a closed view stops.
        self.cancel.store(true, Ordering::Relaxed);
        self.original_cancel.store(true, Ordering::Relaxed);
    }
}

impl ExportView {
    pub fn new(path: PathBuf, redact: &[Category]) -> Self {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            path,
            name,
            log: None,
            parts: Vec::new(),
            chosen: None,
            format: Format::Markdown,
            line_times: false,
            redact: redact.iter().copied().collect(),
            rendered: None,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            preview_id: Id::unique(),
            shown: None,
            reveal: false,
            original: None,
            original_generation: 0,
            original_cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// "Show original briefly" starts: the number and stop flag of the original's rendering.
    pub fn start_reveal(&mut self) -> (u64, Arc<AtomicBool>) {
        self.original_cancel.store(true, Ordering::Relaxed);
        self.original_cancel = Arc::new(AtomicBool::new(false));
        self.original_generation += 1;
        self.reveal = true;
        self.original = None;
        (self.original_generation, Arc::clone(&self.original_cancel))
    }

    /// "Show original briefly" ends: the original is dropped (a rendering of it stops).
    pub fn end_reveal(&mut self) {
        if self.reveal {
            self.original_cancel.store(true, Ordering::Relaxed);
            self.original_generation += 1;
        }
        self.reveal = false;
        self.original = None;
    }

    /// The original while it is shown.
    fn original_shown(&self) -> Option<&Rendered> {
        self.original.as_deref().filter(|_| self.reveal)
    }

    /// The rendering whose commands and name may be shown: one that hides at least what is
    /// ticked now (`None` while the one for a newly ticked category runs).
    fn shown(&self) -> Option<&Shown> {
        self.shown
            .as_ref()
            .filter(|shown| self.redact.is_subset(&shown.redact))
    }

    /// The command of part `index` as the list shows it: as in the export (or the original
    /// while it is shown); `None` while it is not known yet.
    pub fn command_shown(&self, index: usize) -> Option<Marked> {
        let raw = || match self.parts.get(index) {
            Some(Part::Block { command, .. }) => Marked {
                text: crate::cleantext::one_line_max(command, export::COMMAND_CHARS),
                marks: Vec::new(),
            },
            _ => Marked::default(),
        };
        if let Some(original) = self.original_shown() {
            return original.commands.get(index).map(|command| Marked {
                text: command.text.clone(),
                marks: Vec::new(),
            });
        }
        if self.redact.is_empty() {
            // Nothing to redact: the command as it is.
            return Some(raw());
        }
        self.shown()
            .and_then(|shown| shown.rendered.commands.get(index).cloned())
    }

    /// The log's name as the title shows it (see `command_shown`).
    pub fn name_shown(&self) -> Option<&str> {
        if self.redact.is_empty() || self.original_shown().is_some() {
            return Some(&self.name);
        }
        self.shown().map(|shown| shown.name.as_str())
    }

    /// A new rendering replaces the running one: that one stops, and its result is not taken.
    pub fn next_render(&mut self) -> (u64, Arc<AtomicBool>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.generation += 1;
        (self.generation, Arc::clone(&self.cancel))
    }

    /// Whether the parts can be chosen one by one: more than one, and not too many to list
    /// (else the log is exported whole, and there is nothing to choose).
    pub fn offers_parts(&self) -> bool {
        (2..=MAX_PART_ROWS).contains(&self.parts.len())
    }

    /// The parts to export as `export::render` takes them (empty: all); `None` when none is
    /// chosen.
    pub fn chosen_parts(&self) -> Option<Vec<usize>> {
        match &self.chosen {
            None => Some(Vec::new()),
            Some(chosen) if chosen.is_empty() => None,
            Some(chosen) => Some(chosen.iter().copied().collect()),
        }
    }

    fn is_chosen(&self, index: usize) -> bool {
        self.chosen
            .as_ref()
            .is_none_or(|chosen| chosen.contains(&index))
    }

    /// Ticks or unticks one part.
    pub fn choose(&mut self, index: usize, on: bool) {
        let count = self.parts.len();
        let chosen = self
            .chosen
            .get_or_insert_with(|| (0..count).collect::<BTreeSet<usize>>());
        if on {
            chosen.insert(index);
        } else {
            chosen.remove(&index);
        }
        if chosen.len() == count {
            self.chosen = None;
        }
    }
}

/// The open card.
#[derive(Debug)]
pub struct State {
    pub text: String,
    pub host: String,
    pub period: Period,
    pub from: String,
    pub to: String,
    pub listing: Listing,
    /// The logs the search found (`None`: no text or host to look for).
    pub found: Option<Vec<Found>>,
    pub searching: bool,
    pub limit_reached: bool,
    /// Counts the searches; only the newest one's result is taken.
    pub generation: u64,
    /// Set to stop the running search.
    pub cancel: Arc<AtomicBool>,
    /// The folder, as shown.
    pub folder: String,
    pub export: Option<ExportView>,
    pub scroll_id: Id,
    pub focus: focus::Ring,
}

impl Drop for State {
    fn drop(&mut self) {
        // A search still running for a closed card stops.
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// The id of the search field (the card opens with the keys in it).
pub fn text_id() -> Id {
    Id::new("evidence-logs-text")
}

impl State {
    pub fn new(folder: String) -> Self {
        Self {
            text: String::new(),
            host: String::new(),
            period: Period::All,
            from: String::new(),
            to: String::new(),
            listing: Listing::Loading,
            found: None,
            searching: false,
            limit_reached: false,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            folder,
            export: None,
            scroll_id: Id::unique(),
            focus: focus::Ring::default(),
        }
    }

    /// A new search replaces the running one: that one stops, and its result is not taken.
    pub fn next_search(&mut self) -> (u64, Arc<AtomicBool>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.generation += 1;
        (self.generation, Arc::clone(&self.cancel))
    }

    /// The period as times: from, to (either open). `None`: a typed day is not valid.
    pub fn range(&self, now: Millis) -> Option<(Option<Millis>, Option<Millis>)> {
        const DAY: Millis = 86_400_000;
        let back = |days: Millis| Some((Some(now.saturating_sub(days * DAY)), None));
        match self.period {
            Period::All => Some((None, None)),
            Period::Day => back(1),
            Period::Week => back(7),
            Period::Month => back(30),
            Period::Custom => {
                let day = |text: &str, end: bool| -> Option<Option<Millis>> {
                    if text.trim().is_empty() {
                        Some(None)
                    } else {
                        store::parse_day(text, end).map(Some)
                    }
                };
                Some((day(&self.from, false)?, day(&self.to, true)?))
            }
        }
    }

    /// The search the fields ask for, at `now`.
    pub fn query(&self, now: Millis) -> store::Query {
        let (from, to) = self.range(now).unwrap_or((None, None));
        store::Query {
            text: self.text.clone(),
            host: self.host.clone(),
            from,
            to,
        }
    }

    /// The logs shown: those in the period and, once a search ran, those it found (with
    /// their hits).
    pub fn shown(&self, now: Millis) -> Vec<(&Summary, Option<&Found>)> {
        let Listing::Ready(logs) = &self.listing else {
            return Vec::new();
        };
        let (from, to) = self.range(now).unwrap_or((None, None));
        logs.iter()
            .filter(|summary| store::in_period(summary, from, to))
            .filter_map(|summary| match &self.found {
                None => Some((summary, None)),
                Some(found) => found
                    .iter()
                    .find(|hit| hit.path == summary.path)
                    .map(|hit| (summary, Some(hit))),
            })
            .collect()
    }

    /// Feeds a key: Escape goes back from the export, else closes the card; Tab moves between
    /// the controls (into a field too), Enter and Space press the focused one. The message
    /// to handle, and what to do with the iced focus.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        if matches!(key, Key::Named(Named::Escape)) {
            let message = if self.export.is_some() {
                Msg::Back
            } else {
                Msg::Close
            };
            return (Some(message), Task::none());
        }
        let slots = focus::slots(Scope::EvidenceLogs);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => (
                focus::press::<Msg>(Scope::EvidenceLogs, index),
                Task::none(),
            ),
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }
}

fn button<'a>(label: &str, kind: ButtonKind, message: Option<Msg>) -> Element<'a, Msg> {
    focus::control(
        overlay::compact_action(label.to_owned(), kind, message.clone()),
        Spec::press(message),
        dim::radius_button(),
    )
}

fn switch<'a>(on: bool, label: String, message: impl Fn(bool) -> Msg + 'a) -> Element<'a, Msg> {
    let press = message(!on);
    focus::control(
        overlay::switch(on, label, message),
        Spec::press(Some(press)),
        dim::scaled(10.0),
    )
}

fn field<'a>(
    placeholder: &str,
    value: &str,
    id: Id,
    on: fn(String) -> Msg,
    width: Length,
) -> Element<'a, Msg> {
    let input = text_input(placeholder, value)
        .id(id.clone())
        .on_input(on)
        .size(dim::font_ui())
        .padding(dim::scaled(8.0))
        .width(width)
        .style(overlay::input_style(dim::radius_button()));
    focus::control(input, Spec::text(id), dim::radius_button())
}

/// `2026-12-25 10:00 – 10:05 (UTC)`.
pub fn period_text(summary: &Summary) -> String {
    let start = format::stamp(summary.started());
    let until = format::stamp(summary.until());
    let end = if start[..10] == until[..10] {
        until[11..16].to_owned()
    } else {
        format!("{} {}", &until[..10], &until[11..16])
    };
    format!("{} {} – {end} (UTC)", &start[..10], &start[11..16])
}

/// The size in KB or MB.
pub fn size_text(size: u64) -> String {
    if size < 1 << 20 {
        format!("{} KB", size.div_ceil(1024))
    } else {
        crate::i18n::decimal(format!("{:.1} MB", size as f64 / f64::from(1 << 20)))
    }
}

/// The name of a log in the list: its pane, else its host, else the file name.
pub fn log_title(summary: &Summary) -> String {
    let header = &summary.header;
    let name = header
        .pane
        .clone()
        .or_else(|| header.host.clone())
        .unwrap_or_else(|| {
            summary
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
    crate::cleantext::one_line_max(&name, 64)
}

fn log_row<'a>(summary: &Summary, found: Option<&Found>) -> Element<'a, Msg> {
    let t = theme::tokens();
    let mut head = row![text(log_title(summary))
        .size(dim::font_ui())
        .font(fonts::UI_SEMIBOLD)
        .color(t.text)]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    if summary.running {
        head = head.push(overlay::tag(tr("Running"), PillKind::Live));
    }
    if summary.kind == LogKind::Legacy {
        head = head.push(overlay::tag(tr("Older format"), PillKind::Neutral));
    }
    let mut details = vec![period_text(summary), size_text(summary.size)];
    let who = match (&summary.header.user, &summary.header.host) {
        (Some(user), Some(host)) => Some(format!("{user}@{host}")),
        (None, Some(host)) => Some(host.clone()),
        _ => None,
    };
    if let Some(who) = who {
        details.insert(0, crate::cleantext::one_line_max(&who, 64));
    }
    let mut body = column![
        head,
        text(details.join(" · "))
            .size(dim::font_small())
            .color(t.text_weak),
    ]
    .spacing(dim::space_xs())
    .width(Length::Fill);
    if let Some(found) = found.filter(|found| found.hits > 0) {
        body = body.push(
            text(count_text(found.hits, "1 hit", "{count} hits"))
                .size(dim::font_small())
                .color(t.copper_text),
        );
        if let Some(first) = &found.first {
            body = body.push(
                text(crate::cleantext::one_line(first))
                    .size(dim::font_small())
                    .font(fonts::TERMINAL_FONT)
                    .color(t.text_tertiary),
            );
        }
    }
    let buttons = row![
        button(
            tr("Open"),
            ButtonKind::Ghost,
            Some(Msg::Open(summary.path.clone()))
        ),
        button(
            tr("Export…"),
            ButtonKind::Secondary,
            Some(Msg::Export(summary.path.clone()))
        ),
    ]
    .spacing(dim::space_s());
    overlay::inset(
        row![body, buttons]
            .spacing(dim::space_l())
            .align_y(iced::Alignment::Center),
    )
    .padding([dim::space_m(), dim::space_l()])
    .width(Length::Fill)
    .into()
}

fn list_view(state: &State, list_height: f32, now: Millis) -> Element<'_, Msg> {
    let t = theme::tokens();
    let search = row![
        field(
            tr("Search text"),
            &state.text,
            text_id(),
            Msg::Text,
            Length::FillPortion(3)
        ),
        field(
            tr("Host"),
            &state.host,
            Id::new("evidence-logs-host"),
            Msg::Host,
            Length::FillPortion(2)
        ),
    ]
    .spacing(dim::space_s());
    let mut periods = row![].spacing(dim::space_xs());
    for period in Period::ALL {
        let kind = if period == state.period {
            ButtonKind::Soft
        } else {
            ButtonKind::Ghost
        };
        periods = periods.push(button(period.label(), kind, Some(Msg::Period(period))));
    }
    let mut filters = column![search, periods].spacing(dim::space_s());
    if state.period == Period::Custom {
        filters = filters.push(
            row![
                field(
                    tr("From (UTC)"),
                    &state.from,
                    Id::new("evidence-logs-from"),
                    Msg::From,
                    Length::Fill
                ),
                field(
                    tr("To (UTC)"),
                    &state.to,
                    Id::new("evidence-logs-to"),
                    Msg::To,
                    Length::Fill
                ),
            ]
            .spacing(dim::space_s()),
        );
        if state.range(now).is_none() {
            filters = filters.push(overlay::hint_colored(
                tr("Use a date like 2026-12-24 (UTC)."),
                t.copper_text,
            ));
        }
    }
    let list: Element<'_, Msg> = match &state.listing {
        Listing::Loading => overlay::hint(tr("Searching…")),
        Listing::Failed(reason) => overlay::hint_colored(reason.clone(), t.copper_text),
        Listing::Ready(logs) if logs.is_empty() => overlay::hint(tr("No evidence logs yet.")),
        Listing::Ready(_) => {
            let shown = state.shown(now);
            if shown.is_empty() {
                overlay::hint(if state.searching {
                    tr("Searching…")
                } else {
                    tr("No log matches the search.")
                })
            } else {
                let rows = column(
                    shown
                        .into_iter()
                        .map(|(summary, found)| log_row(summary, found)),
                )
                .spacing(dim::space_s());
                let list = scrollable(
                    container(rows)
                        .padding(iced::Padding {
                            right: dim::space_xl(),
                            ..iced::Padding::ZERO
                        })
                        .width(Length::Fill),
                )
                .direction(theme::scroll_vertical())
                .id(state.scroll_id.clone());
                container(list).max_height(list_height).into()
            }
        }
    };
    let mut status = vec![fill(tr("Folder: {folder}"), &[("folder", &state.folder)])];
    if state.searching {
        status.push(tr("Searching…").to_owned());
    } else if let Listing::Ready(logs) = &state.listing {
        status.push(count_text(logs.len(), "1 log", "{count} logs"));
    }
    let mut footer = column![overlay::hint(status.join(" · "))].spacing(dim::space_xs());
    if state.limit_reached {
        footer = footer.push(overlay::hint_colored(
            tr("The search stopped after 1 GB of logs."),
            t.copper_text,
        ));
    }
    let buttons = row![
        overlay::key_hint("Esc", tr("close")),
        iced::widget::space::horizontal(),
        focus::control(
            overlay::action(tr("Close"), ButtonKind::Primary, Some(Msg::Close)),
            Spec::press(Some(Msg::Close)),
            dim::radius_button_large(),
        ),
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    column![
        overlay::title_sized(tr("Evidence logs"), dim::font_title()),
        filters,
        list,
        footer,
        buttons
    ]
    .spacing(dim::scaled(16.0))
    .into()
}

/// Said when own patterns are ticked but some of them cannot be used (they do not compile).
pub fn skipped_patterns_text(count: usize) -> String {
    fill(
        tr("Own patterns that cannot be used were skipped: {count}."),
        &[("count", &count.to_string())],
    )
}

/// "3 lines of the log could not be read." (the preview's status line).
fn unreadable_lines_text(count: usize) -> String {
    count_text(
        count,
        "1 line of the log could not be read.",
        "{count} lines of the log could not be read.",
    )
}

/// "7 places redacted: IP addresses, tokens and passwords".
fn redacted_text(rendered: &Rendered) -> String {
    if rendered.redacted() == 0 {
        return tr("Nothing is redacted.").to_owned();
    }
    let labels: Vec<&str> = rendered
        .counts
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(category, _)| tr(category.label()))
        .collect();
    let template = if rendered.redacted() == 1 {
        tr("1 place redacted: {list}")
    } else {
        tr("{count} places redacted: {list}")
    };
    fill(
        template,
        &[
            ("count", &rendered.redacted().to_string()),
            ("list", &labels.join(", ")),
        ],
    )
}

/// The label of a part in the chooser: `10:00:01Z  ls -la · exit 0`, or the output between
/// commands with its number of lines. `command` is the command as shown (see
/// `ExportView::command_shown`; `None`: not known yet, an ellipsis stands for it).
fn part_label(part: &Part, kind: LogKind, command: Option<&Marked>) -> Marked {
    match part {
        Part::Block { at, exit, .. } => {
            let mut label = String::new();
            if kind == LogKind::Evidence {
                label += &format::stamp(*at)[11..19];
                label += "Z  ";
            }
            let start = label.len();
            let marks = match command {
                Some(command) => {
                    label += &command.text;
                    command
                        .marks
                        .iter()
                        .map(|mark| start + mark.start..start + mark.end)
                        .collect()
                }
                None => {
                    label += "…";
                    Vec::new()
                }
            };
            if let Some(code) = exit {
                label += " · ";
                label += &fill(tr("exit {code}"), &[("code", &code.to_string())]);
            }
            Marked { text: label, marks }
        }
        Part::Loose { lines, .. } => Marked {
            text: count_text(
                *lines,
                "Output without command marks (1 line)",
                "Output without command marks ({count} lines)",
            ),
            marks: Vec::new(),
        },
    }
}

/// The spans of `marked`: the text in `color`, its placeholders marked in the redaction
/// colour.
fn marked_spans<'a>(marked: &Marked, color: iced::Color) -> Vec<iced::widget::text::Span<'a>> {
    let t = theme::tokens();
    // The runs (text, placeholder or not), masked as one text: a find may run over an edge.
    let mut runs: Vec<(&str, bool)> = Vec::new();
    let mut at = 0;
    for mark in &marked.marks {
        let Some(placeholder) = marked.text.get(mark.clone()) else {
            continue;
        };
        if mark.start < at {
            continue;
        }
        if at < mark.start {
            runs.push((&marked.text[at..mark.start], false));
        }
        runs.push((placeholder, true));
        at = mark.end;
    }
    if at < marked.text.len() {
        runs.push((&marked.text[at..], false));
    }
    let shown = crate::present_view::shown_parts(runs.iter().map(|(run, _)| *run));
    runs.iter()
        .zip(shown)
        .map(|((_, placeholder), run)| {
            if *placeholder {
                span(run).color(t.copper_text).background(t.copper_soft)
            } else {
                span(run).color(color)
            }
        })
        .collect()
}

/// One part to choose: its switch and its label (placeholders marked); a click on the
/// label toggles it too.
fn part_switch<'a>(on: bool, label: &Marked, index: usize) -> Element<'a, Msg> {
    let t = theme::tokens();
    let toggle = Msg::Part(index, !on);
    let label =
        rich_text::<(), Msg, iced::Theme, iced::Renderer>(marked_spans(label, t.text_secondary))
            .size(dim::font_ui())
            // A long token without spaces (the original, while it is shown) breaks too.
            .wrapping(iced::widget::text::Wrapping::WordOrGlyph);
    focus::control(
        row![
            overlay::switch_bare(on, move |on| Msg::Part(index, on)),
            mouse_area(label).on_press(toggle.clone())
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center),
        Spec::press(Some(toggle)),
        dim::scaled(10.0),
    )
}

fn parts_view(view: &ExportView, kind: LogKind) -> Element<'_, Msg> {
    let mut parts = column![].spacing(dim::space_xs());
    if !view.offers_parts() {
        // Nothing to choose: no switch that would only lead to "Choose at least one block".
        let hint = if view.parts.len() > MAX_PART_ROWS {
            fill(
                tr("This log has more than {count} parts; it is exported whole."),
                &[("count", &MAX_PART_ROWS.to_string())],
            )
        } else {
            tr("The whole log is exported.").to_owned()
        };
        parts = parts.push(overlay::hint(hint));
    } else {
        parts = parts.push(switch(
            view.chosen.is_none(),
            tr("Whole log").to_owned(),
            Msg::Whole,
        ));
        for (index, part) in view.parts.iter().enumerate() {
            let on = view.is_chosen(index);
            let command = view.command_shown(index);
            parts = parts.push(part_switch(
                on,
                &part_label(part, kind, command.as_ref()),
                index,
            ));
        }
    }
    scrollable(
        container(parts)
            .padding(iced::Padding {
                right: dim::space_xl(),
                ..iced::Padding::ZERO
            })
            .width(Length::Fill),
    )
    .direction(theme::scroll_vertical())
    .into()
}

/// Height of the "Format" row of the export: a compact button (30 px). Its focus ring
/// keeps the button's size and takes its room from the inside (`focus::control`).
fn format_row_height() -> f32 {
    dim::scaled(30.0)
}

/// "Show original briefly": shows the texts without redaction only while it is held (mouse:
/// pressed, until let go or left; keys: Space or Enter, until let go or the next key).
fn reveal_control<'a>(held: bool) -> Element<'a, Msg> {
    let status = if held {
        iced_button::Status::Pressed
    } else {
        iced_button::Status::Active
    };
    let look = theme::button_style_with_radius(ButtonKind::Secondary, dim::radius_button());
    let face = container(
        text(tr("Show original briefly"))
            .size(dim::font_ui())
            .font(fonts::UI_MEDIUM),
    )
    .padding([0.0, dim::space_l()])
    .center_y(Length::Fixed(dim::scaled(30.0)))
    .style(move |theme| {
        let style = look(theme, status);
        container::Style {
            background: style.background,
            text_color: Some(style.text_color),
            border: style.border,
            shadow: style.shadow,
            ..container::Style::default()
        }
    });
    let area = mouse_area(face)
        .on_press(Msg::Reveal(true))
        .on_release(Msg::Reveal(false))
        .on_exit(Msg::Reveal(false))
        .interaction(iced::mouse::Interaction::Pointer);
    focus::control(
        area,
        Spec::press(Some(Msg::Reveal(true))),
        dim::radius_button(),
    )
}

fn export_view(view: &ExportView, list_height: f32) -> Element<'_, Msg> {
    let t = theme::tokens();
    let title = fill(
        tr("Export “{name}”"),
        &[(
            "name",
            &crate::cleantext::one_line_max(view.name_shown().unwrap_or("…"), 64),
        )],
    );
    let mut formats = row![].spacing(dim::space_xs());
    for (format, label) in [(Format::Markdown, "Markdown"), (Format::Text, tr("Text"))] {
        let kind = if format == view.format {
            ButtonKind::Soft
        } else {
            ButtonKind::Ghost
        };
        formats = formats.push(button(label, kind, Some(Msg::Format(format))));
    }
    let options = column![
        row![
            text(tr("Format")).size(dim::font_ui()).color(t.text_weak),
            formats
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center),
        switch(
            view.line_times,
            tr("Time on every line").to_owned(),
            Msg::LineTimes
        ),
    ]
    .spacing(dim::space_s());
    let mut redact = column![text(tr("Redact")).size(dim::font_ui()).color(t.text_weak)]
        .spacing(dim::space_xs());
    for category in Category::ALL {
        let on = view.redact.contains(&category);
        redact = redact.push(switch(on, tr(category.label()).to_owned(), move |on| {
            Msg::Redact(category, on)
        }));
    }
    let parts_height = dim::scaled(150.0).min(list_height / 2.0);
    let preview_height = (list_height - parts_height).max(dim::scaled(80.0));
    let mut body = column![].spacing(dim::scaled(14.0));
    match &view.log {
        None => body = body.push(overlay::hint(tr("Rendering…"))),
        Some(Err(reason)) => {
            body = body.push(overlay::hint_colored(reason.clone(), t.copper_text));
        }
        Some(Ok(log)) => {
            body = body.push(
                row![
                    column![
                        // As high as the format buttons at the right, so both headings
                        // stand on one line.
                        container(text(tr("What")).size(dim::font_ui()).color(t.text_weak))
                            .center_y(Length::Fixed(format_row_height())),
                        container(parts_view(view, log.kind)).max_height(parts_height),
                    ]
                    .spacing(dim::space_xs())
                    .width(Length::FillPortion(3)),
                    column![options, redact]
                        .spacing(dim::space_l())
                        .width(Length::FillPortion(2)),
                ]
                .spacing(dim::space_l()),
            );
            let preview: Element<'_, Msg> = match (&view.rendered, view.chosen_parts()) {
                (_, None) => overlay::hint_colored(tr("Choose at least one block."), t.copper_text),
                (Some(rendered), Some(_)) => {
                    // The original only while "Show original briefly" is held.
                    let (preview, more) = match view.original_shown() {
                        Some(original) => (
                            Marked {
                                text: original.preview.text.clone(),
                                marks: Vec::new(),
                            },
                            original.more,
                        ),
                        None => (rendered.preview.clone(), rendered.more),
                    };
                    let mut lines =
                        column![
                            rich_text::<(), Msg, iced::Theme, iced::Renderer>(marked_spans(
                                &preview, t.text
                            ))
                            .size(dim::font_small())
                            .font(fonts::TERMINAL_FONT)
                        ]
                        .spacing(dim::space_xs());
                    if more {
                        lines =
                            lines.push(overlay::hint(tr("The preview shows the first 500 lines.")));
                    }
                    let scroll =
                        scrollable(container(lines).padding(dim::space_m()).width(Length::Fill))
                            .direction(theme::scroll_vertical())
                            .id(view.preview_id.clone());
                    overlay::inset(container(scroll).max_height(preview_height))
                        .width(Length::Fill)
                        .into()
                }
                (None, Some(_)) => overlay::hint(tr("Rendering…")),
            };
            body = body.push(preview);
            let mut status = column![].spacing(dim::space_xs());
            if let Some(rendered) = &view.rendered {
                status = status.push(
                    text(redacted_text(rendered))
                        .size(dim::font_small())
                        .color(t.text_weak),
                );
                if rendered.skipped_patterns > 0 {
                    status = status.push(overlay::hint(skipped_patterns_text(
                        rendered.skipped_patterns,
                    )));
                }
            }
            if log.skipped > 0 {
                status = status.push(overlay::hint(unreadable_lines_text(log.skipped)));
            }
            if log.cut {
                status = status.push(overlay::hint_colored(
                    tr("The log is larger than 64 MB; only the first 64 MB are used."),
                    t.copper_text,
                ));
            }
            // In place of the last line (one line too), so nothing moves under the pointer
            // that holds "Show original briefly".
            status = status.push(if view.original_shown().is_some() {
                overlay::hint_colored(
                    tr("The original is shown; the export stays redacted."),
                    t.copper_text,
                )
            } else {
                overlay::hint(tr("The original log stays unchanged."))
            });
            let mut foot = row![status.width(Length::Fill)]
                .spacing(dim::space_m())
                .align_y(iced::Alignment::Start);
            if !view.redact.is_empty() && view.rendered.is_some() {
                foot = foot.push(reveal_control(view.reveal));
            }
            body = body.push(foot);
        }
    }
    let ready = view.rendered.is_some() && view.chosen_parts().is_some();
    let buttons = row![
        overlay::key_hint("Esc", tr("back")),
        iced::widget::space::horizontal(),
        button(tr("Back"), ButtonKind::Ghost, Some(Msg::Back)),
        button(
            tr("Copy to clipboard"),
            ButtonKind::Secondary,
            ready.then_some(Msg::Copy)
        ),
        button(
            tr("Save to file"),
            ButtonKind::Primary,
            ready.then_some(Msg::Save)
        ),
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    column![
        overlay::title_sized(title, dim::font_title()),
        body,
        buttons
    ]
    .spacing(dim::scaled(16.0))
    .into()
}

fn panel(state: &State, width: f32, list_height: f32, anim: f32, now: Millis) -> Element<'_, Msg> {
    let content = focus::scoped(Scope::EvidenceLogs, state.focus.shown(), || {
        match &state.export {
            Some(view) => export_view(view, list_height),
            None => list_view(state, list_height, now),
        }
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// Builds the card once, so the controls register for the keyboard focus (tests).
#[cfg(test)]
pub fn rebuild(state: &State, now: Millis) {
    let _ = panel(state, 760.0, 600.0, 1.0, now);
}

/// The modal card over the whole window.
pub fn view(state: &State, anim: f32, now: Millis) -> Element<'_, Msg> {
    responsive(move |window| {
        let width = dim::scaled(780.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let list_height = (window.height - dim::scaled(2.0 * 40.0 + 280.0)).max(dim::scaled(80.0));
        overlay::modal(
            panel(state, width, list_height, anim, now),
            Place::Center,
            Some(Msg::Close),
            anim,
        )
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::format::Header;

    fn summary(name: &str, started: Millis, ended: Option<Millis>) -> Summary {
        Summary {
            path: PathBuf::from(format!("/logs/{name}")),
            kind: LogKind::Evidence,
            header: Header {
                started: Some(started),
                ..Header::default()
            },
            ended,
            size: 2048,
            modified: ended.unwrap_or(started),
            running: false,
        }
    }

    const DAY: Millis = 86_400_000;
    /// 2026-12-25T00:00:00Z
    const NOW: Millis = 1_798_156_800_000;

    #[test]
    fn the_redaction_status_names_one_place_in_the_singular() {
        let mut rendered = Rendered::default();
        assert_eq!(redacted_text(&rendered), "Nothing is redacted.");
        rendered.counts.insert(Category::Secret, 1);
        assert_eq!(
            redacted_text(&rendered),
            "1 place redacted: Tokens and passwords"
        );
        rendered.counts.insert(Category::Ip, 2);
        assert_eq!(
            redacted_text(&rendered),
            "3 places redacted: IP addresses, Tokens and passwords"
        );
    }

    #[test]
    fn unreadable_log_lines_are_counted_in_the_singular_too() {
        assert_eq!(
            unreadable_lines_text(1),
            "1 line of the log could not be read."
        );
        assert_eq!(
            unreadable_lines_text(4),
            "4 lines of the log could not be read."
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = unreadable_lines_text(1);
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(
            german,
            "1 Zeile des Protokolls konnte nicht gelesen werden."
        );
    }

    #[test]
    fn the_period_and_the_search_choose_the_logs_shown() {
        let mut state = State::new("~/logs".into());
        let old = summary(
            "old-20261201-100000.log",
            NOW - 24 * DAY,
            Some(NOW - 24 * DAY + 60_000),
        );
        let new = summary("new-20261224-230000.log", NOW - 3_600_000, None);
        state.listing = Listing::Ready(Arc::new(vec![new.clone(), old.clone()]));
        assert_eq!(state.shown(NOW).len(), 2);
        let paths = |state: &State| -> Vec<PathBuf> {
            state
                .shown(NOW)
                .into_iter()
                .map(|(summary, _)| summary.path.clone())
                .collect()
        };
        state.period = Period::Week;
        assert_eq!(paths(&state), std::slice::from_ref(&new.path));
        state.period = Period::Custom;
        state.from = "2026-12-01".into();
        state.to = "2026-12-01".into();
        assert_eq!(paths(&state), std::slice::from_ref(&old.path));
        // A day that is not valid: no limit (the card says so).
        state.to = "2026-12-32".into();
        assert_eq!(state.range(NOW), None);
        assert_eq!(state.shown(NOW).len(), 2);
        assert_eq!(state.query(NOW).from, None);
        // A search shows only what it found.
        state.period = Period::All;
        state.found = Some(vec![Found {
            path: old.path.clone(),
            hits: 3,
            first: Some("$ ls".into()),
        }]);
        let shown = state.shown(NOW);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].1.map(|found| found.hits), Some(3));
        // A new search stops the one before.
        let (first, cancel) = state.next_search();
        let (second, _) = state.next_search();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(second > first);
        rebuild(&state, NOW);
        assert!(!focus::slots(Scope::EvidenceLogs).is_empty());
    }

    #[test]
    fn parts_are_chosen_one_by_one_or_all() {
        let mut view = ExportView::new(
            PathBuf::from("/logs/a-20261225-100000.log"),
            &[Category::Secret],
        );
        assert_eq!(view.name, "a-20261225-100000.log");
        assert!(view.redact.contains(&Category::Secret));
        view.parts = vec![
            Part::Loose {
                records: 0..1,
                lines: 1,
            },
            Part::Block {
                records: 1..3,
                at: NOW,
                command: "ls".into(),
                exit: Some(0),
                millis: Some(5),
            },
        ];
        assert_eq!(view.chosen_parts(), Some(Vec::new()));
        view.choose(0, false);
        assert_eq!(view.chosen_parts(), Some(vec![1]));
        view.choose(1, false);
        assert_eq!(view.chosen_parts(), None);
        view.choose(0, true);
        view.choose(1, true);
        assert_eq!(view.chosen, None);
        let label = |view: &ExportView, index: usize, kind: LogKind| {
            part_label(&view.parts[index], kind, view.command_shown(index).as_ref())
        };
        // A category is ticked: no command before its rendering.
        assert_eq!(
            label(&view, 1, LogKind::Evidence).text,
            "00:00:00Z  … · exit 0"
        );
        view.shown = Some(Shown {
            redact: view.redact.clone(),
            name: view.name.clone(),
            rendered: Arc::new(Rendered {
                commands: vec![Marked::default(), Marked::new("ls [SECRET]".into())],
                ..Rendered::default()
            }),
        });
        let shown = label(&view, 1, LogKind::Evidence);
        assert_eq!(shown.text, "00:00:00Z  ls [SECRET] · exit 0");
        let marks: Vec<&str> = shown
            .marks
            .iter()
            .map(|mark| &shown.text[mark.clone()])
            .collect();
        assert_eq!(marks, ["[SECRET]"]);
        assert_eq!(
            label(&view, 1, LogKind::Legacy).text,
            "ls [SECRET] · exit 0"
        );
        // Its spans mark the placeholder.
        assert_eq!(marked_spans(&shown, iced::Color::WHITE).len(), 3);
        let label = |index: usize, kind: LogKind| label(&view, index, kind).text;
        assert_eq!(
            label(0, LogKind::Evidence),
            "Output without command marks (1 line)"
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = label(0, LogKind::Evidence);
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(german, "Ausgabe ohne Befehlsmarken (1 Zeile)");
        let three = Part::Loose {
            records: 0..1,
            lines: 3,
        };
        assert_eq!(
            part_label(&three, LogKind::Evidence, None).text,
            "Output without command marks (3 lines)"
        );
    }

    /// The messages the export view's controls send, as the keyboard sees them.
    fn export_messages(parts: usize) -> Vec<Msg> {
        export_messages_with(parts, &[], |_| {})
    }

    fn export_messages_with(
        parts: usize,
        redact: &[Category],
        change: impl FnOnce(&mut ExportView),
    ) -> Vec<Msg> {
        let mut state = State::new("~/logs".into());
        let mut view = ExportView::new(PathBuf::from("/logs/a-20261225-100000.log"), redact);
        view.parts = (0..parts)
            .map(|index| Part::Block {
                records: index..index + 1,
                at: NOW,
                command: format!("cmd {index}"),
                exit: Some(0),
                millis: None,
            })
            .collect();
        view.log = Some(Ok(Arc::new(format::Log {
            kind: LogKind::Evidence,
            header: Header::default(),
            records: Vec::new(),
            ended: None,
            skipped: 0,
            cut: false,
        })));
        change(&mut view);
        state.export = Some(view);
        rebuild(&state, NOW);
        (0..focus::slots(Scope::EvidenceLogs).len())
            .filter_map(|index| focus::press::<Msg>(Scope::EvidenceLogs, index))
            .collect()
    }

    #[test]
    fn a_log_whose_parts_cannot_be_listed_offers_no_dead_end_switch() {
        // Too many parts, or only one: no "Whole log" switch to untick.
        for parts in [MAX_PART_ROWS + 1, 1] {
            let messages = export_messages(parts);
            assert!(
                !messages
                    .iter()
                    .any(|msg| matches!(msg, Msg::Whole(_) | Msg::Part(..))),
                "{parts}: {messages:?}"
            );
        }
        // A few parts: the switch and one per part.
        let messages = export_messages(3);
        assert!(messages.contains(&Msg::Whole(false)), "{messages:?}");
        assert!(messages.contains(&Msg::Part(2, false)), "{messages:?}");
        let mut view = ExportView::new(PathBuf::from("/logs/x.log"), &[]);
        assert!(!view.offers_parts());
        // A new rendering stops the one before.
        let (first, cancel) = view.next_render();
        let (second, _) = view.next_render();
        assert!(cancel.load(Ordering::Relaxed) && second > first);
        let (_, running) = view.next_render();
        drop(view);
        assert!(running.load(Ordering::Relaxed), "closing the view stops it");
    }

    #[test]
    fn show_original_briefly_is_offered_only_when_something_is_redacted() {
        let rendered = |view: &mut ExportView| {
            view.rendered = Some(Arc::new(Rendered::default()));
        };
        let messages = export_messages_with(3, &[Category::Secret], rendered);
        assert!(messages.contains(&Msg::Reveal(true)), "{messages:?}");
        // Nothing ticked (the export is the original), or not rendered yet: no control.
        let messages = export_messages_with(3, &[], rendered);
        assert!(!messages.contains(&Msg::Reveal(true)), "{messages:?}");
        let messages = export_messages_with(3, &[Category::Secret], |_| {});
        assert!(!messages.contains(&Msg::Reveal(true)), "{messages:?}");
        // Off when the view opens; it ends, and its original is dropped, when let go.
        let mut view = ExportView::new(PathBuf::from("/logs/x.log"), &[Category::Secret]);
        assert!(!view.reveal && view.original.is_none());
        let (generation, cancel) = view.start_reveal();
        assert!(view.reveal && generation == view.original_generation);
        view.original = Some(Arc::new(Rendered::default()));
        view.end_reveal();
        assert!(!view.reveal && view.original.is_none());
        assert!(cancel.load(Ordering::Relaxed), "its rendering stops");
        assert_ne!(view.original_generation, generation);
        let (_, running) = view.start_reveal();
        drop(view);
        assert!(running.load(Ordering::Relaxed), "closing the view stops it");
    }

    #[test]
    fn rows_show_times_sizes_and_names_plainly() {
        let mut log = summary(
            "x-20261225-100000.log",
            NOW + 36_000_000,
            Some(NOW + 36_300_000),
        );
        assert_eq!(period_text(&log), "2026-12-25 10:00 – 10:05 (UTC)");
        log.ended = Some(NOW + DAY + 60_000);
        assert_eq!(
            period_text(&log),
            "2026-12-25 10:00 – 2026-12-26 00:01 (UTC)"
        );
        assert_eq!(size_text(1), "1 KB");
        assert_eq!(size_text(3 << 20), "3.0 MB");
        assert_eq!(log_title(&log), "x-20261225-100000.log");
        log.header.host = Some("db-1".into());
        assert_eq!(log_title(&log), "db-1");
        log.header.pane = Some("web\n\u{202e}1".into());
        assert_eq!(log_title(&log), "web 1");
    }
}
