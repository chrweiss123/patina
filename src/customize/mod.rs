// SPDX-License-Identifier: GPL-3.0-or-later
//! Customise mode (`docs/customize.md`): a mode of the main window in which the items of the four
//! bars (head bar, pane header, pane footer, status bar) are put in, taken out and reordered, the
//! sidebar views get their side and the modules are switched.
//!
//! This file is the model and has no widgets: [`State`] (what is selected, dragged or typed),
//! [`Msg`] and [`State::update`], which change the stored layout through `patina_docks::BarLayout`
//! (`insert`, `move_item`, `remove`, `reset`). Every drag has a key: select an item, Enter puts it
//! in, the arrows reorder, Delete takes it out ([`State::nav`]). `view.rs` draws it, `drop_bar.rs`
//! is the drop target, `app.rs` joins it to the window.

pub mod app;
#[cfg(test)]
mod b1_tests;
#[cfg(test)]
mod bar_tests;
mod dashed;
#[cfg(test)]
mod dock_shots;
#[cfg(test)]
mod dock_tests;
pub mod docks;
mod drop_bar;
#[cfg(test)]
mod final_shots;
pub mod items;
#[cfg(test)]
pub(crate) mod rig;
#[cfg(test)]
mod tests;
mod view;

use iced::Point;
use patina_docks::{ActiveContributions, Bar, BarError, BarLayout, ItemRef};
use patina_ids::ModuleId;

use crate::bars_store::{Place, Stored};
use crate::modules::page;
use crate::shell::{Payload, ShellMsg};

pub use view::{view, Data};

/// An item that can be shown, with its texts in the shown language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub r: ItemRef,
    pub bar: Bar,
    pub title: String,
    /// The owner as the list groups it: "Patina", a module's or a plugin's name.
    pub group: String,
    /// Orders the groups: Patina, modules, plugins.
    pub rank: u8,
    /// The role of the item as a token name (`orange`, `red`): its chip is tinted with it.
    pub tone: Option<String>,
}

/// The token names a chip may be tinted with (what a plugin's badge may name).
pub const TONES: [&str; 7] = [
    "yellow", "orange", "red", "purple", "success", "info", "accent",
];

/// A plugin as the Modules panel shows it: its kind and the dock points it uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginCard {
    pub name: String,
    pub api: u32,
    /// `WASM` or `Lua`.
    pub kind: String,
    /// English names of the dock points, keys of the i18n tables.
    pub points: Vec<&'static str>,
}

/// A sidebar view with its place. A built-in panel stands in a dock only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockRow {
    pub view: String,
    pub title: String,
    pub place: Place,
    pub built_in: bool,
}

/// What is picked: an item of the list, or one in a bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sel {
    Listed(ItemRef),
    Placed(ItemRef),
}

/// The keys of the keyboard alternative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    /// Enter or Space.
    Enter,
    Delete,
    /// Tab: between the list and the bars.
    Switch,
}

#[derive(Clone, Debug)]
pub enum Msg {
    Search(String),
    Select(Sel),
    /// The buttons that do what Enter, the arrows and Delete do.
    Add,
    Move(i32),
    Remove,
    /// A drag of the shell (its payload is an item), and where the pointer is over a bar.
    Shell(ShellMsg),
    Hover(Option<(Bar, usize)>),
    Reset,
    Done,
    /// A press on the header: the window moves (the head bar is not there).
    DragWindow,
    Place(String, Place),
    Modules(page::Msg),
    /// A module's details were opened or closed.
    Expand(String),
}

/// What the window does after an update.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// The stored layout or docks changed: save, redraw the bars.
    pub changed: bool,
    pub done: bool,
    pub request: Option<page::Request>,
}

/// The pieces of the window an update reads and changes.
pub struct Ctx<'a> {
    pub stored: &'a mut Stored,
    pub active: &'a ActiveContributions,
}

#[derive(Debug, Default)]
pub struct State {
    /// Every item that can be shown now, with its texts (set by the window).
    pub entries: Vec<Entry>,
    /// The layout as drawn now (set after every change).
    pub layout: BarLayout,
    /// The sidebar views with their sides (set by the window).
    pub docks: Vec<DockRow>,
    pub search: String,
    pub sel: Option<Sel>,
    /// The item being dragged and the pointer.
    pub drag: Option<(ItemRef, Point)>,
    /// Where it would land.
    pub hover: Option<(Bar, usize)>,
    pub modules: page::State,
    /// The modules whose long text shows.
    pub expanded: std::collections::BTreeSet<String>,
    /// The plugins, for the cards under "Plugins" (set by the window).
    pub plugins: Vec<PluginCard>,
    /// A line under the bars: why a drop did not work.
    pub note: Option<String>,
}

