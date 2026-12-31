// SPDX-License-Identifier: GPL-3.0-or-later
//! The rules of the dock points, through the public interface.

use patina_commands::{Chord, Source};
use patina_docks::*;
use patina_ids::{CommandId, DockId, ModuleId, MsgRef, PaneKind, ViewId};
use patina_settings::{Item, Kind, Value};
use patina_when::{Context, When};

fn owner() -> ModuleId {
    ModuleId("alarm".into())
}

fn item(id: &str, bar: Bar, order: i32, on: bool) -> BarItem {
    BarItem {
        id: id.into(),
        bar,
        title: MsgRef::new("item-title"),
        applies: When::always(),
        default_on: on,
        order,
        content: ItemContent::Text(MsgRef::new("item-text")),
    }
}

fn full() -> Contributions {
    Contributions {
        views: vec![SidebarView {
            id: ViewId("alarm.list".into()),
            title: MsgRef::new("view-list"),
            icon: Some("bell".into()),
            default_dock: DockId::RIGHT,
            min_width: 240.0,
        }],
        pane_types: vec![PaneType {
            kind: PaneKind("alarm.board".into()),
            title: MsgRef::new("board"),
            embeds_terminal: true,
            opens_with: Some(CommandId("alarm.open".into())),
        }],
        header_items: vec![item("host", Bar::PaneHeader, 0, true)],
        footer_items: vec![item("foot", Bar::PaneFooter, 0, false)],
        marks: vec![MarkRule {
            id: "cve".into(),
            pattern: MarkPattern::new("CVE-\\d{4}-\\d+").unwrap(),
            style: MarkStyle {
                color: Some("red".into()),
                fill: Some("red_bg".into()),
                underline: Underline::Dotted,
            },
            hover: Some("cve-card".into()),
            applies: When::always(),
        }],
        hovers: vec![HoverCard {
            id: "cve-card".into(),
            title: MsgRef::new("cve-title"),
            body: vec![Line {
                text: MsgRef::new("cve-body"),
                color: Some("text_muted".into()),
            }],
            buttons: vec![(MsgRef::new("open"), CommandId("alarm.open".into()))],
        }],
        menu: vec![MenuItem {
            id: "open".into(),
            title: MsgRef::new("open"),
            command: CommandId("alarm.open".into()),
            applies: When::always(),
            group: MenuGroup::Tools,
        }],
        commands: vec![Command::new("alarm.open", "alarm", "open", "alarm").unwrap()],
        bindings: vec![Binding::new(
            Chord::parse("ctrl+alt+a").unwrap(),
            CommandId("alarm.open".into()),
            Source::Default,
        )],
        top_items: vec![item("count", Bar::TopBar, 5, true)],
        status_items: vec![item("state", Bar::StatusBar, 0, true)],
        settings: vec![
            Section::new("alarm.main", "alarm", "settings", 10).item(Item::new(
                "alarm.main.limit",
                "limit",
                Kind::Bool,
                Value::Bool(true),
            )),
        ],
    }
}

fn problems(c: &Contributions) -> Vec<Problem> {
    c.validate(&owner())
        .err()
        .unwrap_or_default()
        .into_iter()
        .map(|e| e.problem)
        .collect()
}

#[test]
fn a_complete_contribution_is_valid_and_uses_every_dock_point() {
    let c = full();
    assert_eq!(c.validate(&owner()), Ok(()));
    assert_eq!(c.points(), DockPoint::ALL.to_vec());
    assert_eq!(DockPoint::PaneHeader.right().0, "dock.pane.header");
    assert_eq!(DockPoint::StatusBar.right().0, "dock.statusbar");
}

