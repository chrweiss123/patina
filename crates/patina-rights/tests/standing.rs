// SPDX-License-Identifier: GPL-3.0-or-later
//! Levels the app keeps elsewhere, laid over the engine for one call (`decide_with`,
//! `check_with`): they decide like grants, change nothing, and never beat the policy.

use patina_ids::Right;
use patina_rights::*;

fn right(id: &str) -> Right {
    Right(id.to_owned())
}

fn script() -> Subject {
    Subject::Script {
        name: "deploy.sh".to_owned(),
    }
}

fn level(level: Level, resource: Option<&str>) -> GrantRecord {
    GrantRecord {
        key: GrantKey {
            who: Who::Kind(SubjectKind::Script),
            right: right("secrets.read"),
            resource: resource.map(str::to_owned),
        },
        grant: Grant {
            level,
            scope: Scope::Session,
            until: None,
        },
    }
}

fn ask(name: &str) -> Request {
    Request::new(script(), "secrets.read").on(name)
}

#[test]
fn a_level_laid_over_decides_like_a_grant_and_leaves_nothing_behind() {
    let mut engine = Engine::new();
    // Without a level the default of a script is "ask each", which a script cannot answer.
    assert_eq!(
        engine.decide(&ask("db")),
        Decision::Deny(Reason::NotAskable(Level::AskEach))
    );
    assert_eq!(
        engine.decide_with(&ask("db"), &[level(Level::Allow, None)]),
        Decision::Allow
    );
    assert_eq!(
        engine.decide_with(&ask("db"), &[level(Level::Deny, None)]),
        Decision::Deny(Reason::Denied)
    );
    // The entry's own level is more specific than the global one.
    let both = [level(Level::Allow, None), level(Level::Deny, Some("db"))];
    assert_eq!(
        engine.decide_with(&ask("db"), &both),
        Decision::Deny(Reason::Denied)
    );
    assert_eq!(engine.decide_with(&ask("web"), &both), Decision::Allow);
    // `check_with` logs, and the engine holds no grant afterwards.
    assert_eq!(
        engine.check_with(&ask("db"), 5, &both),
        Decision::Deny(Reason::Denied)
    );
    assert_eq!(engine.log().len(), 1);
    assert_eq!(engine.log()[0].outcome, Outcome::Deny(Reason::Denied));
    assert_eq!(
        engine.decide(&ask("web")),
        Decision::Deny(Reason::NotAskable(Level::AskEach))
    );
    assert!(engine.persistent_grants().is_empty());
}

#[test]
fn a_level_laid_over_keeps_what_the_engine_held_under_the_same_key() {
    let mut engine = Engine::new();
    let held = Grant {
        level: Level::Deny,
        scope: Scope::Session,
        until: None,
    };
    engine
        .grant_with(
            Who::Kind(SubjectKind::Script),
            &right("secrets.read"),
            Some("db".to_owned()),
            held,
        )
        .unwrap();
    assert_eq!(
        engine.check_with(&ask("db"), 1, &[level(Level::Allow, Some("db"))]),
        Decision::Allow
    );
    assert_eq!(
        engine.decide(&ask("db")),
        Decision::Deny(Reason::Denied),
        "the grant of the engine is back"
    );
}

#[test]
fn the_policy_and_the_catalogue_win_over_a_level_laid_over() {
    let mut engine = Engine::new();
    engine.load_policy(Policy {
        only: vec![(
            RightPattern::parse("secrets.read").unwrap(),
            vec!["db".to_owned()],
        )],
        ..Policy::default()
    });
    let open = [level(Level::Allow, None)];
    assert_eq!(engine.decide_with(&ask("db"), &open), Decision::Allow);
    assert_eq!(
        engine.decide_with(&ask("web"), &open),
        Decision::Deny(Reason::ResourceNotAllowed)
    );
    // A locked right: the level counts as if it were no grant (the default of a script).
    engine.load_policy(Policy {
        lock: vec![RightPattern::parse("secrets.read").unwrap()],
        ..Policy::default()
    });
    assert_eq!(
        engine.decide_with(&ask("db"), &open),
        Decision::Deny(Reason::NotAskable(Level::AskEach))
    );
    // A right a kind can never have: the level of the overlay is ignored as well.
    let plugin_level = GrantRecord {
        key: GrantKey {
            who: Who::Kind(SubjectKind::Plugin),
            right: right("exec.run"),
            resource: None,
        },
        grant: Grant {
            level: Level::Allow,
            scope: Scope::Session,
            until: None,
        },
    };
    let request = Request::new(
        Subject::Plugin(patina_ids::PluginId("p".to_owned())),
        "exec.run",
    );
    assert_eq!(
        Engine::new().decide_with(&request, &[plugin_level]),
        Decision::Deny(Reason::Default)
    );
}

#[test]
fn standing_grants_list_session_and_stored_ones_but_not_a_single_use() {
    let mut engine = Engine::new();
    let user = Subject::User;
    engine
        .grant(&user, &right("dock.pane"), Level::Allow, Scope::Always)
        .unwrap();
    engine
        .grant(&user, &right("dock.menu"), Level::Deny, Scope::Session)
        .unwrap();
    engine
        .grant(&user, &right("dock.mark"), Level::Allow, Scope::Once)
        .unwrap();
    let rows = engine.standing_grants();
    let scopes: Vec<(&str, Scope)> = rows
        .iter()
        .map(|r| (r.key.right.as_str(), r.grant.scope))
        .collect();
    assert_eq!(
        scopes,
        [("dock.menu", Scope::Session), ("dock.pane", Scope::Always)]
    );
    assert_eq!(engine.persistent_grants().len(), 1);
}
