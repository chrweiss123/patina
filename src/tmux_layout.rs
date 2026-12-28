// SPDX-License-Identifier: GPL-3.0-or-later
//! tmux window layouts and Patina's pane grids.
//!
//! tmux describes the panes of a window as a string (`window_layout`, `%layout-change`):
//! `csum,WxH,X,Y,ID` for one pane, `csum,WxH,X,Y{cell,cell…}` for panes side by side and
//! `…[cell,…]` for panes on top of each other, nested to any depth. `parse` reads it with
//! strict checks (the string comes from the host), `tree` turns the n-ary cells into the
//! binary splits of `pane_grid`, and `apply` makes a tab's grid look like a new layout,
//! keeping every pane (and its session) whose tmux id stays.
//!
//! tmux decides the sizes: every pane's terminal gets exactly its layout size; Patina only
//! tells tmux how large the whole client is (`client_size`).

use std::collections::{HashMap, HashSet};

use iced::widget::pane_grid::{self, Axis, Configuration, Node as GridNode, State};

use crate::tmux_cm;

/// Longest layout string read.
pub const MAX_LAYOUT: usize = 64 * 1024;
/// Deepest nesting of rows and columns.
pub const MAX_DEPTH: usize = 16;
/// Most panes in one layout.
pub const MAX_LEAVES: usize = 64;
/// Largest width, height or position.
pub const MAX_SIDE: u16 = 10_000;
/// Most cells of a whole layout: its panes become terminals of their size, so a layout of
/// tmux's largest sides (10,000 × 10,000) would cost gigabytes.
pub const MAX_CELLS: u32 = 1 << 21;

/// A rectangle of a layout (in cells) and what fills it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub width: u16,
    pub height: u16,
    pub x: u16,
    pub y: u16,
    pub node: Node,
}

/// What fills a cell: a pane (its tmux id) or cells side by side / on top of each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Pane(u32),
    /// `{…}`: left to right.
    Row(Vec<Cell>),
    /// `[…]`: top to bottom.
    Column(Vec<Cell>),
}

/// Reads a layout string; `None` unless every check holds: the checksum matches, sizes are
/// 1..=MAX_SIDE, children lie inside their parent, one after the other along its axis
/// without overlapping, pane ids are unique, the nesting is at most `MAX_DEPTH` deep, there
/// are at most `MAX_LEAVES` panes, at most `MAX_CELLS` cells in all and the text is at most
/// `MAX_LAYOUT` bytes. A row or
/// column with one child is that child.
pub fn parse(text: &str) -> Option<Cell> {
    if text.len() > MAX_LAYOUT {
        return None;
    }
    let (sum, body) = text.split_once(',')?;
    if sum.len() != 4 || !sum.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if u16::from_str_radix(sum, 16).ok()? != tmux_cm::checksum(body) {
        return None;
    }
    let mut reader = Reader {
        text: body.as_bytes(),
        at: 0,
        leaves: 0,
        ids: HashSet::new(),
    };
    let cell = reader.cell(0)?;
    // The panes lie inside the root without overlapping: its area bounds theirs.
    let fits = u32::from(cell.width) * u32::from(cell.height) <= MAX_CELLS;
    (reader.at == reader.text.len() && fits).then_some(cell)
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    leaves: usize,
    ids: HashSet<u32>,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn eat(&mut self, byte: u8) -> Option<()> {
        (self.peek()? == byte).then(|| self.at += 1)
    }

    /// 1 to 9 digits.
    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        let digits = &self.text[start..self.at];
        if digits.is_empty() || digits.len() > 9 {
            return None;
        }
        std::str::from_utf8(digits).ok()?.parse().ok()
    }

    fn side(&mut self, minimum: u32) -> Option<u16> {
        let value = self.number()?;
        if value < minimum || value > u32::from(MAX_SIDE) {
            return None;
        }
        u16::try_from(value).ok()
    }

    fn cell(&mut self, depth: usize) -> Option<Cell> {
        let width = self.side(1)?;
        self.eat(b'x')?;
        let height = self.side(1)?;
        self.eat(b',')?;
        let x = self.side(0)?;
        self.eat(b',')?;
        let y = self.side(0)?;
        let node = match self.peek() {
            Some(b',') => {
                self.at += 1;
                let id = self.number()?;
                self.leaves += 1;
                if self.leaves > MAX_LEAVES || !self.ids.insert(id) {
                    return None;
                }
                Node::Pane(id)
            }
            Some(open @ (b'{' | b'[')) => {
                if depth >= MAX_DEPTH {
                    return None;
                }
                self.at += 1;
                let close = if open == b'{' { b'}' } else { b']' };
                let mut children = vec![self.cell(depth + 1)?];
                while self.eat(b',').is_some() {
                    children.push(self.cell(depth + 1)?);
                }
                self.eat(close)?;
                let parent = (x, y, width, height);
                if !fits(parent, &children, open == b'{') {
                    return None;
                }
                if children.len() == 1 {
                    return children.pop();
                }
                if open == b'{' {
                    Node::Row(children)
                } else {
                    Node::Column(children)
                }
            }
            _ => return None,
        };
        Some(Cell {
            width,
            height,
            x,
            y,
            node,
        })
    }
}

