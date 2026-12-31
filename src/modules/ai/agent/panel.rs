// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI bar in the style of 3.1: the agent's panel in the sidebar, the banner of autonomous
//! mode and the status bar item, all built from the `ui` blocks (no colour, size or duration of
//! its own). What the bar shows comes from [`bar::snapshot`]; the log below it is drawn from
//! the run's steps.
//!
//! Layout of the panel, top down: a notice when the agent cannot start, the panic report (until
//! dismissed), the status strip (what the run does, the waiting approvals, the panic button, the
//! red frame of autonomous mode), the rights, the commands that run now, the log of messages,
//! tool calls, approval cards and results, and at the bottom the reach, the folder and the
//! input. Every control is a stop of the keyboard focus (`Scope::Agent`); the first waiting
//! approval answers to Alt+R (run), Alt+E (edit) and Alt+D (deny).

use crate::present_view::text_input;
use iced::widget::{button, column, container, row, scrollable, space, Row};
use iced::{Alignment, Element, Length, Padding};

use super::app::{panel_message, Msg, FOLDER_FIELD, INPUT_FIELD, SCROLL};
use super::{
    bar, panic, tokens, Output, Phase, Proposal, ProposalState, Reach, ReplyState, Run, State,
    Step, MAX_PANES, MAX_ROUNDS,
};
use crate::focus::{self, Scope, Spec};
use crate::i18n::{count_text, fill, tr};
use crate::modules::ai::classify::{self, Class};
use crate::modules::ai::rights::Rights;
use crate::sidebar::{self, Content};
use crate::ui::{self, Hue, Kind, Name};
use crate::{fonts, App, Message, Win};

/// The longest path or command shown in one line of the log, in characters.
const SHOWN_CHARS: usize = 60;
/// The most lines and characters of a command's output the card shows (the model gets more).
const OUTPUT_LINES: usize = 40;
const OUTPUT_CHARS: usize = 3000;

// ---- small pieces ----

/// `value` cut to one line of at most [`SHOWN_CHARS`], masked in presentation mode first.
fn short(value: &str) -> String {
    crate::cleantext::one_line_max(&crate::present_view::shown(value), SHOWN_CHARS)
}

fn muted<'a>(content: impl Into<String>) -> Element<'a, Message> {
    let look = ui::tokens();
    ui::label(content, look.font.small, look.c.muted).into()
}

fn mono<'a>(content: impl Into<String>, size: f32, color: iced::Color) -> Element<'a, Message> {
    ui::label(content, size, color)
        .font(fonts::TERMINAL_FONT)
        .wrapping(iced::widget::text::Wrapping::Glyph)
        .into()
}

/// A text button that is a stop of the keyboard focus and may carry a tooltip (the keys).
fn action<'a>(
    label: impl Into<String>,
    kind: Kind,
    message: Option<Message>,
    help: Option<String>,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let label = label.into();
    let inner = button(
        crate::present_view::text(label)
            .size(look.font.small)
            .font(fonts::UI_MEDIUM)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding(Padding::from([look.space.xs + 1.0, look.space.m]))
    .style(ui::button::style(kind))
    .on_press_maybe(message.clone());
    let control = focus::control(inner, Spec::press(message), look.radius.l);
    match help {
        Some(help) => crate::tip::tip(control, help, crate::tip::Position::Bottom),
        None => control,
    }
}

/// An icon button that is a stop of the keyboard focus (its tooltip is its name).
fn icon_action<'a>(
    name: Name,
    help: String,
    kind: Kind,
    message: Option<Message>,
) -> Element<'a, Message> {
    let look = ui::tokens();
    focus::control(
        ui::icon_button(name, help, kind, message.clone()),
        Spec::press(message),
        look.radius.l,
    )
}

/// The panic button: icon and label, danger style, the same at every place it stands.
fn panic_button<'a>() -> Element<'a, Message> {
    let look = ui::tokens();
    let message = panel_message(Msg::Panic);
    let inner = ui::button_icon(Name::Stop, tr("Panic"), Kind::Danger)
        .padding(Padding::from([look.space.xs + 1.0, look.space.m]))
        .on_press(message.clone());
    crate::tip::tip(
        focus::control(inner, Spec::press(Some(message)), look.radius.l),
        panic_help(),
        crate::tip::Position::Bottom,
    )
}

/// "Panic (Ctrl+Shift+Alt+S)": the chord of the command as it is bound now is not known here, so
/// the default is named.
fn panic_help() -> String {
    format!(
        "{} (Ctrl+Shift+Alt+S)",
        tr("Stops the AI at once: ends its commands and takes every right back")
    )
}

/// A coloured dot.
fn dot<'a>(color: iced::Color) -> Element<'a, Message> {
    let look = ui::tokens();
    container(space::horizontal())
        .width(look.space.s + 1.0)
        .height(look.space.s + 1.0)
        .style(ui::boxed(color, color, 0.0, look.radius.pill))
        .into()
}

/// A card: the body on the raised fill with a border of `edge`.
fn boxed<'a>(
    body: impl Into<Element<'a, Message>>,
    fill: iced::Color,
    edge: iced::Color,
    width: f32,
) -> Element<'a, Message> {
    let look = ui::tokens();
    container(body)
        .padding(look.space.m)
        .width(Length::Fill)
        .style(ui::boxed(fill, edge, width, look.radius.l))
        .into()
}

/// `m:ss`, `h:mm:ss` from an hour on.
pub fn clock_text(elapsed: std::time::Duration) -> String {
    let secs = elapsed.as_secs();
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// The hue a level of rights wears.
fn rights_hue(rights: Rights) -> Hue {
    match rights {
        Rights::Read => Hue::Neutral,
        Rights::Suggest => Hue::Info,
        Rights::Confirm => Hue::Success,
        Rights::AllowList => Hue::Warning,
        Rights::Autonomous => Hue::Danger,
    }
}

/// One line on what a level of rights means.
pub fn rights_text(rights: Rights) -> &'static str {
    match rights {
        Rights::Read => tr("Reads panes and files. Runs nothing."),
        Rights::Suggest => tr("Shows commands. You put them into the input line yourself."),
        Rights::Confirm => {
            tr("Commands that only read run at once. Everything that writes asks first.")
        }
        Rights::AllowList => tr("Also runs commands from your allow list without asking."),
        Rights::Autonomous => tr("Runs every command without asking. Live hosts still ask."),
    }
}

// ---- the window ----

