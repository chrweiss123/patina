// SPDX-License-Identifier: GPL-3.0-or-later
//! The editor of a host's note: one multi-line text in Markdown, in the small subset the host
//! card shows (see `host_info.rs`). "Host note…" of the context menu opens it.
//!
//! The card only edits. Reading and writing the note is the app's business (`host_note_app.rs`):
//! the text is kept as an entry of the host info, so nothing here touches a file. Closing with
//! changes asks first; a failed save leaves the card and its text as they are.
//!
//! Keys: Ctrl+S saves, Escape closes (or, under the question, keeps editing); Tab and Shift+Tab
//! move between the editor and the buttons.

use crate::present_view::text;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, text_editor};
use iced::{Element, Length, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::host_info::{clean_text, MAX_TEXT_CHARS};
use crate::i18n::{fill, tr};
use crate::overlay;
use crate::theme::dim;
use crate::ui;

/// The most bytes a paste may add: a clipboard of megabytes never reaches the editor.
const MAX_PASTE_BYTES: usize = 4 * MAX_TEXT_CHARS;
/// Widest the card gets, in design pixels.
const WIDTH: f32 = 640.0;

#[derive(Clone, Debug)]
pub enum Msg {
    Edit(text_editor::Action),
    Save,
    /// The close button, Escape, Cancel: asks first when there are changes.
    Close,
    /// The question: go on editing.
    Keep,
    /// The question: close without saving.
    Discard,
}

/// What the app has to do after a message.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Close,
    /// Save this text (cleaned; empty: the note is removed).
    Save(String),
}

/// The open card.
pub struct State {
    /// The host the note is for (shown masked in presentation mode).
    pub host: String,
    content: text_editor::Content,
    /// The note as it was when the card opened, cleaned.
    stored: String,
    editor_id: iced::widget::Id,
    /// The keyboard focus (which control the ring is on); the editor first.
    pub focus: focus::Ring,
    /// The question "unsaved changes" is showing.
    pub asking: bool,
    /// Why the last save or edit did not work.
    pub error: Option<String>,
}

impl State {
    pub fn new(host: &str, note: &str) -> Self {
        let mut content = text_editor::Content::with_text(note);
        // The cursor stands after the text, where a note grows.
        content.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        Self {
            host: host.to_owned(),
            content,
            stored: clean_text(note),
            editor_id: iced::widget::Id::unique(),
            focus: focus::Ring::starting_at(0),
            asking: false,
            error: None,
        }
    }

    /// The text as it would be saved.
    fn cleaned(&self) -> String {
        clean_text(&self.content.text())
    }

    pub fn changed(&self) -> bool {
        self.cleaned() != self.stored
    }

    /// The text is within the limit of a note.
    fn fits(&self) -> bool {
        self.cleaned().chars().count() <= MAX_TEXT_CHARS
    }

    pub fn can_save(&self) -> bool {
        self.changed() && self.fits()
    }

    pub fn update(&mut self, msg: Msg) -> Outcome {
        match msg {
            Msg::Edit(action) => {
                if self.asking {
                    return Outcome::Nothing;
                }
                if let text_editor::Action::Edit(text_editor::Edit::Paste(pasted)) = &action {
                    if self.content.text().len() + pasted.len() > MAX_PASTE_BYTES {
                        self.error = Some(too_long());
                        return Outcome::Nothing;
                    }
                }
                let edit = action.is_edit();
                self.content.perform(action);
                if edit {
                    self.error = None;
                }
                Outcome::Nothing
            }
            Msg::Save if self.can_save() => Outcome::Save(self.cleaned()),
            Msg::Save => {
                if !self.fits() {
                    self.error = Some(too_long());
                }
                Outcome::Nothing
            }
            Msg::Close if self.changed() => {
                self.asking = true;
                self.focus = focus::Ring::starting_at(0);
                Outcome::Nothing
            }
            Msg::Close | Msg::Discard => Outcome::Close,
            Msg::Keep => {
                self.asking = false;
                self.focus = focus::Ring::starting_at(0);
                Outcome::Nothing
            }
        }
    }

