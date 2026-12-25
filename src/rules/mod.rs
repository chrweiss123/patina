// SPDX-License-Identifier: GPL-3.0-or-later
//! Rules: when something happens in a pane (a command's output or end, a connection) or in a
//! plugin channel, Patina does one thing: show a notice, mark, show the host note, suggest a
//! command, run one after asking (or, strictly limited, without asking), or hand the event to a
//! plugin.
//!
//! This module and its children are plain data and logic (no window, no `App`): the model of
//! `rules.toml` and its limits, the validation with its messages, the patterns, the placeholders
//! of commands and the file itself.
//!
//! Security: a rule is only ever made or accepted by the user. Invalid rules are kept but
//! switched off, never a crash. Patterns run on an engine without backtracking (linear time) and
//! with size limits. Values from the output reach a command only as single-quoted shell words,
//! cleaned of control characters, and only in the commands of "suggest" and "run", which are
//! typed without Enter or asked for first. Nothing but counts is logged.

pub mod ask;
pub mod check;
pub mod engine;
pub mod file;
pub mod gate;
pub mod pattern;
pub mod runtime;
pub mod template;

use crate::i18n::tr;

/// Most rules kept from the file.
pub const MAX_RULES: usize = 200;
/// Largest rules file that is read (and written).
pub const MAX_FILE_BYTES: u64 = 1 << 20;
/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 60;
/// Longest pattern, in characters.
pub const MAX_PATTERN_CHARS: usize = 512;
/// Longest notice text, in characters.
pub const MAX_MESSAGE_CHARS: usize = 200;
/// Longest command, in bytes.
pub const MAX_COMMAND_BYTES: usize = 1024;
/// Longest command pattern (`command_match`), in characters.
pub const MAX_COMMAND_MATCH_CHARS: usize = 256;
/// Most entries of the allow list.
pub const MAX_ALLOW: usize = 100;
/// The cooldown of a new rule, in seconds.
pub const DEFAULT_COOLDOWN_SECS: u32 = 10;
/// The shortest cooldown of a rule that may run without asking, in seconds.
pub const MIN_AUTOMATIC_COOLDOWN_SECS: u32 = 30;
/// The longest cooldown, in seconds (a day).
pub const MAX_COOLDOWN_SECS: u32 = 86_400;

/// Everything in `rules.toml`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuleSet {
    pub automatic: Automatic,
    pub list: Vec<Spec>,
}

/// `[automatic]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Automatic {
    /// The global switch (default off). This device only: an export writes `false`, an import
    /// of rules switches it off.
    pub enabled: bool,
    /// Commands that may run without asking, compared word for word (after trimming both ends).
    pub allow: Vec<String>,
}

/// Where a rule came from (shown in the editor).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    #[default]
    User,
    /// Suggested by this plugin and accepted by the user.
    Plugin(String),
}

/// One `[[rule]]` as the user (or the editor) wrote it: every field as text, so that a file
/// round-trips and the editor can show what is wrong. `check::check` says whether it is usable;
/// `problem` says why not.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub name: String,
    pub enabled: bool,
    pub origin: Origin,
    /// Host name patterns (`*` and `?`); empty: any host.
    pub hosts: Vec<String>,
    /// Tab group names; empty: any tab.
    pub groups: Vec<String>,
    /// `""` or `"all"`, `"local"`, `"ssh"`.
    pub panes: String,
    /// `"output"`, `"command_end"`, `"connection"` or `"channel"`.
    pub trigger: String,
    pub pattern: String,
    pub regex: bool,
    pub ignore_case: bool,
    /// `""`, `"N"`, `"!=N"` or `"N-M"`.
    pub exit: String,
    /// A pattern (`*` and `?`) for the command line.
    pub command_match: String,
    /// Connection: `"opened"`, `"closed"` or `"failed"`.
    pub event: String,
    /// Channel: `"plugin.channel"`.
    pub channel: String,
    /// `"notice"`, `"mark"`, `"host_note"`, `"suggest"`, `"run"` or `"plugin"`.
    pub action: String,
    pub message: String,
    /// `"block"`, `"pane"` or `"tab"`.
    pub mark: String,
    pub command: String,
    pub snippet: String,
    pub plugin: String,
    /// May run without asking (only with `[automatic]` on and the command on the allow list).
    pub automatic: bool,
    /// Seconds before the rule acts again in the same pane.
    pub cooldown: u32,
    /// Keys this version does not know and values of the wrong kind, as read (written back as
    /// they are).
    pub(crate) extra: Vec<(String, crate::config::Value)>,
    /// Why the rule cannot be used (`None`: usable). Set by `check::check_set`.
    pub problem: Option<check::Problem>,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: true,
            origin: Origin::User,
            hosts: Vec::new(),
            groups: Vec::new(),
            panes: String::new(),
            trigger: TriggerKind::Output.id().to_owned(),
            pattern: String::new(),
            regex: false,
            ignore_case: false,
            exit: String::new(),
            command_match: String::new(),
            event: String::new(),
            channel: String::new(),
            action: ActionKind::Notice.id().to_owned(),
            message: String::new(),
            mark: String::new(),
            command: String::new(),
            snippet: String::new(),
            plugin: String::new(),
            automatic: false,
            cooldown: DEFAULT_COOLDOWN_SECS,
            extra: Vec::new(),
            problem: None,
        }
    }
}

