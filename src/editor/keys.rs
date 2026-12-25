// SPDX-License-Identifier: GPL-3.0-or-later
//! What a key does in the input editor's field ([`outcome`]). Pure: `editor_app.rs` turns the
//! outcome into a binding of iced's text editor (or performs it on the field itself when the
//! key arrived while the field did not have the keyboard focus).
//!
//! The app's shortcuts come first: a key the keymap gives an action does that action (a new
//! tab, a focus move, the palette), except the editing actions the field takes over (copy with
//! a selection, paste, select all, the word keys). Then the field's own keys: Enter sends,
//! Shift+Enter starts a new line, Tab and → take a suggestion, ↑/↓ browse the history at the
//! first or last line, Ctrl+R lists the suggestions, Esc switches to normal input for a moment,
//! Ctrl+C clears the field (an empty field: to the program), and the readline line keys
//! (Ctrl+A/E/U/K/W). Any other Ctrl or Alt key is the app's, and dropped if it has no action:
//! it never reaches the shell while the field has the keys.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::keymap::Action;

/// What the field looks like when the key arrives.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ctx {
    /// The list of suggestions is open.
    pub list_open: bool,
    /// A suggestion is shown grey after the cursor.
    pub ghost: bool,
    /// The field is empty.
    pub empty: bool,
    /// The text has one line.
    pub single_line: bool,
    /// The cursor is at the very end of the text.
    pub at_end: bool,
    /// The cursor is on the first or the last line.
    pub first_line: bool,
    pub last_line: bool,
    /// Some text is selected.
    pub has_selection: bool,
}

/// What a key does.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// An edit of the field.
    Edit(EditKey),
    /// A command of the editor (see [`Command`]).
    Msg(Command),
    /// What the text field does with the key by itself (typing, moving, selecting).
    Default,
    /// Not the field's: the app runs the key's action, or drops it.
    App,
}

/// An edit of the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Copy,
    Paste,
    SelectAll,
    NewLine,
    /// Deletes the character after the cursor.
    Delete,
    Move(Motion),
    /// Deletes from the cursor to where the motion goes.
    DeleteTo(Motion),
}

/// Where the cursor goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Right,
    Up,
    Down,
    Home,
    End,
    WordLeft,
    WordRight,
}

impl Motion {
    /// Whether the motion goes back in the text (a delete to it removes what is before the cursor).
    pub fn backwards(self) -> bool {
        matches!(self, Motion::Up | Motion::Home | Motion::WordLeft)
    }
}

/// A command of the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Send the text (Enter).
    Submit,
    /// Take the suggestion shown after the cursor.
    Accept,
    /// Hand the line to the shell's own completion (Tab without a suggestion).
    ShellComplete,
    /// The previous or next command of the history.
    HistoryPrev,
    HistoryNext,
    /// Open the list of suggestions.
    OpenList,
    /// Move the highlight in the list.
    ListMove(i8),
    /// Take the highlighted suggestion of the list.
    ListPick,
    ListClose,
    /// Normal input for a moment.
    Escape,
    /// Empty the field.
    Clear,
    /// Send this byte to the program (Ctrl+C, Ctrl+D or Ctrl+L at an empty field).
    ToShell(u8),
}

/// What `key` with `modifiers` (typing `text`) does in the field; `action` is the action the
/// keymap gives the key, if any.
pub fn outcome(
    key: &Key,
    modifiers: Modifiers,
    text: Option<&str>,
    ctx: Ctx,
    action: Option<Action>,
) -> Outcome {
    if let Some(action) = action {
        return match action {
            Action::Copy if ctx.has_selection => Outcome::Edit(EditKey::Copy),
            Action::Paste => Outcome::Edit(EditKey::Paste),
            Action::SelectAll => Outcome::Edit(EditKey::SelectAll),
            Action::WordLeft => Outcome::Edit(EditKey::Move(Motion::WordLeft)),
            Action::WordRight => Outcome::Edit(EditKey::Move(Motion::WordRight)),
            Action::DeleteWordLeft => Outcome::Edit(EditKey::DeleteTo(Motion::WordLeft)),
            Action::DeleteWordRight => Outcome::Edit(EditKey::DeleteTo(Motion::WordRight)),
            _ => Outcome::App,
        };
    }
    let plain = !modifiers.control() && !modifiers.alt() && !modifiers.logo();
    match key {
        Key::Named(named) => named_outcome(*named, modifiers, plain, ctx),
        Key::Character(c) if modifiers.control() && !modifiers.alt() && !modifiers.shift() => {
            ctrl_outcome(c.as_str(), ctx)
        }
        // AltGr arrives as Ctrl+Alt on some systems: what it types is text.
        _ if typed(text) && (plain || (modifiers.control() && modifiers.alt())) => Outcome::Default,
        _ => Outcome::App,
    }
}

