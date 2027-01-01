// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::args::ArgValue;
use crate::registry::Command;
use patina_ids::ModuleId;
use patina_when::Value;

fn chord(text: &str) -> Chord {
    Chord::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}
fn cid(s: &str) -> CommandId {
    CommandId(s.into())
}
fn bind(text: &str, command: &str, source: Source) -> Binding {
    Binding::new(chord(text), cid(command), source)
}
fn plugin(p: &str) -> Source {
    Source::Plugin(PluginId(p.into()))
}
fn when(s: &str) -> When {
    When::parse(s).unwrap_or_else(|e| panic!("{s}: {e:?}"))
}
fn run(command: &str) -> Lookup {
    Lookup::Run(cid(command), Args::new())
}
fn ctx(pairs: &[(&str, &str)]) -> Context {
    let mut c = Context::default();
    for (k, v) in pairs {
        c.set(k, Value::Text((*v).into()));
    }
    c
}

/// All shortcuts of 2.x (src/keymap.rs, `Action::default_chord`): the 2.x action id and the
/// default chord, as the 2.x config writes it. The 3.0 command ids are chosen by the modules;
/// what the keymap must do is to express each of these as a `Binding`.
const V2_DEFAULTS: [(&str, &str); 65] = [
    ("new_tab", "ctrl+shift+t"),
    ("new_window", "ctrl+shift+m"),
    ("next_tab", "ctrl+pagedown"),
    ("prev_tab", "ctrl+pageup"),
    ("move_tab_left", "ctrl+shift+pageup"),
    ("move_tab_right", "ctrl+shift+pagedown"),
    ("split_below", "ctrl+shift+o"),
    ("split_beside", "ctrl+shift+e"),
    ("close_pane", "ctrl+shift+w"),
    ("focus_left", "alt+left"),
    ("focus_right", "alt+right"),
    ("focus_up", "alt+up"),
    ("focus_down", "alt+down"),
    ("copy", "ctrl+shift+c"),
    ("paste", "ctrl+shift+v"),
    ("select_all", "ctrl+shift+a"),
    ("search", "ctrl+shift+f"),
    ("search_all_panes", "ctrl+shift+g"),
    ("delete_word_left", "ctrl+backspace"),
    ("delete_word_right", "ctrl+delete"),
    ("word_left", "ctrl+left"),
    ("word_right", "ctrl+right"),
    ("zoom_in", "ctrl+plus"),
    ("zoom_out", "ctrl+minus"),
    ("zoom_reset", "ctrl+0"),
    ("rename_pane", "ctrl+shift+r"),
    ("open_settings", "ctrl+comma"),
    ("open_host_list", "ctrl+shift+l"),
    ("toggle_broadcast", "ctrl+shift+b"),
    ("broadcast_input", "ctrl+shift+i"),
    ("toggle_editor", "ctrl+shift+j"),
    ("connect_to_host", "ctrl+shift+h"),
    ("prev_prompt", "ctrl+shift+up"),
    ("next_prompt", "ctrl+shift+down"),
    ("prev_failed_prompt", "shift+alt+up"),
    ("next_failed_prompt", "shift+alt+down"),
    ("command_palette", "ctrl+shift+p"),
    ("maximize_pane", "ctrl+shift+x"),
    ("move_pane_left", "ctrl+shift+alt+left"),
    ("move_pane_right", "ctrl+shift+alt+right"),
    ("move_pane_up", "ctrl+shift+alt+up"),
    ("move_pane_down", "ctrl+shift+alt+down"),
    ("focus_bars", "ctrl+shift+n"),
    ("open_snippets", "ctrl+shift+s"),
    ("rename_tab", "ctrl+f2"),
    ("close_tab", "ctrl+f4"),
    ("context_menu", "shift+f10"),
    ("show_shortcuts", "f1"),
    ("reopen_closed", "ctrl+shift+alt+t"),
    ("toggle_bookmark", "ctrl+shift+k"),
    ("prev_bookmark", "alt+pageup"),
    ("next_bookmark", "alt+pagedown"),
    ("toggle_evidence_log", "ctrl+shift+alt+l"),
    ("pause_automatic", "ctrl+shift+z"),
    ("open_case", "ctrl+shift+alt+c"),
    ("toggle_runbooks", "ctrl+shift+alt+b"),
    ("job_overview", "ctrl+shift+alt+j"),
    ("toggle_presentation", "ctrl+shift+alt+p"),
    ("switch_workspace", "ctrl+shift+alt+w"),
    ("toggle_host_cockpit", "ctrl+shift+alt+h"),
    ("toggle_files", "ctrl+shift+alt+f"),
    ("toggle_ai", "ctrl+shift+alt+a"),
    ("insert_password", "ctrl+shift+alt+k"),
    ("toggle_plugin_panel", "ctrl+shift+alt+g"),
    ("clipboard_history", "ctrl+shift+alt+v"),
];

