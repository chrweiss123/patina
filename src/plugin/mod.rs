// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugins: WebAssembly modules that run in a sandbox and can only do what the user allowed, one
//! right at a time. Stage 2 (manifest API 2) adds HTTPS requests to servers the user approved one
//! by one, made by Patina on the plugin's behalf (`net`), with an API token from the system
//! keyring that the plugin never sees (`secret`), and named data channels that a plugin publishes
//! and others read with the user's approval (`channels`).
//!
//! This module and its children are plain Rust without the WebAssembly runtime (so the fuzz
//! crate can compile them): the archive and manifest parsers, signatures and trust, the files
//! on disk, the request/answer format and the limits. The runtime lives in `plugin_rt.rs`, the
//! glue to the app in `plugin_app.rs`; the parts here reach the runtime only through
//! [`Caller`].

pub mod actlog;
pub mod api;
pub mod archive;
pub mod channels;
pub mod display;
pub mod enrich;
pub mod exchange;
pub mod extend;
pub mod file;
pub mod form;
pub mod install;
pub mod layout;
pub mod limits;
pub mod manifest;
pub mod net;
pub mod repo;
pub mod secret;
pub mod settings;
pub mod source;
pub mod store;
pub mod timer;
pub mod timezone;
pub mod trust;
pub mod trusted;
pub mod ui;

#[cfg(test)]
pub mod fixtures;
#[cfg(test)]
pub mod test_sign;

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::i18n::{fill, tr};

/// At most this many plugins are installed (and listed).
pub const MAX_INSTALLED: usize = 128;
/// Longest plugin and command name.
pub const MAX_NAME: usize = 40;

/// What a plugin may do. The manifest asks for rights; the user grants each one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Right {
    /// Commands in the command palette.
    Palette,
    /// A short hint in the header (API 3: an element of its own there, see `display.rs`).
    Status,
    /// A host source for quick connect and the host lists.
    Hosts,
    /// Snippets (read-only, with a scope).
    Snippets,
    /// The visible text and the selection of the active pane, for commands the user starts.
    ScreenRead,
    /// Text typed into a pane (held for confirmation for live panes and several panes).
    PaneSend,
    /// HTTPS requests to the servers of the manifest that the user approved (API 2).
    Network,
    /// Data in channels of its own, for other plugins (API 2).
    ChannelPublish,
    /// The channels of other plugins that the user approved (API 2).
    ChannelRead,
    /// Events of the user's rules that name the plugin as their action (API 2).
    RuleEvents,
    /// Rules it suggests; each one needs the user's acceptance and never runs without asking
    /// (API 2).
    RuleSuggest,
    /// The Git branch and remote of the focused pane's folder in its `command`, `status` and
    /// `refresh` calls (API 2, Patina 2.0; see `git_info.rs`).
    PaneGit,
    /// Desktop notifications (API 3, see `display.rs`).
    Notify,
    /// Sidebars of its own, drawn by Patina from the elements it describes (API 3; see
    /// `ui.rs`).
    Panel,
    /// Entries of its own in a pane's context menu; a click hands it whether the pane is live
    /// (API 4, `[[menu]]` with `on = "pane"`; see `extend.rs`).
    MenuPane,
    /// Entries in the context menu while text is selected; a click hands it the selection
    /// (API 4, `on = "selection"`).
    MenuSelection,
    /// Entries in the context menu for a host name: the one under the pointer, else the pane's
    /// host; a click hands it that name (API 4, `on = "host"`).
    MenuHost,
    /// A card while the pointer rests on a host name in the output: the plugin gets that name
    /// and answers with the card's text (API 4).
    HoverHost,
    /// Badges in the header row of panes to the hosts it names (API 4).
    PaneBadge,
    /// Default shortcuts for its commands, which the user can change (API 4).
    Shortcut,
    /// Text to the clipboard, from a sidebar after a click (API 4, see `ui.rs`).
    Clipboard,
    /// Up to two short entries in the title bar, beside the meter (API 4).
    StatusBar,
    /// Verdicts on indicators of compromise: the values the user ticks in the IOC card, sent
    /// only on the user's click (API 6, see `enrich.rs`).
    IocEnrich,
    /// Known, never granted in this version.
    Files,
    /// Known, never granted in this version.
    Programs,
}

