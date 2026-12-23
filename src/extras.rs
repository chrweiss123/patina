// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Extras": small conveniences that are all off by default and switched on one by one
//! (`[extras]` in the config file, the "Extras" page of the settings dialog).
//!
//! This module only holds the settings and the pure helpers around them; the features live
//! where they act (copying in `selection_text.rs` and `copyfmt.rs`, pasting in `cleantext.rs`,
//! host names in `hostlinks.rs`, progress in `progress.rs`, the rest in `extras_app.rs` and
//! the pane's canvas in `view.rs`).

/// How a double click finds the ends of a word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WordBoundaries {
    /// The terminal core's set: `-`, `.`, `/`, `@` and `=` are part of a word.
    #[default]
    Default,
    /// Host names with `-` and `.` are selected whole; `@`, `:`, `/`, `=` and more end them.
    Hosts,
    /// The user's own characters (plus space and tab).
    Custom,
}

impl WordBoundaries {
    #[cfg(test)]
    pub const ALL: [WordBoundaries; 3] = [
        WordBoundaries::Default,
        WordBoundaries::Hosts,
        WordBoundaries::Custom,
    ];

    /// The identifier used in the config file.
    pub fn id(self) -> &'static str {
        match self {
            WordBoundaries::Default => "default",
            WordBoundaries::Hosts => "hosts",
            WordBoundaries::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.to_ascii_lowercase().as_str() {
            "default" => Some(WordBoundaries::Default),
            "hosts" => Some(WordBoundaries::Hosts),
            "custom" => Some(WordBoundaries::Custom),
            _ => None,
        }
    }
}

/// Most characters of the user's own word separators.
pub const MAX_SEPARATORS: usize = 64;

/// The terminal core's word separators (today's behaviour).
pub const DEFAULT_SEPARATORS: &str = alacritty_terminal::term::SEMANTIC_ESCAPE_CHARS;

/// The "Hosts" preset: the core's set plus `@ / \ = ; ! ? * & # $ % ^ ~ +`. `-` and `.` stay
/// inside words, so `root@web-01.example.com:/var` gives `web-01.example.com`.
pub const HOST_SEPARATORS: &str = ",│`|:\"' ()[]{}<>\t@/\\=;!?*&#$%^~+";

/// Weakest and strongest dimming of inactive panes, in percent, and the default.
pub const DIM_MIN: u32 = 10;
pub const DIM_MAX: u32 = 70;
pub const DIM_DEFAULT: u32 = 30;

/// The extras and their settings (all off: Patina behaves as without them).
#[derive(Clone, Debug, PartialEq)]
pub struct Extras {
    /// "Copy as Markdown" in the pane menu, the block menu and the palette.
    pub copy_markdown: bool,
    /// Copying a selection leaves out the prompts of command blocks and the spaces at line
    /// ends; the block menu gets "Copy command and output".
    pub copy_without_prompt: bool,
    /// Typographic characters become plain ones before pasting.
    pub clean_paste: bool,
    /// Selecting copies to the clipboard, a right click pastes, Shift+right click opens the menu.
    pub putty_mode: bool,
    /// The menu of a group's tab offers "Copy host names".
    pub copy_group_hosts: bool,
    /// Ctrl+click on a host name or IP address opens the quick connect with it filled in.
    pub ctrl_click_hosts: bool,
    /// What ends a word for a double click.
    pub word_boundaries: WordBoundaries,
    /// The characters for `WordBoundaries::Custom` (checked with [`valid_separators`]).
    pub word_separators: String,
    /// A tab without a name of its own shows the ssh host of its focused pane.
    pub tab_name_from_host: bool,
    /// The panes of a split tab that do not have the focus show their text dimmed.
    pub dim_inactive_panes: bool,
    /// How much (percent, [`DIM_MIN`]..=[`DIM_MAX`]) the text of inactive panes is dimmed.
    pub dim_strength: u32,
    /// The start time of each command at the right end of its prompt line.
    pub block_timestamps: bool,
    /// Progress reported by programs (OSC 9;4) as a thin bar in their tab.
    pub tab_progress: bool,
    /// The bell makes the pane light up and marks its tab while it is in the background.
    pub visual_bell: bool,
    /// The pane under the pointer gets the keyboard focus after a short pause.
    pub focus_follows_mouse: bool,
    /// Ctrl+mouse wheel changes the text size of the pane under the pointer only.
    pub pane_zoom: bool,
    /// Closing a pane, tab or window asks first while a program other than the shell runs.
    pub confirm_close_running: bool,
}

impl Default for Extras {
    fn default() -> Self {
        Self {
            copy_markdown: false,
            copy_without_prompt: false,
            clean_paste: false,
            putty_mode: false,
            copy_group_hosts: false,
            ctrl_click_hosts: false,
            word_boundaries: WordBoundaries::Default,
            word_separators: String::new(),
            tab_name_from_host: false,
            dim_inactive_panes: false,
            dim_strength: DIM_DEFAULT,
            block_timestamps: false,
            tab_progress: false,
            visual_bell: false,
            focus_follows_mouse: false,
            pane_zoom: false,
            confirm_close_running: false,
        }
    }
}