impl App {
    /// What the sidebar shows for the agent.
    pub(crate) fn agent_panel<'a>(&'a self, win: &'a Win) -> Content<'a> {
        let state = &win.agent;
        let buttons = vec![
            sidebar::header_button(
                crate::icons::Glyph::Cpu,
                crate::modules::ai::t("ai-chat"),
                panel_message(Msg::Chat),
            ),
            sidebar::header_button(
                crate::icons::Glyph::Plus,
                crate::modules::ai::t("new-run"),
                panel_message(Msg::NewRun),
            ),
        ];
        let hint = if state.confirm_autonomous {
            tr("Enter acts on the focused button · Tab moves · Esc cancels")
        } else {
            match state.run.as_ref().map(|run| run.phase) {
                Some(Phase::Waiting) => tr("Stop cancels the request · Tab moves · Esc terminal"),
                Some(Phase::Idle) => {
                    tr("Enter sends · Alt+R run · Alt+E edit · Alt+D deny · Esc terminal")
                }
                _ => tr("Enter starts · Tab moves · Esc terminal"),
            }
        };
        let forbidden = self.agent_forbidden();
        let snap = bar::snapshot(state, &forbidden);
        let framed = snap.rights == Rights::Autonomous;
        let body = focus::scoped(Scope::Agent, state.focus.shown(), || {
            self.agent_body(win, &snap, &forbidden)
        });
        // The red frame of autonomous mode around the whole panel.
        let look = ui::tokens();
        let body: Element<'a, Message> = if framed {
            container(body)
                .padding(look.space.xs)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(ui::boxed(
                    look.c.card,
                    look.c.danger.solid,
                    2.0,
                    look.radius.l,
                ))
                .into()
        } else {
            body
        };
        Content {
            title: crate::modules::ai::t("ai-agent").to_owned(),
            buttons,
            body,
            hint: hint.to_owned(),
        }
    }

    fn agent_body<'a>(
        &'a self,
        win: &'a Win,
        snap: &bar::Snapshot,
        forbidden: &[Rights],
    ) -> Element<'a, Message> {
        let state = &win.agent;
        let look = ui::tokens();
        if state.confirm_autonomous {
            return autonomous_dialog();
        }
        let mut top: Vec<Element<'a, Message>> = Vec::new();
        if let Some(why) = self.agent_blocked() {
            top.push(
                ui::Notice::new(ui::Severity::Warning, why)
                    .action(action(
                        tr("Open AI settings"),
                        Kind::Secondary,
                        Some(Message::Sidebar(sidebar::Msg::Ai(
                            crate::modules::ai::chat_app::Msg::OpenSettings,
                        ))),
                        None,
                    ))
                    .into(),
            );
        }
        if let Some(report) = &snap.panic {
            top.push(panic_report(report));
        }
        if let Some(strip) = self.agent_strip(win, snap) {
            top.push(strip);
        }
        top.push(self.rights_row(state, forbidden));
        top.extend(running_strip(snap));
        let phase = state.run.as_ref().map(|run| run.phase);
        let starting = matches!(phase, None | Some(Phase::Stopped));

        let mut rows: Vec<Element<'a, Message>> = Vec::new();
        match &state.run {
            None => rows.push(
                ui::EmptyState::new(Name::Sparkles, tr("Give the agent a task"))
                    .hint(crate::modules::ai::t(
                        "give-the-agent-a-task-it-may-read-the-files",
                    ))
                    .into(),
            ),
            Some(run) => {
                let first = snap
                    .pending
                    .iter()
                    .find(|line| {
                        run.proposal(line.step)
                            .is_some_and(|p| p.state == ProposalState::Open)
                    })
                    .map(|line| line.step);
                for (index, step) in run.steps.iter().enumerate() {
                    rows.push(self.log_item(
                        win,
                        run,
                        index,
                        step,
                        snap.rights,
                        first == Some(index),
                    ));
                }
            }
        }
        // Drafts of documents and the offer to keep a history belong to the session: they
        // stand at the end of the log.
        rows.extend(self.agent_docs_view());
        let log = scrollable(column(rows).spacing(look.space.m).padding(Padding {
            right: look.space.m,
            ..Padding::ZERO
        }))
        .id(SCROLL)
        .direction(crate::theme::scroll_vertical())
        .style(crate::theme::scrollbar_style)
        .height(Length::Fill);

        let mut bottom: Vec<Element<'a, Message>> = Vec::new();
        if let Some(notice) = &state.notice {
            bottom.push(ui::Notice::new(ui::Severity::Info, notice.clone()).into());
        }
        if starting {
            bottom.push(self.reach_picker(win));
            bottom.push(focus::control(
                text_input(
                    crate::modules::ai::t("folder-the-agent-may-read-optional"),
                    &state.folder,
                )
                .id(iced::widget::Id::from(FOLDER_FIELD))
                .on_input(|value| panel_message(Msg::Folder(value)))
                .size(look.font.small)
                .padding(look.space.s)
                .width(Length::Fill)
                .style(ui::input_style(look.radius.l)),
                Spec::text(iced::widget::Id::from(FOLDER_FIELD)),
                look.radius.l,
            ));
        } else if let Some(run) = &state.run {
            let stop = (phase == Some(Phase::Idle)).then(|| {
                action(
                    tr("Stop"),
                    Kind::Ghost,
                    Some(panel_message(Msg::Stop)),
                    Some(tr("Ends the run and every step that waits").to_owned()),
                )
            });
            let mut line = row![reach_chips(run)]
                .spacing(look.space.s)
                .align_y(Alignment::End);
            if let Some(stop) = stop {
                line = line.push(stop);
            }
            bottom.push(line.into());
        }
        let placeholder = if starting {
            crate::modules::ai::t("task-e-g-analyse-the-log-files-in-this-folder")
        } else {
            crate::modules::ai::t("message-to-the-agent")
        };
        let input = focus::control(
            text_input(placeholder, &state.input)
                .id(iced::widget::Id::from(INPUT_FIELD))
                .on_input(|value| panel_message(Msg::Input(value)))
                .on_submit(panel_message(Msg::Submit))
                .size(look.font.body)
                .padding(look.space.s + 1.0)
                .width(Length::Fill)
                .style(ui::input_style(look.radius.l)),
            Spec::text(iced::widget::Id::from(INPUT_FIELD)),
            look.radius.l,
        );
        let ready = !state.input.trim().is_empty() && self.agent_blocked().is_none();
        let go = match phase {
            Some(Phase::Waiting) => action(
                tr("Stop"),
                Kind::Secondary,
                Some(panel_message(Msg::Stop)),
                Some(tr("Cancels the request and every step that waits").to_owned()),
            ),
            Some(Phase::Idle) => action(
                tr("Send"),
                Kind::Primary,
                ready.then(|| panel_message(Msg::Submit)),
                Some(tr("Sends the message to the agent (Enter)").to_owned()),
            ),
            _ => action(
                tr("Start"),
                Kind::Primary,
                ready.then(|| panel_message(Msg::Submit)),
                Some(tr("Starts a run with this task (Enter)").to_owned()),
            ),
        };
        bottom.push(
            row![input, go]
                .spacing(look.space.s)
                .align_y(Alignment::Center)
                .into(),
        );
        column(top)
            .spacing(look.space.m)
            .push(log)
            .push(column(bottom).spacing(look.space.s))
            .into()
    }

    /// The status strip: what the run does, how many approvals wait, the panic button and, in
    /// autonomous mode, the red state with the time since it began. `None`: nothing to say.
    fn agent_strip<'a>(
        &'a self,
        win: &'a Win,
        snap: &bar::Snapshot,
    ) -> Option<Element<'a, Message>> {
        let look = ui::tokens();
        let c = &look.c;
        let autonomous = snap.rights == Rights::Autonomous;
        if !snap.active && !autonomous {
            return None;
        }
        let waiting = !snap.pending.is_empty();
        let (hue, line) = match (&win.agent.run, snap.activity) {
            (Some(run), Some(activity)) if snap.active => (
                if !snap.running.is_empty() {
                    Hue::Accent
                } else if waiting {
                    Hue::Warning
                } else if run.phase == Phase::Waiting {
                    Hue::Info
                } else {
                    Hue::Success
                },
                activity.to_owned(),
            ),
            _ => (Hue::Danger, tr("Autonomous mode is on").to_owned()),
        };
        let tone = hue.tone(&look);
        let head = row![
            dot(tone.solid),
            ui::label(line, look.font.body, c.text)
                .font(fonts::UI_SEMIBOLD)
                .width(Length::Fill),
            panic_button(),
        ]
        .spacing(look.space.s)
        .align_y(Alignment::Center);
        let mut parts: Vec<Element<'a, Message>> = vec![head.into()];
        let mut meta = Row::new().spacing(look.space.s).align_y(Alignment::Center);
        if waiting {
            meta = meta.push(ui::badge(
                count_text(snap.pending.len(), "1 waiting", "{count} waiting"),
                Hue::Warning,
            ));
        }
        if autonomous {
            meta = meta.push(ui::badge(self.autonomous_text(win), Hue::Danger));
        }
        let docs = self.agent_docs_waiting();
        if docs > 0 {
            meta = meta.push(ui::badge(
                count_text(docs, "1 draft", "{count} drafts"),
                Hue::Purple,
            ));
        }
        if let Some(run) = win.agent.run.as_ref().filter(|_| snap.active) {
            // The provider and model are on the pane's mark already.
            meta = meta.push(muted(fill(
                tr("Request {round} of {max} · about {sent} tokens out, {received} in"),
                &[
                    ("round", &run.rounds.to_string()),
                    ("max", &MAX_ROUNDS.to_string()),
                    ("sent", &tokens(run.sent).to_string()),
                    ("received", &tokens(run.received).to_string()),
                ],
            )));
        }
        parts.push(meta.wrap().into());
        // The banner and the rights line say what autonomous mode means; only a warning that
        // changes it is added here.
        if autonomous && win.agent.run.as_ref().is_some_and(|run| run.suspect) {
            parts.push(
                ui::label(
                    tr("A text may hold instructions to the AI: commands ask again in this run."),
                    look.font.small,
                    c.danger.text,
                )
                .into(),
            );
        }
        let (fill_color, edge) = if autonomous {
            (c.danger.soft, c.danger.solid)
        } else {
            (c.raised, c.border_strong)
        };
        Some(boxed(
            column(parts).spacing(look.space.s),
            fill_color,
            edge,
            if autonomous { 2.0 } else { 1.0 },
        ))
    }

    /// "Autonomous · since 14:02 · 12:31".
    pub(super) fn autonomous_text(&self, win: &Win) -> String {
        let since = win.agent.autonomous_since;
        let at = since
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let elapsed = since.and_then(|at| at.elapsed().ok()).unwrap_or_default();
        fill(
            tr("Autonomous · since {time} · {elapsed}"),
            &[
                (
                    "time",
                    &crate::clock::fmt_hm(at, self.settings.meter.clock.offset(at)),
                ),
                ("elapsed", &clock_text(elapsed)),
            ],
        )
    }

    /// The rights as a stepper ("‹ Reads free, ask before changes ›": left and right arrow
    /// keys change it) with a line on what the level means.
    fn rights_row<'a>(&'a self, state: &'a State, forbidden: &[Rights]) -> Element<'a, Message> {
        let look = ui::tokens();
        let c = &look.c;
        let levels: Vec<Rights> = Rights::ALL
            .into_iter()
            .filter(|rights| !forbidden.contains(rights))
            .collect();
        let now = state.rights_now(forbidden);
        let at = levels.iter().position(|rights| *rights == now).unwrap_or(0);
        let step = |to: Option<&Rights>| to.map(|rights| panel_message(Msg::Rights(*rights)));
        let (less, more) = (
            at.checked_sub(1).and_then(|i| levels.get(i)),
            levels.get(at + 1),
        );
        let stepper = row![
            ui::icon_button(
                Name::ChevronLeft,
                tr("Fewer rights"),
                Kind::Ghost,
                step(less)
            ),
            ui::label(now.label(), look.font.body, c.text)
                .font(fonts::UI_SEMIBOLD)
                .width(Length::Fill)
                .center(),
            ui::icon_button(
                Name::ChevronRight,
                tr("More rights"),
                Kind::Ghost,
                step(more)
            ),
        ]
        .align_y(Alignment::Center);
        let control = focus::control(
            container(stepper)
                .width(Length::Fill)
                .padding(look.space.xxs)
                .style(ui::boxed(c.inset, c.border_strong, 1.0, look.radius.l)),
            Spec::adjust(step(less), step(more)),
            look.radius.l,
        );
        // While a run goes on the log needs the room: the stepper alone, its meaning in a tip.
        if state
            .run
            .as_ref()
            .is_some_and(|run| run.phase != Phase::Stopped)
        {
            return crate::tip::tip(
                control,
                rights_text(now).to_owned(),
                crate::tip::Position::Bottom,
            );
        }
        let mut col = column![
            row![
                ui::label(tr("Rights"), look.font.small, c.muted),
                space::horizontal(),
                ui::badge(
                    if now == Rights::Confirm {
                        tr("reads free · writes ask")
                    } else {
                        now.label()
                    },
                    rights_hue(now)
                ),
            ]
            .align_y(Alignment::Center),
            control,
            muted(rights_text(now)),
        ]
        .spacing(look.space.xs);
        if !self.settings.agent.autonomous
            && !crate::rights_app::agent_forbidden().contains(&Rights::Autonomous)
        {
            col = col.push(
                row![
                    muted(tr("Autonomous mode is off.")),
                    ui::link(
                        tr("Settings"),
                        Message::Sidebar(sidebar::Msg::Ai(
                            crate::modules::ai::chat_app::Msg::OpenSettings,
                        ))
                    ),
                ]
                .spacing(look.space.xs)
                .align_y(Alignment::Center),
            );
        }
        col.into()
    }

    /// The reach before a run: this pane, chosen panes (a chip each) or all panes.
    fn reach_picker<'a>(&'a self, win: &'a Win) -> Element<'a, Message> {
        let look = ui::tokens();
        let state = &win.agent;
        let options: Vec<(Reach, String)> = Reach::ALL
            .into_iter()
            .map(|reach| (reach, reach.to_string()))
            .collect();
        let group = focus::new_group();
        let mut col = column![
            muted(tr("Reach: the panes the AI may read")),
            ui::Segmented::new(options, state.reach, |reach| panel_message(Msg::Reach(
                reach
            )))
            .focus_group(group),
        ]
        .spacing(look.space.xs);
        if state.reach == Reach::Several {
            let cursor = state.choice_cursor.filter(|_| win.sidebar.focused);
            let chips = win
                .tabs
                .iter()
                .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
                .enumerate()
                .map(|(index, pane)| {
                    let on = state.chosen.contains(&pane.id);
                    let message = panel_message(Msg::Choose(pane.id, !on));
                    let inner = button(
                        row![
                            ui::icon(
                                if on { Name::Check } else { Name::Plus },
                                14.0,
                                if on { look.c.accent.text } else { look.c.muted }
                            ),
                            ui::label(short(&App::pane_label(pane)), look.font.small, look.c.text)
                                .wrapping(iced::widget::text::Wrapping::None),
                        ]
                        .spacing(look.space.xs)
                        .align_y(Alignment::Center),
                    )
                    .padding(Padding::from([look.space.xxs + 1.0, look.space.m]))
                    .style(chip_style(on))
                    .on_press(message.clone());
                    let control = focus::control(inner, Spec::press(Some(message)), look.radius.l);
                    focus::ring(control, cursor == Some(index), look.radius.l)
                });
            col = col.push(Row::with_children(chips).spacing(look.space.xs).wrap());
        }
        if let Some(note) = reach_note(win) {
            col = col.push(muted(note));
        }
        col.into()
    }

    /// One step of the log.
    fn log_item<'a>(
        &'a self,
        win: &'a Win,
        run: &'a Run,
        index: usize,
        step: &'a Step,
        rights: Rights,
        first_waiting: bool,
    ) -> Element<'a, Message> {
        let look = ui::tokens();
        let c = &look.c;
        let line = |name: Name, content: String| -> Element<'a, Message> {
            row![
                ui::icon(name, 14.0, c.muted),
                ui::label(content, look.font.small, c.muted).width(Length::Fill)
            ]
            .spacing(look.space.s)
            .align_y(Alignment::Start)
            .into()
        };
        match step {
            Step::Listed { files, cut } => {
                let mut text = crate::modules::ai::tn("listed-the-folder-count-files", *files);
                if *cut {
                    text.push(' ');
                    text.push_str(crate::modules::ai::t("the-listing-is-cut"));
                }
                line(Name::Folder, text)
            }
            Step::Read { path, result } => {
                let path = short(path);
                line(
                    Name::Download,
                    match result {
                        Ok((sent, size)) => crate::modules::ai::ta(
                            "read-path-sent-of-size-bytes-sent",
                            &[
                                ("sent", &sent.to_string()),
                                ("size", &size.to_string()),
                                ("path", &path),
                            ],
                        ),
                        Err(why) => crate::modules::ai::ta(
                            "not-read-path-why",
                            &[("why", why), ("path", &path)],
                        ),
                    },
                )
            }
            Step::Sent { bytes } => line(
                Name::Share,
                // The count is resolved by the message; the provider is put in by hand (the
                // text has no argument for it).
                crate::modules::ai::tn("sent-count-bytes-to-provider", *bytes)
                    .replace("{$provider}", &run.provider_label),
            ),
            // Event hints: what the model was told happened, in a line that stays in the
            // background.
            Step::Hint(text) => line(
                Name::Info,
                fill(tr("Hint to the AI: {text}"), &[("text", &short(text))]),
            ),
            Step::Note(note) => ui::Notice::new(ui::Severity::Warning, short_long(note)).into(),
            Step::Message(message) => boxed(
                column![
                    ui::label(tr("You"), look.font.caption, c.muted),
                    ui::label(message.clone(), look.font.body, c.text),
                ]
                .spacing(look.space.xxs),
                c.accent.soft,
                c.accent.soft,
                1.0,
            ),
            Step::Reply { text, state } => reply_card(text, state),
            Step::Proposal(proposal) => {
                self.proposal_card(win, run, index, proposal, rights, first_waiting)
            }
        }
    }

    /// A proposed command: the approval card while it waits, a result card after.
    fn proposal_card<'a>(
        &'a self,
        win: &'a Win,
        run: &'a Run,
        index: usize,
        proposal: &'a Proposal,
        rights: Rights,
        first_waiting: bool,
    ) -> Element<'a, Message> {
        let look = ui::tokens();
        let c = &look.c;
        let class = classify::classify_with(&proposal.command, &self.agent_guard());
        let verdict = match (&proposal.verdict, &class) {
            (Err(_), _) | (_, Class::Denied(_)) => ui::badge(tr("credential: denied"), Hue::Danger),
            (_, Class::Read(_)) => ui::badge(tr("read"), Hue::Success),
            (_, Class::Write(_)) => ui::badge(tr("writes"), Hue::Warning),
        };
        let target = run.target_of(proposal);
        let mut chips = Row::new().spacing(look.space.xs).align_y(Alignment::Center);
        chips = chips.push(verdict);
        if let Some(target) = target {
            if run.targets.len() > 1 || target.remote {
                chips = chips.push(ui::badge(
                    short(&target.label),
                    if target.remote {
                        Hue::Warning
                    } else {
                        Hue::Neutral
                    },
                ));
            }
        }
        let code = container(mono(
            crate::present_view::shown(proposal.command.as_str()).into_owned(),
            look.font.small,
            c.text,
        ))
        .padding(look.space.s)
        .width(Length::Fill)
        .style(ui::boxed(c.inset, c.border, 1.0, look.radius.m));
        let live = self.agent_live(run, proposal);
        let mut body: Vec<Element<'a, Message>> = Vec::new();
        let mut head = row![container(chips.wrap()).width(Length::Fill)].align_y(Alignment::Center);
        let open = proposal.state == ProposalState::Open && run.phase != Phase::Stopped;
        if open && proposal.verdict.is_ok() && rights >= Rights::Suggest {
            head = head.push(icon_action(
                Name::Stop,
                tr("Panic").to_owned(),
                Kind::Danger,
                Some(panel_message(Msg::Panic)),
            ));
        }
        body.push(head.into());
        body.push(code.into());
        let status = |text: String| -> Element<'a, Message> { muted(text) };
        let mut edge = c.border_strong;
        match &proposal.state {
            _ if proposal.verdict.is_err() => {
                if let Err(refusal) = &proposal.verdict {
                    body.push(
                        ui::label(
                            crate::modules::ai::ta(
                                "not-offered-why",
                                &[("why", &refusal.message())],
                            ),
                            look.font.small,
                            c.danger.text,
                        )
                        .into(),
                    );
                }
                edge = c.danger.solid;
            }
            ProposalState::Open if open && rights == Rights::Suggest => {
                body.push(
                    row![
                        action(
                            tr("Edit"),
                            Kind::Primary,
                            Some(panel_message(Msg::Suggest(index))),
                            Some(shortcut_help(tr("Puts the command into the input line of its pane, never with Enter"), "Alt+E")),
                        ),
                        action(
                            tr("Deny"),
                            Kind::Ghost,
                            Some(panel_message(Msg::Skip(index))),
                            Some(shortcut_help(tr("Drops this command"), "Alt+D")),
                        ),
                    ]
                    .spacing(look.space.s)
                    .into(),
                );
            }
            ProposalState::Open if open && rights >= Rights::Confirm => {
                if live {
                    body.push(
                        ui::label(
                            crate::modules::ai::t("live-host-this-command-needs-your-approval"),
                            look.font.small,
                            c.warning.text,
                        )
                        .into(),
                    );
                }
                edge = if matches!(class, Class::Write(_)) {
                    c.warning.solid
                } else {
                    c.border_strong
                };
                body.push(
                    row![
                        action(
                            tr("Run…"),
                            Kind::Primary,
                            Some(panel_message(Msg::Review(index))),
                            Some(shortcut_help(tr("Asks once more, with the exact command, before it runs"), "Alt+R")),
                        ),
                        action(
                            tr("Edit"),
                            Kind::Secondary,
                            Some(panel_message(Msg::Suggest(index))),
                            Some(shortcut_help(tr("Puts the command into the input line of its pane, never with Enter"), "Alt+E")),
                        ),
                        action(
                            tr("Deny"),
                            Kind::Ghost,
                            Some(panel_message(Msg::Skip(index))),
                            Some(shortcut_help(tr("Drops this command"), "Alt+D")),
                        ),
                    ]
                    .spacing(look.space.s)
                    .into(),
                );
                if first_waiting {
                    body.push(muted(tr("Alt+R run · Alt+E edit · Alt+D deny")));
                }
            }
            ProposalState::Open if open => body.push(status(
                crate::modules::ai::t("not-offered-with-the-rights-read-only").to_owned(),
            )),
            ProposalState::Open | ProposalState::Cancelled => {
                body.push(status(crate::modules::ai::t("cancelled").to_owned()));
            }
            ProposalState::Asked => {
                edge = c.accent.base;
                body.push(status(
                    crate::modules::ai::t("waiting-for-your-approval").to_owned(),
                ));
            }
            ProposalState::Executing => body.push(status(
                crate::modules::ai::t("running-beside-the-pane").to_owned(),
            )),
            ProposalState::Declined => {
                body.push(status(crate::modules::ai::t("declined").to_owned()))
            }
            ProposalState::Skipped => body.push(status(tr("Denied.").to_owned())),
            ProposalState::NotSent(why) => {
                body.push(ui::label(why.clone(), look.font.small, c.warning.text).into())
            }
            ProposalState::Ran { output } => {
                body.push(self.ran_part(win, run, index, proposal, output.as_ref()));
            }
            ProposalState::OutputSent(bytes) => body.push(status(crate::modules::ai::ta(
                "output-sent-bytes-bytes",
                &[("bytes", &bytes.to_string())],
            ))),
        }
        let fill_color = if first_waiting && open {
            c.raised
        } else {
            c.card
        };
        boxed(column(body).spacing(look.space.s), fill_color, edge, 1.0)
    }

    /// What a command that ran shows: where, the exit code, the output (opened with a click)
    /// and the button that sends the output to the agent.
    fn ran_part<'a>(
        &'a self,
        win: &'a Win,
        run: &'a Run,
        index: usize,
        proposal: &'a Proposal,
        output: Option<&'a Output>,
    ) -> Element<'a, Message> {
        let look = ui::tokens();
        let c = &look.c;
        let pane = short(run.target_of(proposal).map_or("", |t| t.label.as_str()));
        let Some(output) = output else {
            return muted(crate::modules::ai::ta("ran-in-pane", &[("pane", &pane)]));
        };
        let opened = win.agent.expanded.contains(&index);
        let exit = match output.exit {
            Some(0) => ui::badge(tr("exit 0"), Hue::Success),
            Some(code) => ui::badge(
                fill(tr("exit {code}"), &[("code", &code.to_string())]),
                Hue::Danger,
            ),
            None => ui::badge(tr("exit ?"), Hue::Neutral),
        };
        let toggle_message = panel_message(Msg::Toggle(index));
        let toggle = focus::control(
            button(
                row![
                    ui::icon(
                        if opened {
                            Name::ChevronDown
                        } else {
                            Name::ChevronRight
                        },
                        14.0,
                        c.muted
                    ),
                    ui::label(
                        crate::modules::ai::ta(
                            "ran-in-pane-exit-code-exit-bytes-bytes-of",
                            &[
                                (
                                    "exit",
                                    &output
                                        .exit
                                        .map_or_else(|| "?".to_owned(), |c| c.to_string())
                                ),
                                ("bytes", &output.text.len().to_string()),
                                ("pane", &pane),
                            ],
                        ),
                        look.font.small,
                        c.muted,
                    )
                    .width(Length::Fill),
                    exit,
                ]
                .spacing(look.space.s)
                .align_y(Alignment::Center),
            )
            .padding(look.space.xxs)
            .width(Length::Fill)
            .style(ui::button::style(Kind::Ghost))
            .on_press(toggle_message.clone()),
            Spec::press(Some(toggle_message)),
            look.radius.l,
        );
        let mut col = column![toggle].spacing(look.space.s);
        if opened {
            col = col.push(
                container(mono(output_excerpt(&output.text), look.font.small, c.text))
                    .padding(look.space.s)
                    .width(Length::Fill)
                    .style(ui::boxed(c.inset, c.border, 1.0, look.radius.m)),
            );
        }
        if run.phase != Phase::Stopped {
            col = col.push(action(
                crate::modules::ai::t("send-output-to-the-agent"),
                Kind::Secondary,
                Some(panel_message(Msg::SendOutput(index))),
                Some(tr("Nothing goes to the AI provider before this click").to_owned()),
            ));
        }
        col.into()
    }

    /// Whether the pane of `proposal` is a live host.
    pub(super) fn agent_live(&self, run: &Run, proposal: &Proposal) -> bool {
        run.target_of(proposal)
            .and_then(|target| self.any_pane(target.pane))
            .is_some_and(|pane| self.guard_live(pane))
    }

    /// The banner across the window while autonomous mode is on (or armed): what it means,
    /// since when, the panic button and a way to the panel. `None` otherwise.
    pub(crate) fn agent_banner<'a>(&'a self, win: &'a Win) -> Option<Element<'a, Message>> {
        let forbidden = self.agent_forbidden();
        let snap = bar::snapshot(&win.agent, &forbidden);
        (snap.rights == Rights::Autonomous).then(|| {
            let look = ui::tokens();
            let tone = look.c.danger;
            let line = row![
                ui::icon(Name::Warning, 18.0, tone.text),
                ui::label(tr("AI autonomous"), look.font.body, tone.text).font(fonts::UI_SEMIBOLD),
                ui::label(self.autonomous_text(win), look.font.body, tone.text),
                ui::label(
                    tr("Every command runs without asking. Live hosts still ask."),
                    look.font.small,
                    tone.text
                )
                .width(Length::Fill),
                ui::link(
                    tr("Show panel"),
                    Message::Sidebar(sidebar::Msg::Agent(Msg::Open))
                ),
                panic_button(),
            ]
            .spacing(look.space.m)
            .align_y(Alignment::Center);
            container(line)
                .padding([look.space.s, look.space.l])
                .width(Length::Fill)
                .style(ui::boxed(tone.soft, tone.solid, 2.0, 0.0))
                .into()
        })
    }

    /// The status bar item: a red pill with the panic button while the agent is active (or has
    /// a report to show).
    pub(crate) fn agent_status_item(
        &self,
        id: &str,
        win: &Win,
    ) -> Option<crate::plugin_app::view::BarView> {
        let snap = bar::snapshot(&win.agent, &self.agent_forbidden());
        let (text, tip, msg) = if snap.active || snap.rights == Rights::Autonomous {
            (
                if snap.rights == Rights::Autonomous {
                    tr("AI autonomous · Panic")
                } else {
                    tr("AI active · Panic")
                },
                panic_help(),
                Msg::Panic,
            )
        } else if snap.panic.is_none() && self.agent_docs_waiting() > 0 {
            return Some(crate::plugin_app::view::BarView {
                plugin: String::new(),
                id: id.to_owned(),
                text: count_text(
                    self.agent_docs_waiting(),
                    "1 draft waiting",
                    "{count} drafts waiting",
                ),
                tip: tr("Shows the drafts of the AI agent").to_owned(),
                kind: crate::theme::PillKind::Purple,
                command: None,
                tree: None,
                agent: Some(Msg::Open),
            });
        } else if snap.panic.is_some() {
            (
                tr("AI stopped · report"),
                tr("Shows the report of the panic button").to_owned(),
                Msg::Open,
            )
        } else {
            return None;
        };
        Some(crate::plugin_app::view::BarView {
            plugin: String::new(),
            id: id.to_owned(),
            text: text.to_owned(),
            tip,
            kind: crate::theme::PillKind::Red,
            command: None,
            tree: None,
            agent: Some(msg),
        })
    }

    /// Whether the agent is active in any window (a second's tick redraws the elapsed times).
    pub(crate) fn agent_ticking(&self) -> bool {
        let forbidden = self.agent_forbidden();
        self.windows().any(|win| {
            let snap = bar::snapshot(&win.agent, &forbidden);
            snap.active || snap.rights == Rights::Autonomous
        })
    }
}

