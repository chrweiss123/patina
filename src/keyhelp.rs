// SPDX-License-Identifier: GPL-3.0-or-later
//! The overview of the keyboard shortcuts (F1, Ctrl+Shift+? or the Help key): every action
//! with its key as the keymap has it now (the user's own shortcuts included), then the keys
//! that are fixed. It is the command palette, opened with only these rows
//! ([`Kind::Shortcut`]): searchable by name (both languages) and by key.
//!
//! Ctrl+Shift+? cannot be a chord of the keymap: the key event names the layout's base key
//! ("/" on a US keyboard, "ß" on a German one), Shift is dropped for symbols, and Ctrl+/ or
//! Ctrl+? are terminal control codes. So it is recognised from the key as typed
//! ([`is_help_chord`]) and handled like the Help key, which is no chord either.

use iced::keyboard::{Key, Modifiers};

use crate::i18n::{self, tr, tr_chord, tr_in};
use crate::keymap::{Action, Keymap};
use crate::palette_entries::{Command, Kind, PaletteEntry};

/// A key that is no chord of the keymap: its English key text, what it does (English label)
/// and where it works (English, `None`: everywhere).
struct Fixed {
    key: &'static str,
    label: &'static str,
    context: Option<&'static str>,
}

/// The fixed keys, as they are shown after the actions.
const FIXED: [Fixed; 18] = [
    Fixed {
        key: "Menu",
        label: "Open context menu",
        context: None,
    },
    Fixed {
        key: "Ctrl+Shift+?",
        label: "Show keyboard shortcuts",
        context: None,
    },
    Fixed {
        key: "Escape",
        label: "Close menus, cards and the search bar",
        context: None,
    },
    Fixed {
        key: "Enter",
        label: "Next match",
        context: Some("In the search bar"),
    },
    Fixed {
        key: "Shift+Enter",
        label: "Previous match",
        context: Some("In the search bar"),
    },
    Fixed {
        key: "Alt+C",
        label: "Match case",
        context: Some("In the search bar"),
    },
    Fixed {
        key: "Enter",
        label: "Connect",
        context: Some("In a host pane that is not connected"),
    },
    Fixed {
        key: "R",
        label: "Reconnect",
        context: Some("In a host pane whose connection ended"),
    },
    Fixed {
        key: "Escape",
        label: "Close pane",
        context: Some("In a host pane whose connection ended"),
    },
    Fixed {
        key: "Enter",
        label: "Send the command",
        context: Some("In the input editor"),
    },
    Fixed {
        key: "Shift+Enter",
        label: "New line",
        context: Some("In the input editor"),
    },
    Fixed {
        key: "Tab",
        label: "Take the suggestion; without one: complete in the shell",
        context: Some("In the input editor"),
    },
    Fixed {
        key: "→",
        label: "Take the suggestion",
        context: Some("In the input editor"),
    },
    Fixed {
        key: "Ctrl+R",
        label: "List of suggestions",
        context: Some("In the input editor"),
    },
    Fixed {
        key: "↑/↓",
        label: "Previous or next command of this host",
        context: Some("In the input editor"),
    },
    Fixed {
        key: "Ctrl+C",
        label: "Clear the editor (empty: to the program)",
        context: Some("In the input editor"),
    },
    Fixed {
        key: "Escape",
        label: "Normal input for a moment",
        context: Some("In the input editor"),
    },
    Fixed {
        key: "Ctrl+F",
        label: "Search settings",
        context: Some("In the settings"),
    },
];

/// The key text of a fixed key in the current language.
fn fixed_key_text(key: &str) -> String {
    if key == "Menu" {
        tr("Menu key").to_owned()
    } else {
        tr_chord(key)
    }
}

/// The hidden search text of a row: the label in the other language and, when the shown key
/// is translated, the English key text, so "ctrl+shift+k" (as the handbook writes it) finds
/// its row in every language.
fn with_english_key(label: &str, english_key: Option<&str>) -> String {
    match english_key {
        Some(key) if tr_chord(key) != key => format!("{label} {key}"),
        _ => label.to_owned(),
    }
}

/// What Enter does on an action's row: the action itself, except for keys that only make
/// sense as keys (word editing types into the shell) and for opening the palette, this
/// overview or the context menu (they would only replace what is open).
fn command_of(action: Action) -> Command {
    let runnable = action.shell_bytes().is_none()
        && !matches!(
            action,
            Action::CommandPalette | Action::ShowShortcuts | Action::ContextMenu
        );
    if runnable {
        Command::Action(action)
    } else {
        Command::Noop
    }
}

