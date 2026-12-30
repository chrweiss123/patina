// SPDX-License-Identifier: GPL-3.0-or-later
//! "Compare outputs": a card over the window with two command outputs side by side (the diff
//! is `outdiff.rs`, the application glue `outdiff_app.rs`). The header names both sources
//! (command, pane); changed lines are tinted copper, removed ones red, added ones green.
//! Switches compare without whitespace or without host names, numbers and dates, or show only
//! the differences with a few lines around them. The diff is copied as unified diff text.
//!
//! Only the first `MAX_DRAWN_ROWS` rows are drawn and each line is cut after
//! `MAX_DRAWN_CHARS` characters, so a large output does not make the window slow; the copy
//! covers every compared line. Presentation mode masks the texts like every other card (the
//! text widgets come from `present_view`); each side is masked as one text, so a find that
//! runs over several lines (the body of a private key) is masked on every row and in the copy.
//!
//! The keys: Escape closes; the arrow keys, Page Up/Down, Home and End scroll; Tab moves
//! through the switches and buttons, Enter and Space press the focused one. Nothing here
//! reaches a shell.

use crate::present_view::text;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, scrollable, Id};
use iced::{Color, Element, Length, Padding, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::i18n::{count_text, fill, tr};
use crate::outdiff::{self, Diff, Kind, Options};
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{cleantext, fonts};

/// The most rows drawn.
pub const MAX_DRAWN_ROWS: usize = 1000;
/// Characters of a line drawn before it is cut.
pub const MAX_DRAWN_CHARS: usize = 400;
/// Characters of a command shown in the header.
const COMMAND_CHARS: usize = 90;
/// Unchanged rows kept around each difference by "Only differences".
const CONTEXT: usize = 3;
/// Pixels per arrow key press, at 100 % interface size.
const LINE_STEP: f32 = 40.0;
/// Pixels per Page Up/Down, at 100 % interface size.
const PAGE_STEP: f32 = 400.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    IgnoreWhitespace(bool),
    Normalise(bool),
    OnlyChanges(bool),
    CopyUnified,
    Close,
}

/// Where one side's output came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    /// The command, on one line (empty for a selection).
    pub command: String,
    /// The pane: its host, else its name, else `#id`.
    pub pane: String,
    /// The pane's host, for "ignore host names".
    pub host: Option<String>,
    /// The text, as read (at most `outdiff_app::MAX_BYTES`).
    pub text: String,
    /// The output was longer than what was read.
    pub cut: bool,
}

impl Source {
    /// "ls -l · web-01" ("Selection · web-01" for a selection).
    pub fn label(&self) -> String {
        let command = if self.command.is_empty() {
            tr("Selection").to_owned()
        } else {
            cleantext::one_line_max(&self.command, COMMAND_CHARS)
        };
        format!("{command} · {}", cleantext::one_line_max(&self.pane, 60))
    }
}

/// A line of the view: a row of the diff, or so many unchanged rows left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Row(usize),
    Gap(usize),
}

/// The lines of the view: every row, or with `only_changes` the differing rows with `CONTEXT`
/// unchanged rows around them and gaps for the rest (nothing when the sides are equal).
pub fn lines(diff: &Diff, only_changes: bool) -> Vec<Line> {
    let rows = &diff.rows;
    if !only_changes {
        return (0..rows.len()).map(Line::Row).collect();
    }
    let mut keep = vec![false; rows.len()];
    for (index, row) in rows.iter().enumerate() {
        if row.kind != Kind::Same {
            let start = index.saturating_sub(CONTEXT);
            let end = (index + CONTEXT + 1).min(rows.len());
            keep[start..end].iter_mut().for_each(|kept| *kept = true);
        }
    }
    if !keep.contains(&true) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut gap = 0;
    for (index, kept) in keep.into_iter().enumerate() {
        if kept {
            if gap > 0 {
                out.push(Line::Gap(gap));
                gap = 0;
            }
            out.push(Line::Row(index));
        } else {
            gap += 1;
        }
    }
    if gap > 0 {
        out.push(Line::Gap(gap));
    }
    out
}

