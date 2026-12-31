// SPDX-License-Identifier: GPL-3.0-or-later
//! The tree of a plugin and what the user did in it (see the module docs).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use patina_plugin_host::limits;
use patina_plugin_host::wit::patina::plugin::types as wit;

use super::view::UiMsg;
use crate::cleantext;

/// Most items drawn of one list; the rest is a "N more" row.
pub const MAX_DRAWN_ITEMS: usize = 200;
/// Most nodes built for one view; the rest is left out.
pub const MAX_DRAWN_NODES: usize = 3_000;
/// Seconds under which `since` ages tick once a second.
const FAST_AGE: i64 = 60;

/// The key of a list item: the list's id and the item's key.
pub type ItemKey = (String, String);

/// Where a node sends from: its id and, inside a list item, the list and the item's key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Slot {
    pub id: String,
    pub item: Option<ItemKey>,
}

impl Slot {
    pub fn new(id: &str, item: Option<(&str, &str)>) -> Self {
        Slot {
            id: id.to_owned(),
            item: item.map(|(list, key)| (list.to_owned(), key.to_owned())),
        }
    }

    /// The target of an event of this node.
    pub fn target(&self) -> wit::UiTarget {
        wit::UiTarget {
            id: self.id.clone(),
            item: self.item.as_ref().map(|(list, key)| wit::ItemRef {
                list_id: list.clone(),
                key: key.clone(),
            }),
        }
    }
}

/// A node of the arena: the WIT node with its children as arena slots. A list's items are not
/// in `kind` (it is the list's settings only) but in `items`.
#[derive(Clone, Debug)]
pub struct Node {
    pub id: Option<String>,
    pub size: wit::NodeSize,
    pub kind: wit::Kind,
    pub children: Vec<usize>,
    pub items: Vec<Item>,
    /// The slot of the parent (`None`: the root, or the root of a list item).
    parent: Option<usize>,
}

/// An item of a keyed list; `node` and `expand` are arena slots.
#[derive(Clone, Debug)]
pub struct Item {
    pub key: String,
    pub node: usize,
    pub expand: Option<usize>,
    pub open: Option<bool>,
    pub color: Option<wit::Color>,
}

/// What a select, segment or multi has as value.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    One(Option<String>),
    Many(wit::MultiValue),
}

/// Whether [`UiState::apply`] changed the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Unchanged,
    Changed,
}

impl Applied {
    pub fn changed(self) -> bool {
        self == Applied::Changed
    }
}

/// Typed text of an input and the value the plugin had when it was typed.
#[derive(Clone, Debug)]
struct Typed {
    text: String,
    plugin: String,
}

#[derive(Clone, Debug)]
struct Picked {
    mine: Pick,
    plugin: Pick,
}

/// The user's open/closed choice and the plugin's `open` it was made against.
#[derive(Clone, Debug)]
struct Opened {
    mine: bool,
    plugin: Option<bool>,
}

// ---- Cleaning of plugin text ----

/// A text of several lines: line breaks stay, control and invisible characters go.
fn clean_block(raw: &str) -> String {
    let text: String = raw
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if cleantext::is_hidden(c) => None,
            c => Some(c),
        })
        .collect();
    cleantext::cut_bytes(&text, limits::MAX_TEXT).to_owned()
}

/// A text of one line: line breaks become spaces, control and invisible characters go.
fn clean_inline(raw: &str) -> String {
    let text: String = raw
        .chars()
        .filter_map(|c| match c {
            '\n' | '\t' => Some(' '),
            c if cleantext::is_hidden(c) => None,
            c => Some(c),
        })
        .collect();
    cleantext::cut_bytes(&text, limits::MAX_TEXT).to_owned()
}

fn clean_opt(raw: &Option<String>) -> Option<String> {
    raw.as_deref().map(clean_inline)
}

fn clean_choices(options: &[wit::Choice]) -> Vec<wit::Choice> {
    options
        .iter()
        .take(limits::MAX_OPTIONS)
        .map(|c| wit::Choice {
            value: c.value.clone(),
            label: clean_inline(&c.label),
            color: c.color,
        })
        .collect()
}

