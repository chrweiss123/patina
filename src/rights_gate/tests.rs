// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::sync::Mutex;

/// An engine that answers from a table and remembers what it was asked.
#[derive(Default)]
struct Fixed {
    answers: Mutex<BTreeMap<String, Gate>>,
    asked: Mutex<Vec<(String, Option<String>)>>,
    granted: Mutex<Vec<(String, Option<String>)>>,
    revoked: Mutex<Vec<(String, Option<String>)>>,
}

impl Engine for Fixed {
    fn check(&self, _: &Subject, right: &str, resource: Option<&str>) -> Gate {
        self.asked
            .lock()
            .unwrap()
            .push((right.to_owned(), resource.map(str::to_owned)));
        self.answers
            .lock()
            .unwrap()
            .get(right)
            .cloned()
            .unwrap_or(Gate::Allow)
    }
    fn permits(&self, _: &Subject, right: &str) -> bool {
        self.answers
            .lock()
            .unwrap()
            .get(right)
            .is_none_or(|g| *g == Gate::Allow)
    }
    fn open(&self, right: &str) -> bool {
        self.answers
            .lock()
            .unwrap()
            .get(right)
            .is_none_or(|g| *g == Gate::Allow)
    }
    fn grant_session(&self, _: &Subject, right: &str, resource: Option<&str>) {
        self.granted
            .lock()
            .unwrap()
            .push((right.to_owned(), resource.map(str::to_owned)));
    }
    fn revoke(&self, _: &Subject, right: &str, resource: Option<&str>) {
        self.revoked
            .lock()
            .unwrap()
            .push((right.to_owned(), resource.map(str::to_owned)));
    }
}

fn id() -> PluginId {
    PluginId("alarm-list".to_owned())
}

fn right(name: &str) -> Right {
    Right(name.to_owned())
}

fn consent(rights: &[&str]) -> Consented {
    Consented {
        lua: false,
        rights: rights.iter().map(|r| (*r).to_owned()).collect(),
        targets: [("api".to_owned(), "alarms.example.com:443".to_owned())].into(),
        commands: ["hosts.connect".to_owned()].into(),
    }
}

fn gate(rights: &[&str]) -> (AppGate, Arc<Fixed>) {
    let engine = Arc::new(Fixed::default());
    let gate = AppGate::new(engine.clone());
    gate.set(&id(), consent(rights));
    (gate, engine)
}

#[test]
fn what_the_user_did_not_grant_is_refused_without_a_question() {
    let (gate, engine) = gate(&["store"]);
    assert_eq!(gate.check(&id(), &right("store"), None), Gate::Allow);
    for name in ["clipboard.write", "dock.sidebar", "net.fetch", "pane.send"] {
        assert!(
            matches!(gate.check(&id(), &right(name), None), Gate::Deny(_)),
            "{name}"
        );
    }
    // Only the granted right reached the engine.
    assert_eq!(
        *engine.asked.lock().unwrap(),
        vec![("store.use".to_owned(), None)]
    );
    // A plugin that is not loaded gets nothing.
    let other = PluginId("other".to_owned());
    assert!(matches!(
        gate.check(&other, &right("store"), None),
        Gate::Deny(_)
    ));
}

#[test]
fn the_names_of_the_host_are_mapped_to_the_catalogue() {
    for (host, engine) in [
        ("store", Some("store.use")),
        ("ui.toast", Some("notify.toast")),
        ("commands.run", Some("commands.invoke")),
        ("secrets.use", Some("net.token")),
        ("pane.cwd", Some("pane.host")),
        ("pane.read", Some("pane.read")),
        ("dock.sidebar", Some("dock.sidebar")),
        ("events.block.finished", Some("events.block")),
        ("events.title.changed", Some("events.pane")),
        ("events.custom", Some("events.custom")),
        ("log", None),
        ("timer", None),
        ("settings", None),
        ("events.publish", Some("data.channel.publish")),
        ("dock.refresh", None),
    ] {
        assert_eq!(engine_right(host).as_deref(), engine, "{host}");
    }
}