/// The open comparison.
#[derive(Debug)]
pub struct State {
    /// The marked output (left) and the one compared with it (right).
    pub sources: [Source; 2],
    pub options: Options,
    pub only_changes: bool,
    pub diff: Diff,
    /// The lines shown (see [`lines`]).
    pub lines: Vec<Line>,
    /// What the last copy did.
    pub note: Option<String>,
    pub scroll_id: Id,
    pub focus: focus::Ring,
    /// The compared lines of both sides as presentation mode shows them, for the masking of
    /// that generation (see [`masked_sides`]).
    masked: std::cell::RefCell<Option<(u64, [Vec<String>; 2])>>,
}

/// The compared lines of both sides with `mask` applied to each side as one text, so that a
/// find over several lines (a private key's body) is masked on every line. A masking that
/// changed the number of lines (it never should) masks every character instead.
pub fn masked_sides(diff: &Diff, mask: &dyn Fn(&str) -> String) -> [Vec<String>; 2] {
    let side = |lines: &[String]| -> Vec<String> {
        let masked: Vec<String> = mask(&lines.join("\n"))
            .split('\n')
            .map(str::to_owned)
            .collect();
        if masked.len() == lines.len() {
            masked
        } else {
            lines
                .iter()
                .map(|line| {
                    crate::present::MASK
                        .to_string()
                        .repeat(line.chars().count())
                })
                .collect()
        }
    };
    [side(&diff.left), side(&diff.right)]
}

/// A compared line as a cell shows it: a tab expands to the next multiple of 8 columns and
/// hidden characters are dropped, but blanks are kept as they are (indentation and inner runs
/// can be what differs), cut after `MAX_DRAWN_CHARS` characters.
pub fn cell_text(line: &str) -> String {
    cleantext::ellipsize_after(
        &cleantext::screen_line(&expand_tabs(line)).collect::<String>(),
        MAX_DRAWN_CHARS,
    )
}

/// `line` with each tab replaced by spaces up to the next multiple of 8 columns, so that a tab
/// and a single blank never look the same. Stops expanding past `MAX_DRAWN_CHARS`.
fn expand_tabs(line: &str) -> std::borrow::Cow<'_, str> {
    if !line.contains('\t') {
        return line.into();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut column = 0usize;
    for c in line.chars() {
        if c == '\t' && column <= MAX_DRAWN_CHARS {
            let width = 8 - column % 8;
            out.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            out.push(c);
            column += 1;
        }
    }
    out.into()
}

impl State {
    /// The comparison of `left` (the marked output) with `right`, every row shown.
    pub fn new(left: Source, right: Source) -> Self {
        let mut state = Self {
            sources: [left, right],
            options: Options::default(),
            only_changes: false,
            diff: Diff::default(),
            lines: Vec::new(),
            note: None,
            scroll_id: Id::unique(),
            focus: focus::Ring::default(),
            masked: std::cell::RefCell::new(None),
        };
        state.refresh();
        state
    }

    /// Compares again (after a switch changed).
    fn refresh(&mut self) {
        let [left, right] = &self.sources;
        self.diff = outdiff::diff(
            &left.text,
            &right.text,
            [left.host.as_deref(), right.host.as_deref()],
            self.options,
        );
        self.lines = lines(&self.diff, self.only_changes);
        self.note = None;
        self.masked.replace(None);
    }

    /// Line `index` of a side (`left`: the left one) as the view shows it: while presentation
    /// mode is on masked with its side as one text (cached per masking).
    fn shown_line(&self, left: bool, index: usize) -> String {
        let raw = if left {
            &self.diff.left
        } else {
            &self.diff.right
        };
        let Some(generation) = crate::present_view::generation() else {
            return raw.get(index).cloned().unwrap_or_default();
        };
        let mut cache = self.masked.borrow_mut();
        if cache.as_ref().map(|(cached, _)| *cached) != Some(generation) {
            let sides = masked_sides(&self.diff, &|text| {
                crate::present_view::shown(text).into_owned()
            });
            *cache = Some((generation, sides));
        }
        cache
            .as_ref()
            .and_then(|(_, sides)| sides[usize::from(!left)].get(index).cloned())
            .unwrap_or_default()
    }

    pub fn update(&mut self, message: &Msg) {
        match *message {
            Msg::IgnoreWhitespace(on) => {
                self.options.ignore_whitespace = on;
                self.refresh();
            }
            Msg::Normalise(on) => {
                self.options.normalise = on;
                self.refresh();
            }
            Msg::OnlyChanges(on) => {
                self.only_changes = on;
                self.lines = lines(&self.diff, on);
            }
            Msg::CopyUnified | Msg::Close => {}
        }
    }

