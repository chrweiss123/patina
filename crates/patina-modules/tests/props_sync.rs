// SPDX-License-Identifier: GPL-3.0-or-later
//! Switching modules on and off and feeding the result into the command registry, the keymap
//! and the settings schema (`patina_docks::apply_commands`, `schema_of`): after any sequence of
//! switches the three show exactly what the enabled modules add, and the user's own shortcuts
//! survive (a small deterministic generator, no extra crate).

use patina_commands::{
    Binding, Caller, Chord, Command, Keymap, Lookup, NoRights, Registry as Commands, RunError,
    Source,
};
use patina_docks::{apply_commands, schema_of, Contributions};
use patina_ids::{CommandId, ModuleId, MsgRef};
use patina_modules::*;
use patina_settings::{Item, Kind as SKind, Section, Value};
use patina_when::Context;
use std::collections::BTreeSet;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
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

const NAMES: [&str; 5] = ["a", "b", "c", "d", "e"];
const CHORDS: [&str; 5] = [
    "ctrl+shift+a",
    "ctrl+shift+b",
    "ctrl+shift+c",
    "ctrl+shift+d",
    "ctrl+shift+e",
];

fn manifest(i: usize, needs: Vec<ModuleId>) -> ModuleManifest {
    let name = NAMES[i];
    let mut c = Contributions::default();
    c.commands
        .push(Command::new(&format!("{name}.run"), name, "t", "x").unwrap());
    c.bindings.push(Binding::new(
        Chord::parse(CHORDS[i]).unwrap(),
        CommandId(format!("{name}.run")),
        Source::Default,
    ));
    c.settings.push(
        Section::new(&format!("{name}.main"), name, "title", 10 + i as u32).item(Item::new(
            &format!("{name}.main.flag"),
            "flag",
            SKind::Bool,
            Value::Bool(false),
        )),
    );
    ModuleManifest {
        id: ModuleId(name.to_owned()),
        title: MsgRef::new("title"),
        summary: MsgRef::new("summary"),
        default_on: false,
        contributes: c,
        needs,
        kind: Kind::Builtin,
    }
}

#[test]
fn registry_keymap_and_schema_follow_the_switches() {
    let mut r = Rng(1);
    for n in 0..400 {
        let mut reg = Registry::new(Box::new(|_, _| true));
        for i in 0..NAMES.len() {
            // a module may need an earlier one: no cycles
            let needs = if i > 0 && r.below(3) == 0 {
                vec![ModuleId(NAMES[r.below(i)].to_owned())]
            } else {
                vec![]
            };
            reg.add(manifest(i, needs)).unwrap();
        }
        let mut commands = Commands::new();
        let mut keymap = Keymap::new();
        // the user's shortcuts: command index to chord; a chord belongs to the newest command
        let mut user: std::collections::BTreeMap<usize, &str> = Default::default();
        let mut lost: BTreeSet<usize> = BTreeSet::new();
        for step in 0..30 {
            let at = format!("#{n}/{step}");
            let i = r.below(NAMES.len());
            match r.below(6) {
                0..=2 => {
                    let _ = reg.set_enabled(&ModuleId(NAMES[i].to_owned()), true);
                }
                3 | 4 => {
                    let _ = reg.set_enabled(&ModuleId(NAMES[i].to_owned()), false);
                }
                _ => {
                    // the user moves the shortcut of a command to a free chord
                    let chord = ["ctrl+alt+x", "ctrl+alt+y"][r.below(2)];
                    keymap
                        .rebind(
                            &CommandId(format!("{}.run", NAMES[i])),
                            Some(Chord::parse(chord).unwrap()),
                        )
                        .unwrap();
                    // the one that had the chord loses its shortcut altogether, its default too
                    let losers: Vec<usize> = user
                        .iter()
                        .filter(|(k, c)| **c == chord && **k != i)
                        .map(|(k, _)| *k)
                        .collect();
                    for k in losers {
                        user.remove(&k);
                        lost.insert(k);
                    }
                    lost.remove(&i);
                    user.insert(i, chord);
                }
            }
            let active = reg.active();
            apply_commands(&active, &mut commands, &mut keymap)
                .unwrap_or_else(|e| panic!("{at}: {e:?}"));
            let on: BTreeSet<usize> = (0..NAMES.len())
                .filter(|j| reg.is_enabled(&ModuleId(NAMES[*j].to_owned())))
                .collect();
            let ctx = Context::default();
            // offered: exactly the commands of the modules that are on
            let offered: BTreeSet<String> = commands
                .visible(&ctx)
                .iter()
                .map(|c| c.id.to_string())
                .collect();
            let want: BTreeSet<String> = on.iter().map(|j| format!("{}.run", NAMES[*j])).collect();
            assert_eq!(offered, want, "{at}");
            for j in 0..NAMES.len() {
                let id = CommandId(format!("{}.run", NAMES[j]));
                let res = commands.authorize(
                    &id,
                    &patina_commands::Args::new(),
                    &ctx,
                    &Caller::User,
                    &NoRights,
                );
                if on.contains(&j) {
                    assert!(res.is_ok(), "{at}: {id}");
                } else if let Some(c) = commands.get(&id) {
                    // known but switched off: a caller learns "switched off", never "unknown"
                    let _ = c;
                    assert!(
                        matches!(res, Err(RunError::Disabled(_))),
                        "{at}: {id}: {res:?}"
                    );
                }
                // the default shortcut works exactly while the module is on, unless the user moved it
                let moved = user.contains_key(&j) || lost.contains(&j);
                let found = keymap.lookup(&Chord::parse(CHORDS[j]).unwrap(), &ctx);
                if on.contains(&j) && !moved {
                    assert_eq!(
                        found,
                        Lookup::Run(id.clone(), Default::default()),
                        "{at} j={j} user={user:?} lost={lost:?}"
                    );
                } else {
                    assert_eq!(found, Lookup::None, "{at}: {}", CHORDS[j]);
                }
            }
            // the user's own shortcut stays whether the module is on or off
            for (k, chord) in &user {
                let found = keymap.lookup(&Chord::parse(chord).unwrap(), &ctx);
                assert_eq!(
                    found,
                    Lookup::Run(CommandId(format!("{}.run", NAMES[*k])), Default::default()),
                    "{at}"
                );
            }
            // the settings schema: the sections of the modules that are on
            let schema = schema_of(&active).unwrap_or_else(|e| panic!("{at}: {e:?}"));
            let keys: BTreeSet<String> = schema.items().map(|i| i.key.clone()).collect();
            let want: BTreeSet<String> = on
                .iter()
                .map(|j| format!("{}.main.flag", NAMES[*j]))
                .collect();
            assert_eq!(keys, want, "{at}");
            let _ = r.flag();
        }
    }
}