/// The layout as it is drawn: the user's order over what exists now.
pub fn resolved(stored: &Stored, active: &ActiveContributions) -> BarLayout {
    stored.layout.resolve(active).layout
}

/// Changes the layout through `f`, which sees it resolved (the lists as drawn). What the module
/// switch took away keeps its place at the end of its bar: it is not lost.
fn edit(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BarLayout) -> Result<(), BarError>,
) -> Result<(), BarError> {
    let before = ctx.stored.layout.resolve(ctx.active);
    let mut work = before.layout.clone();
    f(&mut work)?;
    for (bar, r) in before.dropped {
        if ctx.active.item(&r).is_none() && !work.removed.contains(&r) {
            let list = match bar {
                Bar::TopBar => &mut work.top,
                Bar::PaneHeader => &mut work.pane_header,
                Bar::PaneFooter => &mut work.pane_footer,
                Bar::StatusBar => &mut work.status,
            };
            if list.len() < patina_docks::MAX_PER_BAR && !list.contains(&r) {
                list.push(r);
            }
        }
    }
    work.validate()?;
    ctx.stored.layout = work;
    Ok(())
}

fn bar_of(layout: &BarLayout, r: &ItemRef) -> Option<(Bar, usize)> {
    Bar::ALL
        .into_iter()
        .find_map(|bar| Some((bar, layout.bar(bar).iter().position(|x| x == r)?)))
}

fn find<'a>(entries: &'a [Entry], r: &ItemRef) -> Option<&'a Entry> {
    entries.iter().find(|e| &e.r == r)
}

/// The items of `e`'s family that are not in a bar: the items of one owner with one title, one
/// for each bar it fits (the clock for the head bar and the clock for the status bar). The list
/// shows a family as one row.
pub fn family<'a>(entries: &'a [Entry], layout: &BarLayout, e: &Entry) -> Vec<&'a Entry> {
    entries
        .iter()
        .filter(|o| o.r.owner == e.r.owner && o.title == e.title)
        .filter(|o| bar_of(layout, &o.r).is_none())
        .collect()
}

/// The items not in a bar that match `search`, grouped as listed: by group rank and name, then
/// as the modules ordered them. An item that fits several bars is one row (its first item; see
/// [`family`]).
pub fn available<'a>(entries: &'a [Entry], layout: &BarLayout, search: &str) -> Vec<&'a Entry> {
    let needle = search.trim().to_lowercase();
    let mut seen: Vec<(&ModuleId, &str)> = Vec::new();
    let mut list: Vec<&Entry> = entries
        .iter()
        .filter(|e| bar_of(layout, &e.r).is_none())
        .filter(|e| {
            let key = (&e.r.owner, e.title.as_str());
            !seen.contains(&key) && {
                seen.push(key);
                true
            }
        })
        .filter(|e| {
            needle.is_empty()
                || e.title.to_lowercase().contains(&needle)
                || e.group.to_lowercase().contains(&needle)
        })
        .collect();
    list.sort_by(|a, b| (a.rank, &a.group).cmp(&(b.rank, &b.group)));
    list
}

/// Every placed item, bars from the top down, items from the left.
fn placed(layout: &BarLayout) -> Vec<ItemRef> {
    Bar::ALL
        .into_iter()
        .flat_map(|bar| layout.bar(bar).iter().cloned())
        .collect()
}

impl State {
    /// The bars the item `r` (or its family, see [`family`]) can still be put into.
    pub fn family_bars(&self, r: &ItemRef) -> Vec<Bar> {
        match find(&self.entries, r) {
            // An item in a bar belongs to its own bar only.
            Some(e) if bar_of(&self.layout, r).is_some() => vec![e.bar],
            Some(e) => family(&self.entries, &self.layout, e)
                .into_iter()
                .map(|o| o.bar)
                .collect(),
            None => Vec::new(),
        }
    }