/// An enum whose values are written as ids in the file.
macro_rules! kind {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $id:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The value in the file.
            pub fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id),+
                }
            }

            pub fn from_id(id: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|kind| kind.id() == id)
            }
        }
    };
}

kind!(
    /// What a rule reacts to.
    TriggerKind {
        Output = "output",
        CommandEnd = "command_end",
        Connection = "connection",
        Channel = "channel",
    }
);

kind!(
    /// What a rule does.
    ActionKind {
        Notice = "notice",
        Mark = "mark",
        HostNote = "host_note",
        Suggest = "suggest",
        Run = "run",
        Plugin = "plugin",
    }
);

kind!(
    /// Which panes a rule watches.
    PaneKind {
        All = "all",
        Local = "local",
        Ssh = "ssh",
    }
);

kind!(
    /// What happened to a connection.
    ConnEvent {
        Opened = "opened",
        Closed = "closed",
        Failed = "failed",
    }
);

kind!(
    /// What a mark marks.
    MarkTarget {
        Block = "block",
        Pane = "pane",
        Tab = "tab",
    }
);

impl TriggerKind {
    /// The name for people (translated).
    pub fn label(self) -> &'static str {
        match self {
            Self::Output => tr("Output"),
            Self::CommandEnd => tr("Command end"),
            Self::Connection => tr("Connection"),
            Self::Channel => tr("Plugin channel"),
        }
    }
}

impl ActionKind {
    /// The name for people (translated).
    pub fn label(self) -> &'static str {
        match self {
            Self::Notice => tr("Notice"),
            Self::Mark => tr("Mark"),
            Self::HostNote => tr("Show host note"),
            Self::Suggest => tr("Suggest command"),
            Self::Run => tr("Run after asking"),
            Self::Plugin => tr("Call plugin"),
        }
    }
}

impl Spec {
    pub fn trigger_kind(&self) -> Option<TriggerKind> {
        TriggerKind::from_id(&self.trigger)
    }

    pub fn action_kind(&self) -> Option<ActionKind> {
        ActionKind::from_id(&self.action)
    }

    /// `""` counts as "all".
    pub fn pane_kind(&self) -> Option<PaneKind> {
        if self.panes.is_empty() {
            Some(PaneKind::All)
        } else {
            PaneKind::from_id(&self.panes)
        }
    }
}

impl RuleSet {
    /// Brings values from the UI into their limits (the file reader does the full check).
    pub fn limited(&mut self) {
        self.list.truncate(MAX_RULES);
        self.automatic.allow.truncate(MAX_ALLOW);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_read_back() {
        for kind in TriggerKind::ALL {
            assert_eq!(TriggerKind::from_id(kind.id()), Some(*kind));
            assert!(!kind.label().is_empty());
        }
        for kind in ActionKind::ALL {
            assert_eq!(ActionKind::from_id(kind.id()), Some(*kind));
            assert!(!kind.label().is_empty());
        }
        assert_eq!(PaneKind::from_id("ssh"), Some(PaneKind::Ssh));
        assert_eq!(ConnEvent::from_id("failed"), Some(ConnEvent::Failed));
        assert_eq!(MarkTarget::from_id("Tab"), None);
        let spec = Spec::default();
        assert_eq!(spec.pane_kind(), Some(PaneKind::All));
        assert_eq!(spec.trigger_kind(), Some(TriggerKind::Output));
        assert_eq!(spec.action_kind(), Some(ActionKind::Notice));
    }

    #[test]
    fn the_rule_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("mod.rs"));
    }

    #[test]
    fn limited_cuts_the_lists() {
        let mut set = RuleSet {
            automatic: Automatic {
                enabled: true,
                allow: vec!["df -h".to_owned(); MAX_ALLOW + 1],
            },
            list: vec![Spec::default(); MAX_RULES + 3],
        };
        set.limited();
        assert_eq!(set.list.len(), MAX_RULES);
        assert_eq!(set.automatic.allow.len(), MAX_ALLOW);
    }
}