/// The rows of the overview: one per action in the order of the settings, then the fixed keys.
pub fn entries(keymap: &Keymap) -> Vec<PaletteEntry> {
    let other = i18n::other_language();
    let mut out: Vec<PaletteEntry> = Action::ALL
        .into_iter()
        .map(|action| {
            let chord = keymap.chord(action);
            let hint = match chord {
                None => Some(tr("No shortcut").to_owned()),
                Some(chord) if chord != action.default_chord() => {
                    Some(tr("Own shortcut").to_owned())
                }
                Some(_) => None,
            };
            PaletteEntry {
                dimmed: chord.is_none(),
                id: format!("shortcut:{}", action.id()),
                kind: Kind::Shortcut,
                title: action.label().to_owned(),
                alt_title: Some(with_english_key(
                    tr_in(other, action.english_label()),
                    chord.map(|chord| chord.to_string()).as_deref(),
                )),
                hint,
                shortcut: chord.map(|chord| chord.display_localized()),
                command: command_of(action),
            }
        })
        .collect();
    for (index, fixed) in FIXED.iter().enumerate() {
        out.push(PaletteEntry {
            dimmed: false,
            id: format!("shortcut:fixed:{index}"),
            kind: Kind::Shortcut,
            title: tr(fixed.label).to_owned(),
            alt_title: Some(with_english_key(
                tr_in(other, fixed.label),
                (fixed.key != "Menu").then_some(fixed.key),
            )),
            hint: fixed.context.map(|context| tr(context).to_owned()),
            shortcut: Some(fixed_key_text(fixed.key)),
            command: Command::Noop,
        });
    }
    out
}

/// Whether a key press is Ctrl+Shift+? (`modified_key`: the key with Shift applied, "?" on
/// every layout that types it with Shift).
pub fn is_help_chord(modified_key: &Key, modifiers: Modifiers) -> bool {
    modifiers.control()
        && modifiers.shift()
        && !modifiers.alt()
        && matches!(modified_key, Key::Character(c) if c.as_str() == "?")
}