/// Whether a key types visible text.
fn typed(text: Option<&str>) -> bool {
    text.is_some_and(|text| text.chars().any(|c| !c.is_control()))
}

fn named_outcome(named: Named, modifiers: Modifiers, plain: bool, ctx: Ctx) -> Outcome {
    let bare = plain && !modifiers.shift();
    match named {
        Named::Enter if bare => Outcome::Msg(if ctx.list_open {
            Command::ListPick
        } else {
            Command::Submit
        }),
        Named::Enter if plain => Outcome::Edit(EditKey::NewLine),
        Named::Tab if bare => {
            if ctx.list_open {
                Outcome::Msg(Command::ListPick)
            } else if ctx.ghost {
                Outcome::Msg(Command::Accept)
            } else if ctx.single_line && !ctx.empty {
                Outcome::Msg(Command::ShellComplete)
            } else {
                Outcome::App
            }
        }
        Named::ArrowRight if bare => {
            if !ctx.list_open && ctx.ghost && ctx.at_end {
                Outcome::Msg(Command::Accept)
            } else {
                Outcome::Edit(EditKey::Move(Motion::Right))
            }
        }
        Named::ArrowUp if bare => {
            if ctx.list_open {
                Outcome::Msg(Command::ListMove(-1))
            } else if ctx.first_line {
                Outcome::Msg(Command::HistoryPrev)
            } else {
                Outcome::Edit(EditKey::Move(Motion::Up))
            }
        }
        Named::ArrowDown if bare => {
            if ctx.list_open {
                Outcome::Msg(Command::ListMove(1))
            } else if ctx.last_line {
                Outcome::Msg(Command::HistoryNext)
            } else {
                Outcome::Edit(EditKey::Move(Motion::Down))
            }
        }
        Named::Escape if bare => Outcome::Msg(if ctx.list_open {
            Command::ListClose
        } else {
            Command::Escape
        }),
        // Moving, selecting (with Shift) and deleting: the field's own handling.
        Named::ArrowLeft
        | Named::ArrowRight
        | Named::ArrowUp
        | Named::ArrowDown
        | Named::Home
        | Named::End
        | Named::PageUp
        | Named::PageDown
        | Named::Backspace
        | Named::Delete
            if !modifiers.alt() =>
        {
            Outcome::Default
        }
        Named::Space if plain => Outcome::Default,
        _ => Outcome::App,
    }
}