#[test]
fn global_ids_must_start_with_the_owner() {
    let mut c = full();
    c.views[0].id = ViewId("other.list".into());
    c.pane_types[0].kind = PaneKind("alarmx.board".into()); // a prefix of the letters is not the owner
    c.commands[0].id = CommandId("files.open".into());
    c.bindings[0].command = CommandId("files.open".into()); // a binding runs the owner's commands only
    assert_eq!(
        problems(&c)
            .iter()
            .filter(|p| **p == Problem::NotOwned)
            .count(),
        4
    );
    // the owner's own name alone is fine (the `preview` pane kind of the `preview` module)
    c = full();
    c.pane_types[0].kind = PaneKind("alarm".into());
    assert_eq!(c.validate(&owner()), Ok(()));
}

#[test]
fn a_command_must_name_its_owner() {
    let mut c = full();
    c.commands[0].owner = ModuleId("files".into());
    assert_eq!(problems(&c), vec![Problem::NotOwned]);
}

#[test]
fn ids_must_be_valid() {
    let mut c = full();
    c.header_items[0].id = "Host Name".into();
    c.menu[0].id = "ä".into();
    assert_eq!(problems(&c), vec![Problem::BadId, Problem::BadId]);
}

#[test]
fn duplicate_ids_are_refused_per_owner() {
    let mut c = full();
    // the same id in two bars is one id for the owner
    c.footer_items[0].id = "host".into();
    c.marks.push(c.marks[0].clone());
    c.views.push(c.views[0].clone());
    c.hovers.push(c.hovers[0].clone());
    assert_eq!(
        problems(&c)
            .iter()
            .filter(|p| **p == Problem::Duplicate)
            .count(),
        4
    );
}

#[test]
fn texts_are_message_ids_never_display_text() {
    for bad in ["Hello world", "", "1abc", "a.b.c", "ä", "x y"] {
        let mut c = full();
        c.views[0].title = MsgRef::new(bad);
        assert_eq!(problems(&c), vec![Problem::BadMessage], "{bad:?}");
    }
    for ok in ["a", "view-list", "view_list", "a.attr", "A1"] {
        let mut c = full();
        c.views[0].title = MsgRef::new(ok);
        assert!(c.validate(&owner()).is_ok(), "{ok}");
    }
    let mut c = full();
    c.header_items[0].content = ItemContent::Text(MsgRef::new("Plain text"));
    c.hovers[0].body[0].text = MsgRef::new("Plain text");
    c.hovers[0].buttons[0].0 = MsgRef::new("Plain text");
    assert_eq!(problems(&c).len(), 3);
}

#[test]
fn colours_are_token_names_only() {
    let mut c = full();
    c.marks[0].style.color = Some("#ff0000".into());
    c.marks[0].style.fill = Some("rgb(1,2,3)".into());
    c.hovers[0].body[0].color = Some("hotpink".into());
    c.top_items[0].content = ItemContent::Badge {
        text: MsgRef::new("t"),
        color: "0xff0000".into(),
    };
    assert_eq!(problems(&c), vec![Problem::BadToken; 4]);
    c = full();
    c.top_items[0].content = ItemContent::Badge {
        text: MsgRef::new("t"),
        color: "orange_bg".into(),
    };
    assert!(c.validate(&owner()).is_ok());
}

#[test]
fn an_item_must_be_in_the_list_of_its_bar() {
    let mut c = full();
    c.header_items[0].bar = Bar::StatusBar;
    assert_eq!(problems(&c), vec![Problem::WrongBar]);
}

#[test]
fn views_must_be_sane() {
    let mut c = full();
    c.views[0].min_width = f32::NAN;
    c.views[0].icon = Some("../../etc/passwd".into());
    c.views[0].default_dock = DockId(7);
    assert_eq!(
        problems(&c),
        vec![
            Problem::BadValue("icon"),
            Problem::BadValue("default_dock"),
            Problem::BadValue("min_width")
        ]
    );
    c.views[0].min_width = 5000.0;
    assert!(problems(&c).contains(&Problem::BadValue("min_width")));
}

#[test]
fn a_mark_names_a_hover_card_of_its_owner() {
    let mut c = full();
    c.marks[0].hover = Some("nope".into());
    assert_eq!(problems(&c), vec![Problem::BadReference]);
}