impl Right {
    pub const ALL: [Right; 25] = [
        Right::Palette,
        Right::Status,
        Right::Hosts,
        Right::Snippets,
        Right::ScreenRead,
        Right::PaneSend,
        Right::Network,
        Right::ChannelPublish,
        Right::ChannelRead,
        Right::RuleEvents,
        Right::RuleSuggest,
        Right::PaneGit,
        Right::Notify,
        Right::Panel,
        Right::MenuPane,
        Right::MenuSelection,
        Right::MenuHost,
        Right::HoverHost,
        Right::PaneBadge,
        Right::Shortcut,
        Right::Clipboard,
        Right::StatusBar,
        Right::IocEnrich,
        Right::Files,
        Right::Programs,
    ];

    /// The id in the manifest, in grants.toml and in the action log.
    pub fn id(self) -> &'static str {
        match self {
            Right::Palette => "palette",
            Right::Status => "status",
            Right::Hosts => "hosts",
            Right::Snippets => "snippets",
            Right::ScreenRead => "screen.read",
            Right::PaneSend => "pane.send",
            Right::Network => "network",
            Right::ChannelPublish => "channel.publish",
            Right::ChannelRead => "channel.read",
            Right::RuleEvents => "rule.events",
            Right::RuleSuggest => "rule.suggest",
            Right::PaneGit => "pane.git",
            Right::Notify => "notify",
            Right::Panel => "panel",
            Right::MenuPane => "menu.pane",
            Right::MenuSelection => "menu.selection",
            Right::MenuHost => "menu.host",
            Right::HoverHost => "hover.host",
            Right::PaneBadge => "pane.badge",
            Right::Shortcut => "shortcut",
            Right::Clipboard => "clipboard",
            Right::StatusBar => "status.bar",
            Right::IocEnrich => "ioc.enrich",
            Right::Files => "files",
            Right::Programs => "programs",
        }
    }

    pub fn from_id(id: &str) -> Option<Right> {
        Right::ALL.into_iter().find(|right| right.id() == id)
    }

    /// Whether this version can grant the right at all (files and programs: never). The network
    /// and channel rights also need servers or channels in the manifest (`Manifest::grantable`).
    pub fn available(self) -> bool {
        !matches!(self, Right::Files | Right::Programs)
    }

    /// Rights that see or type into a terminal, or reach other machines: off until the user turns
    /// them on.
    pub fn sensitive(self) -> bool {
        matches!(
            self,
            Right::ScreenRead
                | Right::PaneSend
                | Right::Network
                | Right::RuleEvents
                | Right::PaneGit
                | Right::MenuSelection
                | Right::HoverHost
                | Right::IocEnrich
        )
    }

    /// Rights that hand the plugin what a pane shows: the screen and selection, the selection of
    /// a menu entry, the host names under the pointer (`powerful` with a way out).
    pub fn reads_panes(self) -> bool {
        matches!(
            self,
            Right::ScreenRead | Right::MenuSelection | Right::HoverHost | Right::IocEnrich
        )
    }

    /// Whether the right is on in the install review before the user changes anything.
    pub fn granted_by_default(self) -> bool {
        self.available() && !self.sensitive()
    }

    /// What the right allows, for the settings.
    pub fn label(self) -> &'static str {
        match self {
            Right::Palette => tr("Commands in the command palette"),
            Right::Status => tr("A hint in the header"),
            Right::Hosts => tr("Hosts for quick connect"),
            Right::Snippets => tr("Snippets"),
            Right::ScreenRead => tr("Read the active pane's screen"),
            Right::PaneSend => tr("Send text to a pane"),
            Right::Network => tr("Network access"),
            Right::ChannelPublish => tr("Publish data for other plugins"),
            Right::ChannelRead => tr("Read data of other plugins"),
            Right::RuleEvents => tr("Receive events of your rules"),
            Right::RuleSuggest => tr("Suggest rules"),
            Right::PaneGit => tr("Git branch and remote of the active pane"),
            Right::Notify => tr("Desktop notifications"),
            Right::Panel => tr("Sidebars of its own"),
            Right::MenuPane => tr("Entries in the context menu of a pane"),
            Right::MenuSelection => tr("Entries in the context menu for the selection"),
            Right::MenuHost => tr("Entries in the context menu for a host name"),
            Right::HoverHost => tr("Cards on host names under the pointer"),
            Right::PaneBadge => tr("Badges in the header of panes"),
            Right::Shortcut => tr("Shortcuts for its commands"),
            Right::Clipboard => tr("Copy text to the clipboard"),
            Right::StatusBar => tr("Entries in the header bar beside the meter"),
            Right::IocEnrich => tr("Look up indicators of compromise you choose"),
            Right::Files => tr("Files"),
            Right::Programs => tr("Run programs"),
        }
    }

    /// A word or two for the right, for the badges of a plugin's tile.
    pub fn short_label(self) -> &'static str {
        match self {
            Right::Palette => tr("Palette"),
            Right::Status => tr("Status"),
            Right::Hosts => tr("Hosts"),
            Right::Snippets => tr("Snippets"),
            Right::ScreenRead => tr("Screen"),
            Right::PaneSend => tr("Send"),
            Right::Network => tr("Network"),
            Right::ChannelPublish => tr("Publishes"),
            Right::ChannelRead => tr("Reads"),
            Right::RuleEvents => tr("Rule events"),
            Right::RuleSuggest => tr("Rule ideas"),
            Right::PaneGit => tr("Git"),
            Right::Notify => tr("Notify"),
            Right::Panel => tr("Sidebars"),
            Right::MenuPane => tr("Pane menu"),
            Right::MenuSelection => tr("Selection menu"),
            Right::MenuHost => tr("Host menu"),
            Right::HoverHost => tr("Host cards"),
            Right::PaneBadge => tr("Badges"),
            Right::Shortcut => tr("Shortcuts"),
            Right::Clipboard => tr("Clipboard"),
            Right::StatusBar => tr("Header bar"),
            Right::IocEnrich => tr("IOC lookup"),
            Right::Files => tr("Files"),
            Right::Programs => tr("Programs"),
        }
    }
}

