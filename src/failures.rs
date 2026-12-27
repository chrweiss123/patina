// SPDX-License-Identifier: GPL-3.0-or-later
//! Failed host connections: every pane started for a host whose program ended with an exit
//! code other than 0 or by a signal, or whose (re)connect could not start, with the last lines
//! it showed. The list is app-wide, kept in memory only (screen lines may be sensitive) and
//! bounded (`MAX_ENTRIES` entries of at most `TAIL_LINES` × `TAIL_CHARS` characters).
//!
//! A normal logout (exit code 0) and a connection the user ended ("Disconnect all") are not
//! failures.
//!
//! The overview (`view`, "Failed connections" in the palette and the tab menu) lists them, the
//! newest first, with what each pane does now: "Go to pane" shows it wherever it is, "Reconnect"
//! connects an ended one again (the command is built and validated again, see
//! `App::connect_pane`). Everything shown is plain text: the tail and the error are cleaned
//! when they are recorded, and nothing in a row is a link.

use crate::present_view::text;
use std::collections::VecDeque;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, scrollable, Id};
use iced::{Element, Length};

use crate::focus::{self, Scope, Spec};
use crate::fonts;
use crate::group::GroupId;
use crate::i18n::{fill, tr};
use crate::overlay::{self, CardKind, Place};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Failures kept; the oldest goes when a new one comes.
pub const MAX_ENTRIES: usize = 50;
/// Lines of a pane's output kept per failure (the last ones).
pub const TAIL_LINES: usize = 5;
/// Characters kept of each of those lines.
pub const TAIL_CHARS: usize = 200;
/// Characters kept of the error of a connection that could not start.
pub const ERROR_CHARS: usize = 200;

/// How a failed connection ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// The program ended with this exit code (never 0).
    Code(i32),
    /// The program was ended by a signal, or its status is not known.
    Signal,
    /// The connection could not start; the error, printable and short.
    NotStarted(String),
}

impl End {
    /// How the program ended, from the exit code alacritty reported: `None` for an exit code
    /// of 0 (not a failure).
    pub fn from_code(code: Option<i32>) -> Option<Self> {
        match code {
            Some(0) => None,
            Some(code) => Some(Self::Code(code)),
            None => Some(Self::Signal),
        }
    }

    /// A connection that could not start, with its error (made printable and cut).
    pub fn not_started(error: &str) -> Self {
        Self::NotStarted(crate::hosts::printable_max(error, ERROR_CHARS))
    }
}

/// One failed connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// When it ended (seconds since the epoch).
    pub at: u64,
    pub pane: PaneId,
    /// `user@host` (or the host) it connected to, printable.
    pub target: String,
    pub end: End,
    /// The last lines the pane showed (see `clean_tail`), top to bottom.
    pub tail: Vec<String>,
    /// The host group of the pane's tab then: its id and name.
    pub group: Option<(GroupId, String)>,
}

/// The failures, oldest first.
#[derive(Debug, Default)]
pub struct Failures {
    entries: VecDeque<Failure>,
}

impl Failures {
    /// Adds a failure; beyond `MAX_ENTRIES` the oldest one goes.
    pub fn record(&mut self, failure: Failure) {
        self.entries.push_back(failure);
        while self.entries.len() > MAX_ENTRIES {
            self.entries.pop_front();
        }
    }

    /// The pane's output has been read to its end now: its newest failure gets these lines
    /// (the last line, such as "Connection refused", can come after the exit code). Nothing
    /// changes without a failure of the pane, or when `tail` is empty.
    pub fn refresh_tail(&mut self, pane: PaneId, tail: Vec<String>) {
        if tail.is_empty() {
            return;
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|entry| entry.pane == pane)
        {
            entry.tail = tail;
        }
    }

    /// The failures, newest first; only those of the group `group` when one is given.
    pub fn newest_first(&self, group: Option<GroupId>) -> impl Iterator<Item = &Failure> {
        self.entries
            .iter()
            .rev()
            .filter(move |entry| listed(entry, group))
    }

