// SPDX-License-Identifier: GPL-3.0-or-later
//! Configurable keyboard shortcuts of the application.
//!
//! Every fixed app shortcut is an [`Action`] with a stable string id, a default
//! [`Chord`] and an English label. A [`Keymap`] assigns exactly one chord to
//! each action (unique among all actions) and matches key events to actions.
//! Overrides come from the config map `settings.keys` (`action id -> chord`).
//!
//! # Chord syntax
//! `ctrl+shift+t`, `ctrl+pageup`, `alt+left`, `ctrl+comma`, `ctrl+plus`,
//! case-insensitive. Modifiers: `ctrl`, `shift`, `alt`. Keys: a letter or digit,
//! a symbol name (`comma`, `period`, `plus`, `minus`, `slash`, `backslash`,
//! `semicolon`, `quote`, `bracketleft`, `bracketright`, `backtick`), any other
//! single character (`#`, `<`, `ü`, ...) or a named key (`left`, `right`, `up`,
//! `down`, `pageup`, `pagedown`, `home`, `end`, `insert`, `delete`, `backspace`,
//! `space`, `tab`, `enter`, `escape`, `f1`..`f12`).
//!
//! # Matching rules
//! * Ctrl and Alt must match exactly; Super is ignored.
//! * Letters and named keys: Shift must match exactly.
//! * Symbols and digits: Shift is ignored (the shifted character depends on the
//!   layout), so a chord never has Shift with a symbol or digit. One exception:
//!   if Ctrl+Shift+symbol produces a control code (Ctrl+Shift+- is Ctrl+_, the
//!   readline undo), it is no shortcut and goes to the terminal.
//! * `=` is the same key as `+`, `_` the same as `-` (layout quirks: "+" is its
//!   own key on a German keyboard, Shift+"=" on others; the numeric keypad
//!   sends the plain characters, see [`crate::keys::effective_key`]).
//!
//! # Reserved chords
//! A chord cannot be assigned if it
//! * uses Escape or Enter (they close menus and drive the search bar),
//! * is Alt+C (toggles case sensitivity in the search bar),
//! * has neither Ctrl nor Alt (normal typing must never be hijacked; only the
//!   function keys F1..F12 are exempt, so a lone Tab or Shift+letter is refused),
//! * is Ctrl without Shift or Alt plus a letter, Space, a digit 2..8 or one of
//!   `@ [ \ ] ^ / ?` (those are terminal control codes such as Ctrl+C).
//!
//! The Menu key is no chord: it always opens the context menu, like the
//! changeable [`Action::ContextMenu`] (Shift+F10).
//!
//! An action new in a release whose default chord the user's own shortcuts already give
//! to another action has no chord at all (see `Keymap::release_added_defaults`).

// The editing API (set/reset/conflict/overrides/...) is used by the settings page, which lands separately.

use std::collections::BTreeMap;
use std::fmt;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::i18n::{fill, tr};

/// Every fixed application shortcut, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    NewTab,
    /// Open a new window with one tab.
    NewWindow,
    NextTab,
    PrevTab,
    MoveTabLeft,
    MoveTabRight,
    SplitBelow,
    SplitBeside,
    ClosePane,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    Copy,
    Paste,
    SelectAll,
    Search,
    /// Search the text of every pane of every window.
    SearchAllPanes,
    DeleteWordLeft,
    DeleteWordRight,
    WordLeft,
    WordRight,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    RenamePane,
    OpenSettings,
    OpenHostList,
    ToggleBroadcast,
    ToggleBroadcastInput,
    /// Switch the input editor of the focused pane on or off (see `editor/`).
    ToggleEditor,
    ConnectToHost,
    /// Scroll to the previous prompt (needs the shell integration).
    PrevPrompt,
    /// Scroll to the next prompt (needs the shell integration).
    NextPrompt,
    /// Scroll to the previous command that failed (needs the shell integration).
    PrevFailedPrompt,
    /// Scroll to the next command that failed (needs the shell integration).
    NextFailedPrompt,
    /// Open the command palette.
    CommandPalette,
    /// Show only the focused pane in its tab, or bring the others back.
    MaximizePane,
    /// Swap the focused pane with its neighbour in that direction (the keyboard
    /// way to drag a pane by its name).
    MovePaneLeft,
    MovePaneRight,
    MovePaneUp,
    MovePaneDown,
    /// Put the keyboard focus on the buttons of the notice, crash and update bars.
    FocusBars,
    /// Choose a snippet to insert (the command palette, showing only snippets).
    OpenSnippets,
    /// Rename the visible tab (inline, in the tab strip).
    RenameTab,
    /// Close the visible tab with all its panes (a protected tab asks first).
    CloseTab,
    /// Open the context menu of the focused pane at its text cursor. The Menu key does
    /// the same; it is fixed and no chord.
    ContextMenu,
    /// The overview of all keyboard shortcuts (the palette with only them). Ctrl+Shift+? and
    /// the Help key do the same; they are fixed and no chord.
    ShowShortcuts,
    /// Open the most recently closed tab or pane again (the palette lists the last ten).
    ReopenClosed,
    /// Mark the line at the cursor (or the selection's first line) in the scrollback, or unmark it.
    ToggleBookmark,
    /// Scroll to the previous bookmark of the focused pane.
    PrevBookmark,
    /// Scroll to the next bookmark of the focused pane.
    NextBookmark,
    /// Start or stop the evidence log of the focused pane (see `evidence_app.rs`).
    ToggleEvidenceLog,
    /// Pause or resume the rules that run commands without asking (only while automatic is on).
    PauseAutomatic,
    /// Open the card "Case file" (incident mode, see `case_app.rs`).
    OpenCase,
    /// Show or hide the runbooks in the sidebar (see `runbooks_app.rs`).
    ToggleRunbooks,
    /// The long commands running in all panes of all windows (see `jobs.rs`).
    JobOverview,
    /// Switch presentation mode on or off (see `present_app.rs`).
    TogglePresentation,
    /// Choose a workspace to switch to (the command palette, showing only workspaces).
    SwitchWorkspace,
    /// Show or hide the host cockpit in the sidebar (see `cockpit_app.rs`).
    ToggleHostCockpit,
    /// Show or hide the file browser in the sidebar (see `files_app.rs`).
    ToggleFiles,
    /// Show or hide the AI assistant in the sidebar (see `ai/chat_app.rs`).
    ToggleAi,
    /// Insert the saved password offered for the focused pane's password prompt (see
    /// `password_app.rs`).
    InsertPassword,
    /// Show or hide a plugin's sidebar: the one shown last, the only one, or a choice in the
    /// command palette (see `plugin_panel_app.rs`).
    TogglePluginPanel,
    /// Choose one of Patina's recent copies to copy again (see `cliphistory_app.rs`).
    ClipboardHistory,
}

impl Action {
    /// All actions in display order.
    pub const ALL: [Action; 65] = [
        Action::NewTab,
        Action::NewWindow,
        Action::NextTab,
        Action::PrevTab,
        Action::MoveTabLeft,
        Action::MoveTabRight,
        Action::SplitBelow,
        Action::SplitBeside,
        Action::ClosePane,
        Action::FocusLeft,
        Action::FocusRight,
        Action::FocusUp,
        Action::FocusDown,
        Action::Copy,
        Action::Paste,
        Action::SelectAll,
        Action::Search,
        Action::SearchAllPanes,
        Action::DeleteWordLeft,
        Action::DeleteWordRight,
        Action::WordLeft,
        Action::WordRight,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ZoomReset,
        Action::RenamePane,
        Action::OpenSettings,
        Action::OpenHostList,
        Action::ToggleBroadcast,
        Action::ToggleBroadcastInput,
        Action::ToggleEditor,
        Action::ConnectToHost,
        Action::PrevPrompt,
        Action::NextPrompt,
        Action::PrevFailedPrompt,
        Action::NextFailedPrompt,
        Action::CommandPalette,
        Action::MaximizePane,
        Action::MovePaneLeft,
        Action::MovePaneRight,
        Action::MovePaneUp,
        Action::MovePaneDown,
        Action::FocusBars,
        Action::OpenSnippets,
        Action::RenameTab,
        Action::CloseTab,
        Action::ContextMenu,
        Action::ShowShortcuts,
        Action::ReopenClosed,
        Action::ToggleBookmark,
        Action::PrevBookmark,
        Action::NextBookmark,
        Action::ToggleEvidenceLog,
        Action::PauseAutomatic,
        Action::OpenCase,
        Action::ToggleRunbooks,
        Action::JobOverview,
        Action::TogglePresentation,
        Action::SwitchWorkspace,
        Action::ToggleHostCockpit,
        Action::ToggleFiles,
        Action::ToggleAi,
        Action::InsertPassword,
        Action::TogglePluginPanel,
        Action::ClipboardHistory,
    ];

