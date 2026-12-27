// SPDX-License-Identifier: GPL-3.0-or-later
//! The card of watch mode (see `watch.rs`): first the form that starts a watch (command,
//! interval, "Stop when a run fails", the confirmation for a live host), then, while a watch
//! exists, its runs: the output of one run with what changed since the run before
//! highlighted, and the buttons to step through the history and to stop.
//!
//! The card only collects answers and shows state. Starting, stopping and the runs themselves
//! are the app's business (`watch_app.rs`).
//!
//! Keys: Enter in a field starts, Escape closes, Tab and Shift+Tab move between the controls;
//! over the runs, Left and Right (or Page Up and Page Down) step to the older and newer runs.

use crate::present_view::{span, text, text_input};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, rich_text, row, scrollable, space};
use iced::{Element, Length, Task};

use crate::clock::ClockZone;
use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::i18n::{count_text, fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::watch::{self, LineMark, Run, Watch};

/// Lines of a run the card shows; the rest is left out (with a note).
pub const MAX_SHOWN_LINES: usize = 500;
/// Characters of a line the card shows.
const MAX_SHOWN_CHARS: usize = 400;

/// The id of the command field (it gets the text cursor when the form opens).
pub const COMMAND_FIELD: &str = "watch-command";
const INTERVAL_FIELD: &str = "watch-interval";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Command(String),
    Interval(String),
    StopOnError(bool),
    ConfirmLive(bool),
    Start,
    /// Show the run before / after the one shown; the newest.
    Older,
    Newer,
    Newest,
    Stop,
    Close,
}

/// The live host the pane is on, for the form's confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveNote {
    pub host: String,
    /// The rule of the live host guard the command matches, if any.
    pub rule: Option<String>,
}

/// The form that starts a watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub command: String,
    pub interval: String,
    pub stop_on_error: bool,
    /// The pane is on a live host: the start needs `confirm_live`.
    pub live: Option<LiveNote>,
    pub confirm_live: bool,
    /// The pane showed command marks of the shell integration.
    pub marks: bool,
}

impl Setup {
    /// Why it cannot start now (English, for `tr`), if it cannot.
    pub fn problem(&self) -> Option<&'static str> {
        if !self.marks {
            return Some("Watch mode needs the shell integration in this pane: without its command marks Patina cannot tell where a run ends.");
        }
        if let Err(problem) = watch::clean_command(&self.command) {
            return Some(problem.text());
        }
        if watch::parse_interval(&self.interval).is_none() {
            return Some("The interval is a whole number of seconds from 1 to 3600.");
        }
        if self.live.is_some() && !self.confirm_live {
            return Some("Confirm that the command may run on the live host.");
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Setup(Setup),
    /// The runs; `shown`: the number of the run shown (`None`: always the newest).
    Runs {
        shown: Option<u64>,
    },
}

/// The open card.
#[derive(Clone, Debug)]
pub struct State {
    pub pane: PaneId,
    pub mode: Mode,
    pub focus: focus::Ring,
}

impl State {
    pub fn setup(pane: PaneId, setup: Setup) -> Self {
        Self {
            pane,
            mode: Mode::Setup(setup),
            focus: focus::Ring::starting_at(0),
        }
    }

    pub fn runs(pane: PaneId) -> Self {
        Self {
            pane,
            mode: Mode::Runs { shown: None },
            focus: focus::Ring::default(),
        }
    }

    /// The task that puts the text cursor into the command field (the form only).
    pub fn focus_first(&self) -> Task<Msg> {
        match self.mode {
            Mode::Setup(_) => iced::widget::operation::focus(iced::widget::Id::new(COMMAND_FIELD)),
            Mode::Runs { .. } => Task::none(),
        }
    }

    /// Takes a message of the form; the others are the app's (`true`: taken).
    pub fn update_form(&mut self, msg: &Msg) -> bool {
        let Mode::Setup(setup) = &mut self.mode else {
            return false;
        };
        match msg {
            Msg::Command(text) => setup.command = text.clone(),
            // Digits only: the field is a number of seconds.
            Msg::Interval(text) => {
                setup.interval = text.chars().filter(char::is_ascii_digit).take(4).collect();
            }
            Msg::StopOnError(on) => setup.stop_on_error = *on,
            Msg::ConfirmLive(on) => setup.confirm_live = *on,
            _ => return false,
        }
        true
    }