fn defaults() -> Keymap {
    let mut km = Keymap::new();
    for (id, text) in V2_DEFAULTS {
        km.add(bind(text, &format!("v2.{id}"), Source::Default))
            .unwrap();
    }
    km
}

#[test]
fn every_2x_shortcut_is_a_binding() {
    let km = defaults();
    assert_eq!(km.len(), 65);
    for (id, text) in V2_DEFAULTS {
        let c = chord(text);
        // Assignable, text round trip, and it runs its command.
        assert_eq!(c.check_assignable(), Ok(()), "{id}");
        assert_eq!(chord(&c.to_config_string()), c, "{id}");
        assert_eq!(chord(&c.to_string()), c, "{id}");
        assert_eq!(
            km.lookup(&c, &Context::default()),
            run(&format!("v2.{id}")),
            "{id}"
        );
    }
    // The defaults are pairwise unique, as 2.x tests.
    assert!(km.conflicts().is_empty());
    let chords: BTreeSet<_> = V2_DEFAULTS.iter().map(|(_, t)| chord(t)).collect();
    assert_eq!(chords.len(), 65);
}

/// Shortcuts that 2.x applies only in some state (`App::shortcut_applies`) are `when` here.
#[test]
fn state_bound_2x_shortcuts_are_expressed_by_when() {
    let mut km = defaults();
    km.bindings
        .retain(|b| b.command != cid("v2.insert_password"));
    km.add(
        bind("ctrl+shift+alt+k", "v2.insert_password", Source::Default)
            .with_when(when("pane.at_password_prompt")),
    )
    .unwrap();
    let c = chord("ctrl+shift+alt+k");
    assert_eq!(km.lookup(&c, &Context::default()), Lookup::None);
    let mut at = Context::default();
    at.set("pane.at_password_prompt", Value::Bool(true));
    assert_eq!(km.lookup(&c, &at), run("v2.insert_password"));
}

#[test]
fn reserved_chords_are_refused_for_every_source() {
    for source in [Source::Default, Source::User, plugin("p")] {
        for text in [
            "escape",
            "enter",
            "alt+c",
            "x",
            "shift+tab",
            "ctrl+c",
            "ctrl+space",
            "ctrl+@",
        ] {
            let mut km = Keymap::new();
            assert!(
                matches!(
                    km.add(bind(text, "a.b", source.clone())),
                    Err(BindError::Reserved(_))
                ),
                "{text} {source:?}"
            );
            assert!(km.is_empty());
        }
    }
    let mut km = defaults();
    let before = km.clone();
    assert_eq!(
        km.rebind(&cid("v2.copy"), Some(chord("escape"))),
        Err(BindError::Reserved(Reserved::FixedKey))
    );
    assert_eq!(
        km.rebind(&cid("v2.copy"), Some(chord("x"))),
        Err(BindError::Reserved(Reserved::NeedsModifier))
    );
    assert_eq!(
        km.rebind(&cid("v2.copy"), Some(chord("ctrl+c"))),
        Err(BindError::Reserved(Reserved::ControlCode))
    );
    assert_eq!(km, before, "a refused rebind changes nothing");
    assert!(!BindError::TooMany.to_string().is_empty());
    assert!(!BindError::Reserved(Reserved::FixedKey)
        .to_string()
        .is_empty());
}