impl Extras {
    /// How much the text of an inactive pane is dimmed (0: not at all, 1: fully into the
    /// background).
    pub fn dim_amount(&self) -> f32 {
        if self.dim_inactive_panes {
            self.dim_strength.clamp(DIM_MIN, DIM_MAX) as f32 / 100.0
        } else {
            0.0
        }
    }

    /// The characters that end a word for a double click.
    pub fn separators(&self) -> String {
        match self.word_boundaries {
            WordBoundaries::Default => DEFAULT_SEPARATORS.to_owned(),
            WordBoundaries::Hosts => HOST_SEPARATORS.to_owned(),
            WordBoundaries::Custom if valid_separators(&self.word_separators) => {
                let mut out = String::new();
                for c in self.word_separators.chars().chain([' ', '\t']) {
                    if !out.contains(c) {
                        out.push(c);
                    }
                }
                out
            }
            // A value that cannot be used never reaches the terminal.
            WordBoundaries::Custom => DEFAULT_SEPARATORS.to_owned(),
        }
    }
}

/// Whether the user's word separators can be used: at most [`MAX_SEPARATORS`] characters, no
/// control characters and none of the invisible ones.
pub fn valid_separators(text: &str) -> bool {
    text.chars().count() <= MAX_SEPARATORS
        && !text.chars().any(crate::cleantext::is_hidden)
        && !text.contains('\u{AD}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_off_by_default() {
        let extras = Extras::default();
        assert!(
            !extras.copy_markdown
                && !extras.copy_without_prompt
                && !extras.clean_paste
                && !extras.putty_mode
                && !extras.copy_group_hosts
                && !extras.ctrl_click_hosts
                && !extras.tab_name_from_host
                && !extras.dim_inactive_panes
                && !extras.block_timestamps
                && !extras.tab_progress
                && !extras.visual_bell
                && !extras.focus_follows_mouse
                && !extras.pane_zoom
                && !extras.confirm_close_running
        );
        assert_eq!(extras.dim_strength, DIM_DEFAULT);
        assert_eq!(extras.dim_amount(), 0.0);
        assert_eq!(extras.word_boundaries, WordBoundaries::Default);
        assert_eq!(extras.separators(), DEFAULT_SEPARATORS);
    }

    #[test]
    fn dimming_is_kept_within_its_range() {
        let mut extras = Extras {
            dim_inactive_panes: true,
            ..Extras::default()
        };
        assert!((extras.dim_amount() - 0.3).abs() < 1e-6);
        extras.dim_strength = 500;
        assert!((extras.dim_amount() - 0.7).abs() < 1e-6);
        extras.dim_strength = 0;
        assert!((extras.dim_amount() - 0.1).abs() < 1e-6);
    }

    #[test]
    fn word_boundary_ids_round_trip() {
        for mode in WordBoundaries::ALL {
            assert_eq!(WordBoundaries::from_id(mode.id()), Some(mode));
        }
        assert_eq!(
            WordBoundaries::from_id("HOSTS"),
            Some(WordBoundaries::Hosts)
        );
        assert_eq!(WordBoundaries::from_id("words"), None);
    }

    #[test]
    fn the_hosts_preset_ends_words_at_at_colon_slash_and_equals_but_not_dash_or_dot() {
        let extras = Extras {
            word_boundaries: WordBoundaries::Hosts,
            ..Extras::default()
        };
        let separators = extras.separators();
        for c in ['@', ':', '/', '=', ' ', '\t'] {
            assert!(separators.contains(c), "{c:?}");
        }
        for c in ['-', '.', '_'] {
            assert!(!separators.contains(c), "{c:?}");
        }
        // Everything the default ends a word at still ends it.
        assert!(DEFAULT_SEPARATORS.chars().all(|c| separators.contains(c)));
    }

    #[test]
    fn custom_separators_always_include_space_and_tab_once() {
        let extras = Extras {
            word_boundaries: WordBoundaries::Custom,
            word_separators: ",, ;".into(),
            ..Extras::default()
        };
        assert_eq!(extras.separators(), ", ;\t");
        let empty = Extras {
            word_boundaries: WordBoundaries::Custom,
            ..Extras::default()
        };
        assert_eq!(empty.separators(), " \t");
    }

    #[test]
    fn unusable_custom_separators_never_reach_the_terminal() {
        assert!(valid_separators(""));
        assert!(valid_separators(",;@"));
        assert!(valid_separators(&"x".repeat(MAX_SEPARATORS)));
        assert!(!valid_separators(&"x".repeat(MAX_SEPARATORS + 1)));
        assert!(!valid_separators("a\u{7}"));
        assert!(!valid_separators("a\u{200B}"));
        assert!(!valid_separators("a\n"));
        let extras = Extras {
            word_boundaries: WordBoundaries::Custom,
            word_separators: "\u{1b}[".into(),
            ..Extras::default()
        };
        assert_eq!(extras.separators(), DEFAULT_SEPARATORS);
    }
}
