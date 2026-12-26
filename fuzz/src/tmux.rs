// SPDX-License-Identifier: GPL-3.0-or-later
//! tmux control mode (the stream a host's tmux sends) and its layout strings.
//!
//! The first byte seeds the cutting of the stream; the rest is the stream. Besides "no
//! panic": the events do not depend on how the stream is cut, they keep the caps, the
//! escaping reads back, every layout that parses gives a grid with exactly its panes (also
//! when it is applied onto the grid of another layout), command lines built from the input
//! are one line of fixed words, numbers and hex digits, and the lines of the input inside a
//! reply block never end it (only the end with its `%begin`'s time, number and flags does).

use std::collections::{HashMap, HashSet};

use iced::widget::pane_grid::{Node, State};

use crate::tmux_cm::{self, Command, Event, Parser};
use crate::tmux_layout::{self, ApplyError, Tree};

/// Layouts looked at per input (each is applied onto the previous one).
const MAX_LAYOUTS: usize = 8;

pub fn tmux_control(data: &[u8]) {
    let Some((&seed, input)) = data.split_first() else {
        return;
    };

    // (1) The same events however the stream is cut.
    let mut whole = Vec::new();
    Parser::new().feed(input, &mut whole);
    let mut cut = Vec::new();
    let mut parser = Parser::new();
    let mut step = usize::from(seed);
    let mut at = 0;
    while at < input.len() {
        let end = (at + step % 97 + 1).min(input.len());
        parser.feed(&input[at..end], &mut cut);
        at = end;
        step = step.wrapping_mul(31).wrapping_add(7);
    }
    assert_eq!(whole, cut, "events depend on the cutting");

    // (2) Caps.
    let mut layouts: Vec<String> = Vec::new();
    for event in &whole {
        match event {
            Event::Output { data, .. } => assert!(data.len() <= tmux_cm::MAX_LINE),
            Event::Reply { lines, .. } => {
                assert!(lines.len() <= tmux_cm::MAX_BLOCK_LINES);
                assert!(lines.iter().map(Vec::len).sum::<usize>() <= tmux_cm::MAX_BLOCK_BYTES);
                assert!(lines.iter().all(|line| !line.contains(&b'\n')));
                for line in lines {
                    if let Some(window) = tmux_cm::parse_window_line(line) {
                        assert!(window.name.chars().count() <= tmux_cm::MAX_NAME_CHARS);
                        layouts.push(window.layout);
                    }
                    let _ = tmux_cm::parse_pane_line(line);
                    let _ = tmux_cm::version_ok(line);
                }
            }
            Event::LayoutChange { layout, .. } => layouts.push(layout.clone()),
            Event::WindowRenamed { name, .. } | Event::SessionChanged { name, .. } => {
                assert!(name.chars().count() <= tmux_cm::MAX_NAME_CHARS)
            }
            Event::Exit { reason } => {
                assert!(reason
                    .as_ref()
                    .is_none_or(|r| r.chars().count() <= tmux_cm::MAX_NAME_CHARS))
            }
            _ => {}
        }
    }
    assert!(whole.iter().filter(|e| **e == Event::Overflow).count() <= 1);

    // (3) tmux's escaping reads back.
    assert_eq!(
        tmux_cm::unescape_output(&tmux_cm::escape_output(input)),
        input
    );

    // (4) Layouts: also every line of the input on its own.
    if let Ok(text) = std::str::from_utf8(input) {
        layouts.extend(text.lines().take(MAX_LAYOUTS).map(str::to_string));
    }
    let mut previous: Option<Tree> = None;
    for (index, text) in layouts.iter().take(MAX_LAYOUTS).enumerate() {
        let Some(cell) = tmux_layout::parse(text) else {
            continue;
        };
        let tree = tmux_layout::tree(&cell);
        check_layout(&cell, &tree);
        if let Some(old) = &previous {
            check_apply(old, &tree, (usize::from(seed) + index) % 3 == 0);
        }
        previous = Some(tree);
    }

    // (5) Command lines from the input.
    let id = input
        .iter()
        .take(4)
        .fold(0u32, |id, &b| (id << 8) | u32::from(b));
    let number = (id & 0xffff) as u16;
    let keys: Vec<u8> = input
        .iter()
        .copied()
        .take(tmux_cm::KEYS_PER_COMMAND)
        .collect();
    for command in [
        Command::Version,
        Command::ListWindows,
        Command::ListPanes,
        Command::Capture {
            pane: id,
            alternate: seed & 1 == 1,
        },
        Command::Keys {
            pane: id,
            bytes: keys,
        },
        Command::Size {
            columns: number,
            lines: number.rotate_left(3),
        },
        Command::Split {
            pane: id,
            right: seed & 2 == 2,
        },
        Command::NewWindow,
        Command::Detach,
    ] {
        let line = command.line();
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        assert!(
            line.trim_end_matches('\n')
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" %#{}'_@-".contains(&b)),
            "{line:?}"
        );
    }

    // (6) The initial screen never panics.
    let info = tmux_cm::CaptureInfo {
        cursor: (number, number.rotate_left(5)),
        alternate: seed & 4 == 4,
        keypad_cursor: seed & 8 == 8,
        keypad: seed & 16 == 16,
    };
    let lines: Vec<Vec<u8>> = input.split(|&b| b == b'\n').map(<[u8]>::to_vec).collect();
    let screen = tmux_cm::initial_screen(&lines, &info);
    assert!(screen.starts_with(b"\x1bc\x1b[3J"));

    // (7) A block ends only with the end that repeats its `%begin`'s time, number and flags:
    // the lines of the input inside a block (as a captured pane shows them) never end it
    // early, and nothing after it is lost.
    let guard: &[u8] = b"1700000000 4242 1";
    let ends = |line: &[u8]| {
        [b"%end ".as_slice(), b"%error ".as_slice()]
            .iter()
            .filter_map(|word| line.strip_prefix(*word)?.strip_prefix(guard))
            .any(|rest| rest.first().is_none_or(|&b| b == b' '))
    };
    let body: Vec<Vec<u8>> = input
        .split(|&b| b == b'\n')
        .take(64)
        .map(|line| {
            line.iter()
                .copied()
                .filter(|&b| b != b'\r')
                .take(4096)
                .collect()
        })
        .filter(|line: &Vec<u8>| !ends(line.as_slice()))
        .collect();
    let mut stream = b"%begin 1700000000 4242 1\n".to_vec();
    for line in &body {
        stream.extend_from_slice(line);
        stream.push(b'\n');
    }
    stream.extend_from_slice(b"%end 1700000000 4242 1\n%window-add @7\n");
    let mut events = Vec::new();
    Parser::new().feed(&stream, &mut events);
    assert_eq!(
        events,
        [
            Event::Reply {
                ok: true,
                lines: body,
                truncated: false
            },
            Event::WindowAdd { window: 7 }
        ],
        "a line inside a block ended it"
    );
}