/// A plugin of manifest API `api` that may read a terminal ([`Right::reads_panes`]) and type
/// into one, or send what it read to its servers, or (API 3) publish it in a channel through its
/// store: marked as "powerful" everywhere.
pub fn powerful<'a>(api: u32, rights: impl IntoIterator<Item = &'a Right>) -> bool {
    let (mut read, mut send, mut network, mut publish) = (false, false, false, false);
    for right in rights {
        read |= right.reads_panes();
        send |= *right == Right::PaneSend;
        network |= *right == Right::Network;
        publish |= *right == Right::ChannelPublish;
    }
    // API 3: what a command read may stay in the store until a background call publishes it.
    read && (send || network || (api >= 3 && publish))
}

/// A plugin or command name: `[a-z0-9][a-z0-9-]{0,39}`. Plugin names are folder names, so
/// nothing else may get in (no dots, no slashes).
pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_NAME
        && bytes[0] != b'-'
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// `$XDG_DATA_HOME/patina` (or `~/.local/share/patina`). Tests never touch the real one.
pub fn data_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::envpath::data_home_from(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
        .map(|base| base.join("patina"))
}

/// The folder with one sub-folder per installed plugin.
pub fn plugins_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("plugins")
}

/// The remembered signing keys (trust on first use).
pub fn keys_path(data_dir: &Path) -> PathBuf {
    data_dir.join("plugin-keys.toml")
}