    /// Feeds a key to the keyboard focus (Tab, Shift+Tab, Enter and Space on the buttons).
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        let slots = focus::slots(Scope::HostNote);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => (
                None,
                self.focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index)),
            ),
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::HostNote, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }

    /// The task that puts the text cursor into the editor.
    pub fn focus_editor(&self) -> Task<Msg> {
        iced::widget::operation::focus(self.editor_id.clone())
    }

    /// Gives the keys back after a question on top of the card: the editor, or no text field
    /// when a button had the focus.
    pub fn refocus(&self) -> Task<Msg> {
        let slots = focus::slots(Scope::HostNote);
        match self.focus.current().and_then(|index| slots.get(index)) {
            Some(slot) => slot
                .text
                .clone()
                .map_or_else(focus::release_text, iced::widget::operation::focus),
            None => self.focus_editor(),
        }
    }

    /// Builds the card once, so the controls register for the keyboard focus (tests).
    #[cfg(test)]
    pub fn rebuild(&self) {
        let _ = self.panel(f32::MAX);
    }

    /// The modal card over the whole window; a click beside it does not close it, so a note is
    /// not lost by accident.
    pub fn view(&self) -> Element<'_, Msg> {
        responsive(move |window| {
            let margin = dim::scaled(24.0);
            let panel = container(self.panel(window.height))
                .width(Length::Fixed(
                    dim::scaled(WIDTH).min((window.width - 2.0 * margin).max(0.0)),
                ))
                .max_height((window.height - 2.0 * margin).max(0.0));
            overlay::modal(panel, overlay::Place::Center, None, 1.0)
        })
        .into()
    }

    fn panel(&self, window_height: f32) -> Element<'_, Msg> {
        let look = ui::tokens();
        let c = &look.c;
        focus::scoped(Scope::HostNote, self.focus.shown(), || {
            let button = |label: &str, kind: ui::Kind, msg: Option<Msg>| -> Element<'_, Msg> {
                let plain = ui::button_of(label.to_owned(), kind);
                let press = Spec::press(msg.clone());
                let plain = match msg {
                    Some(msg) => plain.on_press(msg),
                    None => plain,
                };
                focus::control(plain, press, look.radius.l)
            };
            if self.asking {
                let save = self.can_save().then_some(Msg::Save);
                return ui::Dialog::new(tr("Unsaved changes"))
                    .mark(ui::Name::Warning, ui::Hue::Warning)
                    .body(ui::label(
                        tr("The note has changes that are not saved yet. What should happen to them?"),
                        look.font.body,
                        c.muted,
                    ))
                    .buttons(vec![
                        button(tr("Keep editing"), ui::Kind::Secondary, Some(Msg::Keep)),
                        button(tr("Discard"), ui::Kind::Danger, Some(Msg::Discard)),
                        button(tr("Save"), ui::Kind::Primary, save),
                    ])
                    .max_width(WIDTH)
                    .into();
            }
            // What is left of the window after the title, the lines under the editor, the
            // buttons and the margins: the buttons always stay in view.
            let room = (window_height - dim::scaled(48.0 + 250.0))
                .clamp(dim::scaled(60.0), dim::scaled(300.0));
            let editor = text_editor(&self.content)
                .id(self.editor_id.clone())
                .placeholder(tr(
                    "Write in Markdown: **bold**, - lists, `code`, [links](https://example.org)",
                ))
                .on_action(Msg::Edit)
                .height(Length::Fixed(room))
                .size(dim::font_small())
                .font(fonts::TERMINAL_FONT)
                .padding(dim::space_l())
                .style(overlay::editor_style(dim::scaled(10.0)))
                // Ctrl+S, Escape and Tab (which moves to the buttons) are the card's (handled by
                // the app), not the editor's.
                .key_binding(|press| {
                    if is_save_chord(&press.key, press.modifiers)
                        || matches!(press.key, Key::Named(Named::Escape | Named::Tab))
                    {
                        return None;
                    }
                    text_editor::Binding::from_key_press(press)
                })
                .highlight_with::<crate::present_view::Hide>(
                    crate::present_view::generation(),
                    crate::present_view::hide_format,
                );
            let editor = focus::control(
                editor,
                Spec::text(self.editor_id.clone()),
                dim::scaled(10.0),
            );
            let count = self.cleaned().chars().count();
            let counter = ui::label(
                fill(
                    tr("{count} / {max}"),
                    &[
                        ("count", &count.to_string()),
                        ("max", &MAX_TEXT_CHARS.to_string()),
                    ],
                ),
                look.font.small,
                if count > MAX_TEXT_CHARS {
                    c.danger.text
                } else {
                    c.muted
                },
            );
            let mut notes = column![row![
                ui::label(
                    tr("Shown on the host's card. Ctrl+S saves, Esc closes."),
                    look.font.small,
                    c.muted
                ),
                iced::widget::space::horizontal(),
                counter
            ]];
            if let Some(error) = &self.error {
                notes = notes.push(ui::label(error.clone(), look.font.small, c.danger.text));
            }
            ui::Dialog::new(tr("Host note"))
                .body(
                    column![
                        text(self.host.clone()).size(look.font.body).color(c.muted),
                        editor,
                        notes.spacing(look.space.xs),
                    ]
                    .spacing(look.space.m),
                )
                .buttons(vec![
                    button(tr("Cancel"), ui::Kind::Secondary, Some(Msg::Close)),
                    button(
                        tr("Save"),
                        ui::Kind::Primary,
                        self.can_save().then_some(Msg::Save),
                    ),
                ])
                .max_width(WIDTH)
                .into()
        })
    }
}