    /// Stable id used as key in the config map.
    pub fn id(self) -> &'static str {
        match self {
            Action::NewTab => "new_tab",
            Action::NewWindow => "new_window",
            Action::NextTab => "next_tab",
            Action::PrevTab => "prev_tab",
            Action::MoveTabLeft => "move_tab_left",
            Action::MoveTabRight => "move_tab_right",
            Action::SplitBelow => "split_below",
            Action::SplitBeside => "split_beside",
            Action::ClosePane => "close_pane",
            Action::FocusLeft => "focus_left",
            Action::FocusRight => "focus_right",
            Action::FocusUp => "focus_up",
            Action::FocusDown => "focus_down",
            Action::Copy => "copy",
            Action::Paste => "paste",
            Action::SelectAll => "select_all",
            Action::Search => "search",
            Action::SearchAllPanes => "search_all_panes",
            Action::DeleteWordLeft => "delete_word_left",
            Action::DeleteWordRight => "delete_word_right",
            Action::WordLeft => "word_left",
            Action::WordRight => "word_right",
            Action::ZoomIn => "zoom_in",
            Action::ZoomOut => "zoom_out",
            Action::ZoomReset => "zoom_reset",
            Action::RenamePane => "rename_pane",
            Action::OpenSettings => "open_settings",
            Action::OpenHostList => "open_host_list",
            Action::ToggleBroadcast => "toggle_broadcast",
            Action::ToggleBroadcastInput => "broadcast_input",
            Action::ToggleEditor => "toggle_editor",
            Action::ConnectToHost => "connect_to_host",
            Action::PrevPrompt => "prev_prompt",
            Action::NextPrompt => "next_prompt",
            Action::PrevFailedPrompt => "prev_failed_prompt",
            Action::NextFailedPrompt => "next_failed_prompt",
            Action::CommandPalette => "command_palette",
            Action::MaximizePane => "maximize_pane",
            Action::MovePaneLeft => "move_pane_left",
            Action::MovePaneRight => "move_pane_right",
            Action::MovePaneUp => "move_pane_up",
            Action::MovePaneDown => "move_pane_down",
            Action::FocusBars => "focus_bars",
            Action::OpenSnippets => "open_snippets",
            Action::RenameTab => "rename_tab",
            Action::CloseTab => "close_tab",
            Action::ContextMenu => "context_menu",
            Action::ShowShortcuts => "show_shortcuts",
            Action::ReopenClosed => "reopen_closed",
            Action::ToggleBookmark => "toggle_bookmark",
            Action::PrevBookmark => "prev_bookmark",
            Action::NextBookmark => "next_bookmark",
            Action::ToggleEvidenceLog => "toggle_evidence_log",
            Action::PauseAutomatic => "pause_automatic",
            Action::OpenCase => "open_case",
            Action::ToggleRunbooks => "toggle_runbooks",
            Action::JobOverview => "job_overview",
            Action::TogglePresentation => "toggle_presentation",
            Action::SwitchWorkspace => "switch_workspace",
            Action::ToggleHostCockpit => "toggle_host_cockpit",
            Action::ToggleFiles => "toggle_files",
            Action::ToggleAi => "toggle_ai",
            Action::InsertPassword => "insert_password",
            Action::TogglePluginPanel => "toggle_plugin_panel",
            Action::ClipboardHistory => "clipboard_history",
        }
    }

    pub fn from_id(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|action| action.id() == id)
    }

    /// English label (the translation key).
    pub fn english_label(self) -> &'static str {
        match self {
            Action::NewTab => "New tab",
            Action::NewWindow => "New window",
            Action::NextTab => "Next tab",
            Action::PrevTab => "Previous tab",
            Action::MoveTabLeft => "Move tab left",
            Action::MoveTabRight => "Move tab right",
            Action::SplitBelow => "Split below",
            Action::SplitBeside => "Split beside",
            Action::ClosePane => "Close pane",
            Action::FocusLeft => "Focus pane left",
            Action::FocusRight => "Focus pane right",
            Action::FocusUp => "Focus pane above",
            Action::FocusDown => "Focus pane below",
            Action::Copy => "Copy",
            Action::Paste => "Paste",
            Action::SelectAll => "Select all",
            Action::Search => "Search",
            Action::SearchAllPanes => "Search in all panes",
            Action::DeleteWordLeft => "Delete word left",
            Action::DeleteWordRight => "Delete word right",
            Action::WordLeft => "Word left",
            Action::WordRight => "Word right",
            Action::ZoomIn => "Zoom in",
            Action::ZoomOut => "Zoom out",
            Action::ZoomReset => "Reset zoom",
            Action::RenamePane => "Rename pane",
            Action::OpenSettings => "Settings",
            Action::OpenHostList => "Open host list…",
            Action::ToggleBroadcast => "Broadcast menu",
            Action::ToggleBroadcastInput => "Toggle broadcast input line",
            Action::ToggleEditor => "Toggle input editor",
            Action::ConnectToHost => "Connect to host",
            Action::PrevPrompt => "Previous prompt",
            Action::NextPrompt => "Next prompt",
            Action::PrevFailedPrompt => "Previous failed command",
            Action::NextFailedPrompt => "Next failed command",
            Action::CommandPalette => "Command palette",
            Action::MaximizePane => "Maximise pane",
            Action::MovePaneLeft => "Move pane left",
            Action::MovePaneRight => "Move pane right",
            Action::MovePaneUp => "Move pane up",
            Action::MovePaneDown => "Move pane down",
            Action::FocusBars => "Focus the notice bar",
            Action::OpenSnippets => "Snippets…",
            Action::RenameTab => "Rename tab",
            Action::CloseTab => "Close tab",
            Action::ContextMenu => "Open context menu",
            Action::ShowShortcuts => "Show keyboard shortcuts",
            Action::ReopenClosed => "Reopen closed tab or pane",
            Action::ToggleBookmark => "Toggle bookmark",
            Action::PrevBookmark => "Previous bookmark",
            Action::NextBookmark => "Next bookmark",
            Action::ToggleEvidenceLog => "Start or stop the evidence log",
            Action::PauseAutomatic => "Pause or resume automatic rules",
            Action::OpenCase => "Case file…",
            Action::ToggleRunbooks => "Show or hide runbooks",
            Action::JobOverview => "Job overview",
            Action::TogglePresentation => "Presentation mode on or off",
            Action::SwitchWorkspace => "Switch workspace…",
            Action::ToggleHostCockpit => "Show or hide the host cockpit",
            Action::ToggleFiles => "Show or hide the file browser",
            Action::ToggleAi => "Show or hide the AI assistant",
            Action::InsertPassword => "Insert the saved password",
            Action::TogglePluginPanel => "Show or hide a plugin sidebar",
            Action::ClipboardHistory => "Clipboard history…",
        }
    }

    /// Label in the current UI language.
    pub fn label(self) -> &'static str {
        tr(self.english_label())
    }

    /// Built-in chord.
    pub fn default_chord(self) -> Chord {
        let ctrl_shift = |c: char| Chord::new(true, true, false, ChordKey::Char(c));
        let alt = |key: NamedKey| Chord::new(false, false, true, ChordKey::Named(key));
        let ctrl = |key: ChordKey| Chord::new(true, false, false, key);
        let ctrl_shift_alt = |key: NamedKey| Chord::new(true, true, true, ChordKey::Named(key));
        match self {
            Action::NewTab => ctrl_shift('t'),
            Action::NewWindow => ctrl_shift('m'),
            Action::NextTab => ctrl(ChordKey::Named(NamedKey::PageDown)),
            Action::PrevTab => ctrl(ChordKey::Named(NamedKey::PageUp)),
            Action::MoveTabLeft => Chord::new(true, true, false, ChordKey::Named(NamedKey::PageUp)),
            Action::MoveTabRight => {
                Chord::new(true, true, false, ChordKey::Named(NamedKey::PageDown))
            }
            Action::SplitBelow => ctrl_shift('o'),
            Action::SplitBeside => ctrl_shift('e'),
            Action::ClosePane => ctrl_shift('w'),
            Action::FocusLeft => alt(NamedKey::Left),
            Action::FocusRight => alt(NamedKey::Right),
            Action::FocusUp => alt(NamedKey::Up),
            Action::FocusDown => alt(NamedKey::Down),
            Action::Copy => ctrl_shift('c'),
            Action::Paste => ctrl_shift('v'),
            Action::SelectAll => ctrl_shift('a'),
            Action::Search => ctrl_shift('f'),
            Action::SearchAllPanes => ctrl_shift('g'),
            Action::DeleteWordLeft => ctrl(ChordKey::Named(NamedKey::Backspace)),
            Action::DeleteWordRight => ctrl(ChordKey::Named(NamedKey::Delete)),
            Action::WordLeft => ctrl(ChordKey::Named(NamedKey::Left)),
            Action::WordRight => ctrl(ChordKey::Named(NamedKey::Right)),
            Action::ZoomIn => ctrl(ChordKey::Char('+')),
            Action::ZoomOut => ctrl(ChordKey::Char('-')),
            Action::ZoomReset => ctrl(ChordKey::Char('0')),
            Action::RenamePane => ctrl_shift('r'),
            Action::OpenSettings => ctrl(ChordKey::Char(',')),
            Action::OpenHostList => ctrl_shift('l'),
            Action::ToggleBroadcast => ctrl_shift('b'),
            Action::ToggleBroadcastInput => ctrl_shift('i'),
            // J was free; U is the desktop's Unicode entry, Q quits other terminals.
            Action::ToggleEditor => ctrl_shift('j'),
            Action::ConnectToHost => ctrl_shift('h'),
            Action::PrevPrompt => Chord::new(true, true, false, ChordKey::Named(NamedKey::Up)),
            Action::NextPrompt => Chord::new(true, true, false, ChordKey::Named(NamedKey::Down)),
            // Shift+Alt without Ctrl is used by no other default (Alt+arrows move the focus,
            // Ctrl+Shift+Alt+arrows move the pane).
            Action::PrevFailedPrompt => {
                Chord::new(false, true, true, ChordKey::Named(NamedKey::Up))
            }
            Action::NextFailedPrompt => {
                Chord::new(false, true, true, ChordKey::Named(NamedKey::Down))
            }
            Action::CommandPalette => ctrl_shift('p'),
            Action::MaximizePane => ctrl_shift('x'),
            Action::MovePaneLeft => ctrl_shift_alt(NamedKey::Left),
            Action::MovePaneRight => ctrl_shift_alt(NamedKey::Right),
            Action::MovePaneUp => ctrl_shift_alt(NamedKey::Up),
            Action::MovePaneDown => ctrl_shift_alt(NamedKey::Down),
            Action::FocusBars => ctrl_shift('n'),
            Action::OpenSnippets => ctrl_shift('s'),
            // F2 renames and Ctrl+F4 closes a tab in many programs; with Ctrl the plain keys
            // stay with the programs in the terminal.
            Action::RenameTab => ctrl(ChordKey::Named(NamedKey::F(2))),
            Action::CloseTab => ctrl(ChordKey::Named(NamedKey::F(4))),
            // The usual key for a context menu besides the Menu key; plain F10 stays with
            // the programs in the terminal (mc, htop quit with it).
            Action::ContextMenu => Chord::new(false, true, false, ChordKey::Named(NamedKey::F(10))),
            // The usual help key; in a full-screen program (mc, htop, vim) it stays with the
            // program (see `App::key_action`).
            Action::ShowShortcuts => {
                Chord::new(false, false, false, ChordKey::Named(NamedKey::F(1)))
            }
            // "T as in tab": Ctrl+Shift+T opens a new tab.
            Action::ReopenClosed => Chord::new(true, true, true, ChordKey::Char('t')),
            Action::ToggleBookmark => ctrl_shift('k'),
            Action::PrevBookmark => alt(NamedKey::PageUp),
            Action::NextBookmark => alt(NamedKey::PageDown),
            // "L as in log", like Ctrl+Shift+Alt+T (GNOME keeps Shift+Ctrl+Alt+R for itself).
            Action::ToggleEvidenceLog => Chord::new(true, true, true, ChordKey::Char('l')),
            // Free in every default; taken only while automatic rules are on (see
            // `App::shortcut_applies`), otherwise the key reaches the program.
            Action::PauseAutomatic => ctrl_shift('z'),
            // "C as in case", beside Ctrl+Shift+Alt+L of the evidence log.
            Action::OpenCase => Chord::new(true, true, true, ChordKey::Char('c')),
            // "B as in book", like Ctrl+Shift+Alt+L (GNOME keeps Shift+Ctrl+Alt+R for its
            // screen recording; Ctrl+Shift+B is the broadcast).
            Action::ToggleRunbooks => Chord::new(true, true, true, ChordKey::Char('b')),
            // "J as in jobs", like Ctrl+Shift+Alt+T and +L (Ctrl+Shift+J is the input editor).
            Action::JobOverview => Chord::new(true, true, true, ChordKey::Char('j')),
            // "P as in presentation", like Ctrl+Shift+Alt+L (Ctrl+Shift+P is the palette).
            Action::TogglePresentation => Chord::new(true, true, true, ChordKey::Char('p')),
            // "W as in workspace", free in every default (Ctrl+Shift+W closes the pane).
            Action::SwitchWorkspace => Chord::new(true, true, true, ChordKey::Char('w')),
            // "H as in hosts".
            Action::ToggleHostCockpit => Chord::new(true, true, true, ChordKey::Char('h')),
            // "F as in files", beside Ctrl+Shift+F of the search.
            Action::ToggleFiles => Chord::new(true, true, true, ChordKey::Char('f')),
            // "A as in AI": free in Patina, GNOME and KDE (Ctrl+Shift+A selects all).
            Action::ToggleAi => Chord::new(true, true, true, ChordKey::Char('a')),
            // "K as in key", beside Ctrl+Shift+K of the bookmarks; taken only at a password
            // prompt (see `App::shortcut_applies`), otherwise the key reaches the program.
            Action::InsertPassword => Chord::new(true, true, true, ChordKey::Char('k')),
            // "G as in gadget", free in Patina, GNOME and KDE (Ctrl+Shift+G searches all panes).
            Action::TogglePluginPanel => Chord::new(true, true, true, ChordKey::Char('g')),
            // "V as in paste", beside Ctrl+Shift+V: free in Patina, GNOME and KDE (Klipper's
            // popup is Ctrl+Alt+V or Meta+V, without Shift).
            Action::ClipboardHistory => Chord::new(true, true, true, ChordKey::Char('v')),
        }
    }

    /// What a word editing action types into the shell, in the Emacs/readline
    /// convention most shells understand: ESC DEL (delete the word to the left),
    /// ESC d (the word to the right), ESC b and ESC f (one word back and forward).
    /// `None` for all other actions.
    pub fn shell_bytes(self) -> Option<&'static [u8]> {
        match self {
            Action::DeleteWordLeft => Some(b"\x1b\x7f"),
            Action::DeleteWordRight => Some(b"\x1bd"),
            Action::WordLeft => Some(b"\x1bb"),
            Action::WordRight => Some(b"\x1bf"),
            _ => None,
        }
    }

    /// Does a held shortcut repeat the action (key auto-repeat)? Only for steps where
    /// repeating is the point: moving the focus, a tab or a pane, the word keys, zooming and
    /// jumping between prompts. Everything else acts once per press, so a held Ctrl+Shift+W
    /// closes one pane, not every pane and then the window.
    pub fn repeats(self) -> bool {
        matches!(
            self,
            Action::NextTab
                | Action::PrevTab
                | Action::MoveTabLeft
                | Action::MoveTabRight
                | Action::FocusLeft
                | Action::FocusRight
                | Action::FocusUp
                | Action::FocusDown
                | Action::DeleteWordLeft
                | Action::DeleteWordRight
                | Action::WordLeft
                | Action::WordRight
                | Action::ZoomIn
                | Action::ZoomOut
                | Action::PrevPrompt
                | Action::NextPrompt
                | Action::PrevFailedPrompt
                | Action::NextFailedPrompt
                | Action::MovePaneLeft
                | Action::MovePaneRight
                | Action::MovePaneUp
                | Action::MovePaneDown
                | Action::PrevBookmark
                | Action::NextBookmark
        )
    }
}

/// Keys that are not a single character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NamedKey {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Insert,
    Delete,
    Backspace,
    Space,
    Tab,
    Enter,
    Escape,
    /// Function key F1..F12.
    F(u8),
}

