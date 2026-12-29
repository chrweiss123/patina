// SPDX-License-Identifier: GPL-3.0-or-later
//! How Patina draws the layout tree of a plugin of API 5 (`plugin/layout.rs` reads it) and
//! keeps what belongs to the user: open sections and list items, typed text, picked values and
//! the scroll position of lists, by id (and list key) across new trees and updates.
//!
//! The view is generic over its message (the sidebar wraps [`LayoutMsg`] into its own) and over
//! a [`Host`] that draws the API 4 tables and forms a tree may hold (their state lives with the
//! sidebar). Every text goes through the widgets of `present_view`; a text of several spans is
//! masked as one text first, and if the masking changes it the masked text is shown whole in
//! the first span's style, so nothing leaks across a span border.
//!
//! Lists are virtualised like the tables of API 4: only the items in view and [`OVERSCAN`]
//! more on each side are built; spacers stand for the rest. A closed item is exactly
//! `item_height` high (its content is clipped), an open one is estimated ([`estimate`]); the
//! estimate only moves the scroll position a little, items never overlap.
//!
//! Sizes: `fill`, `{"fill": n}`, `content` and pixels map to iced's lengths (pixels are scaled
//! with the interface). `max_width`/`max_height` are a container's limits; `min_width` and
//! `min_height` are a zero-high (zero-wide) spacer beside the node, which iced honours while the
//! room allows it. Inside a vertical scroll a `fill` height counts as `content`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use iced::widget::{
    button, column, container, grid, pick_list, responsive, rich_text, row, scrollable, stack,
    Space,
};
use iced::{Alignment, Element, Length, Padding};
use serde_json::{Map, Value};

use crate::fonts;
use crate::i18n::{tr, Lang};
use crate::icons::{self, Glyph};
use crate::overlay;
use crate::plugin::form;
use crate::plugin::layout::{
    self, Align, Choice, Frame, IconSize, Item, ItemRef, Kind, Layout, LayoutEvent, List,
    MultiValue, Node, Patch, Stack, Style, Wrap,
};
use crate::plugin::ui::{self, ButtonStyle, Color};
use crate::plugin_display::{color_pill, color_text};
use crate::present_view::{self, span, text, text_input};
use crate::theme::{self, dim, ButtonKind};

/// Items built above and below the visible ones.
pub const OVERSCAN: usize = 6;
/// The height assumed for a list before it reports its own (unscaled pixels).
const FIRST_HEIGHT: f32 = 1200.0;
/// The most a list or scroll inside a vertical scroll takes (unscaled pixels).
const NESTED_HEIGHT: f32 = 360.0;
/// The height of a button, input, select and segment (unscaled pixels).
const CONTROL_HEIGHT: f32 = 30.0;
/// The width of the colour stripe of a list item (unscaled pixels).
const STRIPE: f32 = 3.0;
/// How long `since` ages tick once a second (seconds).
const FAST_AGE: i64 = 60;

/// Where a node sends from: its id and, inside a list item, the list and the item's key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Slot {
    pub id: String,
    pub item: Option<(String, String)>,
}

impl Slot {
    fn new(id: &str, item: Option<(&str, &str)>) -> Self {
        Slot {
            id: id.to_owned(),
            item: item.map(|(list, key)| (list.to_owned(), key.to_owned())),
        }
    }

    fn item_ref(&self) -> Option<ItemRef> {
        self.item.as_ref().map(|(list, key)| ItemRef {
            list: list.clone(),
            key: key.clone(),
        })
    }
}

/// What the user did in a layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutMsg {
    /// A button, chip, tile or badge.
    Click(Slot),
    /// The ✕ of a chip.
    Remove(Slot),
    /// Open or close a collapsible section.
    Section(Slot),
    /// A click on a list item's own area: list, key.
    Item(String, String),
    /// Typing in an input.
    Input(Slot, String),
    /// The pause after the typing `u64` in an input is over.
    InputDue(Slot, u64),
    /// An option of a select or segment.
    Pick(Slot, String),
    /// An option of a multi (cycles its state).
    Cycle(Slot, String),
    /// A list was scrolled: its offset and height in pixels.
    Scrolled(String, u32, u32),
    /// A second passed (`since` ages count up).
    Tick,
}

/// What an [`update`] asks the sidebar to do.
#[derive(Debug, Default, PartialEq)]
pub struct Effect {
    /// Events for the plugin, in order.
    pub events: Vec<LayoutEvent>,
    /// A message to come back after a pause (milliseconds): the debounce of an input.
    pub due: Option<(LayoutMsg, u32)>,
}

/// What the user typed into an input, and the value the plugin sent last.
#[derive(Debug)]
struct Typed {
    text: String,
    plugin: String,
}

/// What the user picked in a select, multi or segment, and the value the plugin sent last.
#[derive(Debug)]
struct Picked {
    mine: Value,
    plugin: Value,
}

/// A list's open items and scroll position.
#[derive(Debug, Default)]
pub struct ListState {
    /// The user's choice per key (the item's `open` counts until there is one).
    pub open: HashMap<String, bool>,
    pub offset: f32,
    /// 0: not reported yet.
    pub height: f32,
    /// The estimated heights of open items: estimating walks an item's whole `expand`, and the
    /// view asks for every item's height on every frame (dropped with a new tree or width).
    extents: std::cell::RefCell<Extents>,
}

/// Heights of open items by key, for one room and scale.
#[derive(Debug, Default)]
struct Extents {
    /// The room and the UI scale they were estimated for.
    room: f32,
    scale: f32,
    by_key: HashMap<String, f32>,
}

impl ListState {
    /// The height of open item `key` in `room` pixels: estimated once (`estimate`), then kept
    /// until the tree, the room or the UI scale changes.
    fn open_extent(&self, key: &str, room: f32, estimate: impl FnOnce() -> f32) -> f32 {
        let mut extents = self.extents.borrow_mut();
        let scale = dim::scaled(1.0);
        if extents.room != room || extents.scale != scale {
            extents.room = room;
            extents.scale = scale;
            extents.by_key.clear();
        }
        if let Some(&height) = extents.by_key.get(key) {
            return height;
        }
        let height = estimate();
        extents.by_key.insert(key.to_owned(), height);
        height
    }

    fn view_height(&self) -> f32 {
        if self.height > 0.0 {
            self.height
        } else {
            dim::scaled(FIRST_HEIGHT)
        }
    }
}

/// What the user did in the layout shown, kept across new trees and updates by id and key.
#[derive(Debug, Default)]
pub struct LayoutState {
    /// Collapsible sections the user opened or closed.
    sections: HashMap<Slot, bool>,
    lists: HashMap<String, ListState>,
    inputs: HashMap<Slot, Typed>,
    picks: HashMap<Slot, Picked>,
    /// The number of the last edit, and the edit that waits per input.
    edit: u64,
    typing: HashMap<Slot, u64>,
    /// The newest `at` of the tree's `since` nodes (for the tick rate).
    pub newest_since: Option<i64>,
    /// What the widget ids of this view start with: one tree can show in several places at
    /// once (the sidebar, panes), and each place has its own inputs and lists.
    pub scope: String,
}

impl LayoutState {
    /// The state of a view whose widget ids start with `scope`.
    pub fn scoped(scope: &str) -> Self {
        Self {
            scope: scope.to_owned(),
            ..Self::default()
        }
    }

    /// Takes over what the user did in the ids and keys that `layout` still has; the rest is
    /// dropped. Returns the lists whose scroll position is to be restored (id, offset).
    pub fn refresh(&mut self, layout: &Layout) -> Vec<(String, f32)> {
        let mut sections = HashMap::new();
        let mut inputs = HashMap::new();
        let mut picks = HashMap::new();
        let mut lists = HashMap::new();
        let mut newest: Option<i64> = None;
        walk(&layout.root, None, &mut |node, item| {
            if let Kind::Since { at, .. } = &node.kind {
                newest = Some(newest.map_or(*at, |newest| newest.max(*at)));
            }
            let Some(id) = node.id.as_deref() else {
                return;
            };
            let slot = || Slot::new(id, item);
            match &node.kind {
                Kind::Section {
                    collapsible: true, ..
                } => {
                    let slot = slot();
                    if let Some(open) = self.sections.remove(&slot) {
                        sections.insert(slot, open);
                    }
                }
                Kind::Input { value, .. } => {
                    let slot = slot();
                    let typed = match self.inputs.remove(&slot) {
                        Some(typed) if typed.plugin == *value => typed,
                        _ => Typed {
                            text: value.clone(),
                            plugin: value.clone(),
                        },
                    };
                    inputs.insert(slot, typed);
                }
                Kind::Select { .. } | Kind::Segment { .. } | Kind::Multi { .. } => {
                    let slot = slot();
                    let value = plugin_value(&node.kind);
                    let picked = match self.picks.remove(&slot) {
                        Some(picked) if picked.plugin == value => picked,
                        _ => Picked {
                            mine: value.clone(),
                            plugin: value,
                        },
                    };
                    picks.insert(slot, picked);
                }
                Kind::List(list) => {
                    let mut state = self.lists.remove(id).unwrap_or_default();
                    state.open.retain(|key, _| list.index.contains_key(key));
                    // A new tree: its items may have changed under the same keys.
                    state.extents.get_mut().by_key.clear();
                    lists.insert(id.to_owned(), state);
                }
                _ => {}
            }
        });
        self.typing.retain(|slot, _| inputs.contains_key(slot));
        self.sections = sections;
        self.inputs = inputs;
        self.picks = picks;
        self.lists = lists;
        self.newest_since = newest;
        self.lists
            .iter()
            .filter(|(_, state)| state.offset > 0.0)
            .map(|(id, state)| (id.clone(), state.offset))
            .collect()
    }

