// SPDX-License-Identifier: GPL-3.0-or-later
//! The confirmation before a runbook step runs: which pane it goes to (the focused one
//! first, the arrows choose another one of the tab), a field for each variable, the command
//! exactly as it will be sent, and the buttons. Nothing is sent without it.
//!
//! The card only collects the answer. What happens with the command afterwards is the app's
//! business (`App::runbook_run`): it takes the path of a paste, with the broadcast, its
//! confirmations and the live host guard.
//!
//! Keys: Ctrl+Enter runs, Escape cancels; Tab and Shift+Tab move between the controls, Enter
//! and Space press the button with the focus (Cancel at first: a held Enter that opened the
//! card cannot also run it), Left and Right choose the pane.

use crate::present_view::{text, text_input};
use std::collections::BTreeMap;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, scrollable, space};
use iced::{Element, Length, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::i18n::{count_text, fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::rules::template;
use crate::runbook::{self, Step};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Fields shown without scrolling.
const FIELDS_WITHOUT_SCROLL: usize = 4;

/// Id of the scrollable around many fields.
const FIELDS_SCROLL: &str = "runbook-fields";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Text typed into the field with this index.
    Input(usize, String),
    /// Another pane: one back (`false`) or forward (`true`).
    Pane(bool),
    Run,
    Cancel,
}

/// What the app has to do after a message.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Cancel,
    /// Send `command` (with Enter) to `pane`, the way a paste goes.
    Run {
        pane: PaneId,
        command: String,
    },
}

/// A pane the step can go to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub pane: PaneId,
    /// How the card names it (its host, else its name, else `#id`).
    pub label: String,
    /// How many panes it reaches (more than one while it takes part in a broadcast).
    pub reach: usize,
}

/// One variable's field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub value: String,
    /// Something was removed from what was typed (a line break, a control character) or it
    /// was cut.
    pub cleaned: bool,
}

/// The open card.
pub struct State {
    /// The runbook's title and the step's number (1-based) of how many.
    pub runbook: String,
    pub number: usize,
    pub total: usize,
    pub step: Step,
    pub fields: Vec<Field>,
    pub targets: Vec<Target>,
    /// Index into `targets`.
    pub target: usize,
    /// The keyboard focus: the pane choice, the fields, Cancel, Run.
    pub focus: focus::Ring,
}

impl State {
    /// A card for `step`; `remembered` holds the values typed for this runbook before,
    /// `targets` the panes (never empty), `target` the one chosen first.
    pub fn new(
        runbook: String,
        (number, total): (usize, usize),
        step: Step,
        remembered: &BTreeMap<String, String>,
        targets: Vec<Target>,
        target: usize,
    ) -> Self {
        let fields = step
            .variables
            .iter()
            .map(|name| Field {
                name: name.clone(),
                value: remembered
                    .get(name)
                    .map(|value| template::clean_value(value).0)
                    .unwrap_or_default(),
                cleaned: false,
            })
            .collect();
        Self {
            runbook,
            number,
            total,
            step,
            fields,
            target: target.min(targets.len().saturating_sub(1)),
            targets,
            // Slot 0 is the pane choice: the first field, else Cancel.
            focus: focus::Ring::starting_at(1),
        }
    }

    /// The id of field `index` (for focus).
    pub fn field_id(index: usize) -> iced::widget::Id {
        iced::widget::Id::from(format!("runbook-field-{index}"))
    }

    /// The task that puts the text cursor into the first field, or takes it from every field.
    pub fn focus_first(&self) -> Task<Msg> {
        if self.fields.is_empty() {
            focus::release_text()
        } else {
            iced::widget::operation::focus(Self::field_id(0))
        }
    }

    /// The values as typed so far, by variable name.
    pub fn values(&self) -> BTreeMap<String, String> {
        self.fields
            .iter()
            .map(|field| (field.name.clone(), field.value.clone()))
            .collect()
    }

