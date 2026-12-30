// SPDX-License-Identifier: GPL-3.0-or-later
//! The rights engine behind the plugin host's gate: every import of a plugin (WebAssembly or
//! Lua) asks [`RightsApp`], which asks the one engine of the app (`rights_app.rs`). The answer
//! `Ask` means a card waits for the user; the plugin's call fails with "needs approval" and the
//! plugin tries again after the answer.
//!
//! The 2.x plugin API (3 to 5) does not go through here: its rights are decided as before, and
//! the policy applies to them through `Policy::right_allowed`.

use patina_ids::{PluginId, Right};
use patina_plugin_host::{Gate, RightGate};
use patina_rights::{Request, Subject};

use crate::rights_app::{self, Verdict};

/// The app's implementation of the host's [`RightGate`].
#[derive(Clone, Copy, Debug, Default)]
#[allow(
    dead_code,
    reason = "handed to the plugin host when it asks for a gate"
)]
pub struct RightsApp;

impl RightGate for RightsApp {
    fn check(&self, plugin: &PluginId, right: &Right, resource: Option<&str>) -> Gate {
        let request = Request {
            subject: Subject::Plugin(plugin.clone()),
            right: right.clone(),
            resource: resource.map(str::to_owned),
            why: None,
        };
        match rights_app::request(&request) {
            Verdict::Allow => Gate::Allow,
            Verdict::Deny(reason) => Gate::Deny(rights_app::reason_text(reason)),
            Verdict::Asked(_) => Gate::Ask,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::Policy;
    use crate::rights_app::Answer;
    use patina_rights::Scope;

    fn plugin() -> PluginId {
        PluginId("alarm-list".to_owned())
    }

    fn right(id: &str) -> Right {
        Right(id.to_owned())
    }

    #[test]
    fn the_gate_allows_asks_and_refuses_as_the_engine_does() {
        crate::policy::set_policy_for_test(Policy::unrestricted());
        let gate = RightsApp;
        // A dock point a plugin may use after one answer; `ask` until then.
        assert_eq!(
            gate.check(&plugin(), &right("dock.sidebar"), None),
            Gate::Ask
        );
        let (asked, _, _) = rights_app::front().unwrap();
        rights_app::answer(asked.id, Answer::Allow(Scope::Session)).unwrap();
        assert_eq!(
            gate.check(&plugin(), &right("dock.sidebar"), None),
            Gate::Allow
        );
        // Never granted to plugins.
        assert!(matches!(
            gate.check(&plugin(), &right("exec.run"), None),
            Gate::Deny(text) if !text.is_empty()
        ));
        assert!(matches!(
            gate.check(&plugin(), &right("no.such.right"), None),
            Gate::Deny(_)
        ));
    }

    #[test]
    fn the_policy_refuses_before_anybody_is_asked() {
        crate::policy::set_text_for_test(
            "version = 3\n[rights]\nonly = [\"net.fetch=api.example.com:443\"]\n",
        );
        let gate = RightsApp;
        let other = gate.check(&plugin(), &right("net.fetch"), Some("other.example:443"));
        assert!(matches!(other, Gate::Deny(_)), "{other:?}");
        assert!(!rights_app::asking());
        assert_eq!(
            gate.check(&plugin(), &right("net.fetch"), Some("api.example.com:443")),
            Gate::Ask
        );
    }

    #[test]
    fn it_can_stand_where_the_host_wants_a_gate() {
        let gate: std::sync::Arc<dyn RightGate> = std::sync::Arc::new(RightsApp);
        crate::policy::set_policy_for_test(Policy::strictest());
        assert!(matches!(
            gate.check(&plugin(), &right("plugin.run"), None),
            Gate::Deny(_)
        ));
    }
}
