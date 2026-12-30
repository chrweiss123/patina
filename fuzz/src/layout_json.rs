// SPDX-License-Identifier: GPL-3.0-or-later
//! The saved layout of 3.0 (`crates/patina-layout`): text that parses as a window or a page is
//! valid, saves and loads again to the same value, its rectangles stay inside the area, and a
//! few operations driven by the input's own bytes keep it valid (and a refused one changes
//! nothing).

use patina_layout::{Axis, Dir, Edge, Leaf, PaneKind, Size, Window};

pub fn layout_json(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(page) = patina_layout::Page::from_json(text) {
        assert!(page.validate().is_ok());
        assert_eq!(patina_layout::Page::from_json(&page.to_json()), Ok(page));
    }
    let Ok(mut window) = Window::from_json(text) else {
        return;
    };
    assert!(window.validate().is_ok());
    assert_eq!(Window::from_json(&window.to_json()).as_ref(), Ok(&window));
    let size = Size {
        width: 1280.0,
        height: 720.0,
    };
    for page in &window.pages {
        let geometry = window.geometry(page.id, size);
        for (_, r) in &geometry.panes {
            assert!(
                r.width >= 0.0
                    && r.height >= 0.0
                    && r.right() <= size.width + 0.01
                    && r.bottom() <= size.height + 0.01
            );
        }
        for (id, _) in &geometry.panes {
            for dir in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
                if let Some(next) = geometry.neighbour(*id, dir) {
                    assert!(page.contains(next));
                }
            }
        }
    }
    // the bytes after the text steer a short run of operations
    let mut steer = data.iter().copied().cycle();
    for _ in 0..data.len().min(24) {
        let ids: Vec<_> = window.panes().map(|l| l.id).collect();
        let pick = |b: Option<u8>| ids[usize::from(b.unwrap_or(0)) % ids.len()];
        let (a, b) = (pick(steer.next()), pick(steer.next()));
        let before = window.clone();
        let result = match steer.next().unwrap_or(0) % 6 {
            0 => {
                let leaf: Leaf = window.new_leaf(PaneKind::terminal());
                window.split(a, Axis::Vertical, leaf, true)
            }
            1 => window.close(a).map(|_| ()),
            2 => window.move_pane(
                a,
                b,
                [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom, Edge::Into]
                    [usize::from(steer.next().unwrap_or(0)) % 5],
            ),
            3 => window.swap(a, b),
            4 => window.toggle_zoom(a).map(|_| ()),
            _ => window.resize(
                &[],
                usize::from(steer.next().unwrap_or(0)) % 3,
                f32::from(steer.next().unwrap_or(0)) / 64.0 - 2.0,
            ),
        };
        if result.is_err() {
            let mut after = window.clone();
            after.next_pane = before.next_pane;
            assert_eq!(after, before);
        }
        assert!(window.validate().is_ok());
    }
}
