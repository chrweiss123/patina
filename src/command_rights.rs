// SPDX-License-Identifier: GPL-3.0-or-later
//! Who may run a command: the rights engine (`rights_app.rs`) decides for every caller.
//!
//! * A plugin, a Lua script, the AI, a script or a remote party ([`CommandRights`]) is asked
//!   through the engine: `Allow` runs the command, `Ask` puts the question card in front of the
//!   user and the command is refused until it is answered (the caller tries again), `Deny` and
//!   every caller that cannot be asked are refused. Every check is logged (names only).
//! * The user is never asked, but the policy still wins ([`user_may`]): a right the system
//!   policy denies is closed to the user as well (`deny`, an `only` list that allows nothing).
//!   `commands.invoke` is no bar for the user: it is the plugin-facing right to run commands by
//!   name, so that a policy line against plugins cannot take the menus away.
//! * A lock or a `never` list does not stop the user: a lock only makes the user's answers not
//!   count for others, and `never` names resources, which a command does not carry.

use patina_commands::{Caller, RightCheck};
use patina_ids::Right;
use patina_rights::{Request, Subject};

use crate::rights_app::{self, Verdict};

/// The right that lets a plugin run commands by name.
const INVOKE: &str = "commands.invoke";

/// The engine subject of a command caller. The AI is the agent of the AI page and a script is
/// named like the scripts of the secrets (`rights_app::script_subject`), so that the answers on
/// the Rights page apply to the commands too.
pub fn subject_of(caller: &Caller) -> Subject {
    match caller {
        Caller::Ai => rights_app::agent_subject(),
        Caller::Script(name) => rights_app::script_subject(Some(name)),
        other => patina_modules::subject_of(other),
    }
}

/// The rights check for the callers of a command, over the one engine of the app.
#[derive(Clone, Copy, Debug, Default)]
pub struct CommandRights;

impl RightCheck for CommandRights {
    fn allowed(&self, caller: &Caller, right: &Right) -> bool {
        if caller.is_user() {
            return user_may(right);
        }
        let request = Request {
            subject: subject_of(caller),
            right: right.clone(),
            resource: None,
            why: None,
        };
        matches!(rights_app::request(&request), Verdict::Allow)
    }
}

/// Whether the policy leaves the right open to the user (not logged, nothing is asked).
pub fn user_may(right: &Right) -> bool {
    right.as_str() == INVOKE || rights_app::may_ever(right.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{set_policy_for_test, Policy};
    use crate::rights_app::{self, Answer};
    use patina_ids::PluginId;
    use patina_rights::Scope;

    fn right(text: &str) -> Right {
        Right::parse(text).unwrap()
    }

    fn plugin() -> Caller {
        Caller::Plugin(PluginId("rights-test".to_owned()))
    }

    #[test]
    fn the_user_is_not_asked_but_the_policy_still_wins() {
        set_policy_for_test(Policy::unrestricted());
        let check = CommandRights;
        assert!(check.allowed(&Caller::User, &right("clipboard.history")));
        assert!(
            !rights_app::asking(),
            "the user's commands raise no question"
        );
        // A right the policy denies is closed to the user too.
        set_policy_for_test(Policy::denying(&["clipboard.history"]));
        assert!(!check.allowed(&Caller::User, &right("clipboard.history")));
        assert!(check.allowed(&Caller::User, &right("clipboard.write")));
        // `commands.invoke` is the plugins' right: a policy against it keeps the menus working.
        set_policy_for_test(Policy::denying(&["commands.invoke"]));
        assert!(check.allowed(&Caller::User, &right("commands.invoke")));
        assert!(!check.allowed(&plugin(), &right("commands.invoke")));
        set_policy_for_test(Policy::unrestricted());
    }

    #[test]
    fn a_plugin_is_asked_once_and_refused_until_the_user_answers() {
        set_policy_for_test(Policy::unrestricted());
        let check = CommandRights;
        assert!(!check.allowed(&plugin(), &right("commands.invoke")));
        let (asked, _, _) = rights_app::front().expect("the question card is queued");
        rights_app::answer(asked.id, Answer::Allow(Scope::Session)).unwrap();
        assert!(check.allowed(&plugin(), &right("commands.invoke")));
        // A policy that denies the right beats the answer that was given.
        set_policy_for_test(Policy::denying(&["commands.invoke"]));
        assert!(!check.allowed(&plugin(), &right("commands.invoke")));
        set_policy_for_test(Policy::unrestricted());
    }

    #[test]
    fn callers_that_nobody_can_ask_are_refused() {
        set_policy_for_test(Policy::unrestricted());
        let check = CommandRights;
        for caller in [Caller::Ai, Caller::Script("job".to_owned())] {
            assert!(
                !check.allowed(&caller, &right("clipboard.history")),
                "{caller:?}: a right that is for the user only"
            );
        }
    }
}