    /// The diff as unified diff text (empty when the sides compare equal), and the note. With
    /// `masker` (presentation mode is on) it is built from the sides masked as whole texts, so
    /// a hunk that starts inside a private key is masked as well (the copy is masked again on
    /// its way to the clipboard, which leaves masked text as it is).
    pub fn unified(&mut self, masker: Option<&crate::present::Masker>) -> String {
        let labels = [self.sources[0].label(), self.sources[1].label()];
        let copied = match masker {
            Some(masker) => {
                let [left, right] = masked_sides(&self.diff, &|text| masker.text(text));
                let masked = Diff {
                    left,
                    right,
                    ..self.diff.clone()
                };
                outdiff::unified(&masked, [&labels[0], &labels[1]])
            }
            None => outdiff::unified(&self.diff, [&labels[0], &labels[1]]),
        };
        self.note = Some(if copied.is_empty() && self.partial() {
            tr("Nothing to copy: the compared parts are the same.").to_owned()
        } else if copied.is_empty() {
            tr("Nothing to copy: the outputs are the same.").to_owned()
        } else {
            tr("Copied as unified diff.").to_owned()
        });
        copied
    }

    /// Feeds a key: Escape closes the card; the scrolling keys scroll; Tab moves between the
    /// controls, Enter and Space press the focused one. The message to handle, and what to do
    /// with the iced focus or the scrolling.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        if matches!(key, Key::Named(Named::Escape)) {
            return (Some(Msg::Close), Task::none());
        }
        if let Some(task) = self.scroll_key(key, modifiers) {
            return (None, task);
        }
        let slots = focus::slots(Scope::OutDiff);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::OutDiff, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }

    fn scroll_key(&self, key: &Key, modifiers: Modifiers) -> Option<Task<Msg>> {
        use iced::widget::operation::{scroll_by, snap_to, snap_to_end, AbsoluteOffset};
        if modifiers.control() || modifiers.alt() || modifiers.logo() || modifiers.shift() {
            return None;
        }
        let Key::Named(named) = key else { return None };
        let by = |y: f32| {
            Some(scroll_by(
                self.scroll_id.clone(),
                AbsoluteOffset { x: 0.0, y },
            ))
        };
        match named {
            Named::ArrowUp => by(-dim::scaled(LINE_STEP)),
            Named::ArrowDown => by(dim::scaled(LINE_STEP)),
            Named::PageUp => by(-dim::scaled(PAGE_STEP)),
            Named::PageDown => by(dim::scaled(PAGE_STEP)),
            Named::Home => Some(snap_to(
                self.scroll_id.clone(),
                iced::widget::operation::RelativeOffset::START,
            )),
            Named::End => Some(snap_to_end(self.scroll_id.clone())),
            _ => None,
        }
    }

    /// Was only a part of the outputs compared (lines left out after the cap, lines cut, an
    /// output read only in part)? Then equal sides are not the same output.
    pub fn partial(&self) -> bool {
        self.diff.capped || self.diff.cut_lines || self.sources.iter().any(|source| source.cut)
    }

    /// How many of the shown lines are drawn.
    fn drawn(&self) -> usize {
        self.lines.len().min(MAX_DRAWN_ROWS)
    }
}

/// "2 changed · 1 added · 3 removed", or "Same output" ("Same in the compared part" when only
/// a `partial` part was compared, see [`State::partial`]).
pub fn summary(diff: &Diff, partial: bool) -> String {
    let counts = diff.counts;
    if counts.equal() && partial {
        return tr("Same in the compared part").to_owned();
    }
    if counts.equal() {
        return tr("Same output").to_owned();
    }
    let mut parts = Vec::new();
    if counts.changed > 0 {
        parts.push(fill(
            tr("{count} changed"),
            &[("count", &counts.changed.to_string())],
        ));
    }
    if counts.added > 0 {
        parts.push(fill(
            tr("{count} added"),
            &[("count", &counts.added.to_string())],
        ));
    }
    if counts.removed > 0 {
        parts.push(fill(
            tr("{count} removed"),
            &[("count", &counts.removed.to_string())],
        ));
    }
    parts.join(" · ")
}

