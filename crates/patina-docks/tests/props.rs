// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of the bar layout (a small deterministic generator, no extra crate): any sequence of
//! customise-mode operations keeps the layout valid and in step with what exists, the JSON form
//! round-trips, and hostile layout files are refused without a crash.

use patina_docks::*;
use patina_ids::{ModuleId, MsgRef};
use patina_when::When;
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

fn item(id: &str, bar: Bar, order: i32, on: bool) -> BarItem {
    BarItem {
        id: id.into(),
        bar,
        title: MsgRef::new("t"),
        applies: When::always(),
        default_on: on,
        order,
        content: ItemContent::Text(MsgRef::new("x")),
    }
}

/// Three modules, items spread over the four bars, ids unique per owner.
fn modules(r: &mut Rng, per: usize) -> Vec<(ModuleId, Contributions)> {
    ["alpha", "beta", "plugin.gamma"]
        .iter()
        .map(|name| {
            let mut c = Contributions::default();
            for i in 0..r.below(per + 1) {
                let on = r.flag();
                let order = r.below(5) as i32 - 2;
                match r.below(4) {
                    0 => c
                        .top_items
                        .push(item(&format!("i{i}"), Bar::TopBar, order, on)),
                    1 => c
                        .header_items
                        .push(item(&format!("i{i}"), Bar::PaneHeader, order, on)),
                    2 => c
                        .footer_items
                        .push(item(&format!("i{i}"), Bar::PaneFooter, order, on)),
                    _ => c
                        .status_items
                        .push(item(&format!("i{i}"), Bar::StatusBar, order, on)),
                }
            }
            (ModuleId((*name).to_owned()), c)
        })
        .collect()
}

fn active(parts: &[(ModuleId, Contributions)], off: &BTreeSet<usize>) -> ActiveContributions {
    ActiveContributions::build(
        parts
            .iter()
            .enumerate()
            .filter(|(i, _)| !off.contains(i))
            .map(|(_, (m, c))| (m, c)),
    )
}

fn all_refs(a: &ActiveContributions) -> Vec<(Bar, ItemRef)> {
    Bar::ALL
        .into_iter()
        .flat_map(|b| {
            a.bar_items(b).iter().map(move |i| {
                (
                    b,
                    ItemRef {
                        owner: i.owner.clone(),
                        item: i.value.id.clone(),
                    },
                )
            })
        })
        .collect()
}

fn check_resolved(layout: &BarLayout, a: &ActiveContributions, at: &str) {
    let res = layout.resolve(a);
    res.layout
        .validate()
        .unwrap_or_else(|e| panic!("{at}: {e}"));
    let mut placed = BTreeSet::new();
    for bar in Bar::ALL {
        for r in res.layout.bar(bar) {
            let i = a
                .item(r)
                .unwrap_or_else(|| panic!("{at}: {r:?} does not exist"));
            assert_eq!(i.value.bar, bar, "{at}: {r:?} in the wrong bar");
            assert!(placed.insert(r.clone()), "{at}: {r:?} twice");
        }
    }
    // every default-on item is there or was taken out by the user
    for (bar, r) in all_refs(a) {
        let on = a.item(&r).unwrap().value.default_on;
        if on && !layout.removed.contains(&r) && layout.bar(bar).len() < 60 {
            assert!(placed.contains(&r), "{at}: default-on {r:?} is missing");
        }
        // an item the user removed is never put back by resolving
        if layout.removed.contains(&r) && !layout.bar(bar).contains(&r) {
            assert!(!placed.contains(&r), "{at}: removed {r:?} came back");
        }
    }
    // resolving what resolved changes nothing more
    let again = res.layout.resolve(a);
    assert!(
        again.dropped.is_empty() && again.appended.is_empty(),
        "{at}"
    );
    assert_eq!(again.layout, res.layout, "{at}");
    // the same through `defaults` and `visible_items`
    let ctx = patina_when::Context::default();
    for bar in Bar::ALL {
        let shown = a.visible_items(bar, layout, &ctx);
        assert_eq!(shown.len(), res.layout.bar(bar).len(), "{at}");
    }
}

