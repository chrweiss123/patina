// SPDX-License-Identifier: GPL-3.0-or-later
//! Random page and dock operations against a small model, and byte-level damage of saved files
//! (a small deterministic generator, no extra crate). `props.rs` covers the pane tree; this file
//! covers what it does not: page order and the active page, close and reopen, docks and their
//! widths, and hostile or damaged JSON.

use patina_layout::*;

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

fn tabs(w: &Window) -> Vec<TabId> {
    w.pages.iter().map(|p| p.id).collect()
}

#[test]
fn pages_keep_their_order_and_the_active_page() {
    let mut r = Rng(1);
    for n in 0..300 {
        let mut w = Window::new(Leaf::new(PaneId(1), PaneKind::terminal()));
        // the closed panes, to bring them back (undo of closing)
        let mut closed: Vec<Vec<Leaf>> = Vec::new();
        for step in 0..60 {
            let at = format!("#{n}/{step}");
            let before = w.clone();
            let ids = tabs(&w);
            let active_id = ids[w.active];
            match r.below(8) {
                0 | 1 => {
                    let leaf = w.new_leaf(PaneKind::terminal());
                    let title = r.flag().then(|| format!("t{step}"));
                    let id = w.add_page(leaf, title).unwrap();
                    assert_eq!(*tabs(&w).last().unwrap(), id, "{at}");
                    assert_eq!(
                        tabs(&w)[w.active],
                        active_id,
                        "{at}: adding does not switch"
                    );
                    assert!(!ids.contains(&id), "{at}: a tab id is never reused");
                }
                2 => {
                    let t = ids[r.below(ids.len())];
                    match w.close_page(t) {
                        Ok(leaves) => {
                            assert!(!leaves.is_empty(), "{at}");
                            assert!(!tabs(&w).contains(&t));
                            if t != active_id {
                                assert_eq!(
                                    tabs(&w)[w.active],
                                    active_id,
                                    "{at}: the active page stays"
                                );
                            }
                            closed.push(leaves);
                        }
                        Err(_) => assert_eq!(w, before, "{at}"),
                    }
                }
                3 => {
                    // reopen: each closed pane comes back as its own page, with its state
                    if let Some(leaves) = closed.pop() {
                        for l in leaves {
                            let id = l.id;
                            let state = l.state.clone();
                            w.add_page(l, None).unwrap();
                            assert_eq!(w.pane(id).map(|p| p.state.clone()), Some(state), "{at}");
                        }
                    }
                }
                4 => {
                    let t = ids[r.below(ids.len())];
                    let to = r.below(ids.len() + 2);
                    w.move_page(t, to).unwrap();
                    let mut a = tabs(&w);
                    let mut b = ids.clone();
                    a.sort();
                    b.sort();
                    assert_eq!(a, b, "{at}: a move keeps the pages");
                    assert_eq!(
                        tabs(&w)[w.active],
                        active_id,
                        "{at}: the active page stays the same page"
                    );
                    assert_eq!(tabs(&w)[to.min(ids.len() - 1)], t, "{at}");
                }
                5 => {
                    let i = r.below(ids.len() + 1);
                    match w.set_active(i) {
                        Ok(()) => assert_eq!(tabs(&w)[w.active], ids[i], "{at}"),
                        Err(_) => assert_eq!(w, before, "{at}"),
                    }
                }
                6 => {
                    // activate a pane: its page becomes the active one, the pane the focus
                    let all: Vec<PaneId> = w.panes().map(|l| l.id).collect();
                    let p = all[r.below(all.len())];
                    w.activate_pane(p).unwrap();
                    assert_eq!(w.page_index_of(p), Some(w.active), "{at}");
                    assert_eq!(w.pages[w.active].focus, p, "{at}");
                }
                _ => {
                    let t = ids[r.below(ids.len())];
                    w.equalize(t).unwrap();
                }
            }
            w.validate()
                .unwrap_or_else(|e| panic!("{at}: {e}\n{}", w.to_json()));
            if step % 7 == 0 {
                assert_eq!(Window::from_json(&w.to_json()).as_ref(), Ok(&w), "{at}");
            }
        }
    }
}