/// Children inside the parent and one after the other along the axis (`row`: x).
fn fits((x, y, width, height): (u16, u16, u16, u16), children: &[Cell], row: bool) -> bool {
    let (right, bottom) = (
        u32::from(x) + u32::from(width),
        u32::from(y) + u32::from(height),
    );
    let inside = children.iter().all(|child| {
        child.x >= x
            && child.y >= y
            && u32::from(child.x) + u32::from(child.width) <= right
            && u32::from(child.y) + u32::from(child.height) <= bottom
    });
    inside
        && children.windows(2).all(|pair| {
            let (a, b) = (&pair[0], &pair[1]);
            if row {
                u32::from(b.x) >= u32::from(a.x) + u32::from(a.width)
            } else {
                u32::from(b.y) >= u32::from(a.y) + u32::from(a.height)
            }
        })
}

impl Cell {
    /// (pane id, columns, lines) in layout order.
    pub fn panes(&self) -> Vec<(u32, u16, u16)> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<(u32, u16, u16)>) {
        match &self.node {
            Node::Pane(id) => out.push((*id, self.width, self.height)),
            Node::Row(children) | Node::Column(children) => {
                for child in children {
                    child.collect(out);
                }
            }
        }
    }
}

/// The binary form of a layout, as `pane_grid` arranges panes.
#[derive(Clone, Debug, PartialEq)]
pub enum Tree {
    Leaf(u32),
    Split {
        axis: Axis,
        ratio: f32,
        a: Box<Tree>,
        b: Box<Tree>,
    },
}

/// Smallest and largest split ratio (a pane is never squeezed to nothing).
const MIN_RATIO: f32 = 0.05;
const MAX_RATIO: f32 = 0.95;

/// A row becomes `Axis::Vertical` splits (side by side), a column `Axis::Horizontal` ones.
/// Children c1..cn become Split(c1, Split(c2, …)); the ratio at c_i is
/// (c_{i+1}.pos − c_i.pos) / (parent_end − c_i.pos), within 0.05..=0.95.
pub fn tree(cell: &Cell) -> Tree {
    match &cell.node {
        Node::Pane(id) => Tree::Leaf(*id),
        Node::Row(children) => chain(children, Axis::Vertical, cell.x + cell.width),
        Node::Column(children) => chain(children, Axis::Horizontal, cell.y + cell.height),
    }
}

fn chain(children: &[Cell], axis: Axis, end: u16) -> Tree {
    let position = |cell: &Cell| -> f32 {
        f32::from(match axis {
            Axis::Vertical => cell.x,
            Axis::Horizontal => cell.y,
        })
    };
    match children {
        [] => Tree::Leaf(0),
        [only] => tree(only),
        [first, rest @ ..] => {
            let start = position(first);
            let span = f32::from(end) - start;
            let ratio = if span > 0.0 {
                (position(&rest[0]) - start) / span
            } else {
                0.5
            };
            Tree::Split {
                axis,
                ratio: ratio.clamp(MIN_RATIO, MAX_RATIO),
                a: Box::new(tree(first)),
                b: Box::new(chain(rest, axis, end)),
            }
        }
    }
}