impl NamedKey {
    /// (config name, display name) for all keys except F-keys.
    const NAMES: [(NamedKey, &'static str, &'static str); 15] = [
        (NamedKey::Left, "left", "Left"),
        (NamedKey::Right, "right", "Right"),
        (NamedKey::Up, "up", "Up"),
        (NamedKey::Down, "down", "Down"),
        (NamedKey::PageUp, "pageup", "PageUp"),
        (NamedKey::PageDown, "pagedown", "PageDown"),
        (NamedKey::Home, "home", "Home"),
        (NamedKey::End, "end", "End"),
        (NamedKey::Insert, "insert", "Insert"),
        (NamedKey::Delete, "delete", "Delete"),
        (NamedKey::Backspace, "backspace", "Backspace"),
        (NamedKey::Space, "space", "Space"),
        (NamedKey::Tab, "tab", "Tab"),
        (NamedKey::Enter, "enter", "Enter"),
        (NamedKey::Escape, "escape", "Escape"),
    ];

    fn from_iced(named: Named) -> Option<NamedKey> {
        Some(match named {
            Named::ArrowLeft => NamedKey::Left,
            Named::ArrowRight => NamedKey::Right,
            Named::ArrowUp => NamedKey::Up,
            Named::ArrowDown => NamedKey::Down,
            Named::PageUp => NamedKey::PageUp,
            Named::PageDown => NamedKey::PageDown,
            Named::Home => NamedKey::Home,
            Named::End => NamedKey::End,
            Named::Insert => NamedKey::Insert,
            Named::Delete => NamedKey::Delete,
            Named::Backspace => NamedKey::Backspace,
            Named::Space => NamedKey::Space,
            Named::Tab => NamedKey::Tab,
            Named::Enter => NamedKey::Enter,
            Named::Escape => NamedKey::Escape,
            Named::F1 => NamedKey::F(1),
            Named::F2 => NamedKey::F(2),
            Named::F3 => NamedKey::F(3),
            Named::F4 => NamedKey::F(4),
            Named::F5 => NamedKey::F(5),
            Named::F6 => NamedKey::F(6),
            Named::F7 => NamedKey::F(7),
            Named::F8 => NamedKey::F(8),
            Named::F9 => NamedKey::F(9),
            Named::F10 => NamedKey::F(10),
            Named::F11 => NamedKey::F(11),
            Named::F12 => NamedKey::F(12),
            _ => return None,
        })
    }

    fn parse(name: &str) -> Option<NamedKey> {
        if let Some(number) = name.strip_prefix('f') {
            if let Ok(n @ 1..=12) = number.parse::<u8>() {
                return Some(NamedKey::F(n));
            }
        }
        Self::NAMES
            .iter()
            .find(|(_, config, _)| *config == name)
            .map(|(key, _, _)| *key)
    }

    fn config_name(self) -> String {
        match self {
            NamedKey::F(n) => format!("f{n}"),
            other => Self::NAMES
                .iter()
                .find(|(key, _, _)| *key == other)
                .map_or("", |(_, c, _)| c)
                .to_owned(),
        }
    }

    fn display_name(self) -> String {
        match self {
            NamedKey::F(n) => format!("F{n}"),
            other => Self::NAMES
                .iter()
                .find(|(key, _, _)| *key == other)
                .map_or("", |(_, _, d)| d)
                .to_owned(),
        }
    }
}

/// The key part of a chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChordKey {
    /// A character key, lowercase; `=` is stored as `+` and `_` as `-`.
    Char(char),
    Named(NamedKey),
}

/// Symbol keys with their config and display names.
const SYMBOLS: [(char, &str, &str); 11] = [
    (',', "comma", "Comma"),
    ('.', "period", "Period"),
    ('+', "plus", "Plus"),
    ('-', "minus", "Minus"),
    ('/', "slash", "Slash"),
    ('\\', "backslash", "Backslash"),
    (';', "semicolon", "Semicolon"),
    ('\'', "quote", "Quote"),
    ('[', "bracketleft", "BracketLeft"),
    (']', "bracketright", "BracketRight"),
    ('`', "backtick", "Backtick"),
];

/// Characters that can be the key of a chord: everything visible. (`+` is
/// written as `plus`, so it never clashes with the separator.)
fn is_char_key(c: char) -> bool {
    !c.is_whitespace() && !c.is_control()
}

/// Keys whose Shift state is ignored: everything that is not a letter.
fn is_letter(c: char) -> bool {
    c.is_alphabetic()
}

/// A key together with its modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: ChordKey,
}

/// Why a chord text could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    /// Only modifiers, no key.
    ModifierOnly,
    UnknownKey(String),
    DuplicateModifier(String),
}

/// In the UI language: the text ends up in a notice about the config file.
impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            ParseError::Empty => tr("empty shortcut").to_owned(),
            ParseError::ModifierOnly => tr("shortcut has no key").to_owned(),
            ParseError::UnknownKey(key) => fill(tr("unknown key \"{key}\""), &[("key", key)]),
            ParseError::DuplicateModifier(modifier) => fill(
                tr("modifier \"{modifier}\" given twice"),
                &[("modifier", modifier)],
            ),
        };
        f.write_str(&text)
    }
}

/// Why a chord can never be assigned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reserved {
    /// Escape, Enter, or Alt+C (search bar).
    FixedKey,
    /// No Ctrl or Alt: normal typing would be hijacked.
    NeedsModifier,
    /// Ctrl plus a letter, Space, 2..8 or `@ [ \ ] ^ / ?` without Shift/Alt: terminal control code.
    ControlCode,
}

/// Why `Keymap::set` refused a chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    Reserved(Reserved),
    /// Already used by this other action.
    Taken(Action),
    /// Already used by the shortcut of a plugin command.
    TakenByPlugin,
}

impl Conflict {
    /// Message in the current UI language.
    pub fn message(self) -> String {
        match self {
            Conflict::Reserved(Reserved::FixedKey) => {
                tr("This key is reserved and cannot be used.").to_owned()
            }
            Conflict::Reserved(Reserved::NeedsModifier) => {
                tr("Shortcuts need Ctrl or Alt.").to_owned()
            }
            Conflict::Reserved(Reserved::ControlCode) => {
                tr("This combination is a terminal control code and cannot be used.").to_owned()
            }
            Conflict::Taken(action) => {
                tr("Already used by \"{action}\".").replace("{action}", action.label())
            }
            Conflict::TakenByPlugin => tr("Already used by a plugin command.").to_owned(),
        }
    }
}

impl Chord {
    /// Builds a chord in normal form: `=`/`_` become `+`/`-`, letters are lowercase,
    /// and Shift is dropped for non-letter characters (see the module docs).
    pub fn new(ctrl: bool, shift: bool, alt: bool, key: ChordKey) -> Chord {
        let (key, shift) = match key {
            ChordKey::Char(c) => {
                let c = match c {
                    '=' => '+',
                    '_' => '-',
                    other => other.to_lowercase().next().unwrap_or(other),
                };
                (ChordKey::Char(c), shift && is_letter(c))
            }
            named => (named, shift),
        };
        Chord {
            ctrl,
            shift,
            alt,
            key,
        }
    }

    /// Parses `ctrl+shift+t` style text (case-insensitive).
    pub fn parse(text: &str) -> Result<Chord, ParseError> {
        let text = text.trim().to_lowercase();
        if text.is_empty() {
            return Err(ParseError::Empty);
        }
        // A trailing "++" (or a lone "+") is the plus key itself ("ctrl++").
        let (modifier_part, key_part) = if text == "+" {
            ("", "+")
        } else if let Some(rest) = text.strip_suffix("++") {
            (rest, "+")
        } else if text.ends_with('+') {
            return Err(ParseError::ModifierOnly);
        } else if let Some((modifiers, key)) = text.rsplit_once('+') {
            (modifiers, key)
        } else {
            ("", text.as_str())
        };
        let (mut ctrl, mut shift, mut alt) = (false, false, false);
        let parts = if modifier_part.is_empty() {
            Vec::new()
        } else {
            modifier_part.split('+').map(str::trim).collect()
        };
        for part in parts {
            let flag = match part {
                "ctrl" | "control" => &mut ctrl,
                "shift" => &mut shift,
                "alt" => &mut alt,
                other => return Err(ParseError::UnknownKey(other.to_owned())),
            };
            if *flag {
                return Err(ParseError::DuplicateModifier(part.to_owned()));
            }
            *flag = true;
        }
        let key_part = key_part.trim();
        if key_part.is_empty() {
            return Err(ParseError::ModifierOnly);
        }
        if matches!(key_part, "ctrl" | "control" | "shift" | "alt") {
            return Err(ParseError::ModifierOnly);
        }
        let key = if let Some(named) = NamedKey::parse(key_part) {
            ChordKey::Named(named)
        } else if let Some((symbol, _, _)) =
            SYMBOLS.iter().find(|(_, config, _)| *config == key_part)
        {
            ChordKey::Char(*symbol)
        } else if key_part == "equals" {
            ChordKey::Char('+')
        } else if key_part == "underscore" {
            ChordKey::Char('-')
        } else {
            // Any single character a layout can produce (Ctrl+# on German, Ctrl+$ on AZERTY).
            let mut chars = key_part.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if is_char_key(c) => ChordKey::Char(c),
                _ => return Err(ParseError::UnknownKey(key_part.to_owned())),
            }
        };
        Ok(Chord::new(ctrl, shift, alt, key))
    }

    /// Config form: `ctrl+shift+t`.
    pub fn to_config_string(self) -> String {
        self.format(false)
    }

    /// Localized display form (e.g. `Ctrl+Shift+T`).
    pub fn display_localized(&self) -> String {
        crate::i18n::tr_chord(&self.to_string())
    }

    fn format(&self, display: bool) -> String {
        let mut parts: Vec<String> = Vec::new();
        let names = if display {
            ["Ctrl", "Shift", "Alt"]
        } else {
            ["ctrl", "shift", "alt"]
        };
        for (set, name) in [
            (self.ctrl, names[0]),
            (self.shift, names[1]),
            (self.alt, names[2]),
        ] {
            if set {
                parts.push(name.to_owned());
            }
        }
        parts.push(match self.key {
            ChordKey::Named(named) if display => named.display_name(),
            ChordKey::Named(named) => named.config_name(),
            ChordKey::Char(c) => match SYMBOLS.iter().find(|(s, _, _)| *s == c) {
                Some((_, config, shown)) => (if display { *shown } else { *config }).to_owned(),
                None if display => c.to_uppercase().collect(),
                None => c.to_string(),
            },
        });
        parts.join("+")
    }

    /// The chord of a key event, or `None` for pure modifier keys and keys that
    /// cannot be part of a chord. Does not check reservations.
    pub fn from_event(key: &Key, modifiers: Modifiers) -> Option<Chord> {
        let key = match key {
            Key::Character(text) => {
                let mut chars = text.as_str().chars();
                match (chars.next(), chars.next()) {
                    (Some(' '), None) => ChordKey::Named(NamedKey::Space),
                    (Some(c), None) if is_char_key(c) => ChordKey::Char(c),
                    _ => return None,
                }
            }
            Key::Named(named) => ChordKey::Named(NamedKey::from_iced(*named)?),
            Key::Unidentified => return None,
        };
        Some(Chord::new(
            modifiers.control(),
            modifiers.shift(),
            modifiers.alt(),
            key,
        ))
    }

    /// Checks the reservation rules from the module docs.
    pub fn check_assignable(&self) -> Result<(), Reserved> {
        match self.key {
            ChordKey::Named(NamedKey::Escape | NamedKey::Enter) => return Err(Reserved::FixedKey),
            ChordKey::Char('c') if self.alt && !self.ctrl && !self.shift => {
                return Err(Reserved::FixedKey)
            }
            _ => {}
        }
        if !self.ctrl && !self.alt && !matches!(self.key, ChordKey::Named(NamedKey::F(_))) {
            return Err(Reserved::NeedsModifier);
        }
        // The keys `keys::encode` turns into a control code with Ctrl alone.
        let control_code = match self.key {
            ChordKey::Char(c) => {
                is_letter(c) || matches!(c, '2'..='8' | '@' | '[' | '\\' | ']' | '^' | '/' | '?')
            }
            ChordKey::Named(named) => named == NamedKey::Space,
        };
        if self.ctrl && !self.shift && !self.alt && control_code {
            return Err(Reserved::ControlCode);
        }
        Ok(())
    }
}

/// English display form: `Ctrl+Shift+T`, `Alt+Left`, `Ctrl+Comma`.
impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format(true))
    }
}