#[test]
fn lookup_without_a_match_is_none() {
    let km = defaults();
    assert_eq!(
        km.lookup(&chord("ctrl+shift+y"), &Context::default()),
        Lookup::None
    );
    assert_eq!(
        Keymap::new().lookup(&chord("f1"), &Context::default()),
        Lookup::None
    );
}

#[test]
fn lookup_runs_with_its_arguments() {
    let mut km = Keymap::new();
    let args = Args::new()
        .with("dir", ArgValue::Text("left".into()))
        .unwrap();
    km.add(bind("alt+left", "pane.focus", Source::Default).with_args(args.clone()))
        .unwrap();
    assert_eq!(
        km.lookup(&chord("alt+left"), &Context::default()),
        Lookup::Run(cid("pane.focus"), args)
    );
}

#[test]
fn user_beats_plugin_beats_default_for_one_chord() {
    let mut km = Keymap::new();
    km.add(bind("ctrl+shift+q", "core.one", Source::Default))
        .unwrap();
    let c = chord("ctrl+shift+q");
    let ctx = Context::default();
    assert_eq!(km.lookup(&c, &ctx), run("core.one"));
    km.add(bind("ctrl+shift+q", "plugin.p.two", plugin("p")))
        .unwrap();
    assert_eq!(km.lookup(&c, &ctx), run("plugin.p.two"));
    km.add(bind("ctrl+shift+q", "core.three", Source::User))
        .unwrap();
    assert_eq!(km.lookup(&c, &ctx), run("core.three"));
    // The order they were added in does not matter.
    let mut rev = Keymap::new();
    rev.add(bind("ctrl+shift+q", "core.three", Source::User))
        .unwrap();
    rev.add(bind("ctrl+shift+q", "plugin.p.two", plugin("p")))
        .unwrap();
    rev.add(bind("ctrl+shift+q", "core.one", Source::Default))
        .unwrap();
    assert_eq!(rev.lookup(&c, &ctx), run("core.three"));
    // The conflict list shows both pairs as resolved by the source.
    let conflicts = km.conflicts();
    assert_eq!(conflicts.len(), 3);
    assert!(conflicts.iter().all(|c| c.resolved));
}

#[test]
fn a_higher_source_shadows_only_where_its_context_applies() {
    let mut km = Keymap::new();
    km.add(
        bind("ctrl+shift+q", "core.term", Source::Default).with_when(when("focus == \"terminal\"")),
    )
    .unwrap();
    km.add(bind("ctrl+shift+q", "core.input", Source::User).with_when(when("focus == \"input\"")))
        .unwrap();
    let c = chord("ctrl+shift+q");
    assert_eq!(
        km.lookup(&c, &ctx(&[("focus", "terminal")])),
        run("core.term")
    );
    assert_eq!(
        km.lookup(&c, &ctx(&[("focus", "input")])),
        run("core.input")
    );
    assert_eq!(km.lookup(&c, &ctx(&[("focus", "sidebar")])), Lookup::None);
    // Disjoint contexts: no conflict at all.
    assert!(km.conflicts().is_empty());
    // A user binding for everywhere shadows the default in its context.
    km.add(bind("ctrl+shift+q", "core.all", Source::User))
        .unwrap();
    assert_eq!(
        km.lookup(&c, &ctx(&[("focus", "terminal")])),
        run("core.all")
    );
    // Now the user's two bindings overlap in `input`.
    assert_eq!(
        km.lookup(&c, &ctx(&[("focus", "input")])),
        Lookup::Ambiguous(vec![cid("core.all"), cid("core.input")])
    );
}