    /// Takes the layout as it is drawn now (call after the stored layout or the modules changed).
    pub fn refresh(&mut self, ctx: &Ctx<'_>) {
        self.layout = resolved(ctx.stored, ctx.active);
        if let Some(Sel::Placed(r) | Sel::Listed(r)) = &self.sel {
            if !self.entries.iter().any(|e| &e.r == r) {
                self.sel = None;
            }
        }
    }

    pub fn update(&mut self, msg: Msg, ctx: &mut Ctx<'_>) -> Outcome {
        let out = self.update_inner(msg, ctx);
        self.refresh(ctx);
        out
    }

    fn update_inner(&mut self, msg: Msg, ctx: &mut Ctx<'_>) -> Outcome {
        let mut out = Outcome::default();
        match msg {
            Msg::Search(text) => {
                self.search = text;
                self.sel = None;
            }
            Msg::Select(sel) => {
                self.note = None;
                self.sel = Some(sel);
            }
            Msg::Add => out.changed = self.nav(Nav::Enter, ctx),
            Msg::Move(by) => {
                out.changed = self.nav(if by < 0 { Nav::Left } else { Nav::Right }, ctx);
            }
            Msg::Remove => out.changed = self.nav(Nav::Delete, ctx),
            Msg::Shell(ShellMsg::DragMove {
                payload: Payload::Item(key),
                pos,
            }) => {
                if let Some(r) = item_of(&key, &self.entries) {
                    self.note = None;
                    let bars = self.family_bars(&r);
                    self.hover = self.hover.filter(|(bar, _)| bars.contains(bar));
                    self.drag = Some((r, pos));
                }
            }
            Msg::Shell(ShellMsg::DragEnd {
                payload: Payload::Item(key),
                ..
            }) => {
                let hover = self.hover.take();
                self.drag = None;
                if let Some(r) = item_of(&key, &self.entries) {
                    // The row stands for the item of every bar it fits: the one of the bar it
                    // lands in.
                    let r = hover
                        .and_then(|(bar, _)| {
                            let e = find(&self.entries, &r)?;
                            family(&self.entries, &self.layout, e)
                                .into_iter()
                                .find(|o| o.bar == bar)
                        })
                        .map_or(r, |o| o.r.clone());
                    out.changed = self.drop_item(&r, hover, ctx);
                }
            }
            Msg::Shell(ShellMsg::DragCancel) => {
                self.drag = None;
                self.hover = None;
            }
            Msg::Shell(_) => {}
            Msg::Hover(at) => {
                // Only the bar the dragged item belongs to takes it.
                let belongs = |bar: Bar| {
                    self.drag
                        .as_ref()
                        .is_some_and(|(r, _)| self.family_bars(r).contains(&bar))
                };
                self.hover = at.filter(|(bar, _)| belongs(*bar));
            }
            Msg::Reset => {
                ctx.stored.layout.reset();
                ctx.stored.docks.clear();
                ctx.stored.width = [None; 2];
                self.sel = None;
                self.note = None;
                out.changed = true;
            }
            Msg::Done => out.done = true,
            Msg::DragWindow => {}
            Msg::Place(view, place) => {
                let built_in = docks::builtin_view(&view).is_some();
                let room = ctx.stored.docks.len() < crate::bars_store::MAX_DOCKS
                    || ctx.stored.docks.contains_key(&view);
                let fits = room && (!built_in || place.side().is_some());
                if fits && ctx.stored.docks.get(&view) != Some(&place) {
                    ctx.stored.docks.insert(view, place);
                    out.changed = true;
                }
            }
            Msg::Modules(msg) => out.request = self.modules.update(msg),
            Msg::Expand(id) => {
                if !self.expanded.remove(&id) {
                    self.expanded.insert(id);
                }
            }
        }
        out
    }

    /// The drop of `r`: into the bar under the pointer, or, when it came from a bar and lands
    /// nowhere, out of it. True when the layout changed.
    fn drop_item(&mut self, r: &ItemRef, hover: Option<(Bar, usize)>, ctx: &mut Ctx<'_>) -> bool {
        let layout = resolved(ctx.stored, ctx.active);
        let from = bar_of(&layout, r);
        let result = match (from, hover) {
            (Some((bar, f)), Some((to_bar, at))) if bar == to_bar => {
                // `at` counts the item itself while it is still in the row.
                let to = if f < at { at - 1 } else { at };
                if to == f {
                    return false;
                }
                edit(ctx, |l| l.move_item(bar, f, to))
            }
            (None, Some((bar, at))) => {
                let r = r.clone();
                let active = ctx.active;
                edit(ctx, |l| l.insert(active, bar, r, at))
            }
            (Some((bar, f)), None) => edit(ctx, |l| l.remove(bar, f).map(|_| ())),
            _ => return false,
        };
        match result {
            Ok(()) => {
                self.sel = Some(Sel::Placed(r.clone()));
                true
            }
            Err(e) => {
                self.note = Some(e.to_string());
                false
            }
        }
    }

