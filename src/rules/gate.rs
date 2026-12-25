// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether a rule's command may run without asking ("automatic"). Every condition must hold:
//! automatic switched on and not paused, allowed by the system policy and by the rule, a command
//! without values from the output that is word for word on the allow list, a pane that is no live
//! host and no part of a broadcast, not caused by a chain of rule runs, and the limits not used
//! up. Otherwise the user is asked, as for any rule that runs a command.

use crate::i18n::tr;

/// A rule's command that a rule's run caused may still run alone; one more level asks.
pub const MAX_AUTO_CHAIN: u8 = 2;

/// What the gate looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inputs<'a> {
    pub global_on: bool,
    pub paused: bool,
    pub policy_allows: bool,
    pub rule_allows: bool,
    pub has_placeholders: bool,
    /// The command as it would be typed.
    pub command: &'a str,
    pub allow: &'a [String],
    pub live: bool,
    pub broadcast: bool,
    /// How many rule runs led to the event.
    pub depth: u8,
    /// The limits of automatic runs (per rule and pane, and in all) still allow one.
    pub budget_left: bool,
}

/// Why a command was not run without asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Off,
    Paused,
    Policy,
    NotInRule,
    Placeholders,
    NotAllowed,
    Live,
    Broadcast,
    Chain,
    Budget,
}

impl Why {
    pub fn message(self) -> &'static str {
        match self {
            Why::Off => tr("Automatic is switched off."),
            Why::Paused => tr("Automatic is paused."),
            Why::Policy => tr("The system policy does not allow automatic runs."),
            Why::NotInRule => tr("This rule does not run commands without asking."),
            Why::Placeholders => tr("The command has values from the output."),
            Why::NotAllowed => tr("The command is not on the allow list."),
            Why::Live => tr("The pane is a live host."),
            Why::Broadcast => tr("The pane is part of a broadcast."),
            Why::Chain => tr("The command was caused by another rule's run."),
            Why::Budget => tr("Too many automatic runs in a short time."),
        }
    }
}

/// What happens to a rule's command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Run,
    Ask(Why),
}

/// Whether a rule's command may run without asking; the first condition that fails is the
/// reason to ask.
pub fn gate(i: &Inputs<'_>) -> Gate {
    let reason = if !i.rule_allows {
        Why::NotInRule
    } else if !i.global_on {
        Why::Off
    } else if !i.policy_allows {
        Why::Policy
    } else if i.paused {
        Why::Paused
    } else if i.has_placeholders {
        Why::Placeholders
    } else if i.live {
        Why::Live
    } else if i.broadcast {
        Why::Broadcast
    } else if !allowed(i.command, i.allow) {
        Why::NotAllowed
    } else if i.depth >= MAX_AUTO_CHAIN {
        Why::Chain
    } else if !i.budget_left {
        Why::Budget
    } else {
        return Gate::Run;
    };
    Gate::Ask(reason)
}

/// Word for word: equal after trimming both ends, nothing else; a command with `{{` never
/// matches.
pub fn allowed(command: &str, allow: &[String]) -> bool {
    let command = command.trim();
    !command.is_empty()
        && !command.contains("{{")
        && allow.iter().any(|entry| entry.trim() == command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_all_conditions_together_run() {
        let allow = vec!["df -h".to_owned()];
        for bits in 0u32..(1 << 9) {
            let bit = |n: u32| bits & (1 << n) != 0;
            for depth in 0..=2u8 {
                let inputs = Inputs {
                    global_on: bit(0),
                    paused: bit(1),
                    policy_allows: bit(2),
                    rule_allows: bit(3),
                    has_placeholders: bit(4),
                    live: bit(5),
                    broadcast: bit(6),
                    command: if bit(7) { "df -h" } else { "rm -rf /" },
                    allow: &allow,
                    depth,
                    budget_left: bit(8),
                };
                let all = bit(0)
                    && !bit(1)
                    && bit(2)
                    && bit(3)
                    && !bit(4)
                    && !bit(5)
                    && !bit(6)
                    && bit(7)
                    && bit(8)
                    && depth < MAX_AUTO_CHAIN;
                let result = gate(&inputs);
                assert_eq!(result == Gate::Run, all, "{inputs:?}");
                // Never without asking on a live host, in a broadcast or with values.
                if inputs.live || inputs.broadcast || inputs.has_placeholders {
                    assert_ne!(result, Gate::Run, "{inputs:?}");
                }
            }
        }
    }

    #[test]
    fn the_first_failing_condition_is_the_reason() {
        let allow = vec!["uptime".to_owned()];
        let base = Inputs {
            global_on: true,
            paused: false,
            policy_allows: true,
            rule_allows: true,
            has_placeholders: false,
            command: "uptime",
            allow: &allow,
            live: false,
            broadcast: false,
            depth: 0,
            budget_left: true,
        };
        assert_eq!(gate(&base), Gate::Run);
        let ask = |inputs: Inputs<'_>| match gate(&inputs) {
            Gate::Ask(why) => why,
            Gate::Run => panic!("ran: {inputs:?}"),
        };
        assert_eq!(
            ask(Inputs {
                rule_allows: false,
                global_on: false,
                ..base
            }),
            Why::NotInRule
        );
        assert_eq!(
            ask(Inputs {
                paused: true,
                ..base
            }),
            Why::Paused
        );
        assert_eq!(ask(Inputs { live: true, ..base }), Why::Live);
        assert_eq!(ask(Inputs { depth: 2, ..base }), Why::Chain);
        assert_eq!(
            ask(Inputs {
                budget_left: false,
                ..base
            }),
            Why::Budget
        );
        for why in [
            Why::Off,
            Why::Paused,
            Why::Policy,
            Why::NotInRule,
            Why::Placeholders,
            Why::NotAllowed,
            Why::Live,
            Why::Broadcast,
            Why::Chain,
            Why::Budget,
        ] {
            assert!(!why.message().is_empty());
        }
    }

    #[test]
    fn allowed_is_word_for_word() {
        let allow = vec!["df -h".to_owned(), " uptime ".to_owned()];
        assert!(allowed("df -h", &allow));
        assert!(allowed("df -h ", &allow));
        assert!(allowed("uptime", &allow));
        assert!(!allowed("df  -h", &allow));
        assert!(!allowed("DF -h", &allow));
        assert!(!allowed("df -h; rm x", &allow));
        assert!(!allowed("", &[String::new()]));
        let with = vec!["df -h{{x}}".to_owned()];
        assert!(!allowed("df -h{{x}}", &with));
    }

    #[test]
    fn the_gate_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("gate.rs"));
    }
}