    /// Forgets the failures `newest_first(group)` lists.
    pub fn clear(&mut self, group: Option<GroupId>) {
        self.entries.retain(|entry| !listed(entry, group));
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// The last lines of a terminal made safe to show: control and invisible characters dropped
/// (tabs become a space), blanks at the end of a line trimmed, each line cut to `TAIL_CHARS`
/// characters. Of what is left, the last `TAIL_LINES` lines up to the last one with text are
/// kept, without blank lines at their start.
pub fn clean_tail(lines: impl IntoIterator<Item = String>) -> Vec<String> {
    let cleaned: Vec<String> = lines
        .into_iter()
        .map(|line| {
            let text: String = crate::cleantext::screen_line(&line)
                .take(TAIL_CHARS)
                .collect();
            text.trim_end().to_owned()
        })
        .collect();
    let Some(last) = cleaned.iter().rposition(|line| !line.is_empty()) else {
        return Vec::new();
    };
    let window = &cleaned[(last + 1).saturating_sub(TAIL_LINES)..=last];
    let first = window.iter().position(|line| !line.is_empty()).unwrap_or(0);
    window[first..].to_vec()
}

// ---------------------------------------------------------------------------
// The overview
// ---------------------------------------------------------------------------

/// What the pane of a failure does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneState {
    /// Ended or disconnected: it can connect again.
    Stopped,
    /// Connected again.
    Running,
    /// Closed.
    Gone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Close,
    /// Lift the filter by group.
    ShowAll,
    /// Show the pane (its window, tab and place) with the focus.
    GoTo(PaneId),
    Reconnect(PaneId),
    /// Connect every listed pane that is not running again.
    ReconnectEnded,
    /// Forget the listed failures.
    Clear,
}

/// The open overview.
#[derive(Debug)]
pub struct State {
    /// Only the failures of this host group (id and name), else all.
    pub group: Option<(GroupId, String)>,
    pub scroll_id: Id,
    /// The buttons; the ring is shown after a key press.
    pub focus: focus::Ring,
}

impl State {
    /// The overview of the group `group`, or of all failures. No button has the keyboard focus
    /// until Tab gives it to one.
    pub fn new(group: Option<(GroupId, String)>) -> Self {
        Self {
            group,
            scroll_id: Id::unique(),
            focus: focus::Ring::default(),
        }
    }

    /// The group whose failures are listed.
    pub fn filter(&self) -> Option<GroupId> {
        self.group.as_ref().map(|(id, _)| *id)
    }
}

/// How a failure ended, for its row.
pub fn end_text(end: &End) -> String {
    match end {
        End::Code(code) => fill(tr("exit code {code}"), &[("code", &code.to_string())]),
        End::Signal => tr("ended by a signal").to_owned(),
        End::NotStarted(error) => fill(tr("could not start: {error}"), &[("error", error)]),
    }
}

/// The title of the card.
pub fn title(state: &State) -> String {
    match &state.group {
        Some((_, name)) => fill(
            tr("Failed connections – {group}"),
            &[("group", &crate::cleantext::one_line(name))],
        ),
        None => tr("Failed connections").to_owned(),
    }
}

/// One row of the overview: a failure and what its pane does now.
pub type Row<'a> = (&'a Failure, PaneState);

/// The keys of the open overview: Escape closes it, and so does Enter until Tab gave a button
/// the focus; Tab moves between the buttons, Enter and Space press the focused one. None of
/// them reaches a shell.
pub fn key(state: &mut State, key: &Key, modifiers: Modifiers) -> Option<Msg> {
    if matches!(key, Key::Named(Named::Escape))
        || (matches!(key, Key::Named(Named::Enter)) && state.focus.current().is_none())
    {
        return Some(Msg::Close);
    }
    focus::card_key(
        &mut state.focus,
        Scope::Failures,
        key,
        modifiers,
        (Named::Enter, Msg::Close),
    )
}

/// A line of what the pane showed last (plain text, see `clean_tail`). It wraps at word
/// boundaries; only a single word longer than the card (a path) breaks inside.
fn tail_line<'a>(line: &str) -> Element<'a, Msg> {
    text(line.to_owned())
        .wrapping(text::Wrapping::WordOrGlyph)
        .size(dim::font_small())
        .font(fonts::TERMINAL_FONT)
        .color(theme::tokens().text_tertiary)
        .into()
}

