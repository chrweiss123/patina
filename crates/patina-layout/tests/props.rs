// SPDX-License-Identifier: GPL-3.0-or-later
//! Random operation sequences (a small deterministic generator, no extra crate): every state is
//! valid, a failed operation changes nothing, the JSON form round-trips, and the rectangles tile.

use patina_layout::*;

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
    fn pick<T: Copy>(&mut self, v: &[T]) -> Option<T> {
        (!v.is_empty()).then(|| v[self.below(v.len())])
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn kind() -> PaneKind {
    PaneKind::terminal()
}

fn ids(w: &Window) -> Vec<PaneId> {
    w.panes().map(|l| l.id).collect()
}

fn area_of(g: &Geometry, w: &Window, tab: TabId) -> f32 {
    let _ = (w, tab);
    g.panes.iter().map(|(_, r)| r.width * r.height).sum::<f32>()
        + g.dividers
            .iter()
            .map(|d| d.rect.width * d.rect.height)
            .sum::<f32>()
}

fn overlap(a: &Rect, b: &Rect) -> f32 {
    let w = a.right().min(b.right()) - a.x.max(b.x);
    let h = a.bottom().min(b.bottom()) - a.y.max(b.y);
    if w > 0.0 && h > 0.0 {
        w * h
    } else {
        0.0
    }
}

/// Panes and dividers cover the area exactly and do not overlap.
fn assert_tiles(w: &Window, size: Size) {
    for p in &w.pages {
        let g = w.geometry(p.id, size);
        let total = size.width * size.height;
        let sum = area_of(&g, w, p.id);
        assert!(
            (sum - total).abs() <= 1e-3 * total.max(1.0),
            "area {sum} of {total}: {g:?}"
        );
        let rects: Vec<Rect> = g
            .panes
            .iter()
            .map(|(_, r)| *r)
            .chain(g.dividers.iter().map(|d| d.rect))
            .collect();
        for (i, a) in rects.iter().enumerate() {
            assert!(
                a.x >= -1e-3
                    && a.y >= -1e-3
                    && a.right() <= size.width + 1e-3
                    && a.bottom() <= size.height + 1e-3
            );
            for b in &rects[i + 1..] {
                assert!(overlap(a, b) <= 1e-2, "{a:?} overlaps {b:?}");
            }
        }
        // every shown pane is a pane of the page, none twice
        for (id, _) in &g.panes {
            assert!(p.contains(*id));
        }
    }
}

fn step(w: &mut Window, r: &mut Rng) {
    let all = ids(w);
    let size = Size {
        width: 400.0 + r.unit() * 1500.0,
        height: 300.0 + r.unit() * 900.0,
    };
    let before = w.clone();
    let res: Result<(), LayoutError> = match r.below(15) {
        0..=2 => {
            let target = r.pick(&all).unwrap();
            let leaf = w.new_leaf(kind());
            let axis = if r.below(2) == 0 {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
            w.split(target, axis, leaf, r.below(2) == 0)
        }
        3 | 4 => w.close(r.pick(&all).unwrap()).map(|_| ()),
        5 | 6 => {
            let edge = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom, Edge::Into][r.below(5)];
            w.move_pane(r.pick(&all).unwrap(), r.pick(&all).unwrap(), edge)
        }
        7 => w.swap(r.pick(&all).unwrap(), r.pick(&all).unwrap()),
        8 | 9 => {
            let g = w.geometry(w.pages[w.active].id, size);
            match r.pick(&(0..g.dividers.len()).collect::<Vec<_>>()) {
                Some(i) => {
                    let d = &g.dividers[i];
                    let delta = (r.unit() - 0.5) * 2.0;
                    w.resize(&d.path, d.index, delta)
                }
                None => Ok(()),
            }
        }
        10 => w.toggle_zoom(r.pick(&all).unwrap()).map(|_| ()),
        11 => w.set_focus(r.pick(&all).unwrap()),
        12 => {
            if r.below(2) == 0 {
                let leaf = w.new_leaf(kind());
                w.add_page(leaf, Some("t".into())).map(|_| ())
            } else {
                let t = w.pages[r.below(w.pages.len())].id;
                w.close_page(t).map(|_| ())
            }
        }
        13 => {
            let v = ViewId(format!("files.v{}", r.below(6)));
            let dock = if r.below(2) == 0 {
                DockId::LEFT
            } else {
                DockId::RIGHT
            };
            w.dock_view(v, dock, r.below(4))
        }
        _ => {
            let docked: Vec<ViewId> = w.left.views.iter().chain(&w.right.views).cloned().collect();
            match r.pick(&(0..docked.len()).collect::<Vec<_>>()) {
                Some(i) => {
                    let edge =
                        [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom, Edge::Into][r.below(5)];
                    let tab = w.pages[w.active].id;
                    w.view_to_pane(&docked[i], kind(), tab, edge).map(|_| ())
                }
                None => w.equalize(w.pages[w.active].id),
            }
        }
    };
    if res.is_err() {
        // new_leaf raised the counter; everything else must be as before
        let mut after = w.clone();
        after.next_pane = before.next_pane;
        assert_eq!(after, before, "a failed operation changed the window");
    }
    w.validate()
        .unwrap_or_else(|e| panic!("invalid after step: {e}\n{}", w.to_json()));
}

#[test]
fn random_sequences_stay_valid_and_round_trip() {
    for seed in 1..=40u64 {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut w = Window::new(Leaf::new(PaneId(1), kind()));
        for n in 0..250 {
            step(&mut w, &mut r);
            if n % 5 == 0 {
                let json = w.to_json();
                let back =
                    Window::from_json(&json).unwrap_or_else(|e| panic!("seed {seed}: {e}\n{json}"));
                assert_eq!(back, w, "seed {seed}: round trip");
                assert_tiles(
                    &w,
                    Size {
                        width: 300.0 + r.unit() * 1700.0,
                        height: 200.0 + r.unit() * 1000.0,
                    },
                );
            }
        }
        // no pane id was ever reused: the counter is above all of them
        assert!(ids(&w).iter().all(|i| i.0 < w.next_pane));
    }
}

#[test]
fn tiny_areas_and_hostile_sizes_still_tile_or_stay_empty() {
    let mut r = Rng(7);
    let mut w = Window::new(Leaf::new(PaneId(1), kind()));
    for _ in 0..60 {
        step(&mut w, &mut r);
    }
    for (x, y) in [
        (0.0, 0.0),
        (3.0, 3.0),
        (10.0, 5.0),
        (f32::NAN, 100.0),
        (f32::INFINITY, -4.0),
    ] {
        let g = w.geometry(
            w.pages[0].id,
            Size {
                width: x,
                height: y,
            },
        );
        for (_, rect) in &g.panes {
            assert!(
                rect.width.is_finite()
                    && rect.height.is_finite()
                    && rect.width >= 0.0
                    && rect.height >= 0.0
            );
        }
    }
    assert_tiles(
        &w,
        Size {
            width: 6.0,
            height: 6.0,
        },
    );
}

#[test]
fn focus_neighbour_is_symmetric_in_a_grid() {
    // 3 columns x 2 rows
    let mut w = Window::new(Leaf::new(PaneId(1), kind()));
    let mut id = 1;
    let mut cols = vec![PaneId(1)];
    for _ in 0..2 {
        id += 1;
        let l = Leaf::new(PaneId(id), kind());
        let last = *cols.last().unwrap();
        w.split(last, Axis::Vertical, l, true).unwrap();
        cols.push(PaneId(id));
    }
    for c in cols.clone() {
        id += 1;
        w.split(c, Axis::Horizontal, Leaf::new(PaneId(id), kind()), true)
            .unwrap();
    }
    w.validate().unwrap();
    let g = w.geometry(
        w.pages[0].id,
        Size {
            width: 900.0,
            height: 600.0,
        },
    );
    for (a, _) in &g.panes {
        for dir in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
            if let Some(b) = w.focus_dir(*a, dir, &g) {
                let back = match dir {
                    Dir::Left => Dir::Right,
                    Dir::Right => Dir::Left,
                    Dir::Up => Dir::Down,
                    Dir::Down => Dir::Up,
                };
                assert_eq!(w.focus_dir(b, back, &g), Some(*a), "{a:?} {dir:?} {b:?}");
            }
        }
    }
    // the corners
    assert_eq!(w.focus_dir(cols[0], Dir::Left, &g), None);
    assert_eq!(w.focus_dir(cols[0], Dir::Up, &g), None);
}
