// SPDX-License-Identifier: GPL-3.0-or-later
//! The small card that asks for the values of a snippet's placeholders before the
//! snippet is inserted: the snippet's name as the title, one field for each
//! different placeholder (in the order they appear), and a one-line preview of the
//! text that will be inserted.
//!
//! The card only collects values. What happens with the text afterwards is the
//! app's business (`App::snippet_send`): it takes the same path as a paste, with
//! all its confirmations and the live host guard.
//!
//! Keys: Enter in a field inserts, Ctrl+Enter inserts from anywhere, Escape
//! cancels, Tab and Shift+Tab move between the fields and the buttons.

use crate::present_view::{text, text_input};
use std::collections::HashMap;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, scrollable, space};
use iced::{Element, Length, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::i18n::tr;
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::snippets::{self, Insertion, Snippet};
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Fields shown without scrolling.
const FIELDS_WITHOUT_SCROLL: usize = 4;

/// Id of the scrollable around many fields.
const FIELDS_SCROLL: &str = "snippet-fields";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Text typed into the field with this index.
    Input(usize, String),
    Insert,
    Cancel,
}

/// What the app has to do after a message.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Cancel,
    /// Insert this; the values are remembered for the next use of the snippet.
    Insert {
        insertion: Insertion,
        values: HashMap<String, String>,
    },
}

/// One placeholder's field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub value: String,
    /// Something was removed from what was typed (a line break, a control character).
    pub cleaned: bool,
}

/// The open card.
pub struct State {
    pub snippet: Snippet,
    pub fields: Vec<Field>,
    /// The keyboard focus (which control the ring is on); the first field first.
    pub focus: focus::Ring,
    /// The pane that had the focus when the card opened (the snippet's scope was checked for
    /// it); the app inserts only while it still has the focus.
    pub pane: Option<crate::session::PaneId>,
    /// The plugin the snippet comes from, if any (see `App::snippet_send`).
    pub plugin: Option<String>,
}

impl State {
    /// A card for `snippet`; `remembered` holds the values of the last use in this run.
    pub fn new(snippet: Snippet, remembered: Option<&HashMap<String, String>>) -> Self {
        let fields = snippets::placeholders(&snippet.text)
            .into_iter()
            .map(|name| {
                let value = remembered
                    .and_then(|values| values.get(&name))
                    .map(|value| snippets::sanitize_value(value).0)
                    .unwrap_or_default();
                Field {
                    name,
                    value,
                    cleaned: false,
                }
            })
            .collect();
        Self {
            snippet,
            fields,
            focus: focus::Ring::starting_at(0),
            pane: None,
            plugin: None,
        }
    }

    /// The id of field `index` (for focus).
    pub fn field_id(index: usize) -> iced::widget::Id {
        iced::widget::Id::from(format!("snippet-field-{index}"))
    }

    /// The task that puts the text cursor into the first field.
    pub fn focus_first(&self) -> Task<Msg> {
        if self.fields.is_empty() {
            Task::none()
        } else {
            iced::widget::operation::focus(Self::field_id(0))
        }
    }

    /// Gives the keys back after a question on top of the card: the field the focus ring is on,
    /// otherwise no field (a button had the focus).
    pub fn refocus(&self) -> Task<Msg> {
        let slots = focus::slots(Scope::SnippetCard);
        match self.focus.current().and_then(|index| slots.get(index)) {
            Some(slot) => slot
                .text
                .clone()
                .map_or_else(focus::release_text, iced::widget::operation::focus),
            None => self.focus_first(),
        }
    }

    /// The values as typed so far, by placeholder name.
    pub fn values(&self) -> HashMap<String, String> {
        self.fields
            .iter()
            .map(|field| (field.name.clone(), field.value.clone()))
            .collect()
    }

    /// What would be inserted now.
    pub fn insertion(&self) -> Insertion {
        snippets::insertion(&self.snippet, &self.values())
    }

