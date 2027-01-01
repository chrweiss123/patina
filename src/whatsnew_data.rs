// SPDX-License-Identifier: GPL-3.0-or-later
//! The highlights of "What's new", as data: for a version a title, an intro and a few cards with
//! an icon, a short text and a button that does something (opens a settings page or runs a
//! command). The English texts are keys of the translation tables (`tr()`); `CHANGELOG.md` has
//! the full list of changes of every version.
//!
//! To add a release: one more [`Notes`] at the top of [`NOTES`], texts in `i18n/de_whatsnew.rs`.

use crate::settings_ui::Category;
use crate::ui::{Hue, Name};

/// What the button of a card does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Opens this page of the settings.
    Settings(Category),
    /// Runs this command id (see the command table) for the user, with its rights as always.
    Command(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct Highlight {
    pub icon: Name,
    pub hue: Hue,
    pub title: &'static str,
    pub text: &'static str,
    /// The label of the button.
    pub button: &'static str,
    pub action: Action,
}

#[derive(Clone, Copy, Debug)]
pub struct Notes {
    pub version: &'static str,
    /// `YYYY-MM-DD`, if the release date is known.
    pub date: Option<&'static str>,
    pub title: &'static str,
    pub intro: &'static str,
    pub highlights: &'static [Highlight],
}

/// Newest first.
pub const NOTES: &[Notes] = &[
    Notes {
        version: "3.3.0",
        date: None,
        title: "Know the host before you type",
        intro: "A Linux host can show its state on the host card, Open SSH pane keeps what you typed, hosts get a note editor, and the password table and the updates got a polish.",
        highlights: &[
            Highlight {
                icon: Name::Server,
                hue: Hue::Success,
                title: "System state when connecting",
                text: "Failed services, full file systems, load and a needed reboot on the host card, from one read-only command. Off by default; you name the hosts.",
                button: "Open connection checks",
                action: Action::Settings(Category::HostChecks),
            },
            Highlight {
                icon: Name::Terminal,
                hue: Hue::Info,
                title: "Open SSH pane keeps your options",
                text: "In a pane where you typed ssh, the new pane takes over port, user, jump hosts and identity file. Nothing goes through a shell.",
                button: "Open hosts",
                action: Action::Settings(Category::Hosts),
            },
            Highlight {
                icon: Name::Pencil,
                hue: Hue::Purple,
                title: "A host note editor",
                text: "Write a Markdown note for a host in an editor of its own: Ctrl+S saves, Esc closes. It shows on the host card when a pane of that host opens.",
                button: "Open hosts",
                action: Action::Settings(Category::Hosts),
            },
            Highlight {
                icon: Name::Key,
                hue: Hue::Warning,
                title: "A password table that fits",
                text: "Long URLs are shortened, the whole address is the tooltip, and the columns you choose are kept. Presentation mode hides the tooltip.",
                button: "Open the password manager",
                action: Action::Settings(Category::SecretsEntries),
            },
            Highlight {
                icon: Name::Shield,
                hue: Hue::Accent,
                title: "Safer updates and reports",
                text: "The update check follows redirects only to GitHub release hosts. \u{201c}Report a problem\u{201d} masks more: folders, saved host names, MAC addresses, keys in links.",
                button: "Open updates",
                action: Action::Settings(Category::General),
            },
        ],
    },
    Notes {
        version: "3.2.0",
        date: None,
        title: "More comfort every day",
        intro: "The settings are sorted into nine groups, the context menu knows the host you clicked, the password manager is one table, and updates and help are easy to reach.",
        highlights: &[
            Highlight {
                icon: Name::Sliders,
                hue: Hue::Info,
                title: "Settings in nine groups",
                text: "Every page has its place, every card a title. \u{201c}\u{22ef}\u{201d} resets a whole card; the reset of each option stays.",
                button: "Open settings",
                action: Action::Settings(Category::General),
            },
            Highlight {
                icon: Name::Key,
                hue: Hue::Warning,
                title: "The password manager as a table",
                text: "The vault, KeePass, Bitwarden and the keyring in one list: filter, search, sort, copy with one click, one-time codes. A KeePass file can open with the vault.",
                button: "Open the password manager",
                action: Action::Settings(Category::SecretsEntries),
            },
            Highlight {
                icon: Name::More,
                hue: Hue::Purple,
                title: "A context menu that knows the host",
                text: "What fits the click comes first, the host you clicked has its own section, the rest opens in groups. \u{201c}Customize menu\u{2026}\u{201d} hides what you do not need.",
                button: "Context menu settings",
                action: Action::Settings(Category::Extras),
            },
            Highlight {
                icon: Name::Download,
                hue: Hue::Success,
                title: "Updates and help",
                text: "Updates show their progress and the signature check; \u{201c}Report a problem\u{201d} builds a cleaned report that you check before it goes anywhere.",
                button: "Open updates",
                action: Action::Settings(Category::General),
            },
        ],
    },
    Notes {
        version: "3.1.0",
        date: None,
        title: "A calmer look, safer secrets, a better assistant",
        intro: "Settings apply as you change them, the vault and the AI assistant got new controls, and you choose the accent color and build your own color schemes.",
        highlights: &[
            Highlight {
                icon: Name::Sliders,
                hue: Hue::Info,
                title: "Settings that save themselves",
                text: "Most settings apply at once, with \u{201c}Saved \u{b7} Undo\u{201d} and a reset for each option. Sensitive pages collect changes and ask before you leave.",
                button: "Open settings",
                action: Action::Settings(Category::General),
            },
            Highlight {
                icon: Name::Lock,
                hue: Hue::Warning,
                title: "Vault protection levels",
                text: "Choose how strongly the vault is protected and when it locks again: on screen lock, when idle, or after a fixed time.",
                button: "Open the vault",
                action: Action::Settings(Category::Secrets),
            },
            Highlight {
                icon: Name::Sparkles,
                hue: Hue::Purple,
                title: "AI assistant 2",
                text: "The assistant reads your panes when it needs to. Reading is free, writing asks first. An autonomous mode and a panic button are there for the rest.",
                button: "Open AI settings",
                action: Action::Settings(Category::AiRights),
            },
            Highlight {
                icon: Name::Plug,
                hue: Hue::Success,
                title: "Plugin API 7.1",
                text: "Plugins can start Patina commands (with your confirmation), open file dialogs and show buttons and trees on their settings pages. Plugins for 7.0 keep working.",
                button: "Open plugins",
                action: Action::Settings(Category::Plugins),
            },
            Highlight {
                icon: Name::Palette,
                hue: Hue::Accent,
                title: "Accent color and theme editor",
                text: "Pick an accent color that stays readable in every scheme, or edit your own color scheme with a live preview and contrast checks.",
                button: "Choose a color",
                action: Action::Settings(Category::Appearance),
            },
        ],
    },
    Notes {
        version: "3.0.0",
        date: Some("2026-12-31"),
        title: "The rebuild: Patina becomes modular",
        intro: "Everything is a module now, plugins dock at the same points as Patina itself, and you decide what goes where.",
        highlights: &[
            Highlight {
                icon: Name::Grid,
                hue: Hue::Info,
                title: "Modules you can switch off",
                text: "Assistant, file tree, case file, secrets, connection checks and more are modules with a switch of their own.",
                button: "Open modules",
                action: Action::Settings(Category::Modules),
            },
            Highlight {
                icon: Name::Plug,
                hue: Hue::Purple,
                title: "Plugin API 7: WebAssembly and Lua",
                text: "Plugins get their own panes, fields in the pane header, marks in the terminal text and hover cards with buttons, each behind a right.",
                button: "Open plugins",
                action: Action::Settings(Category::Plugins),
            },
            Highlight {
                icon: Name::Sliders,
                hue: Hue::Success,
                title: "Customise the bars",
                text: "Drag the items of the head bar, pane header and status bar where you want them, and place the sidebar views.",
                button: "Start customise mode",
                action: Action::Command("ui.customize"),
            },
            Highlight {
                icon: Name::Folder,
                hue: Hue::Warning,
                title: "File preview",
                text: "Markdown, images, JSON, YAML, CSV and logs in a pane of their own, on this computer and over ssh, read only.",
                button: "Open a preview",
                action: Action::Command("preview.open"),
            },
        ],
    },
];

/// The notes of a version.
pub fn notes_of(version: &str) -> Option<&'static Notes> {
    NOTES.iter().find(|notes| notes.version == version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{self, Lang};

    fn texts(notes: &Notes) -> Vec<&'static str> {
        let mut out = vec![notes.title, notes.intro];
        for h in notes.highlights {
            out.extend([h.title, h.text, h.button]);
        }
        out
    }

    #[test]
    fn every_text_has_a_german_translation_and_every_action_exists() {
        for notes in NOTES {
            for text in texts(notes) {
                assert!(i18n::tests::has_german(text), "missing German text: {text}");
                i18n::set_language(Lang::De);
                assert_ne!(i18n::tr(text), text, "{text}");
                i18n::set_language(Lang::En);
            }
            for h in notes.highlights {
                if let Action::Command(id) = h.action {
                    assert!(
                        crate::commands_table::ROWS.iter().any(|row| row.id == id),
                        "{id}: no such command"
                    );
                }
            }
        }
    }

    #[test]
    fn versions_are_unique_newest_first_and_cards_are_short() {
        let mut last = None;
        for notes in NOTES {
            let v = crate::changelog::core_version(notes.version).expect("a version");
            assert!(
                last.is_none_or(|l| v < l),
                "{}: newest first",
                notes.version
            );
            last = Some(v);
            assert!(notes.highlights.len() <= 6 && !notes.highlights.is_empty());
            for h in notes.highlights {
                assert!(h.text.chars().count() <= 200, "{}: keep it short", h.title);
                assert!(h.title.chars().count() <= 40, "{}", h.title);
            }
            if let Some(date) = notes.date {
                assert!(crate::whatsnew::iso_date(date).is_some(), "{date}");
            }
        }
        assert!(notes_of("3.1.0").is_some() && notes_of("9.9.9").is_none());
    }
}