/// `kind` with its texts cleaned; a list keeps its settings only (its items go to the node).
fn clean_kind(kind: &wit::Kind) -> wit::Kind {
    use wit::Kind;
    match kind {
        Kind::Text(t) => Kind::Text(wit::TextNode {
            spans: t
                .spans
                .iter()
                .take(limits::MAX_SPANS)
                .map(|s| wit::Span {
                    text: clean_block(&s.text),
                    ..s.clone()
                })
                .collect(),
            ..t.clone()
        }),
        Kind::Section(s) => Kind::Section(wit::Section {
            title: clean_opt(&s.title),
            ..s.clone()
        }),
        Kind::Badge(b) => Kind::Badge(wit::Badge {
            text: clean_inline(&b.text),
            ..b.clone()
        }),
        Kind::Chip(c) => Kind::Chip(wit::Chip {
            label: clean_inline(&c.label),
            ..c.clone()
        }),
        Kind::Checkbox(c) => Kind::Checkbox(wit::Checkbox {
            label: clean_inline(&c.label),
            ..c.clone()
        }),
        Kind::Tile(t) => Kind::Tile(wit::Tile {
            label: clean_inline(&t.label),
            value: clean_inline(&t.value),
            ..t.clone()
        }),
        Kind::Button(b) => Kind::Button(wit::Button {
            label: clean_opt(&b.label),
            ..b.clone()
        }),
        Kind::Since(s) => Kind::Since(wit::Since {
            prefix: clean_opt(&s.prefix),
            ..s.clone()
        }),
        Kind::Input(i) => Kind::Input(wit::Input {
            value: cleantext::cut_bytes(&clean_inline_long(&i.value), limits::MAX_INPUT_VALUE)
                .to_owned(),
            placeholder: clean_opt(&i.placeholder),
            ..i.clone()
        }),
        Kind::Select(s) => Kind::Select(wit::Select {
            options: clean_choices(&s.options),
            placeholder: clean_opt(&s.placeholder),
            value: s.value.clone(),
        }),
        Kind::Multi(m) => Kind::Multi(wit::Multi {
            options: clean_choices(&m.options),
            value: m.value.clone(),
        }),
        Kind::Segment(s) => Kind::Segment(wit::Segment {
            options: clean_choices(&s.options),
            value: s.value.clone(),
        }),
        Kind::KeyedList(l) => Kind::KeyedList(wit::ListNode {
            items: Vec::new(),
            item_height: l.item_height,
            spacing: l.spacing,
            empty: clean_opt(&l.empty),
            toggle_events: l.toggle_events,
        }),
        other => other.clone(),
    }
}

/// [`clean_inline`] without the cut at `MAX_TEXT` (the value of an input may be longer).
fn clean_inline_long(raw: &str) -> String {
    raw.chars()
        .filter_map(|c| match c {
            '\n' | '\t' => Some(' '),
            c if cleantext::is_hidden(c) => None,
            c => Some(c),
        })
        .collect()
}

// ---- Importing a forest of WIT nodes ----

/// Nodes checked and converted, with their own local slots (the indexes of the WIT list).
struct Fragment {
    nodes: Vec<Node>,
    /// Ids of nodes outside list items: (local slot, id).
    ids: Vec<(usize, String)>,
    newest_since: Option<i64>,
}