/// Whether the shortcut-overview chord gives way to a full-screen program: F1 (or Shift+F1)
/// is the help key of mc, htop and vim; a chord with Ctrl or Alt is Patina's.
pub fn yields_to_programs(modifiers: Modifiers) -> bool {
    !modifiers.control() && !modifiers.alt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_language, Lang};
    use crate::keymap::Chord;
    use std::collections::BTreeMap;

    fn row<'a>(entries: &'a [PaletteEntry], id: &str) -> &'a PaletteEntry {
        entries
            .iter()
            .find(|entry| entry.id == id)
            .unwrap_or_else(|| panic!("no row {id}"))
    }

    #[test]
    fn every_action_and_the_fixed_keys_are_listed() {
        set_language(Lang::En);
        let entries = entries(&Keymap::default());
        assert_eq!(entries.len(), Action::ALL.len() + FIXED.len());
        assert!(entries.iter().all(|entry| entry.kind == Kind::Shortcut));
        for action in Action::ALL {
            let entry = row(&entries, &format!("shortcut:{}", action.id()));
            assert_eq!(entry.title, action.english_label());
            assert!(entry.shortcut.is_some(), "{action:?}");
            assert_eq!(entry.hint, None, "{action:?} has its default");
        }
        let bookmark = row(&entries, "shortcut:toggle_bookmark");
        assert_eq!(bookmark.shortcut.as_deref(), Some("Ctrl+Shift+K"));
        assert_eq!(bookmark.command, Command::Action(Action::ToggleBookmark));
        assert_eq!(
            row(&entries, "shortcut:show_shortcuts").shortcut.as_deref(),
            Some("F1")
        );
        // Keys that only make sense as keys do nothing on Enter.
        for action in [
            Action::WordLeft,
            Action::CommandPalette,
            Action::ShowShortcuts,
            Action::ContextMenu,
        ] {
            assert_eq!(
                row(&entries, &format!("shortcut:{}", action.id())).command,
                Command::Noop
            );
        }
        let fixed: Vec<&PaletteEntry> = entries
            .iter()
            .filter(|entry| entry.id.starts_with("shortcut:fixed:"))
            .collect();
        assert_eq!(fixed.len(), FIXED.len());
        assert!(fixed.iter().all(|entry| entry.command == Command::Noop));
        assert!(fixed
            .iter()
            .any(|entry| entry.shortcut.as_deref() == Some("Ctrl+Shift+?")));
        assert!(fixed
            .iter()
            .any(|entry| entry.shortcut.as_deref() == Some("Menu key")));
    }

    #[test]
    fn own_and_removed_shortcuts_are_marked() {
        set_language(Lang::En);
        let overrides = BTreeMap::from([
            ("copy".to_owned(), "ctrl+alt+c".to_owned()),
            ("toggle_bookmark".to_owned(), String::new()),
        ]);
        let (keymap, notices) = Keymap::from_overrides(&overrides);
        assert!(notices.is_empty(), "{notices:?}");
        let entries = entries(&keymap);
        let copy = row(&entries, "shortcut:copy");
        assert_eq!(copy.shortcut.as_deref(), Some("Ctrl+Alt+C"));
        assert_eq!(copy.hint.as_deref(), Some("Own shortcut"));
        assert!(!copy.dimmed);
        let removed = row(&entries, "shortcut:toggle_bookmark");
        assert_eq!(removed.shortcut, None);
        assert_eq!(removed.hint.as_deref(), Some("No shortcut"));
        assert!(removed.dimmed);
        assert_eq!(
            Chord::parse("ctrl+alt+c").ok(),
            keymap.chord(Action::Copy),
            "the overview shows the keymap's chord"
        );
    }

    #[test]
    fn the_overview_is_searchable_by_key_and_in_both_languages() {
        use crate::palette::{Mru, State, MAX_VISIBLE_ROWS};
        let first = |state: &State| {
            state
                .entry_at(0)
                .map(|entry| entry.id.clone())
                .unwrap_or_default()
        };
        set_language(Lang::En);
        let mut state = State::open_with_kind(
            entries(&Keymap::default()),
            &Mru::default(),
            MAX_VISIBLE_ROWS,
            Kind::Shortcut,
        );
        state.set_query("ctrl+shift+k".into());
        assert_eq!(first(&state), "shortcut:toggle_bookmark");
        state.set_query("lesezeichen setzen".into());
        assert_eq!(first(&state), "shortcut:toggle_bookmark");
        set_language(Lang::De);
        let mut state = State::open_with_kind(
            entries(&Keymap::default()),
            &Mru::default(),
            MAX_VISIBLE_ROWS,
            Kind::Shortcut,
        );
        let entries_de = entries(&Keymap::default());
        assert_eq!(
            row(&entries_de, "shortcut:toggle_bookmark")
                .shortcut
                .as_deref(),
            Some("Strg+Umschalt+K")
        );
        assert_eq!(
            row(&entries_de, "shortcut:toggle_bookmark").title,
            "Lesezeichen setzen oder entfernen"
        );
        state.set_query("strg+umschalt+k".into());
        assert_eq!(first(&state), "shortcut:toggle_bookmark");
        state.set_query("toggle bookmark".into());
        assert_eq!(first(&state), "shortcut:toggle_bookmark");
        // The English key text, as the handbook writes it, finds the row in German too.
        state.set_query("ctrl+shift+k".into());
        assert_eq!(first(&state), "shortcut:toggle_bookmark");
        state.set_query("ctrl+r".into());
        assert!(
            (0..)
                .map_while(|index| state.entry_at(index))
                .any(|entry| entry.id == "shortcut:fixed:13"),
            "a fixed key's English text finds its row"
        );
        assert_eq!(
            row(&entries_de, "shortcut:fixed:13").shortcut.as_deref(),
            Some("Strg+R"),
            "the shown key stays German"
        );
        set_language(Lang::En);
    }

    #[test]
    fn the_fixed_keys_are_translated() {
        set_language(Lang::De);
        for fixed in &FIXED {
            assert_ne!(tr(fixed.label), fixed.label, "{}", fixed.label);
            if let Some(context) = fixed.context {
                assert_ne!(tr(context), context, "{context}");
            }
        }
        assert_eq!(fixed_key_text("Menu"), "Menütaste");
        assert_eq!(fixed_key_text("Shift+Enter"), "Umschalt+Eingabe");
        set_language(Lang::En);
    }

    #[test]
    fn ctrl_shift_question_mark_is_recognised_on_any_layout() {
        let question = Key::Character("?".into());
        let cs = Modifiers::CTRL | Modifiers::SHIFT;
        assert!(is_help_chord(&question, cs));
        assert!(!is_help_chord(&question, Modifiers::SHIFT));
        assert!(!is_help_chord(&question, Modifiers::CTRL));
        assert!(!is_help_chord(&question, cs | Modifiers::ALT));
        // The base keys of US, German and French layouts are not the typed character.
        for base in ["/", "ß", ","] {
            assert!(!is_help_chord(&Key::Character(base.into()), cs), "{base}");
        }
    }

    #[test]
    fn f1_yields_to_full_screen_programs_only_without_ctrl_or_alt() {
        assert!(yields_to_programs(Modifiers::empty()));
        assert!(yields_to_programs(Modifiers::SHIFT));
        assert!(!yields_to_programs(Modifiers::CTRL));
        assert!(!yields_to_programs(Modifiers::ALT));
    }
}
