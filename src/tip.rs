// SPDX-License-Identifier: GPL-3.0-or-later
//! Hover help for buttons that show only an icon: the (translated) name of what the
//! button does and, if it has one, its keyboard shortcut ("New tab (Ctrl+Shift+T)").

use crate::present_view::text;
use std::time::Duration;

use iced::widget::{container, tooltip};
use iced::Element;

use crate::i18n::{tr, tr_chord};
use crate::keymap::{Action, Keymap};
use crate::theme::{self, dim, Surface};

pub use iced::widget::tooltip::Position;

/// How long the pointer rests on a button before its help shows.
const DELAY: Duration = Duration::from_millis(500);

/// "Name (Shortcut)", or the name alone for an empty shortcut (an action without a chord).
fn label(name: &str, shortcut: &str) -> String {
    if shortcut.is_empty() {
        name.to_owned()
    } else {
        format!("{name} ({shortcut})")
    }
}

/// The help of a button that runs a keymap action: `name` (an English text for `tr()`)
/// with the action's current chord, so a rebound shortcut shows its new keys.
pub fn for_action(name: &'static str, keymap: &Keymap, action: Action) -> String {
    label(tr(name), &keymap.shortcut_label(action))
}

/// The help of a button that runs the command `id`, with its current chord; `name` is shown as it
/// is (a module's own text).
pub fn for_command(name: &str, keymap: &Keymap, id: &str) -> String {
    label(name, &keymap.label_of(id))
}

/// The help of a button with a fixed key (`chord` in English key names, "Shift+Enter").
pub fn with_key(name: &'static str, chord: &str) -> String {
    label(tr(name), &tr_chord(chord))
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
        assert_eq!(label("Close", "Escape"), "Close (Escape)");
        assert_eq!(label("Close", ""), "Close");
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

    /// Every help text passed to `tip::for_action()` or `tip::with_key()` as a literal has a
    /// German entry (the literals passed to `tr()` are checked for the whole tree in `i18n`).
    #[test]
    fn every_help_text_has_a_german_translation() {
        let mut helpers = 0;
        for (_, source) in crate::i18n::tests::tree() {
            let source = crate::i18n::tests::join_call_lines(&source);
            for call in ["tip::for_action(\"", "tip::with_key(\""] {
                for part in source.split(call).skip(1) {
                    let key = &part[..part.find('"').expect("closing quote")];
                    assert!(
                        crate::i18n::tests::has_german(key),
                        "missing German help text: {key}"
                    );
                    helpers += 1;
                }
            }
        }
        assert!(helpers >= 8, "only {helpers} help texts found");
    }

    /// An icon-only button has no text of its own: it must carry its name as a tooltip (the one
    /// text a person who does not know the icon gets). The scan looks at the lines after a
    /// `button(` that holds only an icon or glyph for a `tip` call.
    #[test]
    fn every_icon_only_button_has_a_name() {
        let mut found = 0;
        for (path, source) in crate::i18n::tests::tree() {
            let code = source.split("#[cfg(test)]").next().unwrap_or(&source);
            let lines: Vec<&str> = code.lines().collect();
            for (index, line) in lines.iter().enumerate() {
                let start = line.trim_start();
                let next = lines.get(index + 1).map_or("", |next| next.trim_start());
                let icon_only = ["icons::icon(", "glyph_canvas(", "svg("];
                let opens = start.contains("button(")
                    && icon_only.iter().any(|call| {
                        start.contains(&format!("button({call}"))
                            || (start.trim_end().ends_with("button(") && next.starts_with(call))
                    });
                if opens {
                    found += 1;
                    let context = lines[index..(index + 16).min(lines.len())].join("\n");
                    assert!(
                        context.contains("tip"),
                        "{}:{}: an icon-only button without a tooltip",
                        path.display(),
                        index + 1
                    );
                }
            }
        }
        assert!(found >= 3, "only {found} icon-only buttons found");
    }
}