    /// Steps through the runs of `watch` (`Older`, `Newer`, `Newest`).
    pub fn step(&mut self, msg: &Msg, watch: &Watch) {
        let Mode::Runs { shown } = &mut self.mode else {
            return;
        };
        let history = &watch.history;
        if history.is_empty() {
            return;
        }
        let numbers: Vec<u64> = (0..history.len())
            .filter_map(|index| history.get(index).map(|run| run.number))
            .collect();
        let Some(&newest) = numbers.last() else {
            return;
        };
        let at = shown
            .and_then(|number| numbers.iter().position(|n| *n == number))
            .unwrap_or(numbers.len() - 1);
        let target = match msg {
            Msg::Older => at.saturating_sub(1),
            Msg::Newer => (at + 1).min(numbers.len() - 1),
            _ => numbers.len() - 1,
        };
        *shown = (numbers[target] != newest).then_some(numbers[target]);
    }

    /// Feeds a key that no field took: Escape closes; over the runs, Left/Right and Page
    /// Up/Down step; Tab, Enter and Space operate the controls. The message of the activated
    /// control and what to do with the iced focus.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        if matches!(key, Key::Named(Named::Escape)) {
            return (Some(Msg::Close), Task::none());
        }
        if matches!(self.mode, Mode::Runs { .. }) && !modifiers.control() && !modifiers.alt() {
            match key {
                Key::Named(Named::ArrowLeft | Named::PageUp) => {
                    return (Some(Msg::Older), Task::none())
                }
                Key::Named(Named::ArrowRight | Named::PageDown) => {
                    return (Some(Msg::Newer), Task::none())
                }
                Key::Named(Named::End) => return (Some(Msg::Newest), Task::none()),
                _ => {}
            }
        }
        let slots = focus::slots(Scope::Watch);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::Watch, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }
}

/// What the card shows besides its own state.
pub struct Shown<'a> {
    pub watch: Option<&'a Watch>,
    /// The watch's state in words (see `watch_app::status_text`).
    pub status: String,
    pub clock: ClockZone,
}

/// The modal card over the whole window.
pub fn view<'a>(state: &'a State, shown: Shown<'a>, anim: f32) -> Element<'a, Msg> {
    responsive(move |window| {
        let width = match state.mode {
            Mode::Setup(_) => 520.0,
            Mode::Runs { .. } => 760.0,
        };
        let card = overlay::card(panel(state, &shown, window.height), CardKind::Panel, anim)
            .width(Length::Fixed(dim::scaled(width).min(window.width)));
        overlay::modal(card, Place::Center, Some(Msg::Close), anim)
    })
    .into()
}

fn panel<'a>(state: &'a State, shown: &Shown<'a>, window_height: f32) -> Element<'a, Msg> {
    focus::scoped(Scope::Watch, state.focus.shown(), || match &state.mode {
        Mode::Setup(setup) => form(setup),
        Mode::Runs { shown: number } => runs(*number, shown, window_height),
    })
}

fn header<'a>(
    title: String,
    hint: Element<'a, Msg>,
    pill: Option<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    let mut header = row![
        overlay::icon_tile(Glyph::Clock, PillKind::Verdigris),
        column![overlay::title_sized(title, dim::scaled(17.0)), hint]
            .spacing(dim::space_xxs())
            .width(Length::Fill),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    if let Some(pill) = pill {
        header = header.push(pill);
    }
    header.into()
}

