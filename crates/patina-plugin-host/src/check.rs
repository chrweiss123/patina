// SPDX-License-Identifier: GPL-3.0-or-later
//! Validators for everything a plugin hands to Patina: trees, updates, marks, cards and
//! contributions. They run in the host before anything reaches the GUI, whichever guest (WASM
//! or Lua) produced the value. They are iterative (no recursion on hostile depth) and refuse
//! with the place of the problem.

use std::collections::HashSet;

use crate::limits::*;
use crate::wit::patina::plugin::types::*;

/// The icons a tree may name (the glyphs Patina can draw). Sorted.
pub const ICONS: &[&str] = &[
    "alert",
    "arrow-down",
    "arrow-up",
    "battery",
    "bell",
    "bolt",
    "check",
    "chevron-down",
    "clock",
    "close",
    "copy",
    "cpu",
    "disk",
    "eye",
    "fan",
    "gauge",
    "gear",
    "hourglass",
    "keyboard",
    "list",
    "lock",
    "memory",
    "pencil",
    "pin",
    "plus",
    "prompt",
    "refresh",
    "rule",
    "search",
    "server",
    "shield",
    "sparkle",
    "swap",
    "terminal",
    "thermometer",
    "tunnel",
];

/// Why a value was refused: the place and the rule.
pub type Problem = String;

fn fail<T>(at: impl std::fmt::Display, rule: impl std::fmt::Display) -> Result<T, Problem> {
    Err(format!("{at}: {rule}"))
}

fn finite_in(at: &str, v: f32, max: f32) -> Result<(), Problem> {
    if v.is_finite() && (0.0..=max).contains(&v) {
        Ok(())
    } else {
        fail(at, format_args!("must be a number from 0 to {max}"))
    }
}

fn text_len(at: &str, s: &str, max: usize, weight: &mut usize) -> Result<(), Problem> {
    if s.len() > max {
        return fail(at, format_args!("longer than {max} bytes"));
    }
    *weight += s.len();
    Ok(())
}

fn icon(at: &str, name: &str) -> Result<(), Problem> {
    if ICONS.binary_search(&name).is_ok() {
        Ok(())
    } else {
        fail(at, "an unknown icon")
    }
}

fn node_id(at: &str, id: &str) -> Result<(), Problem> {
    let ok = !id.is_empty()
        && id.len() <= MAX_NODE_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
    if ok {
        Ok(())
    } else {
        fail(
            at,
            format_args!("an id is 1 to {MAX_NODE_ID} bytes of A-Za-z0-9-_.:"),
        )
    }
}

fn length(at: &str, l: &Length) -> Result<(), Problem> {
    match l {
        Length::Auto | Length::Content => Ok(()),
        Length::Fill(n) if (1..=12).contains(n) => Ok(()),
        Length::Fill(_) => fail(at, "a share is 1 to 12"),
        Length::Fixed(px) => finite_in(at, *px, MAX_PIXELS),
    }
}

fn node_size(at: &str, s: &NodeSize) -> Result<(), Problem> {
    length(&format!("{at}.width"), &s.width)?;
    length(&format!("{at}.height"), &s.height)?;
    for (name, v) in [
        ("min-width", s.min_width),
        ("max-width", s.max_width),
        ("min-height", s.min_height),
        ("max-height", s.max_height),
    ] {
        if let Some(v) = v {
            finite_in(&format!("{at}.{name}"), v, MAX_PIXELS)?;
        }
    }
    for (name, lo, hi) in [
        ("width", s.min_width, s.max_width),
        ("height", s.min_height, s.max_height),
    ] {
        if matches!((lo, hi), (Some(lo), Some(hi)) if lo > hi) {
            return fail(at, format_args!("min-{name} is above max-{name}"));
        }
    }
    Ok(())
}

fn stack(at: &str, s: &Stack) -> Result<(), Problem> {
    finite_in(&format!("{at}.spacing"), s.spacing, MAX_SPACING)?;
    finite_in(&format!("{at}.padding"), s.padding.vertical, MAX_SPACING)?;
    finite_in(&format!("{at}.padding"), s.padding.horizontal, MAX_SPACING)
}

