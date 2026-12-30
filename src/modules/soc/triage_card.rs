// SPDX-License-Identifier: GPL-3.0-or-later
//! The card "Triage sets" (palette: "Run a triage set…"): the list of the sets (built-in and
//! the user's, with the files that were refused and why), the approval of one set (every
//! command, the pane and its host, sudo and live host marks, where the output goes) and its
//! run (each command's state, Stop). Nothing runs before the user's Run on the approval; the
//! run itself is `triage_app.rs`'s business.
//!
//! Keys: on the list Up and Down choose and Enter opens the approval; on the approval
//! Ctrl+Enter runs and Left/Right choose the pane; Escape goes back, closes, or stops a run;
//! Tab moves between the controls (Cancel first: a held Enter cannot run a set).

use crate::present_view::text;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, scrollable, space};
use iced::{Element, Length, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::icons::Glyph;
use crate::modules::soc::triage::{Loaded, Set};
use crate::overlay::{self, CardKind, Place};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Choose set `index` of the list.
    Select(usize),
    /// Open the approval of the chosen set.
    Approve,
    /// Another pane: one back (`false`) or forward.
    Pane(bool),
    Back,
    Run,
    Stop,
    Close,
}

/// A pane the set can run in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub pane: PaneId,
    pub label: String,
    /// The host the pane is on, as far as Patina knows it.
    pub host: String,
    /// The host counts as live (`[broadcast] live_pattern`).
    pub live: bool,
    /// An evidence log runs for it already.
    pub recording: bool,
}

/// Where the card is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    List,
    Approve,
    Running,
    Done,
}

/// What became of one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Waiting,
    Running,
    Done {
        exit: Option<i32>,
        millis: Option<u64>,
        bytes: usize,
        cut: bool,
    },
    TimedOut,
    Stopped,
    Skipped,
}

/// The run of a set.
#[derive(Clone, Debug)]
pub struct Run {
    /// Numbers the run (timers of an older run are dropped).
    pub id: u64,
    pub set: Set,
    pub target: Target,
    pub steps: Vec<Status>,
    /// The command running now (index into `steps`).
    pub current: Option<usize>,
    /// The block the running command is expected in.
    pub block: Option<u64>,
    /// Tries left to find the next prompt.
    pub waits: u32,
    /// Entries handed to the case file.
    pub to_case: usize,
    /// Why the run ended early.
    pub ended: Option<String>,
}

impl Run {
    pub fn finished(&self) -> usize {
        self.steps
            .iter()
            .filter(|status| matches!(status, Status::Done { .. }))
            .count()
    }
}

/// The card.
pub struct State {
    pub loaded: Loaded,
    /// The chosen set (index into `loaded.sets`).
    pub selected: usize,
    pub stage: Stage,
    pub targets: Vec<Target>,
    pub target: usize,
    /// The case file the output goes to (its title), if one is open.
    pub case: Option<String>,
    /// An evidence log can be started (the system policy allows it).
    pub can_record: bool,
    pub run: Option<Run>,
    pub notice: Option<String>,
    pub focus: focus::Ring,
}

impl State {
    pub fn new(loaded: Loaded, targets: Vec<Target>, target: usize) -> Self {
        Self {
            loaded,
            selected: 0,
            stage: Stage::List,
            target: target.min(targets.len().saturating_sub(1)),
            targets,
            case: None,
            can_record: true,
            run: None,
            notice: None,
            focus: focus::Ring::default(),
        }
    }

    pub fn set(&self) -> Option<&Set> {
        self.loaded.sets.get(self.selected)
    }

    pub fn chosen_target(&self) -> Option<&Target> {
        self.targets.get(self.target)
    }

    pub fn running(&self) -> bool {
        self.stage == Stage::Running
    }

    /// Applies a message that only changes the card; `false` for the ones the app handles.
    pub fn update(&mut self, msg: &Msg) -> bool {
        match msg {
            Msg::Select(index) if self.stage == Stage::List => {
                if *index < self.loaded.sets.len() {
                    self.selected = *index;
                }
            }
            Msg::Approve if self.stage == Stage::List && self.set().is_some() => {
                self.stage = Stage::Approve;
                self.notice = None;
                // Cancel has the focus first (after the pane choice and Back).
                self.focus = focus::Ring::starting_at(2);
            }
            Msg::Pane(forward) if self.stage == Stage::Approve => {
                self.target = if *forward {
                    (self.target + 1).min(self.targets.len().saturating_sub(1))
                } else {
                    self.target.saturating_sub(1)
                };
            }
            Msg::Back if self.stage == Stage::Approve => {
                self.stage = Stage::List;
                self.focus = focus::Ring::default();
            }
            Msg::Select(_) | Msg::Approve | Msg::Pane(_) | Msg::Back => {}
            _ => return false,
        }
        true
    }

