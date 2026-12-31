// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of the module registry (a small deterministic generator, no extra crate): any
//! sequence of add, switch on, switch off, remove and refresh keeps "a module that is on has its
//! needs on", reports exactly what changed, and the diffs add up to what is active.

use patina_docks::{Bar, BarItem, Contributions, ItemContent};
use patina_ids::{ModuleId, MsgRef};
use patina_modules::*;
use patina_when::When;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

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

const NAMES: [&str; 6] = ["a", "b", "c", "d", "plugin.p", "plugin.q"];

fn id(i: usize) -> ModuleId {
    ModuleId(NAMES[i].to_owned())
}

fn manifest(r: &mut Rng, i: usize) -> ModuleManifest {
    let mut c = Contributions::default();
    for k in 0..r.below(3) {
        c.top_items.push(BarItem {
            id: format!("i{k}"),
            bar: Bar::TopBar,
            title: MsgRef::new("t"),
            applies: When::always(),
            default_on: r.flag(),
            order: 0,
            content: ItemContent::Text(MsgRef::new("x")),
        });
    }
    let mut needs = Vec::new();
    for j in 0..NAMES.len() {
        if j != i && r.below(5) == 0 {
            needs.push(id(j));
        }
    }
    ModuleManifest {
        id: id(i),
        title: MsgRef::new("title"),
        summary: MsgRef::new("summary"),
        default_on: r.flag(),
        contributes: c,
        needs,
        kind: if NAMES[i].starts_with("plugin.") {
            Kind::Plugin
        } else {
            Kind::Builtin
        },
    }
}