fn row_view<'a>(failure: &Failure, pane: PaneState) -> Element<'a, Msg> {
    let t = theme::tokens();
    let at = crate::clock::fmt_hms(failure.at, crate::clock::local_offset(failure.at));
    let mut head = row![
        text(failure.target.clone())
            .size(dim::font_ui())
            .font(fonts::TERMINAL_FONT)
            .color(t.text),
        text(end_text(&failure.end))
            .size(dim::font_small())
            .color(t.copper_text),
        text(at).size(dim::font_small()).color(t.text_weak),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    if let Some((_, name)) = &failure.group {
        head = head.push(overlay::tag(
            crate::cleantext::one_line(name),
            PillKind::Neutral,
        ));
    }
    let tail = failure.tail.iter().map(|line| tail_line(line));
    let body = column![head, column(tail)]
        .spacing(dim::space_xs())
        .width(Length::Fill);
    let radius = dim::radius_button();
    let go = |kind| {
        focus::control(
            overlay::compact_action(tr("Go to pane"), kind, Some(Msg::GoTo(failure.pane))),
            Spec::press(Some(Msg::GoTo(failure.pane))),
            radius,
        )
    };
    let side: Element<'a, Msg> = match pane {
        PaneState::Stopped => row![
            go(ButtonKind::Secondary),
            focus::control(
                overlay::compact_action(
                    tr("Reconnect"),
                    ButtonKind::Primary,
                    Some(Msg::Reconnect(failure.pane))
                ),
                Spec::press(Some(Msg::Reconnect(failure.pane))),
                radius
            ),
        ]
        .spacing(dim::space_s())
        .into(),
        PaneState::Running => row![
            overlay::tag(tr("Connected again"), PillKind::Verdigris),
            go(ButtonKind::Secondary),
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center)
        .into(),
        PaneState::Gone => overlay::tag(tr("Pane closed"), PillKind::Neutral),
    };
    overlay::inset(
        row![body, side]
            .spacing(dim::space_l())
            .align_y(iced::Alignment::Center),
    )
    .padding([dim::space_m(), dim::space_l()])
    .width(Length::Fill)
    .into()
}

