// SPDX-License-Identifier: GPL-3.0-or-later
//! Attacks on the engine found in the security review of 3.0 (docs/security-review-3.md): each
//! test fails when its defence is missing.

use patina_ids::{PluginId, Right};
use patina_rights::*;

fn right(s: &str) -> Right {
    Right(s.to_owned())
}
fn plugin(n: &str) -> Subject {
    Subject::Plugin(PluginId(n.to_owned()))
}
fn pat(s: &str) -> RightPattern {
    RightPattern::parse(s).unwrap()
}
fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}
fn allow(scope: Scope) -> Grant {
    Grant {
        level: Level::Allow,
        scope,
        until: None,
    }
}

#[test]
fn a_never_entry_without_a_port_also_blocks_the_name_with_a_port() {
    let mut e = Engine::new();
    e.load_policy(Policy {
        never: vec![(pat("net.fetch"), list(&["evil.example", "*.bad.example"]))],
        ..Policy::default()
    });
    e.grant_with(
        Who::Subject(plugin("p")),
        &right("net.fetch"),
        None,
        allow(Scope::Always),
    )
    .unwrap();
    for host in [
        "evil.example",
        "evil.example:443",
        "EVIL.example:8443",
        "a.bad.example:443",
    ] {
        let d = e.decide(&Request::new(plugin("p"), "net.fetch").on(host));
        assert_eq!(d, Decision::Deny(Reason::ResourceForbidden), "{host}");
    }
    let ok = e.decide(&Request::new(plugin("p"), "net.fetch").on("good.example:443"));
    assert_eq!(ok, Decision::Allow);
}

#[test]
fn an_only_entry_stays_exact_about_the_port() {
    let mut e = Engine::new();
    e.load_policy(Policy {
        only: vec![(pat("net.fetch"), list(&["api.example:443"]))],
        ..Policy::default()
    });
    e.grant_with(
        Who::Kind(SubjectKind::Plugin),
        &right("net.fetch"),
        None,
        allow(Scope::Always),
    )
    .unwrap();
    let on = |h: &str| e.decide(&Request::new(plugin("p"), "net.fetch").on(h));
    assert_eq!(on("api.example:443"), Decision::Allow);
    assert_eq!(
        on("api.example:8443"),
        Decision::Deny(Reason::ResourceNotAllowed)
    );
    assert_eq!(
        on("api.example"),
        Decision::Deny(Reason::ResourceNotAllowed)
    );
    assert_eq!(
        on("api.example.evil:443"),
        Decision::Deny(Reason::ResourceNotAllowed)
    );
    assert_eq!(
        e.decide(&Request::new(plugin("p"), "net.fetch")),
        Decision::Deny(Reason::ResourceNotAllowed),
        "no resource, no pass"
    );
}

#[test]
fn a_once_answer_for_one_resource_cannot_be_used_on_another_or_twice() {
    let mut e = Engine::new();
    let who = plugin("p");
    e.grant_with(
        Who::Subject(who.clone()),
        &right("pane.send"),
        Some("5".to_owned()),
        allow(Scope::Once),
    )
    .unwrap();
    let ask =
        |e: &mut Engine, pane: &str| e.check(&Request::new(who.clone(), "pane.send").on(pane), 1);
    assert!(matches!(ask(&mut e, "6"), Decision::Ask(_)));
    assert_eq!(ask(&mut e, "5"), Decision::Allow);
    assert!(matches!(ask(&mut e, "5"), Decision::Ask(_)), "used up");
}

#[test]
fn a_lua_script_and_a_wasm_plugin_of_one_id_do_not_share_answers() {
    let mut e = Engine::new();
    e.grant(
        &plugin("p"),
        &right("pane.read"),
        Level::Allow,
        Scope::Always,
    )
    .unwrap();
    let lua = Subject::Lua(PluginId("p".to_owned()));
    assert!(matches!(
        e.decide(&Request::new(lua, "pane.read")),
        Decision::Ask(_)
    ));
    let other = plugin("p2");
    assert!(matches!(
        e.decide(&Request::new(other, "pane.read")),
        Decision::Ask(_)
    ));
}

#[test]
fn what_the_catalogue_never_grants_stays_refused_whatever_is_stored() {
    let mut e = Engine::new();
    let records = vec![
        GrantRecord {
            key: GrantKey {
                who: Who::Subject(plugin("p")),
                right: right("exec.run"),
                resource: None,
            },
            grant: allow(Scope::Always),
        },
        GrantRecord {
            key: GrantKey {
                who: Who::Kind(SubjectKind::Plugin),
                right: right("secrets.export"),
                resource: None,
            },
            grant: allow(Scope::Always),
        },
    ];
    assert_eq!(e.restore_grants(records), 2);
    for r in ["exec.run", "secrets.export"] {
        assert!(matches!(
            e.decide(&Request::new(plugin("p"), r)),
            Decision::Deny(_)
        ));
    }
}