/// Built-in chords that were changed in a release: the action and its former chord
/// (see `Keymap::keep_moved_defaults`).
const MOVED_DEFAULTS: [(Action, &str); 1] = [
    // 0.6.1: maximising moved from Ctrl+Shift+Z to Ctrl+Shift+X.
    (Action::MaximizePane, "ctrl+shift+z"),
];

/// Actions that came with a release, with a default chord a config of an earlier release
/// may already give to another action (see `Keymap::release_added_defaults`).
const ADDED_DEFAULTS: [Action; 24] = [
    // 0.7.1: Shift+F10 opens the context menu.
    Action::ContextMenu,
    // 0.8.0: Ctrl+Shift+M opens a new window.
    Action::NewWindow,
    // 0.8.0: Ctrl+Shift+G searches all panes.
    Action::SearchAllPanes,
    // 0.10.0: Shift+Alt+Up/Down jump to failed commands.
    Action::PrevFailedPrompt,
    Action::NextFailedPrompt,
    // 0.10.0: F1 shows the shortcuts, Ctrl+Shift+Alt+T reopens, Ctrl+Shift+K and
    // Alt+PageUp/PageDown set and find bookmarks.
    Action::ShowShortcuts,
    Action::ReopenClosed,
    Action::ToggleBookmark,
    Action::PrevBookmark,
    Action::NextBookmark,
    // 0.11.0: Ctrl+Shift+Z pauses automatic rules (the old default of maximising before 0.6.1).
    Action::PauseAutomatic,
    // 0.13.0: Ctrl+Shift+J switches the input editor.
    Action::ToggleEditor,
    // 0.13.0: Ctrl+Shift+Alt+L starts or stops the evidence log.
    Action::ToggleEvidenceLog,
    // 2.0.0: Ctrl+Shift+Alt+C opens the case file.
    Action::OpenCase,
    // 2.0.0: Ctrl+Shift+Alt+B shows or hides the runbooks.
    Action::ToggleRunbooks,
    // 2.0.0: Ctrl+Shift+Alt+J opens the job overview.
    Action::JobOverview,
    // 2.0.0: Ctrl+Shift+Alt+P switches presentation mode.
    Action::TogglePresentation,
    // 2.0.0: Ctrl+Shift+Alt+W switches the workspace.
    Action::SwitchWorkspace,
    // 2.0.0: Ctrl+Shift+Alt+H shows or hides the host cockpit.
    Action::ToggleHostCockpit,
    // 2.0.0: Ctrl+Shift+Alt+F shows or hides the file browser.
    Action::ToggleFiles,
    // 2.0.0: Ctrl+Shift+Alt+A shows or hides the AI assistant.
    Action::ToggleAi,
    // 2.0.0: Ctrl+Shift+Alt+K inserts a saved password.
    Action::InsertPassword,
    // 2.0.0-alpha.4: Ctrl+Shift+Alt+G shows or hides a plugin sidebar.
    Action::TogglePluginPanel,
    // 2.1.0: Ctrl+Shift+Alt+V opens the clipboard history.
    Action::ClipboardHistory,
];

/// The `[keys]` ids of plugin commands start with this: `plugin.<plugin>.<command>`.
pub const PLUGIN_PREFIX: &str = "plugin.";

/// A plugin command with a default shortcut (plugin API 4), as the app hands it over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginCommand {
    /// `plugin.<plugin>.<command>` (see [`plugin_id`]).
    pub id: String,
    /// What the settings list shows ("<plugin>: <command>").
    pub label: String,
    pub default: Chord,
}

#[cfg(test)]
/// The `[keys]` id of command `command` of plugin `plugin`.
pub fn plugin_id(plugin: &str, command: &str) -> String {
    format!("{PLUGIN_PREFIX}{plugin}.{command}")
}

/// The current assignment of chords to actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap {
    /// Indexed like `Action::ALL`; `None`: the action has no chord.
    chords: [Option<Chord>; Action::ALL.len()],
    /// Indexed like `Action::ALL`; `true`: the user removed the action's shortcut (stored as an
    /// empty value in `[keys]`). An action can also be without a chord when a newer default is
    /// taken by the user's own shortcuts; that one is not stored.
    removed: [bool; Action::ALL.len()],
    /// The user's own shortcuts of plugin commands by id (`None`: removed). Kept for plugins
    /// that are not loaded now as well, so saving loses none of them.
    plugin_overrides: BTreeMap<String, Option<Chord>>,
    /// The plugin commands with a default shortcut, in the order of the plugins (the app sets
    /// them as plugins load and rights change). Patina's own actions always win a chord; of
    /// two commands with the same one the first keeps it.
    plugin_commands: Vec<PluginCommand>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap {
            chords: Action::ALL.map(|action| Some(action.default_chord())),
            removed: [false; Action::ALL.len()],
            plugin_overrides: BTreeMap::new(),
            plugin_commands: Vec::new(),
        }
    }
}

/// Where a plugin command's shortcut stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginShortcut {
    /// The chord that runs it (`None`: none, removed or taken).
    pub chord: Option<Chord>,
    /// The chord it wants is taken: by this action or plugin command (its label).
    pub taken_by: Option<String>,
}

/// The position of `action` in `Action::ALL` (the enum is declared in that order; a test checks it).
fn index(action: Action) -> usize {
    action as usize
}