fn panel<'a>(
    rows: &[Row<'_>],
    state: &State,
    width: f32,
    list_height: f32,
    anim: f32,
    shown: Option<usize>,
) -> Element<'a, Msg> {
    let radius = dim::radius_button_large();
    let content = focus::scoped(Scope::Failures, shown, || {
        let mut header = row![overlay::title_sized(title(state), dim::font_title())]
            .spacing(dim::space_l())
            .align_y(iced::Alignment::Center);
        if state.group.is_some() {
            header = header
                .push(iced::widget::space::horizontal())
                .push(focus::control(
                    overlay::compact_action(
                        tr("Show all groups"),
                        ButtonKind::Ghost,
                        Some(Msg::ShowAll),
                    ),
                    Spec::press(Some(Msg::ShowAll)),
                    dim::radius_button(),
                ));
        }
        let header = column![
            header,
            overlay::hint(tr("Kept while Patina runs, never saved."))
        ]
        .spacing(dim::space_xs());
        let list: Element<'a, Msg> = if rows.is_empty() {
            overlay::hint(tr("No failed connections."))
        } else {
            let list = column(rows.iter().map(|(failure, pane)| row_view(failure, *pane)))
                .spacing(dim::space_s());
            let list = scrollable(
                container(list)
                    .padding(iced::Padding {
                        right: dim::space_xl(),
                        ..iced::Padding::ZERO
                    })
                    .width(Length::Fill),
            )
            .direction(theme::scroll_vertical())
            .id(state.scroll_id.clone());
            container(list).max_height(list_height).into()
        };
        let mut buttons = row![
            overlay::key_hint("Esc", tr("close")),
            iced::widget::space::horizontal()
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        if rows.iter().any(|(_, pane)| *pane == PaneState::Stopped) {
            buttons = buttons.push(focus::control(
                overlay::action(
                    tr("Reconnect all ended"),
                    ButtonKind::Secondary,
                    Some(Msg::ReconnectEnded),
                ),
                Spec::press(Some(Msg::ReconnectEnded)),
                radius,
            ));
        }
        if !rows.is_empty() {
            buttons = buttons.push(focus::control(
                overlay::action(
                    tr("Clear the list"),
                    ButtonKind::Secondary,
                    Some(Msg::Clear),
                ),
                Spec::press(Some(Msg::Clear)),
                radius,
            ));
        }
        buttons = buttons.push(focus::control(
            overlay::action(tr("Close"), ButtonKind::Primary, Some(Msg::Close)),
            Spec::press(Some(Msg::Close)),
            radius,
        ));
        column![header, list, buttons].spacing(dim::scaled(18.0))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// The modal card over the whole window. `rows`: the listed failures, newest first.
pub fn view<'a>(
    rows: Vec<Row<'a>>,
    state: &'a State,
    anim: f32,
    shown: Option<usize>,
) -> Element<'a, Msg> {
    responsive(move |window| {
        let width = dim::scaled(640.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let list_height = (window.height - dim::scaled(2.0 * 40.0 + 190.0)).max(dim::scaled(80.0));
        overlay::modal(
            panel(&rows, state, width, list_height, anim, shown),
            Place::Center,
            Some(Msg::Close),
            anim,
        )
    })
    .into()
}

/// Whether `newest_first(group)` lists `entry`: every failure for `None`, else only those of
/// that group.
fn listed(entry: &Failure, group: Option<GroupId>) -> bool {
    group.is_none_or(|group| entry.group.as_ref().is_some_and(|(id, _)| *id == group))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(pane: PaneId, group: Option<GroupId>) -> Failure {
        Failure {
            at: 1_766_500_000,
            pane,
            target: format!("admin@web{pane}"),
            end: End::Code(255),
            tail: vec!["ssh: connect to host web port 22: Connection refused".to_owned()],
            group: group.map(|id| (id, format!("group {id}"))),
        }
    }

    #[test]
    fn exit_codes_other_than_zero_and_signals_are_failures() {
        assert_eq!(End::from_code(Some(0)), None);
        assert_eq!(End::from_code(Some(255)), Some(End::Code(255)));
        assert_eq!(End::from_code(Some(1)), Some(End::Code(1)));
        assert_eq!(End::from_code(None), Some(End::Signal));
        let long = format!("bad\u{1b}[31m {}", "x".repeat(400));
        let End::NotStarted(error) = End::not_started(&long) else {
            panic!("not started");
        };
        assert!(!error.contains('\u{1b}'), "{error}");
        assert!(error.chars().count() <= ERROR_CHARS + 1, "{error}");
    }

    #[test]
    fn the_list_keeps_the_newest_entries() {
        let mut failures = Failures::default();
        assert!(failures.is_empty());
        for pane in 1..=(MAX_ENTRIES as u64 + 7) {
            failures.record(failure(pane, None));
        }
        assert_eq!(failures.len(), MAX_ENTRIES);
        let panes: Vec<PaneId> = failures
            .newest_first(None)
            .map(|entry| entry.pane)
            .collect();
        assert_eq!(panes.first(), Some(&(MAX_ENTRIES as u64 + 7)));
        assert_eq!(panes.last(), Some(&8), "the oldest ones are gone");
        failures.clear(None);
        assert!(failures.is_empty());
    }

    #[test]
    fn clearing_a_group_keeps_the_other_failures() {
        let mut failures = Failures::default();
        failures.record(failure(1, Some(7)));
        failures.record(failure(2, None));
        failures.record(failure(3, Some(8)));
        failures.record(failure(4, Some(7)));
        failures.clear(Some(7));
        let left: Vec<PaneId> = failures
            .newest_first(None)
            .map(|entry| entry.pane)
            .collect();
        assert_eq!(left, [3, 2]);
        failures.clear(Some(9));
        assert_eq!(failures.len(), 2);
        failures.clear(None);
        assert!(failures.is_empty());
    }

    #[test]
    fn rows_say_how_the_connection_ended() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(end_text(&End::Code(255)), "exit code 255");
        assert_eq!(end_text(&End::Signal), "ended by a signal");
        assert_eq!(
            end_text(&End::NotStarted("Invalid host name".into())),
            "could not start: Invalid host name"
        );
        assert_eq!(title(&State::new(None)), "Failed connections");
        let state = State::new(Some((7, "dns\nlive".to_owned())));
        assert_eq!(state.filter(), Some(7));
        assert_eq!(title(&state), "Failed connections – dns live");
        crate::i18n::set_language(crate::i18n::Lang::De);
        assert!(end_text(&End::Code(3)).contains('3'));
        assert_ne!(title(&State::new(None)), "Failed connections");
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn escape_and_enter_close_the_overview() {
        let mut state = State::new(None);
        let press = |state: &mut State, named| key(state, &Key::Named(named), Modifiers::empty());
        assert_eq!(press(&mut state, Named::Escape), Some(Msg::Close));
        assert_eq!(press(&mut state, Named::Enter), Some(Msg::Close));
        assert_eq!(press(&mut state, Named::ArrowDown), None);
    }

    #[test]
    fn the_overview_builds_in_every_scheme() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let mut not_started = failure(3, None);
        not_started.end = End::NotStarted("Invalid host name".into());
        not_started.tail.clear();
        let entries = [failure(1, Some(7)), failure(2, None), not_started];
        let rows: Vec<Row<'_>> = entries
            .iter()
            .zip([PaneState::Stopped, PaneState::Running, PaneState::Gone])
            .collect();
        let all = State::new(None);
        let group = State::new(Some((7, "group 7".into())));
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            for scale in [70, 200] {
                dim::with_ui_scale(scale, || {
                    let _ = view(rows.clone(), &all, 1.0, Some(2));
                    let _ = view(rows[..1].to_vec(), &group, 0.5, None);
                    let _ = view(Vec::new(), &all, 1.0, None);
                    let _ = panel(&rows, &group, 600.0, 300.0, 1.0, Some(0));
                    let _ = panel(&[], &all, 200.0, 80.0, 1.0, None);
                });
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
    }

    #[test]
    fn the_list_can_be_filtered_by_group() {
        let mut failures = Failures::default();
        failures.record(failure(1, Some(7)));
        failures.record(failure(2, None));
        failures.record(failure(3, Some(8)));
        failures.record(failure(4, Some(7)));
        let of = |group| -> Vec<PaneId> {
            failures
                .newest_first(group)
                .map(|entry| entry.pane)
                .collect()
        };
        assert_eq!(of(None), [4, 3, 2, 1]);
        assert_eq!(of(Some(7)), [4, 1]);
        assert_eq!(of(Some(8)), [3]);
        assert!(of(Some(9)).is_empty());
    }

    #[test]
    fn the_newest_failure_of_a_pane_gets_the_later_lines() {
        let mut failures = Failures::default();
        failures.record(failure(1, None));
        failures.record(failure(2, None));
        failures.record(failure(1, None));
        failures.refresh_tail(1, vec!["Connection closed.".to_owned()]);
        let tails: Vec<(PaneId, Vec<String>)> = failures
            .newest_first(None)
            .map(|entry| (entry.pane, entry.tail.clone()))
            .collect();
        assert_eq!(tails[0], (1, vec!["Connection closed.".to_owned()]));
        assert_ne!(tails[1].1, tails[0].1, "other panes stay");
        assert_ne!(
            tails[2].1, tails[0].1,
            "the older failure of the pane stays"
        );
        // Nothing to refresh: an empty tail or a pane without a failure.
        failures.refresh_tail(1, Vec::new());
        failures.refresh_tail(9, vec!["x".to_owned()]);
        assert_eq!(
            failures.newest_first(None).next().unwrap().tail,
            ["Connection closed."]
        );
    }

    #[test]
    fn tails_are_cleaned_and_bounded() {
        let lines = [
            "",
            "   ",
            "one\u{202e}gpj.exe\u{7}",
            "two\twith tab   ",
            "",
            "three\u{200b}",
            "  ",
        ]
        .map(str::to_owned);
        assert_eq!(
            clean_tail(lines),
            ["onegpj.exe", "two with tab", "", "three"]
        );
        // The last lines with text; a blank line at the start of them is left out.
        let lines = ["a", "b", "", "c", "d", "e", "f", ""].map(str::to_owned);
        assert_eq!(clean_tail(lines), ["c", "d", "e", "f"]);
        let lines = ["a", "b", "c", "d", "e", "f", "g"].map(str::to_owned);
        assert_eq!(clean_tail(lines), ["c", "d", "e", "f", "g"]);
        let long = clean_tail(["y".repeat(TAIL_CHARS * 3)]);
        assert_eq!(long[0].chars().count(), TAIL_CHARS);
        assert!(clean_tail(["", " ", "\u{1b}"].map(str::to_owned)).is_empty());
        assert!(clean_tail(Vec::<String>::new()).is_empty());
        assert_eq!(clean_tail(["x".to_owned()]), ["x"]);
    }
}