fn form(setup: &Setup) -> Element<'_, Msg> {
    let t = theme::tokens();
    let radius = dim::radius_button();
    let command_id = iced::widget::Id::new(COMMAND_FIELD);
    let command = text_input(tr("e.g. df -h"), &setup.command)
        .id(command_id.clone())
        .on_input(Msg::Command)
        .on_submit(Msg::Start)
        .font(fonts::TERMINAL_FONT)
        .size(dim::font_ui())
        .padding(dim::scaled(10.0))
        .width(Length::Fill)
        .style(overlay::input_style(radius));
    let command = focus::control(command, Spec::text(command_id), radius);
    let interval_id = iced::widget::Id::new(INTERVAL_FIELD);
    let interval = text_input("2", &setup.interval)
        .id(interval_id.clone())
        .on_input(Msg::Interval)
        .on_submit(Msg::Start)
        .size(dim::font_ui())
        .padding(dim::scaled(10.0))
        .width(Length::Fixed(dim::scaled(110.0)))
        .style(overlay::input_style(radius));
    let interval = focus::control(interval, Spec::text(interval_id), radius);
    let stop = focus::control(
        overlay::switch(
            setup.stop_on_error,
            tr("Stop when a run fails (exit code other than 0)"),
            Msg::StopOnError,
        ),
        Spec::press(Some(Msg::StopOnError(!setup.stop_on_error))),
        radius,
    );
    let mut body = column![
        overlay::labeled(tr("Command"), command),
        row![
            overlay::labeled(tr("Every (seconds)"), interval),
            container(overlay::hint(tr("From 1 to 3600 seconds."))).padding(iced::Padding {
                top: dim::scaled(22.0),
                ..iced::Padding::ZERO
            }),
        ]
        .spacing(dim::space_l()),
        stop,
    ]
    .spacing(dim::scaled(14.0));
    if let Some(live) = &setup.live {
        let seconds = watch::parse_interval(&setup.interval).unwrap_or(watch::DEFAULT_INTERVAL);
        let mut lines = vec![overlay::hint_colored(
            fill(
                tr("This pane is on the live host {host}. The command runs there every {seconds} s until you stop the watch."),
                &[("host", &live.host), ("seconds", &seconds.to_string())],
            ),
            t.live_text,
        )];
        if let Some(rule) = &live.rule {
            lines.push(overlay::hint_colored(
                fill(
                    tr("It matches the rule “{rule}” of the live host guard."),
                    &[("rule", rule)],
                ),
                t.live_text,
            ));
        }
        let confirm = focus::control(
            overlay::switch(
                setup.confirm_live,
                tr("Run it on the live host"),
                Msg::ConfirmLive,
            ),
            Spec::press(Some(Msg::ConfirmLive(!setup.confirm_live))),
            radius,
        );
        lines.push(confirm);
        body = body.push(
            overlay::inset(column(lines).spacing(dim::space_s()))
                .padding([dim::space_m(), dim::space_l()])
                .width(Length::Fill),
        );
    }
    let problem = setup.problem();
    let mut notes: Vec<Element<'_, Msg>> = Vec::new();
    // A field still being typed is no error worth colouring; a missing integration is.
    match problem {
        Some(text) if !setup.marks => notes.push(overlay::hint_colored(tr(text), t.copper_text)),
        Some(text) => notes.push(overlay::hint(tr(text))),
        None => notes.push(overlay::hint(tr(
            "Each run goes into this pane's shell like a typed command; nothing goes to other panes.",
        ))),
    }
    let radius = dim::radius_button_large();
    let cancel = focus::control(
        overlay::action(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Close)),
        Spec::press(Some(Msg::Close)),
        radius,
    );
    let start_message = problem.is_none().then_some(Msg::Start);
    let kind = if setup.live.is_some() {
        ButtonKind::Danger
    } else {
        ButtonKind::Primary
    };
    let start = focus::control(
        overlay::action(tr("Start watch"), kind, start_message.clone()),
        Spec::press(start_message),
        radius,
    );
    container(
        column![
            header(
                tr("Watch command").to_owned(),
                overlay::hint(tr(
                    "Runs a command again and again in this pane and highlights what changed."
                )),
                None
            ),
            body,
            column(notes).spacing(dim::space_xxs()),
            row![space::horizontal(), cancel, start].spacing(dim::space_m()),
        ]
        .spacing(dim::scaled(16.0)),
    )
    .padding(dim::scaled(22.0))
    .into()
}

/// The run with number `number` (`None`: the newest).
fn find_run(watch: &Watch, number: Option<u64>) -> Option<(usize, &Run)> {
    let history = &watch.history;
    let index = match number {
        Some(number) => (0..history.len())
            .find(|index| history.get(*index).is_some_and(|run| run.number == number))?,
        None => return history.last().map(|run| (history.len() - 1, run)),
    };
    history.get(index).map(|run| (index, run))
}

/// One line of a run, its changes painted.
fn line_view<'a>(line: &str, mark: &LineMark) -> Element<'a, Msg> {
    let t = theme::tokens();
    let chars: Vec<char> = crate::present_view::shown(line)
        .chars()
        .take(MAX_SHOWN_CHARS)
        .collect();
    let part = |from: usize, to: usize| -> String {
        chars[from.min(chars.len())..to.min(chars.len())]
            .iter()
            .collect()
    };
    let (gutter, spans) = match mark {
        LineMark::Same => (
            " ",
            vec![span(part(0, chars.len())).color(t.text_secondary)],
        ),
        LineMark::Added => (
            "+",
            vec![span(part(0, chars.len()))
                .color(t.text)
                .background(t.verdigris_soft_strong)],
        ),
        LineMark::Changed(range) => (
            "~",
            vec![
                span(part(0, range.start)).color(t.text),
                span(part(range.start, range.end))
                    .color(t.text)
                    .background(t.copper_soft),
                span(part(range.end, chars.len())).color(t.text),
            ],
        ),
    };
    row![
        text(gutter)
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(t.text_tertiary)
            .width(Length::Fixed(dim::scaled(12.0))),
        rich_text::<(), Msg, iced::Theme, iced::Renderer>(spans)
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::space_xs())
    .into()
}