    /// Applies `patches` to `layout` (all or nothing) and keeps the state; an upserted item
    /// that sets `open` is opened or closed as it says. Returns the lists whose scroll position
    /// is to be restored. (The app applies updates to the view's one tree, see
    /// `plugin_view_app`; each instance then refreshes its state.)
    #[cfg(test)]
    pub fn apply(
        &mut self,
        layout: &mut Layout,
        patches: Vec<Patch>,
    ) -> Result<Vec<(String, f32)>, String> {
        let reopened = upserted_open(&patches);
        layout::apply(layout, patches)?;
        self.forget(reopened);
        Ok(self.refresh(layout))
    }

    /// Forgets the user's choice for the items `patches` upsert with an `open` of their own.
    #[cfg(test)]
    pub fn forget_upserted(&mut self, patches: &[Patch]) {
        self.forget(upserted_open(patches));
    }

    /// Forgets the user's choice for `items` (list id, key): an update set their `open`.
    pub fn forget(&mut self, items: Vec<(String, String)>) {
        for (list, key) in items {
            if let Some(state) = self.lists.get_mut(&list) {
                state.open.remove(&key);
            }
        }
    }

    /// Whether the section at `slot` is open (`first`: the tree's `open`).
    pub fn section_open(&self, slot: &Slot, first: bool) -> bool {
        self.sections.get(slot).copied().unwrap_or(first)
    }

    /// Whether `item` of list `list` is open (only an item with `expand` opens).
    pub fn item_open(&self, list: &str, item: &Item) -> bool {
        item.expand.is_some()
            && self
                .lists
                .get(list)
                .and_then(|state| state.open.get(&item.key))
                .copied()
                .unwrap_or(item.open.unwrap_or(false))
    }

    /// What input `slot` shows (`first`: the tree's value).
    fn typed<'s>(&'s self, slot: &Slot, first: &'s str) -> &'s str {
        self.inputs
            .get(slot)
            .map_or(first, |typed| typed.text.as_str())
    }

    /// The value select, multi or segment `slot` shows.
    fn picked(&self, slot: &Slot, kind: &Kind) -> Value {
        self.picks
            .get(slot)
            .map_or_else(|| plugin_value(kind), |picked| picked.mine.clone())
    }

    fn list(&self, id: &str) -> Option<&ListState> {
        self.lists.get(id)
    }
}

/// The items that `patches` upsert with an `open` of their own (list id, key).
pub fn upserted_open(patches: &[Patch]) -> Vec<(String, String)> {
    patches
        .iter()
        .flat_map(|patch| match patch {
            Patch::List { id, upsert, .. } => upsert
                .iter()
                .filter(|item| item.open.is_some())
                .map(|item| (id.clone(), item.key.clone()))
                .collect(),
            Patch::Replace(_) => Vec::new(),
        })
        .collect()
}

/// The value of a select, multi or segment as the plugin sent it (and as `change` carries it).
fn plugin_value(kind: &Kind) -> Value {
    match kind {
        Kind::Select { value, .. } | Kind::Segment { value, .. } => {
            value.clone().map_or(Value::Null, Value::String)
        }
        Kind::Multi {
            value: MultiValue::Set(set),
            ..
        } => Value::Array(set.iter().cloned().map(Value::String).collect()),
        Kind::Multi {
            value: MultiValue::Tri(map),
            ..
        } => Value::Object(
            map.iter()
                .map(|(key, on)| (key.clone(), Value::from(if *on { "on" } else { "off" })))
                .collect(),
        ),
        _ => Value::Null,
    }
}

/// The state of option `option` of a multi with value `value`: on, off (tri-state) or neither.
fn multi_state(value: &Value, option: &str) -> Option<bool> {
    match value {
        Value::Array(set) => set.iter().any(|v| v == option).then_some(true),
        Value::Object(map) => map.get(option).map(|v| v == "on"),
        _ => None,
    }
}

/// The value of a multi after a click on `option`: off→on→off, or (tri-state)
/// neutral→on→off→neutral. A list keeps the order of the options.
pub fn cycle(value: &Value, options: &[Choice], option: &str, tristate: bool) -> Value {
    if tristate {
        let mut map = match value {
            Value::Object(map) => map.clone(),
            _ => Map::new(),
        };
        match map.get(option).and_then(Value::as_str) {
            None => {
                map.insert(option.to_owned(), Value::from("on"));
            }
            Some("on") => {
                map.insert(option.to_owned(), Value::from("off"));
            }
            Some(_) => {
                map.remove(option);
            }
        }
        return Value::Object(map);
    }
    let mut on: HashSet<&str> = match value {
        Value::Array(set) => set.iter().filter_map(Value::as_str).collect(),
        _ => HashSet::new(),
    };
    if !on.remove(option) {
        on.insert(option);
    }
    Value::Array(
        options
            .iter()
            .filter(|choice| on.contains(choice.value.as_str()))
            .map(|choice| Value::String(choice.value.clone()))
            .collect(),
    )
}

/// Visits every node of the tree, list items included (with their list and key).
pub fn walk<'n>(
    node: &'n Node,
    item: Option<(&'n str, &'n str)>,
    visit: &mut dyn FnMut(&'n Node, Option<(&'n str, &'n str)>),
) {
    visit(node, item);
    if let Kind::List(list) = &node.kind {
        let id = node.id.as_deref().unwrap_or_default();
        for entry in &list.items {
            let at = Some((id, entry.key.as_str()));
            walk(&entry.node, at, visit);
            if let Some(expand) = &entry.expand {
                walk(expand, at, visit);
            }
        }
        return;
    }
    for child in children(&node.kind) {
        walk(child, item, visit);
    }
}

/// The child nodes of a container (not the items of a list).
fn children(kind: &Kind) -> &[Node] {
    match kind {
        Kind::Row { stack, .. } | Kind::Column(stack) => &stack.children,
        Kind::Grid { children, .. } | Kind::Section { children, .. } => children,
        Kind::Scroll(child) => std::slice::from_ref(child),
        _ => &[],
    }
}

/// The node with id `id` outside list items.
fn find_outside<'n>(node: &'n Node, id: &str) -> Option<&'n Node> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    children(&node.kind)
        .iter()
        .find_map(|child| find_outside(child, id))
}

/// The list with id `id`.
pub fn find_list<'n>(layout: &'n Layout, id: &str) -> Option<&'n List> {
    match &find_outside(&layout.root, id)?.kind {
        Kind::List(list) => Some(list),
        _ => None,
    }
}

/// The node `slot` names in `layout`.
pub fn find<'n>(layout: &'n Layout, slot: &Slot) -> Option<&'n Node> {
    let Some((list, key)) = &slot.item else {
        return find_outside(&layout.root, &slot.id);
    };
    let list = find_list(layout, list)?;
    let item = list.items.get(*list.index.get(key)?)?;
    find_outside(&item.node, &slot.id).or_else(|| find_outside(item.expand.as_ref()?, &slot.id))
}

/// Every table and form of the tree (they are not allowed in list items).
pub fn tables_and_forms(layout: &Layout) -> (Vec<&ui::Table>, Vec<&form::Form>) {
    fn inner<'n>(node: &'n Node, tables: &mut Vec<&'n ui::Table>, forms: &mut Vec<&'n form::Form>) {
        match &node.kind {
            Kind::Table(table) => tables.push(table),
            Kind::Form(form) => forms.push(form),
            kind => children(kind)
                .iter()
                .for_each(|child| inner(child, tables, forms)),
        }
    }
    let (mut tables, mut forms) = (Vec::new(), Vec::new());
    inner(&layout.root, &mut tables, &mut forms);
    (tables, forms)
}

/// The text fields outside list items of the view with ids `scope`, in tree order (Tab steps
/// through them).
pub fn input_ids(scope: &str, layout: &Layout) -> Vec<iced::widget::Id> {
    fn inner(scope: &str, node: &Node, ids: &mut Vec<iced::widget::Id>) {
        if let (Kind::Input { .. }, Some(id)) = (&node.kind, node.id.as_deref()) {
            ids.push(input_id(scope, &Slot::new(id, None)));
        }
        children(&node.kind)
            .iter()
            .for_each(|child| inner(scope, child, ids));
    }
    let mut ids = Vec::new();
    inner(scope, &layout.root, &mut ids);
    ids
}

/// The widget id of input `slot` in the view with ids `scope`.
pub fn input_id(scope: &str, slot: &Slot) -> iced::widget::Id {
    match &slot.item {
        None => iced::widget::Id::from(format!("{scope}plugin-layout-input-{}", slot.id)),
        Some((list, key)) => iced::widget::Id::from(format!(
            "{scope}plugin-layout-input-{}-{}-{key}",
            slot.id, list
        )),
    }
}

/// The widget id of the scrollable of list `id` in the view with ids `scope`.
pub fn list_scroll_id(scope: &str, id: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("{scope}plugin-layout-list-{id}"))
}