#[test]
fn docks_keep_every_view_in_one_place_and_the_width_in_range() {
    let mut r = Rng(2);
    for n in 0..300 {
        let mut w = Window::new(Leaf::new(PaneId(1), PaneKind::terminal()));
        let views: Vec<ViewId> = (0..6).map(|i| ViewId(format!("m.v{i}"))).collect();
        for step in 0..60 {
            let at = format!("#{n}/{step}");
            let before = w.clone();
            let v = &views[r.below(views.len())];
            let dock = [DockId::LEFT, DockId::RIGHT, DockId(2)][r.below(3)];
            match r.below(7) {
                0 | 1 => {
                    let res = w.dock_view(v.clone(), dock, r.below(8));
                    if dock == DockId(2) {
                        assert_eq!(res, Err(LayoutError::NoSuchDock(dock)), "{at}");
                        assert_eq!(w, before, "{at}");
                    } else {
                        res.unwrap();
                        let d = w.dock(dock).unwrap();
                        assert_eq!(
                            d.views[d.active], *v,
                            "{at}: the moved view is the shown one"
                        );
                    }
                }
                2 => {
                    let was = before.left.views.contains(v) || before.right.views.contains(v);
                    assert_eq!(w.undock_view(v), was, "{at}");
                }
                3 => {
                    let i = r.below(5);
                    match w.dock_activate(dock, i) {
                        Ok(()) => assert_eq!(w.dock(dock).unwrap().active, i, "{at}"),
                        Err(_) => assert_eq!(w, before, "{at}"),
                    }
                }
                4 => {
                    let width = [f32::NAN, f32::INFINITY, -5.0, 0.0, 50.0, 300.0, 1e9][r.below(7)];
                    match w.set_dock_width(dock, width) {
                        Ok(()) => {
                            let got = w.dock(dock).unwrap().width;
                            assert!(
                                (MIN_DOCK_WIDTH..=MAX_DOCK_WIDTH).contains(&got),
                                "{at}: {got}"
                            );
                        }
                        Err(_) => assert_eq!(w, before, "{at}"),
                    }
                }
                5 => {
                    let _ = w.set_dock_visible(dock, r.flag());
                }
                _ => {
                    let page = w.pages[0].id;
                    let kind = PaneKind(format!("m.pane{}", r.below(3)));
                    let edge =
                        [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom, Edge::Into][r.below(5)];
                    match w.view_to_pane(v, kind, page, edge) {
                        Ok(p) => {
                            assert!(
                                !w.left.views.contains(v) && !w.right.views.contains(v),
                                "{at}"
                            );
                            assert_eq!(w.pages[0].focus, p, "{at}");
                        }
                        Err(_) => {
                            // a failed turn into a pane changes nothing but the id counter
                            let mut a = w.clone();
                            a.next_pane = before.next_pane;
                            assert_eq!(a, before, "{at}");
                        }
                    }
                }
            }
            w.validate()
                .unwrap_or_else(|e| panic!("{at}: {e}\n{}", w.to_json()));
            // a view is in one dock only, and each dock's active index is in range
            for v in &views {
                let n =
                    usize::from(w.left.views.contains(v)) + usize::from(w.right.views.contains(v));
                assert!(n <= 1, "{at}: {v:?} in {n} docks");
            }
            for d in [&w.left, &w.right] {
                assert!(
                    d.views.is_empty() && d.active == 0 || d.active < d.views.len(),
                    "{at}"
                );
            }
            if step % 9 == 0 {
                assert_eq!(Window::from_json(&w.to_json()).as_ref(), Ok(&w), "{at}");
            }
        }
    }
}

/// A saved file with a byte changed, removed or doubled: refused, or loaded and valid; never a
/// panic, and what loads saves and loads again unchanged.
#[test]
fn damaged_saved_windows_are_refused_or_valid() {
    let mut r = Rng(3);
    let mut w = Window::new(Leaf::new(PaneId(1), PaneKind::terminal()));
    for i in 0..3 {
        let l = w.new_leaf(PaneKind(format!("m.p{i}")));
        let t = w.pages[0].id;
        let target = w.pages[0].focus;
        let _ = t;
        w.split(target, Axis::Horizontal, l, true).unwrap();
        let l = w.new_leaf(PaneKind::terminal());
        w.add_page(l, Some(format!("tab {i}"))).unwrap();
    }
    w.dock_view(ViewId("m.tree".into()), DockId::LEFT, 0)
        .unwrap();
    w.dock_view(ViewId("m.list".into()), DockId::RIGHT, 0)
        .unwrap();
    let json = w.to_json();
    assert_eq!(Window::from_json(&json).as_ref(), Ok(&w));
    let bytes = json.as_bytes();
    let mut loaded = 0;
    for i in 0..bytes.len() {
        for edit in 0..4 {
            let mut v = bytes.to_vec();
            match edit {
                0 => v[i] = b"0\"{}[],:-9e\\ x"[r.below(14)],
                1 => {
                    v.remove(i);
                }
                2 => v.insert(i, v[i]),
                _ => {
                    v.truncate(i);
                }
            }
            let Ok(s) = String::from_utf8(v) else {
                continue;
            };
            if let Ok(w2) = Window::from_json(&s) {
                loaded += 1;
                w2.validate().unwrap();
                let again =
                    Window::from_json(&w2.to_json()).expect("a loaded window saves and loads");
                assert_eq!(again, w2);
                // and it can be operated on
                let mut w3 = w2.clone();
                let p = w3.pages[w3.active].focus;
                let l = w3.new_leaf(PaneKind::terminal());
                let _ = w3.split(p, Axis::Vertical, l, false);
                w3.validate().unwrap();
            }
        }
    }
    // some edits are harmless (a changed title, a number): the loader is not refusing everything
    assert!(loaded > 10, "{loaded}");
}