fn runs<'a>(number: Option<u64>, shown: &Shown<'a>, window_height: f32) -> Element<'a, Msg> {
    let t = theme::tokens();
    let radius = dim::radius_button_large();
    let Some(watch) = shown.watch else {
        return container(overlay::hint(tr("The watch is gone.")))
            .padding(dim::scaled(22.0))
            .into();
    };
    let pill = if watch.is_active() {
        overlay::pill(tr("Watching"), PillKind::Verdigris)
    } else {
        overlay::pill(tr("Stopped"), PillKind::Neutral)
    };
    let title = text(watch.command.clone())
        .size(dim::scaled(15.0))
        .font(fonts::TERMINAL_FONT)
        .wrapping(text::Wrapping::None);
    let mut head = row![
        overlay::icon_tile(Glyph::Clock, PillKind::Verdigris),
        column![
            container(title).width(Length::Fill).clip(true),
            overlay::hint(fill(
                tr("Every {seconds} s · {status}"),
                &[
                    ("seconds", &watch.interval.as_secs().to_string()),
                    ("status", &shown.status)
                ],
            )),
        ]
        .spacing(dim::space_xxs())
        .width(Length::Fill),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    head = head.push(pill);

    let found = find_run(watch, number);
    let count = watch.history.len();
    let (about, about_color, summary, lines): (String, iced::Color, String, Element<'a, Msg>) =
        match found {
            None => (
                tr("No run has ended yet.").to_owned(),
                t.text_secondary,
                String::new(),
                space::vertical()
                    .height(Length::Fixed(dim::scaled(40.0)))
                    .into(),
            ),
            Some((index, run)) => {
                let exit = match run.exit {
                    Some(code) => fill(tr("exit code {code}"), &[("code", &code.to_string())]),
                    None => tr("exit code unknown").to_owned(),
                };
                let about_color = if run.failed() {
                    t.copper_text
                } else {
                    t.text_secondary
                };
                let about = fill(
                    tr("Run {number} · {time} · {exit} · {position} of {count} kept"),
                    &[
                        ("number", &run.number.to_string()),
                        ("time", &shown.clock.fmt_hms_at(run.at)),
                        ("exit", &exit),
                        ("position", &(index + 1).to_string()),
                        ("count", &count.to_string()),
                    ],
                );
                let summary = match &run.diff {
                    None => tr("The first run kept: nothing to compare with.").to_owned(),
                    Some(diff) if !diff.changed() => {
                        tr("No change since the run before.").to_owned()
                    }
                    Some(diff) => {
                        let changed = diff.marks.iter().filter(|mark| !mark.is_same()).count();
                        let mut summary = count_text(
                            changed,
                            "1 line changed since the run before",
                            "{count} lines changed since the run before",
                        );
                        if diff.removed > 0 {
                            summary += " · ";
                            summary.push_str(&count_text(
                                diff.removed,
                                "1 line gone",
                                "{count} lines gone",
                            ));
                        }
                        summary
                    }
                };
                let output: Vec<&str> = run.output.lines().collect();
                let same = LineMark::Same;
                let mut rows: Vec<Element<'a, Msg>> = output
                    .iter()
                    .take(MAX_SHOWN_LINES)
                    .enumerate()
                    .map(|(at, line)| {
                        let mark = run
                            .diff
                            .as_ref()
                            .and_then(|diff| diff.marks.get(at))
                            .unwrap_or(&same);
                        line_view(line, mark)
                    })
                    .collect();
                if output.is_empty() {
                    rows.push(overlay::hint(tr("(no output)")));
                }
                if output.len() > MAX_SHOWN_LINES {
                    rows.push(overlay::hint(fill(
                        tr("{count} more lines are not shown."),
                        &[("count", &(output.len() - MAX_SHOWN_LINES).to_string())],
                    )));
                }
                if run.cut {
                    rows.push(overlay::hint(tr("The output was cut off at 256 KiB.")));
                }
                let list = scrollable(
                    container(column(rows).spacing(dim::scaled(1.0)))
                        .padding([dim::space_m(), dim::space_l()]),
                )
                .direction(theme::scroll_vertical())
                .style(theme::scrollbar_style)
                .height(Length::Fixed((window_height * 0.5).max(dim::scaled(120.0))));
                let list = overlay::inset(list).width(Length::Fill);
                (about, about_color, summary, list.into())
            }
        };
    let index = found.map(|(index, _)| index);
    let older = index.filter(|index| *index > 0).map(|_| Msg::Older);
    let newer = index.filter(|index| index + 1 < count).map(|_| Msg::Newer);
    let nav = |label, message: Option<Msg>| {
        focus::control(
            overlay::compact_action(label, ButtonKind::Secondary, message.clone()),
            Spec::press(message),
            dim::radius_button(),
        )
    };
    let navigation = row![
        nav(tr("Older"), older),
        container(text(about).size(dim::font_small()).color(about_color))
            .width(Length::Fill)
            .center_x(Length::Fill),
        nav(tr("Newer"), newer.clone()),
        nav(tr("Newest"), newer.map(|_| Msg::Newest)),
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);

    let mut buttons = row![space::horizontal()].spacing(dim::space_m());
    if watch.is_active() {
        buttons = buttons.push(focus::control(
            overlay::action(tr("Stop watch"), ButtonKind::Danger, Some(Msg::Stop)),
            Spec::press(Some(Msg::Stop)),
            radius,
        ));
    }
    buttons = buttons.push(focus::control(
        overlay::action(tr("Close"), ButtonKind::Secondary, Some(Msg::Close)),
        Spec::press(Some(Msg::Close)),
        radius,
    ));
    let mut content = column![head, navigation].spacing(dim::scaled(14.0));
    if !summary.is_empty() {
        content = content.push(overlay::hint(summary));
    }
    content = content.push(lines);
    content = content.push(overlay::hint(tr(
        "Left and Right step through the runs; Esc closes.",
    )));
    content = content.push(buttons);
    container(content).padding(dim::scaled(22.0)).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, SystemTime};

    fn setup() -> Setup {
        Setup {
            command: "df -h".into(),
            interval: "2".into(),
            stop_on_error: false,
            live: None,
            confirm_live: false,
            marks: true,
        }
    }

    #[test]
    fn the_form_says_what_keeps_it_from_starting() {
        assert_eq!(setup().problem(), None);
        let no_marks = Setup {
            marks: false,
            ..setup()
        };
        assert!(no_marks
            .problem()
            .is_some_and(|text| text.contains("shell integration")));
        let empty = Setup {
            command: " ".into(),
            ..setup()
        };
        assert_eq!(empty.problem(), Some(watch::CommandProblem::Empty.text()));
        for interval in ["0", "", "3601"] {
            let bad = Setup {
                interval: interval.into(),
                ..setup()
            };
            assert!(bad.problem().is_some(), "{interval}");
        }
        let mut live = Setup {
            live: Some(LiveNote {
                host: "db-live-1".into(),
                rule: None,
            }),
            ..setup()
        };
        assert!(
            live.problem().is_some(),
            "a live host needs the confirmation"
        );
        live.confirm_live = true;
        assert_eq!(live.problem(), None);
    }

    #[test]
    fn the_interval_field_takes_digits_only() {
        let mut state = State::setup(1, setup());
        assert!(state.update_form(&Msg::Interval("1a0 s".into())));
        assert!(matches!(&state.mode, Mode::Setup(s) if s.interval == "10"));
        assert!(state.update_form(&Msg::Interval("123456".into())));
        assert!(matches!(&state.mode, Mode::Setup(s) if s.interval == "1234"));
        assert!(!state.update_form(&Msg::Start));
    }

    #[test]
    fn stepping_through_the_runs_stays_within_the_history() {
        let start = Instant::now();
        let mut watch = Watch::new("x".into(), Duration::from_secs(1), false, false, start);
        for output in ["a", "b", "c"] {
            watch.sent(1, start);
            watch.finished(Some(0), output.into(), false, SystemTime::now());
        }
        let mut state = State::runs(1);
        let shown = |state: &State| match state.mode {
            Mode::Runs { shown } => shown,
            Mode::Setup(_) => unreachable!(),
        };
        state.step(&Msg::Newer, &watch);
        assert_eq!(shown(&state), None, "the newest stays the newest");
        state.step(&Msg::Older, &watch);
        assert_eq!(shown(&state), Some(2));
        state.step(&Msg::Older, &watch);
        state.step(&Msg::Older, &watch);
        assert_eq!(shown(&state), Some(1), "the oldest is the end");
        state.step(&Msg::Newest, &watch);
        assert_eq!(shown(&state), None);
        // A run shown stays shown while new ones come.
        state.step(&Msg::Older, &watch);
        watch.sent(1, start);
        watch.finished(Some(0), "d".into(), false, SystemTime::now());
        assert_eq!(shown(&state), Some(2));
        assert_eq!(
            find_run(&watch, Some(2)).map(|(_, run)| run.output.as_str()),
            Some("b")
        );
    }
}