/// Does what `message` says in `state`; `layout` is the tree shown. A message of a node that is
/// gone (a late click from an older tree) does nothing.
pub fn update(state: &mut LayoutState, layout: &Layout, message: LayoutMsg) -> Effect {
    let mut effect = Effect::default();
    match message {
        LayoutMsg::Click(slot) => {
            let clickable = find(layout, &slot).is_some_and(|node| match &node.kind {
                Kind::Button { look, .. } => !look.disabled,
                Kind::Chip { .. } | Kind::Tile { .. } | Kind::Badge { .. } => true,
                _ => false,
            });
            if clickable {
                effect.events.push(LayoutEvent::Click {
                    item: slot.item_ref(),
                    id: slot.id,
                });
            }
        }
        LayoutMsg::Remove(slot) => {
            let removable = find(layout, &slot).is_some_and(|node| {
                matches!(
                    node.kind,
                    Kind::Chip {
                        removable: true,
                        ..
                    }
                )
            });
            if removable {
                effect.events.push(LayoutEvent::Remove {
                    item: slot.item_ref(),
                    id: slot.id,
                });
            }
        }
        LayoutMsg::Section(slot) => {
            let Some(Kind::Section {
                collapsible: true,
                open,
                toggle_events,
                ..
            }) = find(layout, &slot).map(|node| &node.kind)
            else {
                return effect;
            };
            let now = !state.section_open(&slot, *open);
            state.sections.insert(slot.clone(), now);
            if *toggle_events {
                effect.events.push(LayoutEvent::Toggle {
                    item: slot.item_ref(),
                    id: slot.id,
                    open: now,
                });
            }
        }
        LayoutMsg::Item(list_id, key) => {
            let Some(list) = find_list(layout, &list_id) else {
                return effect;
            };
            let Some(item) = list.index.get(&key).and_then(|at| list.items.get(*at)) else {
                return effect;
            };
            let item_ref = Some(ItemRef {
                list: list_id.clone(),
                key: key.clone(),
            });
            if item.expand.is_none() {
                effect.events.push(LayoutEvent::Click {
                    id: list_id,
                    item: item_ref,
                });
                return effect;
            }
            let now = !state.item_open(&list_id, item);
            state
                .lists
                .entry(list_id.clone())
                .or_default()
                .open
                .insert(key, now);
            if list.toggle_events {
                effect.events.push(LayoutEvent::Toggle {
                    id: list_id,
                    item: item_ref,
                    open: now,
                });
            }
        }
        LayoutMsg::Input(slot, typed) => {
            let Some(Kind::Input {
                value, debounce_ms, ..
            }) = find(layout, &slot).map(|node| &node.kind)
            else {
                return effect;
            };
            let typed: String = typed.chars().take(ui::MAX_TEXT).collect();
            let entry = state.inputs.entry(slot.clone()).or_insert_with(|| Typed {
                text: value.clone(),
                plugin: value.clone(),
            });
            if entry.text == typed {
                return effect;
            }
            entry.text = typed.clone();
            if *debounce_ms == 0 {
                state.typing.remove(&slot);
                effect.events.push(LayoutEvent::Change {
                    item: slot.item_ref(),
                    id: slot.id,
                    value: Value::String(typed),
                });
                return effect;
            }
            state.edit += 1;
            state.typing.insert(slot.clone(), state.edit);
            effect.due = Some((LayoutMsg::InputDue(slot, state.edit), *debounce_ms));
        }
        LayoutMsg::InputDue(slot, edit) => {
            if state.typing.get(&slot) != Some(&edit) {
                return effect;
            }
            state.typing.remove(&slot);
            let known =
                find(layout, &slot).is_some_and(|node| matches!(node.kind, Kind::Input { .. }));
            if let (true, Some(typed)) = (known, state.inputs.get(&slot)) {
                effect.events.push(LayoutEvent::Change {
                    item: slot.item_ref(),
                    id: slot.id.clone(),
                    value: Value::String(typed.text.clone()),
                });
            }
        }
        LayoutMsg::Pick(slot, chosen) => {
            let Some(node) = find(layout, &slot) else {
                return effect;
            };
            let (Kind::Select { options, .. } | Kind::Segment { options, .. }) = &node.kind else {
                return effect;
            };
            if !options.iter().any(|choice| choice.value == chosen) {
                return effect;
            }
            let value = Value::String(chosen);
            if state.picked(&slot, &node.kind) == value {
                return effect;
            }
            set_pick(state, &slot, &node.kind, value.clone());
            effect.events.push(LayoutEvent::Change {
                item: slot.item_ref(),
                id: slot.id,
                value,
            });
        }
        LayoutMsg::Cycle(slot, option) => {
            let Some(node) = find(layout, &slot) else {
                return effect;
            };
            let Kind::Multi { options, value } = &node.kind else {
                return effect;
            };
            if !options.iter().any(|choice| choice.value == option) {
                return effect;
            }
            let tristate = matches!(value, MultiValue::Tri(_));
            let now = cycle(&state.picked(&slot, &node.kind), options, &option, tristate);
            set_pick(state, &slot, &node.kind, now.clone());
            effect.events.push(LayoutEvent::Change {
                item: slot.item_ref(),
                id: slot.id,
                value: now,
            });
        }
        LayoutMsg::Scrolled(list, offset, height) => {
            if find_list(layout, &list).is_some() {
                let state = state.lists.entry(list).or_default();
                state.offset = offset as f32;
                state.height = height as f32;
            }
        }
        LayoutMsg::Tick => {}
    }
    effect
}

fn set_pick(state: &mut LayoutState, slot: &Slot, kind: &Kind, value: Value) {
    state
        .picks
        .entry(slot.clone())
        .or_insert_with(|| Picked {
            mine: Value::Null,
            plugin: plugin_value(kind),
        })
        .mine = value;
}

/// The age of something `seconds` old, short: "12 s", "3 min", "1 h", "2 d" ("2 T").
pub fn age(seconds: i64, lang: Lang) -> String {
    let seconds = seconds.max(0);
    if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3_600 {
        format!("{} min", seconds / 60)
    } else if seconds < 86_400 {
        format!("{} h", seconds / 3_600)
    } else {
        let days = seconds / 86_400;
        match lang {
            Lang::En => format!("{days} d"),
            Lang::De => format!("{days} T"),
        }
    }
}

/// How often the ages of a tree whose newest `since` is `newest` count up: once a second while
/// it is under a minute old, else every 30 seconds; `None`: no `since` at all.
pub fn tick_every(newest: Option<i64>, now: i64) -> Option<Duration> {
    let newest = newest?;
    Some(if now.saturating_sub(newest) < FAST_AGE {
        Duration::from_secs(1)
    } else {
        Duration::from_secs(30)
    })
}

/// Unix seconds now.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

// ---- Virtualisation ----

/// The items to build (`first..last`) of a list whose item `i` is `extent(i)` high (plus
/// `spacing` below every item but the last), and the room above and below them: those within
/// `offset..offset + height` and `overscan` more on each side.
pub fn window(
    count: usize,
    extent: &dyn Fn(usize) -> f32,
    spacing: f32,
    offset: f32,
    height: f32,
    overscan: usize,
) -> (usize, usize, f32, f32) {
    let step = |index: usize| extent(index) + if index + 1 < count { spacing } else { 0.0 };
    let (mut y, mut first, mut last) = (0.0_f32, None, count);
    for index in 0..count {
        let next = y + step(index);
        if first.is_none() && next > offset {
            first = Some(index);
        }
        if first.is_some() && y >= offset + height {
            last = index;
            break;
        }
        y = next;
    }
    let first = first.unwrap_or(count).saturating_sub(overscan);
    let last = (last.max(first) + overscan).min(count);
    // The room above the first item built and below the last one.
    let (mut above, mut built, mut below) = (0.0_f32, 0.0_f32, 0.0_f32);
    for index in 0..count {
        let part = if index < first {
            &mut above
        } else if index < last {
            &mut built
        } else {
            &mut below
        };
        *part += step(index);
    }
    (first, last, above, below)
}

/// The indices of the open items of list `id` (in order): an item with `expand` that the user
/// opened, or that opens at first and the user left as it is.
fn open_items(state: &LayoutState, id: &str, list: &List) -> Vec<usize> {
    let chosen = state.list(id).map(|state| &state.open);
    list.items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.expand.is_some())
        .filter(|(_, item)| {
            chosen
                .and_then(|chosen| chosen.get(&item.key))
                .copied()
                .unwrap_or(item.open.unwrap_or(false))
        })
        .map(|(index, _)| index)
        .collect()
}

/// The estimated height of `node` laid out `width` wide (pixels, scaled), for open list items.
pub fn estimate(node: &Node, width: f32) -> f32 {
    let line = |size: f32| (size * 1.3).ceil();
    let width = width.max(dim::scaled(40.0));
    let height = match &node.kind {
        _ if matches!(node.size.height, layout::Length::Fixed(_)) => match node.size.height {
            layout::Length::Fixed(px) => dim::scaled(px),
            _ => 0.0,
        },
        Kind::Row { stack, wrap } => {
            let inner = width - 2.0 * dim::scaled(stack.padding.horizontal);
            let count = stack.children.len().max(1) as f32;
            let tallest = stack
                .children
                .iter()
                .map(|child| estimate(child, inner / count))
                .fold(0.0, f32::max);
            let lines = if *wrap {
                let natural = |children: &[Node]| -> f32 {
                    children
                        .iter()
                        .map(|child| natural_width(child) + dim::scaled(stack.spacing))
                        .sum()
                };
                // As in the view: with a fill spacer, what comes before it wraps in the room
                // the part after it leaves.
                let (start, room) = match stack.children.iter().position(fill_spacer) {
                    Some(at) => (
                        &stack.children[..at],
                        inner - natural(&stack.children[at + 1..]),
                    ),
                    None => (&stack.children[..], inner),
                };
                (natural(start) / room.max(1.0)).ceil().max(1.0)
            } else {
                1.0
            };
            tallest * lines
                + (lines - 1.0) * dim::scaled(stack.spacing)
                + 2.0 * dim::scaled(stack.padding.vertical)
        }
        Kind::Column(stack) => {
            let inner = width - 2.0 * dim::scaled(stack.padding.horizontal);
            column_height(&stack.children, inner, stack.spacing)
                + 2.0 * dim::scaled(stack.padding.vertical)
        }
        Kind::Grid {
            children,
            columns,
            min_column_width,
            spacing,
            ..
        } => {
            let columns = grid_columns(*columns, *min_column_width, width, *spacing);
            let cell = (width - dim::scaled(*spacing) * (columns - 1) as f32) / columns as f32;
            let rows: Vec<f32> = children
                .chunks(columns)
                .map(|chunk| {
                    chunk
                        .iter()
                        .map(|child| estimate(child, cell))
                        .fold(0.0, f32::max)
                })
                .collect();
            rows.iter().sum::<f32>() + dim::scaled(*spacing) * rows.len().saturating_sub(1) as f32
        }
        Kind::Scroll(child) => estimate(child, width).min(dim::scaled(NESTED_HEIGHT)),
        Kind::Section {
            title,
            children,
            open,
            ..
        } => {
            let head = if title.is_some() {
                line(dim::font_small()) + dim::space_xs()
            } else {
                0.0
            };
            head + if *open {
                column_height(children, width, 8.0)
            } else {
                0.0
            }
        }
        Kind::Spacer => 0.0,
        Kind::Separator => dim::border_width(),
        Kind::Text(content) => {
            let size = content
                .spans
                .iter()
                .map(|span| font_size(&span.style))
                .fold(dim::font_small(), f32::max);
            let lines = match content.wrap {
                Wrap::Word => {
                    let wide: f32 = content
                        .spans
                        .iter()
                        .map(|span| crate::titlebar::text_width(&span.text, font_size(&span.style)))
                        .sum();
                    let lines = (wide / width).ceil().max(1.0);
                    content
                        .max_lines
                        .map_or(lines, |most| lines.min(f32::from(most)))
                }
                Wrap::None | Wrap::Ellipsis => 1.0,
            };
            lines * line(size)
        }
        Kind::Badge { .. } | Kind::Chip { .. } => line(dim::font_small()) + 2.0 * dim::space_xs(),
        Kind::Tile { .. } => {
            line(dim::font_small()) + line(dim::font_heading()) + 2.0 * dim::space_s()
        }
        Kind::Icon { size, .. } => icon_size(*size),
        Kind::Button { .. } | Kind::Segment { .. } | Kind::Select { .. } | Kind::Input { .. } => {
            dim::scaled(CONTROL_HEIGHT + 4.0)
        }
        Kind::Since { style, .. } => line(font_size(style)),
        Kind::Multi { options, .. } => {
            let natural: f32 = options
                .iter()
                .map(|choice| {
                    crate::titlebar::text_width(&choice.label, dim::font_small())
                        + 2.0 * dim::space_m()
                        + dim::space_xs()
                })
                .sum();
            let lines = (natural / width).ceil().max(1.0);
            lines * dim::scaled(CONTROL_HEIGHT) + (lines - 1.0) * dim::space_xs()
        }
        Kind::List(list) => list.item_height * 3.0,
        Kind::Table(_) | Kind::Form(_) => dim::scaled(NESTED_HEIGHT),
    };
    let height = node
        .size
        .max_height
        .map_or(height, |most| height.min(dim::scaled(most)));
    node.size
        .min_height
        .map_or(height, |least| height.max(dim::scaled(least)))
}