fn shortcut_help(what: &str, keys: &str) -> String {
    format!("{what} ({keys})")
}

/// A note of the model's side, cut to a readable length.
fn short_long(note: &str) -> String {
    crate::cleantext::one_line_max(&crate::present_view::shown(note), 400)
}

/// The first lines of an output, cut; masked in presentation mode.
fn output_excerpt(output: &str) -> String {
    let shown = crate::present_view::shown(output);
    let mut text: String = shown
        .lines()
        .take(OUTPUT_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if text.chars().count() > OUTPUT_CHARS {
        text = text.chars().take(OUTPUT_CHARS).collect();
    }
    if text.len() < shown.trim_end().len() {
        text.push_str("\n…");
    }
    text
}

/// A chip that can be ticked (a pane of the reach).
fn chip_style(on: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let look = ui::tokens();
        let c = &look.c;
        let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(
                if on {
                    c.accent.soft
                } else if hot {
                    c.raised
                } else {
                    c.inset
                }
                .into(),
            ),
            text_color: c.text,
            border: iced::Border {
                color: if on { c.accent.base } else { c.border_strong },
                width: 1.0,
                radius: look.radius.pill.into(),
            },
            shadow: iced::Shadow::default(),
            snap: false,
        }
    }
}

/// The answer of the model.
fn reply_card<'a>(answer: &'a str, state: &'a ReplyState) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let mut parts: Vec<Element<'a, Message>> = vec![row![
        ui::icon(Name::Sparkles, 14.0, c.accent.text),
        ui::label(tr("AI"), look.font.caption, c.muted)
    ]
    .spacing(look.space.xs)
    .align_y(Alignment::Center)
    .into()];
    if !answer.is_empty() {
        // Masked whole before it is parsed (see the chat's answers).
        parts.extend(crate::host_info_app::markdown(
            &crate::present_view::shown(answer),
            false,
            look.font.small,
        ));
    }
    match state {
        ReplyState::Streaming => parts.push(muted(
            crate::modules::ai::t("waiting-for-the-answer").to_owned(),
        )),
        ReplyState::Cancelled => parts.push(muted(crate::modules::ai::t("cancelled").to_owned())),
        ReplyState::Failed(why) => {
            parts.push(ui::Notice::new(ui::Severity::Error, why.clone()).into())
        }
        ReplyState::Done => {}
    }
    boxed(column(parts).spacing(look.space.xs), c.card, c.border, 1.0)
}