/// The pane ids of a tree, first (top left) to last.
pub fn leaves(tree: &Tree) -> Vec<u32> {
    let mut out = Vec::new();
    fn walk(tree: &Tree, out: &mut Vec<u32>) {
        match tree {
            Tree::Leaf(id) => out.push(*id),
            Tree::Split { a, b, .. } => {
                walk(a, out);
                walk(b, out);
            }
        }
    }
    walk(tree, &mut out);
    out
}

/// The client size (columns, lines) that gives these panes the cells Patina has room for:
/// a row is the sum of its widths plus one divider between each two, by its highest child;
/// a column the other way round. `None` if `cells_of` knows a pane not. Kept within
/// 10..=1000 × 5..=1000.
pub fn client_size(
    cell: &Cell,
    cells_of: impl Fn(u32) -> Option<(u16, u16)>,
) -> Option<(u16, u16)> {
    fn size(cell: &Cell, cells_of: &dyn Fn(u32) -> Option<(u16, u16)>) -> Option<(u32, u32)> {
        match &cell.node {
            Node::Pane(id) => cells_of(*id).map(|(w, h)| (u32::from(w), u32::from(h))),
            Node::Row(children) => {
                let mut width = 0;
                let mut height = 0;
                for child in children {
                    let (w, h) = size(child, cells_of)?;
                    width += w;
                    height = height.max(h);
                }
                Some((width + children.len() as u32 - 1, height))
            }
            Node::Column(children) => {
                let mut width = 0;
                let mut height = 0;
                for child in children {
                    let (w, h) = size(child, cells_of)?;
                    width = width.max(w);
                    height += h;
                }
                Some((width, height + children.len() as u32 - 1))
            }
        }
    }
    let (width, height) = size(cell, &cells_of)?;
    Some((width.clamp(10, 1000) as u16, height.clamp(5, 1000) as u16))
}

/// A fresh grid arrangement for `tree`; `take(id)` gives each pane's value (`None` if one
/// is missing).
pub fn configuration<T>(
    tree: &Tree,
    take: &mut impl FnMut(u32) -> Option<T>,
) -> Option<Configuration<T>> {
    Some(match tree {
        Tree::Leaf(id) => Configuration::Pane(take(*id)?),
        Tree::Split { axis, ratio, a, b } => Configuration::Split {
            axis: *axis,
            ratio: *ratio,
            a: Box::new(configuration(a, take)?),
            b: Box::new(configuration(b, take)?),
        },
    })
}

/// Why `apply` changed nothing.
#[derive(Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// A pane of the tree is neither in the grid nor among the fresh ones.
    Missing(u32),
    /// No pane of the grid is in the tree: the caller builds a new grid.
    NoKeeper,
}