fn column_height(children: &[Node], width: f32, spacing: f32) -> f32 {
    children
        .iter()
        .map(|child| estimate(child, width))
        .sum::<f32>()
        + dim::scaled(spacing) * children.len().saturating_sub(1) as f32
}

/// About how wide `node` is by its content (pixels), for the lines of a wrapping row.
fn natural_width(node: &Node) -> f32 {
    if let layout::Length::Fixed(px) = node.size.width {
        return dim::scaled(px);
    }
    let pad = 2.0 * dim::scaled(10.0);
    match &node.kind {
        Kind::Badge { text: label, .. } | Kind::Chip { label, .. } => {
            crate::titlebar::text_width(label, dim::font_small()) + pad
        }
        Kind::Button { label, icon, .. } => {
            label.as_deref().map_or(0.0, |label| {
                crate::titlebar::text_width(label, dim::font_ui())
            }) + icon.map_or(0.0, |_| dim::scaled(18.0))
                + 2.0 * dim::space_l()
        }
        Kind::Text(content) => content
            .spans
            .iter()
            .map(|span| crate::titlebar::text_width(&span.text, font_size(&span.style)))
            .sum(),
        Kind::Icon { size, .. } => icon_size(*size),
        Kind::Since { .. } => dim::scaled(48.0),
        Kind::Spacer => 0.0,
        _ => dim::scaled(120.0),
    }
}

/// The columns of a grid `width` wide: `columns`, fewer when they would be narrower than
/// `min_column_width` (at least one).
pub fn grid_columns(
    columns: u16,
    min_column_width: Option<f32>,
    width: f32,
    spacing: f32,
) -> usize {
    let columns = usize::from(columns.max(1));
    let Some(least) = min_column_width else {
        return columns;
    };
    let (least, spacing) = (dim::scaled(least), dim::scaled(spacing));
    let fit = ((width + spacing) / (least + spacing)).floor().max(1.0) as usize;
    fit.clamp(1, columns)
}

// ---- The view ----

/// Draws the tables and forms of a layout (their state lives with whoever shows the layout).
pub trait Host<'a, M> {
    /// Table `table`; `fill`: it takes the height left (not inside a scroll).
    fn table(&'a self, table: &'a ui::Table, fill: bool, width: f32) -> Element<'a, M>;
    fn form(&'a self, form: &'a form::Form) -> Element<'a, M>;
}

/// A host without tables and forms (tests).
#[cfg(test)]
pub struct NoHost;

#[cfg(test)]
impl<'a, M: 'a> Host<'a, M> for NoHost {
    fn table(&'a self, _: &'a ui::Table, _: bool, _: f32) -> Element<'a, M> {
        Space::new().into()
    }

    fn form(&'a self, _: &'a form::Form) -> Element<'a, M> {
        Space::new().into()
    }
}

/// What every node's view needs to know.
struct Cx<'a, M, H> {
    state: &'a LayoutState,
    host: &'a H,
    wrap: fn(LayoutMsg) -> M,
    now: i64,
    lang: Lang,
    /// The list item being drawn (list id, key).
    item: Option<(&'a str, &'a str)>,
    /// Inside a vertical scroll: `fill` heights count as `content`.
    scroll: bool,
    /// Inside a row (a separator is a vertical line).
    in_row: bool,
    /// About how wide the room is (pixels).
    room: f32,
}

impl<M, H> Clone for Cx<'_, M, H> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M, H> Copy for Cx<'_, M, H> {}

impl<'a, M, H> Cx<'a, M, H> {
    fn slot(&self, id: &str) -> Slot {
        Slot::new(id, self.item)
    }

    fn send(&self, message: LayoutMsg) -> M {
        (self.wrap)(message)
    }
}

// Tests: the number of list items built since the last reset.
#[cfg(test)]
thread_local! {
    static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// Tests: the number of open items estimated since the last reset.
#[cfg(test)]
thread_local! {
    pub(crate) static ESTIMATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The view of `layout` about `width` pixels wide; `wrap` makes the caller's message.
pub fn view<'a, M: Clone + 'a, H: Host<'a, M>>(
    layout: &'a Layout,
    state: &'a LayoutState,
    width: f32,
    host: &'a H,
    wrap: fn(LayoutMsg) -> M,
) -> Element<'a, M> {
    let fills = fills(state, None, &layout.root);
    let cx = Cx {
        state,
        host,
        wrap,
        now: unix_now(),
        lang: crate::i18n::language(),
        item: None,
        scroll: !fills,
        in_row: false,
        room: width,
    };
    let content = node_view(cx, &layout.root);
    if fills {
        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true)
            .into()
    } else {
        scrollable(container(content).width(Length::Fill))
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

/// Whether `node` takes the height left (a list, a scroll or a table outside any scroll): then
/// the tree is not scrolled as a whole. A collapsible section counts only while it is open
/// (`state`; `item`: the list item it is in).
fn fills(state: &LayoutState, item: Option<(&str, &str)>, node: &Node) -> bool {
    let fill_height = matches!(
        node.size.height,
        layout::Length::Auto | layout::Length::Fill(_)
    );
    let any = |children: &[Node]| children.iter().any(|child| fills(state, item, child));
    match &node.kind {
        Kind::List(_) | Kind::Scroll(_) => fill_height,
        Kind::Table(_) => true,
        Kind::Row { stack, .. } | Kind::Column(stack) => any(&stack.children),
        Kind::Section {
            children,
            collapsible,
            open,
            ..
        } => {
            let shown = match node.id.as_deref().filter(|_| *collapsible) {
                Some(id) => state.section_open(&Slot::new(id, item), *open),
                None => true,
            };
            shown && any(children)
        }
        _ => false,
    }
}

/// Whether `node` is a spacer that pushes (a `fill` or `{"fill": n}` width).
fn fill_spacer(node: &Node) -> bool {
    matches!(node.kind, Kind::Spacer) && matches!(node.size.width, layout::Length::Fill(_))
}

/// Whether nodes of `kind` fill the width by default.
fn wide_by_default(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Row { .. }
            | Kind::Column(_)
            | Kind::Grid { .. }
            | Kind::Section { .. }
            | Kind::List(_)
            | Kind::Separator
            | Kind::Input { .. }
            | Kind::Select { .. }
            | Kind::Segment { .. }
            | Kind::Multi { .. }
            | Kind::Scroll(_)
            | Kind::Table(_)
            | Kind::Form(_)
    )
}

fn length(value: layout::Length, fill: bool) -> Length {
    match value {
        layout::Length::Auto if fill => Length::Fill,
        layout::Length::Auto | layout::Length::Content => Length::Shrink,
        layout::Length::Fill(1) => Length::Fill,
        layout::Length::Fill(share) => Length::FillPortion(share.max(1)),
        layout::Length::Fixed(px) => Length::Fixed(dim::scaled(px)),
    }
}

/// The width and height of `node` as iced lengths.
fn lengths<M, H>(cx: &Cx<'_, M, H>, node: &Node) -> (Length, Length) {
    let width = length(node.size.width, wide_by_default(&node.kind));
    // A container of a list (scroll, table) that takes the height left takes it as well.
    let tall = match node.kind {
        Kind::List(_) | Kind::Scroll(_) => true,
        Kind::Row { .. } | Kind::Column(_) | Kind::Section { .. } => {
            !cx.scroll && fills(cx.state, cx.item, node)
        }
        _ => false,
    };
    let height = match length(node.size.height, tall) {
        Length::Fill | Length::FillPortion(_) if cx.scroll => Length::Shrink,
        height => height,
    };
    (width, height)
}