#[test]
fn the_same_source_with_two_commands_is_ambiguous_and_nothing_runs() {
    let mut km = Keymap::new();
    km.add(bind("ctrl+shift+q", "plugin.a.x", plugin("a")))
        .unwrap();
    km.add(bind("ctrl+shift+q", "plugin.b.y", plugin("b")))
        .unwrap();
    let c = chord("ctrl+shift+q");
    assert_eq!(
        km.lookup(&c, &Context::default()),
        Lookup::Ambiguous(vec![cid("plugin.a.x"), cid("plugin.b.y")])
    );
    let conflicts = km.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert!(!conflicts[0].resolved);
    assert_eq!(conflicts[0].chord, c);
    // The same command with different arguments is ambiguous as well.
    let mut km = Keymap::new();
    let a = |v: &str| Args::new().with("d", ArgValue::Text(v.into())).unwrap();
    km.add(bind("alt+left", "p.go", Source::Default).with_args(a("l")))
        .unwrap();
    km.add(bind("alt+left", "p.go", Source::Default).with_args(a("r")))
        .unwrap();
    assert_eq!(
        km.lookup(&chord("alt+left"), &Context::default()),
        Lookup::Ambiguous(vec![cid("p.go")])
    );
    // The same binding twice is one binding, not a conflict.
    let mut km = Keymap::new();
    km.add(bind("alt+left", "p.go", Source::Default)).unwrap();
    km.add(bind("alt+left", "p.go", Source::Default)).unwrap();
    assert_eq!(km.len(), 1);
    // The same target from two sources is no conflict either.
    km.add(bind("alt+left", "p.go", plugin("x"))).unwrap();
    assert!(km.conflicts().is_empty());
}

#[test]
fn removing_a_plugin_frees_its_chords_and_keeps_the_users() {
    let mut km = defaults();
    km.add(bind("ctrl+shift+q", "plugin.p.x", plugin("p")))
        .unwrap();
    km.add(bind("ctrl+shift+q", "plugin.q.y", plugin("q")))
        .unwrap();
    km.rebind(&cid("plugin.p.x"), Some(chord("ctrl+shift+y")))
        .unwrap();
    km.remove_plugin(&PluginId("p".into()));
    let ctx = Context::default();
    assert_eq!(km.lookup(&chord("ctrl+shift+q"), &ctx), run("plugin.q.y"));
    // The user's choice for p's command survives: it applies when p loads again.
    assert_eq!(km.lookup(&chord("ctrl+shift+y"), &ctx), run("plugin.p.x"));
    assert_eq!(km.len(), 65 + 2);
    // A different plugin of the same id prefix is untouched.
    km.remove_plugin(&PluginId("nobody".into()));
    assert_eq!(km.len(), 67);
}

#[test]
fn prune_drops_defaults_of_gone_commands_but_not_the_users() {
    let mut km = defaults();
    km.rebind(&cid("v2.copy"), Some(chord("ctrl+shift+y")))
        .unwrap();
    km.prune(|c| c.as_str() != "v2.copy" && c.as_str() != "v2.paste");
    assert_eq!(km.len(), 65 + 1 - 2);
    assert_eq!(
        km.lookup(&chord("ctrl+shift+y"), &Context::default()),
        run("v2.copy")
    );
    assert_eq!(
        km.lookup(&chord("ctrl+shift+v"), &Context::default()),
        Lookup::None
    );
}

#[test]
fn rebind_frees_the_old_chord_and_takes_the_new_one() {
    let mut km = defaults();
    let ctx = Context::default();
    let copy = cid("v2.copy");
    assert!(km.is_default(&copy));
    km.rebind(&copy, Some(chord("ctrl+shift+y"))).unwrap();
    assert_eq!(km.lookup(&chord("ctrl+shift+y"), &ctx), run("v2.copy"));
    assert_eq!(
        km.lookup(&chord("ctrl+shift+c"), &ctx),
        Lookup::None,
        "the old chord is free"
    );
    assert_eq!(km.chord_of(&copy), Some(chord("ctrl+shift+y")));
    assert!(!km.is_default(&copy));
    // Again: replaces the user's own, does not add a second.
    km.rebind(&copy, Some(chord("ctrl+shift+u"))).unwrap();
    assert_eq!(km.bindings_for(&copy).len(), 1);
    assert_eq!(km.lookup(&chord("ctrl+shift+y"), &ctx), Lookup::None);
    // Taking another command's chord: the user wins, the conflict is listed, the other one is
    // not lost: reset gives it back.
    km.rebind(&copy, Some(chord("ctrl+shift+v"))).unwrap();
    assert_eq!(km.lookup(&chord("ctrl+shift+v"), &ctx), run("v2.copy"));
    let conflicts = km.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert!(conflicts[0].resolved);
    assert_eq!(
        km.would_conflict(&cid("v2.search"), &chord("ctrl+shift+v"), &When::always()),
        vec![cid("v2.copy"), cid("v2.paste")]
    );
    assert!(km
        .would_conflict(&copy, &chord("ctrl+shift+v"), &When::always())
        .iter()
        .all(|c| c.as_str() != "v2.copy"));
    km.reset(&copy);
    assert!(km.is_default(&copy));
    assert_eq!(km.lookup(&chord("ctrl+shift+c"), &ctx), run("v2.copy"));
    assert_eq!(km.lookup(&chord("ctrl+shift+v"), &ctx), run("v2.paste"));
    assert!(km.conflicts().is_empty());
}