#[test]
fn the_limits_hold() {
    let mut c = full();
    c.marks = (0..limits::MARK_RULES_PER_OWNER + 1)
        .map(|i| MarkRule {
            id: format!("m{i}"),
            pattern: MarkPattern::new("a+").unwrap(),
            style: MarkStyle::default(),
            hover: None,
            applies: When::always(),
        })
        .collect();
    assert_eq!(
        problems(&c),
        vec![Problem::TooMany(limits::MARK_RULES_PER_OWNER)]
    );
    let mut c = full();
    c.top_items = (0..limits::BAR_ITEMS)
        .map(|i| item(&format!("i{i}"), Bar::TopBar, 0, true))
        .collect();
    assert!(problems(&c).contains(&Problem::TooMany(limits::BAR_ITEMS)));
    let mut marks: Vec<u32> = (0..limits::MARKS_PER_SCREEN as u32 * 3).collect();
    limits::clip_marks(&mut marks);
    assert_eq!(marks.len(), limits::MARKS_PER_SCREEN);
}

#[test]
fn retain_points_drops_what_is_not_allowed() {
    let mut c = full();
    let dropped = c.retain_points(|p| p != DockPoint::Command && p != DockPoint::Sidebar);
    assert_eq!(dropped, vec![DockPoint::Sidebar, DockPoint::Command]);
    assert!(c.views.is_empty() && c.commands.is_empty() && c.bindings.is_empty());
    assert!(!c.marks.is_empty());
    assert!(!c.points().contains(&DockPoint::Command));
}

#[test]
fn the_pattern_is_checked_when_it_is_made() {
    assert!(MarkPattern::new("(a)\\1").is_err());
    assert!(MarkPattern::new("a*").is_err());
    assert!(serde_json::from_str::<MarkRule>(
        "{\"id\":\"x\",\"pattern\":\"(?=a)b\",\"style\":{\"color\":null,\"fill\":null,\"underline\":\"none\"},\"hover\":null,\"applies\":{\"source\":\"\"}}"
    )
    .is_err());
}

fn active_with(parts: &[(&str, Contributions)]) -> ActiveContributions {
    let ids: Vec<ModuleId> = parts.iter().map(|p| ModuleId(p.0.into())).collect();
    ActiveContributions::build(ids.iter().zip(parts.iter().map(|p| &p.1)))
}

fn r(o: &str, i: &str) -> ItemRef {
    ItemRef {
        owner: ModuleId(o.into()),
        item: i.into(),
    }
}

fn two_modules() -> ActiveContributions {
    let a = Contributions {
        status_items: vec![
            item("a2", Bar::StatusBar, 2, true),
            item("a1", Bar::StatusBar, 1, true),
            item("off", Bar::StatusBar, 0, false),
        ],
        ..Default::default()
    };
    let b = Contributions {
        status_items: vec![item("b1", Bar::StatusBar, 1, true)],
        top_items: vec![item("t", Bar::TopBar, 0, true)],
        ..Default::default()
    };
    active_with(&[("zeta", b), ("alpha", a)])
}

#[test]
fn active_contributions_are_ordered_the_same_for_any_input_order() {
    let x = two_modules();
    let ids: Vec<_> = x
        .status_items
        .iter()
        .map(|i| (i.owner.0.as_str(), i.value.id.as_str()))
        .collect();
    assert_eq!(
        ids,
        vec![
            ("alpha", "off"),
            ("alpha", "a1"),
            ("zeta", "b1"),
            ("alpha", "a2")
        ]
    );
    assert_eq!(x, two_modules());
}

#[test]
fn the_default_layout_holds_the_default_on_items_in_order() {
    let l = BarLayout::defaults(&two_modules());
    assert_eq!(
        l.status,
        vec![r("alpha", "a1"), r("zeta", "b1"), r("alpha", "a2")]
    );
    assert_eq!(l.top, vec![r("zeta", "t")]);
    assert!(l.pane_header.is_empty() && l.removed.is_empty());
}