    /// Escape: back, close or stop; Ctrl+Enter runs on the approval; Up/Down choose a set;
    /// Enter on the list opens the approval; Tab moves between the controls.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        match (key, self.stage) {
            (Key::Named(Named::Escape), Stage::Approve) => return (Some(Msg::Back), Task::none()),
            (Key::Named(Named::Escape), Stage::Running) => return (Some(Msg::Stop), Task::none()),
            (Key::Named(Named::Escape), _) => return (Some(Msg::Close), Task::none()),
            (Key::Named(Named::Enter), Stage::Approve)
                if modifiers.control() && !modifiers.alt() =>
            {
                return (Some(Msg::Run), Task::none());
            }
            (Key::Named(Named::ArrowUp | Named::ArrowDown), Stage::List) => {
                let down = matches!(key, Key::Named(Named::ArrowDown));
                let last = self.loaded.sets.len().saturating_sub(1);
                let next = if down {
                    (self.selected + 1).min(last)
                } else {
                    self.selected.saturating_sub(1)
                };
                return (Some(Msg::Select(next)), Task::none());
            }
            (Key::Named(Named::Enter), Stage::List) if self.focus.current().is_none() => {
                return (Some(Msg::Approve), Task::none());
            }
            _ => {}
        }
        let slots = focus::slots(Scope::Triage);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::Triage, index), Task::none())
            }
            Effect::Adjust(index, delta) => (
                focus::adjust::<Msg>(Scope::Triage, index, delta),
                Task::none(),
            ),
            Effect::Ignored => (None, Task::none()),
        }
    }
}

fn small<'a>(label: String, color: iced::Color) -> Element<'a, Msg> {
    text(label).size(dim::font_small()).color(color).into()
}

fn big<'a>(label: &str, kind: ButtonKind, message: Option<Msg>) -> Element<'a, Msg> {
    focus::control(
        overlay::action(label.to_owned(), kind, message.clone()),
        Spec::press(message),
        dim::radius_button_large(),
    )
}

fn list_view(state: &State, height: f32) -> Element<'_, Msg> {
    let t = theme::tokens();
    let mut rows = column![].spacing(dim::space_xs());
    for (index, set) in state.loaded.sets.iter().enumerate() {
        let chosen = index == state.selected;
        let mut head = row![text(set.name.clone())
            .size(dim::font_ui())
            .font(fonts::UI_SEMIBOLD)
            .color(t.text)]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        head = head.push(overlay::tag(
            if set.builtin {
                crate::modules::mt("soc", "built-in")
            } else {
                crate::modules::mt("soc", "own")
            },
            PillKind::Neutral,
        ));
        if set.sudo {
            head = head.push(overlay::tag(
                crate::modules::mt("soc", "sudo"),
                PillKind::Copper,
            ));
        }
        head = head.push(small(
            crate::modules::mtn("soc", "count-commands", set.commands.len()),
            t.text_weak,
        ));
        let body = column![head, small(set.description.clone(), t.text_tertiary)]
            .spacing(dim::space_xxs())
            .width(Length::Fill);
        let line = iced::widget::button(body)
            .on_press(Msg::Select(index))
            .padding([dim::space_s(), dim::space_m()])
            .width(Length::Fill)
            .style(theme::button_style(if chosen {
                ButtonKind::Secondary
            } else {
                ButtonKind::Ghost
            }));
        rows = rows.push(line);
    }
    let list = container(
        scrollable(rows)
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style),
    )
    .max_height(height);
    let mut content = column![
        overlay::title_sized(crate::modules::mt("soc", "triage-sets"), dim::font_title()),
        overlay::hint(crate::modules::mt(
            "soc",
            "read-only-command-sets-each-command-runs"
        )),
        list,
    ]
    .spacing(dim::scaled(14.0));
    for refused in &state.loaded.refused {
        content = content.push(overlay::hint_colored(refused.message(), t.copper_text));
    }
    let footer = row![
        overlay::key_hint("Esc", crate::modules::mt("soc", "close")),
        space::horizontal(),
        big(
            crate::modules::mt("soc", "close-2"),
            ButtonKind::Secondary,
            Some(Msg::Close)
        ),
        big(
            crate::modules::mt("soc", "review"),
            ButtonKind::Primary,
            state.set().is_some().then_some(Msg::Approve)
        ),
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    content.push(footer).into()
}

