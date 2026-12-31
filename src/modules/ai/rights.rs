// SPDX-License-Identifier: GPL-3.0-or-later
//! The rights of the AI agent: what it may do with the commands it proposes. See
//! `docs/ai-agent.md#rights`.
//!
//! Commands that only read (`classify.rs`) run alone from "Run after approval" up; others ask
//! until "Autonomous". On a live host, in a broadcast and for a command that names a
//! credential nothing runs alone, at any level.
//!
//! Plain Rust (compiled in the fuzz crate too, through the policy).

use crate::i18n::tr;

/// Where the agent's read commands run (`[agent] place`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExecPlace {
    /// Beside the pane, over an invisible second channel (the pane is not touched); commands
    /// that may change something are typed into the pane after the approval.
    #[default]
    Channel,
    /// Everything is typed into the pane, where the user sees it.
    Pane,
}

impl ExecPlace {
    pub fn id(self) -> &'static str {
        match self {
            ExecPlace::Channel => "channel",
            ExecPlace::Pane => "pane",
        }
    }

    pub fn from_id(id: &str) -> Option<ExecPlace> {
        [ExecPlace::Channel, ExecPlace::Pane]
            .into_iter()
            .find(|place| place.id() == id)
    }
}

/// The reach a new run starts with (`[agent] reach`): the focused pane or every pane of the
/// window. "Chosen panes" is picked per run and never a default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentReach {
    #[default]
    One,
    All,
}

impl AgentReach {
    pub fn id(self) -> &'static str {
        match self {
            AgentReach::One => "one",
            AgentReach::All => "all",
        }
    }

    pub fn from_id(id: &str) -> Option<AgentReach> {
        [AgentReach::One, AgentReach::All]
            .into_iter()
            .find(|reach| reach.id() == id)
    }
}

/// What happens to the conversation of an ended session (`[agent] keep_history`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeepHistory {
    /// Nothing is kept: the conversation is dropped from memory.
    Off,
    /// The user is asked: "Save this session to the case file?" (Save / Discard).
    #[default]
    Ask,
    /// The redacted transcript is appended to the open case file as one entry.
    Case,
}

impl KeepHistory {
    pub const ALL: [KeepHistory; 3] = [KeepHistory::Off, KeepHistory::Ask, KeepHistory::Case];

    pub fn id(self) -> &'static str {
        match self {
            KeepHistory::Off => "off",
            KeepHistory::Ask => "ask",
            KeepHistory::Case => "case",
        }
    }

    pub fn from_id(id: &str) -> Option<KeepHistory> {
        Self::ALL.into_iter().find(|keep| keep.id() == id)
    }
}

/// What the agent may do, lowest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rights {
    /// It reads (files, the output the user sends); commands are not offered.
    Read,
    /// Commands are shown; the user may put them into the input line.
    Suggest,
    /// Commands that only read run at once; the others after the approval dialog.
    #[default]
    Confirm,
    /// Commands on the allow list run without the dialog; the others as with `Confirm`.
    AllowList,
    /// Every command runs without the dialog (also writing ones and redirections), until the
    /// user ends it. Switched on only by the user's answer to a warning, for this session
    /// alone; live hosts still ask.
    Autonomous,
}

impl Rights {
    pub const ALL: [Rights; 5] = [
        Rights::Read,
        Rights::Suggest,
        Rights::Confirm,
        Rights::AllowList,
        Rights::Autonomous,
    ];

    /// The id in the policy (`[ai] agent_forbid`).
    pub fn id(self) -> &'static str {
        match self {
            Rights::Read => "read",
            Rights::Suggest => "suggest",
            Rights::Confirm => "confirm",
            Rights::AllowList => "allowlist",
            Rights::Autonomous => "autonomous",
        }
    }

    #[cfg(test)]
    pub fn from_id(id: &str) -> Option<Rights> {
        Rights::ALL.into_iter().find(|rights| rights.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Rights::Read => crate::modules::ai::t("read-only"),
            Rights::Suggest => crate::modules::ai::t("suggest"),
            Rights::Confirm => crate::modules::ai::t("run-after-approval"),
            Rights::AllowList => tr("Allow list"),
            Rights::Autonomous => crate::modules::ai::t("autonomous"),
        }
    }

    /// The highest level that is not `forbidden`, at most `wanted` (`Read` if all are).
    pub fn allowed(wanted: Rights, forbidden: &[Rights]) -> Rights {
        Rights::ALL
            .into_iter()
            .rev()
            .find(|rights| *rights <= wanted && !forbidden.contains(rights))
            .unwrap_or(Rights::Read)
    }
}

impl std::fmt::Display for Rights {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Whether `command` may run without the dialog by the allow list: word for word on it (as
/// the allow list of rules, `rules::gate::allowed`), and a single command: no `;`, `&`, `|`,
/// redirection, `$`, backquote, parenthesis, brace, backslash or line break, so an allowed
/// command cannot carry another one.
pub fn on_allow_list(command: &str, allow: &[String]) -> bool {
    const SHELL: &[char] = &[
        ';', '&', '|', '<', '>', '$', '`', '(', ')', '{', '}', '\\', '\n', '\r',
    ];
    !command.contains(SHELL)
        && allow
            .iter()
            .any(|entry| !entry.contains(SHELL) && entry.trim() == command.trim())
        && !command.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_go_both_ways_and_the_order_is_by_power() {
        for rights in Rights::ALL {
            assert_eq!(Rights::from_id(rights.id()), Some(rights));
        }
        assert_eq!(Rights::from_id("root"), None);
        assert!(Rights::Read < Rights::Suggest && Rights::AllowList < Rights::Autonomous);
        assert_eq!(Rights::default(), Rights::Confirm);
    }

    #[test]
    fn a_forbidden_level_falls_back_to_the_next_lower_one() {
        let forbidden = [Rights::Autonomous, Rights::AllowList, Rights::Confirm];
        assert_eq!(
            Rights::allowed(Rights::Autonomous, &forbidden),
            Rights::Suggest
        );
        assert_eq!(Rights::allowed(Rights::Read, &forbidden), Rights::Read);
        assert_eq!(Rights::allowed(Rights::Suggest, &Rights::ALL), Rights::Read);
        assert_eq!(Rights::allowed(Rights::Confirm, &[]), Rights::Confirm);
    }

    #[test]
    fn the_allow_list_matches_whole_single_commands_only() {
        let allow = vec![
            "df -h".to_owned(),
            " uptime ".to_owned(),
            "ls | wc -l".to_owned(),
        ];
        assert!(on_allow_list("df -h", &allow));
        assert!(on_allow_list("uptime", &allow));
        for trick in [
            "df -h; rm -rf /tmp/x",
            "df -h && reboot",
            "df -h || reboot",
            "df -h | sh",
            "df -h $(reboot)",
            "df -h `reboot`",
            "df -h > /etc/passwd",
            "df -h &",
            "df -h\nreboot",
            "df -hx",
            "df",
            "",
            "   ",
        ] {
            assert!(!on_allow_list(trick, &allow), "{trick:?}");
        }
        // An entry with a shell operator never matches, not even itself.
        assert!(!on_allow_list("ls | wc -l", &allow));
        assert!(!on_allow_list("uptime", &[]));
    }
}