#[test]
fn the_users_order_wins_and_new_default_on_items_are_appended() {
    let act = two_modules();
    let user = BarLayout {
        status: vec![r("zeta", "b1"), r("alpha", "off")],
        ..Default::default()
    };
    let res = user.resolve(&act);
    // placed by the user: b1, off; new default-on: a1, a2 (and the top bar's t)
    assert_eq!(
        res.layout.status,
        vec![
            r("zeta", "b1"),
            r("alpha", "off"),
            r("alpha", "a1"),
            r("alpha", "a2")
        ]
    );
    assert_eq!(res.layout.top, vec![r("zeta", "t")]);
    assert_eq!(res.appended.len(), 3);
    assert!(res.dropped.is_empty());
    // the same call twice gives the same answer
    assert_eq!(user.resolve(&act), res);
}

#[test]
fn unknown_items_are_dropped_and_reported() {
    let act = two_modules();
    let user = BarLayout {
        status: vec![r("gone", "x"), r("alpha", "a1"), r("alpha", "a1")],
        top: vec![r("alpha", "a2")], // belongs to the status bar
        ..Default::default()
    };
    let res = user.resolve(&act);
    assert_eq!(
        res.dropped,
        vec![
            (Bar::TopBar, r("alpha", "a2")),
            (Bar::StatusBar, r("gone", "x")),
            (Bar::StatusBar, r("alpha", "a1")), // the second one
        ]
    );
    assert_eq!(res.layout.status[0], r("alpha", "a1"));
    assert!(!res.layout.top.contains(&r("alpha", "a2")));
    // the stored layout is untouched
    assert_eq!(user.status.len(), 3);
}

#[test]
fn drag_in_reorder_out_and_reset() {
    let act = two_modules();
    let mut l = BarLayout::default();
    l.insert(&act, Bar::StatusBar, r("alpha", "off"), 0)
        .unwrap();
    l.insert(&act, Bar::StatusBar, r("alpha", "a1"), 99)
        .unwrap(); // clamped
    l.insert(&act, Bar::StatusBar, r("zeta", "b1"), 1).unwrap();
    assert_eq!(
        l.status,
        vec![r("alpha", "off"), r("zeta", "b1"), r("alpha", "a1")]
    );
    // dropping an item that is in the bar moves it
    l.insert(&act, Bar::StatusBar, r("alpha", "a1"), 0).unwrap();
    assert_eq!(
        l.status,
        vec![r("alpha", "a1"), r("alpha", "off"), r("zeta", "b1")]
    );
    l.move_item(Bar::StatusBar, 0, 2).unwrap();
    assert_eq!(
        l.status,
        vec![r("alpha", "off"), r("zeta", "b1"), r("alpha", "a1")]
    );
    assert_eq!(l.move_item(Bar::StatusBar, 3, 0), Err(BarError::Index(3)));
    assert_eq!(l.move_item(Bar::StatusBar, 0, 3), Err(BarError::Index(3)));
    // out: it stays out although it is default-on
    assert_eq!(l.remove(Bar::StatusBar, 2).unwrap(), r("alpha", "a1"));
    assert_eq!(l.remove(Bar::StatusBar, 9), Err(BarError::Index(9)));
    assert!(!l.resolve(&act).layout.status.contains(&r("alpha", "a1")));
    // back in: no longer removed
    l.insert(&act, Bar::StatusBar, r("alpha", "a1"), 0).unwrap();
    assert!(l.removed.is_empty());
    // wrong bar and unknown item
    assert_eq!(
        l.insert(&act, Bar::TopBar, r("alpha", "a1"), 0),
        Err(BarError::WrongBar(r("alpha", "a1")))
    );
    assert_eq!(
        l.insert(&act, Bar::TopBar, r("x", "y"), 0),
        Err(BarError::Unknown(r("x", "y")))
    );
    l.reset();
    assert_eq!(l, BarLayout::default());
    assert_eq!(l.resolve(&act).layout, BarLayout::defaults(&act));
}