#[test]
fn a_family_covers_its_kinds() {
    let (gate, _) = gate(&["events.block", "events.custom"]);
    assert_eq!(
        gate.check(&id(), &right("events.block.finished"), None),
        Gate::Allow
    );
    assert_eq!(
        gate.check(&id(), &right("events.custom"), None),
        Gate::Allow
    );
    assert!(matches!(
        gate.check(&id(), &right("events.cwd.changed"), None),
        Gate::Deny(_)
    ));
}

#[test]
fn only_an_approved_target_is_reached_and_the_engine_sees_the_server() {
    let (gate, engine) = gate(&["net.fetch"]);
    assert_eq!(
        gate.check(&id(), &right("net.fetch"), Some("api")),
        Gate::Allow
    );
    assert!(matches!(
        gate.check(&id(), &right("net.fetch"), Some("other")),
        Gate::Deny(_)
    ));
    assert!(matches!(
        gate.check(&id(), &right("net.fetch"), None),
        Gate::Deny(_)
    ));
    assert_eq!(
        *engine.asked.lock().unwrap(),
        vec![(
            "net.fetch".to_owned(),
            Some("alarms.example.com:443".to_owned())
        )]
    );
}

#[test]
fn the_engine_can_ask_or_refuse_after_the_consent() {
    let (gate, engine) = gate(&["pane.send", "dock.sidebar", "secrets.use"]);
    engine
        .answers
        .lock()
        .unwrap()
        .insert("pane.send".to_owned(), Gate::Ask);
    engine
        .answers
        .lock()
        .unwrap()
        .insert("net.token".to_owned(), Gate::Deny("policy".to_owned()));
    assert_eq!(gate.check(&id(), &right("pane.send"), Some("3")), Gate::Ask);
    assert_eq!(
        gate.check(&id(), &right("secrets.use"), Some("token")),
        Gate::Deny("policy".to_owned())
    );
    assert_eq!(gate.check(&id(), &right("dock.sidebar"), None), Gate::Allow);
}

#[test]
fn the_consent_becomes_session_grants_but_never_for_sending_text() {
    let (gate, engine) = gate(&["store", "pane.send", "net.fetch", "log", "events.block"]);
    let granted = engine.granted.lock().unwrap().clone();
    assert!(granted.contains(&("store.use".to_owned(), None)));
    assert!(granted.contains(&("events.block".to_owned(), None)));
    assert!(granted.contains(&(
        "net.fetch".to_owned(),
        Some("alarms.example.com:443".to_owned())
    )));
    // `log` has no engine right; `pane.send` stays "ask each time".
    assert!(granted.iter().all(|(r, _)| r != "pane.send" && r != "log"));
    // A new consent takes the old grants back first.
    gate.set(&id(), consent(&["log"]));
    let revoked = engine.revoked.lock().unwrap().clone();
    assert!(revoked.contains(&("store.use".to_owned(), None)));
    assert!(matches!(
        gate.check(&id(), &right("store"), None),
        Gate::Deny(_)
    ));
    gate.forget(&id());
    assert!(matches!(
        gate.check(&id(), &right("log"), None),
        Gate::Deny(_)
    ));
}

mod with_the_real_engine {
    use super::*;
    use crate::policy::Policy;

    fn real() -> (AppGate, PluginId) {
        let gate = AppGate::new(Arc::new(RightsApp));
        (gate, id())
    }

    #[test]
    fn granted_at_install_means_no_question_for_a_dock_point() {
        crate::policy::set_policy_for_test(Policy::unrestricted());
        let (gate, plugin) = real();
        gate.set(&plugin, consent(&["dock.sidebar", "exec.run"]));
        assert_eq!(
            gate.check(&plugin, &right("dock.sidebar"), None),
            Gate::Allow
        );
        assert!(!rights_app::asking());
        // Never granted to plugins (and not in plugin.toml either).
        assert!(matches!(
            gate.check(&plugin, &right("exec.run"), None),
            Gate::Deny(_)
        ));
    }

    #[test]
    fn the_policy_applies_to_what_the_user_granted() {
        crate::policy::set_text_for_test(
            "version = 3\n[rights]\nonly = [\"net.fetch=api.example.com:443\"]\n",
        );
        let (gate, plugin) = real();
        gate.set(&plugin, consent(&["net.fetch"]));
        let verdict = gate.check(&plugin, &right("net.fetch"), Some("api"));
        assert!(matches!(verdict, Gate::Deny(_)), "{verdict:?}");
    }