fn node_view<'a, M: Clone + 'a, H: Host<'a, M>>(
    cx: Cx<'a, M, H>,
    node: &'a Node,
) -> Element<'a, M> {
    let (width, height) = lengths(&cx, node);
    let inner = Cx {
        in_row: false,
        ..cx
    };
    let content: Element<'a, M> = match &node.kind {
        Kind::Row { stack, wrap } => {
            let row_cx = Cx {
                in_row: true,
                room: cx.room / stack.children.len().max(1) as f32,
                ..cx
            };
            let spacing = dim::scaled(stack.spacing);
            let align = alignment(stack.align);
            let line_of = |children: &'a [Node]| {
                row(children.iter().map(|child| node_view(row_cx, child)))
                    .spacing(spacing)
                    .align_y(align)
            };
            let line: Element<'a, M> = match stack.children.iter().position(fill_spacer) {
                // A fill spacer in a wrapping row: what comes before it wraps in the room the
                // part after it leaves, the part after it stays at the end of the line (iced's
                // wrapping row would give the spacer a whole line of its own).
                Some(at) if *wrap => {
                    let (start, end) = (&stack.children[..at], &stack.children[at + 1..]);
                    let start = line_of(start)
                        .width(Length::Fill)
                        .wrap()
                        .vertical_spacing(spacing);
                    row![start, line_of(end)]
                        .spacing(spacing)
                        .align_y(align)
                        .width(width)
                        .height(height)
                        .into()
                }
                _ if *wrap => line_of(&stack.children)
                    .width(width)
                    .height(height)
                    .wrap()
                    .vertical_spacing(spacing)
                    .into(),
                _ => line_of(&stack.children).width(width).height(height).into(),
            };
            framed(line, stack, width, height)
        }
        Kind::Column(stack) => {
            let room = cx.room - 2.0 * dim::scaled(stack.padding.horizontal);
            let col_cx = Cx { room, ..inner };
            let body = column(stack.children.iter().map(|child| node_view(col_cx, child)))
                .spacing(dim::scaled(stack.spacing))
                .align_x(alignment(stack.align))
                .width(width)
                .height(height);
            framed(body.into(), stack, width, height)
        }
        Kind::Grid {
            children,
            columns,
            min_column_width,
            spacing,
            frame,
        } => {
            let (columns, min, spacing) = (*columns, *min_column_width, *spacing);
            let cells = move |room: f32| -> Element<'a, M> {
                let count = grid_columns(columns, min, room, spacing);
                let cell_cx = Cx {
                    room: room / count as f32,
                    ..inner
                };
                grid(children.iter().map(|child| node_view(cell_cx, child)))
                    .columns(count)
                    .spacing(dim::scaled(spacing))
                    .height(Length::Shrink)
                    .into()
            };
            let body: Element<'a, M> = if min.is_some() {
                responsive(move |size| cells(size.width))
                    .width(Length::Fill)
                    .height(Length::Shrink)
                    .into()
            } else {
                cells(cx.room)
            };
            let stack = Stack {
                children: Vec::new(),
                spacing: 0.0,
                padding: layout::Padding::default(),
                align: Align::Start,
                frame: *frame,
            };
            framed(
                container(body).width(width).height(height).into(),
                &stack,
                width,
                height,
            )
        }
        Kind::Scroll(child) => {
            let body = node_view(
                Cx {
                    scroll: true,
                    ..inner
                },
                child,
            );
            let scroll = scrollable(container(body).width(Length::Fill))
                .direction(theme::scroll_vertical())
                .style(theme::scrollbar_style)
                .width(width);
            if cx.scroll {
                container(scroll.height(Length::Shrink))
                    .max_height(dim::scaled(NESTED_HEIGHT))
                    .into()
            } else {
                scroll.height(height).into()
            }
        }
        Kind::Section {
            title,
            children,
            collapsible,
            open,
            ..
        } => section_view(
            inner,
            node,
            title.as_deref(),
            children,
            *collapsible,
            *open,
            width,
            height,
        ),
        Kind::Spacer => Space::new().width(width).height(height).into(),
        Kind::Separator => separator(cx.in_row),
        Kind::Text(content) => text_view(content, width),
        Kind::Badge { text: label, color } => {
            clickable(&cx, badge_view(label, *color, width), node.id.as_deref())
        }
        Kind::Chip {
            label,
            color,
            active,
            dashed,
            removable,
        } => chip_view(
            &cx,
            node.id.as_deref(),
            label,
            *color,
            *active,
            *dashed,
            *removable,
            width,
        ),
        Kind::Tile {
            label,
            value,
            color,
            active,
            dim: dimmed,
        } => tile_view(
            &cx,
            node.id.as_deref(),
            label,
            value,
            *color,
            *active,
            *dimmed,
            width,
        ),
        Kind::Icon { name, color, size } => match layout_glyph(name) {
            Some(glyph) => icons::icon(glyph, color_text(*color), icon_size(*size)),
            None => Space::new().into(),
        },
        Kind::Button {
            label,
            icon,
            style,
            look,
        } => {
            let press = node
                .id
                .as_deref()
                .filter(|_| !look.disabled)
                .map(|id| cx.send(LayoutMsg::Click(cx.slot(id))));
            button_view(label.as_deref(), *icon, *style, *look, press, width)
        }
        Kind::Since { at, prefix, style } => since_view(&cx, *at, prefix.as_deref(), style),
        Kind::Input {
            value,
            placeholder,
            icon,
            ..
        } => input_view(
            &cx,
            node.id.as_deref(),
            value,
            placeholder.as_deref(),
            *icon,
            width,
        ),
        Kind::Select {
            options,
            placeholder,
            ..
        } => select_view(&cx, node, options, placeholder.as_deref(), width),
        Kind::Segment { options, .. } => segment_view(&cx, node, options, width),
        Kind::Multi { options, .. } => multi_view(&cx, node, options, width),
        Kind::List(list) => list_view(inner, node, list, width, height),
        Kind::Table(table) => cx.host.table(table, !cx.scroll, cx.room),
        Kind::Form(form) => cx.host.form(form),
    };
    limits(content, node, width, height)
}

/// `content` within the min and max sizes of `node`.
fn limits<'a, M: 'a>(
    content: Element<'a, M>,
    node: &Node,
    width: Length,
    height: Length,
) -> Element<'a, M> {
    let size = node.size;
    let mut content = content;
    if size.max_width.is_some() || size.max_height.is_some() {
        let mut boxed = container(content).width(width).height(height);
        if let Some(most) = size.max_width {
            boxed = boxed.max_width(dim::scaled(most));
        }
        if let Some(most) = size.max_height {
            boxed = boxed.max_height(dim::scaled(most)).clip(true);
        }
        content = boxed.into();
    }
    // A spacer as wide (high) as the least, beside the content: the column (row) is at least
    // that wide (high) while the room allows it.
    if let Some(least) = size.min_width {
        content = column![
            content,
            Space::new()
                .width(Length::Fixed(dim::scaled(least)))
                .height(Length::Fixed(0.0))
        ]
        .width(width)
        .height(height)
        .into();
    }
    if let Some(least) = size.min_height {
        content = row![
            content,
            Space::new()
                .width(Length::Fixed(0.0))
                .height(Length::Fixed(dim::scaled(least)))
        ]
        .width(width)
        .height(height)
        .into();
    }
    content
}

fn alignment(align: Align) -> Alignment {
    match align {
        Align::Start => Alignment::Start,
        Align::Center => Alignment::Center,
        Align::End => Alignment::End,
    }
}

/// `content` with the padding and frame of `stack`.
fn framed<'a, M: 'a>(
    content: Element<'a, M>,
    stack: &Stack,
    width: Length,
    height: Length,
) -> Element<'a, M> {
    let padding = Padding::from([
        dim::scaled(stack.padding.vertical),
        dim::scaled(stack.padding.horizontal),
    ]);
    if stack.frame == Frame::None && padding == Padding::ZERO {
        return content;
    }
    let frame = stack.frame;
    container(content)
        .padding(padding)
        .width(width)
        .height(height)
        .style(move |_| frame_style(frame, false))
        .into()
}

fn frame_style(frame: Frame, highlighted: bool) -> container::Style {
    let t = theme::tokens();
    let radius = dim::radius_button();
    match frame {
        Frame::None => container::Style::default(),
        Frame::Card => container::Style {
            background: Some(iced::Background::Color(t.fill_faint)),
            border: iced::Border {
                radius: radius.into(),
                width: dim::border_width(),
                color: if highlighted {
                    t.verdigris_border
                } else {
                    t.line_subtle
                },
            },
            ..container::Style::default()
        },
        Frame::Inset => container::Style {
            background: Some(iced::Background::Color(t.inset)),
            border: iced::Border {
                radius: radius.into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        },
    }
}

fn separator<'a, M: 'a>(vertical: bool) -> Element<'a, M> {
    let line = container(Space::new()).style(|_| container::Style {
        background: Some(iced::Background::Color(theme::tokens().line_divider)),
        ..container::Style::default()
    });
    if vertical {
        line.width(Length::Fixed(dim::border_width()))
            .height(Length::Fixed(dim::scaled(16.0)))
            .into()
    } else {
        line.width(Length::Fill)
            .height(Length::Fixed(dim::border_width()))
            .into()
    }
}

#[allow(clippy::too_many_arguments, reason = "the parts of one section")]
fn section_view<'a, M: Clone + 'a, H: Host<'a, M>>(
    cx: Cx<'a, M, H>,
    node: &'a Node,
    title: Option<&'a str>,
    children: &'a [Node],
    collapsible: bool,
    first: bool,
    width: Length,
    height: Length,
) -> Element<'a, M> {
    let t = theme::tokens();
    let id = node.id.as_deref().filter(|_| collapsible);
    let open = id.is_none_or(|id| cx.state.section_open(&cx.slot(id), first));
    let mut parts: Vec<Element<'a, M>> = Vec::new();
    match (id, title) {
        (Some(id), title) => {
            let mut head = row![text(if open { "▾" } else { "▸" })
                .size(dim::font_small())
                .color(t.text_tertiary)]
            .spacing(dim::space_xs())
            .align_y(Alignment::Center);
            if let Some(title) = title {
                head = head.push(overlay::section_label(&present_view::shown(title)));
            }
            parts.push(
                button(head)
                    .padding([dim::space_xxs(), dim::space_xs()])
                    .on_press(cx.send(LayoutMsg::Section(cx.slot(id))))
                    .style(overlay::row_style(false, dim::radius_small()))
                    .into(),
            );
        }
        // Masked before the label is upper-cased: the masking may not know the capitals.
        (None, Some(title)) => parts.push(overlay::section_label(&present_view::shown(title))),
        (None, None) => {}
    }
    if open {
        parts.extend(children.iter().map(|child| node_view(cx, child)));
    }
    column(parts)
        .spacing(dim::space_m())
        .width(width)
        .height(height)
        .into()
}