#[test]
fn a_bar_does_not_grow_without_bound() {
    let items: Vec<BarItem> = (0..70)
        .map(|i| item(&format!("i{i}"), Bar::TopBar, i, true))
        .collect();
    // the registry caps a module at 64 bar items; the layout caps a bar on its own
    let a = Contributions {
        top_items: items,
        ..Default::default()
    };
    let act = active_with(&[("m", a)]);
    let mut l = BarLayout::default();
    for i in 0..70 {
        let res = l.insert(&act, Bar::TopBar, r("m", &format!("i{i}")), 0);
        assert_eq!(res.is_err(), i >= 64, "{i}");
    }
}

#[test]
fn visible_items_follow_applies() {
    let mut ssh_only = item("ssh", Bar::PaneHeader, 0, true);
    ssh_only.applies = When::parse("pane.is_ssh").unwrap();
    let act = active_with(&[(
        "m",
        Contributions {
            header_items: vec![ssh_only, item("all", Bar::PaneHeader, 1, true)],
            ..Default::default()
        },
    )]);
    let ctx = Context::default();
    let l = BarLayout::default();
    // with the stub evaluator both show; the evaluator of `patina-when` decides `pane.is_ssh`
    assert!(!act.visible_items(Bar::PaneHeader, &l, &ctx).is_empty());
    assert_eq!(act.item(&r("m", "ssh")).unwrap().value.id, "ssh");
}

#[test]
fn json_round_trip_and_validation() {
    let act = two_modules();
    let mut l = BarLayout::default();
    l.insert(&act, Bar::StatusBar, r("alpha", "a2"), 0).unwrap();
    l.remove(Bar::StatusBar, 0).unwrap();
    l.insert(&act, Bar::TopBar, r("zeta", "t"), 0).unwrap();
    let json = l.to_json();
    assert!(json.contains("\"format\": 1"));
    assert_eq!(BarLayout::from_json(&json).unwrap(), l);
    assert_eq!(
        BarLayout::from_json(&BarLayout::default().to_json()).unwrap(),
        BarLayout::default()
    );

    let ok = "{\"format\":1,\"top\":[],\"pane_header\":[],\"pane_footer\":[],\"status\":[]}";
    assert!(BarLayout::from_json(ok).is_ok()); // `removed` may be missing
    for bad in [
        "",
        "[]",
        "{\"format\":2,\"top\":[],\"pane_header\":[],\"pane_footer\":[],\"status\":[]}",
        "{\"top\":[],\"pane_header\":[],\"pane_footer\":[],\"status\":[]}",
        "{\"format\":1,\"top\":[],\"pane_header\":[],\"pane_footer\":[],\"status\":[],\"extra\":1}",
        "{\"format\":1,\"top\":[{\"owner\":\"A B\",\"item\":\"x\"}],\"pane_header\":[],\"pane_footer\":[],\"status\":[]}",
        "{\"format\":1,\"top\":[{\"owner\":\"a\",\"item\":\"x\"},{\"owner\":\"a\",\"item\":\"x\"}],\"pane_header\":[],\"pane_footer\":[],\"status\":[]}",
        "{\"format\":1,\"top\":[{\"owner\":\"a\",\"item\":\"x\"}],\"pane_header\":[],\"pane_footer\":[],\"status\":[],\"removed\":[{\"owner\":\"a\",\"item\":\"x\"}]}",
    ] {
        assert!(BarLayout::from_json(bad).is_err(), "{bad}");
    }
    assert!(BarLayout::from_json(&" ".repeat(70_000)).is_err());
    let many: Vec<String> = (0..65)
        .map(|i| format!("{{\"owner\":\"a\",\"item\":\"i{i}\"}}"))
        .collect();
    let big = format!(
        "{{\"format\":1,\"top\":[{}],\"pane_header\":[],\"pane_footer\":[],\"status\":[]}}",
        many.join(",")
    );
    assert!(BarLayout::from_json(&big).is_err());
}