#[test]
fn any_sequence_of_edits_keeps_the_layout_valid_and_resolvable() {
    let mut r = Rng(1);
    for n in 0..500 {
        let parts = modules(&mut r, 6);
        let mut off = BTreeSet::new();
        let mut a = active(&parts, &off);
        let mut layout = BarLayout::default();
        for step in 0..40 {
            let at = format!("#{n}/{step}");
            let refs = all_refs(&a);
            match r.below(8) {
                0 | 1 => {
                    if !refs.is_empty() {
                        let (bar, rf) = refs[r.below(refs.len())].clone();
                        // a drop into the wrong bar is refused and changes nothing
                        let target = if r.below(4) == 0 {
                            Bar::ALL[r.below(4)]
                        } else {
                            bar
                        };
                        let before = layout.clone();
                        let res = layout.insert(&a, target, rf.clone(), r.below(10));
                        if target != bar {
                            assert_eq!(res, Err(BarError::WrongBar(rf)), "{at}");
                            assert_eq!(layout, before, "{at}");
                        } else {
                            res.unwrap();
                            assert_eq!(layout.bar(bar).iter().filter(|x| **x == rf).count(), 1);
                            assert!(!layout.removed.contains(&rf));
                        }
                    }
                }
                2 => {
                    let bar = Bar::ALL[r.below(4)];
                    let len = layout.bar(bar).len();
                    let (from, to) = (r.below(len + 1), r.below(len + 1));
                    let before = layout.clone();
                    let sorted = {
                        let mut v = layout.bar(bar).clone();
                        v.sort();
                        v
                    };
                    match layout.move_item(bar, from, to) {
                        Ok(()) => {
                            let mut v = layout.bar(bar).clone();
                            v.sort();
                            assert_eq!(v, sorted, "{at}: a move keeps the same items");
                        }
                        Err(_) => assert_eq!(layout, before, "{at}"),
                    }
                }
                3 => {
                    let bar = Bar::ALL[r.below(4)];
                    let len = layout.bar(bar).len();
                    let before = layout.clone();
                    match layout.remove(bar, r.below(len + 1)) {
                        Ok(rf) => assert!(layout.removed.contains(&rf), "{at}"),
                        Err(_) => assert_eq!(layout, before, "{at}"),
                    }
                }
                4 => layout.reset(),
                5 => {
                    // a module is switched on or off: what is stored keeps its place
                    let i = r.below(parts.len());
                    if !off.remove(&i) {
                        off.insert(i);
                    }
                    a = active(&parts, &off);
                }
                6 => {
                    // what is shown is stored back (the app stores the user's layout, not this)
                    layout = layout.resolve(&a).layout;
                }
                _ => {}
            }
            layout.validate().unwrap_or_else(|e| panic!("{at}: {e}"));
            check_resolved(&layout, &a, &at);
            // the file form reads back as it was
            let json = layout.to_json();
            assert_eq!(
                BarLayout::from_json(&json).as_ref(),
                Ok(&layout),
                "{at}\n{json}"
            );
        }
        // everything on again: the items of the modules that were off are back where they were
        let all_on = active(&parts, &BTreeSet::new());
        check_resolved(&layout, &all_on, &format!("#{n} all on"));
    }
}

#[test]
fn hostile_layout_files_are_refused_or_valid() {
    let mut r = Rng(2);
    let mut parts = modules(&mut r, 6);
    parts[0]
        .1
        .top_items
        .push(item("seed", Bar::TopBar, 0, true));
    let a = active(&parts, &BTreeSet::new());
    let mut layout = BarLayout::default();
    layout.reset();
    let base = layout.resolve(&a).layout.to_json();
    let bytes = base.as_bytes();
    for i in 0..bytes.len() {
        for b in [b' ', b'"', b'{', b'}', b'[', b']', b',', b'0', 0xc3] {
            let mut v = bytes.to_vec();
            v[i] = b;
            if let Ok(s) = String::from_utf8(v) {
                if let Ok(l) = BarLayout::from_json(&s) {
                    l.validate().unwrap();
                    let _ = l.resolve(&a);
                }
            }
        }
    }
    for hostile in [
        "".to_owned(),
        "null".into(),
        "[]".into(),
        "{}".into(),
        r#"{"format":2,"top":[],"pane_header":[],"pane_footer":[],"status":[]}"#.into(),
        r#"{"format":1,"top":[],"pane_header":[],"pane_footer":[],"status":[],"x":1}"#.into(),
        r#"{"format":1,"top":[{"owner":"A b","item":"x"}],"pane_header":[],"pane_footer":[],"status":[]}"#.into(),
        r#"{"format":1,"top":[{"owner":"a","item":"x"},{"owner":"a","item":"x"}],"pane_header":[],"pane_footer":[],"status":[]}"#.into(),
        r#"{"format":1,"top":[{"owner":"a","item":"x"}],"pane_header":[],"pane_footer":[],"status":[],"removed":[{"owner":"a","item":"x"}]}"#.into(),
        format!(
            r#"{{"format":1,"top":[{}],"pane_header":[],"pane_footer":[],"status":[]}}"#,
            vec![r#"{"owner":"a","item":"x"}"#; 5000].join(",")
        ),
        format!(
            r#"{{"format":1,"top":[{}],"pane_header":[],"pane_footer":[],"status":[]}}"#,
            (0..65).map(|i| format!(r#"{{"owner":"a","item":"i{i}"}}"#)).collect::<Vec<_>>().join(",")
        ),
        "[".repeat(100_000),
    ] {
        assert!(BarLayout::from_json(&hostile).is_err(), "{}", &hostile[..hostile.len().min(80)]);
    }
}