/// A badge or tile with an id: a click is a `click` event.
fn clickable<'a, M: Clone + 'a, H>(
    cx: &Cx<'a, M, H>,
    content: Element<'a, M>,
    id: Option<&str>,
) -> Element<'a, M> {
    match id {
        Some(id) => button(content)
            .padding(0)
            .on_press(cx.send(LayoutMsg::Click(cx.slot(id))))
            .style(theme::button_style_with_radius(
                ButtonKind::Ghost,
                dim::radius_button(),
            ))
            .into(),
        None => content,
    }
}

fn font_size(style: &Style) -> f32 {
    if style.large {
        dim::font_heading()
    } else if style.small {
        dim::font_small()
    } else {
        dim::font_ui()
    }
}

fn font_of(style: &Style) -> iced::Font {
    if style.mono {
        fonts::TERMINAL_FONT
    } else if style.bold {
        fonts::UI_SEMIBOLD
    } else {
        fonts::UI_FONT
    }
}

fn color_of(style: &Style) -> iced::Color {
    if style.dim && style.color == Color::Default {
        theme::tokens().text_tertiary
    } else {
        let color = color_text(style.color);
        if style.dim {
            theme::with_alpha(color, 0.7)
        } else {
            color
        }
    }
}

/// About how wide `text` is in `style` (pixels).
fn span_width(content: &str, style: &Style) -> f32 {
    let wide = crate::titlebar::text_width(content, font_size(style));
    if style.bold || style.mono {
        wide * 1.08
    } else {
        wide
    }
}

/// The spans of a text as shown: masked as one text; if the masking changes it, the masked
/// text whole in the first span's style (so nothing leaks across a span border).
pub fn shown_spans(spans: &[layout::Span]) -> Vec<(String, Style)> {
    let joined: String = spans.iter().map(|span| span.text.as_str()).collect();
    let masked = present_view::shown(joined.as_str());
    if masked != joined {
        let style = spans.first().map(|span| span.style).unwrap_or_default();
        return vec![(masked.into_owned(), style)];
    }
    spans
        .iter()
        .map(|span| (span.text.clone(), span.style))
        .collect()
}

/// `spans` cut to `room` pixels in all, with "…" at the cut.
pub fn fit_spans(spans: &[(String, Style)], room: f32) -> Vec<(String, Style)> {
    let mut left = room.max(0.0);
    let mut fitted = Vec::new();
    for (content, style) in spans {
        let wide = span_width(content, style);
        if wide <= left {
            left -= wide;
            fitted.push((content.clone(), *style));
            continue;
        }
        let scale = if style.bold || style.mono { 1.08 } else { 1.0 };
        let cut = crate::titlebar::fit_title(content, left / scale, font_size(style));
        fitted.push((cut, *style));
        return fitted;
    }
    fitted
}

/// A text of one or more spans, wrapped, cut or cut with "…" as it says.
fn text_view<'a, M: 'a>(content: &'a layout::Text, width: Length) -> Element<'a, M> {
    let shown = shown_spans(&content.spans);
    let align = match content.align {
        Align::Start => iced::alignment::Horizontal::Left,
        Align::Center => iced::alignment::Horizontal::Center,
        Align::End => iced::alignment::Horizontal::Right,
    };
    let size = shown
        .iter()
        .map(|(_, style)| font_size(style))
        .fold(dim::font_small(), f32::max);
    let line = (size * 1.3).ceil();
    match (content.wrap, content.max_lines) {
        (Wrap::Word, None) => spans_widget(shown, text::Wrapping::Word, width, align),
        (Wrap::None, _) => container(spans_widget(
            shown,
            text::Wrapping::None,
            Length::Shrink,
            align,
        ))
        .width(width)
        .clip(true)
        .into(),
        (wrap, most) => {
            // Cut where the room ends ("…" on the last line shown); the room is known at layout.
            let lines = if wrap == Wrap::Ellipsis {
                1
            } else {
                most.unwrap_or(1).max(1)
            };
            let wrapping = if lines == 1 {
                text::Wrapping::None
            } else {
                text::Wrapping::Word
            };
            let cut = responsive(move |size| {
                // Lines broken at words leave some room unused.
                let slack = if lines == 1 { 1.0 } else { 0.9 };
                let fitted = fit_spans(&shown, size.width * f32::from(lines) * slack);
                spans_widget(fitted, wrapping, Length::Fill, align)
            })
            .width(width)
            .height(Length::Shrink);
            container(cut)
                .width(width)
                .max_height(line * f32::from(lines) + 1.0)
                .clip(true)
                .into()
        }
    }
}

/// Spans as one text widget (a single span as a plain text).
fn spans_widget<'a, M: 'a>(
    spans: Vec<(String, Style)>,
    wrapping: text::Wrapping,
    width: Length,
    align: iced::alignment::Horizontal,
) -> Element<'a, M> {
    if let [(content, style)] = spans.as_slice() {
        return text(content.clone())
            .size(font_size(style))
            .font(font_of(style))
            .color(color_of(style))
            .wrapping(wrapping)
            .width(width)
            .align_x(align)
            .into();
    }
    let parts: Vec<iced::widget::text::Span<'a, (), iced::Font>> = spans
        .into_iter()
        .map(|(content, style)| {
            span(content)
                .size(font_size(&style))
                .font(font_of(&style))
                .color(color_of(&style))
        })
        .collect();
    rich_text(parts)
        .wrapping(wrapping)
        .width(width)
        .align_x(align)
        .into()
}