/// Checks the forest of `nodes` that grows from `roots` and converts it. Every node must be
/// used exactly once (no sharing, no cycle, none left over), within the host's limits.
/// `roots_in_item`: the roots are list item nodes (so a list in them is refused and their ids
/// need not be unique tree-wide).
fn import(nodes: &[wit::Node], roots: &[u32], roots_in_item: bool) -> Result<Fragment, String> {
    if nodes.len() > limits::MAX_NODES {
        return Err(format!("more than {} nodes", limits::MAX_NODES));
    }
    let mut claimed = vec![false; nodes.len()];
    let claim = |claimed: &mut Vec<bool>, i: u32, at: &str| -> Result<usize, String> {
        let ix = i as usize;
        match claimed.get_mut(ix) {
            None => Err(format!(
                "{at}: index {i} is outside the {} nodes",
                nodes.len()
            )),
            Some(true) => Err(format!("{at}: node {i} has two parents")),
            Some(c) => {
                *c = true;
                Ok(ix)
            }
        }
    };
    let mut out: Vec<Option<Node>> = (0..nodes.len()).map(|_| None).collect();
    let mut ids = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut items_total = 0usize;
    let mut newest_since: Option<i64> = None;
    let mut stack: Vec<(usize, usize, bool)> = Vec::new();
    for &r in roots {
        stack.push((claim(&mut claimed, r, "root")?, 1, roots_in_item));
    }
    while let Some((ix, depth, in_item)) = stack.pop() {
        if depth > limits::MAX_DEPTH {
            return Err(format!("nested deeper than {} levels", limits::MAX_DEPTH));
        }
        let Some(w) = nodes.get(ix) else {
            return Err("a node is missing".to_owned());
        };
        let mut children = Vec::with_capacity(w.children.len());
        for &c in &w.children {
            let cix = claim(&mut claimed, c, "child")?;
            children.push(cix);
            stack.push((cix, depth + 1, in_item));
        }
        let mut items = Vec::new();
        if let wit::Kind::KeyedList(l) = &w.kind {
            if in_item {
                return Err("a list inside a list item".to_owned());
            }
            items_total += l.items.len();
            if items_total > limits::MAX_ITEMS {
                return Err(format!("more than {} list items", limits::MAX_ITEMS));
            }
            let mut keys: HashSet<&str> = HashSet::new();
            for it in &l.items {
                if it.key.is_empty() || it.key.len() > limits::MAX_ITEM_KEY {
                    return Err("an item key is 1 to 512 bytes".to_owned());
                }
                if !keys.insert(it.key.as_str()) {
                    return Err(format!("the key {:?} is used twice", it.key));
                }
                let node = claim(&mut claimed, it.node, "item node")?;
                stack.push((node, depth + 1, true));
                let expand = match it.expand {
                    Some(e) => {
                        let e = claim(&mut claimed, e, "item expand")?;
                        stack.push((e, depth + 1, true));
                        Some(e)
                    }
                    None => None,
                };
                items.push(Item {
                    key: it.key.clone(),
                    node,
                    expand,
                    open: it.open,
                    color: it.color,
                });
            }
        }
        if let Some(id) = &w.id {
            if id.is_empty() || id.len() > limits::MAX_NODE_ID {
                return Err("an id is 1 to 64 bytes".to_owned());
            }
            if !in_item {
                if !seen.insert(id.as_str()) {
                    return Err(format!("the id {id:?} is used twice"));
                }
                ids.push((ix, id.clone()));
            }
        }
        if let wit::Kind::Since(s) = &w.kind {
            newest_since = Some(newest_since.map_or(s.at, |n| n.max(s.at)));
        }
        out[ix] = Some(Node {
            id: w.id.clone(),
            size: w.size,
            kind: clean_kind(&w.kind),
            children,
            items,
            parent: None,
        });
    }
    let nodes: Option<Vec<Node>> = out.into_iter().collect();
    let Some(nodes) = nodes else {
        return Err("a node is not part of the tree".to_owned());
    };
    Ok(Fragment {
        nodes,
        ids,
        newest_since,
    })
}

// ---- The arena ----

#[derive(Clone, Debug, Default)]
struct Core {
    nodes: Vec<Option<Node>>,
    free: Vec<usize>,
    live: usize,
    root: Option<usize>,
    /// The ids of nodes outside list items.
    ids: HashMap<String, usize>,
    newest_since: Option<i64>,
}

/// What a patch asks the user state to forget.
#[derive(Default)]
struct Effects {
    /// Items upserted with an `open`: the plugin's value counts again.
    reset_items: Vec<ItemKey>,
}

impl Core {
    fn from_tree(tree: &wit::Tree) -> Result<Core, String> {
        let frag = import(&tree.nodes, &[tree.root], false)?;
        let mut core = Core::default();
        let slots = core.splice(frag);
        core.root = tree
            .root
            .try_into()
            .ok()
            .and_then(|r: usize| slots.get(r))
            .copied();
        Ok(core)
    }

    fn node(&self, ix: usize) -> Option<&Node> {
        self.nodes.get(ix).and_then(Option::as_ref)
    }