/// The commands with their numbers and (while running or done) their state.
fn commands<'a>(set: &'a Set, run: Option<&'a Run>, height: f32) -> Element<'a, Msg> {
    let t = theme::tokens();
    let mut rows = column![].spacing(dim::space_xxs());
    for (index, command) in set.commands.iter().enumerate() {
        let status = run.and_then(|run| run.steps.get(index));
        let (mark, color) = match status {
            None | Some(Status::Waiting) => (String::new(), t.text_weak),
            Some(Status::Running) => (crate::modules::mt("soc", "running").to_owned(), t.text),
            Some(Status::Done {
                exit, bytes, cut, ..
            }) => {
                let mut mark = match exit {
                    Some(code) => {
                        crate::modules::mta("soc", "exit-code", &[("code", &code.to_string())])
                    }
                    None => crate::modules::mt("soc", "done").to_owned(),
                };
                mark += &format!(" · {}", crate::modules::ai::docs::size_text(*bytes));
                if *cut {
                    mark += &format!(" · {}", crate::modules::mt("soc", "cut"));
                }
                let color = if exit.is_some_and(|code| code != 0) {
                    t.copper_text
                } else {
                    t.text_weak
                };
                (mark, color)
            }
            Some(Status::TimedOut) => (
                crate::modules::mt("soc", "timed-out").to_owned(),
                t.copper_text,
            ),
            Some(Status::Stopped) => (
                crate::modules::mt("soc", "stopped-2").to_owned(),
                t.copper_text,
            ),
            Some(Status::Skipped) => (crate::modules::mt("soc", "not-run").to_owned(), t.text_weak),
        };
        rows = rows.push(
            row![
                text(format!("{:>2}", index + 1))
                    .size(dim::font_small())
                    .font(fonts::TERMINAL_FONT)
                    .color(t.text_weak),
                text(command.clone())
                    .size(dim::font_small())
                    .font(fonts::TERMINAL_FONT)
                    .color(t.text)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .width(Length::Fill),
                text(mark).size(dim::font_small()).color(color),
            ]
            .spacing(dim::space_m()),
        );
    }
    overlay::inset(
        scrollable(rows)
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style),
    )
    .padding([dim::space_m(), dim::space_l()])
    .max_height(height)
    .width(Length::Fill)
    .into()
}

/// "Pane: ‹ label ›".
fn pane_choice(state: &State) -> Element<'_, Msg> {
    let t = theme::tokens();
    let back = (state.target > 0).then_some(Msg::Pane(false));
    let forward = (state.target + 1 < state.targets.len()).then_some(Msg::Pane(true));
    let label = state
        .chosen_target()
        .map(|target| {
            if target.host.is_empty() {
                target.label.clone()
            } else {
                format!("{} · {}", target.label, target.host)
            }
        })
        .unwrap_or_default();
    let arrow = |glyph: &str, message: Option<Msg>| {
        overlay::compact_action(glyph.to_owned(), ButtonKind::Ghost, message)
    };
    let choice = row![
        arrow("‹", back.clone()),
        text(label)
            .size(dim::font_ui())
            .font(fonts::UI_MEDIUM)
            .color(t.text)
            .wrapping(text::Wrapping::None)
            .width(Length::Fill)
            .align_x(iced::alignment::Horizontal::Center),
        arrow("›", forward.clone()),
    ]
    .spacing(dim::space_s())
    .align_y(iced::Alignment::Center);
    let choice = focus::control(
        container(choice).width(Length::Fill),
        Spec::adjust(back, forward),
        dim::radius_button(),
    );
    overlay::labeled(crate::modules::mt("soc", "pane"), choice)
}

fn approve_view(state: &State, height: f32) -> Element<'_, Msg> {
    let t = theme::tokens();
    let Some(set) = state.set() else {
        return column![].into();
    };
    let title = crate::modules::mta("soc", "run-name", &[("name", &set.name)]);
    let header = row![
        overlay::icon_tile(Glyph::Prompt, PillKind::Verdigris),
        column![
            overlay::title_sized(title, dim::scaled(17.0)),
            overlay::hint(crate::modules::mtn(
                "soc",
                "count-read-only-commands-one-after-the-other",
                set.commands.len()
            )),
        ]
        .spacing(dim::space_xxs())
        .width(Length::Fill),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    let mut notes: Vec<Element<'_, Msg>> = Vec::new();
    if let Some(target) = state.chosen_target() {
        if target.live {
            notes.push(overlay::hint_colored(
                crate::modules::mt("soc", "the-pane-is-on-a-live-host"),
                t.copper_text,
            ));
        }
        notes.push(overlay::hint(if target.recording {
            crate::modules::mt("soc", "the-output-goes-into-the-pane-s-running").to_owned()
        } else if state.can_record {
            crate::modules::mt("soc", "an-evidence-log-is-started-for-the-pane-the").to_owned()
        } else {
            crate::modules::mt("soc", "the-system-policy-allows-no-evidence-log").to_owned()
        }));
    }
    if set.sudo {
        notes.push(overlay::hint_colored(
            crate::modules::mt("soc", "this-set-runs-commands-with-sudo"),
            t.copper_text,
        ));
    }
    notes.push(overlay::hint(match &state.case {
        Some(case) => crate::modules::mta(
            "soc",
            "each-command-with-its-output-goes-into-the",
            &[("case", case)],
        ),
        None => crate::modules::mt("soc", "no-case-file-is-open-the-output-only-goes").to_owned(),
    }));
    notes.push(overlay::hint(crate::modules::mta(
        "soc",
        "each-command-may-take-seconds-s-it-is",
        &[("seconds", &set.timeout.as_secs().to_string())],
    )));
    notes.push(overlay::hint(crate::modules::mt(
        "soc",
        "ctrl-enter-runs-esc-goes-back",
    )));
    let mut content = column![
        header,
        pane_choice(state),
        column![
            overlay::section_label(crate::modules::mt("soc", "commands")),
            commands(set, None, height)
        ]
        .spacing(dim::space_s()),
        column(notes).spacing(dim::space_xxs()),
    ]
    .spacing(dim::scaled(14.0));
    if let Some(notice) = &state.notice {
        content = content.push(overlay::hint_colored(notice.clone(), t.copper_text));
    }
    let run = state.chosen_target().is_some().then_some(Msg::Run);
    content
        .push(
            row![
                big(
                    crate::modules::mt("soc", "back"),
                    ButtonKind::Ghost,
                    Some(Msg::Back)
                ),
                space::horizontal(),
                big(
                    crate::modules::mt("soc", "cancel"),
                    ButtonKind::Secondary,
                    Some(Msg::Close)
                ),
                big(crate::modules::mt("soc", "run"), ButtonKind::Primary, run),
            ]
            .spacing(dim::space_m()),
        )
        .into()
}