/// Makes `state` look like `tree`. Every pane of the tree must be in `state` or in `fresh`
/// (checked first; `Missing` changes nothing). The same shape, axes and panes only change
/// the split ratios (every handle stays). Otherwise one pane of `state` that is in the tree
/// stays (the keeper; none: `NoKeeper`, nothing changed), every other one is taken out, and
/// the tree is grown again from the keeper. Returns the values whose ids are not in the
/// tree (the caller drops them: their sessions end). Values taken from `fresh` are removed
/// from it.
pub fn apply<T>(
    state: &mut State<T>,
    tree: &Tree,
    id_of: impl Fn(&T) -> u32,
    fresh: &mut HashMap<u32, T>,
) -> Result<Vec<T>, ApplyError> {
    let wanted = leaves(tree);
    let present: HashSet<u32> = state.iter().map(|(_, value)| id_of(value)).collect();
    if let Some(&id) = wanted
        .iter()
        .find(|id| !present.contains(id) && !fresh.contains_key(id))
    {
        return Err(ApplyError::Missing(id));
    }
    let mut splits = Vec::new();
    if same_shape(state, state.layout(), tree, &id_of, &mut splits) {
        for (split, ratio) in splits {
            state.resize(split, ratio);
        }
        return Ok(Vec::new());
    }
    let wanted_set: HashSet<u32> = wanted.iter().copied().collect();
    let order = layout_order(state.layout());
    let keeper = order
        .iter()
        .copied()
        .find(|pane| {
            state
                .get(*pane)
                .is_some_and(|v| wanted_set.contains(&id_of(v)))
        })
        .ok_or(ApplyError::NoKeeper)?;
    let keeper_id = state.get(keeper).map(&id_of).ok_or(ApplyError::NoKeeper)?;

    let mut pool: HashMap<u32, T> = HashMap::new();
    let mut dropped = Vec::new();
    for pane in order {
        if pane == keeper {
            continue;
        }
        if let Some((value, _)) = state.close(pane) {
            let id = id_of(&value);
            if wanted_set.contains(&id) && !pool.contains_key(&id) && id != keeper_id {
                pool.insert(id, value);
            } else {
                dropped.push(value);
            }
        }
    }
    let first = wanted[0];
    // The keeper's value sits in the first place of the tree while it grows; the place of
    // the keeper's own id gets the first pane's value, and the two swap at the end.
    let label = |id: u32| if id == keeper_id { first } else { id };
    let mut take = |id: u32| pool.remove(&id).or_else(|| fresh.remove(&id));
    let mut keeper_place = None;
    grow(
        state,
        keeper,
        tree,
        keeper_id,
        &label,
        &mut take,
        &mut keeper_place,
    );
    if let Some(place) = keeper_place.filter(|_| keeper_id != first) {
        state.swap(keeper, place);
    }
    dropped.extend(pool.into_values());
    Ok(dropped)
}

fn grow<T>(
    state: &mut State<T>,
    handle: pane_grid::Pane,
    tree: &Tree,
    keeper_id: u32,
    label: &impl Fn(u32) -> u32,
    take: &mut impl FnMut(u32) -> Option<T>,
    keeper_place: &mut Option<pane_grid::Pane>,
) {
    match tree {
        Tree::Leaf(id) => {
            if *id == keeper_id {
                *keeper_place = Some(handle);
            }
        }
        Tree::Split { axis, ratio, a, b } => {
            let first_b = leaves(b)[0];
            let Some(value) = take(label(first_b)) else {
                return;
            };
            let Some((new, split)) = state.split(*axis, handle, value) else {
                return;
            };
            state.resize(split, *ratio);
            grow(state, handle, a, keeper_id, label, take, keeper_place);
            grow(state, new, b, keeper_id, label, take, keeper_place);
        }
    }
}

/// Whether `node` has the shape, axes and pane ids of `tree`; collects the splits and
/// their new ratios.
fn same_shape<T>(
    state: &State<T>,
    node: &GridNode,
    tree: &Tree,
    id_of: &impl Fn(&T) -> u32,
    splits: &mut Vec<(pane_grid::Split, f32)>,
) -> bool {
    match (node, tree) {
        (GridNode::Pane(pane), Tree::Leaf(id)) => state.get(*pane).map(id_of) == Some(*id),
        (
            GridNode::Split { id, axis, a, b, .. },
            Tree::Split {
                axis: want,
                ratio,
                a: ta,
                b: tb,
            },
        ) => {
            if axis != want {
                return false;
            }
            splits.push((*id, *ratio));
            same_shape(state, a, ta, id_of, splits) && same_shape(state, b, tb, id_of, splits)
        }
        _ => false,
    }
}