#[test]
fn keys_and_diff_name_what_changed() {
    let a = two_modules();
    let b = active_with(&[(
        "alpha",
        Contributions {
            status_items: vec![item("a1", Bar::StatusBar, 1, true)],
            ..Default::default()
        },
    )]);
    let d = ActiveDiff::between(&a.keys(), &b.keys());
    assert!(d.added.is_empty());
    let removed: Vec<_> = d
        .removed
        .iter()
        .map(|k| (k.point, k.owner.0.as_str(), k.id.as_str()))
        .collect();
    assert_eq!(
        removed,
        vec![
            (DockPoint::TopBar, "zeta", "t"),
            (DockPoint::StatusBar, "alpha", "a2"),
            (DockPoint::StatusBar, "alpha", "off"),
            (DockPoint::StatusBar, "zeta", "b1"),
        ]
    );
    assert!(ActiveDiff::between(&a.keys(), &a.keys()).is_empty());
}

#[test]
fn settings_keys_and_binding_sources_are_checked() {
    let mut c = full();
    c.settings[0].items[0].key = "other.limit".into(); // a key of someone else's name space
    c.settings[0].items[0].title = MsgRef::new("Display text");
    c.bindings[0].source = patina_commands::Source::User;
    let p = problems(&c);
    assert!(p.contains(&Problem::NotOwned), "{p:?}");
    assert!(p.contains(&Problem::BadMessage), "{p:?}");
    assert!(p.contains(&Problem::BadValue("source")), "{p:?}");

    let mut c = full();
    c.settings[0].owner = ModuleId("other".into());
    assert!(problems(&c).contains(&Problem::NotOwned));

    let mut c = full();
    for i in 0..=limits::SETTINGS_ITEMS {
        c.settings[0].items.push(Item::new(
            &format!("alarm.k{i}"),
            "t",
            Kind::Bool,
            Value::Bool(false),
        ));
    }
    assert!(problems(&c).contains(&Problem::TooMany(limits::SETTINGS_ITEMS)));
}

#[test]
fn apply_commands_follows_the_active_modules() {
    use patina_commands::{Keymap, Lookup, Registry};
    let other = ModuleId("beta".into());
    let mut b = full();
    b.views.clear();
    b.pane_types.clear();
    b.marks.clear();
    b.hovers.clear();
    b.menu.clear();
    b.header_items.clear();
    b.footer_items.clear();
    b.top_items.clear();
    b.status_items.clear();
    b.commands = vec![Command::new("beta.run", "beta", "run", "beta").unwrap()];
    b.bindings[0] = Binding::new(
        Chord::parse("ctrl+alt+b").unwrap(),
        CommandId("beta.run".into()),
        Source::Default,
    );
    b.settings = vec![Section::new("beta.main", "beta", "t", 5)];
    assert_eq!(b.validate(&other), Ok(()));
    let a = full();

    let mut reg = Registry::new();
    let mut km = Keymap::new();
    let both = ActiveContributions::build([(&owner(), &a), (&other, &b)]);
    apply_commands(&both, &mut reg, &mut km).unwrap();
    assert_eq!(reg.visible(&Context::default()).len(), 2);
    assert_eq!(km.len(), 2);
    assert_eq!(schema_of(&both).unwrap().sections.len(), 2);

    // applying twice changes nothing
    apply_commands(&both, &mut reg, &mut km).unwrap();
    assert_eq!((reg.len(), km.len()), (2, 2));

    // `beta` goes: its command stays known but is off, its binding is gone, `alarm` is untouched
    let only_a = ActiveContributions::build([(&owner(), &a)]);
    apply_commands(&only_a, &mut reg, &mut km).unwrap();
    let ids: Vec<_> = reg
        .visible(&Context::default())
        .iter()
        .map(|c| c.id.to_string())
        .collect();
    assert_eq!(ids, ["alarm.open"]);
    assert!(!reg.is_owner_enabled(&other));
    assert_eq!(km.len(), 1);
    let chord = Chord::parse("ctrl+alt+b").unwrap();
    assert_eq!(km.lookup(&chord, &Context::default()), Lookup::None);
    assert_eq!(schema_of(&only_a).unwrap().sections.len(), 1);

    // and comes back
    apply_commands(&both, &mut reg, &mut km).unwrap();
    assert!(reg.is_owner_enabled(&other));
    assert_eq!(reg.visible(&Context::default()).len(), 2);
}