/// A badge: a pill as wide as its text, or as `width` (pixels, a share) with the text centred.
fn badge_view<'a, M: 'a>(label: &'a str, color: Color, width: Length) -> Element<'a, M> {
    if width == Length::Shrink {
        return overlay::chip(label, color_pill(color));
    }
    let label = text(label)
        .size(dim::font_small())
        .font(fonts::UI_MEDIUM)
        .wrapping(text::Wrapping::None);
    container(label)
        .padding([dim::space_xs(), dim::scaled(10.0)])
        .width(width)
        .align_x(Alignment::Center)
        .clip(true)
        .style(theme::pill_style(color_pill(color)))
        .into()
}

#[allow(clippy::too_many_arguments, reason = "the keys of one chip")]
fn chip_view<'a, M: Clone + 'a, H>(
    cx: &Cx<'a, M, H>,
    id: Option<&str>,
    label: &'a str,
    color: Color,
    active: bool,
    dashed: bool,
    removable: bool,
    width: Length,
) -> Element<'a, M> {
    let t = theme::tokens();
    let (soft, strong) = theme::pill_colors(color_pill(color));
    let fg = if active {
        strong
    } else if dashed {
        t.text_tertiary
    } else {
        t.text_secondary
    };
    let mut content = row![text(label)
        .size(dim::font_small())
        .font(fonts::UI_MEDIUM)
        .color(fg)
        .wrapping(text::Wrapping::None)]
    .spacing(dim::space_xs())
    .align_y(Alignment::Center);
    if removable {
        content = content.push(
            button(text("✕").size(dim::font_caption()).color(fg))
                .padding([0.0, dim::space_xxs()])
                .on_press_maybe(id.map(|id| cx.send(LayoutMsg::Remove(cx.slot(id)))))
                .style(theme::button_style_with_radius(
                    ButtonKind::Ghost,
                    dim::radius_small(),
                )),
        );
    }
    button(content)
        .padding([dim::space_xs(), dim::scaled(10.0)])
        .width(width)
        .clip(true)
        .on_press_maybe(id.map(|id| cx.send(LayoutMsg::Click(cx.slot(id)))))
        .style(move |_, status| {
            let t = theme::tokens();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = if active {
                Some(soft)
            } else if hovered {
                Some(t.fill_subtle)
            } else {
                None
            };
            button::Style {
                background: background.map(iced::Background::Color),
                text_color: fg,
                border: iced::Border {
                    radius: dim::radius_pill().into(),
                    width: dim::border_width(),
                    // iced draws no dashed border: an "add" chip has a fainter one.
                    color: if active {
                        theme::with_alpha(strong, 0.5)
                    } else if dashed {
                        t.line_subtle
                    } else {
                        t.line
                    },
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn dot<'a, M: 'a>(color: iced::Color) -> Element<'a, M> {
    let size = dim::scaled(8.0);
    container(Space::new())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_| container::Style {
            background: Some(iced::Background::Color(color)),
            border: iced::Border {
                radius: (size / 2.0).into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// The dot of an option colour (none for the default colour).
fn choice_dot<'a, M: 'a>(color: Option<Color>) -> Option<Element<'a, M>> {
    match color? {
        Color::Default => None,
        color => Some(dot(color_text(color))),
    }
}

#[allow(clippy::too_many_arguments, reason = "the keys of one tile")]
fn tile_view<'a, M: Clone + 'a, H>(
    cx: &Cx<'a, M, H>,
    id: Option<&str>,
    label: &'a str,
    value: &'a str,
    color: Color,
    active: bool,
    dimmed: bool,
    width: Length,
) -> Element<'a, M> {
    let t = theme::tokens();
    let alpha = if dimmed { 0.55 } else { 1.0 };
    let mut head = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
    if color != Color::Default {
        head = head.push(dot(theme::with_alpha(color_text(color), alpha)));
    }
    let faint = theme::with_alpha(t.text_tertiary, alpha);
    let caption = move |shown: String| {
        text(shown)
            .size(dim::font_small())
            .color(faint)
            .wrapping(text::Wrapping::None)
    };
    // A tile as wide as its label shows it whole; a narrower one cuts it with "…" where the
    // room ends (masked first, so a cut never shows a part of a host name).
    head = if width == Length::Shrink {
        head.push(caption(label.to_owned()))
    } else {
        let masked = present_view::shown(label).into_owned();
        head.push(
            responsive(move |size| {
                caption(crate::titlebar::fit_title(
                    &masked,
                    size.width,
                    dim::font_small(),
                ))
                .into()
            })
            .width(Length::Fill)
            .height(Length::Shrink),
        )
    };
    let body = column![
        head,
        text(value)
            .size(dim::font_heading())
            .font(fonts::UI_SEMIBOLD)
            .color(theme::with_alpha(t.text, alpha))
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::space_xxs());
    let strong = color_text(color);
    let card = container(body)
        .padding([dim::space_s(), dim::space_m()])
        .width(width)
        .clip(true)
        .style(move |_| {
            let t = theme::tokens();
            container::Style {
                background: Some(iced::Background::Color(t.fill_faint)),
                border: iced::Border {
                    radius: dim::radius_button().into(),
                    width: dim::border_width(),
                    color: if active { strong } else { t.line_subtle },
                },
                ..container::Style::default()
            }
        });
    clickable(cx, card.into(), id)
}

fn icon_size(size: IconSize) -> f32 {
    dim::scaled(match size {
        IconSize::Small => 12.0,
        IconSize::Normal => 16.0,
        IconSize::Large => 20.0,
    })
}

/// The glyph of an icon name of a layout: the header icons and the few of `layout::ICONS`.
pub fn layout_glyph(name: &str) -> Option<Glyph> {
    crate::plugin_display::glyph(name).or(match name {
        "refresh" => Some(Glyph::Clock),
        "close" => Some(Glyph::Close),
        "plus" => Some(Glyph::Plus),
        "chevron-down" => Some(Glyph::ChevronDown),
        "terminal" => Some(Glyph::Prompt),
        "copy" => Some(Glyph::Copy),
        _ => None,
    })
}

fn button_kind(style: ButtonStyle, variant: ui::Variant) -> ButtonKind {
    match (variant, style) {
        (ui::Variant::Solid, ButtonStyle::Secondary) => ButtonKind::Secondary,
        (ui::Variant::Solid, ButtonStyle::Primary) => ButtonKind::Primary,
        (ui::Variant::Solid, ButtonStyle::Danger) => ButtonKind::Copper,
        (ui::Variant::Ghost, _) => ButtonKind::Ghost,
        (ui::Variant::Soft, ButtonStyle::Danger) => ButtonKind::SoftCopper,
        (ui::Variant::Soft, _) => ButtonKind::Soft,
    }
}

/// A button as the sidebars of API 4 draw them, with an optional icon before its label.
fn button_view<'a, M: Clone + 'a>(
    label: Option<&'a str>,
    icon: Option<&'static str>,
    style: ButtonStyle,
    look: ui::Look,
    press: Option<M>,
    width: Length,
) -> Element<'a, M> {
    let disabled = press.is_none();
    let (soft, strong) = look
        .color
        .map(|color| theme::pill_colors(color_pill(color)))
        .unwrap_or_default();
    let kind = button_kind(style, look.variant);
    let colored = look.color.is_some();
    let variant = look.variant;
    let font = if matches!(kind, ButtonKind::Secondary | ButtonKind::Ghost) && !colored {
        fonts::UI_MEDIUM
    } else {
        fonts::UI_SEMIBOLD
    };
    let mut content = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
    if let Some(glyph) = icon.and_then(layout_glyph) {
        let t = theme::tokens();
        let tint = match (colored, variant, kind) {
            (true, ui::Variant::Solid, _) => t.window,
            (true, _, _) => strong,
            (false, _, ButtonKind::Primary | ButtonKind::Copper) => t.window,
            _ => t.text_icon,
        };
        content = content.push(icons::icon(glyph, tint, dim::scaled(14.0)));
    }
    if let Some(label) = label {
        content = content.push(
            text(label)
                .size(dim::font_ui())
                .font(font)
                .wrapping(text::Wrapping::None),
        );
    }
    let pad = if label.is_some() {
        dim::space_l()
    } else {
        dim::space_s()
    };
    let base = button(container(content).center_y(Length::Fill))
        .padding([0.0, pad])
        .height(Length::Fixed(dim::scaled(CONTROL_HEIGHT)))
        .width(width)
        .on_press_maybe(press);
    if !colored {
        return base
            .style(theme::button_style_with_radius(kind, dim::radius_button()))
            .into();
    }
    base.style(move |_, status| {
        let t = theme::tokens();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (fill, label) = match variant {
            ui::Variant::Solid => (strong, t.window),
            ui::Variant::Soft => (soft, strong),
            ui::Variant::Ghost => (iced::Color::TRANSPARENT, strong),
        };
        let fill = if hovered && variant != ui::Variant::Solid {
            soft
        } else {
            fill
        };
        let alpha = if disabled { 0.45 } else { 1.0 };
        button::Style {
            background: Some(iced::Background::Color(theme::with_alpha(
                fill,
                fill.a * alpha,
            ))),
            text_color: theme::with_alpha(label, label.a * alpha),
            border: iced::Border {
                radius: dim::radius_button().into(),
                ..iced::Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

/// "2025-12-23 14:05" in local time.
fn local_time(unix: i64) -> String {
    let unix = u64::try_from(unix).unwrap_or(0);
    let (year, month, day, hour, minute, _) =
        crate::clock::civil_at(unix, crate::clock::local_offset(unix));
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// The age after its prefix, with a space between them: the text check trims the space a
/// plugin ends its prefix with ("· updated ").
fn with_prefix(prefix: Option<&str>, shown: String) -> String {
    match prefix {
        Some(prefix) if prefix.ends_with(char::is_whitespace) => format!("{prefix}{shown}"),
        Some(prefix) if !prefix.is_empty() => format!("{prefix} {shown}"),
        _ => shown,
    }
}

fn since_view<'a, M: 'a, H>(
    cx: &Cx<'a, M, H>,
    at: i64,
    prefix: Option<&'a str>,
    style: &Style,
) -> Element<'a, M> {
    let shown = with_prefix(prefix, age(cx.now.saturating_sub(at), cx.lang));
    let label = text(shown)
        .size(font_size(style))
        .font(font_of(style))
        .color(color_of(style))
        .wrapping(text::Wrapping::None);
    crate::tip::tip(
        label,
        local_time(at),
        iced::widget::tooltip::Position::Bottom,
    )
}

fn input_view<'a, M: Clone + 'a, H>(
    cx: &Cx<'a, M, H>,
    id: Option<&str>,
    value: &'a str,
    placeholder: Option<&'a str>,
    icon: Option<&'static str>,
    width: Length,
) -> Element<'a, M> {
    let slot = id.map(|id| cx.slot(id));
    let shown = slot
        .as_ref()
        .map_or(value, |slot| cx.state.typed(slot, value));
    let glyph = icon.and_then(layout_glyph);
    let left = dim::space_l() + glyph.map_or(0.0, |_| dim::scaled(20.0));
    let mut field = text_input(placeholder.unwrap_or_default(), shown)
        .size(dim::font_ui())
        .padding(Padding {
            top: dim::scaled(7.0),
            bottom: dim::scaled(7.0),
            left,
            right: dim::space_l(),
        })
        .width(width)
        .style(overlay::input_style(dim::radius_button_large()));
    if let Some(slot) = slot {
        let wrap = cx.wrap;
        field = field
            .id(input_id(&cx.state.scope, &slot))
            .on_input(move |typed| wrap(LayoutMsg::Input(slot.clone(), typed)));
    }
    let Some(glyph) = glyph else {
        return field.into();
    };
    let mark = container(icons::icon(
        glyph,
        theme::tokens().text_tertiary,
        dim::scaled(14.0),
    ))
    .padding([0.0, dim::space_l()])
    .center_y(Length::Fill);
    stack![field, mark].width(width).into()
}

/// An option of a select as the pick list shows it (masked while presenting).
#[derive(Clone, Debug, PartialEq)]
struct Pick<'a> {
    value: &'a str,
    label: &'a str,
}

impl std::fmt::Display for Pick<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&present_view::shown(self.label))
    }
}

fn select_view<'a, M: Clone + 'a, H>(
    cx: &Cx<'a, M, H>,
    node: &'a Node,
    options: &'a [Choice],
    placeholder: Option<&'a str>,
    width: Length,
) -> Element<'a, M> {
    let slot = node.id.as_deref().map(|id| cx.slot(id));
    let value = slot.as_ref().map_or_else(
        || plugin_value(&node.kind),
        |slot| cx.state.picked(slot, &node.kind),
    );
    let picks: Vec<Pick<'a>> = options
        .iter()
        .map(|choice| Pick {
            value: &choice.value,
            label: &choice.label,
        })
        .collect();
    let chosen = options
        .iter()
        .position(|choice| value.as_str() == Some(choice.value.as_str()));
    let current = chosen.and_then(|at| picks.get(at).cloned());
    let wrap = cx.wrap;
    let list = pick_list(picks, current, move |pick: Pick<'a>| {
        wrap(LayoutMsg::Pick(
            slot.clone().unwrap_or_else(|| Slot::new("", None)),
            pick.value.to_owned(),
        ))
    })
    .placeholder(present_view::shown(placeholder.unwrap_or_default()).into_owned())
    // As wide as its widest option where the node is `content` wide (a filling pick list in a
    // shrinking container collapses to its padding), else filling the node's width.
    .width(if width == Length::Shrink {
        Length::Shrink
    } else {
        Length::Fill
    })
    .text_size(dim::font_ui())
    .padding([dim::scaled(7.0), dim::space_l()])
    .style(crate::settings_pages::pick_style)
    .menu_style(crate::settings_pages::pick_menu_style);
    // The pick list draws text only: the chosen option's colour is a dot before it.
    match chosen.and_then(|at| choice_dot(options[at].color)) {
        Some(dot) => row![dot, list]
            .spacing(dim::space_s())
            .align_y(Alignment::Center)
            .width(width)
            .into(),
        None => container(list).width(width).into(),
    }
}

fn segment_view<'a, M: Clone + 'a, H>(
    cx: &Cx<'a, M, H>,
    node: &'a Node,
    options: &'a [Choice],
    width: Length,
) -> Element<'a, M> {
    let slot = node.id.as_deref().map(|id| cx.slot(id));
    let value = slot.as_ref().map_or_else(
        || plugin_value(&node.kind),
        |slot| cx.state.picked(slot, &node.kind),
    );
    let parts = options.iter().map(|choice| {
        let on = value.as_str() == Some(choice.value.as_str());
        let mut content = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
        if let Some(dot) = choice_dot(choice.color) {
            content = content.push(dot);
        }
        content = content.push(
            text(choice.label.as_str())
                .size(dim::font_small())
                .wrapping(text::Wrapping::None),
        );
        let kind = if on {
            ButtonKind::Soft
        } else {
            ButtonKind::Secondary
        };
        button(content)
            .padding([dim::space_xs(), dim::space_m()])
            .on_press_maybe(
                slot.as_ref()
                    .map(|slot| cx.send(LayoutMsg::Pick(slot.clone(), choice.value.clone()))),
            )
            .style(theme::button_style_with_radius(kind, dim::radius_button()))
            .into()
    });
    container(row(parts).spacing(dim::space_xxs()).wrap())
        .width(width)
        .into()
}

fn multi_view<'a, M: Clone + 'a, H>(
    cx: &Cx<'a, M, H>,
    node: &'a Node,
    options: &'a [Choice],
    width: Length,
) -> Element<'a, M> {
    let slot = node.id.as_deref().map(|id| cx.slot(id));
    let value = slot.as_ref().map_or_else(
        || plugin_value(&node.kind),
        |slot| cx.state.picked(slot, &node.kind),
    );
    let chips = options.iter().map(|choice| {
        let state = multi_state(&value, &choice.value);
        let (kind, mark) = match state {
            Some(true) => (ButtonKind::Soft, "✓ "),
            Some(false) => (ButtonKind::SoftCopper, "✕ "),
            None => (ButtonKind::Secondary, ""),
        };
        let mut content = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
        if let Some(dot) = choice_dot(choice.color) {
            content = content.push(dot);
        }
        content = content.push(
            text(format!(
                "{mark}{}",
                present_view::shown(choice.label.as_str())
            ))
            .size(dim::font_small())
            .wrapping(text::Wrapping::None),
        );
        button(content)
            .padding([dim::space_xs(), dim::space_m()])
            .on_press_maybe(
                slot.as_ref()
                    .map(|slot| cx.send(LayoutMsg::Cycle(slot.clone(), choice.value.clone()))),
            )
            .style(theme::button_style_with_radius(kind, dim::radius_pill()))
            .into()
    });
    container(row(chips).spacing(dim::space_xs()).wrap())
        .width(width)
        .into()
}