/// The plugin behind a held send (for the confirmation's wording and the action log).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sender {
    pub name: String,
    pub title: String,
}

/// Why a call into a plugin gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// Too many calls are waiting; this one was not queued.
    Busy,
    /// The plugin runtime is not running (any more).
    Stopped,
    /// No answer in time (the call may still finish; its answer is dropped).
    Timeout,
    /// The call waited behind other calls until its caller gave up; it never ran.
    Queued,
    /// The plugin is not loaded.
    NotLoaded,
    /// The call used up its computing budget.
    OutOfFuel,
    /// The plugin stopped with an error (a WebAssembly trap or a failed instantiation).
    Trap(String),
    /// The plugin answered something that breaks the rules (size, place, format).
    BadOutput(String),
    /// The runtime itself failed during the call (an internal error, not the plugin's).
    Crashed,
    /// The request Patina built is larger than a plugin may get (not the plugin's fault).
    TooLarge,
    /// Its fetch exchange was ended because the user took back a server or the token, or
    /// removed or stopped the plugin.
    Cancelled,
}

impl CallError {
    /// Whether the plugin is to blame: these count towards suspending it.
    pub fn is_plugin_failure(&self) -> bool {
        matches!(
            self,
            CallError::Timeout
                | CallError::OutOfFuel
                | CallError::Trap(_)
                | CallError::BadOutput(_)
        )
    }

    pub fn message(&self) -> String {
        match self {
            CallError::Busy => tr("The plugin is busy.").to_owned(),
            CallError::Queued => {
                tr("Other plugins kept the plugin runtime busy; the call did not run.").to_owned()
            }
            CallError::Stopped => tr("The plugin runtime is not running.").to_owned(),
            CallError::Timeout => tr("The plugin did not answer in time.").to_owned(),
            CallError::NotLoaded => tr("The plugin is not loaded.").to_owned(),
            CallError::OutOfFuel => tr("The plugin worked too long and was stopped.").to_owned(),
            CallError::Trap(detail) => fill(
                tr("The plugin failed: {error}"),
                &[("error", &shown(detail, 120))],
            ),
            CallError::BadOutput(detail) => fill(
                tr("The plugin gave an invalid answer: {error}"),
                &[("error", &shown(detail, 120))],
            ),
            CallError::Crashed => tr("The plugin runtime hit an internal error.").to_owned(),
            CallError::TooLarge => tr("The request for the plugin is too large.").to_owned(),
            CallError::Cancelled => tr("The plugin's requests were stopped.").to_owned(),
        }
    }
}

/// Calls into plugins (the runtime in `plugin_rt.rs`; tests use fakes). Blocking: never called
/// on the UI thread.
pub trait Caller: Send + Sync {
    /// Calls `plugin` with the request `input` (JSON) and waits at most `timeout` for its answer.
    fn call(&self, plugin: &str, input: Vec<u8>, timeout: Duration) -> Result<Vec<u8>, CallError>;
}