/// What is said under the rows: caps, cut lines, the rough alignment, rows not drawn.
pub fn notes(state: &State) -> Vec<String> {
    let diff = &state.diff;
    let mut notes = Vec::new();
    if diff.capped {
        notes.push(fill(
            tr("Too large: compared the first {count} lines."),
            &[("count", &outdiff::MAX_LINES.to_string())],
        ));
    }
    if state.sources.iter().any(|source| source.cut) {
        notes.push(fill(
            tr("Only the first {mb} MB of an output were read."),
            &[(
                "mb",
                &(crate::outdiff_app::MAX_BYTES / 1_000_000).to_string(),
            )],
        ));
    }
    if diff.cut_lines {
        notes.push(fill(
            tr("Lines longer than {count} characters were cut."),
            &[("count", &outdiff::MAX_LINE_CHARS.to_string())],
        ));
    }
    if diff.rough {
        notes.push(
            tr("The outputs differ too much for an exact alignment; the differing part is paired line by line.")
                .to_owned(),
        );
    }
    if state.drawn() < state.lines.len() {
        notes.push(fill(
            tr("The first {drawn} of {count} rows are shown; the copy covers all of them."),
            &[
                ("drawn", &state.drawn().to_string()),
                ("count", &state.lines.len().to_string()),
            ],
        ));
    }
    notes
}

/// The tint of a side's cell for a row of `kind` (`left`: the left side).
fn tint(kind: Kind, left: bool) -> Option<Color> {
    let t = theme::tokens();
    match (kind, left) {
        (Kind::Same, _) => None,
        (Kind::Changed, _) => Some(t.copper_soft),
        (Kind::Removed, true) | (Kind::Added, false) => {
            Some(if left { t.live_soft } else { t.verdigris_soft })
        }
        // The empty side of an added or removed line.
        _ => Some(t.fill_faint),
    }
}

/// A line number (empty for a missing line).
fn number<'a>(line: Option<usize>) -> Element<'a, Msg> {
    text(line.map_or_else(String::new, |line| (line + 1).to_string()))
        .size(dim::font_caption())
        .font(fonts::TERMINAL_FONT)
        .color(theme::tokens().text_weak)
        .width(Length::Fixed(dim::scaled(44.0)))
        .align_x(iced::alignment::Horizontal::Right)
        .wrapping(text::Wrapping::None)
        .into()
}

/// One side of a row: the line on its tint, cut after `MAX_DRAWN_CHARS` characters.
fn cell<'a>(line: Option<String>, kind: Kind, left: bool) -> Element<'a, Msg> {
    let t = theme::tokens();
    let color = if kind == Kind::Same {
        t.text_secondary
    } else {
        t.text
    };
    let label = line.map_or_else(String::new, |line| cell_text(&line));
    let background = tint(kind, left);
    container(
        text(label)
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(color)
            .wrapping(text::Wrapping::None),
    )
    .padding([dim::scaled(1.0), dim::space_s()])
    .width(Length::Fill)
    .clip(true)
    .style(move |_| container::Style {
        background: background.map(Into::into),
        ..container::Style::default()
    })
    .into()
}

fn diff_row<'a>(state: &'a State, line: Line) -> Element<'a, Msg> {
    let index = match line {
        Line::Row(index) => index,
        Line::Gap(count) => {
            return container(
                text(count_text(
                    count,
                    "⋯ 1 unchanged line",
                    "⋯ {count} unchanged lines",
                ))
                .size(dim::font_caption())
                .color(theme::tokens().text_weak),
            )
            .padding([dim::space_xxs(), dim::space_s()])
            .width(Length::Fill)
            .center_x(Length::Fill)
            .into();
        }
    };
    let diff = &state.diff;
    let r = diff.rows[index];
    row![
        number(r.left),
        cell(r.left.map(|i| state.shown_line(true, i)), r.kind, true),
        number(r.right),
        cell(r.right.map(|i| state.shown_line(false, i)), r.kind, false),
    ]
    .spacing(dim::space_xs())
    .into()
}

fn toggle<'a>(on: bool, label: &str, message: Msg) -> Element<'a, Msg> {
    let content = iced::widget::button(
        row![
            overlay::checkbox_mark(on),
            text(label.to_owned()).size(dim::font_small())
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center),
    )
    .padding([dim::space_xs(), dim::space_s()])
    .on_press(message.clone())
    .style(theme::button_style_with_radius(
        ButtonKind::Ghost,
        dim::radius_button(),
    ));
    focus::control(content, Spec::press(Some(message)), dim::radius_button())
}