fn options(
    at: &str,
    o: &[Choice],
    range: std::ops::RangeInclusive<usize>,
    weight: &mut usize,
) -> Result<(), Problem> {
    if !range.contains(&o.len()) {
        return fail(
            at,
            format_args!("{} to {} options", range.start(), range.end()),
        );
    }
    for (i, c) in o.iter().enumerate() {
        text_len(&format!("{at}[{i}].value"), &c.value, MAX_ITEM_KEY, weight)?;
        text_len(&format!("{at}[{i}].label"), &c.label, MAX_TEXT, weight)?;
    }
    Ok(())
}

/// Checks one node on its own (not its children). `weight` adds up the bytes of its texts.
fn check_node(at: &str, n: &Node, in_item: bool, weight: &mut usize) -> Result<(), Problem> {
    *weight += NODE_WEIGHT;
    if let Some(id) = &n.id {
        node_id(&format!("{at}.id"), id)?;
        *weight += id.len();
    }
    node_size(&format!("{at}.size"), &n.size)?;
    let kids = n.children.len();
    let want = |ok: bool, what: &str| {
        if ok {
            Ok(())
        } else {
            fail(at, format_args!("{what} (it has {kids})"))
        }
    };
    match &n.kind {
        Kind::Row(r) => stack(at, &r.stack)?,
        Kind::Column(s) => stack(at, s)?,
        Kind::Grid(g) => {
            if !(1..=12).contains(&g.columns) {
                return fail(at, "a grid has 1 to 12 columns");
            }
            if matches!(g.min_column_width, Some(w) if !(40..=1200).contains(&w)) {
                return fail(at, "min-column-width is 40 to 1200");
            }
            finite_in(&format!("{at}.spacing"), g.spacing, MAX_SPACING)?;
        }
        Kind::Scroll => want(kids == 1, "a scroll has one child")?,
        Kind::Section(s) => {
            if let Some(t) = &s.title {
                text_len(&format!("{at}.title"), t, MAX_TEXT, weight)?;
            }
            if s.collapsible && n.id.is_none() {
                return fail(at, "a collapsible section needs an id");
            }
            if s.toggle_events && n.id.is_none() {
                return fail(at, "a section with toggle events needs an id");
            }
        }
        _ => {}
    }
    if !matches!(
        n.kind,
        Kind::Row(_) | Kind::Column(_) | Kind::Grid(_) | Kind::Scroll | Kind::Section(_)
    ) {
        want(kids == 0, "this kind has no children")?;
    }
    match &n.kind {
        Kind::Text(t) => {
            if t.spans.is_empty() || t.spans.len() > MAX_SPANS {
                return fail(at, format_args!("a text has 1 to {MAX_SPANS} spans"));
            }
            if matches!(t.max_lines, Some(l) if !(1..=100).contains(&l)) {
                return fail(at, "max-lines is 1 to 100");
            }
            for (i, s) in t.spans.iter().enumerate() {
                text_len(&format!("{at}.spans[{i}]"), &s.text, MAX_TEXT, weight)?;
            }
        }
        Kind::Badge(b) => text_len(&format!("{at}.text"), &b.text, MAX_TEXT, weight)?,
        Kind::Chip(c) => text_len(&format!("{at}.label"), &c.label, MAX_TEXT, weight)?,
        Kind::Checkbox(c) => {
            text_len(&format!("{at}.label"), &c.label, MAX_TEXT, weight)?;
            if n.id.is_none() {
                return fail(at, "a checkbox needs an id");
            }
        }
        Kind::Tile(t) => {
            text_len(&format!("{at}.label"), &t.label, MAX_TEXT, weight)?;
            text_len(&format!("{at}.value"), &t.value, MAX_TEXT, weight)?;
        }
        Kind::Icon(i) => icon(&format!("{at}.name"), &i.name)?,
        Kind::Button(b) => {
            if b.label.is_none() && b.icon.is_none() {
                return fail(at, "a button needs a label or an icon");
            }
            if let Some(l) = &b.label {
                text_len(&format!("{at}.label"), l, MAX_TEXT, weight)?;
            }
            if let Some(i) = &b.icon {
                icon(&format!("{at}.icon"), i)?;
            }
            if n.id.is_none() {
                return fail(at, "a button needs an id");
            }
        }
        Kind::Since(s) => {
            if let Some(p) = &s.prefix {
                text_len(&format!("{at}.prefix"), p, MAX_TEXT, weight)?;
            }
        }
        Kind::Input(i) => {
            text_len(&format!("{at}.value"), &i.value, MAX_INPUT_VALUE, weight)?;
            if let Some(p) = &i.placeholder {
                text_len(&format!("{at}.placeholder"), p, MAX_TEXT, weight)?;
            }
            if let Some(i) = &i.icon {
                icon(&format!("{at}.icon"), i)?;
            }
            if matches!(i.debounce_ms, Some(ms) if ms > 5000) {
                return fail(at, "debounce-ms is 0 to 5000");
            }
            if n.id.is_none() {
                return fail(at, "an input needs an id");
            }
        }
        Kind::Select(s) => {
            options(
                &format!("{at}.options"),
                &s.options,
                1..=MAX_OPTIONS,
                weight,
            )?;
            if n.id.is_none() {
                return fail(at, "a select needs an id");
            }
        }
        Kind::Multi(m) => {
            options(
                &format!("{at}.options"),
                &m.options,
                1..=MAX_OPTIONS,
                weight,
            )?;
            if n.id.is_none() {
                return fail(at, "a multi needs an id");
            }
        }
        Kind::Segment(s) => {
            options(&format!("{at}.options"), &s.options, 2..=12, weight)?;
            if n.id.is_none() {
                return fail(at, "a segment needs an id");
            }
        }
        Kind::KeyedList(l) => {
            if in_item {
                return fail(at, "a list inside a list item");
            }
            if n.id.is_none() {
                return fail(at, "a list needs an id");
            }
            if matches!(l.item_height, Some(h) if !(24..=400).contains(&h)) {
                return fail(at, "item-height is 24 to 400");
            }
            if let Some(s) = l.spacing {
                finite_in(&format!("{at}.spacing"), s, MAX_SPACING)?;
            }
            if let Some(e) = &l.empty {
                text_len(&format!("{at}.empty"), e, MAX_TEXT, weight)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn check_item_key(at: &str, it: &ListItem, weight: &mut usize) -> Result<(), Problem> {
    if it.key.is_empty() {
        return fail(at, "a key is not empty");
    }
    text_len(&format!("{at}.key"), &it.key, MAX_ITEM_KEY, weight)
}

/// What the walk of one forest of nodes starts from.
struct Walk<'a> {
    nodes: &'a [Node],
    /// `parent_of[i]`: whether node `i` has been claimed by a parent (or a root).
    claimed: Vec<bool>,
    weight: usize,
    items: usize,
    /// Ids outside list items.
    ids: HashSet<&'a str>,
}

impl<'a> Walk<'a> {
    fn new(nodes: &'a [Node]) -> Result<Self, Problem> {
        if nodes.len() > MAX_NODES {
            return fail("tree", format_args!("more than {MAX_NODES} nodes"));
        }
        Ok(Walk {
            nodes,
            claimed: vec![false; nodes.len()],
            weight: 0,
            items: 0,
            ids: HashSet::new(),
        })
    }

    fn claim(&mut self, at: &str, i: u32) -> Result<usize, Problem> {
        let ix = i as usize;
        match self.claimed.get_mut(ix) {
            None => fail(
                at,
                format_args!("index {i} is outside the {} nodes", self.nodes.len()),
            ),
            Some(true) => fail(
                at,
                format_args!("node {i} has two parents (or is its own ancestor)"),
            ),
            Some(c) => {
                *c = true;
                Ok(ix)
            }
        }
    }

    /// Walks the subtree at `root` (depth first, no recursion). `item_ids` is the id set of the
    /// list item the subtree is the node of, or `None` outside items.
    fn subtree(
        &mut self,
        at: &str,
        root: u32,
        depth0: usize,
        in_item: bool,
    ) -> Result<(), Problem> {
        let root_ix = self.claim(at, root)?;
        let mut item_ids: HashSet<&'a str> = HashSet::new();
        let mut stack = vec![(root_ix, depth0, at.to_string())];
        // Lists met in this subtree: their items are walked afterwards (each is its own scope).
        let mut lists: Vec<(usize, String, usize)> = Vec::new();
        while let Some((ix, depth, place)) = stack.pop() {
            if depth > MAX_DEPTH {
                return fail(place, format_args!("nested deeper than {MAX_DEPTH} levels"));
            }
            let nodes = self.nodes;
            let n = &nodes[ix];
            check_node(&place, n, in_item, &mut self.weight)?;
            if let Some(id) = &n.id {
                let set = if in_item {
                    &mut item_ids
                } else {
                    &mut self.ids
                };
                if !set.insert(id.as_str()) {
                    return fail(&place, format_args!("the id {id:?} is used twice"));
                }
            }
            for (k, &c) in n.children.iter().enumerate() {
                let cp = format!("{place}.children[{k}]");
                let cix = self.claim(&cp, c)?;
                stack.push((cix, depth + 1, cp));
            }
            if let Kind::KeyedList(l) = &n.kind {
                lists.push((ix, place.clone(), depth));
                self.items += l.items.len();
                if self.items > MAX_ITEMS {
                    return fail(&place, format_args!("more than {MAX_ITEMS} list items"));
                }
            }
            if self.weight > MAX_WEIGHT {
                return fail(&place, "the tree weighs more than 16 MiB");
            }
        }
        for (ix, place, depth) in lists {
            let Kind::KeyedList(l) = &self.nodes[ix].kind else {
                continue;
            };
            self.items_of(&place, &l.items, depth + 1)?;
        }
        Ok(())
    }

    fn items_of(&mut self, at: &str, items: &'a [ListItem], depth: usize) -> Result<(), Problem> {
        let mut keys: HashSet<&str> = HashSet::new();
        for (i, it) in items.iter().enumerate() {
            let place = format!("{at}.items[{i}]");
            check_item_key(&place, it, &mut self.weight)?;
            if !keys.insert(it.key.as_str()) {
                return fail(&place, format_args!("the key {:?} is used twice", it.key));
            }
            self.subtree(&format!("{place}.node"), it.node, depth, true)?;
            if let Some(e) = it.expand {
                self.subtree(&format!("{place}.expand"), e, depth, true)?;
            }
        }
        Ok(())
    }

    fn all_claimed(&self, at: &str) -> Result<(), Problem> {
        match self.claimed.iter().position(|c| !c) {
            None => Ok(()),
            Some(i) => fail(at, format_args!("node {i} is not part of the tree")),
        }
    }
}

/// A whole tree: reachable from the root, every node used once, within all limits.
pub fn check_tree(t: &Tree) -> Result<(), Problem> {
    let mut w = Walk::new(&t.nodes)?;
    if t.nodes.is_empty() {
        return fail("tree", "no nodes");
    }
    w.subtree("tree.root", t.root, 1, false)?;
    w.all_claimed("tree")
}

/// An answer of `view` or `pane`.
pub fn check_change(c: &TreeChange) -> Result<(), Problem> {
    match c {
        TreeChange::Unchanged => Ok(()),
        TreeChange::Full(t) => check_tree(t),
        TreeChange::Update(patches) => {
            if patches.len() > MAX_PATCHES {
                return fail("update", format_args!("more than {MAX_PATCHES} operations"));
            }
            let mut weight = 0usize;
            for (i, p) in patches.iter().enumerate() {
                let at = format!("update[{i}]");
                match p {
                    Patch::Replace(t) => {
                        check_tree(t).map_err(|e| format!("{at}.replace: {e}"))?;
                        if t.nodes[t.root as usize].id.is_none() {
                            return fail(&at, "the root of a replacement needs an id");
                        }
                    }
                    Patch::ListUpdate(l) => {
                        node_id(&format!("{at}.id"), &l.id)?;
                        let mut w = Walk::new(&l.pool)?;
                        w.items_of(&format!("{at}.list"), &l.upsert, 1)?;
                        w.all_claimed(&format!("{at}.pool"))?;
                        weight += w.weight;
                        for (k, key) in l.remove.iter().enumerate() {
                            text_len(&format!("{at}.remove[{k}]"), key, MAX_ITEM_KEY, &mut weight)?;
                        }
                        if l.remove.len() > MAX_ITEMS {
                            return fail(&at, "too many removals");
                        }
                        if let Some(o) = &l.order {
                            if o.len() > MAX_ITEMS {
                                return fail(&at, "order names too many keys");
                            }
                            for key in o {
                                text_len(&format!("{at}.order"), key, MAX_ITEM_KEY, &mut weight)?;
                            }
                        }
                    }
                }
                if weight > MAX_WEIGHT {
                    return fail("update", "the update weighs more than 16 MiB");
                }
            }
            Ok(())
        }
    }
}

/// The marks of a text of `len` bytes.
pub fn check_marks(marks: &[Mark], text: &str) -> Result<(), Problem> {
    if marks.len() > MAX_MARKS {
        return fail("marks", format_args!("more than {MAX_MARKS} marks"));
    }
    let mut weight = 0;
    for (i, m) in marks.iter().enumerate() {
        let at = format!("marks[{i}]");
        let (s, e) = (m.start as usize, m.end as usize);
        if s >= e || e > text.len() || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            return fail(
                at,
                "start and end must be offsets of characters of the text, start before end",
            );
        }
        for (name, v) in [("hover", &m.hover), ("data", &m.data)] {
            if let Some(v) = v {
                text_len(&format!("{at}.{name}"), v, MAX_TITLE, &mut weight)?;
            }
        }
    }
    Ok(())
}

fn check_spans(at: &str, spans: &[Span], weight: &mut usize) -> Result<(), Problem> {
    if spans.len() > MAX_SPANS {
        return fail(at, format_args!("more than {MAX_SPANS} spans"));
    }
    for (i, s) in spans.iter().enumerate() {
        text_len(&format!("{at}[{i}]"), &s.text, MAX_TEXT, weight)?;
    }
    Ok(())
}

/// The arguments a card button hands to its command: few, named like the arguments of a command,
/// short values of plain text (the command checks them again against its own specs).
pub fn check_button_args(
    at: &str,
    args: &[(String, String)],
    weight: &mut usize,
) -> Result<(), Problem> {
    if args.len() > MAX_BUTTON_ARGS {
        return fail(at, format_args!("more than {MAX_BUTTON_ARGS} arguments"));
    }
    for (i, (name, value)) in args.iter().enumerate() {
        let name_ok = !name.is_empty()
            && name.len() <= 32
            && name
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'));
        // `match` is the marked text of the card, which Patina puts there itself.
        if !name_ok || name == "match" || args[..i].iter().any(|(n, _)| n == name) {
            return fail(
                format!("{at}[{i}]"),
                "an argument has a name of a-z 0-9 _ - (at most 32, not \"match\") that is used once",
            );
        }
        if value.chars().any(|c| c.is_control()) {
            return fail(format!("{at}[{i}]"), "a value holds a control character");
        }
        text_len(&format!("{at}[{i}]"), value, MAX_BUTTON_ARG_VALUE, weight)?;
    }
    Ok(())
}

/// A hover card.
pub fn check_card(c: &Card) -> Result<(), Problem> {
    let mut weight = 0;
    text_len("card.title", &c.title, MAX_TITLE, &mut weight)?;
    if c.body.len() > MAX_CARD_LINES {
        return fail(
            "card.body",
            format_args!("more than {MAX_CARD_LINES} lines"),
        );
    }
    if c.buttons.len() > MAX_CARD_BUTTONS {
        return fail(
            "card.buttons",
            format_args!("more than {MAX_CARD_BUTTONS} buttons"),
        );
    }
    for (i, l) in c.body.iter().enumerate() {
        check_spans(&format!("card.body[{i}]"), l, &mut weight)?;
    }
    for (i, b) in c.buttons.iter().enumerate() {
        text_len(
            &format!("card.buttons[{i}].label"),
            &b.label,
            MAX_TITLE,
            &mut weight,
        )?;
        text_len(
            &format!("card.buttons[{i}].command"),
            &b.command,
            MAX_KEY,
            &mut weight,
        )?;
        check_button_args(&format!("card.buttons[{i}].args"), &b.args, &mut weight)?;
    }
    if weight > MAX_WEIGHT {
        return fail("card", "too heavy");
    }
    Ok(())
}

/// The ids of contributions are `[a-z0-9._-]` words, as everywhere in Patina.
fn contribution_id(at: &str, id: &str) -> Result<(), Problem> {
    if patina_ids::valid_id(id) {
        Ok(())
    } else {
        fail(at, format_args!("{id:?} is no valid id (a-z 0-9 . _ -)"))
    }
}

/// What `docks.register` may carry: counts, id syntax, text sizes. That the rights allow each
/// kind and that it matches plugin.toml is checked by the caller.
pub fn check_contributions(c: &Contributions) -> Result<(), Problem> {
    fn count(at: &str, n: usize) -> Result<(), Problem> {
        if n > MAX_CONTRIBUTIONS {
            fail(at, format_args!("more than {MAX_CONTRIBUTIONS}"))
        } else {
            Ok(())
        }
    }
    count("views", c.views.len())?;
    count("pane-types", c.pane_types.len())?;
    count("bar-items", c.bar_items.len())?;
    count("marks", c.marks.len())?;
    count("hovers", c.hovers.len())?;
    count("menu", c.menu.len())?;
    count("commands", c.commands.len())?;
    count("bindings", c.bindings.len())?;
    count("settings", c.settings.len())?;
    let mut w = 0;
    macro_rules! title {
        ($at:expr, $s:expr) => {
            text_len(&$at, $s, MAX_TITLE, &mut w)
        };
    }
    for (i, v) in c.views.iter().enumerate() {
        contribution_id(&format!("views[{i}].id"), &v.id)?;
        title!(format!("views[{i}].title"), &v.title)?;
        if let Some(ic) = &v.icon {
            icon(&format!("views[{i}].icon"), ic)?;
        }
        if !(240..=1600).contains(&v.min_width) {
            return fail(format!("views[{i}].min-width"), "240 to 1600");
        }
    }
    for (i, p) in c.pane_types.iter().enumerate() {
        contribution_id(&format!("pane-types[{i}].kind"), &p.kind)?;
        title!(format!("pane-types[{i}].title"), &p.title)?;
    }
    for (i, b) in c.bar_items.iter().enumerate() {
        contribution_id(&format!("bar-items[{i}].id"), &b.id)?;
        title!(format!("bar-items[{i}].title"), &b.title)?;
        title!(format!("bar-items[{i}].applies"), &b.applies)?;
        if let ItemContent::Counters(list) = &b.content {
            if list.is_empty() || list.len() > MAX_COUNTERS {
                return fail(
                    format!("bar-items[{i}].content"),
                    format_args!("1 to {MAX_COUNTERS} counters"),
                );
            }
            for (k, c) in list.iter().enumerate() {
                title!(format!("bar-items[{i}].counters[{k}].label"), &c.label)?;
            }
        }
    }
    for (i, m) in c.marks.iter().enumerate() {
        contribution_id(&format!("marks[{i}].id"), &m.id)?;
        if m.pattern.is_empty() || m.pattern.len() > MAX_PATTERN {
            return fail(
                format!("marks[{i}].pattern"),
                format_args!("1 to {MAX_PATTERN} bytes"),
            );
        }
        title!(format!("marks[{i}].applies"), &m.applies)?;
    }
    for (i, h) in c.hovers.iter().enumerate() {
        contribution_id(&format!("hovers[{i}].id"), &h.id)?;
        title!(format!("hovers[{i}].title"), &h.title)?;
        if h.body.len() > MAX_CARD_LINES || h.buttons.len() > MAX_CARD_BUTTONS {
            return fail(format!("hovers[{i}]"), "too many lines or buttons");
        }
        for (k, b) in h.buttons.iter().enumerate() {
            check_button_args(&format!("hovers[{i}].buttons[{k}].args"), &b.args, &mut w)?;
        }
    }
    for (i, m) in c.menu.iter().enumerate() {
        contribution_id(&format!("menu[{i}].id"), &m.id)?;
        title!(format!("menu[{i}].title"), &m.title)?;
        title!(format!("menu[{i}].command"), &m.command)?;
    }
    for (i, k) in c.commands.iter().enumerate() {
        contribution_id(&format!("commands[{i}].id"), &k.id)?;
        title!(format!("commands[{i}].title"), &k.title)?;
        if k.args.len() > MAX_COMMAND_ARGS {
            return fail(format!("commands[{i}].args"), "too many arguments");
        }
    }
    for (i, b) in c.bindings.iter().enumerate() {
        title!(format!("bindings[{i}].chord"), &b.chord)?;
        title!(format!("bindings[{i}].command"), &b.command)?;
        if b.args.len() > MAX_COMMAND_ARGS {
            return fail(format!("bindings[{i}].args"), "too many arguments");
        }
    }
    for (i, s) in c.settings.iter().enumerate() {
        contribution_id(&format!("settings[{i}].id"), &s.id)?;
        count(&format!("settings[{i}].settings"), s.settings.len())?;
        for (k, it) in s.settings.iter().enumerate() {
            contribution_id(&format!("settings[{i}].settings[{k}].key"), &it.key)?;
        }
    }
    Ok(())
}