fn layout_order(node: &GridNode) -> Vec<pane_grid::Pane> {
    let mut out = Vec::new();
    fn walk(node: &GridNode, out: &mut Vec<pane_grid::Pane>) {
        match node {
            GridNode::Pane(pane) => out.push(*pane),
            GridNode::Split { a, b, .. } => {
                walk(a, out);
                walk(b, out);
            }
        }
    }
    walk(node, &mut out);
    out
}

/// The handle of the pane with this tmux id.
#[cfg(test)]
pub fn handle_of<T>(
    state: &State<T>,
    id: u32,
    id_of: impl Fn(&T) -> u32,
) -> Option<pane_grid::Pane> {
    state
        .iter()
        .find(|(_, value)| id_of(value) == id)
        .map(|(pane, _)| *pane)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layout string with its checksum.
    fn layout(body: &str) -> String {
        format!("{:04x},{body}", tmux_cm::checksum(body))
    }

    fn grid_tree(state: &State<u32>) -> Tree {
        fn walk(state: &State<u32>, node: &GridNode) -> Tree {
            match node {
                GridNode::Pane(pane) => Tree::Leaf(state.get(*pane).copied().unwrap_or(u32::MAX)),
                GridNode::Split {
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

    fn grid(tree: &Tree) -> State<u32> {
        State::with_configuration(configuration(tree, &mut Some).expect("all present"))
    }

    #[test]
    fn real_layouts_parse() {
        let one = parse("a87d,100x30,0,0,0").expect("single pane");
        assert_eq!(one.panes(), vec![(0, 100, 30)]);
        assert_eq!(tree(&one), Tree::Leaf(0));
        let row = parse("6b8b,100x30,0,0{50x30,0,0,0,49x30,51,0,1}").expect("row");
        assert_eq!(row.panes(), vec![(0, 50, 30), (1, 49, 30)]);
        let real = parse("95e4,120x40,0,0{60x40,0,0,0,59x40,61,0[59x20,61,0,1,59x19,61,21,2]}")
            .expect("tmux 3.6 nested layout");
        assert_eq!(real.panes(), vec![(0, 60, 40), (1, 59, 20), (2, 59, 19)]);
        let nested =
            layout("272x64,0,0{136x64,0,0,1,135x64,137,0[135x32,137,0,2,135x31,137,33,3]}");
        let nested = parse(&nested).expect("nested");
        assert_eq!(
            nested.panes(),
            vec![(1, 136, 64), (2, 135, 32), (3, 135, 31)]
        );
        match tree(&nested) {
            Tree::Split {
                axis: Axis::Vertical,
                ratio,
                a,
                b,
            } => {
                assert!((ratio - 137.0 / 272.0).abs() < 1e-6);
                assert_eq!(*a, Tree::Leaf(1));
                match *b {
                    Tree::Split {
                        axis: Axis::Horizontal,
                        ratio,
                        ..
                    } => assert!((ratio - 33.0 / 64.0).abs() < 1e-6),
                    other => panic!("unexpected {other:?}"),
                }
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn three_in_a_row_chain_with_ratios_of_the_rest() {
        let text = layout("92x10,0,0{30x10,0,0,1,30x10,31,0,2,30x10,62,0,3}");
        let cell = parse(&text).expect("row of three");
        let tree = tree(&cell);
        assert_eq!(leaves(&tree), vec![1, 2, 3]);
        match tree {
            Tree::Split { ratio, b, .. } => {
                assert!((ratio - 31.0 / 92.0).abs() < 1e-6);
                match *b {
                    Tree::Split { ratio, .. } => assert!((ratio - 31.0 / 61.0).abs() < 1e-6),
                    other => panic!("unexpected {other:?}"),
                }
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn bad_layouts_are_refused() {
        let bad = [
            "0000,100x30,0,0,0".to_string(),
            "a87d,100x30,0,0,0,".to_string(),
            "a87d100x30,0,0,0".to_string(),
            layout("100x30,0,0{60x30,0,0,1,49x30,51,0,2}"),
            layout("100x30,0,0{50x30,0,0,1,49x30,90,0,2}"),
            layout("100x30,0,0{50x30,51,0,1,49x30,0,0,2}"),
            layout("100x30,0,0{50x30,0,0,1,49x30,51,0,1}"),
            layout("100x30,0,0{}"),
            layout("100x30,0,0{50x30,0,0,1,49x30,51,0,2]"),
            layout("0x30,0,0,1"),
            layout("10001x30,0,0,1"),
            // Within tmux's sides, but a terminal of 100 million cells (gigabytes).
            layout("10000x10000,0,0,1"),
            layout("100x30,0,0,1234567890"),
            layout(""),
            String::new(),
        ];
        for text in &bad {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn depth_and_leaves_are_bounded() {
        fn nest(depth: usize) -> String {
            let mut body = "10x10,0,0,1".to_string();
            for level in 0..depth {
                let open = if level % 2 == 0 { '{' } else { '[' };
                let close = if level % 2 == 0 { '}' } else { ']' };
                body = format!("10x10,0,0{open}{body}{close}");
            }
            body
        }
        assert!(parse(&layout(&nest(16))).is_some());
        assert_eq!(parse(&layout(&nest(17))), None);
        let row = |count: u32| {
            let cells: Vec<String> = (0..count).map(|i| format!("1x1,{},0,{i}", 2 * i)).collect();
            layout(&format!("{}x1,0,0{{{}}}", 2 * count - 1, cells.join(",")))
        };
        assert_eq!(parse(&row(64)).map(|c| c.panes().len()), Some(64));
        assert_eq!(parse(&row(65)), None);
        assert_eq!(parse(&"a".repeat(MAX_LAYOUT + 1)), None);
    }

    #[test]
    fn a_large_but_real_window_parses() {
        assert!(parse(&layout("2000x1000,0,0,1")).is_some());
    }

    #[test]
    fn one_child_is_that_child() {
        let cell = parse(&layout("50x30,0,0{50x30,0,0,4}")).expect("one child");
        assert_eq!(cell.node, Node::Pane(4));
    }

    #[test]
    fn client_sizes() {
        let cell = parse(&layout(
            "272x64,0,0{136x64,0,0,1,135x64,137,0[135x32,137,0,2,135x31,137,33,3]}",
        ))
        .expect("nested");
        let sizes: HashMap<u32, (u16, u16)> = [(1, (100, 40)), (2, (90, 20)), (3, (90, 19))].into();
        assert_eq!(
            client_size(&cell, |id| sizes.get(&id).copied()),
            Some((191, 40))
        );
        assert_eq!(client_size(&cell, |_| None), None);
        assert_eq!(client_size(&cell, |_| Some((1, 1))), Some((10, 5)));
        assert_eq!(
            client_size(&cell, |_| Some((5000, 5000))),
            Some((1000, 1000))
        );
    }

    #[test]
    fn configuration_needs_every_pane() {
        let cell = parse(&layout("100x30,0,0{50x30,0,0,1,49x30,51,0,2}")).expect("row");
        let tree = tree(&cell);
        let state = grid(&tree);
        assert_eq!(state.len(), 2);
        assert_eq!(grid_tree(&state), tree);
        assert!(configuration(&tree, &mut |id| (id == 1).then_some(id)).is_none());
    }

    #[test]
    fn split_puts_the_new_pane_second() {
        let (mut state, first) = State::new(1u32);
        let (new, _) = state.split(Axis::Vertical, first, 2).expect("split works");
        match state.layout() {
            GridNode::Split { a, b, .. } => {
                assert!(matches!(**a, GridNode::Pane(p) if p == first));
                assert!(matches!(**b, GridNode::Pane(p) if p == new));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    fn split(axis: Axis, ratio: f32, a: Tree, b: Tree) -> Tree {
        Tree::Split {
            axis,
            ratio,
            a: Box::new(a),
            b: Box::new(b),
        }
    }

    #[test]
    fn same_shape_only_moves_dividers() {
        let old = split(Axis::Vertical, 0.5, Tree::Leaf(1), Tree::Leaf(2));
        let mut state = grid(&old);
        let handles: Vec<_> = state.iter().map(|(p, v)| (*p, *v)).collect();
        let new = split(Axis::Vertical, 0.3, Tree::Leaf(1), Tree::Leaf(2));
        let dropped = apply(&mut state, &new, |v| *v, &mut HashMap::new()).expect("applies");
        assert!(dropped.is_empty());
        assert_eq!(grid_tree(&state), new);
        let after: Vec<_> = state.iter().map(|(p, v)| (*p, *v)).collect();
        assert_eq!(handles, after);
    }

    #[test]
    fn a_new_pane_is_split_off() {
        let mut state = grid(&Tree::Leaf(1));
        let keep = handle_of(&state, 1, |v| *v).expect("pane 1");
        let new = split(Axis::Horizontal, 0.4, Tree::Leaf(1), Tree::Leaf(2));
        let mut fresh = HashMap::from([(2, 2u32), (9, 9)]);
        let dropped = apply(&mut state, &new, |v| *v, &mut fresh).expect("applies");
        assert!(dropped.is_empty());
        assert_eq!(grid_tree(&state), new);
        assert_eq!(handle_of(&state, 1, |v| *v), Some(keep));
        assert_eq!(fresh, HashMap::from([(9, 9)]));
    }

    #[test]
    fn a_removed_pane_is_returned() {
        let old = split(
            Axis::Vertical,
            0.5,
            Tree::Leaf(1),
            split(Axis::Horizontal, 0.5, Tree::Leaf(2), Tree::Leaf(3)),
        );
        let mut state = grid(&old);
        let new = split(Axis::Vertical, 0.6, Tree::Leaf(1), Tree::Leaf(3));
        let dropped = apply(&mut state, &new, |v| *v, &mut HashMap::new()).expect("applies");
        assert_eq!(dropped, vec![2]);
        assert_eq!(grid_tree(&state), new);
    }

    #[test]
    fn rearranged_panes_keep_their_values() {
        let old = split(Axis::Vertical, 0.5, Tree::Leaf(1), Tree::Leaf(2));
        let mut state = grid(&old);
        let one = handle_of(&state, 1, |v| *v).expect("pane 1");
        let new = split(
            Axis::Horizontal,
            0.3,
            Tree::Leaf(3),
            split(Axis::Vertical, 0.5, Tree::Leaf(2), Tree::Leaf(1)),
        );
        let mut fresh = HashMap::from([(3, 3u32)]);
        let dropped = apply(&mut state, &new, |v| *v, &mut fresh).expect("applies");
        assert!(dropped.is_empty());
        assert_eq!(grid_tree(&state), new);
        assert_eq!(handle_of(&state, 1, |v| *v), Some(one));
        assert_eq!(state.len(), 3);
    }

    #[test]
    fn missing_and_no_keeper_change_nothing() {
        let old = split(Axis::Vertical, 0.5, Tree::Leaf(1), Tree::Leaf(2));
        let mut state = grid(&old);
        let new = split(Axis::Vertical, 0.5, Tree::Leaf(1), Tree::Leaf(5));
        assert_eq!(
            apply(&mut state, &new, |v| *v, &mut HashMap::new()),
            Err(ApplyError::Missing(5))
        );
        assert_eq!(grid_tree(&state), old);
        let other = split(Axis::Vertical, 0.5, Tree::Leaf(7), Tree::Leaf(8));
        let mut fresh = HashMap::from([(7, 7u32), (8, 8)]);
        assert_eq!(
            apply(&mut state, &other, |v| *v, &mut fresh),
            Err(ApplyError::NoKeeper)
        );
        assert_eq!(grid_tree(&state), old);
        assert_eq!(fresh.len(), 2);
    }

    #[test]
    fn handles_by_id() {
        let state = grid(&split(Axis::Vertical, 0.5, Tree::Leaf(1), Tree::Leaf(2)));
        assert!(handle_of(&state, 2, |v| *v).is_some());
        assert_eq!(handle_of(&state, 3, |v| *v), None);
    }
}