#[test]
fn apply_commands_reports_what_it_cannot_take_and_applies_the_rest() {
    use patina_commands::{Keymap, Registry};
    let mut c = full();
    // a reserved chord and a command that the registry refuses (id outside the owner's space)
    c.bindings.push(Binding::new(
        Chord::parse("ctrl+c").unwrap(),
        CommandId("alarm.open".into()),
        Source::Default,
    ));
    c.commands
        .push(Command::new("files.open", "alarm", "open", "alarm").unwrap());
    let a = ActiveContributions::build([(&owner(), &c)]);
    let (mut reg, mut km) = (Registry::new(), Keymap::new());
    let errs = apply_commands(&a, &mut reg, &mut km).unwrap_err();
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert!(errs.iter().any(|e| matches!(e, ApplyError::Command(_))));
    assert!(errs.iter().any(|e| matches!(e, ApplyError::Binding(..))));
    assert_eq!((reg.len(), km.len()), (1, 1));
}

#[test]
fn schema_of_refuses_a_key_two_modules_share() {
    let a = full();
    let other = ModuleId("alarm.more".into()); // owns the names below `alarm.more`
    let b = Contributions {
        settings: vec![
            Section::new("alarm.more.main", "alarm.more", "t", 1).item(Item::new(
                "alarm.main.limit", // the key of the first module
                "t",
                Kind::Bool,
                Value::Bool(false),
            )),
        ],
        ..Default::default()
    };
    // the module itself would not pass validation (the key is not its own) ...
    assert!(b.validate(&other).is_err());
    // ... and if it got in by another way, the schema still refuses the clash
    let both = ActiveContributions::build([(&owner(), &a), (&other, &b)]);
    assert!(schema_of(&both).is_err());
}

#[test]
fn bindings_of_one_owner_are_told_apart_by_command_and_chord() {
    let mut c = full();
    let again = c.bindings[0].clone();
    c.bindings.push(again);
    assert!(problems(&c).contains(&Problem::Duplicate));
}

#[test]
fn many_default_on_items_never_overfill_a_bar() {
    // Five modules with 20 items each (the owner's limit is 64 over all bars): together more
    // than a bar holds. What does not fit stays out of the bar, and the layout stays valid, so
    // that an edit of it (and the file) is still possible.
    let parts: Vec<(String, Contributions)> = (0..5)
        .map(|m| {
            let items = (0..20)
                .map(|i| item(&format!("i{i}"), Bar::StatusBar, i, true))
                .collect();
            (
                format!("m{m}"),
                Contributions {
                    status_items: items,
                    ..Default::default()
                },
            )
        })
        .collect();
    let parts: Vec<(&str, Contributions)> = parts
        .iter()
        .map(|(id, c)| (id.as_str(), c.clone()))
        .collect();
    let act = active_with(&parts);
    let res = BarLayout::default().resolve(&act);
    assert_eq!(res.layout.status.len(), MAX_PER_BAR);
    assert!(res.layout.validate().is_ok());
    // An item the user put in is never the one that is left out.
    let user = BarLayout {
        status: vec![r("m4", "i19")],
        ..Default::default()
    };
    let res = user.resolve(&act);
    assert_eq!(res.layout.status[0], r("m4", "i19"));
    assert_eq!(res.layout.status.len(), MAX_PER_BAR);
}