#[test]
fn a_rebind_keeps_the_arguments_of_the_binding_it_replaces() {
    let mut km = Keymap::new();
    let args = Args::new()
        .with("dir", ArgValue::Text("left".into()))
        .unwrap();
    km.add(
        bind("alt+left", "pane.focus", Source::Default)
            .with_args(args.clone())
            .with_when(when("focus == \"terminal\"")),
    )
    .unwrap();
    km.rebind(&cid("pane.focus"), Some(chord("alt+h"))).unwrap();
    assert_eq!(
        km.lookup(&chord("alt+h"), &ctx(&[("focus", "terminal")])),
        Lookup::Run(cid("pane.focus"), args)
    );
    assert_eq!(
        km.lookup(&chord("alt+h"), &ctx(&[("focus", "input")])),
        Lookup::None
    );
}

#[test]
fn unbind_removes_defaults_and_plugin_bindings_of_a_command() {
    let mut km = defaults();
    km.add(bind("ctrl+shift+q", "v2.copy", plugin("p")))
        .unwrap();
    let copy = cid("v2.copy");
    km.rebind(&copy, None).unwrap();
    let ctx = Context::default();
    assert_eq!(km.lookup(&chord("ctrl+shift+c"), &ctx), Lookup::None);
    assert_eq!(km.lookup(&chord("ctrl+shift+q"), &ctx), Lookup::None);
    assert!(km.is_unbound(&copy));
    assert!(km.bindings_for(&copy).is_empty());
    assert_eq!(km.chord_of(&copy), None);
    assert!(km.conflicts().is_empty());
    // The freed chord can go to another command.
    km.rebind(&cid("v2.search"), Some(chord("ctrl+shift+c")))
        .unwrap();
    assert_eq!(km.lookup(&chord("ctrl+shift+c"), &ctx), run("v2.search"));
    // Bind it again: the removal ends.
    km.rebind(&copy, Some(chord("ctrl+shift+y"))).unwrap();
    assert!(!km.is_unbound(&copy));
    // Reset: everything back.
    km.reset_all();
    assert_eq!(km.lookup(&chord("ctrl+shift+c"), &ctx), run("v2.copy"));
    assert_eq!(km.lookup(&chord("ctrl+shift+q"), &ctx), run("v2.copy"));
    assert!(km.user_overrides().is_empty());
}

#[test]
fn a_user_binding_clears_a_removal() {
    let mut km = defaults();
    km.rebind(&cid("v2.copy"), None).unwrap();
    km.add(bind("ctrl+shift+y", "v2.copy", Source::User))
        .unwrap();
    assert!(!km.is_unbound(&cid("v2.copy")));
    assert_eq!(
        km.lookup(&chord("ctrl+shift+y"), &Context::default()),
        run("v2.copy")
    );
}

