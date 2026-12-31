// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of chords and the keymap against a brute-force model (a small deterministic
//! generator, no extra crate).

use patina_commands::*;
use patina_ids::{CommandId, PluginId};
use patina_when::{Context, Value, When};
use std::collections::{BTreeMap, BTreeSet};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn flag(&mut self) -> bool {
        self.below(2) == 0
    }
}

const CHARS: &str = "abcxzAZ019,.+-=_/\\;'[]`#<ü ßµÄ!@^?$%&\u{7}\t€";

fn random_chord(r: &mut Rng) -> Chord {
    let key = match r.below(3) {
        0 => ChordKey::Char(CHARS.chars().nth(r.below(CHARS.chars().count())).unwrap()),
        1 => ChordKey::Named(match r.below(16) {
            0 => NamedKey::Left,
            1 => NamedKey::Right,
            2 => NamedKey::Up,
            3 => NamedKey::Down,
            4 => NamedKey::PageUp,
            5 => NamedKey::PageDown,
            6 => NamedKey::Home,
            7 => NamedKey::End,
            8 => NamedKey::Insert,
            9 => NamedKey::Delete,
            10 => NamedKey::Backspace,
            11 => NamedKey::Space,
            12 => NamedKey::Tab,
            13 => NamedKey::Enter,
            14 => NamedKey::Escape,
            _ => NamedKey::F(r.below(16) as u8),
        }),
        _ => ChordKey::Char(char::from_u32(0x20 + r.below(0x3000) as u32).unwrap_or('x')),
    };
    Chord::new(r.flag(), r.flag(), r.flag(), key)
}

#[test]
fn every_chord_that_can_be_written_reads_back_equal() {
    let mut r = Rng(11);
    let mut checked = 0;
    for _ in 0..40000 {
        let c = random_chord(&mut r);
        if c.check_assignable() == Err(Reserved::Unwritable) {
            continue;
        }
        checked += 1;
        assert_eq!(Chord::parse(&c.to_config_string()), Ok(c), "{c:?} config");
        assert_eq!(Chord::parse(&c.to_string()), Ok(c), "{c:?} display");
        // serde as well
        let j = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Chord>(&j).unwrap(), c);
        // the normal form is stable: building it again changes nothing
        assert_eq!(Chord::new(c.ctrl, c.shift, c.alt, c.key), c);
    }
    assert!(checked > 10000);
}

#[test]
fn chord_text_never_panics_and_parsed_chords_are_in_normal_form() {
    let mut r = Rng(12);
    let pieces = [
        "ctrl", "shift", "alt", "control", "+", "++", "plus", "minus", "a", "Ä", "f1", "f13", "f0",
        "enter", " ", "ß", "", "=", "_", "comma", "ctrl+", "\u{0}", "pageup",
    ];
    for _ in 0..30000 {
        let n = r.below(5);
        let text: String = (0..n)
            .map(|_| pieces[r.below(pieces.len())])
            .collect::<Vec<_>>()
            .join(if r.flag() { "+" } else { "" });
        if let Ok(c) = Chord::parse(&text) {
            assert_eq!(Chord::new(c.ctrl, c.shift, c.alt, c.key), c, "{text:?}");
            if c.check_assignable() != Err(Reserved::Unwritable) {
                assert_eq!(Chord::parse(&c.to_config_string()), Ok(c), "{text:?}");
            }
        }
    }
}

const CMDS: [&str; 6] = [
    "a.one",
    "a.two",
    "b.three",
    "b.four",
    "plugin.p.five",
    "plugin.q.six",
];
const WHENS: [&str; 6] = [
    "",
    r#"focus == "terminal""#,
    r#"focus == "input""#,
    r#"focus == "terminal" && x"#,
    r#"x || y"#,
    r#"focus != "input""#,
];
// assignable chords only
const CHORDS: [&str; 4] = ["ctrl+shift+a", "alt+left", "ctrl+shift+b", "f5"];

fn cid(i: usize) -> CommandId {
    CommandId::parse(CMDS[i]).unwrap()
}

fn random_source(r: &mut Rng) -> Source {
    match r.below(4) {
        0 => Source::User,
        1 => Source::Plugin(PluginId::parse("p").unwrap()),
        2 => Source::Plugin(PluginId::parse("q").unwrap()),
        _ => Source::Default,
    }
}