    fn named(&self, id: &str) -> Option<&Node> {
        self.ids.get(id).and_then(|&ix| self.node(ix))
    }

    fn item(&self, list: &str, key: &str) -> Option<&Item> {
        self.named(list)?.items.iter().find(|i| i.key == key)
    }

    /// The node of `slot`: outside list items by id, inside by the item's key and the id.
    fn find(&self, slot: &Slot) -> Option<&Node> {
        let Some((list, key)) = &slot.item else {
            return self.named(&slot.id);
        };
        let item = self.item(list, key)?;
        let mut stack: Vec<usize> = std::iter::once(item.node).chain(item.expand).collect();
        while let Some(ix) = stack.pop() {
            let node = self.node(ix)?;
            if node.id.as_deref() == Some(slot.id.as_str()) {
                return Some(node);
            }
            stack.extend(node.children.iter().copied());
        }
        None
    }

    fn alloc(&mut self) -> usize {
        self.live += 1;
        if let Some(ix) = self.free.pop() {
            ix
        } else {
            self.nodes.push(None);
            self.nodes.len() - 1
        }
    }

    /// Puts a checked fragment into free slots; returns the slot of each local node.
    fn splice(&mut self, frag: Fragment) -> Vec<usize> {
        let slots: Vec<usize> = frag.nodes.iter().map(|_| self.alloc()).collect();
        for (local, mut node) in frag.nodes.into_iter().enumerate() {
            for c in &mut node.children {
                *c = slots[*c];
            }
            for item in &mut node.items {
                item.node = slots[item.node];
                item.expand = item.expand.map(|e| slots[e]);
            }
            self.nodes[slots[local]] = Some(node);
        }
        for &slot in &slots {
            let kids: Vec<usize> = self
                .node(slot)
                .map(|n| n.children.clone())
                .unwrap_or_default();
            for k in kids {
                if let Some(Some(n)) = self.nodes.get_mut(k) {
                    n.parent = Some(slot);
                }
            }
        }
        for (local, id) in frag.ids {
            self.ids.insert(id, slots[local]);
        }
        if let Some(at) = frag.newest_since {
            self.newest_since = Some(self.newest_since.map_or(at, |n| n.max(at)));
        }
        slots
    }

    /// Frees the subtree at `root` (and, through list items, the item nodes).
    fn free_subtree(&mut self, root: usize, in_item: bool) {
        let mut stack = vec![(root, in_item)];
        while let Some((ix, item)) = stack.pop() {
            let Some(node) = self.nodes.get_mut(ix).and_then(Option::take) else {
                continue;
            };
            if !item {
                if let Some(id) = &node.id {
                    if self.ids.get(id) == Some(&ix) {
                        self.ids.remove(id);
                    }
                }
            }
            stack.extend(node.children.iter().map(|&c| (c, item)));
            for it in &node.items {
                stack.extend(std::iter::once(it.node).chain(it.expand).map(|c| (c, true)));
            }
            self.free.push(ix);
            self.live = self.live.saturating_sub(1);
        }
    }

    /// How many nodes the subtree at `root` has, and the ids outside list items.
    fn measure(&self, root: usize, in_item: bool) -> (usize, HashSet<String>) {
        let mut ids = HashSet::new();
        let mut count = 0;
        let mut stack = vec![(root, in_item)];
        while let Some((ix, item)) = stack.pop() {
            let Some(node) = self.node(ix) else { continue };
            count += 1;
            if let (false, Some(id)) = (item, &node.id) {
                ids.insert(id.clone());
            }
            stack.extend(node.children.iter().map(|&c| (c, item)));
            for it in &node.items {
                stack.extend(std::iter::once(it.node).chain(it.expand).map(|c| (c, true)));
            }
        }
        (count, ids)
    }

    /// One patch. It checks everything first and changes the arena only when nothing can fail.
    fn apply(&mut self, patch: &wit::Patch, effects: &mut Effects) -> Result<(), String> {
        match patch {
            wit::Patch::Replace(tree) => self.replace(tree),
            wit::Patch::ListUpdate(l) => self.list_update(l, effects),
        }
    }

