// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's order of bar items (customise mode) and how it meets the items that exist.

use crate::active::ActiveContributions;
use crate::contrib::Bar;
use patina_ids::{valid_id, ModuleId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

/// The longest list of one bar, and of the removed items.
pub const MAX_PER_BAR: usize = 64;
pub const MAX_REMOVED: usize = 256;
/// The biggest layout file read.
pub const MAX_JSON: usize = 64 * 1024;
const FORMAT: u32 = 1;

/// A bar item of a module.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ItemRef {
    pub owner: ModuleId,
    pub item: String,
}

/// The user's order, per bar. An empty layout means "the defaults of the modules".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarLayout {
    pub top: Vec<ItemRef>,
    pub pane_header: Vec<ItemRef>,
    pub pane_footer: Vec<ItemRef>,
    pub status: Vec<ItemRef>,
    /// Items the user took out; a default-on item in this list does not come back by itself.
    #[serde(default)]
    pub removed: Vec<ItemRef>,
}

/// The layout to draw and what was left out or added on the way. Show `dropped` to the user;
/// keep storing the user's own [`BarLayout`], not `layout`: an item of a module that is switched
/// off is dropped here but keeps its place in the stored order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    pub layout: BarLayout,
    /// In the user's order but unknown, in the wrong bar, or twice.
    pub dropped: Vec<(Bar, ItemRef)>,
    /// Default-on items that were new to the user's order.
    pub appended: Vec<(Bar, ItemRef)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BarError {
    /// No such item among the active ones.
    Unknown(ItemRef),
    /// The item belongs to another bar.
    WrongBar(ItemRef),
    /// Index outside the list.
    Index(usize),
    TooMany,
    /// Not valid JSON of the layout, or too big, or another format.
    Json(String),
    /// A bad id, a duplicate, or an item both placed and removed.
    Invalid(String),
}

impl fmt::Display for BarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(r) => write!(f, "unknown bar item {}:{}", r.owner, r.item),
            Self::WrongBar(r) => {
                write!(f, "bar item {}:{} belongs to another bar", r.owner, r.item)
            }
            Self::Index(i) => write!(f, "index {i} is outside the list"),
            Self::TooMany => f.write_str("too many items"),
            Self::Json(e) => write!(f, "bar layout: {e}"),
            Self::Invalid(e) => write!(f, "bar layout: {e}"),
        }
    }
}
impl std::error::Error for BarError {}

impl BarLayout {
    pub fn bar(&self, bar: Bar) -> &Vec<ItemRef> {
        match bar {
            Bar::TopBar => &self.top,
            Bar::PaneHeader => &self.pane_header,
            Bar::PaneFooter => &self.pane_footer,
            Bar::StatusBar => &self.status,
        }
    }

    fn bar_mut(&mut self, bar: Bar) -> &mut Vec<ItemRef> {
        match bar {
            Bar::TopBar => &mut self.top,
            Bar::PaneHeader => &mut self.pane_header,
            Bar::PaneFooter => &mut self.pane_footer,
            Bar::StatusBar => &mut self.status,
        }
    }

    /// The default layout: every default-on item of an enabled module, by `(order, owner, id)`.
    pub fn defaults(active: &ActiveContributions) -> BarLayout {
        Self::default().resolve(active).layout
    }

    /// The user's order applied to what exists: unknown items are dropped and reported, default-on
    /// items the user has neither placed nor removed are appended to their bar.
    pub fn resolve(&self, active: &ActiveContributions) -> Resolved {
        let mut out = Resolved::default();
        let mut seen: HashSet<&ItemRef> = HashSet::new();
        for bar in Bar::ALL {
            for r in self.bar(bar) {
                match active.item(r) {
                    Some(i) if i.value.bar == bar && seen.insert(r) => {
                        out.layout.bar_mut(bar).push(r.clone());
                    }
                    _ => out.dropped.push((bar, r.clone())),
                }
            }
        }
        let removed: HashSet<&ItemRef> = self.removed.iter().collect();
        for bar in Bar::ALL {
            for i in active.bar_items(bar).iter().filter(|i| i.value.default_on) {
                let r = ItemRef {
                    owner: i.owner.clone(),
                    item: i.value.id.clone(),
                };
                // What does not fit stays out (an overfull bar could not be edited or saved).
                if !seen.contains(&r)
                    && !removed.contains(&r)
                    && out.layout.bar(bar).len() < MAX_PER_BAR
                {
                    out.layout.bar_mut(bar).push(r.clone());
                    out.appended.push((bar, r));
                }
            }
        }
        out.layout.removed = self.removed.clone();
        out
    }