fn too_long() -> String {
    fill(
        tr("The note is longer than {max} characters."),
        &[("max", &MAX_TEXT_CHARS.to_string())],
    )
}

/// Ctrl+S saves, wherever the focus is.
pub fn is_save_chord(key: &Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("s"))
        && modifiers.control()
        && !modifiers.alt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(state: &mut State, text: &str) {
        let paste = text_editor::Edit::Paste(std::sync::Arc::new(text.to_owned()));
        state.update(Msg::Edit(text_editor::Action::Edit(paste)));
    }

    #[test]
    fn a_fresh_card_has_nothing_to_save_and_closes_at_once() {
        let mut card = State::new("web01", "Restart **first**.\n- a\n- b");
        assert!(!card.changed() && !card.can_save());
        assert_eq!(card.update(Msg::Save), Outcome::Nothing);
        assert_eq!(card.update(Msg::Close), Outcome::Close);
    }

    #[test]
    fn changes_are_asked_about_before_the_card_closes() {
        let mut card = State::new("web01", "old");
        type_text(&mut card, " more");
        assert!(card.changed() && card.can_save());
        assert_eq!(card.update(Msg::Close), Outcome::Nothing);
        assert!(card.asking);
        // The question takes no edits; "Keep editing" goes back to them.
        type_text(&mut card, "X");
        assert_eq!(card.cleaned(), "old more");
        assert_eq!(card.update(Msg::Keep), Outcome::Nothing);
        assert!(!card.asking);
        assert_eq!(card.update(Msg::Close), Outcome::Nothing);
        assert_eq!(card.update(Msg::Discard), Outcome::Close);
        // The question's Save saves what is typed.
        let mut card = State::new("web01", "");
        type_text(&mut card, "x");
        assert_eq!(card.update(Msg::Save), Outcome::Save("x".to_owned()));
    }

    #[test]
    fn typing_back_the_stored_text_is_no_change() {
        let mut card = State::new("web01", "  a\n\nb \n");
        assert!(!card.changed());
        type_text(&mut card, "\u{200b}");
        assert!(!card.changed(), "an invisible character is not kept");
        assert_eq!(card.update(Msg::Close), Outcome::Close);
    }

    #[test]
    fn a_note_over_the_limit_cannot_be_saved_and_a_huge_paste_is_refused() {
        let mut card = State::new("web01", "");
        type_text(&mut card, &"a".repeat(MAX_TEXT_CHARS + 1));
        assert!(card.changed() && !card.can_save());
        assert_eq!(card.update(Msg::Save), Outcome::Nothing);
        assert!(card.error.as_deref().is_some_and(|e| e.contains("8000")));
        let before = card.cleaned();
        type_text(&mut card, &"b".repeat(MAX_PASTE_BYTES));
        assert_eq!(card.cleaned(), before, "the paste did not get in");
    }

    #[test]
    fn the_save_chord_is_control_s() {
        let ctrl = Modifiers::CTRL;
        assert!(is_save_chord(&Key::Character("s".into()), ctrl));
        assert!(is_save_chord(
            &Key::Character("S".into()),
            ctrl | Modifiers::SHIFT
        ));
        assert!(!is_save_chord(
            &Key::Character("s".into()),
            Modifiers::empty()
        ));
        assert!(!is_save_chord(
            &Key::Character("s".into()),
            ctrl | Modifiers::ALT
        ));
        assert!(!is_save_chord(&Key::Character("a".into()), ctrl));
    }

    #[test]
    fn the_card_builds_asking_and_not_asking() {
        let mut card = State::new("web01", "a");
        card.rebuild();
        type_text(&mut card, "b");
        card.update(Msg::Close);
        card.rebuild();
    }
}