    fn replace(&mut self, tree: &wit::Tree) -> Result<(), String> {
        let id = tree
            .nodes
            .get(tree.root as usize)
            .and_then(|n| n.id.as_deref())
            .ok_or("the root of a replacement needs an id")?;
        let old = *self
            .ids
            .get(id)
            .ok_or_else(|| format!("replace: no node with the id {id:?}"))?;
        let frag = import(&tree.nodes, &[tree.root], false)?;
        let (old_count, old_ids) = self.measure(old, false);
        if let Some((_, clash)) = frag
            .ids
            .iter()
            .find(|(_, i)| self.ids.contains_key(i) && !old_ids.contains(i))
        {
            return Err(format!("replace: the id {clash:?} is used elsewhere"));
        }
        if self.live - old_count + frag.nodes.len() > limits::MAX_NODES {
            return Err(format!("more than {} nodes", limits::MAX_NODES));
        }
        let parent = self.node(old).and_then(|n| n.parent);
        let position = match parent {
            Some(p) => Some(
                self.node(p)
                    .and_then(|n| n.children.iter().position(|&c| c == old))
                    .ok_or("replace: the tree is inconsistent")?,
            ),
            None => None,
        };
        let root_local = tree.root as usize;
        self.free_subtree(old, false);
        let slots = self.splice(frag);
        let new = slots[root_local];
        match (parent, position) {
            (Some(p), Some(at)) => {
                if let Some(Some(n)) = self.nodes.get_mut(p) {
                    n.children[at] = new;
                }
                if let Some(Some(n)) = self.nodes.get_mut(new) {
                    n.parent = Some(p);
                }
            }
            _ => self.root = Some(new),
        }
        Ok(())
    }

    fn list_update(&mut self, l: &wit::ListPatch, effects: &mut Effects) -> Result<(), String> {
        let list_ix = *self
            .ids
            .get(&l.id)
            .ok_or_else(|| format!("list-update: no node with the id {:?}", l.id))?;
        let Some(list) = self.node(list_ix) else {
            return Err("list-update: the tree is inconsistent".to_owned());
        };
        if !matches!(list.kind, wit::Kind::KeyedList(_)) {
            return Err(format!("list-update: {:?} is no list", l.id));
        }
        let roots: Vec<u32> = l
            .upsert
            .iter()
            .flat_map(|i| std::iter::once(i.node).chain(i.expand))
            .collect();
        let frag = import(&l.pool, &roots, true)?;
        let mut upsert_keys: HashSet<&str> = HashSet::new();
        for it in &l.upsert {
            if it.key.is_empty() || it.key.len() > limits::MAX_ITEM_KEY {
                return Err("an item key is 1 to 512 bytes".to_owned());
            }
            if !upsert_keys.insert(it.key.as_str()) {
                return Err(format!("the key {:?} is upserted twice", it.key));
            }
        }
        let removed: HashSet<&str> = l.remove.iter().map(String::as_str).collect();
        let mut final_keys: HashSet<&str> = list
            .items
            .iter()
            .map(|i| i.key.as_str())
            .filter(|k| !removed.contains(k))
            .collect();
        final_keys.extend(upsert_keys.iter().copied());
        if final_keys.len() > limits::MAX_ITEMS {
            return Err(format!("more than {} list items", limits::MAX_ITEMS));
        }
        if let Some(order) = &l.order {
            let named: HashSet<&str> = order.iter().map(String::as_str).collect();
            if order.len() != final_keys.len() || named != final_keys {
                return Err("order must name exactly the keys of the list, each once".to_owned());
            }
        }
        // The nodes of the removed and the replaced items go.
        let dropped: Vec<usize> = list
            .items
            .iter()
            .filter(|i| removed.contains(i.key.as_str()) || upsert_keys.contains(i.key.as_str()))
            .flat_map(|i| std::iter::once(i.node).chain(i.expand))
            .collect();
        let freed: usize = dropped.iter().map(|&r| self.measure(r, true).0).sum();
        if self.live.saturating_sub(freed) + frag.nodes.len() > limits::MAX_NODES {
            return Err(format!("more than {} nodes", limits::MAX_NODES));
        }
        // ---- Nothing can fail from here on. ----
        let slots = self.splice(frag);
        for r in dropped {
            self.free_subtree(r, true);
        }
        let mut fresh: HashMap<&str, Item> = l
            .upsert
            .iter()
            .map(|i| {
                (
                    i.key.as_str(),
                    Item {
                        key: i.key.clone(),
                        node: slots[i.node as usize],
                        expand: i.expand.map(|e| slots[e as usize]),
                        open: i.open,
                        color: i.color,
                    },
                )
            })
            .collect();
        for it in l.upsert.iter().filter(|i| i.open.is_some()) {
            effects.reset_items.push((l.id.clone(), it.key.clone()));
        }
        let Some(Some(node)) = self.nodes.get_mut(list_ix) else {
            return Ok(());
        };
        let old = std::mem::take(&mut node.items);
        let mut items: Vec<Item> = Vec::with_capacity(old.len() + fresh.len());
        for item in old {
            if removed.contains(item.key.as_str()) {
                continue;
            }
            // A known key is replaced in place.
            match fresh.remove(item.key.as_str()) {
                Some(new) => items.push(new),
                None => items.push(item),
            }
        }
        for it in &l.upsert {
            if let Some(new) = fresh.remove(it.key.as_str()) {
                items.push(new);
            }
        }
        if let Some(order) = &l.order {
            let mut by_key: HashMap<String, Item> =
                items.into_iter().map(|i| (i.key.clone(), i)).collect();
            items = order.iter().filter_map(|k| by_key.remove(k)).collect();
        }
        node.items = items;
        Ok(())
    }
}