/// The height of item `item` of a list as laid out (closed: `item_height`; open: estimated,
/// once per tree and width while `state` is there).
fn item_extent(state: Option<&ListState>, list: &List, item: &Item, open: bool, room: f32) -> f32 {
    let closed = dim::scaled(list.item_height);
    match (&item.expand, open) {
        (Some(expand), true) => {
            let measure = || {
                #[cfg(test)]
                ESTIMATED.with(|count| count.set(count.get() + 1));
                closed + estimate(expand, room - 2.0 * dim::space_l()) + 2.0 * dim::space_s()
            };
            match state {
                Some(state) => state.open_extent(&item.key, room, measure),
                None => measure(),
            }
        }
        _ => closed,
    }
}

/// A child of a list's column: the room above the items built, an item, the room below.
#[derive(Hash)]
pub enum ListChild<'a> {
    Above,
    Item(&'a str),
    Below,
}

/// The key of `child` of list `list`: the widget state of a list item (a field's focus, a
/// button held down) stays with its key when it moves (see `keyed_state`).
pub fn list_child_key(list: &str, child: ListChild<'_>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    list.hash(&mut hasher);
    child.hash(&mut hasher);
    hasher.finish()
}

/// The keys of the children of list `id` with items `first..last` built.
pub fn list_child_keys(id: &str, list: &List, first: usize, last: usize) -> Vec<u64> {
    std::iter::once(list_child_key(id, ListChild::Above))
        .chain(
            list.items[first..last]
                .iter()
                .map(|item| list_child_key(id, ListChild::Item(&item.key))),
        )
        .chain(std::iter::once(list_child_key(id, ListChild::Below)))
        .collect()
}

/// A keyed list: only the items in view (and [`OVERSCAN`] more) are built.
fn list_view<'a, M: Clone + 'a, H: Host<'a, M>>(
    cx: Cx<'a, M, H>,
    node: &'a Node,
    list: &'a List,
    width: Length,
    height: Length,
) -> Element<'a, M> {
    let id = node.id.as_deref().unwrap_or_default();
    if list.items.is_empty() {
        return overlay::hint(list.empty.as_deref().unwrap_or(tr("Nothing to show.")));
    }
    let state = cx.state.list(id);
    let (offset, view) = state.map_or((0.0, dim::scaled(FIRST_HEIGHT)), |state| {
        (state.offset, state.view_height())
    });
    let spacing = dim::scaled(list.spacing);
    // The items leave room for the scrollbar at their right (it would cover their ends).
    let bar = theme::scrollbar_width();
    let room = cx.room - bar;
    let cx = Cx { room, ..cx };
    // Looked up once: a long list asks for every item's height on every frame.
    let opened = open_items(cx.state, id, list);
    let open = |index: usize| opened.binary_search(&index).is_ok();
    let extent = |index: usize| item_extent(state, list, &list.items[index], open(index), room);
    let (first, last, above, below) =
        window(list.items.len(), &extent, spacing, offset, view, OVERSCAN);
    let mut parts: Vec<Element<'a, M>> = Vec::with_capacity(last - first + 2);
    parts.push(Space::new().height(Length::Fixed(above)).into());
    for index in first..last {
        let item = &list.items[index];
        let gap = if index + 1 < list.items.len() {
            spacing
        } else {
            0.0
        };
        parts.push(
            container(item_view(cx, id, list, item, open(index)))
                .padding(Padding {
                    bottom: gap,
                    ..Padding::ZERO
                })
                .into(),
        );
    }
    parts.push(Space::new().height(Length::Fixed(below)).into());
    let wrap = cx.wrap;
    let list_id = id.to_owned();
    let keys = list_child_keys(id, list, first, last);
    let items = crate::keyed_state::keyed(
        keys,
        column(parts).width(Length::Fill).padding(Padding {
            right: bar,
            ..Padding::ZERO
        }),
    );
    let scroll = scrollable(items)
        .id(list_scroll_id(&cx.state.scope, id))
        .direction(theme::scroll_vertical())
        .style(theme::scrollbar_style)
        .width(width)
        .on_scroll(move |viewport| {
            let offset = viewport.absolute_offset().y.max(0.0) as u32;
            let height = viewport.bounds().height.max(0.0) as u32;
            wrap(LayoutMsg::Scrolled(list_id.clone(), offset, height))
        });
    if cx.scroll {
        container(scroll.height(Length::Shrink))
            .max_height(dim::scaled(NESTED_HEIGHT))
            .into()
    } else {
        scroll.height(height).into()
    }
}

/// One list item as a card: the colour stripe and its `node` (exactly `item_height` high; a
/// click opens it or is a `click`), below it `expand` while open.
fn item_view<'a, M: Clone + 'a, H: Host<'a, M>>(
    cx: Cx<'a, M, H>,
    list_id: &'a str,
    list: &'a List,
    item: &'a Item,
    open: bool,
) -> Element<'a, M> {
    #[cfg(test)]
    BUILT.with(|built| built.set(built.get() + 1));
    let cx = Cx {
        item: Some((list_id, item.key.as_str())),
        room: cx.room - 2.0 * dim::space_m() - dim::scaled(STRIPE),
        in_row: false,
        ..cx
    };
    let height = dim::scaled(list.item_height);
    let stripe = item.color.map(color_text);
    let mark = container(Space::new())
        .width(Length::Fixed(dim::scaled(STRIPE)))
        .height(Length::Fixed(height * 0.6))
        .style(move |_| container::Style {
            background: stripe.map(iced::Background::Color),
            border: iced::Border {
                radius: dim::scaled(2.0).into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        });
    let body = container(node_view(cx, &item.node))
        .width(Length::Fill)
        .center_y(Length::Fixed(height))
        .clip(true);
    let head = button(
        row![mark, body]
            .spacing(dim::space_s())
            .align_y(Alignment::Center),
    )
    .on_press(cx.send(LayoutMsg::Item(list_id.to_owned(), item.key.clone())))
    .width(Length::Fill)
    .height(Length::Fixed(height))
    .padding([0.0, dim::space_s()])
    .style(move |_, status| {
        let t = theme::tokens();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: hovered.then_some(iced::Background::Color(t.fill_subtle)),
            text_color: t.text,
            border: iced::Border {
                radius: dim::radius_button().into(),
                ..iced::Border::default()
            },
            ..button::Style::default()
        }
    });
    let mut card = column![head].width(Length::Fill);
    if let (true, Some(expand)) = (open, &item.expand) {
        card = card.push(
            container(node_view(cx, expand))
                .padding([dim::space_s(), dim::space_l()])
                .width(Length::Fill),
        );
    }
    container(card)
        .width(Length::Fill)
        .clip(true)
        .style(move |_| frame_style(Frame::Card, open))
        .into()
}

#[cfg(test)]
pub(crate) mod tests;