#[test]
fn any_sequence_keeps_the_needs_closed_and_the_diffs_add_up() {
    let mut r = Rng(1);
    let (mut refused_cycles, mut switched_off_by_need) = (0, 0);
    for n in 0..800 {
        let allowed: Arc<Mutex<BTreeSet<String>>> = Arc::default();
        let a2 = allowed.clone();
        let mut reg = Registry::new(Box::new(move |m, _| {
            a2.lock().unwrap().contains(m.as_str())
        }));
        // the diffs applied one after the other, from nothing
        let mut shown = BTreeSet::new();
        let apply = |reg: &Registry, d: &ActiveDiff, shown: &mut BTreeSet<ContribKey>, at: &str| {
            for k in &d.added {
                assert!(shown.insert(k.clone()), "{at}: {k:?} added twice");
            }
            for k in &d.removed {
                assert!(shown.remove(k), "{at}: {k:?} removed but not there");
            }
            assert_eq!(*shown, reg.active().keys(), "{at}: the diffs add up");
        };
        for step in 0..40 {
            let at = format!("#{n}/{step}");
            let i = r.below(NAMES.len());
            let before: BTreeSet<ModuleId> = (0..NAMES.len())
                .map(id)
                .filter(|m| reg.is_enabled(m))
                .collect();
            match r.below(7) {
                0 | 1 => {
                    let m = manifest(&mut r, i);
                    let res = reg.add(m);
                    if matches!(res, Err(ModuleError::Cycle(_))) {
                        refused_cycles += 1;
                    }
                    if res.is_ok() {
                        assert!(
                            reg.manifest(&id(i)).is_some() && !reg.is_enabled(&id(i)),
                            "{at}"
                        );
                    }
                }
                2 | 3 => {
                    if let Ok(s) = reg.set_enabled(&id(i), true) {
                        let now: BTreeSet<ModuleId> = (0..NAMES.len())
                            .map(id)
                            .filter(|m| reg.is_enabled(m))
                            .collect();
                        let changed: BTreeSet<ModuleId> =
                            now.symmetric_difference(&before).cloned().collect();
                        assert_eq!(
                            s.switched.iter().cloned().collect::<BTreeSet<_>>(),
                            changed,
                            "{at}"
                        );
                        assert_eq!(s.switched.len(), changed.len(), "{at}: once each");
                        apply(&reg, &s.diff, &mut shown, &at);
                    }
                }
                4 => {
                    let dependants = reg.dependants(&id(i));
                    let was_on = reg.is_enabled(&id(i));
                    if let Ok(s) = reg.set_enabled(&id(i), false) {
                        assert!(!reg.is_enabled(&id(i)), "{at}");
                        if was_on {
                            // the module itself is last, its enabled dependants went first
                            assert_eq!(s.switched.last(), Some(&id(i)), "{at}");
                            let went: BTreeSet<_> =
                                s.switched[..s.switched.len() - 1].iter().cloned().collect();
                            assert_eq!(
                                went,
                                dependants.iter().cloned().collect::<BTreeSet<_>>(),
                                "{at}"
                            );
                            switched_off_by_need += went.len();
                            // a module goes off after everything that needs it
                            for (pos, m) in s.switched.iter().enumerate() {
                                let needs =
                                    reg.manifest(m).map(|x| x.needs.clone()).unwrap_or_default();
                                for later in &s.switched[..pos] {
                                    assert!(
                                        !needs.contains(later),
                                        "{at}: {m} went off before {later}"
                                    );
                                }
                            }
                        } else {
                            assert!(s.switched.is_empty(), "{at}");
                        }
                        apply(&reg, &s.diff, &mut shown, &at);
                    }
                }
                5 => {
                    if let Ok(s) = reg.remove(&id(i)) {
                        assert!(reg.manifest(&id(i)).is_none(), "{at}");
                        apply(&reg, &s.diff, &mut shown, &at);
                    }
                }
                _ => {
                    match r.below(3) {
                        0 => {
                            let s = reg.enable_defaults();
                            apply(&reg, &s.diff, &mut shown, &at);
                        }
                        _ => {
                            // the user grants or takes back the dock rights of a plugin
                            let name = NAMES[4 + r.below(2)].to_owned();
                            let mut g = allowed.lock().unwrap();
                            if !g.remove(&name) {
                                g.insert(name);
                            }
                            drop(g);
                            let d = reg.refresh();
                            apply(&reg, &d, &mut shown, &at);
                        }
                    }
                }
            }
            // the invariants after every step
            for j in 0..NAMES.len() {
                let m = id(j);
                if reg.is_enabled(&m) {
                    let man = reg
                        .manifest(&m)
                        .unwrap_or_else(|| panic!("{at}: {m} is on but gone"));
                    for need in &man.needs {
                        assert!(reg.is_enabled(need), "{at}: {m} is on without {need}");
                    }
                }
            }
            // a plugin never has a contribution at a point it has no right for
            let act = reg.active();
            for o in &act.top_items {
                if o.owner.as_str().starts_with("plugin.") {
                    assert!(allowed.lock().unwrap().contains(o.owner.as_str()), "{at}");
                }
            }
            // the modules page lists them by id, each once
            let ids: Vec<_> = reg.modules().map(|m| m.id.clone()).collect();
            assert!(ids.windows(2).all(|w| w[0] < w[1]), "{at}");
        }
    }
    assert!(
        refused_cycles > 10 && switched_off_by_need > 10,
        "{refused_cycles} {switched_off_by_need}"
    );
}

#[test]
fn ids_that_overlap_or_have_the_wrong_shape_are_refused() {
    let mut r = Rng(2);
    let mut reg = Registry::new(Box::new(|_, _| true));
    let mk = |idv: &str, kind| ModuleManifest {
        id: ModuleId(idv.to_owned()),
        title: MsgRef::new("t"),
        summary: MsgRef::new("s"),
        default_on: false,
        contributes: Contributions::default(),
        needs: vec![],
        kind,
    };
    reg.add(mk("files", Kind::Builtin)).unwrap();
    reg.add(mk("plugin.alarm", Kind::Plugin)).unwrap();
    for (bad, kind) in [
        ("files.sub", Kind::Builtin),
        ("file", Kind::Builtin), // not a prefix at a dot: this one is allowed
        ("plugin", Kind::Builtin),
        ("plugin.x", Kind::Builtin),
        ("x", Kind::Plugin),
        ("plugin.", Kind::Plugin),
        ("plugin.alarm.sub", Kind::Plugin),
        ("Files", Kind::Builtin),
        ("", Kind::Builtin),
        ("a..b", Kind::Builtin),
    ] {
        let ok = reg.add(mk(bad, kind)).is_ok();
        assert_eq!(ok, bad == "file", "{bad:?}");
        let _ = r.next();
    }
}