// ---- Values of the nodes ----

/// The value a plugin gave a select, segment or multi.
pub fn plugin_pick(kind: &wit::Kind) -> Option<Pick> {
    match kind {
        wit::Kind::Select(s) => Some(Pick::One(s.value.clone())),
        wit::Kind::Segment(s) => Some(Pick::One(s.value.clone())),
        wit::Kind::Multi(m) => Some(Pick::Many(m.value.clone())),
        _ => None,
    }
}

/// Whether `option` is on (`Some(true)`), off in a tri-state (`Some(false)`) or neutral.
pub fn multi_state(value: &wit::MultiValue, option: &str) -> Option<bool> {
    match value {
        wit::MultiValue::Chosen(set) => set.iter().any(|v| v == option).then_some(true),
        wit::MultiValue::Tri(pairs) => pairs.iter().find(|(k, _)| k == option).map(|(_, on)| *on),
    }
}

/// The value of a multi after a click on `option`: off, on, off (a list of the chosen options
/// in the order of `options`), or in the tri-state neutral, on, off, neutral.
pub fn multi_cycle(
    value: &wit::MultiValue,
    options: &[wit::Choice],
    option: &str,
) -> wit::MultiValue {
    match value {
        wit::MultiValue::Chosen(_) => {
            let now = multi_state(value, option).is_some();
            wit::MultiValue::Chosen(
                options
                    .iter()
                    .filter(|c| {
                        if c.value == option {
                            !now
                        } else {
                            multi_state(value, &c.value).is_some()
                        }
                    })
                    .map(|c| c.value.clone())
                    .collect(),
            )
        }
        wit::MultiValue::Tri(_) => {
            let next = match multi_state(value, option) {
                None => Some(true),
                Some(true) => Some(false),
                Some(false) => None,
            };
            wit::MultiValue::Tri(
                options
                    .iter()
                    .filter_map(|c| {
                        let state = if c.value == option {
                            next
                        } else {
                            multi_state(value, &c.value)
                        };
                        state.map(|on| (c.value.clone(), on))
                    })
                    .collect(),
            )
        }
    }
}

/// The value of a multi as the `change` event carries it: JSON.
pub fn multi_json(value: &wit::MultiValue) -> String {
    match value {
        wit::MultiValue::Chosen(set) => serde_json::Value::from(set.clone()),
        wit::MultiValue::Tri(pairs) => serde_json::Value::Object(
            pairs
                .iter()
                .map(|(k, on)| {
                    (
                        k.clone(),
                        serde_json::Value::from(if *on { "on" } else { "off" }),
                    )
                })
                .collect(),
        ),
    }
    .to_string()
}

