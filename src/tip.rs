// SPDX-License-Identifier: GPL-3.0-or-later
//! Hover help for buttons that show only an icon: the (translated) name of what the
//! button does and, if it has one, its keyboard shortcut ("New tab (Ctrl+Shift+T)").

use std::time::Duration;

use iced::widget::{container, text, tooltip};
use iced::Element;

use crate::i18n::{tr, tr_chord};
use crate::keymap::{Action, Keymap};
use crate::theme::{self, dim, Surface};

pub use iced::widget::tooltip::Position;

/// How long the pointer rests on a button before its help shows.
const DELAY: Duration = Duration::from_millis(500);

/// "Name (Shortcut)", or the name alone without a shortcut.
pub fn label(name: &str, shortcut: Option<&str>) -> String {
    match shortcut.filter(|shortcut| !shortcut.is_empty()) {
        Some(shortcut) => format!("{name} ({shortcut})"),
        None => name.to_owned(),
    }
}

/// The help of a button that runs a keymap action: `name` (an English text for `tr()`)
/// with the action's current chord, so a rebound shortcut shows its new keys.
pub fn for_action(name: &'static str, keymap: &Keymap, action: Action) -> String {
    label(tr(name), Some(&keymap.shortcut_label(action)))
}

/// The help of a button with a fixed key (`chord` in English key names, "Shift+Enter").
pub fn with_key(name: &'static str, chord: &str) -> String {
    label(tr(name), Some(&tr_chord(chord)))
}

/// `content` with `help` shown next to it after a short rest of the pointer: a small card
/// in the colours of the context menu.
pub fn tip<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    help: impl Into<String>,
    position: Position,
) -> Element<'a, M> {
    let card = container(text(help.into()).size(dim::font_small()))
        .padding([dim::space_xs(), dim::space_m()])
        .style(theme::container_style(Surface::Menu, dim::radius_small()));
    tooltip(content, card, position)
        .gap(dim::space_xs())
        .delay(DELAY)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_language, Lang};

    #[test]
    fn labels_carry_the_shortcut_when_there_is_one() {
        assert_eq!(label("Close", Some("Escape")), "Close (Escape)");
        assert_eq!(label("Close", Some("")), "Close");
        assert_eq!(label("Minimize", None), "Minimize");
    }

    #[test]
    fn action_help_follows_the_keymap_and_the_language() {
        let mut keymap = Keymap::default();
        let default = keymap.shortcut_label(Action::NewTab);
        assert_eq!(
            for_action("New tab", &keymap, Action::NewTab),
            format!("New tab ({default})")
        );
        let chord = crate::keymap::Chord::parse("ctrl+alt+n").expect("chord");
        keymap.set(Action::NewTab, chord).expect("free chord");
        assert_eq!(
            for_action("New tab", &keymap, Action::NewTab),
            "New tab (Ctrl+Alt+N)"
        );
        set_language(Lang::De);
        let german = for_action("New tab", &keymap, Action::NewTab);
        let fixed = with_key("Previous match", "Shift+Enter");
        set_language(Lang::En);
        assert_eq!(german, "Neuer Tab (Strg+Alt+N)");
        assert_eq!(fixed, "Vorheriger Treffer (Umschalt+Eingabe)");
    }

    /// Every help text in the files that use `tip` has a German entry: the literals passed to
    /// `tr()` (all of them, not only help texts), `tip::for_action()` and `tip::with_key()`.
    #[test]
    fn every_help_text_has_a_german_translation() {
        let sources = [
            include_str!("titlebar.rs"),
            include_str!("search.rs"),
            include_str!("settings_ui.rs"),
            include_str!("settings_pages.rs"),
            include_str!("hostdialog.rs"),
            include_str!("tabmenu.rs"),
        ];
        let mut helpers = 0;
        for source in sources {
            let source = crate::i18n::tests::join_call_lines(source);
            for call in ["tr(\"", "tip::for_action(\"", "tip::with_key(\""] {
                for part in source.split(call).skip(1) {
                    let key = &part[..part.find('"').expect("closing quote")];
                    assert!(
                        crate::i18n::tests::has_german(key),
                        "missing German help text: {key}"
                    );
                    helpers += usize::from(call != "tr(\"");
                }
            }
        }
        assert!(helpers >= 8, "only {helpers} help texts found");
    }
}