    pub fn update(&mut self, msg: Msg) -> Outcome {
        match msg {
            Msg::Input(index, raw) => {
                if let Some(field) = self.fields.get_mut(index) {
                    let (value, cleaned) = snippets::sanitize_value(&raw);
                    field.value = value;
                    field.cleaned = cleaned;
                }
                Outcome::Nothing
            }
            Msg::Cancel => Outcome::Cancel,
            Msg::Insert => Outcome::Insert {
                insertion: self.insertion(),
                values: self.values(),
            },
        }
    }

    /// Feeds a key to the keyboard focus (Tab, Shift+Tab, Enter and Space on the buttons).
    /// Returns the message of the activated control and what to do with the iced focus.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        let slots = focus::slots(Scope::SnippetCard);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self.focus.current().map_or_else(Task::none, |index| {
                    // A field below the visible part of a long card is scrolled into view.
                    Task::batch([
                        focus::move_task(&slots, index),
                        focus::scroll_into_view(
                            FIELDS_SCROLL.into(),
                            focus::slot_id(Scope::SnippetCard, index),
                        ),
                    ])
                });
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::SnippetCard, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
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
                .width(Length::Fixed(dim::scaled(460.0).min(window.width)));
            overlay::modal(card, Place::Center, Some(Msg::Cancel), anim)
        })
        .into()
    }

    fn panel(&self, window_height: f32) -> Element<'_, Msg> {
        let t = theme::tokens();
        focus::scoped(Scope::SnippetCard, self.focus.shown(), || {
            let header = row![
                overlay::icon_tile(Glyph::Snippet, PillKind::Verdigris),
                column![
                    overlay::title_sized(self.snippet.name.clone(), dim::scaled(17.0)),
                    overlay::hint(tr(
                        "Fill in the values; they replace the {{…}} placeholders."
                    )),
                ]
                .spacing(dim::space_xxs())
                .width(Length::Fill),
            ]
            .spacing(dim::space_l())
            .align_y(iced::Alignment::Center);

            let fields: Vec<Element<'_, Msg>> = self
                .fields
                .iter()
                .enumerate()
                .map(|(index, field)| self.field(index, field))
                .collect();
            let fields: Element<'_, Msg> = if fields.len() > FIELDS_WITHOUT_SCROLL {
                let height = (fields.len() as f32 * dim::scaled(72.0)).min(window_height * 0.45);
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

            let preview = overlay::inset(
                text(snippets::preview_line(
                    &self.insertion(),
                    snippets::PREVIEW_CHARS,
                ))
                .size(dim::font_small())
                .font(fonts::TERMINAL_FONT)
                .color(t.text_icon)
                .wrapping(text::Wrapping::None),
            )
            .padding([dim::space_m(), dim::space_l()])
            .width(Length::Fill);
            let mut notes: Vec<Element<'_, Msg>> = Vec::new();
            if self.snippet.enter {
                notes.push(overlay::hint(tr("Enter is sent after the text.")));
            }
            if self.snippet.text.contains('\n') {
                notes.push(overlay::hint(tr(
                    "The text has several lines; ↵ marks a line break.",
                )));
            }
            notes.push(overlay::hint(tr("Enter inserts, Esc cancels.")));

            let radius = dim::radius_button_large();
            let cancel = focus::control(
                overlay::action(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Cancel)),
                Spec::press(Some(Msg::Cancel)),
                radius,
            );
            let label = if self.snippet.enter {
                tr("Insert and run")
            } else {
                tr("Insert")
            };
            let insert = focus::control(
                overlay::action(label, ButtonKind::Primary, Some(Msg::Insert)),
                Spec::press(Some(Msg::Insert)),
                radius,
            );
            let buttons = row![space::horizontal(), cancel, insert].spacing(dim::space_m());

            container(
                column![
                    header,
                    fields,
                    column![overlay::section_label(tr("Preview")), preview].spacing(dim::space_s()),
                    column(notes).spacing(dim::space_xxs()),
                    buttons
                ]
                .spacing(dim::scaled(16.0)),
            )
            .padding(dim::scaled(22.0))
            .into()
        })
    }

    fn field<'a>(&'a self, index: usize, field: &'a Field) -> Element<'a, Msg> {
        let id = Self::field_id(index);
        let input = text_input(&field.name, &field.value)
            .id(id.clone())
            .on_input(move |text| Msg::Input(index, text))
            .on_submit(Msg::Insert)
            .size(dim::font_ui())
            .padding(dim::scaled(10.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        let input = focus::control(input, Spec::text(id), dim::radius_button());
        let mut content =
            column![overlay::labeled(field.name.clone(), input)].spacing(dim::space_xs());
        if field.cleaned {
            content = content.push(overlay::hint_colored(
                tr("Line breaks and control characters were removed."),
                theme::tokens().copper_text,
            ));
        }
        content.into()
    }
}

/// Ctrl+Enter inserts, wherever the focus is.
pub fn is_insert_chord(key: &Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Named(Named::Enter)) && modifiers.control() && !modifiers.alt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(text: &str, enter: bool) -> Snippet {
        Snippet {
            name: "Copy".into(),
            description: String::new(),
            text: text.into(),
            enter,
            scope: Default::default(),
        }
    }

    fn typed(state: &mut State, index: usize, text: &str) {
        assert_eq!(
            state.update(Msg::Input(index, text.to_owned())),
            Outcome::Nothing
        );
    }

    #[test]
    fn one_field_for_each_different_placeholder_in_order() {
        let state = State::new(
            snippet("scp {{file}} {{host}}:{{file}} {{ user }}", false),
            None,
        );
        let names: Vec<&str> = state
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect();
        assert_eq!(names, ["file", "host", "user"]);
        assert!(state
            .fields
            .iter()
            .all(|field| field.value.is_empty() && !field.cleaned));
    }

    #[test]
    fn typing_updates_the_values_and_the_preview() {
        let mut state = State::new(snippet("scp {{file}} {{host}}:{{file}}", true), None);
        assert_eq!(snippets::preview_line(&state.insertion(), 80), "scp  : ⏎");
        typed(&mut state, 0, "a.txt");
        typed(&mut state, 1, "web01");
        assert_eq!(
            snippets::preview_line(&state.insertion(), 80),
            "scp a.txt web01:a.txt ⏎"
        );
        // Insert reports the final text, the flag and the values.
        match state.update(Msg::Insert) {
            Outcome::Insert { insertion, values } => {
                assert_eq!(
                    insertion,
                    Insertion {
                        text: "scp a.txt web01:a.txt".into(),
                        enter: true
                    }
                );
                assert_eq!(values.get("file").map(String::as_str), Some("a.txt"));
                assert_eq!(values.len(), 2);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(state.update(Msg::Cancel), Outcome::Cancel);
    }

    #[test]
    fn a_value_cannot_carry_a_line_break_or_a_control_character() {
        let mut state = State::new(snippet("echo {{x}}", true), None);
        typed(&mut state, 0, "one\ntwo\r\u{1b}[2J three");
        assert_eq!(state.fields[0].value, "onetwo[2J three");
        assert!(
            state.fields[0].cleaned,
            "the card says something was removed"
        );
        let Outcome::Insert { insertion, .. } = state.update(Msg::Insert) else {
            panic!("insert")
        };
        assert_eq!(insertion.text, "echo onetwo[2J three");
        assert!(!insertion.text.contains(['\n', '\r', '\u{1b}']));
        // Typing again without such characters clears the hint.
        typed(&mut state, 0, "fine");
        assert!(!state.fields[0].cleaned);
        // A message for a field that is not there changes nothing.
        typed(&mut state, 7, "x");
        assert_eq!(state.fields.len(), 1);
    }

    #[test]
    fn remembered_values_prefill_the_fields_and_are_cleaned_again() {
        let remembered: HashMap<String, String> = [
            ("a".to_owned(), "kept".to_owned()),
            ("b".to_owned(), "x\ny".to_owned()),
        ]
        .into();
        let state = State::new(snippet("{{a}} {{b}} {{c}}", false), Some(&remembered));
        assert_eq!(
            state
                .fields
                .iter()
                .map(|f| f.value.as_str())
                .collect::<Vec<_>>(),
            ["kept", "xy", ""]
        );
    }

    #[test]
    fn keyboard_flow_tab_between_fields_and_buttons_enter_and_escape() {
        let mut state = State::new(snippet("{{a}} {{b}}", false), None);
        state.rebuild();
        // Slots: field a, field b, Cancel, Insert.
        let slots = focus::slots(Scope::SnippetCard);
        assert_eq!(slots.len(), 4);
        assert_eq!(
            slots
                .iter()
                .filter(|slot| slot.kind == focus::Kind::Text)
                .count(),
            2
        );
        assert_eq!(state.focus.current(), Some(0), "the first field first");
        let tab = Key::Named(Named::Tab);
        let (message, _) = state.key(&tab, Modifiers::empty());
        assert_eq!((message, state.focus.current()), (None, Some(1)));
        let _ = state.key(&tab, Modifiers::empty());
        assert_eq!(state.focus.current(), Some(2));
        // Enter on the Cancel button cancels, on Insert it inserts.
        let (message, _) = state.key(&Key::Named(Named::Enter), Modifiers::empty());
        assert_eq!(message, Some(Msg::Cancel));
        let _ = state.key(&tab, Modifiers::empty());
        let (message, _) = state.key(&Key::Named(Named::Space), Modifiers::empty());
        assert_eq!(message, Some(Msg::Insert));
        // Shift+Tab goes back; Tab wraps around.
        let _ = state.key(&tab, Modifiers::empty());
        assert_eq!(state.focus.current(), Some(0));
        let _ = state.key(&tab, Modifiers::SHIFT);
        assert_eq!(state.focus.current(), Some(3));
        // Ctrl+Enter inserts from anywhere; plain Enter and Escape are not the chord.
        assert!(is_insert_chord(&Key::Named(Named::Enter), Modifiers::CTRL));
        assert!(!is_insert_chord(
            &Key::Named(Named::Enter),
            Modifiers::empty()
        ));
        assert!(!is_insert_chord(
            &Key::Named(Named::Escape),
            Modifiers::CTRL
        ));
    }

    #[test]
    fn tab_into_a_field_below_the_visible_part_scrolls_it_into_view() {
        let text: String = (0..8).map(|i| format!("{{{{p{i}}}}} ")).collect();
        let mut state = State::new(snippet(&text, false), None);
        state.rebuild();
        assert_eq!(
            focus::slots(Scope::SnippetCard).len(),
            10,
            "eight fields and two buttons"
        );
        let (message, task) = state.key(&Key::Named(Named::Tab), Modifiers::empty());
        assert_eq!((message, state.focus.current()), (None, Some(1)));
        // The iced focus moves to the field and the scrollable follows it.
        assert_eq!(task.units(), 2);
    }

    #[test]
    fn the_card_builds_in_every_scheme_scales_and_languages_with_many_fields() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let many: String =
            (0..9).map(|i| format!("{{{{p{i}}}}} ")).collect::<String>() + "\nsecond line";
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
                crate::i18n::set_language(language);
                for scale in [70, 200] {
                    theme::dim::with_ui_scale(scale, || {
                        for text in ["{{one}}", many.as_str()] {
                            let mut state = State::new(snippet(text, true), None);
                            typed(&mut state, 0, "a\nb");
                            state.focus.set(0, &[focus::Slot::press()]);
                            state.rebuild();
                            let _ = state.view(1.0);
                        }
                    });
                }
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