// ---- The state ----

/// One plugin tree and what the user did in it.
#[derive(Debug, Default)]
pub struct UiState {
    core: Core,
    typed: HashMap<Slot, Typed>,
    picks: HashMap<Slot, Picked>,
    sections: HashMap<Slot, Opened>,
    items: HashMap<ItemKey, Opened>,
}

impl UiState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether there is no tree yet.
    pub fn is_empty(&self) -> bool {
        self.core.root.is_none()
    }

    pub fn root(&self) -> Option<usize> {
        self.core.root
    }

    pub fn node(&self, ix: usize) -> Option<&Node> {
        self.core.node(ix)
    }

    /// The number of nodes in the arena (list item nodes included).
    pub fn node_count(&self) -> usize {
        self.core.live
    }

    /// The node with this id outside list items.
    pub fn find(&self, id: &str) -> Option<&Node> {
        self.core.named(id)
    }

    pub fn find_slot(&self, slot: &Slot) -> Option<&Node> {
        self.core.find(slot)
    }

    pub fn item(&self, list: &str, key: &str) -> Option<&Item> {
        self.core.item(list, key)
    }

    /// Applies what a plugin answered. The old tree stays on an error.
    pub fn apply(&mut self, change: wit::TreeChange) -> Result<Applied, String> {
        match change {
            wit::TreeChange::Unchanged => Ok(Applied::Unchanged),
            wit::TreeChange::Full(tree) => {
                self.core = Core::from_tree(&tree)?;
                self.reconcile();
                Ok(Applied::Changed)
            }
            wit::TreeChange::Update(patches) => {
                if patches.is_empty() {
                    return Ok(Applied::Unchanged);
                }
                if patches.len() > limits::MAX_PATCHES {
                    return Err(format!("more than {} operations", limits::MAX_PATCHES));
                }
                if self.core.root.is_none() {
                    return Err("an update before the first tree".to_owned());
                }
                let mut effects = Effects::default();
                let located = |i: usize, e: String| format!("update[{i}]: {e}");
                if let [patch] = patches.as_slice() {
                    // A patch checks everything before it changes anything.
                    self.core
                        .apply(patch, &mut effects)
                        .map_err(|e| located(0, e))?;
                } else {
                    let mut work = self.core.clone();
                    for (i, patch) in patches.iter().enumerate() {
                        work.apply(patch, &mut effects).map_err(|e| located(i, e))?;
                    }
                    self.core = work;
                }
                for key in &effects.reset_items {
                    self.items.remove(key);
                }
                self.reconcile();
                Ok(Applied::Changed)
            }
        }
    }

    /// Drops what the user did in nodes that are gone or that the plugin has set to another
    /// value than the one the user's choice was made against.
    fn reconcile(&mut self) {
        let core = &self.core;
        self.typed.retain(|slot, t| {
            matches!(core.find(slot).map(|n| &n.kind),
                Some(wit::Kind::Input(i)) if i.value == t.plugin)
        });
        self.picks.retain(|slot, p| {
            core.find(slot)
                .and_then(|n| plugin_pick(&n.kind))
                .is_some_and(|now| now == p.plugin)
        });
        self.sections.retain(|slot, o| {
            matches!(core.find(slot).map(|n| &n.kind),
                Some(wit::Kind::Section(s)) if s.collapsible && Some(s.open) == o.plugin)
        });
        self.items.retain(|(list, key), o| {
            core.item(list, key)
                .is_some_and(|i| i.expand.is_some() && i.open == o.plugin)
        });
    }

    /// The text of an input: what the user typed while the plugin's value is still `plugin`.
    pub fn typed<'a>(&'a self, slot: &Slot, plugin: &'a str) -> &'a str {
        match self.typed.get(slot) {
            Some(t) if t.plugin == plugin => &t.text,
            _ => plugin,
        }
    }

    /// The value of a select, segment or multi: the user's last pick, else the plugin's.
    pub fn picked(&self, slot: &Slot, kind: &wit::Kind) -> Pick {
        let plugin = plugin_pick(kind).unwrap_or(Pick::One(None));
        match self.picks.get(slot) {
            Some(p) if p.plugin == plugin => p.mine.clone(),
            _ => plugin,
        }
    }

    /// Whether a section shows its children: the user's choice, else `first`.
    pub fn section_open(&self, slot: &Slot, first: bool) -> bool {
        match self.sections.get(slot) {
            Some(o) if o.plugin == Some(first) => o.mine,
            _ => first,
        }
    }

    /// Whether the item shows its `expand`.
    pub fn item_open(&self, list: &str, item: &Item) -> bool {
        if item.expand.is_none() {
            return false;
        }
        let key = (list.to_owned(), item.key.clone());
        match self.items.get(&key) {
            Some(o) if o.plugin == item.open => o.mine,
            _ => item.open.unwrap_or(false),
        }
    }

    /// How often the ages of `since` nodes count up: every second while the newest is under
    /// a minute old, else every 30 seconds; `None`: no `since` in the tree.
    pub fn tick_every(&self, now: i64) -> Option<Duration> {
        let newest = self.core.newest_since?;
        Some(if now.saturating_sub(newest) < FAST_AGE {
            Duration::from_secs(1)
        } else {
            Duration::from_secs(30)
        })
    }

    /// Whether the node of `slot` sends `toggle` events (a section or list with
    /// `toggle-events`).
    pub(super) fn section_events(&self, slot: &Slot) -> bool {
        matches!(self.core.find(slot).map(|n| &n.kind),
            Some(wit::Kind::Section(s)) if s.toggle_events)
    }

    pub(super) fn list_events(&self, list: &str, key: &str) -> bool {
        self.core.item(list, key).is_some()
            && matches!(self.core.named(list).map(|n| &n.kind),
                Some(wit::Kind::KeyedList(l)) if l.toggle_events)
    }

    /// Records what the user did and returns the event for the plugin (`None`: nothing to
    /// send, or the node is gone).
    pub fn update(&mut self, msg: &UiMsg) -> Option<wit::UiEvent> {
        let event = msg.to_event(self);
        self.record(msg);
        event
    }

    fn record(&mut self, msg: &UiMsg) {
        match msg {
            UiMsg::Click(_) | UiMsg::Remove(_) | UiMsg::ItemClick { .. } | UiMsg::Check { .. } => {}
            UiMsg::Input { slot, text, .. } => {
                let Some(wit::Kind::Input(i)) = self.core.find(slot).map(|n| &n.kind) else {
                    return;
                };
                let text = cleantext::cut_bytes(text, limits::MAX_INPUT_VALUE).to_owned();
                let plugin = i.value.clone();
                self.typed.insert(slot.clone(), Typed { text, plugin });
            }
            UiMsg::Pick { slot, value } => {
                self.pick(slot, Pick::One(Some(value.clone())));
            }
            UiMsg::Multi { slot, value } => self.pick(slot, Pick::Many(value.clone())),
            UiMsg::Section { slot, open } => {
                let Some(wit::Kind::Section(s)) = self.core.find(slot).map(|n| &n.kind) else {
                    return;
                };
                if s.collapsible {
                    let plugin = Some(s.open);
                    self.sections.insert(
                        slot.clone(),
                        Opened {
                            mine: *open,
                            plugin,
                        },
                    );
                }
            }
            UiMsg::ItemToggle { list, key, open } => {
                let Some(item) = self.core.item(list, key) else {
                    return;
                };
                if item.expand.is_some() {
                    let plugin = item.open;
                    self.items.insert(
                        (list.clone(), key.clone()),
                        Opened {
                            mine: *open,
                            plugin,
                        },
                    );
                }
            }
        }
    }

    fn pick(&mut self, slot: &Slot, mine: Pick) {
        let Some(plugin) = self.core.find(slot).and_then(|n| plugin_pick(&n.kind)) else {
            return;
        };
        self.picks.insert(slot.clone(), Picked { mine, plugin });
    }
}

#[cfg(test)]
impl UiState {
    /// Tests: how many entries of user state are kept.
    pub(super) fn remembered(&self) -> usize {
        self.typed.len() + self.picks.len() + self.sections.len() + self.items.len()
    }
}
