// SPDX-License-Identifier: GPL-3.0-or-later
//! The rules of the module registry.

use patina_docks::*;
use patina_ids::{CommandId, DockId, ModuleId, MsgRef, PaneKind, Right, ViewId};
use patina_modules::*;
use patina_when::When;
use std::sync::{Arc, Mutex};

fn id(s: &str) -> ModuleId {
    ModuleId(s.into())
}

fn bar_item(i: &str, bar: Bar, on: bool) -> BarItem {
    BarItem {
        id: i.into(),
        bar,
        title: MsgRef::new("t"),
        applies: When::always(),
        default_on: on,
        order: 0,
        content: ItemContent::Text(MsgRef::new("t")),
    }
}

fn module(name: &str, kind: Kind, needs: &[&str], on: bool) -> ModuleManifest {
    ModuleManifest {
        id: id(name),
        title: MsgRef::new("title"),
        summary: MsgRef::new("summary"),
        default_on: on,
        contributes: Contributions {
            status_items: vec![bar_item("state", Bar::StatusBar, true)],
            ..Default::default()
        },
        needs: needs.iter().map(|n| id(n)).collect(),
        kind,
    }
}

fn builtin(name: &str, needs: &[&str], on: bool) -> ModuleManifest {
    module(name, Kind::Builtin, needs, on)
}

fn open() -> Registry {
    Registry::new(Box::new(|_, _| true))
}

/// A plugin that asks for several dock points.
fn greedy_plugin() -> ModuleManifest {
    let mut m = module("plugin.alarm", Kind::Plugin, &[], false);
    m.contributes.views = vec![SidebarView {
        id: ViewId("plugin.alarm.list".into()),
        title: MsgRef::new("list"),
        icon: None,
        default_dock: DockId::LEFT,
        min_width: 200.0,
    }];
    m.contributes.pane_types = vec![PaneType {
        kind: PaneKind("plugin.alarm.board".into()),
        title: MsgRef::new("board"),
        embeds_terminal: false,
        opens_with: None,
    }];
    m.contributes.commands = vec![Command {
        id: CommandId("plugin.alarm.open".into()),
        owner: id("plugin.alarm"),
        title: MsgRef::new("open"),
        category: "alarm",
        when: When::always(),
        right: None,
    }];
    m
}

#[test]
fn add_refuses_bad_ids_and_wrong_kinds() {
    let mut r = open();
    for (bad, kind) in [
        ("Ai", Kind::Builtin),
        ("", Kind::Builtin),
        ("plugin", Kind::Builtin),
        ("plugin.x", Kind::Builtin), // a built-in must not look like a plugin
        ("alarm", Kind::Plugin),     // a plugin must say so
        ("plugin.", Kind::Plugin),
        ("plugin", Kind::Plugin),
    ] {
        assert!(
            matches!(
                r.add(module(bad, kind, &[], false)),
                Err(ModuleError::BadId(_))
            ),
            "{bad}"
        );
    }
    assert_eq!(r.modules().count(), 0);
}

#[test]
fn add_refuses_a_taken_or_overlapping_id() {
    let mut r = open();
    r.add(builtin("files", &[], true)).unwrap();
    assert!(matches!(
        r.add(builtin("files", &[], true)),
        Err(ModuleError::IdTaken(_))
    ));
    // `files.extra` would own ids that `files` owns
    assert!(matches!(
        r.add(builtin("files.extra", &[], true)),
        Err(ModuleError::IdTaken(_))
    ));
    r.add(builtin("filesystem", &[], true)).unwrap(); // a longer word is not a dotted prefix
    r.add(module("plugin.a", Kind::Plugin, &[], false)).unwrap();
    assert!(matches!(
        r.add(module("plugin.a.b", Kind::Plugin, &[], false)),
        Err(ModuleError::IdTaken(_))
    ));
}

#[test]
fn add_refuses_invalid_contributions_and_texts() {
    let mut r = open();
    let mut m = builtin("files", &[], true);
    m.contributes.status_items[0].id = "Bad Id".into();
    assert!(matches!(r.add(m), Err(ModuleError::Invalid(_))));
    let mut m = builtin("files", &[], true);
    m.title = MsgRef::new("Files and folders");
    assert!(matches!(r.add(m), Err(ModuleError::BadManifest(_))));
    let mut m = builtin("files", &["a", "a"], true);
    m.needs.push(id("B C"));
    assert!(matches!(r.add(m), Err(ModuleError::BadManifest(_))));
    assert!(r.add(builtin("files", &[], true)).is_ok());
}