/// A one-line text from a plugin for the UI: hidden characters removed, at most `max` characters.
pub fn shown(text: &str, max: usize) -> String {
    crate::cleantext::ellipsize(&crate::cleantext::one_line(text), max).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rights_read_back_from_their_ids() {
        for right in Right::ALL {
            assert_eq!(Right::from_id(right.id()), Some(right));
        }
        assert_eq!(Right::from_id("Palette"), None);
        assert_eq!(Right::from_id(""), None);
        assert!(Right::Network.available() && !Right::Files.available());
        assert!(
            !Right::Network.granted_by_default(),
            "sensitive: off at first"
        );
        assert!(!Right::Programs.granted_by_default());
        assert!(!Right::ScreenRead.granted_by_default());
        assert!(!Right::PaneSend.granted_by_default());
        assert!(Right::Hosts.granted_by_default());
        // Channels carry no screen and reach no server: on at first.
        assert!(Right::ChannelPublish.granted_by_default());
        assert!(Right::ChannelRead.granted_by_default());
        assert_eq!(Right::from_id("channel.read"), Some(Right::ChannelRead));
        // The pane's repository and branch can go to a server with `network`: off at first.
        assert_eq!(Right::from_id("pane.git"), Some(Right::PaneGit));
        assert!(Right::PaneGit.available() && !Right::PaneGit.granted_by_default());
    }

    #[test]
    fn powerful_means_read_and_send_or_read_and_network() {
        for api in [1, 2, 3] {
            assert!(powerful(api, &[Right::ScreenRead, Right::PaneSend]));
            assert!(powerful(api, &[Right::Network, Right::ScreenRead]));
            assert!(!powerful(api, &[Right::ScreenRead, Right::Palette]));
            assert!(!powerful(api, &[Right::PaneSend, Right::Network]));
            assert!(!powerful(api, &[Right::PaneSend]));
            assert!(!powerful(api, &[Right::PaneGit, Right::Network]));
            assert!(!powerful(api, &[Right::ChannelPublish]));
        }
        // API 3: the store carries what a command read into a call that publishes.
        assert!(powerful(3, &[Right::ScreenRead, Right::ChannelPublish]));
        assert!(!powerful(2, &[Right::ScreenRead, Right::ChannelPublish]));
        // API 4: the selection of a menu entry and the host name under the pointer are reads.
        for read in [Right::MenuSelection, Right::HoverHost] {
            assert!(powerful(4, &[read, Right::Network]));
            assert!(powerful(4, &[read, Right::PaneSend]));
            assert!(powerful(4, &[read, Right::ChannelPublish]));
            assert!(!powerful(4, &[read, Right::Palette]));
        }
        assert!(
            !powerful(4, &[Right::MenuHost, Right::Network]),
            "only on a click"
        );
    }

    #[test]
    fn names_are_safe_folder_names() {
        for good in ["a", "send-selection", "x1", "0abc", &"a".repeat(40)] {
            assert!(valid_name(good), "{good}");
        }
        for bad in [
            "",
            "-a",
            "A",
            "a.b",
            "a/b",
            "..",
            ".",
            "a b",
            "ä",
            &"a".repeat(41),
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn only_errors_of_the_plugin_count_towards_suspending_it() {
        let blamed = [
            CallError::Timeout,
            CallError::OutOfFuel,
            CallError::Trap("unreachable".into()),
            CallError::BadOutput("too long".into()),
        ];
        let not_blamed = [
            CallError::Busy,
            CallError::Queued,
            CallError::Stopped,
            CallError::NotLoaded,
            CallError::Crashed,
            CallError::Cancelled,
            CallError::TooLarge,
        ];
        for error in &blamed {
            assert!(error.is_plugin_failure(), "{error:?}");
        }
        for error in &not_blamed {
            assert!(!error.is_plugin_failure(), "{error:?}");
        }
        // Every message is one line; what a plugin wrote into it is cleaned and cut.
        let detail = format!("line one\nline two\u{202e} {}", "x".repeat(500));
        for error in blamed.iter().chain(&not_blamed).cloned().chain([
            CallError::Trap(detail.clone()),
            CallError::BadOutput(detail.clone()),
        ]) {
            let message = error.message();
            assert!(!message.is_empty(), "{error:?}");
            assert!(
                !message.chars().any(crate::cleantext::is_hidden),
                "{message:?}"
            );
            assert!(message.chars().count() < 200, "{message:?}");
        }
        assert!(CallError::Trap(detail)
            .message()
            .contains("line one line two x"));
    }

    #[test]
    fn shown_text_is_one_line_and_cut() {
        assert_eq!(shown("a\nb\u{202E}c", 10), "a bc");
        assert_eq!(shown("abcdef", 4), "abc…");
        assert_eq!(shown("abcd", 4), "abcd");
    }
}