impl Keymap {
    /// Builds a keymap from the config overrides. Problems never fail: the affected
    /// action keeps (or returns to) its default chord and a notice is returned.
    pub fn from_overrides(overrides: &BTreeMap<String, String>) -> (Keymap, Vec<String>) {
        let mut notices = Vec::new();
        let mut keymap = Keymap::default();
        for (id, text) in overrides
            .iter()
            .filter(|(id, _)| id.starts_with(PLUGIN_PREFIX))
        {
            if text.trim().is_empty() {
                keymap.plugin_overrides.insert(id.clone(), None);
                continue;
            }
            match Chord::parse(text) {
                Ok(chord) if chord.check_assignable().is_ok() => {
                    keymap.plugin_overrides.insert(id.clone(), Some(chord));
                }
                _ => notices.push(fill(
                    tr("Invalid shortcut for \"{id}\"; using the default."),
                    &[("id", id)],
                )),
            }
        }
        for id in overrides
            .keys()
            .filter(|id| Action::from_id(id).is_none() && !id.starts_with(PLUGIN_PREFIX))
        {
            notices.push(fill(
                tr("Unknown shortcut action \"{id}\" ignored."),
                &[("id", id)],
            ));
        }
        for action in Action::ALL {
            let Some(text) = overrides.get(action.id()) else {
                continue;
            };
            if text.trim().is_empty() {
                keymap.remove(action);
                continue;
            }
            match Chord::parse(text) {
                Err(err) => notices.push(fill(
                    tr("Invalid shortcut for \"{id}\" ({error}); using the default."),
                    &[("id", action.id()), ("error", &err.to_string())],
                )),
                Ok(chord) => match chord.check_assignable() {
                    // The user's text last: a "{id}" in it stays as it is.
                    Err(_) => notices.push(fill(
                        tr("Shortcut \"{shortcut}\" for \"{id}\" is reserved; using the default."),
                        &[("id", action.id()), ("shortcut", text)],
                    )),
                    Ok(()) => keymap.chords[index(action)] = Some(chord),
                },
            }
        }
        keymap.keep_moved_defaults(overrides);
        keymap.release_added_defaults(overrides);
        // Resolve duplicates: the later action in order falls back to its default.
        // Defaults are pairwise unique, so every duplicate involves a non-default
        // chord; each round resets one, hence this terminates.
        'repair: loop {
            for (i, first) in Action::ALL.iter().enumerate() {
                for second in &Action::ALL[i + 1..] {
                    if keymap.chord(*first).is_none()
                        || keymap.chord(*first) != keymap.chord(*second)
                    {
                        continue;
                    }
                    let victim = if keymap.is_default(*second) {
                        *first
                    } else {
                        *second
                    };
                    notices.push(fill(
                        tr("Shortcut \"{shortcut}\" is used twice; \"{id}\" uses its default again."),
                        &[
                            ("id", victim.id()),
                            ("shortcut", &keymap.shortcut_label(victim)),
                        ],
                    ));
                    keymap.reset(victim);
                    continue 'repair;
                }
            }
            break;
        }
        (keymap, notices)
    }

    /// The action's chord; `None` if it has none.
    pub fn chord(&self, action: Action) -> Option<Chord> {
        self.chords[index(action)]
    }

    /// An action whose built-in chord changed in a release keeps its old chord when the user's
    /// own shortcuts already give the new one to another action, so that override stays as it is
    /// (and nothing is "used twice"). Configs hold only overrides: an action without an entry had
    /// the old default and simply gets the new one; an entry of the user's own is never changed.
    fn keep_moved_defaults(&mut self, overrides: &BTreeMap<String, String>) {
        for (action, old) in MOVED_DEFAULTS {
            if overrides.contains_key(action.id()) {
                continue;
            }
            let new = action.default_chord();
            if let Ok(old) = Chord::parse(old) {
                // A newer action that only has the old chord as its default gives it up
                // (`release_added_defaults`): the user's moved action comes first.
                let taken = self.conflict(action, &old).is_some_and(|other| {
                    !ADDED_DEFAULTS.contains(&other) || overrides.contains_key(other.id())
                });
                if self.conflict(action, &new).is_some() && !taken {
                    self.chords[index(action)] = Some(old);
                }
            }
        }
    }

    /// An action new in a release has no chord when the user's own shortcuts already give its
    /// default to another action: that override stays as it is (nothing is "used twice", and
    /// saving keeps it). Without an entry of its own the action is not written to the config,
    /// so it gets its default as soon as the chord is free again.
    fn release_added_defaults(&mut self, overrides: &BTreeMap<String, String>) {
        for action in ADDED_DEFAULTS {
            if !overrides.contains_key(action.id())
                && self.conflict(action, &action.default_chord()).is_some()
            {
                self.chords[index(action)] = None;
            }
        }
    }

    pub fn is_default(&self, action: Action) -> bool {
        self.chord(action) == Some(action.default_chord())
    }

    /// Localized display text of the action's chord (menus, settings list); empty without one.
    pub fn shortcut_label(&self, action: Action) -> String {
        self.chord(action)
            .map(|chord| chord.display_localized())
            .unwrap_or_default()
    }

    /// The other action that already uses `chord`, if any.
    pub fn conflict(&self, action: Action, chord: &Chord) -> Option<Action> {
        Action::ALL
            .into_iter()
            .find(|other| *other != action && self.chord(*other) == Some(*chord))
    }

    /// Assigns a chord; refuses reserved chords and chords used by another action.
    pub fn set(&mut self, action: Action, chord: Chord) -> Result<(), Conflict> {
        chord.check_assignable().map_err(Conflict::Reserved)?;
        if let Some(other) = self.conflict(action, &chord) {
            return Err(Conflict::Taken(other));
        }
        self.chords[index(action)] = Some(chord);
        self.removed[index(action)] = false;
        Ok(())
    }

    /// Removes the action's shortcut (kept as an empty value in the config).
    pub fn remove(&mut self, action: Action) {
        self.chords[index(action)] = None;
        self.removed[index(action)] = true;
    }

    /// Back to the default chord of one action. If another action currently holds
    /// that chord, it is reset to its own default as well (so the keymap stays unique).
    /// The action takes its default before the holder is reset: with swapped or cyclic
    /// chords the holder's own reset then never finds this action again, and every call
    /// puts one more action on its (pairwise unique) default, so the recursion ends.
    pub fn reset(&mut self, action: Action) {
        let default = action.default_chord();
        let holder = self.conflict(action, &default);
        self.chords[index(action)] = Some(default);
        self.removed[index(action)] = false;
        if let Some(holder) = holder {
            self.reset(holder);
        }
    }

    pub fn reset_all(&mut self) {
        let commands = std::mem::take(&mut self.plugin_commands);
        *self = Keymap::default();
        self.plugin_commands = commands;
    }

    /// Sets the plugin commands with a default shortcut (see [`PluginCommand`]).
    pub fn set_plugin_commands(&mut self, commands: Vec<PluginCommand>) {
        self.plugin_commands = commands;
    }

    pub fn plugin_commands(&self) -> &[PluginCommand] {
        &self.plugin_commands
    }

    /// The chord plugin command `index` wants: the user's own, else its default.
    fn plugin_wanted(&self, index: usize) -> Option<Chord> {
        let command = self.plugin_commands.get(index)?;
        match self.plugin_overrides.get(&command.id) {
            Some(own) => *own,
            None => Some(command.default),
        }
    }

    /// Where the shortcuts of the plugin commands stand, in their order: an action or an
    /// earlier plugin command with the same chord takes it.
    pub fn plugin_shortcuts(&self) -> Vec<PluginShortcut> {
        let mut out: Vec<PluginShortcut> = Vec::with_capacity(self.plugin_commands.len());
        for index in 0..self.plugin_commands.len() {
            let Some(chord) = self.plugin_wanted(index) else {
                out.push(PluginShortcut {
                    chord: None,
                    taken_by: None,
                });
                continue;
            };
            let taken_by = Action::ALL
                .into_iter()
                .find(|action| self.chord(*action) == Some(chord))
                .map(|action| action.label().to_owned())
                .or_else(|| {
                    out.iter()
                        .position(|earlier| earlier.chord == Some(chord))
                        .map(|earlier| self.plugin_commands[earlier].label.clone())
                });
            out.push(PluginShortcut {
                chord: taken_by.is_none().then_some(chord),
                taken_by,
            });
        }
        out
    }

    /// Whether plugin command `index` has its default shortcut (no own one of the user).
    pub fn plugin_is_default(&self, index: usize) -> bool {
        self.plugin_commands
            .get(index)
            .is_none_or(|command| !self.plugin_overrides.contains_key(&command.id))
    }

    /// Gives plugin command `index` the chord; refuses reserved chords and chords an action
    /// or another plugin command has.
    pub fn set_plugin(&mut self, index: usize, chord: Chord) -> Result<(), Conflict> {
        chord.check_assignable().map_err(Conflict::Reserved)?;
        if let Some(action) = Action::ALL
            .into_iter()
            .find(|action| self.chord(*action) == Some(chord))
        {
            return Err(Conflict::Taken(action));
        }
        let Some(command) = self.plugin_commands.get(index) else {
            return Ok(());
        };
        if self
            .plugin_shortcuts()
            .iter()
            .enumerate()
            .any(|(other, shortcut)| other != index && shortcut.chord == Some(chord))
        {
            return Err(Conflict::TakenByPlugin);
        }
        let id = command.id.clone();
        if chord == command.default {
            self.plugin_overrides.remove(&id);
        } else {
            self.plugin_overrides.insert(id, Some(chord));
        }
        Ok(())
    }

    /// Takes the shortcut of plugin command `index` away (kept as an empty value).
    pub fn remove_plugin(&mut self, index: usize) {
        if let Some(command) = self.plugin_commands.get(index) {
            self.plugin_overrides.insert(command.id.clone(), None);
        }
    }

    /// Back to the default shortcut of plugin command `index`.
    pub fn reset_plugin(&mut self, index: usize) {
        if let Some(command) = self.plugin_commands.get(index) {
            self.plugin_overrides.remove(&command.id);
        }
    }

    /// The plugin command (its id) whose shortcut a key event is.
    pub fn plugin_for(&self, key: &Key, modifiers: Modifiers, text: Option<&str>) -> Option<&str> {
        let chord = self.event_chord(key, modifiers, text)?;
        let index = self
            .plugin_shortcuts()
            .iter()
            .position(|shortcut| shortcut.chord == Some(chord))?;
        Some(self.plugin_commands[index].id.as_str())
    }

    /// Only the non-default entries, as stored in the config: a removed shortcut is an empty
    /// value; an action without a chord for another reason has no entry.
    /// Whether `overrides()` would name anything, without building its strings.
    pub fn has_overrides(&self) -> bool {
        !self.plugin_overrides.is_empty()
            || Action::ALL.into_iter().any(|action| {
                !self.is_default(action)
                    && (self.removed[index(action)] || self.chord(action).is_some())
            })
    }

    pub fn overrides(&self) -> BTreeMap<String, String> {
        Action::ALL
            .into_iter()
            .filter(|action| !self.is_default(*action))
            .filter_map(|action| {
                if self.removed[index(action)] {
                    return Some((action.id().to_owned(), String::new()));
                }
                let chord = self.chord(action)?;
                Some((action.id().to_owned(), chord.to_config_string()))
            })
            .chain(self.plugin_overrides.iter().map(|(id, chord)| {
                let text = chord.map(Chord::to_config_string).unwrap_or_default();
                (id.clone(), text)
            }))
            .collect()
    }

    /// The action bound to a key event; `text` is the text the key produced.
    pub fn action_for(
        &self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Option<Action> {
        let chord = self.event_chord(key, modifiers, text)?;
        Action::ALL
            .into_iter()
            .find(|action| self.chord(*action) == Some(chord))
    }

    /// The chord of a key event, if it can be a shortcut.
    fn event_chord(&self, key: &Key, modifiers: Modifiers, text: Option<&str>) -> Option<Chord> {
        let chord = Chord::from_event(key, modifiers)?;
        // Shift is dropped for symbols, so Ctrl+Shift+- would match Ctrl+Minus. If
        // the shifted key gives a control code (Ctrl+_ = 0x1f, the readline undo;
        // Ctrl+{ = ESC; Ctrl+~ = 0x1e), the terminal gets it instead.
        let shifted_symbol = modifiers.control()
            && modifiers.shift()
            && matches!(chord.key, ChordKey::Char(_))
            && !chord.shift;
        if shifted_symbol && crate::keys::control_char(text).is_some() {
            return None;
        }
        Some(chord)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::Named;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap_or_else(|err| panic!("{text}: {err}"))
    }

    fn character(text: &str) -> Key {
        Key::Character(text.into())
    }

    fn pressed(keymap: &Keymap, key: Key, modifiers: Modifiers) -> Option<Action> {
        keymap.action_for(&key, modifiers, None)
    }

    const CS: Modifiers = Modifiers::CTRL.union(Modifiers::SHIFT);

    #[test]
    fn index_is_the_position_in_all() {
        for (position, action) in Action::ALL.into_iter().enumerate() {
            assert_eq!(index(action), position, "{action:?}");
        }
    }

    #[test]
    fn parse_and_format_round_trip() {
        for text in [
            "ctrl+shift+t",
            "ctrl+pageup",
            "alt+left",
            "ctrl+comma",
            "ctrl+plus",
            "ctrl+minus",
            "ctrl+0",
            "alt+f5",
            "ctrl+alt+x",
            "f12",
        ] {
            assert_eq!(chord(text).to_config_string(), text);
        }
        assert_eq!(chord("Ctrl+Shift+T").to_config_string(), "ctrl+shift+t");
        assert_eq!(
            chord(" CTRL + SHIFT + PageUp ").to_config_string(),
            "ctrl+shift+pageup"
        );
        assert_eq!(chord("control+x"), chord("ctrl+x"));
        // The plus key itself, literal and spelled out.
        assert_eq!(chord("ctrl++"), chord("ctrl+plus"));
        assert_eq!(chord("ctrl+equals"), chord("ctrl+plus"));
        assert_eq!(chord("ctrl+,"), chord("ctrl+comma"));
        // Every default survives a text round trip.
        for action in Action::ALL {
            let default = action.default_chord();
            assert_eq!(chord(&default.to_config_string()), default, "{action:?}");
        }
    }

    #[test]
    fn layout_symbols_are_accepted() {
        // Ctrl+# and Ctrl+< (German), Ctrl+$ ! ( : (AZERTY).
        for c in ["#", "<", "$", "!", "(", ":", "§", "\"", "~"] {
            let text = format!("ctrl+{c}");
            let parsed = chord(&text);
            assert_eq!(parsed.check_assignable(), Ok(()), "{text}");
            assert_eq!(chord(&parsed.to_config_string()), parsed, "{text}");
        }
        // Letters of any script: Ctrl+Shift+ü or Ctrl+Alt+ü.
        assert_eq!(chord("ctrl+alt+ü").to_config_string(), "ctrl+alt+ü");
        assert_eq!(chord("ctrl+shift+Ü"), chord("ctrl+shift+ü"));
        assert_eq!(chord("ctrl+#").to_config_string(), "ctrl+#");
        assert_eq!(chord("ctrl+shift+#"), chord("ctrl+#"));
        // Assigned in the settings, saved, and read back without a notice.
        let mut keymap = Keymap::default();
        let hash = Chord::from_event(&character("#"), Modifiers::CTRL).unwrap();
        keymap.set(Action::ZoomIn, hash).unwrap();
        let (restored, notices) = Keymap::from_overrides(&keymap.overrides());
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(restored, keymap);
    }

    #[test]
    fn every_event_chord_survives_format_and_parse() {
        let mut keys: Vec<Key> = (0x20u32..0x2000)
            .chain(0x3040..0x3100)
            .filter_map(char::from_u32)
            .map(|c| character(&c.to_string()))
            .collect();
        for named in [
            Named::ArrowLeft,
            Named::ArrowRight,
            Named::ArrowUp,
            Named::ArrowDown,
            Named::PageUp,
            Named::PageDown,
            Named::Home,
            Named::End,
            Named::Insert,
            Named::Delete,
            Named::Backspace,
            Named::Space,
            Named::Tab,
            Named::Enter,
            Named::Escape,
            Named::F1,
            Named::F7,
            Named::F12,
        ] {
            keys.push(Key::Named(named));
        }
        let mut checked = 0;
        for key in &keys {
            for bits in 0..8u8 {
                let mut modifiers = Modifiers::empty();
                if bits & 1 != 0 {
                    modifiers |= Modifiers::CTRL;
                }
                if bits & 2 != 0 {
                    modifiers |= Modifiers::SHIFT;
                }
                if bits & 4 != 0 {
                    modifiers |= Modifiers::ALT;
                }
                let Some(event_chord) = Chord::from_event(key, modifiers) else {
                    continue;
                };
                let text = event_chord.to_config_string();
                assert_eq!(
                    Chord::parse(&text),
                    Ok(event_chord),
                    "{key:?} {modifiers:?} -> {text:?}"
                );
                checked += 1;
            }
        }
        assert!(checked > 8 * 1000, "{checked}");
    }

    #[test]
    fn shifted_symbols_with_a_control_code_go_to_the_terminal() {
        let keymap = Keymap::default();
        let minus = character("-");
        // Ctrl+Shift+- produces Ctrl+_ (0x1f): readline undo, not zoom out.
        assert_eq!(keymap.action_for(&minus, CS, Some("\u{1f}")), None);
        assert_eq!(
            keymap.action_for(&minus, CS, Some("_")),
            Some(Action::ZoomOut)
        );
        assert_eq!(
            keymap.action_for(&minus, Modifiers::CTRL, Some("-")),
            Some(Action::ZoomOut)
        );
        // Ctrl+Shift+= (US) gives "+", no control code: still zoom in.
        assert_eq!(
            keymap.action_for(&character("="), CS, Some("+")),
            Some(Action::ZoomIn)
        );
        // Letters keep their shortcuts even though Ctrl+Shift+C produces ETX.
        assert_eq!(
            keymap.action_for(&character("c"), CS, Some("\u{3}")),
            Some(Action::Copy)
        );
    }

    #[test]
    fn ctrl_shift_letters_match_as_wayland_delivers_them() {
        // winit 0.30 (xkb) with Ctrl+Shift+F held: `key` is the unshifted base
        // key "f", `modified_key` "F", and the text with all modifiers is the
        // control character Ctrl+F (0x06). The control-code rule for shifted
        // symbols must never swallow letters.
        let keymap = Keymap::default();
        for action in Action::ALL {
            let chord = action.default_chord();
            let ChordKey::Char(letter) = chord.key else {
                continue;
            };
            if !(chord.ctrl && chord.shift && !chord.alt && letter.is_ascii_lowercase()) {
                continue;
            }
            let control = ((letter as u8 - b'a' + 1) as char).to_string();
            for key in [letter.to_string(), letter.to_ascii_uppercase().to_string()] {
                for text in [Some(control.as_str()), Some(key.as_str()), None] {
                    assert_eq!(
                        keymap.action_for(&character(&key), CS, text),
                        Some(action),
                        "{key:?} {text:?}"
                    );
                }
            }
        }
        assert_eq!(
            keymap.action_for(&character("f"), CS, Some("\u{6}")),
            Some(Action::Search)
        );
    }

    #[test]
    fn word_editing_shortcuts() {
        let keymap = Keymap::default();
        let key = |named, modifiers| pressed(&keymap, Key::Named(named), modifiers);
        assert_eq!(
            key(Named::Backspace, Modifiers::CTRL),
            Some(Action::DeleteWordLeft)
        );
        assert_eq!(
            key(Named::Delete, Modifiers::CTRL),
            Some(Action::DeleteWordRight)
        );
        assert_eq!(
            key(Named::ArrowLeft, Modifiers::CTRL),
            Some(Action::WordLeft)
        );
        assert_eq!(
            key(Named::ArrowRight, Modifiers::CTRL),
            Some(Action::WordRight)
        );
        // Other modifiers keep their own meaning (Alt+Left moves the focus).
        for named in [
            Named::Backspace,
            Named::Delete,
            Named::ArrowLeft,
            Named::ArrowRight,
        ] {
            assert_eq!(key(named, Modifiers::empty()), None, "{named:?}");
            assert_eq!(key(named, CS), None, "{named:?}");
            assert_eq!(
                key(named, Modifiers::CTRL | Modifiers::ALT),
                None,
                "{named:?}"
            );
        }
        assert_eq!(
            key(Named::ArrowLeft, Modifiers::ALT),
            Some(Action::FocusLeft)
        );
        // The readline sequences.
        assert_eq!(Action::DeleteWordLeft.shell_bytes(), Some(&b"\x1b\x7f"[..]));
        assert_eq!(Action::DeleteWordRight.shell_bytes(), Some(&b"\x1bd"[..]));
        assert_eq!(Action::WordLeft.shell_bytes(), Some(&b"\x1bb"[..]));
        assert_eq!(Action::WordRight.shell_bytes(), Some(&b"\x1bf"[..]));
        assert_eq!(Action::Copy.shell_bytes(), None);
        // Config names and display form.
        assert_eq!(
            Action::DeleteWordLeft.default_chord().to_config_string(),
            "ctrl+backspace"
        );
        assert_eq!(
            Action::DeleteWordRight.default_chord().to_string(),
            "Ctrl+Delete"
        );
        assert_eq!(
            Action::WordLeft.default_chord().to_config_string(),
            "ctrl+left"
        );
        assert_eq!(Action::from_id("word_right"), Some(Action::WordRight));
        // Changeable like every other shortcut; the old chord is free afterwards.
        let mut keymap = Keymap::default();
        keymap.set(Action::WordLeft, chord("alt+b")).unwrap();
        assert_eq!(
            pressed(&keymap, character("b"), Modifiers::ALT),
            Some(Action::WordLeft)
        );
        assert_eq!(
            pressed(&keymap, Key::Named(Named::ArrowLeft), Modifiers::CTRL),
            None
        );
        let (restored, notices) = Keymap::from_overrides(&keymap.overrides());
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(restored, keymap);
    }

    #[test]
    fn display_form_is_english() {
        assert_eq!(chord("ctrl+shift+t").to_string(), "Ctrl+Shift+T");
        assert_eq!(chord("alt+left").to_string(), "Alt+Left");
        assert_eq!(chord("ctrl+comma").to_string(), "Ctrl+Comma");
        assert_eq!(chord("ctrl+pagedown").to_string(), "Ctrl+PageDown");
        assert_eq!(chord("ctrl+f5").to_string(), "Ctrl+F5");
    }

    #[test]
    fn parse_rejects_garbage() {
        assert_eq!(Chord::parse(""), Err(ParseError::Empty));
        assert_eq!(Chord::parse("   "), Err(ParseError::Empty));
        assert_eq!(Chord::parse("ctrl"), Err(ParseError::ModifierOnly));
        assert_eq!(Chord::parse("ctrl+shift"), Err(ParseError::ModifierOnly));
        for bad in [
            "ctrl+",
            "ctrl+shift+",
            "ctrl++x",
            "ctrl+ctrl+x",
            "ctrl+banana",
            "ctrl+f13",
            "ctrl+ab",
            "foo+x",
            "ctrl+shift+alt",
        ] {
            assert!(Chord::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn shift_is_dropped_for_symbols_and_digits_only() {
        assert_eq!(chord("ctrl+shift+plus"), chord("ctrl+plus"));
        assert_eq!(chord("ctrl+shift+0"), chord("ctrl+0"));
        assert!(chord("ctrl+shift+t").shift);
        assert!(chord("ctrl+shift+pageup").shift);
    }

    #[test]
    fn old_shortcuts_still_match() {
        let keymap = Keymap::default();
        for (letter, action) in [
            ("c", Action::Copy),
            ("v", Action::Paste),
            ("a", Action::SelectAll),
            ("o", Action::SplitBelow),
            ("e", Action::SplitBeside),
            ("w", Action::ClosePane),
            ("f", Action::Search),
            ("t", Action::NewTab),
            ("r", Action::RenamePane),
            ("b", Action::ToggleBroadcast),
            ("i", Action::ToggleBroadcastInput),
            ("j", Action::ToggleEditor),
            ("l", Action::OpenHostList),
            ("h", Action::ConnectToHost),
        ] {
            // Upper and lower case both arrive depending on the layout.
            assert_eq!(
                pressed(&keymap, character(letter), CS),
                Some(action),
                "{letter}"
            );
            assert_eq!(
                pressed(&keymap, character(&letter.to_uppercase()), CS),
                Some(action),
                "{letter}"
            );
            // Without Shift or with Alt added it is plain terminal input.
            assert_eq!(
                pressed(&keymap, character(letter), Modifiers::CTRL),
                None,
                "{letter}"
            );
            // Ctrl+Shift+Alt+T reopens a closed tab or pane (0.10.0), Ctrl+Shift+Alt+L starts
            // or stops the evidence log (0.13.0); 2.0.0: Ctrl+Shift+Alt+C opens the case file,
            // Ctrl+Shift+Alt+B shows the runbooks, Ctrl+Shift+Alt+J opens the job overview,
            // Ctrl+Shift+Alt+W switches the workspace, Ctrl+Shift+Alt+H shows the host cockpit,
            // Ctrl+Shift+Alt+F shows the file browser, Ctrl+Shift+Alt+A the AI assistant;
            // 2.1.0: Ctrl+Shift+Alt+V opens the clipboard history.
            let with_alt = match letter {
                "t" => Some(Action::ReopenClosed),
                "l" => Some(Action::ToggleEvidenceLog),
                "c" => Some(Action::OpenCase),
                "b" => Some(Action::ToggleRunbooks),
                "j" => Some(Action::JobOverview),
                "w" => Some(Action::SwitchWorkspace),
                "h" => Some(Action::ToggleHostCockpit),
                "f" => Some(Action::ToggleFiles),
                "a" => Some(Action::ToggleAi),
                "v" => Some(Action::ClipboardHistory),
                _ => None,
            };
            assert_eq!(
                pressed(&keymap, character(letter), CS | Modifiers::ALT),
                with_alt,
                "{letter}"
            );
            assert_eq!(
                pressed(&keymap, character(letter), Modifiers::empty()),
                None,
                "{letter}"
            );
        }
    }

    #[test]
    fn tab_shortcuts() {
        let keymap = Keymap::default();
        let page = |named, modifiers| pressed(&keymap, Key::Named(named), modifiers);
        assert_eq!(page(Named::PageUp, Modifiers::CTRL), Some(Action::PrevTab));
        assert_eq!(
            page(Named::PageDown, Modifiers::CTRL),
            Some(Action::NextTab)
        );
        assert_eq!(page(Named::PageUp, CS), Some(Action::MoveTabLeft));
        assert_eq!(page(Named::PageDown, CS), Some(Action::MoveTabRight));
        assert_eq!(page(Named::PageUp, Modifiers::empty()), None);
        assert_eq!(page(Named::PageUp, Modifiers::CTRL | Modifiers::ALT), None);
        assert_eq!(page(Named::PageUp, Modifiers::SHIFT), None);
    }

    #[test]
    fn focus_shortcuts_need_exactly_alt() {
        let keymap = Keymap::default();
        let arrow = |named, modifiers| pressed(&keymap, Key::Named(named), modifiers);
        assert_eq!(
            arrow(Named::ArrowLeft, Modifiers::ALT),
            Some(Action::FocusLeft)
        );
        assert_eq!(
            arrow(Named::ArrowRight, Modifiers::ALT),
            Some(Action::FocusRight)
        );
        assert_eq!(arrow(Named::ArrowUp, Modifiers::ALT), Some(Action::FocusUp));
        assert_eq!(
            arrow(Named::ArrowDown, Modifiers::ALT),
            Some(Action::FocusDown)
        );
        assert_eq!(arrow(Named::ArrowLeft, Modifiers::empty()), None);
        assert_eq!(
            arrow(Named::ArrowLeft, Modifiers::ALT | Modifiers::CTRL),
            None
        );
        assert_eq!(
            arrow(Named::ArrowLeft, Modifiers::ALT | Modifiers::SHIFT),
            None
        );
        // Alt plus a character is never a focus move.
        assert_eq!(pressed(&keymap, character("x"), Modifiers::ALT), None);
    }

    #[test]
    fn zoom_matches_layout_variants() {
        let keymap = Keymap::default();
        let ctrl = |text: &str, shift: bool| {
            pressed(
                &keymap,
                character(text),
                if shift { CS } else { Modifiers::CTRL },
            )
        };
        // "+" own key (German layout, numpad), "=" and Shift+"=" (other layouts).
        for (text, shift) in [("+", false), ("+", true), ("=", false), ("=", true)] {
            assert_eq!(ctrl(text, shift), Some(Action::ZoomIn), "{text} {shift}");
        }
        for (text, shift) in [("-", false), ("-", true), ("_", false), ("_", true)] {
            assert_eq!(ctrl(text, shift), Some(Action::ZoomOut), "{text} {shift}");
        }
        assert_eq!(ctrl("0", false), Some(Action::ZoomReset));
        assert_eq!(ctrl("0", true), Some(Action::ZoomReset));
        assert_eq!(pressed(&keymap, character("+"), Modifiers::empty()), None);
        assert_eq!(
            pressed(&keymap, character("+"), Modifiers::CTRL | Modifiers::ALT),
            None
        );
        assert_eq!(
            pressed(&keymap, character(","), Modifiers::CTRL),
            Some(Action::OpenSettings)
        );
    }

    #[test]
    fn unidentified_and_modifier_keys_match_nothing() {
        let keymap = Keymap::default();
        assert_eq!(pressed(&keymap, Key::Unidentified, Modifiers::CTRL), None);
        assert_eq!(pressed(&keymap, Key::Named(Named::Shift), CS), None);
        assert_eq!(
            pressed(&keymap, Key::Named(Named::Control), Modifiers::CTRL),
            None
        );
        assert_eq!(pressed(&keymap, character("ab"), CS), None);
    }

    #[test]
    fn defaults_are_unique_and_assignable() {
        let keymap = Keymap::default();
        for (i, a) in Action::ALL.iter().enumerate() {
            assert_eq!(a.default_chord().check_assignable(), Ok(()), "{a:?}");
            assert_eq!(Action::from_id(a.id()), Some(*a));
            for b in &Action::ALL[i + 1..] {
                assert_ne!(a.id(), b.id());
                assert_ne!(a.default_chord(), b.default_chord(), "{a:?} vs {b:?}");
            }
            assert!(keymap.is_default(*a));
        }
        assert!(keymap.overrides().is_empty());
    }

    #[test]
    fn reserved_chords_are_refused() {
        let mut keymap = Keymap::default();
        let reserved = |text: &str| chord(text).check_assignable();
        assert_eq!(reserved("escape"), Err(Reserved::FixedKey));
        assert_eq!(reserved("ctrl+escape"), Err(Reserved::FixedKey));
        assert_eq!(reserved("enter"), Err(Reserved::FixedKey));
        assert_eq!(reserved("ctrl+shift+enter"), Err(Reserved::FixedKey));
        assert_eq!(reserved("alt+c"), Err(Reserved::FixedKey));
        assert_eq!(reserved("tab"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("shift+tab"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("x"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("shift+x"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("left"), Err(Reserved::NeedsModifier));
        assert_eq!(reserved("ctrl+c"), Err(Reserved::ControlCode));
        assert_eq!(reserved("ctrl+bracketleft"), Err(Reserved::ControlCode));
        // Everything else that `keys::encode` turns into a control code with Ctrl alone.
        for text in [
            "ctrl+space",
            "ctrl+2",
            "ctrl+5",
            "ctrl+8",
            "ctrl+slash",
            "ctrl+@",
            "ctrl+^",
            "ctrl+?",
            "ctrl+backslash",
        ] {
            assert_eq!(reserved(text), Err(Reserved::ControlCode), "{text}");
        }
        for text in [
            "ctrl+shift+space",
            "ctrl+alt+space",
            "ctrl+alt+2",
            "ctrl+1",
            "ctrl+9",
            "ctrl+0",
            "ctrl+#",
            "ctrl+<",
        ] {
            assert_eq!(reserved(text), Ok(()), "{text}");
        }
        assert_eq!(reserved("f5"), Ok(()));
        assert_eq!(reserved("ctrl+tab"), Ok(()));
        assert_eq!(reserved("alt+x"), Ok(()));
        assert_eq!(reserved("ctrl+shift+x"), Ok(()));
        assert_eq!(reserved("ctrl+period"), Ok(()));
        // Ctrl with Backspace, Delete or an arrow is no control code.
        for text in ["ctrl+backspace", "ctrl+delete", "ctrl+left", "ctrl+right"] {
            assert_eq!(reserved(text), Ok(()), "{text}");
        }
        assert_eq!(
            keymap.set(Action::Copy, chord("escape")),
            Err(Conflict::Reserved(Reserved::FixedKey))
        );
        assert_eq!(
            keymap.set(Action::Copy, chord("x")),
            Err(Conflict::Reserved(Reserved::NeedsModifier))
        );
        assert!(keymap.is_default(Action::Copy));
        assert!(!Conflict::Reserved(Reserved::FixedKey).message().is_empty());
    }

    fn plugin_commands() -> Vec<PluginCommand> {
        ["refresh", "show", "other"]
            .into_iter()
            .zip(["ctrl+alt+j", "ctrl+shift+t", "ctrl+alt+j"])
            .map(|(command, default)| PluginCommand {
                id: plugin_id("alarms", command),
                label: format!("Alarms: {command}"),
                default: chord(default),
            })
            .collect()
    }

    #[test]
    fn plugin_commands_get_their_shortcuts_unless_taken_and_the_user_can_change_them() {
        let mut keymap = Keymap::default();
        keymap.set_plugin_commands(plugin_commands());
        let shortcuts = keymap.plugin_shortcuts();
        assert_eq!(shortcuts[0].chord, Some(chord("ctrl+alt+j")));
        // Patina's own action keeps its chord, and the first plugin command keeps its one.
        assert_eq!(shortcuts[1].chord, None);
        assert_eq!(
            shortcuts[1].taken_by.as_deref(),
            Some(Action::NewTab.label())
        );
        assert_eq!(shortcuts[2].taken_by.as_deref(), Some("Alarms: refresh"));
        let key = Key::Character("j".into());
        let mods = Modifiers::CTRL | Modifiers::ALT;
        assert_eq!(
            keymap.plugin_for(&key, mods, None),
            Some("plugin.alarms.refresh")
        );
        assert_eq!(keymap.action_for(&key, mods, None), None);
        // The user's own chord: taken ones are refused, a free one is kept and saved.
        assert_eq!(
            keymap.set_plugin(2, chord("ctrl+shift+t")),
            Err(Conflict::Taken(Action::NewTab))
        );
        assert_eq!(
            keymap.set_plugin(2, chord("ctrl+alt+j")),
            Err(Conflict::TakenByPlugin)
        );
        assert!(keymap.set_plugin(2, chord("ctrl+c")).is_err(), "reserved");
        keymap.set_plugin(2, chord("ctrl+alt+k")).unwrap();
        keymap.remove_plugin(0);
        assert!(!keymap.plugin_is_default(0) && !keymap.plugin_is_default(2));
        assert!(keymap.has_overrides());
        let saved = keymap.overrides();
        assert_eq!(
            saved.get("plugin.alarms.other").map(String::as_str),
            Some("ctrl+alt+k")
        );
        assert_eq!(
            saved.get("plugin.alarms.refresh").map(String::as_str),
            Some("")
        );
        // Read back: no notice, the same shortcuts, also for a plugin not loaded now.
        let mut with_gone = saved.clone();
        with_gone.insert("plugin.gone.x".into(), "ctrl+alt+g".into());
        let (mut back, notices) = Keymap::from_overrides(&with_gone);
        assert!(notices.is_empty(), "{notices:?}");
        back.set_plugin_commands(plugin_commands());
        assert_eq!(back.plugin_shortcuts()[2].chord, Some(chord("ctrl+alt+k")));
        assert_eq!(back.plugin_shortcuts()[0].chord, None);
        assert!(back.overrides().contains_key("plugin.gone.x"));
        // A broken one says so and uses the default.
        let broken = [("plugin.alarms.refresh".to_owned(), "ctrl+q+z".to_owned())].into();
        assert_eq!(Keymap::from_overrides(&broken).1.len(), 1);
        // Reset: one, then all (the commands stay known).
        back.reset_plugin(2);
        assert_eq!(
            back.plugin_shortcuts()[2].chord,
            Some(chord("ctrl+alt+j")),
            "free while the first command has none"
        );
        back.reset_all();
        assert!(!back.has_overrides());
        assert_eq!(back.plugin_commands().len(), 3);
    }

    #[test]
    fn conflicts_are_detected() {
        let mut keymap = Keymap::default();
        let paste = Action::Paste.default_chord();
        assert_eq!(keymap.conflict(Action::Copy, &paste), Some(Action::Paste));
        assert_eq!(
            keymap.conflict(Action::Paste, &paste),
            None,
            "an action never conflicts with itself"
        );
        assert_eq!(
            keymap.set(Action::Copy, paste),
            Err(Conflict::Taken(Action::Paste))
        );
        assert!(keymap.is_default(Action::Copy));
        assert!(Conflict::Taken(Action::Paste).message().contains("Paste"));

        let free = chord("ctrl+shift+y");
        assert_eq!(keymap.set(Action::Copy, free), Ok(()));
        assert_eq!(keymap.chord(Action::Copy), Some(free));
        assert_eq!(pressed(&keymap, character("y"), CS), Some(Action::Copy));
        assert_eq!(
            pressed(&keymap, character("c"), CS),
            None,
            "the old chord is free now"
        );
        // Setting the same chord again is fine.
        assert_eq!(keymap.set(Action::Copy, free), Ok(()));
        // The freed default can go to another action.
        assert_eq!(
            keymap.set(Action::Search, Action::Copy.default_chord()),
            Ok(())
        );
    }

    #[test]
    fn reset_and_overrides() {
        let mut keymap = Keymap::default();
        keymap.set(Action::Copy, chord("ctrl+shift+y")).unwrap();
        keymap.set(Action::Search, chord("alt+f")).unwrap();
        assert_eq!(
            keymap.overrides(),
            BTreeMap::from([
                ("copy".to_owned(), "ctrl+shift+y".to_owned()),
                ("search".to_owned(), "alt+f".to_owned()),
            ])
        );
        assert!(keymap.has_overrides());
        keymap.reset(Action::Copy);
        assert!(keymap.is_default(Action::Copy));
        assert_eq!(keymap.overrides().len(), 1);
        keymap.reset_all();
        assert_eq!(keymap, Keymap::default());
        assert!(!keymap.has_overrides());

        // Resetting an action whose default chord is held by another one resets that one too.
        keymap.set(Action::Copy, chord("ctrl+shift+y")).unwrap();
        keymap
            .set(Action::Paste, Action::Copy.default_chord())
            .unwrap();
        keymap.reset(Action::Copy);
        assert!(keymap.is_default(Action::Copy) && keymap.is_default(Action::Paste));
    }

    #[test]
    fn overrides_round_trip() {
        let mut keymap = Keymap::default();
        keymap.set(Action::NewTab, chord("ctrl+alt+n")).unwrap();
        keymap.set(Action::ZoomIn, chord("ctrl+period")).unwrap();
        keymap
            .set(Action::FocusLeft, chord("ctrl+alt+left"))
            .unwrap();
        let (restored, notices) = Keymap::from_overrides(&keymap.overrides());
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(restored, keymap);
    }

    #[test]
    fn a_removed_shortcut_is_an_empty_value_and_frees_its_keys() {
        let mut keymap = Keymap::default();
        let menu_key = Action::ContextMenu.default_chord();
        keymap.remove(Action::ContextMenu);
        assert!(keymap.has_overrides());
        assert_eq!(keymap.chord(Action::ContextMenu), None);
        assert!(!keymap.is_default(Action::ContextMenu));
        assert_eq!(keymap.shortcut_label(Action::ContextMenu), "");
        assert_eq!(
            keymap.overrides(),
            BTreeMap::from([("context_menu".to_owned(), String::new())])
        );
        // The keys reach no action any more (Shift+F10 goes to the program, e.g. mc).
        assert_eq!(menu_key, chord("shift+f10"));
        assert_eq!(
            pressed(&Keymap::default(), Key::Named(Named::F10), Modifiers::SHIFT),
            Some(Action::ContextMenu)
        );
        assert_eq!(
            pressed(&keymap, Key::Named(Named::F10), Modifiers::SHIFT),
            None
        );
        // Read back from the config: still removed, no notice; a blank value counts as empty.
        for stored in ["", "  "] {
            let (restored, notices) = Keymap::from_overrides(&BTreeMap::from([(
                "context_menu".to_owned(),
                stored.to_owned(),
            )]));
            assert!(notices.is_empty(), "{notices:?}");
            assert_eq!(restored, keymap);
        }
        // The freed chord can go to another action; setting or resetting brings a chord back.
        keymap.set(Action::Copy, menu_key).unwrap();
        assert_eq!(keymap.chord(Action::Copy), Some(menu_key));
        keymap
            .set(Action::ContextMenu, chord("ctrl+alt+m"))
            .unwrap();
        assert_eq!(
            keymap.overrides().get("context_menu").map(String::as_str),
            Some("ctrl+alt+m")
        );
        keymap.remove(Action::ContextMenu);
        keymap.reset(Action::ContextMenu);
        assert!(keymap.is_default(Action::ContextMenu) && keymap.is_default(Action::Copy));
        assert!(keymap.overrides().is_empty());
    }

    #[test]
    fn a_new_default_taken_by_own_shortcuts_is_not_stored_as_removed() {
        // An added action whose default the user's shortcuts already use has no chord, but
        // it is not written to the config (it gets its default once the chord is free).
        let added = ADDED_DEFAULTS[0];
        let taken = added.default_chord().to_config_string();
        let other = Action::ALL
            .into_iter()
            .find(|a| *a != added && !ADDED_DEFAULTS.contains(a))
            .expect("an older action");
        let own = BTreeMap::from([(other.id().to_owned(), taken)]);
        let (keymap, notices) = Keymap::from_overrides(&own);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(keymap.chord(added), None);
        assert_eq!(keymap.overrides(), own);
    }

    #[test]
    fn the_evidence_log_chord_is_new_and_yields_to_own_shortcuts() {
        let keymap = Keymap::default();
        assert_eq!(
            keymap.chord(Action::ToggleEvidenceLog),
            Some(chord("ctrl+shift+alt+l"))
        );
        assert_eq!(
            pressed(&keymap, character("L"), CS | Modifiers::ALT),
            Some(Action::ToggleEvidenceLog)
        );
        assert!(Action::ToggleEvidenceLog
            .default_chord()
            .check_assignable()
            .is_ok());
        // A config that already gave the chord to something else keeps it.
        let own = BTreeMap::from([("new_tab".to_owned(), "ctrl+shift+alt+l".to_owned())]);
        let (keymap, notices) = Keymap::from_overrides(&own);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(keymap.chord(Action::ToggleEvidenceLog), None);
        assert_eq!(
            keymap.chord(Action::NewTab),
            Some(chord("ctrl+shift+alt+l"))
        );
        assert_eq!(Action::ToggleEvidenceLog.id(), "toggle_evidence_log");
    }

    #[test]
    fn maximise_moved_to_ctrl_shift_x_without_touching_own_shortcuts() {
        // A config written by an earlier release has no entry for the old default: the new one applies.
        let (keymap, notices) = Keymap::from_overrides(&BTreeMap::new());
        assert!(notices.is_empty());
        assert_eq!(
            keymap.chord(Action::MaximizePane),
            Some(chord("ctrl+shift+x"))
        );
        assert_eq!(
            pressed(&keymap, character("x"), CS),
            Some(Action::MaximizePane)
        );
        assert_eq!(
            pressed(&keymap, character("z"), CS),
            Some(Action::PauseAutomatic)
        );
        let (keymap, notices) = Keymap::from_overrides(&BTreeMap::from([(
            "new_tab".to_owned(),
            "ctrl+alt+t".to_owned(),
        )]));
        assert!(notices.is_empty());
        assert_eq!(
            keymap.chord(Action::MaximizePane),
            Some(chord("ctrl+shift+x"))
        );
        // A shortcut of the user's own for this action stays, whatever it is (even the old default).
        for own in ["ctrl+alt+m", "ctrl+shift+z"] {
            let (keymap, notices) = Keymap::from_overrides(&BTreeMap::from([(
                "maximize_pane".to_owned(),
                own.to_owned(),
            )]));
            assert!(notices.is_empty(), "{notices:?}");
            assert_eq!(keymap.chord(Action::MaximizePane), Some(chord(own)));
        }
        // The user gave Ctrl+Shift+X to another action: that stays, and maximising keeps
        // Ctrl+Shift+Z; saving writes that down as an override.
        let overrides = BTreeMap::from([("split_below".to_owned(), "ctrl+shift+x".to_owned())]);
        let (keymap, notices) = Keymap::from_overrides(&overrides);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(
            keymap.chord(Action::SplitBelow),
            Some(chord("ctrl+shift+x"))
        );
        assert_eq!(
            keymap.chord(Action::MaximizePane),
            Some(chord("ctrl+shift+z"))
        );
        // Pausing automatic rules (new in 0.11.0) gives Ctrl+Shift+Z up and is not written down.
        assert_eq!(keymap.chord(Action::PauseAutomatic), None);
        let saved = keymap.overrides();
        assert_eq!(
            saved.get("maximize_pane").map(String::as_str),
            Some("ctrl+shift+z")
        );
        assert!(!saved.contains_key("pause_automatic"));
        let (again, notices) = Keymap::from_overrides(&saved);
        assert!(notices.is_empty());
        assert_eq!(again, keymap);
        // Resetting it in the editor gives it Ctrl+Shift+X; the other action yields as for any reset.
        let mut reset = keymap.clone();
        reset.reset(Action::MaximizePane);
        assert!(reset.is_default(Action::MaximizePane) && reset.is_default(Action::SplitBelow));
    }

    #[test]
    fn the_input_editor_gets_ctrl_shift_j_unless_an_own_shortcut_has_it() {
        let (keymap, notices) = Keymap::from_overrides(&BTreeMap::new());
        assert!(notices.is_empty());
        assert_eq!(
            pressed(&keymap, character("j"), CS),
            Some(Action::ToggleEditor)
        );
        assert_eq!(Action::from_id("toggle_editor"), Some(Action::ToggleEditor));
        // A config of an earlier release gave Ctrl+Shift+J to another action: that stays,
        // the editor's action has no chord and nothing is written down for it.
        let own = BTreeMap::from([("copy".to_owned(), "ctrl+shift+j".to_owned())]);
        let (keymap, notices) = Keymap::from_overrides(&own);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(pressed(&keymap, character("j"), CS), Some(Action::Copy));
        assert_eq!(keymap.chord(Action::ToggleEditor), None);
        assert_eq!(keymap.overrides(), own);
    }

    #[test]
    fn swapped_chords_are_not_duplicates() {
        let overrides = BTreeMap::from([
            ("copy".to_owned(), "ctrl+shift+v".to_owned()),
            ("paste".to_owned(), "ctrl+shift+c".to_owned()),
        ]);
        let (keymap, notices) = Keymap::from_overrides(&overrides);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(pressed(&keymap, character("v"), CS), Some(Action::Copy));
        assert_eq!(pressed(&keymap, character("c"), CS), Some(Action::Paste));
    }

    #[test]
    fn reset_ends_for_swapped_and_cyclic_chords() {
        // Copy and Paste hold each other's defaults: resetting either used to recurse
        // until the stack overflowed.
        let overrides = BTreeMap::from([
            ("copy".to_owned(), "ctrl+shift+v".to_owned()),
            ("paste".to_owned(), "ctrl+shift+c".to_owned()),
        ]);
        let (swapped, notices) = Keymap::from_overrides(&overrides);
        assert!(notices.is_empty(), "{notices:?}");
        for action in [Action::Copy, Action::Paste] {
            let mut keymap = swapped.clone();
            keymap.reset(action);
            assert!(keymap.is_default(Action::Copy) && keymap.is_default(Action::Paste));
        }

        // A longer cycle: Copy holds Paste's default, Paste holds Search's, Search holds Copy's.
        let mut cyclic = Keymap::default();
        cyclic.remove(Action::Copy);
        cyclic.remove(Action::Paste);
        cyclic.remove(Action::Search);
        cyclic
            .set(Action::Copy, Action::Paste.default_chord())
            .unwrap();
        cyclic
            .set(Action::Paste, Action::Search.default_chord())
            .unwrap();
        cyclic
            .set(Action::Search, Action::Copy.default_chord())
            .unwrap();
        for action in [Action::Copy, Action::Paste, Action::Search] {
            let mut keymap = cyclic.clone();
            keymap.reset(action);
            for each in [Action::Copy, Action::Paste, Action::Search] {
                assert!(
                    keymap.is_default(each),
                    "{each:?} after resetting {action:?}"
                );
            }
            assert_eq!(keymap, Keymap::default());
        }
    }

    #[test]
    fn invalid_overrides_fall_back_with_notices() {
        let overrides = BTreeMap::from([
            ("copy".to_owned(), "banana".to_owned()),
            ("paste".to_owned(), "escape".to_owned()),
            ("search".to_owned(), "".to_owned()),
            ("no_such_action".to_owned(), "ctrl+x".to_owned()),
            ("new_tab".to_owned(), "ctrl+alt+n".to_owned()),
        ]);
        let (keymap, notices) = Keymap::from_overrides(&overrides);
        assert_eq!(notices.len(), 3, "{notices:?}");
        assert!(keymap.is_default(Action::Copy));
        assert!(keymap.is_default(Action::Paste));
        // An empty value is no shortcut, not an error.
        assert_eq!(keymap.chord(Action::Search), None);
        assert_eq!(keymap.chord(Action::NewTab), Some(chord("ctrl+alt+n")));
    }

    #[test]
    fn notices_about_shortcuts_follow_the_ui_language() {
        use crate::i18n::{set_language, Lang};
        let overrides = BTreeMap::from([
            ("bogus".to_owned(), "ctrl+alt+q".to_owned()),
            ("copy".to_owned(), "ctrl+banana".to_owned()),
            ("paste".to_owned(), "escape".to_owned()),
            ("search".to_owned(), "ctrl+alt+x".to_owned()),
            ("new_tab".to_owned(), "ctrl+alt+x".to_owned()),
        ]);
        let (_, english) = Keymap::from_overrides(&overrides);
        set_language(Lang::De);
        let (_, german) = Keymap::from_overrides(&overrides);
        set_language(Lang::En);
        assert_eq!(english.len(), 4, "{english:?}");
        assert_eq!(german.len(), 4, "{german:?}");
        for (english, german) in english.iter().zip(&german) {
            assert_ne!(english, german);
        }
        assert!(
            german
                .iter()
                .any(|notice| notice.contains("unbekannte Taste \"banana\"")),
            "{german:?}"
        );
        assert!(
            german.iter().any(|notice| notice.contains("Strg+Alt+X")),
            "{german:?}"
        );
    }

    #[test]
    fn duplicate_overrides_fall_back_to_default_for_the_later_action() {
        // Both want Ctrl+Alt+X: the later one in action order (Paste) gets its default back.
        let overrides = BTreeMap::from([
            ("copy".to_owned(), "ctrl+alt+x".to_owned()),
            ("paste".to_owned(), "ctrl+alt+x".to_owned()),
        ]);
        let (keymap, notices) = Keymap::from_overrides(&overrides);
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert_eq!(keymap.chord(Action::Copy), Some(chord("ctrl+alt+x")));
        assert!(keymap.is_default(Action::Paste));

        // An override that takes the default of a later action (still default): the
        // override yields, since the later action may not be the one to move.
        let overrides = BTreeMap::from([("copy".to_owned(), "ctrl+shift+v".to_owned())]);
        let (keymap, notices) = Keymap::from_overrides(&overrides);
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(keymap.is_default(Action::Copy) && keymap.is_default(Action::Paste));

        // Whatever the input, the result has pairwise unique chords.
        let mut messy = BTreeMap::new();
        for action in Action::ALL {
            messy.insert(action.id().to_owned(), "ctrl+alt+x".to_owned());
        }
        let (keymap, _) = Keymap::from_overrides(&messy);
        for (i, a) in Action::ALL.iter().enumerate() {
            for b in &Action::ALL[i + 1..] {
                assert_ne!(keymap.chord(*a), keymap.chord(*b), "{a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn host_picker_has_a_free_editable_default() {
        let keymap = Keymap::default();
        let default = Action::ConnectToHost.default_chord();
        assert_eq!(default, chord("ctrl+shift+h"));
        assert_eq!(default.check_assignable(), Ok(()));
        assert_eq!(
            pressed(&keymap, character("h"), CS),
            Some(Action::ConnectToHost)
        );
        assert_eq!(
            Action::from_id("connect_to_host"),
            Some(Action::ConnectToHost)
        );
        let mut changed = keymap.clone();
        changed
            .set(Action::ConnectToHost, chord("ctrl+alt+h"))
            .unwrap();
        assert_eq!(pressed(&changed, character("h"), CS), None);
        assert_eq!(
            changed
                .overrides()
                .get("connect_to_host")
                .map(String::as_str),
            Some("ctrl+alt+h")
        );
    }

    #[test]
    fn command_palette_has_a_free_editable_default() {
        let keymap = Keymap::default();
        let default = Action::CommandPalette.default_chord();
        assert_eq!(default, chord("ctrl+shift+p"));
        assert_eq!(default.check_assignable(), Ok(()));
        assert_eq!(
            pressed(&keymap, character("p"), CS),
            Some(Action::CommandPalette)
        );
        assert_eq!(
            pressed(&keymap, character("P"), CS),
            Some(Action::CommandPalette)
        );
        assert_eq!(
            Action::from_id("command_palette"),
            Some(Action::CommandPalette)
        );
        let mut changed = keymap.clone();
        changed
            .set(Action::CommandPalette, chord("ctrl+alt+k"))
            .unwrap();
        assert_eq!(pressed(&changed, character("p"), CS), None);
        assert_eq!(
            changed
                .overrides()
                .get("command_palette")
                .map(String::as_str),
            Some("ctrl+alt+k")
        );
    }

    #[test]
    fn labels_cover_all_actions() {
        for action in Action::ALL {
            assert!(!action.label().is_empty());
            assert!(!Keymap::default().shortcut_label(action).is_empty());
        }
    }

    #[test]
    fn the_new_context_menu_chord_leaves_an_own_shift_f10_alone() {
        // A config of 0.7.0 gave Shift+F10 to another action: it keeps it, without a notice,
        // and the context menu has no chord (the Menu key still opens it).
        let overrides = BTreeMap::from([("split_below".to_owned(), "shift+f10".to_owned())]);
        let (keymap, notices) = Keymap::from_overrides(&overrides);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(keymap.chord(Action::SplitBelow), Some(chord("shift+f10")));
        assert_eq!(keymap.chord(Action::ContextMenu), None);
        assert_eq!(keymap.shortcut_label(Action::ContextMenu), "");
        assert_eq!(
            pressed(&keymap, Key::Named(Named::F10), Modifiers::SHIFT),
            Some(Action::SplitBelow)
        );
        // Saving keeps the user's entry and writes nothing for the context menu.
        assert_eq!(keymap.overrides(), overrides);
        let (again, notices) = Keymap::from_overrides(&keymap.overrides());
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(again, keymap);
        // Once Shift+F10 is free again, the context menu gets it.
        let (keymap, _) = Keymap::from_overrides(&BTreeMap::new());
        assert_eq!(keymap.chord(Action::ContextMenu), Some(chord("shift+f10")));
        // An entry of its own for the context menu stays as it is.
        let both = BTreeMap::from([
            ("split_below".to_owned(), "shift+f10".to_owned()),
            ("context_menu".to_owned(), "ctrl+alt+m".to_owned()),
        ]);
        let (keymap, notices) = Keymap::from_overrides(&both);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(keymap.chord(Action::ContextMenu), Some(chord("ctrl+alt+m")));
    }

    #[test]
    fn shift_f10_opens_the_context_menu_and_plain_f10_stays_with_the_terminal() {
        let keymap = Keymap::default();
        let f10 = || Key::Named(Named::F10);
        assert_eq!(
            pressed(&keymap, f10(), Modifiers::SHIFT),
            Some(Action::ContextMenu)
        );
        assert_eq!(pressed(&keymap, f10(), Modifiers::empty()), None);
        assert_eq!(pressed(&keymap, f10(), CS), None);
        let default = Action::ContextMenu.default_chord();
        assert_eq!(default.to_config_string(), "shift+f10");
        assert_eq!(default.check_assignable(), Ok(()));
        assert_eq!(Action::from_id("context_menu"), Some(Action::ContextMenu));
        // The Menu key is no chord: it can neither be assigned nor matched.
        assert_eq!(
            Chord::from_event(&Key::Named(Named::ContextMenu), Modifiers::empty()),
            None
        );
        assert_eq!(
            pressed(&keymap, Key::Named(Named::ContextMenu), Modifiers::empty()),
            None
        );
    }
}