fn run_view(state: &State, height: f32) -> Element<'_, Msg> {
    let t = theme::tokens();
    let Some(run) = &state.run else {
        return column![].into();
    };
    let title = if state.stage == Stage::Running {
        crate::modules::mta("soc", "running-name", &[("name", &run.set.name)])
    } else {
        crate::modules::mta("soc", "name-ended", &[("name", &run.set.name)])
    };
    let place = if run.target.host.is_empty() {
        run.target.label.clone()
    } else {
        format!("{} · {}", run.target.label, run.target.host)
    };
    let mut summary = vec![
        place,
        crate::modules::mta(
            "soc",
            "done-of-total-commands-ran",
            &[
                ("done", &run.finished().to_string()),
                ("total", &run.steps.len().to_string()),
            ],
        ),
    ];
    if run.to_case > 0 {
        summary.push(crate::modules::mtn(
            "soc",
            "count-entries-for-the-case-file",
            run.to_case,
        ));
    }
    let mut content = column![
        overlay::title_sized(title, dim::scaled(17.0)),
        overlay::hint(summary.join(" · ")),
        commands(&run.set, Some(run), height),
    ]
    .spacing(dim::scaled(14.0));
    if let Some(ended) = &run.ended {
        content = content.push(overlay::hint_colored(ended.clone(), t.copper_text));
    }
    if let Some(notice) = &state.notice {
        content = content.push(overlay::hint_colored(notice.clone(), t.copper_text));
    }
    let buttons = if state.stage == Stage::Running {
        row![
            overlay::key_hint("Esc", crate::modules::mt("soc", "stop")),
            space::horizontal(),
            big(
                crate::modules::mt("soc", "stop-2"),
                ButtonKind::Copper,
                Some(Msg::Stop)
            ),
        ]
    } else {
        row![
            overlay::key_hint("Esc", crate::modules::mt("soc", "close")),
            space::horizontal(),
            big(
                crate::modules::mt("soc", "close-2"),
                ButtonKind::Primary,
                Some(Msg::Close)
            ),
        ]
    };
    content
        .push(
            buttons
                .spacing(dim::space_m())
                .align_y(iced::Alignment::Center),
        )
        .into()
}

fn panel(state: &State, width: f32, height: f32, anim: f32) -> Element<'_, Msg> {
    let content = focus::scoped(Scope::Triage, state.focus.shown(), || match state.stage {
        Stage::List => list_view(state, height),
        Stage::Approve => approve_view(state, height),
        Stage::Running | Stage::Done => run_view(state, height),
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// Builds the card once, so the controls register for the keyboard focus (tests).
#[cfg(test)]
pub fn rebuild(state: &State) {
    let _ = panel(state, 640.0, 500.0, 1.0);
}

/// The modal card over the whole window.
pub fn view(state: &State, anim: f32) -> Element<'_, Msg> {
    responsive(move |window| {
        let width = dim::scaled(640.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let height = (window.height - dim::scaled(2.0 * 40.0 + 340.0)).max(dim::scaled(100.0));
        let stop = if state.running() {
            None
        } else {
            Some(Msg::Close)
        };
        overlay::modal(panel(state, width, height, anim), Place::Center, stop, anim)
    })
    .into()
}