#[test]
fn cycles_are_refused_at_add() {
    let mut r = open();
    assert!(matches!(
        r.add(builtin("a", &["a"], false)),
        Err(ModuleError::Cycle(_))
    ));
    r.add(builtin("a", &["b"], false)).unwrap(); // a forward reference is fine
    r.add(builtin("b", &["c"], false)).unwrap();
    match r.add(builtin("c", &["a"], false)) {
        Err(ModuleError::Cycle(p)) => assert_eq!(p, vec![id("c"), id("a"), id("b"), id("c")]),
        other => panic!("{other:?}"),
    }
    assert!(r.manifest(&id("c")).is_none());
    r.add(builtin("c", &[], false)).unwrap();
}

#[test]
fn switching_on_needs_the_needs_on() {
    let mut r = open();
    r.add(builtin("base", &[], false)).unwrap();
    r.add(builtin("top", &["base"], false)).unwrap();
    r.add(builtin("lost", &["nowhere"], false)).unwrap();
    assert_eq!(
        r.set_enabled(&id("top"), true),
        Err(ModuleError::NeedsOff(vec![id("base")]))
    );
    assert!(!r.is_enabled(&id("top")));
    assert_eq!(
        r.set_enabled(&id("lost"), true),
        Err(ModuleError::MissingNeed {
            module: id("lost"),
            need: id("nowhere")
        })
    );
    assert_eq!(
        r.set_enabled(&id("nope"), true),
        Err(ModuleError::Unknown(id("nope")))
    );
    r.set_enabled(&id("base"), true).unwrap();
    let s = r.set_enabled(&id("top"), true).unwrap();
    assert_eq!(s.switched, vec![id("top")]);
    assert_eq!(s.diff.added.len(), 1);
    // already on: nothing happens
    assert_eq!(
        r.set_enabled(&id("top"), true).unwrap(),
        Switched::default()
    );
}

#[test]
fn switching_off_switches_dependants_off_and_reports_them() {
    let mut r = open();
    r.add(builtin("base", &[], false)).unwrap();
    r.add(builtin("mid", &["base"], false)).unwrap();
    r.add(builtin("top", &["mid"], false)).unwrap();
    r.add(builtin("other", &["base"], false)).unwrap();
    r.add(builtin("alone", &[], false)).unwrap();
    for m in ["base", "mid", "top", "other", "alone"] {
        r.set_enabled(&id(m), true).unwrap();
    }
    assert_eq!(
        r.dependants(&id("base")),
        vec![id("mid"), id("other"), id("top")]
    );
    let s = r.set_enabled(&id("base"), false).unwrap();
    // dependants first, deepest first, the module itself last
    assert_eq!(
        s.switched,
        vec![id("top"), id("mid"), id("other"), id("base")]
    );
    assert_eq!(s.diff.removed.len(), 4);
    assert!(s.diff.added.is_empty());
    assert!(r.is_enabled(&id("alone")));
    for m in ["base", "mid", "top", "other"] {
        assert!(!r.is_enabled(&id(m)), "{m}");
    }
    // the dependants stay registered and can come back when the need does
    r.set_enabled(&id("base"), true).unwrap();
    r.set_enabled(&id("mid"), true).unwrap();
}

#[test]
fn a_module_that_is_off_adds_nothing() {
    let mut r = open();
    let mut m = builtin("ai", &[], true);
    m.contributes.top_items = vec![bar_item("count", Bar::TopBar, true)];
    r.add(m).unwrap();
    assert_eq!(r.active(), ActiveContributions::default());
    r.set_enabled(&id("ai"), true).unwrap();
    assert_eq!(r.active().status_items.len(), 1);
    assert_eq!(r.active().top_items.len(), 1);
    r.set_enabled(&id("ai"), false).unwrap();
    assert_eq!(r.active(), ActiveContributions::default());
}

#[test]
fn enable_defaults_follows_the_needs_and_skips_plugins() {
    let mut r = open();
    r.add(builtin("z-top", &["a-base"], true)).unwrap();
    r.add(builtin("a-base", &[], true)).unwrap();
    r.add(builtin("manual", &[], false)).unwrap();
    r.add(builtin("needs-manual", &["manual"], true)).unwrap();
    r.add(builtin("lost", &["nowhere"], true)).unwrap();
    let mut p = module("plugin.p", Kind::Plugin, &[], true); // default_on is ignored for a plugin
    p.default_on = true;
    r.add(p).unwrap();
    let s = r.enable_defaults();
    assert_eq!(s.switched, vec![id("a-base"), id("z-top")]);
    assert_eq!(s.diff.added.len(), 2);
    assert!(
        !r.is_enabled(&id("plugin.p"))
            && !r.is_enabled(&id("lost"))
            && !r.is_enabled(&id("needs-manual"))
    );
    assert!(r.enable_defaults().switched.is_empty());
}