/// The report of a panic: what ran, what was ended, which rights were taken back. It stays
/// until the user dismisses it.
fn panic_report<'a>(report: &panic::Report) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let mut col = column![row![
        ui::icon(Name::Stop, 18.0, c.danger.text),
        ui::label(tr("Panic: the AI was stopped"), look.font.heading, c.text)
            .font(fonts::UI_SEMIBOLD),
    ]
    .spacing(look.space.s)
    .align_y(Alignment::Center)]
    .spacing(look.space.s);
    for line in report.lines() {
        col = col.push(ui::label(short_long(&line), look.font.small, c.text));
    }
    col = col.push(row![
        space::horizontal(),
        action(
            tr("Dismiss"),
            Kind::Secondary,
            Some(panel_message(Msg::DismissReport)),
            Some(tr("Hides this report").to_owned())
        )
    ]);
    boxed(col, c.danger.soft, c.danger.solid, 1.0)
}

/// The commands that run now: what, where, how long, and a button that ends it.
fn running_strip<'a>(snap: &bar::Snapshot) -> Vec<Element<'a, Message>> {
    let look = ui::tokens();
    let c = &look.c;
    snap.running
        .iter()
        .map(|line| {
            let place = if line.invisible {
                tr("beside the pane")
            } else {
                tr("in the pane")
            };
            let mut meta = fill(
                tr("on {pane} · {place}"),
                &[("pane", &short(&line.pane)), ("place", place)],
            );
            if let Some(elapsed) = line.elapsed {
                meta.push_str(" · ");
                meta.push_str(&clock_text(elapsed));
            }
            let card = row![
                ui::icon(Name::Terminal, 16.0, c.accent.text),
                column![
                    mono(short(&line.command), look.font.small, c.text),
                    muted(meta),
                ]
                .spacing(look.space.xxs)
                .width(Length::Fill),
                action(
                    tr("Cancel"),
                    Kind::Danger,
                    Some(panel_message(Msg::Stop)),
                    Some(tr("Ends this command and the run").to_owned()),
                ),
            ]
            .spacing(look.space.s)
            .align_y(Alignment::Center);
            boxed(card, c.card, c.accent.base, 1.0)
        })
        .collect()
}