/// Ctrl with a letter (without Shift or Alt).
fn ctrl_outcome(letter: &str, ctx: Ctx) -> Outcome {
    let letter = letter.to_lowercase();
    match letter.as_str() {
        "r" => Outcome::Msg(if ctx.list_open {
            Command::ListMove(1)
        } else {
            Command::OpenList
        }),
        "c" if ctx.list_open => Outcome::Msg(Command::ListClose),
        "c" if ctx.empty => Outcome::Msg(Command::ToShell(0x03)),
        "c" => Outcome::Msg(Command::Clear),
        "d" if ctx.empty => Outcome::Msg(Command::ToShell(0x04)),
        "d" => Outcome::Edit(EditKey::Delete),
        "l" => Outcome::Msg(Command::ToShell(0x0c)),
        "a" => Outcome::Edit(EditKey::Move(Motion::Home)),
        "e" => Outcome::Edit(EditKey::Move(Motion::End)),
        "u" => Outcome::Edit(EditKey::DeleteTo(Motion::Home)),
        "k" => Outcome::Edit(EditKey::DeleteTo(Motion::End)),
        "w" => Outcome::Edit(EditKey::DeleteTo(Motion::WordLeft)),
        "v" => Outcome::Edit(EditKey::Paste),
        _ => Outcome::App,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::empty();

    fn named(named: Named, modifiers: Modifiers, ctx: Ctx) -> Outcome {
        outcome(&Key::Named(named), modifiers, None, ctx, None)
    }

    fn ctrl(letter: &str, ctx: Ctx) -> Outcome {
        outcome(
            &Key::Character(letter.into()),
            Modifiers::CTRL,
            None,
            ctx,
            None,
        )
    }

    fn text() -> Ctx {
        Ctx {
            single_line: true,
            at_end: true,
            first_line: true,
            last_line: true,
            ..Ctx::default()
        }
    }

    fn empty() -> Ctx {
        Ctx {
            empty: true,
            ..text()
        }
    }

    fn list() -> Ctx {
        Ctx {
            list_open: true,
            ..text()
        }
    }

    #[test]
    fn enter_sends_shift_enter_breaks_the_line_and_the_list_takes_enter() {
        assert_eq!(
            named(Named::Enter, NONE, text()),
            Outcome::Msg(Command::Submit)
        );
        assert_eq!(
            named(Named::Enter, Modifiers::SHIFT, text()),
            Outcome::Edit(EditKey::NewLine)
        );
        assert_eq!(
            named(Named::Enter, NONE, list()),
            Outcome::Msg(Command::ListPick)
        );
        assert_eq!(
            named(Named::Enter, Modifiers::SHIFT, list()),
            Outcome::Edit(EditKey::NewLine)
        );
        assert_eq!(named(Named::Enter, Modifiers::CTRL, text()), Outcome::App);
    }

    #[test]
    fn tab_takes_the_suggestion_or_hands_the_line_to_the_shell() {
        let ghost = Ctx {
            ghost: true,
            ..text()
        };
        assert_eq!(
            named(Named::Tab, NONE, ghost),
            Outcome::Msg(Command::Accept)
        );
        assert_eq!(
            named(Named::Tab, NONE, text()),
            Outcome::Msg(Command::ShellComplete)
        );
        assert_eq!(
            named(Named::Tab, NONE, list()),
            Outcome::Msg(Command::ListPick)
        );
        let multi = Ctx {
            single_line: false,
            ..text()
        };
        assert_eq!(named(Named::Tab, NONE, multi), Outcome::App);
        assert_eq!(named(Named::Tab, NONE, empty()), Outcome::App);
        assert_eq!(named(Named::Tab, Modifiers::SHIFT, text()), Outcome::App);
    }

    #[test]
    fn right_takes_the_suggestion_only_at_the_end() {
        let ghost = Ctx {
            ghost: true,
            ..text()
        };
        assert_eq!(
            named(Named::ArrowRight, NONE, ghost),
            Outcome::Msg(Command::Accept)
        );
        let inside = Ctx {
            at_end: false,
            ..ghost
        };
        assert_eq!(
            named(Named::ArrowRight, NONE, inside),
            Outcome::Edit(EditKey::Move(Motion::Right))
        );
        assert_eq!(
            named(Named::ArrowRight, NONE, text()),
            Outcome::Edit(EditKey::Move(Motion::Right))
        );
        assert_eq!(
            named(Named::ArrowRight, Modifiers::SHIFT, ghost),
            Outcome::Default,
            "Shift selects"
        );
    }

    #[test]
    fn up_and_down_browse_at_the_first_and_last_line() {
        assert_eq!(
            named(Named::ArrowUp, NONE, text()),
            Outcome::Msg(Command::HistoryPrev)
        );
        assert_eq!(
            named(Named::ArrowDown, NONE, text()),
            Outcome::Msg(Command::HistoryNext)
        );
        let middle = Ctx {
            first_line: false,
            last_line: false,
            single_line: false,
            ..text()
        };
        assert_eq!(
            named(Named::ArrowUp, NONE, middle),
            Outcome::Edit(EditKey::Move(Motion::Up))
        );
        assert_eq!(
            named(Named::ArrowDown, NONE, middle),
            Outcome::Edit(EditKey::Move(Motion::Down))
        );
        assert_eq!(
            named(Named::ArrowUp, NONE, list()),
            Outcome::Msg(Command::ListMove(-1))
        );
        assert_eq!(
            named(Named::ArrowDown, NONE, list()),
            Outcome::Msg(Command::ListMove(1))
        );
        assert_eq!(
            named(Named::ArrowUp, Modifiers::SHIFT, text()),
            Outcome::Default
        );
    }

    #[test]
    fn escape_ctrl_c_and_ctrl_d() {
        assert_eq!(
            named(Named::Escape, NONE, text()),
            Outcome::Msg(Command::Escape)
        );
        assert_eq!(
            named(Named::Escape, NONE, list()),
            Outcome::Msg(Command::ListClose)
        );
        assert_eq!(ctrl("c", text()), Outcome::Msg(Command::Clear));
        assert_eq!(ctrl("c", empty()), Outcome::Msg(Command::ToShell(0x03)));
        assert_eq!(ctrl("C", empty()), Outcome::Msg(Command::ToShell(0x03)));
        assert_eq!(ctrl("c", list()), Outcome::Msg(Command::ListClose));
        assert_eq!(ctrl("d", empty()), Outcome::Msg(Command::ToShell(0x04)));
        assert_eq!(ctrl("d", text()), Outcome::Edit(EditKey::Delete));
        assert_eq!(ctrl("l", text()), Outcome::Msg(Command::ToShell(0x0c)));
        assert_eq!(ctrl("r", text()), Outcome::Msg(Command::OpenList));
        assert_eq!(ctrl("r", list()), Outcome::Msg(Command::ListMove(1)));
    }

    #[test]
    fn the_readline_line_keys_edit_the_field() {
        assert_eq!(
            ctrl("a", text()),
            Outcome::Edit(EditKey::Move(Motion::Home))
        );
        assert_eq!(ctrl("e", text()), Outcome::Edit(EditKey::Move(Motion::End)));
        assert_eq!(
            ctrl("u", text()),
            Outcome::Edit(EditKey::DeleteTo(Motion::Home))
        );
        assert_eq!(
            ctrl("k", text()),
            Outcome::Edit(EditKey::DeleteTo(Motion::End))
        );
        assert_eq!(
            ctrl("w", text()),
            Outcome::Edit(EditKey::DeleteTo(Motion::WordLeft))
        );
        assert_eq!(ctrl("v", text()), Outcome::Edit(EditKey::Paste));
        // Other Ctrl and Alt keys are the app's (dropped without an action).
        assert_eq!(ctrl("z", text()), Outcome::App);
        assert_eq!(
            outcome(
                &Key::Character("b".into()),
                Modifiers::ALT,
                Some("b"),
                text(),
                None
            ),
            Outcome::App
        );
        assert!(Motion::Home.backwards() && Motion::WordLeft.backwards());
        assert!(!Motion::End.backwards() && !Motion::WordRight.backwards());
    }

    #[test]
    fn shortcuts_win_except_the_editing_ones() {
        let new_tab = outcome(
            &Key::Character("t".into()),
            Modifiers::CTRL | Modifiers::SHIFT,
            None,
            text(),
            Some(Action::NewTab),
        );
        assert_eq!(new_tab, Outcome::App);
        let take = |action, ctx| outcome(&Key::Unidentified, NONE, None, ctx, Some(action));
        assert_eq!(take(Action::Copy, text()), Outcome::App, "terminal copy");
        let selected = Ctx {
            has_selection: true,
            ..text()
        };
        assert_eq!(take(Action::Copy, selected), Outcome::Edit(EditKey::Copy));
        assert_eq!(take(Action::Paste, text()), Outcome::Edit(EditKey::Paste));
        assert_eq!(
            take(Action::SelectAll, text()),
            Outcome::Edit(EditKey::SelectAll)
        );
        assert_eq!(
            take(Action::WordLeft, text()),
            Outcome::Edit(EditKey::Move(Motion::WordLeft))
        );
        assert_eq!(
            take(Action::WordRight, text()),
            Outcome::Edit(EditKey::Move(Motion::WordRight))
        );
        assert_eq!(
            take(Action::DeleteWordLeft, text()),
            Outcome::Edit(EditKey::DeleteTo(Motion::WordLeft))
        );
        assert_eq!(
            take(Action::DeleteWordRight, text()),
            Outcome::Edit(EditKey::DeleteTo(Motion::WordRight))
        );
        assert_eq!(take(Action::FocusLeft, text()), Outcome::App);
    }

    #[test]
    fn typing_and_moving_are_the_fields_own() {
        let typed = |key: &str, modifiers| {
            outcome(
                &Key::Character(key.into()),
                modifiers,
                Some(key),
                text(),
                None,
            )
        };
        assert_eq!(typed("a", NONE), Outcome::Default);
        assert_eq!(typed("A", Modifiers::SHIFT), Outcome::Default);
        assert_eq!(typed("ü", NONE), Outcome::Default);
        assert_eq!(
            typed("@", Modifiers::CTRL | Modifiers::ALT),
            Outcome::Default
        );
        assert_eq!(typed("a", NONE), typed("a", NONE));
        for key in [
            Named::ArrowLeft,
            Named::Home,
            Named::End,
            Named::Backspace,
            Named::Delete,
            Named::PageUp,
        ] {
            assert_eq!(named(key, NONE, text()), Outcome::Default, "{key:?}");
            assert_eq!(named(key, Modifiers::ALT, text()), Outcome::App, "{key:?}");
        }
        assert_eq!(named(Named::Space, NONE, text()), Outcome::Default);
        assert_eq!(named(Named::F5, NONE, text()), Outcome::App);
        assert_eq!(named(Named::ContextMenu, NONE, text()), Outcome::App);
        assert_eq!(
            outcome(&Key::Unidentified, NONE, None, text(), None),
            Outcome::App
        );
    }
}