    /// The keyboard alternative of every drag. True when the layout changed.
    pub fn nav(&mut self, nav: Nav, ctx: &mut Ctx<'_>) -> bool {
        let changed = self.nav_inner(nav, ctx);
        self.refresh(ctx);
        changed
    }

    fn nav_inner(&mut self, nav: Nav, ctx: &mut Ctx<'_>) -> bool {
        let layout = resolved(ctx.stored, ctx.active);
        let listed: Vec<ItemRef> = available(&self.entries, &layout, &self.search)
            .into_iter()
            .map(|e| e.r.clone())
            .collect();
        let chips = placed(&layout);
        // The position of the pick in its list.
        let step = |list: &[ItemRef], at: Option<&ItemRef>, down: bool| -> Option<ItemRef> {
            let i = at.and_then(|r| list.iter().position(|x| x == r));
            let next = match (i, down) {
                (None, true) => 0,
                (None, false) => list.len().checked_sub(1)?,
                (Some(i), true) => (i + 1).min(list.len().checked_sub(1)?),
                (Some(i), false) => i.saturating_sub(1),
            };
            list.get(next).cloned()
        };
        self.note = None;
        match (nav, self.sel.clone()) {
            (Nav::Up | Nav::Down, Some(Sel::Placed(r))) => {
                if let Some(n) = step(&chips, Some(&r), nav == Nav::Down) {
                    self.sel = Some(Sel::Placed(n));
                }
                false
            }
            (Nav::Up | Nav::Down, sel) => {
                let at = match &sel {
                    Some(Sel::Listed(r)) => Some(r),
                    _ => None,
                };
                if let Some(n) = step(&listed, at, nav == Nav::Down) {
                    self.sel = Some(Sel::Listed(n));
                }
                false
            }
            (Nav::Switch, Some(Sel::Placed(_))) => {
                self.sel = listed.first().cloned().map(Sel::Listed);
                false
            }
            (Nav::Switch, _) => {
                self.sel = chips.first().cloned().map(Sel::Placed);
                false
            }
            (Nav::Enter, Some(Sel::Listed(r))) => {
                let Some(bar) = find(&self.entries, &r).map(|e| e.bar) else {
                    return false;
                };
                let at = layout.bar(bar).len();
                let active = ctx.active;
                match edit(ctx, |l| l.insert(active, bar, r.clone(), at)) {
                    Ok(()) => {
                        self.sel = Some(Sel::Placed(r));
                        true
                    }
                    Err(e) => {
                        self.note = Some(e.to_string());
                        false
                    }
                }
            }
            (Nav::Left | Nav::Right, Some(Sel::Placed(r))) => {
                let Some((bar, i)) = bar_of(&layout, &r) else {
                    return false;
                };
                let to = if nav == Nav::Left {
                    i.saturating_sub(1)
                } else {
                    (i + 1).min(layout.bar(bar).len() - 1)
                };
                to != i && edit(ctx, |l| l.move_item(bar, i, to)).is_ok()
            }
            (Nav::Delete, Some(Sel::Placed(r))) => {
                let Some((bar, i)) = bar_of(&layout, &r) else {
                    return false;
                };
                match edit(ctx, |l| l.remove(bar, i).map(|_| ())) {
                    Ok(()) => {
                        // The item is in the list now: pick it there, so that Enter puts it back.
                        self.sel = Some(Sel::Listed(r));
                        true
                    }
                    Err(e) => {
                        self.note = Some(e.to_string());
                        false
                    }
                }
            }
            _ => false,
        }
    }
}

/// The payload of a drag of `r`.
pub fn payload_of(r: &ItemRef) -> Payload {
    Payload::Item(format!("{}:{}", r.owner, r.item))
}

fn item_of(key: &str, entries: &[Entry]) -> Option<ItemRef> {
    entries
        .iter()
        .find(|e| format!("{}:{}", e.r.owner, e.r.item) == key)
        .map(|e| e.r.clone())
}
