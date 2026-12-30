// SPDX-License-Identifier: GPL-3.0-or-later
//! The rights of the AI agent: what it may do with the commands it proposes. See
//! `docs/ai-agent.md#rights`.
//!
//! At every level only commands that pass the read-only check (`agent/readonly.rs`) are
//! offered, and on a live host every command needs the approval dialog.
//!
//! Plain Rust (compiled in the fuzz crate too, through the policy).

use std::time::Duration;

use crate::i18n::tr;

/// How long autonomous mode lasts after it was switched on.
pub const AUTONOMOUS_FOR: Duration = Duration::from_secs(15 * 60);

/// What the agent may do, lowest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rights {
    /// It reads (files, the output the user sends); commands are not offered.
    Read,
    /// Commands are shown; the user may put them into the input line.
    Suggest,
    /// Each command runs after the approval dialog (2.1's agent).
    #[default]
    Confirm,
    /// Commands on the allow list run without the dialog; the others as with `Confirm`.
    AllowList,
    /// Every command runs without the dialog, for [`AUTONOMOUS_FOR`] after the warning.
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