    /// The command that would be sent now, or why there is none.
    pub fn command(&self) -> Result<String, &'static str> {
        runbook::command(&self.step, &self.values())
            .map_err(|error| runbook::render_error_text(&error))
    }

    pub fn update(&mut self, msg: Msg) -> Outcome {
        match msg {
            Msg::Input(index, raw) => {
                if let Some(field) = self.fields.get_mut(index) {
                    let (value, cleaned) = template::clean_value(&raw);
                    field.value = value;
                    field.cleaned = cleaned;
                }
                Outcome::Nothing
            }
            Msg::Pane(forward) => {
                self.target = if forward {
                    (self.target + 1).min(self.targets.len().saturating_sub(1))
                } else {
                    self.target.saturating_sub(1)
                };
                Outcome::Nothing
            }
            Msg::Cancel => Outcome::Cancel,
            Msg::Run => match (self.command(), self.targets.get(self.target)) {
                (Ok(command), Some(target)) => Outcome::Run {
                    pane: target.pane,
                    command,
                },
                _ => Outcome::Nothing,
            },
        }
    }

    /// Feeds a key to the keyboard focus (Tab, Shift+Tab, Enter and Space on the buttons,
    /// Left and Right on the pane choice). Returns the message of the activated control and
    /// what to do with the iced focus.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        let slots = focus::slots(Scope::RunbookCard);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self.focus.current().map_or_else(Task::none, |index| {
                    Task::batch([
                        focus::move_task(&slots, index),
                        focus::scroll_into_view(
                            FIELDS_SCROLL.into(),
                            focus::slot_id(Scope::RunbookCard, index),
                        ),
                    ])
                });
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::RunbookCard, index), Task::none())
            }
            Effect::Adjust(index, delta) => (
                focus::adjust::<Msg>(Scope::RunbookCard, index, delta),
                Task::none(),
            ),
            Effect::Ignored => (None, Task::none()),
        }
    }

    /// Builds the card once, so the controls register for the keyboard focus (tests).
    #[cfg(test)]
    pub fn rebuild(&self) {
        let _ = self.panel(f32::MAX);
    }

    /// The modal card over the whole window.
    pub fn view(&self, anim: f32) -> Element<'_, Msg> {
        responsive(move |window| {
            let card = overlay::card(self.panel(window.height), CardKind::Panel, anim)
                .width(Length::Fixed(dim::scaled(520.0).min(window.width)));
            overlay::modal(card, Place::Center, Some(Msg::Cancel), anim)
        })
        .into()
    }

    fn panel(&self, window_height: f32) -> Element<'_, Msg> {
        let t = theme::tokens();
        focus::scoped(Scope::RunbookCard, self.focus.shown(), || {
            let title = fill(
                tr("Run step {number} of {total}?"),
                &[
                    ("number", &self.number.to_string()),
                    ("total", &self.total.to_string()),
                ],
            );
            let header = row![
                overlay::icon_tile(Glyph::Prompt, PillKind::Verdigris),
                column![
                    overlay::title_sized(title, dim::scaled(17.0)),
                    overlay::hint(self.runbook.clone()),
                ]
                .spacing(dim::space_xxs())
                .width(Length::Fill),
            ]
            .spacing(dim::space_l())
            .align_y(iced::Alignment::Center);

            let mut content = column![header, self.pane_choice()].spacing(dim::scaled(16.0));

            if !self.fields.is_empty() {
                let fields: Vec<Element<'_, Msg>> = self
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(index, field)| self.field(index, field))
                    .collect();
                let fields: Element<'_, Msg> = if fields.len() > FIELDS_WITHOUT_SCROLL {
                    let height =
                        (fields.len() as f32 * dim::scaled(72.0)).min(window_height * 0.35);
                    scrollable(container(column(fields).spacing(dim::space_l())).padding(
                        iced::Padding {
                            right: dim::space_l(),
                            ..iced::Padding::ZERO
                        },
                    ))
                    .id(FIELDS_SCROLL)
                    .direction(theme::scroll_vertical())
                    .style(theme::scrollbar_style)
                    .height(Length::Fixed(height))
                    .into()
                } else {
                    column(fields).spacing(dim::space_l()).into()
                };
                content = content.push(fields);
            }

            let command = self.command();
            let shown = match &command {
                Ok(command) => command.clone(),
                Err(_) => self.step.code.clone(),
            };
            let preview = overlay::inset(
                scrollable(
                    text(shown)
                        .size(dim::font_small())
                        .font(fonts::TERMINAL_FONT)
                        .color(t.text_icon),
                )
                .direction(theme::scroll_vertical())
                .style(theme::scrollbar_style),
            )
            .padding([dim::space_m(), dim::space_l()])
            .max_height(window_height * 0.3)
            .width(Length::Fill);
            content = content.push(
                column![overlay::section_label(tr("Command")), preview].spacing(dim::space_s()),
            );

            let mut notes: Vec<Element<'_, Msg>> = Vec::new();
            if let Err(reason) = command {
                notes.push(overlay::hint_colored(reason, t.copper_text));
            }
            if !self.fields.is_empty() {
                notes.push(overlay::hint(tr(
                    "Each value is quoted for the shell as one word.",
                )));
            }
            let reach = self
                .targets
                .get(self.target)
                .map_or(1, |target| target.reach);
            if reach > 1 {
                notes.push(overlay::hint_colored(
                    count_text(
                        reach,
                        "With the broadcast it goes to 1 pane.",
                        "With the broadcast it goes to {count} panes.",
                    ),
                    t.copper_text,
                ));
            }
            notes.push(overlay::hint(tr("Enter is sent after the command.")));
            notes.push(overlay::hint(tr("Ctrl+Enter runs, Esc cancels.")));
            content = content.push(column(notes).spacing(dim::space_xxs()));

            let radius = dim::radius_button_large();
            let cancel = focus::control(
                overlay::action(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Cancel)),
                Spec::press(Some(Msg::Cancel)),
                radius,
            );
            let run = self.command().is_ok().then_some(Msg::Run);
            let run = focus::control(
                overlay::action(tr("Run"), ButtonKind::Primary, run.clone()),
                Spec::press(run),
                radius,
            );
            content = content.push(row![space::horizontal(), cancel, run].spacing(dim::space_m()));

            container(content).padding(dim::scaled(22.0)).into()
        })
    }

    /// "Pane: ‹ label ›": Left and Right (or the arrows) choose.
    fn pane_choice(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let back = (self.target > 0).then_some(Msg::Pane(false));
        let forward = (self.target + 1 < self.targets.len()).then_some(Msg::Pane(true));
        let label = self
            .targets
            .get(self.target)
            .map_or_else(String::new, |target| target.label.clone());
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
        overlay::labeled(tr("Pane"), choice)
    }

    fn field<'a>(&'a self, index: usize, field: &'a Field) -> Element<'a, Msg> {
        let id = Self::field_id(index);
        // No submit: Enter in a field does not run the step (Ctrl+Enter does).
        let input = text_input(&field.name, &field.value)
            .id(id.clone())
            .on_input(move |text| Msg::Input(index, text))
            .size(dim::font_ui())
            .padding(dim::scaled(10.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        let input = focus::control(input, Spec::text(id), dim::radius_button());
        let mut content =
            column![overlay::labeled(field.name.clone(), input)].spacing(dim::space_xs());
        if field.cleaned {
            content = content.push(overlay::hint_colored(
                tr("Line breaks and control characters were removed, or the value was cut."),
                theme::tokens().copper_text,
            ));
        }
        content.into()
    }
}

/// Ctrl+Enter runs, wherever the focus is.
pub fn is_run_chord(key: &Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Named(Named::Enter)) && modifiers.control() && !modifiers.alt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(code: &str) -> State {
        let book = runbook::parse(&format!("```\n{code}\n```"));
        let targets = vec![
            Target {
                pane: 1,
                label: "#1".into(),
                reach: 1,
            },
            Target {
                pane: 2,
                label: "web01".into(),
                reach: 3,
            },
        ];
        State::new(
            "Book".into(),
            (1, 1),
            book.steps[0].clone(),
            &BTreeMap::from([("host".to_owned(), "db\n1".to_owned())]),
            targets,
            0,
        )
    }

    #[test]
    fn the_card_runs_only_a_command_that_could_be_built() {
        let mut state = card("ssh {{host}} {{cmd}}");
        // A remembered value comes in cleaned.
        assert_eq!(state.fields[0].value, "db1");
        // An empty value is an empty word, as for rule placeholders.
        assert_eq!(
            state.update(Msg::Run),
            Outcome::Run {
                pane: 1,
                command: "ssh 'db1' ''".into()
            }
        );
        assert_eq!(
            state.update(Msg::Input(1, "up\ntime".into())),
            Outcome::Nothing
        );
        assert!(state.fields[1].cleaned);
        assert_eq!(
            state.update(Msg::Run),
            Outcome::Run {
                pane: 1,
                command: "ssh 'db1' 'uptime'".into()
            }
        );
        let _ = state.update(Msg::Input(1, "it's".into()));
        assert!(state.command().is_err());
        assert_eq!(state.update(Msg::Run), Outcome::Nothing);
        assert_eq!(state.update(Msg::Cancel), Outcome::Cancel);
    }

    #[test]
    fn the_pane_choice_stays_within_the_targets() {
        let mut state = card("uptime");
        assert!(state.fields.is_empty());
        let _ = state.update(Msg::Pane(false));
        assert_eq!(state.target, 0);
        let _ = state.update(Msg::Pane(true));
        let _ = state.update(Msg::Pane(true));
        assert_eq!(state.target, 1);
        assert_eq!(
            state.update(Msg::Run),
            Outcome::Run {
                pane: 2,
                command: "uptime".into()
            }
        );
        state.rebuild();
    }

    #[test]
    fn the_focus_starts_on_cancel_without_fields_and_enter_cancels() {
        let mut state = card("uptime");
        state.rebuild();
        let (message, _) = state.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert_eq!(message, Some(Msg::Cancel));
        // Tab reaches Run; Right on the pane choice chooses the next pane.
        let (message, _) = state.key(&Key::Named(Named::Tab), Modifiers::empty());
        assert_eq!(message, None);
        let (message, _) = state.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert_eq!(message, Some(Msg::Run));
        assert!(is_run_chord(&Key::Named(Named::Enter), Modifiers::CTRL));
        assert!(!is_run_chord(&Key::Named(Named::Enter), Modifiers::empty()));
    }
}