/// The panes of a run as chips (the reach while it goes on; it cannot change then) and its
/// folder, in one wrapping line.
fn reach_chips<'a>(run: &'a Run) -> Element<'a, Message> {
    let look = ui::tokens();
    let mut chips = Row::new()
        .spacing(look.space.xs)
        .push(muted(crate::modules::ai::t("reach").to_owned()));
    for target in &run.targets {
        chips = chips.push(ui::badge(
            short(&target.label),
            if target.remote {
                Hue::Warning
            } else {
                Hue::Info
            },
        ));
    }
    if run.targets.iter().any(|target| target.remote) {
        chips = chips.push(ui::badge(
            crate::modules::ai::t("ssh-host-read-only"),
            Hue::Warning,
        ));
    }
    if let Some(folder) = &run.folder {
        let path = crate::present_view::shown(folder.path().to_string_lossy());
        chips = chips.push(crate::tip::tip(
            ui::badge(short(&tail(&path)), Hue::Neutral),
            tr("Folder: {path}").replace("{path}", &path),
            crate::tip::Position::Top,
        ));
    }
    container(chips.wrap()).width(Length::Fill).into()
}

/// The last two parts of a path ("…/project/logs").
fn tail(path: &str) -> String {
    let parts: Vec<&str> = path.trim_end_matches('/').rsplit('/').take(2).collect();
    match parts.as_slice() {
        [last, before] if !before.is_empty() => format!("…/{before}/{last}"),
        _ => path.to_owned(),
    }
}