#[test]
fn the_diff_names_the_added_and_removed_items() {
    let mut r = open();
    r.add(builtin("a", &[], false)).unwrap();
    r.add(builtin("b", &[], false)).unwrap();
    let s = r.set_enabled(&id("a"), true).unwrap();
    assert_eq!(
        s.diff,
        ActiveDiff {
            added: vec![ContribKey {
                point: DockPoint::StatusBar,
                owner: id("a"),
                id: "state".into()
            }],
            removed: vec![]
        }
    );
    r.set_enabled(&id("b"), true).unwrap();
    let s = r.set_enabled(&id("a"), false).unwrap();
    assert!(s.diff.added.is_empty());
    assert_eq!(s.diff.removed[0].owner, id("a"));
    assert_eq!(s.diff.removed.len(), 1);
    assert!(r.refresh().is_empty());
}

#[test]
fn remove_switches_off_and_forgets() {
    let mut r = open();
    r.add(builtin("base", &[], false)).unwrap();
    r.add(builtin("top", &["base"], false)).unwrap();
    r.set_enabled(&id("base"), true).unwrap();
    r.set_enabled(&id("top"), true).unwrap();
    let s = r.remove(&id("base")).unwrap();
    assert_eq!(s.switched, vec![id("top"), id("base")]);
    assert_eq!(s.diff.removed.len(), 2);
    assert!(r.manifest(&id("base")).is_none() && r.manifest(&id("top")).is_some());
    assert_eq!(r.remove(&id("base")), Err(ModuleError::Unknown(id("base"))));
    // its id is free again
    r.add(builtin("base", &[], false)).unwrap();
}

#[test]
fn a_plugin_gets_only_the_dock_points_its_rights_allow() {
    let granted: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec!["dock.sidebar".into()]));
    let g = granted.clone();
    let mut r = Registry::new(Box::new(move |owner: &ModuleId, right: &Right| {
        owner.as_str() == "plugin.alarm" && g.lock().unwrap().iter().any(|x| x == right.as_str())
    }));
    r.add(greedy_plugin()).unwrap();
    r.set_enabled(&id("plugin.alarm"), true).unwrap();
    let a = r.active();
    assert_eq!(a.views.len(), 1);
    assert!(a.pane_types.is_empty() && a.commands.is_empty() && a.status_items.is_empty());
    assert_eq!(
        a.denied,
        vec![
            (id("plugin.alarm"), DockPoint::Pane),
            (id("plugin.alarm"), DockPoint::Command),
            (id("plugin.alarm"), DockPoint::StatusBar),
        ]
    );
    // the user grants one more right: refresh shows exactly that
    granted.lock().unwrap().push("dock.command".into());
    let d = r.refresh();
    assert_eq!(d.added.len(), 1);
    assert_eq!(d.added[0].point, DockPoint::Command);
    assert!(d.removed.is_empty());
    // and takes the first one back
    granted.lock().unwrap().remove(0);
    let d = r.refresh();
    assert_eq!(d.removed.len(), 1);
    assert_eq!(d.removed[0].point, DockPoint::Sidebar);
}

#[test]
fn a_plugin_without_rights_adds_nothing_and_a_builtin_needs_none() {
    let mut r = Registry::new(Box::new(|_, _| false));
    r.add(greedy_plugin()).unwrap();
    r.add(builtin("files", &[], true)).unwrap();
    r.enable_defaults();
    r.set_enabled(&id("plugin.alarm"), true).unwrap();
    let a = r.active();
    assert_eq!(a.denied.len(), 4);
    assert!(a.views.is_empty() && a.commands.is_empty());
    assert_eq!(a.status_items.len(), 1); // the built-in module's
    assert_eq!(a.status_items[0].owner, id("files"));
}

#[test]
fn a_plugin_cannot_claim_ids_of_others() {
    let mut r = open();
    let mut m = greedy_plugin();
    m.contributes.views[0].id = ViewId("files.tree".into());
    assert!(matches!(r.add(m), Err(ModuleError::Invalid(_))));
    let mut m = greedy_plugin();
    m.contributes.commands[0].id = CommandId("pane.split.right".into());
    assert!(matches!(r.add(m), Err(ModuleError::Invalid(_))));
    // `plugin.alarm2` is not `plugin.alarm`
    let mut m = greedy_plugin();
    m.contributes.pane_types[0].kind = PaneKind("plugin.alarm2.board".into());
    assert!(matches!(r.add(m), Err(ModuleError::Invalid(_))));
}

#[test]
fn active_is_the_same_whatever_the_order_of_switching() {
    let build = |order: &[&str]| {
        let mut r = open();
        for n in ["m1", "m2", "m3"] {
            r.add(builtin(n, &[], false)).unwrap();
        }
        for n in order {
            r.set_enabled(&id(n), true).unwrap();
        }
        r.active()
    };
    assert_eq!(build(&["m1", "m2", "m3"]), build(&["m3", "m1", "m2"]));
}