#[test]
fn right_ids_with_tricks_are_refused_as_unknown() {
    let e = Engine::new();
    for r in [
        "NET.FETCH",
        "net.fetch ",
        " net.fetch",
        "net.fetch\0",
        "net..fetch",
        "net.fetch.",
        "net.\u{200b}fetch",
        "net.fetсh", // a Cyrillic letter
        "*",
        "net.*",
        "",
    ] {
        assert_eq!(
            e.decide(&Request::new(plugin("p"), r)),
            Decision::Deny(Reason::UnknownRight),
            "{r:?}"
        );
    }
}

#[test]
fn a_deny_pattern_cannot_be_walked_around_by_an_exact_ceiling_or_a_grant() {
    let mut e = Engine::new();
    e.load_policy(Policy {
        deny: vec![pat("dock.*")],
        ceiling: vec![(pat("dock.sidebar"), Level::Allow)],
        ..Policy::default()
    });
    e.grant(
        &plugin("p"),
        &right("dock.sidebar"),
        Level::Allow,
        Scope::Always,
    )
    .unwrap();
    assert_eq!(
        e.decide(&Request::new(plugin("p"), "dock.sidebar")),
        Decision::Deny(Reason::PolicyDeny)
    );
    assert_eq!(
        e.decide(&Request::new(Subject::User, "dock.sidebar")),
        Decision::Deny(Reason::PolicyDeny),
        "the policy holds for the user too"
    );
}

#[test]
fn a_locked_right_ignores_every_answer_and_is_never_asked() {
    let mut e = Engine::new();
    e.load_policy(Policy {
        lock: vec![pat("pane.*")],
        ..Policy::default()
    });
    assert_eq!(
        e.grant(
            &plugin("p"),
            &right("pane.read"),
            Level::Allow,
            Scope::Session
        ),
        Err(GrantError::Locked)
    );
    // The plugin default is Ask; a locked right must not turn into an open one.
    assert!(!matches!(
        e.decide(&Request::new(plugin("p"), "pane.read")),
        Decision::Allow
    ));
}

#[test]
fn an_answer_that_ended_does_not_count() {
    let mut e = Engine::new();
    e.grant_with(
        Who::Subject(plugin("p")),
        &right("net.token"),
        None,
        Grant {
            level: Level::Allow,
            scope: Scope::Always,
            until: Some(100),
        },
    )
    .unwrap();
    assert_eq!(
        e.check(&Request::new(plugin("p"), "net.token"), 50),
        Decision::Allow
    );
    assert!(matches!(
        e.check(&Request::new(plugin("p"), "net.token"), 100),
        Decision::Ask(_)
    ));
    // Time never runs backwards for the engine: an old clock does not revive the answer.
    assert!(matches!(
        e.check(&Request::new(plugin("p"), "net.token"), 10),
        Decision::Ask(_)
    ));
}

#[test]
fn the_log_never_holds_the_text_of_a_command_or_a_reason() {
    let mut e = Engine::new();
    e.grant(
        &plugin("p"),
        &right("commands.invoke"),
        Level::Allow,
        Scope::Always,
    )
    .unwrap();
    let r = Request::new(plugin("p"), "commands.invoke")
        .on("a-secret-looking-resource")
        .because("password is hunter2");
    e.check(&r, 1);
    let dump = format!("{:?}", e.log());
    assert!(!dump.contains("hunter2"));
}

#[test]
fn a_once_answer_without_a_resource_is_not_a_pass_for_every_resource() {
    let mut e = Engine::new();
    let who = plugin("p");
    e.grant_with(
        Who::Subject(who.clone()),
        &right("pane.send"),
        None,
        allow(Scope::Once),
    )
    .unwrap();
    assert!(
        matches!(
            e.check(&Request::new(who.clone(), "pane.send").on("5"), 1),
            Decision::Ask(_)
        ),
        "a question that named a pane is not answered by one that named none"
    );
    // It still answers the question that named no resource, once.
    assert_eq!(
        e.check(&Request::new(who.clone(), "pane.send"), 1),
        Decision::Allow
    );
    assert!(matches!(
        e.check(&Request::new(who, "pane.send"), 1),
        Decision::Ask(_)
    ));
}