/// Why the run will not work in every pane the reach names (more panes than the agent takes, or
/// as many ticked as can be).
pub(super) fn reach_note(win: &Win) -> Option<String> {
    let max = MAX_PANES.to_string();
    match win.agent.reach {
        Reach::All => {
            let count: usize = win.tabs.iter().map(|tab| tab.panes.iter().count()).sum();
            (count > MAX_PANES).then(|| {
                crate::modules::ai::ta(
                    "the-window-has-count-panes-the-agent-works-in",
                    &[("count", &count.to_string()), ("max", &max)],
                )
            })
        }
        Reach::Several => (win.agent.chosen.len() >= MAX_PANES)
            .then(|| crate::modules::ai::ta("at-most-max-panes-can-be-chosen", &[("max", &max)])),
        Reach::One => None,
    }
}

/// The warning before autonomous mode, as a dialog that fills the panel: Cancel has the focus.
fn autonomous_dialog<'a>() -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let point = |text: &'static str| -> Element<'a, Message> {
        row![
            ui::icon(Name::Check, 14.0, c.warning.text),
            ui::label(tr(text), look.font.body, c.text).width(Length::Fill),
        ]
        .spacing(look.space.s)
        .align_y(Alignment::Start)
        .into()
    };
    let body = column![
        ui::label(
            tr("The agent will run every command it proposes without asking you."),
            look.font.body,
            c.text
        ),
        point("Commands that change or delete something and redirections run too."),
        point("There is no time limit: it lasts until you stop it."),
        point("Live hosts still ask every time. Credentials stay closed."),
        point("It applies to this window only and is never saved."),
        ui::label(
            tr("The panic button in the bar, in the status bar and Ctrl+Shift+Alt+S end it at once."),
            look.font.small,
            c.muted
        ),
    ]
    .spacing(look.space.s);
    let cancel = panel_message(Msg::Autonomous(false));
    let on = panel_message(Msg::Autonomous(true));
    let buttons = vec![
        focus::control(
            ui::button_of(tr("Cancel"), Kind::Secondary).on_press(cancel.clone()),
            Spec::press(Some(cancel)),
            look.radius.l,
        ),
        focus::control(
            ui::button_of(crate::modules::ai::t("autonomous-switch-on"), Kind::Danger)
                .on_press(on.clone()),
            Spec::press(Some(on)),
            look.radius.l,
        ),
    ];
    scrollable(
        ui::Dialog::new(tr("Switch on autonomous mode?"))
            .mark(Name::Warning, Hue::Warning)
            .body(body)
            .buttons(buttons)
            .footnote(tr("Cancel has the focus: Enter does not switch it on."))
            .max_width(360.0),
    )
    .height(Length::Fill)
    .into()
}