#[test]
fn overrides_round_trip_through_the_map() {
    let mut km = defaults();
    km.rebind(&cid("v2.copy"), Some(chord("ctrl+shift+y")))
        .unwrap();
    km.rebind(&cid("v2.paste"), None).unwrap();
    // A command that is not loaded now.
    km.rebind(&cid("plugin.p.x"), Some(chord("alt+x"))).unwrap();
    let map = km.user_overrides();
    assert_eq!(
        map,
        BTreeMap::from([
            ("plugin.p.x".to_owned(), "alt+x".to_owned()),
            ("v2.copy".to_owned(), "ctrl+shift+y".to_owned()),
            ("v2.paste".to_owned(), String::new()),
        ])
    );
    let mut restored = defaults();
    assert!(restored.apply_overrides(&map).is_empty());
    assert_eq!(restored.user_overrides(), map);
    for (_, text) in V2_DEFAULTS {
        assert_eq!(
            restored.lookup(&chord(text), &Context::default()),
            km.lookup(&chord(text), &Context::default()),
            "{text}"
        );
    }
    // The plugin loads later: the user's chord beats the plugin's own.
    restored
        .add(bind("ctrl+shift+q", "plugin.p.x", plugin("p")))
        .unwrap();
    let ctx = Context::default();
    assert_eq!(restored.lookup(&chord("alt+x"), &ctx), run("plugin.p.x"));
    assert_eq!(restored.lookup(&chord("ctrl+shift+q"), &ctx), Lookup::None);
}