fn random_binding(r: &mut Rng) -> Binding {
    Binding::new(
        Chord::parse(CHORDS[r.below(CHORDS.len())]).unwrap(),
        cid(r.below(CMDS.len())),
        random_source(r),
    )
    .with_when(When::parse(WHENS[r.below(WHENS.len())]).unwrap())
}

fn random_ctx(r: &mut Rng) -> Context {
    let mut c = Context::default();
    match r.below(4) {
        0 => {}
        1 => c.set("focus", Value::Text("terminal".into())),
        2 => c.set("focus", Value::Text("input".into())),
        _ => c.set("focus", Value::Text("other".into())),
    }
    for k in ["x", "y"] {
        if r.flag() {
            c.set(k, Value::Bool(r.flag()));
        }
    }
    c
}

fn rank(s: &Source) -> u8 {
    match s {
        Source::Default => 0,
        Source::Plugin(_) => 1,
        Source::User => 2,
    }
}

/// The brute-force answer: the bindings that apply, the highest source among them, all of one
/// target or not.
fn model_lookup(km: &Keymap, chord: &Chord, ctx: &Context) -> Lookup {
    let overridden: BTreeSet<&CommandId> = km
        .all()
        .iter()
        .filter(|b| b.source == Source::User)
        .map(|b| &b.command)
        .collect();
    let live: Vec<&Binding> = km
        .all()
        .iter()
        .filter(|b| b.chord == *chord && b.when.eval(ctx))
        .filter(|b| {
            b.source == Source::User
                || (!overridden.contains(&b.command) && !km.is_unbound(&b.command))
        })
        .collect();
    let Some(top) = live.iter().map(|b| rank(&b.source)).max() else {
        return Lookup::None;
    };
    let top: Vec<&&Binding> = live.iter().filter(|b| rank(&b.source) == top).collect();
    let first = top[0];
    if top
        .iter()
        .all(|b| b.command == first.command && b.args == first.args)
    {
        Lookup::Run(first.command.clone(), first.args.clone())
    } else {
        Lookup::Ambiguous(
            top.iter()
                .map(|b| b.command.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
        )
    }
}

#[test]
fn lookup_matches_the_brute_force_model_and_conflicts_cover_every_ambiguity() {
    let mut r = Rng(21);
    let (mut ambiguous, mut runs, mut pairs) = (0, 0, 0);
    for n in 0..1500 {
        let mut km = Keymap::new();
        for _ in 0..r.below(14) {
            match r.below(10) {
                0 => {
                    let c = cid(r.below(CMDS.len()));
                    let chord = r.flag().then(|| Chord::parse(CHORDS[r.below(4)]).unwrap());
                    km.rebind(&c, chord).unwrap();
                }
                1 => km.reset(&cid(r.below(CMDS.len()))),
                2 => km.remove_plugin(&PluginId::parse("p").unwrap()),
                _ => km.add(random_binding(&mut r)).unwrap(),
            }
        }
        let conflicts = km.conflicts();
        for _ in 0..12 {
            let ctx = random_ctx(&mut r);
            for chord in CHORDS {
                let chord = Chord::parse(chord).unwrap();
                let got = km.lookup(&chord, &ctx);
                assert_eq!(got, model_lookup(&km, &chord, &ctx), "#{n} {chord} {ctx:?}");
                match &got {
                    Lookup::Ambiguous(_) => ambiguous += 1,
                    Lookup::Run(..) => runs += 1,
                    Lookup::None => {}
                }
                if let Lookup::Ambiguous(cmds) = &got {
                    // an ambiguity shows in the conflict list as an unresolved pair of its commands
                    assert!(
                        conflicts.iter().any(|c| c.chord == chord
                            && !c.resolved
                            && cmds.contains(&c.first.command)
                            && cmds.contains(&c.second.command)),
                        "#{n} {chord}: ambiguous {cmds:?} but no conflict in {conflicts:?}"
                    );
                }
                // a shadowed lower source also shows (resolved) when two sources apply
                let live: Vec<&Binding> = km
                    .all()
                    .iter()
                    .filter(|b| b.chord == chord && b.when.eval(&ctx))
                    .filter(|b| km.bindings_for(&b.command).contains(b))
                    .collect();
                for (i, a) in live.iter().enumerate() {
                    for b in &live[i + 1..] {
                        if a.command != b.command || a.args != b.args {
                            pairs += 1;
                            assert!(
                                conflicts.iter().any(|c| c.chord == chord
                                    && ((&c.first == *a && &c.second == *b)
                                        || (&c.first == *b && &c.second == *a))),
                                "#{n} {chord}: {a:?} and {b:?} apply together but are no conflict"
                            );
                        }
                    }
                }
            }
        }
        // would_conflict names every other command with a live binding on the chord that applies
        for chord in CHORDS {
            let chord = Chord::parse(chord).unwrap();
            let asker = cid(r.below(CMDS.len()));
            let found = km.would_conflict(&asker, &chord, &When::always());
            for b in km.all() {
                if b.chord == chord
                    && b.command != asker
                    && km.bindings_for(&b.command).contains(&b)
                {
                    assert!(
                        found.contains(&b.command),
                        "#{n}: {b:?} missing from {found:?}"
                    );
                }
            }
            assert!(!found.contains(&asker));
        }
    }
    // the generator reaches the interesting cases
    assert!(
        ambiguous > 100 && runs > 1000 && pairs > 100,
        "{ambiguous} {runs} {pairs}"
    );
}

#[test]
fn user_changes_survive_the_overrides_map_and_never_make_a_user_ambiguity() {
    let mut r = Rng(31);
    for n in 0..800 {
        // defaults on distinct chords, so only the user's actions can make an ambiguity
        let mut base = Keymap::new();
        for (i, chord) in CHORDS.iter().enumerate() {
            base.add(
                Binding::new(Chord::parse(chord).unwrap(), cid(i), Source::Default)
                    .with_when(When::parse(WHENS[r.below(3)]).unwrap()),
            )
            .unwrap();
        }
        let mut km = base.clone();
        for _ in 0..r.below(12) {
            let c = cid(r.below(CMDS.len()));
            match r.below(5) {
                0 => km.reset(&c),
                1 => km.rebind(&c, None).unwrap(),
                _ => km
                    .rebind(&c, Some(Chord::parse(CHORDS[r.below(4)]).unwrap()))
                    .unwrap(),
            }
        }
        // two user bindings of different commands on one chord that can apply together: never
        for ctx_n in 0..20 {
            let ctx = random_ctx(&mut r);
            for chord in CHORDS {
                let chord = Chord::parse(chord).unwrap();
                let users: BTreeSet<_> = km
                    .all()
                    .iter()
                    .filter(|b| b.source == Source::User && b.chord == chord && b.when.eval(&ctx))
                    .map(|b| b.command.clone())
                    .collect();
                assert!(users.len() <= 1, "#{n}/{ctx_n} {chord}: {users:?}");
            }
        }
        // the map reads back into the same behaviour
        let map: BTreeMap<String, String> = km.user_overrides();
        let mut again = base.clone();
        let issues = again.apply_overrides(&map);
        assert!(issues.is_empty(), "#{n}: {issues:?} for {map:?}");
        assert_eq!(again.user_overrides(), map, "#{n}");
        for _ in 0..10 {
            let ctx = random_ctx(&mut r);
            for chord in CHORDS {
                let chord = Chord::parse(chord).unwrap();
                assert_eq!(
                    again.lookup(&chord, &ctx),
                    km.lookup(&chord, &ctx),
                    "#{n} {chord} {ctx:?} map {map:?}"
                );
            }
        }
        // reset_all returns to the defaults
        km.reset_all();
        for _ in 0..10 {
            let ctx = random_ctx(&mut r);
            for chord in CHORDS {
                let chord = Chord::parse(chord).unwrap();
                assert_eq!(km.lookup(&chord, &ctx), base.lookup(&chord, &ctx));
            }
        }
    }
}

#[test]
fn hostile_overrides_are_reported_and_change_nothing_else() {
    let mut km = Keymap::new();
    km.add(Binding::new(
        Chord::parse("ctrl+shift+a").unwrap(),
        cid(0),
        Source::Default,
    ))
    .unwrap();
    let before = km.clone();
    let mut map = BTreeMap::new();
    for (k, v) in [
        ("Not An Id", "ctrl+shift+a"),
        ("a.one", "enter"),
        ("a.two", "ctrl+c"),
        ("a.two", "a"),
        ("b.three", &"ctrl+".repeat(100)),
        ("b.four", "ctrl+ctrl+x"),
        ("", "ctrl+x"),
        (&"x".repeat(500), "ctrl+shift+x"),
    ] {
        map.insert(k.to_owned(), v.to_owned());
    }
    let issues = km.apply_overrides(&map);
    assert_eq!(issues.len(), map.len(), "{issues:?}");
    assert!(issues.iter().all(|i| i.key.chars().count() <= 128));
    assert_eq!(km, before);
}