/// A parsed layout's tree has its panes, sane ratios, and builds a grid of them.
fn check_layout(cell: &tmux_layout::Cell, tree: &Tree) {
    let panes = cell.panes();
    let ids: Vec<u32> = panes.iter().map(|(id, _, _)| *id).collect();
    assert_eq!(tmux_layout::leaves(tree), ids);
    assert!(ids.len() <= tmux_layout::MAX_LEAVES);
    let unique: HashSet<u32> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len());
    check_ratios(tree);
    let state = grid(tree);
    assert_eq!(state.len(), ids.len());
    let sizes: HashMap<u32, (u16, u16)> = panes.iter().map(|&(id, w, h)| (id, (w, h))).collect();
    let (columns, lines) =
        tmux_layout::client_size(cell, |id| sizes.get(&id).copied()).expect("all panes known");
    assert!((10..=1000).contains(&columns) && (5..=1000).contains(&lines));
}

fn check_ratios(tree: &Tree) {
    if let Tree::Split { ratio, a, b, .. } = tree {
        assert!((0.05..=0.95).contains(ratio), "ratio {ratio}");
        check_ratios(a);
        check_ratios(b);
    }
}

fn grid(tree: &Tree) -> State<u32> {
    State::with_configuration(
        tmux_layout::configuration(tree, &mut Some).expect("every pane present"),
    )
}

/// The grid's shape with the values in place of the handles.
fn shape(state: &State<u32>) -> Tree {
    fn walk(state: &State<u32>, node: &Node) -> Tree {
        match node {
            Node::Pane(pane) => Tree::Leaf(state.get(*pane).copied().unwrap_or(u32::MAX)),
            Node::Split {
                axis, ratio, a, b, ..
            } => Tree::Split {
                axis: *axis,
                ratio: *ratio,
                a: Box::new(walk(state, a)),
                b: Box::new(walk(state, b)),
            },
        }
    }
    walk(state, state.layout())
}

/// Applying `new` onto a grid of `old` gives exactly `new`'s panes (and returns the rest),
/// or changes nothing.
fn check_apply(old: &Tree, new: &Tree, leave_one_out: bool) {
    let mut state = grid(old);
    let before = shape(&state);
    let old_ids: HashSet<u32> = tmux_layout::leaves(old).into_iter().collect();
    let new_ids: Vec<u32> = tmux_layout::leaves(new);
    let mut fresh: HashMap<u32, u32> = new_ids
        .iter()
        .filter(|id| !old_ids.contains(id))
        .map(|&id| (id, id))
        .collect();
    if leave_one_out {
        if let Some(&id) = fresh.keys().min() {
            fresh.remove(&id);
        }
    }
    match tmux_layout::apply(&mut state, new, |v| *v, &mut fresh) {
        Ok(dropped) => {
            assert_eq!(shape(&state), *new);
            let mut dropped: Vec<u32> = dropped;
            dropped.sort_unstable();
            let mut gone: Vec<u32> = old_ids
                .iter()
                .copied()
                .filter(|id| !new_ids.contains(id))
                .collect();
            gone.sort_unstable();
            assert_eq!(dropped, gone);
            assert!(fresh.keys().all(|id| !new_ids.contains(id)));
        }
        Err(ApplyError::Missing(id)) => {
            assert!(!old_ids.contains(&id) && !fresh.contains_key(&id));
            assert_eq!(shape(&state), before);
        }
        Err(ApplyError::NoKeeper) => {
            assert!(new_ids.iter().all(|id| !old_ids.contains(id)));
            assert_eq!(shape(&state), before);
        }
    }
}