    /// Puts `r` into `bar` at `at` (clamped), moving it when it is there already: a drag from the
    /// list into a bar. The item must exist and belong to that bar.
    pub fn insert(
        &mut self,
        active: &ActiveContributions,
        bar: Bar,
        r: ItemRef,
        at: usize,
    ) -> Result<(), BarError> {
        match active.item(&r) {
            None => return Err(BarError::Unknown(r)),
            Some(i) if i.value.bar != bar => return Err(BarError::WrongBar(r)),
            Some(_) => {}
        }
        let list = self.bar_mut(bar);
        list.retain(|x| x != &r);
        if list.len() >= MAX_PER_BAR {
            return Err(BarError::TooMany);
        }
        list.insert(at.min(list.len()), r.clone());
        self.removed.retain(|x| x != &r);
        Ok(())
    }

    /// Moves the item at `from` to `to` inside a bar: a drag within the bar.
    pub fn move_item(&mut self, bar: Bar, from: usize, to: usize) -> Result<(), BarError> {
        let list = self.bar_mut(bar);
        if from >= list.len() {
            return Err(BarError::Index(from));
        }
        if to >= list.len() {
            return Err(BarError::Index(to));
        }
        let r = list.remove(from);
        list.insert(to, r);
        Ok(())
    }

    /// Takes the item at `index` out of the bar: a drag out. It stays out, also when it is default-on.
    pub fn remove(&mut self, bar: Bar, index: usize) -> Result<ItemRef, BarError> {
        if index >= self.bar(bar).len() {
            return Err(BarError::Index(index));
        }
        if self.removed.len() >= MAX_REMOVED {
            return Err(BarError::TooMany);
        }
        let r = self.bar_mut(bar).remove(index);
        if !self.removed.contains(&r) {
            self.removed.push(r.clone());
        }
        Ok(r)
    }

    /// Back to the defaults of the modules.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Ids valid, sizes within bounds, no item twice, no item both placed and removed.
    pub fn validate(&self) -> Result<(), BarError> {
        let bad = |m: &str| Err(BarError::Invalid(m.to_owned()));
        let mut seen: HashSet<&ItemRef> = HashSet::new();
        for bar in Bar::ALL {
            if self.bar(bar).len() > MAX_PER_BAR {
                return bad("too many items in a bar");
            }
            for r in self.bar(bar) {
                if !valid_id(r.owner.as_str()) || !valid_id(&r.item) {
                    return bad("not a valid id");
                }
                if !seen.insert(r) {
                    return bad("an item twice");
                }
            }
        }
        if self.removed.len() > MAX_REMOVED {
            return bad("too many removed items");
        }
        for r in &self.removed {
            if !valid_id(r.owner.as_str()) || !valid_id(&r.item) {
                return bad("not a valid id");
            }
            if seen.contains(r) {
                return bad("an item both placed and removed");
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> String {
        #[derive(Serialize)]
        struct Out<'a> {
            format: u32,
            #[serde(flatten)]
            layout: &'a BarLayout,
        }
        serde_json::to_string_pretty(&Out {
            format: FORMAT,
            layout: self,
        })
        .unwrap_or_default()
    }

    pub fn from_json(s: &str) -> Result<BarLayout, BarError> {
        if s.len() > MAX_JSON {
            return Err(BarError::Json("file too big".into()));
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct In {
            format: u32,
            top: Vec<ItemRef>,
            pane_header: Vec<ItemRef>,
            pane_footer: Vec<ItemRef>,
            status: Vec<ItemRef>,
            #[serde(default)]
            removed: Vec<ItemRef>,
        }
        let i: In = serde_json::from_str(s).map_err(|e| BarError::Json(e.to_string()))?;
        if i.format != FORMAT {
            return Err(BarError::Json(format!(
                "format {} is not {FORMAT}",
                i.format
            )));
        }
        let l = BarLayout {
            top: i.top,
            pane_header: i.pane_header,
            pane_footer: i.pane_footer,
            status: i.status,
            removed: i.removed,
        };
        l.validate()?;
        Ok(l)
    }
}