fn button<'a>(label: &str, kind: ButtonKind, message: Msg) -> Element<'a, Msg> {
    focus::control(
        overlay::action(label.to_owned(), kind, Some(message.clone())),
        Spec::press(Some(message)),
        dim::radius_button_large(),
    )
}

/// The heading of one side: which side, the command and the pane.
fn side_heading<'a>(side: &str, source: &Source, tint: Color) -> Element<'a, Msg> {
    let t = theme::tokens();
    container(
        column![
            text(side.to_owned())
                .size(dim::font_caption())
                .font(fonts::UI_SEMIBOLD)
                .color(t.text_tertiary),
            text(source.label())
                .size(dim::font_small())
                .font(fonts::TERMINAL_FONT)
                .color(t.text)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(dim::scaled(2.0)),
    )
    .padding([dim::space_xs(), dim::space_s()])
    .width(Length::Fill)
    .clip(true)
    .style(move |_| container::Style {
        background: Some(tint.into()),
        border: iced::Border {
            radius: dim::radius_small().into(),
            ..iced::Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

fn panel<'a>(state: &'a State, width: f32, list_height: f32, anim: f32) -> Element<'a, Msg> {
    let content = focus::scoped(Scope::OutDiff, state.focus.shown(), || {
        let t = theme::tokens();
        let kind = if state.diff.counts.equal() {
            PillKind::Neutral
        } else {
            PillKind::Live
        };
        let head = row![
            overlay::title_sized(tr("Compare outputs"), dim::font_title()),
            overlay::pill(&summary(&state.diff, state.partial()), kind),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        let sides = row![
            side_heading(tr("Marked"), &state.sources[0], t.live_soft),
            side_heading(tr("Compared with"), &state.sources[1], t.verdigris_soft),
        ]
        .spacing(dim::space_s());
        let switches = row![
            toggle(
                state.options.ignore_whitespace,
                tr("Ignore whitespace"),
                Msg::IgnoreWhitespace(!state.options.ignore_whitespace),
            ),
            toggle(
                state.options.normalise,
                tr("Ignore host names, numbers and dates"),
                Msg::Normalise(!state.options.normalise),
            ),
            toggle(
                state.only_changes,
                tr("Only differences"),
                Msg::OnlyChanges(!state.only_changes),
            ),
        ]
        .spacing(dim::space_s())
        .wrap();
        let drawn = state.drawn();
        let rows: Element<'a, Msg> = if state.lines.is_empty() {
            overlay::hint(if state.diff.rows.is_empty() {
                tr("Both outputs are empty.")
            } else if state.partial() {
                tr("The compared parts are the same.")
            } else {
                tr("The outputs are the same.")
            })
        } else {
            column(
                state.lines[..drawn]
                    .iter()
                    .map(|line| diff_row(state, *line)),
            )
            .spacing(dim::scaled(1.0))
            .into()
        };
        let list = scrollable(container(rows).padding(Padding {
            right: dim::space_l(),
            ..Padding::ZERO
        }))
        .direction(iced::widget::scrollable::Direction::Vertical(
            theme::scrollbar(),
        ))
        .style(theme::scrollbar_style)
        .id(state.scroll_id.clone())
        .width(Length::Fill);
        let list = overlay::inset(list)
            .padding(dim::space_s())
            .width(Length::Fill)
            .max_height(list_height);
        let mut body = column![head, sides, switches, list].spacing(dim::space_m());
        for note in notes(state) {
            body = body.push(overlay::hint(note));
        }
        let mut buttons = row![overlay::key_hint("Esc", tr("close"))]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        if let Some(note) = &state.note {
            buttons = buttons.push(
                text(note.clone())
                    .size(dim::font_small())
                    .color(t.text_secondary),
            );
        }
        buttons = buttons
            .push(iced::widget::space::horizontal())
            .push(button(
                tr("Copy as unified diff"),
                ButtonKind::Secondary,
                Msg::CopyUnified,
            ))
            .push(button(tr("Close"), ButtonKind::Primary, Msg::Close));
        column![body, buttons].spacing(dim::scaled(18.0))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// The modal card over the whole window.
pub fn view(state: &State, anim: f32) -> Element<'_, Msg> {
    responsive(move |window| {
        let width = dim::scaled(1200.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let list_height = (window.height - dim::scaled(2.0 * 40.0 + 300.0)).max(dim::scaled(120.0));
        overlay::modal(
            panel(state, width, list_height, anim),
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
    use crate::i18n::{set_language, Lang};

    fn source(command: &str, text: &str) -> Source {
        Source {
            command: command.to_owned(),
            pane: "web-01".to_owned(),
            host: Some("web-01".to_owned()),
            text: text.to_owned(),
            cut: false,
        }
    }

    fn numbered(skip: usize, change: usize) -> String {
        (0..30)
            .filter(|i| *i != skip)
            .map(|i| {
                if i == change {
                    "changed\n".to_owned()
                } else {
                    format!("{i}\n")
                }
            })
            .collect()
    }

    #[test]
    fn only_differences_keeps_context_and_counts_gaps() {
        let state = State::new(
            source("a", &numbered(99, 99)),
            source("b", &numbered(20, 5)),
        );
        assert_eq!(state.lines.len(), state.diff.rows.len());
        let shown = lines(&state.diff, true);
        // Rows 2..=8 around the change at 5, the removal at 20 with 17..=23.
        assert_eq!(shown[0], Line::Gap(2));
        assert_eq!(shown[1], Line::Row(2));
        assert_eq!(shown[8], Line::Gap(8));
        assert_eq!(shown[9], Line::Row(17));
        assert_eq!(*shown.last().unwrap(), Line::Gap(6));
        // Equal sides: nothing to show.
        let state = State::new(source("a", "x\ny"), source("b", "x\ny"));
        assert!(lines(&state.diff, true).is_empty());
        assert_eq!(lines(&state.diff, false).len(), 2);
    }

    #[test]
    fn switches_compare_again() {
        let mut state = State::new(source("a", "a  b\nc"), source("b", "a b\nc"));
        assert_eq!(state.diff.counts.changed, 1);
        state.update(&Msg::IgnoreWhitespace(true));
        assert!(state.diff.counts.equal());
        state.update(&Msg::OnlyChanges(true));
        assert!(state.lines.is_empty());
        state.update(&Msg::IgnoreWhitespace(false));
        assert_eq!(state.lines.len(), 2);
        // Host names, numbers and dates.
        let mut state = State::new(
            source("uptime", "web-01 up 3 days"),
            Source {
                host: Some("web-02".to_owned()),
                ..source("uptime", "web-02 up 9 days")
            },
        );
        assert!(!state.diff.counts.equal());
        state.update(&Msg::Normalise(true));
        assert!(state.diff.counts.equal());
    }

    #[test]
    fn copy_and_summary() {
        set_language(Lang::En);
        let mut state = State::new(source("ls", "a\nb"), source("ls -a", "a\nc\nd"));
        assert_eq!(summary(&state.diff, false), "1 changed · 1 added");
        let copied = state.unified(None);
        assert!(copied.starts_with("--- ls · web-01\n+++ ls -a · web-01\n@@"));
        assert!(copied.contains("-b\n+c\n+d\n"));
        assert_eq!(state.note.as_deref(), Some("Copied as unified diff."));
        let mut same = State::new(source("ls", "a"), source("", "a"));
        assert_eq!(summary(&same.diff, same.partial()), "Same output");
        assert_eq!(same.unified(None), "");
        assert_eq!(same.sources[1].label(), "Selection · web-01");
    }

    #[test]
    fn notes_name_the_caps() {
        set_language(Lang::En);
        let big: String = (0..outdiff::MAX_LINES + 1)
            .map(|i| format!("{i}\n"))
            .collect();
        let state = State::new(
            Source {
                cut: true,
                ..source("a", &big)
            },
            source("b", "x"),
        );
        let notes = notes(&state);
        assert!(
            notes[0].contains("compared the first 5000 lines"),
            "{notes:?}"
        );
        assert!(notes.iter().any(|note| note.contains("MB")));
        assert!(notes.iter().any(|note| note.contains("rows are shown")));
    }

    #[test]
    fn equal_after_the_cap_is_only_the_same_in_the_compared_part() {
        set_language(Lang::En);
        let head: String = (0..outdiff::MAX_LINES).map(|i| format!("{i}\n")).collect();
        let mut state = State::new(
            source("a", &format!("{head}tail one\n")),
            source("b", &format!("{head}tail two\n")),
        );
        assert!(state.diff.counts.equal() && state.partial());
        assert_eq!(
            summary(&state.diff, state.partial()),
            "Same in the compared part"
        );
        assert_eq!(state.unified(None), "");
        assert_eq!(
            state.note.as_deref(),
            Some("Nothing to copy: the compared parts are the same.")
        );
        // An output read only in part counts as well.
        let cut = State::new(
            Source {
                cut: true,
                ..source("a", "x")
            },
            source("b", "x"),
        );
        assert!(cut.partial());
        let whole = State::new(source("a", "x"), source("b", "x"));
        assert!(!whole.partial());
    }

    #[test]
    fn cells_keep_blanks_and_drop_hidden_characters() {
        assert_eq!(cell_text("  indented"), "  indented");
        assert_eq!(cell_text("a  b"), "a  b");
        assert_ne!(cell_text("a  b"), cell_text("a b"));
        assert_eq!(cell_text("\tx\u{202e}y\u{7}"), "        xy");
        assert_eq!(cell_text("ab\tc"), "ab      c");
        assert_ne!(cell_text("a\tb"), cell_text("a b"));
        let long = "x".repeat(MAX_DRAWN_CHARS + 10);
        assert_eq!(cell_text(&long).chars().count(), MAX_DRAWN_CHARS + 1);
    }

    const KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ\nQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFB\nc2VjcmV0c2VjcmV0c2VjcmV0c2VjcmV0c2VjcmV0c2Vj\n-----END OPENSSH PRIVATE KEY-----\n";

    #[test]
    fn presentation_mode_masks_every_line_of_a_key_in_the_cells() {
        use crate::modules::case::evidence::redact::Category;
        let masker = crate::present::Masker::new(&Category::ALL, &[], vec![], vec![]);
        let state = State::new(source("cat a", KEY), source("cat b", "other\n"));
        crate::present_view::set(Some(std::rc::Rc::new(masker)));
        let shown: Vec<String> = (0..state.diff.left.len())
            .map(|index| state.shown_line(true, index))
            .collect();
        // Again from the cache.
        let again = state.shown_line(true, 2);
        crate::present_view::set(None);
        for body in ["b3BlbnNz", "QUFBQUFB", "c2VjcmV0"] {
            assert!(shown.iter().all(|line| !line.contains(body)), "{shown:?}");
        }
        assert!(!again.contains("QUFB"));
        assert_eq!(shown.len(), state.diff.left.len());
        // Off: the lines as they are.
        assert_eq!(state.shown_line(true, 1), state.diff.left[1]);
    }

    #[test]
    fn the_copy_masks_a_hunk_that_starts_inside_a_key() {
        use crate::modules::case::evidence::redact::Category;
        let masker = crate::present::Masker::new(&Category::ALL, &[], vec![], vec![]);
        // Eight key lines before the change, so the hunk's context starts past the BEGIN line.
        let body: String = (0..8)
            .map(|i| format!("QUFBQUFBQUFBQUFBQUFBQUFBQUFB{i}\n"))
            .collect();
        let left = format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{body}c2VjcmV0c2VjcmV0AAAA\n-----END OPENSSH PRIVATE KEY-----\n");
        let right = format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{body}c2VjcmV0c2VjcmV0BBBB\n-----END OPENSSH PRIVATE KEY-----\n");
        let mut state = State::new(source("cat a", &left), source("cat b", &right));
        let plain = state.unified(None);
        assert!(plain.contains("c2VjcmV0") && !plain.contains("BEGIN"));
        let masked = state.unified(Some(&masker));
        assert!(masked.contains("@@"), "{masked}");
        for body in ["QUFBQUFB", "c2VjcmV0"] {
            assert!(!masked.contains(body), "{masked}");
            // Masking it once more on the way to the clipboard does not bring anything back.
            assert!(!masker.text(&masked).contains(body));
        }
    }

    #[test]
    fn keys() {
        let mut state = State::new(source("a", "x"), source("b", "y"));
        let (message, _) = state.key(&Key::Named(Named::Escape), Modifiers::empty());
        assert_eq!(message, Some(Msg::Close));
        let (message, _) = state.key(&Key::Named(Named::PageDown), Modifiers::empty());
        assert_eq!(message, None);
    }
}