#[test]
fn bad_overrides_are_reported_and_the_rest_is_applied() {
    let mut km = defaults();
    let map: BTreeMap<String, String> = [
        ("v2.copy", "ctrl+shift+y"),
        ("Not An Id", "ctrl+shift+u"),
        ("v2.paste", "ctrl+"),
        ("v2.search", "escape"),
        ("v2.close_pane", "x"),
        ("v2.new_tab", &"ctrl+".repeat(100)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let mut issues = km.apply_overrides(&map);
    issues.sort_by(|a, b| a.key.cmp(&b.key));
    let probs: Vec<_> = issues
        .iter()
        .map(|i| (i.key.as_str(), &i.problem))
        .collect();
    assert_eq!(probs.len(), 5, "{probs:?}");
    assert!(matches!(
        probs[0],
        ("Not An Id", OverrideProblem::NotACommandId)
    ));
    assert!(matches!(
        probs[1],
        (
            "v2.close_pane",
            OverrideProblem::Reserved(Reserved::NeedsModifier)
        )
    ));
    assert!(matches!(
        probs[2],
        ("v2.new_tab", OverrideProblem::BadChord(ParseError::TooLong))
    ));
    assert!(matches!(
        probs[3],
        (
            "v2.paste",
            OverrideProblem::BadChord(ParseError::ModifierOnly)
        )
    ));
    assert!(matches!(
        probs[4],
        ("v2.search", OverrideProblem::Reserved(Reserved::FixedKey))
    ));
    // The bad ones keep their defaults, the good one is applied.
    let ctx = Context::default();
    assert_eq!(km.lookup(&chord("ctrl+shift+y"), &ctx), run("v2.copy"));
    assert_eq!(km.lookup(&chord("ctrl+shift+v"), &ctx), run("v2.paste"));
    assert_eq!(km.lookup(&chord("ctrl+shift+f"), &ctx), run("v2.search"));
}

#[test]
fn lookup_in_ignores_commands_the_registry_cannot_run() {
    let mut reg = Registry::new();
    for (id, owner) in [("core.one", "core"), ("ai.two", "ai")] {
        reg.register(Command::new(id, owner, "t", "c").unwrap())
            .unwrap();
    }
    let mut km = Keymap::new();
    km.add(bind("ctrl+shift+q", "core.one", Source::Default))
        .unwrap();
    km.add(bind("ctrl+shift+q", "ai.two", plugin("p"))).unwrap();
    let c = chord("ctrl+shift+q");
    let ctx = Context::default();
    assert_eq!(km.lookup_in(&reg, &c, &ctx), run("ai.two"));
    // The module is switched off: its chord goes back to the next binding.
    reg.set_owner_enabled(&ModuleId("ai".into()), false);
    assert_eq!(km.lookup_in(&reg, &c, &ctx), run("core.one"));
    // A command that the registry does not know does not run either.
    reg.remove_owner(&ModuleId("core".into()));
    assert_eq!(km.lookup_in(&reg, &c, &ctx), Lookup::None);
    // The plain lookup does not ask the registry.
    assert_eq!(km.lookup(&c, &ctx), run("ai.two"));
}

#[test]
fn chord_of_prefers_a_binding_that_applies_everywhere() {
    let mut km = Keymap::new();
    km.add(bind("ctrl+shift+q", "a.b", Source::Default).with_when(when("focus == \"input\"")))
        .unwrap();
    km.add(bind("ctrl+shift+w", "a.b", Source::Default))
        .unwrap();
    assert_eq!(km.chord_of(&cid("a.b")), Some(chord("ctrl+shift+w")));
    assert_eq!(km.chord_of(&cid("a.nothing")), None);
}

#[test]
fn the_keymap_is_bounded() {
    let mut km = Keymap::new();
    for i in 0..MAX_BINDINGS {
        let c = Chord::of_char(true, false, true, 'a').unwrap();
        km.add(Binding::new(c, cid(&format!("plugin.p.c{i}")), plugin("p")))
            .unwrap();
    }
    let c = chord("ctrl+shift+q");
    assert_eq!(
        km.add(Binding::new(c, cid("plugin.p.x"), plugin("p"))),
        Err(BindError::TooMany)
    );
    assert_eq!(km.rebind(&cid("a.b"), Some(c)), Err(BindError::TooMany));
    assert_eq!(km.rebind(&cid("a.b"), None), Err(BindError::TooMany));
    assert_eq!(km.len(), MAX_BINDINGS);
    // A plugin that floods the map can be removed in one call, and the user can still rebind.
    km.remove_plugin(&PluginId("p".into()));
    assert!(km.is_empty());
    km.rebind(&cid("a.b"), Some(c)).unwrap();
}

#[test]
fn lookups_and_conflicts_stay_cheap_with_many_bindings() {
    // 4000 bindings on 40 chords: the grouped conflict scan and a lookup finish at once.
    let mut km = Keymap::new();
    for i in 0..MAX_BINDINGS - 96 {
        let c = Chord::of_char(
            true,
            true,
            false,
            char::from_u32(0x100 + 2 * (i % 40) as u32).unwrap(),
        )
        .unwrap();
        km.add(Binding::new(c, cid(&format!("plugin.p.c{i}")), plugin("p")))
            .unwrap();
    }
    let n = km.conflicts().len();
    assert!(n > 0);
    let c = Chord::of_char(true, true, false, '\u{100}').unwrap();
    assert!(matches!(
        km.lookup(&c, &Context::default()),
        Lookup::Ambiguous(_)
    ));
}

#[test]
fn bindings_serialize() {
    let b = bind("ctrl+shift+t", "tab.new", plugin("p"))
        .with_args(Args::new().with("n", ArgValue::Number(2.0)).unwrap());
    let json = serde_json::to_string(&b).unwrap();
    assert!(json.contains("\"ctrl+shift+t\""), "{json}");
    assert_eq!(serde_json::from_str::<Binding>(&json).unwrap(), b);
    // A reserved chord can be read (it is text), but `add` still refuses it.
    let text = json.replace("ctrl+shift+t", "escape");
    let read = serde_json::from_str::<Binding>(&text).unwrap();
    assert!(Keymap::new().add(read).is_err());
}

#[test]
fn a_chord_the_user_gives_twice_goes_to_the_newer_choice() {
    let mut km = Keymap::new();
    km.add(bind("ctrl+alt+a", "a.one", Source::Default))
        .unwrap();
    km.add(bind("ctrl+alt+b", "b.two", Source::Default))
        .unwrap();
    km.rebind(&cid("a.one"), Some(chord("ctrl+alt+x"))).unwrap();
    km.rebind(&cid("b.two"), Some(chord("ctrl+alt+x"))).unwrap();
    // Not ambiguous: the newer choice runs, the older one has no shortcut now.
    assert_eq!(
        km.lookup(&chord("ctrl+alt+x"), &Context::default()),
        run("b.two")
    );
    assert!(km.conflicts().is_empty(), "{:?}", km.conflicts());
    assert!(km.is_unbound(&cid("a.one")));
    assert_eq!(km.chord_of(&cid("a.one")), None);
    // What is stored reads back as the same keymap.
    let stored = km.user_overrides();
    assert_eq!(stored["a.one"], "");
    assert_eq!(stored["b.two"], "ctrl+alt+x");
    let mut again = Keymap::new();
    again
        .add(bind("ctrl+alt+a", "a.one", Source::Default))
        .unwrap();
    again
        .add(bind("ctrl+alt+b", "b.two", Source::Default))
        .unwrap();
    assert!(again.apply_overrides(&stored).is_empty());
    assert_eq!(again, km);
    // A default on the chord is still only shadowed (the user's wins, the clash is shown).
    let mut km = Keymap::new();
    km.add(bind("ctrl+alt+x", "c.three", Source::Default))
        .unwrap();
    km.rebind(&cid("b.two"), Some(chord("ctrl+alt+x"))).unwrap();
    assert_eq!(
        km.lookup(&chord("ctrl+alt+x"), &Context::default()),
        run("b.two")
    );
    assert!(!km.is_unbound(&cid("c.three")));
    assert_eq!(km.conflicts().len(), 1);
    // Where the two cannot apply together nothing is taken away.
    let mut km = Keymap::new();
    km.add(bind("ctrl+alt+a", "a.one", Source::Default).with_when(when("focus == \"input\"")))
        .unwrap();
    km.add(bind("ctrl+alt+b", "b.two", Source::Default).with_when(when("focus == \"terminal\"")))
        .unwrap();
    km.rebind(&cid("a.one"), Some(chord("ctrl+alt+x"))).unwrap();
    km.rebind(&cid("b.two"), Some(chord("ctrl+alt+x"))).unwrap();
    assert_eq!(
        km.lookup(&chord("ctrl+alt+x"), &ctx(&[("focus", "input")])),
        run("a.one")
    );
    assert_eq!(
        km.lookup(&chord("ctrl+alt+x"), &ctx(&[("focus", "terminal")])),
        run("b.two")
    );
}

/// Two shortcuts of the user on one chord for commands that apply in different places: when the
/// module of one is off at the next start, the other keeps its shortcut (its `when` is unknown,
/// which counts as everywhere, and must not take the chord away).
#[test]
fn a_command_without_a_binding_takes_no_chord_from_the_others_at_load() {
    let mut km = Keymap::new();
    km.add(bind("ctrl+alt+a", "a.one", Source::Default).with_when(when("focus == \"input\"")))
        .unwrap();
    km.add(bind("ctrl+alt+b", "b.two", Source::Default).with_when(when("focus == \"terminal\"")))
        .unwrap();
    km.rebind(&cid("a.one"), Some(chord("ctrl+alt+x"))).unwrap();
    km.rebind(&cid("b.two"), Some(chord("ctrl+alt+x"))).unwrap();
    let stored = km.user_overrides();
    let mut reg = Registry::new();
    reg.register(Command::new("a.one", "a", "t", "c").unwrap())
        .unwrap();
    // Either command may be the one that is gone.
    for gone in ["a.one", "b.two"] {
        let mut next = Keymap::new();
        for (id, text, place) in [
            ("a.one", "ctrl+alt+a", "input"),
            ("b.two", "ctrl+alt+b", "terminal"),
        ] {
            if id != gone {
                next.add(
                    bind(text, id, Source::Default)
                        .with_when(when(&format!("focus == \"{place}\""))),
                )
                .unwrap();
            }
        }
        assert!(next.apply_overrides(&stored).is_empty());
        assert_eq!(
            next.user_overrides(),
            stored,
            "{gone} is gone: nothing is removed"
        );
        assert!(!next.is_unbound(&cid("a.one")) && !next.is_unbound(&cid("b.two")));
    }
    // The module of b.two is off: in its place the command of a.one runs.
    let mut next = Keymap::new();
    next.add(bind("ctrl+alt+a", "a.one", Source::Default).with_when(when("focus == \"input\"")))
        .unwrap();
    next.apply_overrides(&stored);
    assert_eq!(
        next.lookup_in(&reg, &chord("ctrl+alt+x"), &ctx(&[("focus", "input")])),
        run("a.one")
    );
}