// ---------------------------------------------------------------------------------------------
// Drafts of documents and the offer to keep a history (session end), as cards
// ---------------------------------------------------------------------------------------------

impl App {
    /// Drafts of documents and offers to keep a history that wait for the user.
    pub(super) fn agent_docs_waiting(&self) -> usize {
        let docs = &self.ai.session_docs;
        docs.drafts.len() + usize::from(docs.offer.is_some())
    }

    /// The cards of the drafts and of the offer to keep a history, for the agent panel.
    pub(super) fn agent_docs_view<'a>(&'a self) -> Vec<Element<'a, Message>> {
        let docs = &self.ai.session_docs;
        let mut cards: Vec<Element<'a, Message>> = docs.drafts.iter().map(draft_card).collect();
        if let Some(offer) = &docs.offer {
            cards.push(offer_card(offer.messages));
        }
        cards
    }
}

/// A draft of a runbook or a host note: what it is and where it goes, the text (to edit), the
/// secrets replaced, and Save, Edit or Discard. Nothing is written before Save.
fn draft_card(draft: &super::session::Draft) -> Element<'_, Message> {
    use super::session::DraftKind;
    let look = ui::tokens();
    let c = &look.c;
    let id = draft.id;
    let heading = match draft.kind {
        DraftKind::Runbook => crate::modules::ai::ta(
            "doc-card-runbook",
            &[(
                "title",
                &crate::cleantext::one_line_max(&draft.runbook_title(), 60),
            )],
        ),
        DraftKind::HostNote => crate::modules::ai::t("doc-card-note").to_owned(),
    };
    let mut parts: Vec<Element<'_, Message>> = vec![row![
        ui::badge(tr("Draft"), Hue::Purple),
        ui::label(heading, look.font.body, c.text)
            .font(fonts::UI_SEMIBOLD)
            .width(Length::Fill),
    ]
    .spacing(look.space.s)
    .align_y(Alignment::Center)
    .into()];
    if draft.suspect {
        parts.push(
            ui::Notice::new(
                ui::Severity::Warning,
                crate::modules::ai::t("doc-card-suspect"),
            )
            .into(),
        );
    }
    match draft.kind {
        DraftKind::Runbook => {
            let name = crate::modules::ai::session_doc::file_name(&draft.runbook_title());
            parts.push(muted(crate::modules::ai::ta(
                "doc-card-target-runbook",
                &[("name", &name)],
            )));
        }
        DraftKind::HostNote => {
            parts.push(muted(crate::modules::ai::t("doc-card-target-note")));
            parts.push(
                crate::present_view::text_input(
                    crate::modules::ai::t("doc-card-host"),
                    &draft.host,
                )
                .on_input(move |host| panel_message(Msg::DraftHost(id, host)))
                .size(look.font.small)
                .padding(look.space.s)
                .width(Length::Fill)
                .style(ui::input_style(look.radius.l))
                .into(),
            );
        }
    }
    match &draft.editor {
        Some(editor) => parts.push(
            iced::widget::text_editor(editor)
                .on_action(move |action| {
                    panel_message(Msg::DraftEditor(id, super::app::EditorAction(action)))
                })
                .height(Length::Fixed(crate::theme::dim::scaled(220.0)))
                .size(look.font.small)
                .font(fonts::TERMINAL_FONT)
                .padding(look.space.s)
                .style(crate::overlay::editor_style(look.radius.l))
                .highlight_with::<crate::present_view::Hide>(
                    crate::present_view::generation(),
                    crate::present_view::hide_format,
                )
                .into(),
        ),
        None => {
            let lines = super::draft_app::PREVIEW_LINES;
            let mut shown: String = draft
                .text
                .lines()
                .take(lines)
                .collect::<Vec<_>>()
                .join("\n");
            if draft.text.lines().count() > lines {
                shown.push_str("\n…");
            }
            parts.push(
                container(mono(shown, look.font.small, c.text))
                    .padding(look.space.s)
                    .width(Length::Fill)
                    .style(ui::boxed(c.inset, c.border, 1.0, look.radius.m))
                    .into(),
            );
            if draft.kind == DraftKind::HostNote && !draft.provenance.is_empty() {
                parts.push(muted(draft.provenance.clone()));
            }
        }
    }
    if draft.redacted > 0 {
        parts.push(
            ui::badge(
                crate::modules::ai::tn("doc-card-redacted", draft.redacted),
                Hue::Success,
            )
            .into(),
        );
    }
    if let Some(error) = &draft.error {
        parts.push(ui::Notice::new(ui::Severity::Warning, error.clone()).into());
    }
    let edit = if draft.editor.is_some() {
        action(
            tr("Done"),
            Kind::Secondary,
            Some(panel_message(Msg::DraftDone(id))),
            None,
        )
    } else {
        action(
            tr("Edit"),
            Kind::Secondary,
            Some(panel_message(Msg::DraftEdit(id))),
            None,
        )
    };
    parts.push(
        row![
            action(
                tr("Save"),
                Kind::Primary,
                Some(panel_message(Msg::DraftSave(id))),
                Some(tr("Writes the draft; nothing is written before").to_owned()),
            ),
            edit,
            action(
                tr("Discard"),
                Kind::Ghost,
                Some(panel_message(Msg::DraftDiscard(id))),
                None,
            ),
        ]
        .spacing(look.space.s)
        .into(),
    );
    boxed(
        column(parts).spacing(look.space.s),
        c.raised,
        c.purple.solid,
        1.0,
    )
}

/// "Save this session to the case file?" with Save and Discard.
fn offer_card<'a>(messages: usize) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let parts: Vec<Element<'a, Message>> = vec![
        ui::label(
            crate::modules::ai::t("history-offer-question"),
            look.font.body,
            c.text,
        )
        .font(fonts::UI_SEMIBOLD)
        .into(),
        muted(crate::modules::ai::tn("history-offer-hint", messages)),
        row![
            action(
                tr("Save"),
                Kind::Primary,
                Some(panel_message(Msg::KeepHistory(true))),
                None
            ),
            action(
                tr("Discard"),
                Kind::Ghost,
                Some(panel_message(Msg::KeepHistory(false))),
                None
            ),
        ]
        .spacing(look.space.s)
        .into(),
    ];
    boxed(
        column(parts).spacing(look.space.s),
        c.raised,
        c.info.solid,
        1.0,
    )
}