    #[test]
    fn what_is_delivered_without_a_call_stops_when_the_policy_or_the_user_says_so() {
        crate::policy::set_policy_for_test(Policy::unrestricted());
        let (gate, plugin) = real();
        gate.set(&plugin, consent(&["events.output", "pane.read", "log"]));
        for right in ["events.output", "events.output.bytes", "pane.read", "log"] {
            assert!(gate.granted(&plugin, right), "{right}");
        }
        assert!(
            !rights_app::asking(),
            "asking is for calls, not for delivery"
        );
        // The user takes the answer back on the Rights page.
        rights_app::revoke(
            &patina_rights::Who::Subject(Subject::Plugin(plugin.clone())),
            &Right("pane.read".to_owned()),
            None,
        );
        assert!(!gate.granted(&plugin, "pane.read"));
        assert!(gate.granted(&plugin, "events.output"));
        // The policy forbids a right the user granted at install.
        crate::policy::set_policy_for_test(Policy::denying(&["events.output"]));
        assert!(!gate.granted(&plugin, "events.output"));
        assert!(!gate.granted(&plugin, "events.output.bytes"));
        // What the consent never covered stays out.
        crate::policy::set_policy_for_test(Policy::unrestricted());
        assert!(!gate.granted(&plugin, "events.pane"));
    }

    #[test]
    fn sending_text_is_asked_at_every_use() {
        crate::policy::set_policy_for_test(Policy::unrestricted());
        let (gate, plugin) = real();
        gate.set(&plugin, consent(&["pane.send"]));
        assert_eq!(
            gate.check(&plugin, &right("pane.send"), Some("1")),
            Gate::Ask
        );
        assert!(rights_app::asking());
    }
}

#[test]
fn publishing_an_event_asks_the_engine_so_the_policy_can_forbid_it() {
    let (gate, engine) = gate(&["events.publish"]);
    assert_eq!(
        gate.check(&id(), &right("events.publish"), None),
        Gate::Allow
    );
    engine.answers.lock().unwrap().insert(
        "data.channel.publish".to_owned(),
        Gate::Deny("policy".to_owned()),
    );
    assert!(matches!(
        gate.check(&id(), &right("events.publish"), None),
        Gate::Deny(_)
    ));
}

#[test]
fn a_patina_command_needs_the_right_and_a_place_on_the_manifest_list() {
    // Without the right: refused, whatever the list says.
    let (g, engine) = gate(&["store"]);
    assert!(matches!(
        g.check(&id(), &right("commands.patina"), Some("hosts.connect")),
        Gate::Deny(_)
    ));
    assert!(!g.granted(&id(), "commands.patina"));
    assert!(
        engine.asked.lock().unwrap().len() <= 1,
        "the engine is not asked"
    );

    // With the right: only the commands of the list, and the engine is not asked (the app
    // puts the card in front of the user).
    let (g, engine) = gate(&["commands.patina"]);
    assert_eq!(
        g.check(&id(), &right("commands.patina"), Some("hosts.connect")),
        Gate::Allow
    );
    for other in [Some("tab.new"), Some("plugin.alarm-list.x"), None] {
        assert!(
            matches!(
                g.check(&id(), &right("commands.patina"), other),
                Gate::Deny(_)
            ),
            "{other:?}"
        );
    }
    assert!(engine.asked.lock().unwrap().is_empty());
    // No standing grant of the session is made for it: the app asks at every run.
    assert!(engine
        .granted
        .lock()
        .unwrap()
        .iter()
        .all(|(right, _)| right != "commands.patina"));
}

#[test]
fn the_policy_closes_commands_patina_at_the_gate() {
    let (g, engine) = gate(&["commands.patina"]);
    engine.answers.lock().unwrap().insert(
        "commands.patina".to_owned(),
        Gate::Deny("policy".to_owned()),
    );
    assert!(matches!(
        g.check(&id(), &right("commands.patina"), Some("hosts.connect")),
        Gate::Deny(_)
    ));
    assert!(!g.granted(&id(), "commands.patina"));
}
