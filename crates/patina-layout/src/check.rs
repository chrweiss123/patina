// SPDX-License-Identifier: GPL-3.0-or-later
//! The strict check of a layout (`validate`) and its JSON form.

use std::collections::HashSet;

use patina_ids::{valid_id, PaneId, TabId};
use serde_json::Value;

use crate::model::*;
use crate::FORMAT;

fn bad<T>(what: impl Into<String>) -> Result<T, LayoutError> {
    Err(LayoutError::Invalid(what.into()))
}

/// What is counted over all pages of a window.
#[derive(Default)]
struct Seen {
    panes: HashSet<PaneId>,
    nodes: usize,
    state_bytes: usize,
}

impl Seen {
    fn node(&mut self, n: &Node, depth: usize) -> Result<(), LayoutError> {
        if depth > MAX_DEPTH {
            return Err(LayoutError::TooDeep);
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(LayoutError::TooMany("nodes"));
        }
        match n {
            Node::Leaf(l) => {
                if l.id.0 == u64::MAX {
                    return bad("pane id out of range");
                }
                if !self.panes.insert(l.id) {
                    return Err(LayoutError::DuplicatePane(l.id));
                }
                if !valid_id(l.kind.as_str()) {
                    return Err(LayoutError::BadId(l.kind.0.clone()));
                }
                if !l.state.is_null() {
                    let len = serde_json::to_string(&l.state).map_or(usize::MAX, |s| s.len());
                    if len > MAX_STATE_BYTES {
                        return Err(LayoutError::TooLarge("a pane state"));
                    }
                    self.state_bytes += len;
                    if self.state_bytes > MAX_TOTAL_STATE_BYTES {
                        return Err(LayoutError::TooLarge("the pane states"));
                    }
                }
            }
            Node::Split { parts, .. } => {
                if parts.len() < 2 {
                    return bad("a split needs two parts");
                }
                let mut sum = 0.0f32;
                for p in parts {
                    if !(p.weight.is_finite() && p.weight > 0.0 && p.weight <= MAX_WEIGHT) {
                        return Err(LayoutError::BadNumber);
                    }
                    sum += p.weight;
                }
                if !sum.is_finite() {
                    return Err(LayoutError::BadNumber);
                }
                for p in parts {
                    self.node(&p.node, depth + 1)?;
                }
            }
            Node::Stack { items, active } => {
                if items.is_empty() {
                    return bad("an empty stack");
                }
                if *active >= items.len() {
                    return bad("stack active out of range");
                }
                for i in items {
                    self.node(i, depth + 1)?;
                }
            }
        }
        Ok(())
    }
}

fn page(p: &Page, seen: &mut Seen) -> Result<(), LayoutError> {
    if let Some(t) = &p.title {
        if t.len() > MAX_TITLE_BYTES || t.chars().any(char::is_control) {
            return bad("page title");
        }
    }
    seen.node(&p.root, 1)?;
    if !p.contains(p.focus) {
        return Err(LayoutError::NoSuchPane(p.focus));
    }
    if let Some(z) = p.zoom {
        if !p.contains(z) {
            return Err(LayoutError::NoSuchPane(z));
        }
    }
    Ok(())
}

fn dock(d: &Dock, seen: &mut HashSet<patina_ids::ViewId>) -> Result<(), LayoutError> {
    if !(d.width.is_finite() && (MIN_DOCK_WIDTH..=MAX_DOCK_WIDTH).contains(&d.width)) {
        return Err(LayoutError::BadNumber);
    }
    if d.views.len() > MAX_DOCK_VIEWS {
        return Err(LayoutError::TooMany("dock views"));
    }
    if d.active >= d.views.len().max(1) {
        return bad("dock active out of range");
    }
    for v in &d.views {
        if !valid_id(v.as_str()) {
            return Err(LayoutError::BadId(v.0.clone()));
        }
        if !seen.insert(v.clone()) {
            return Err(LayoutError::DuplicateView(v.clone()));
        }
    }
    Ok(())
}

impl Page {
    /// Checks the page alone (ids unique, weights, limits, focus and zoom inside).
    pub fn validate(&self) -> Result<(), LayoutError> {
        page(self, &mut Seen::default())
    }

    /// The page as JSON with `{"format":1}`, for a saved layout of one tab.
    pub fn to_json(&self) -> String {
        to_json(self)
    }

    /// Reads a page, strictly: a layout of a tab that is not valid is refused as a whole.
    /// Weights outside the share limits are put right (see `MIN_SHARE`).
    pub fn from_json(s: &str) -> Result<Page, LayoutError> {
        let mut p: Page = from_json(s)?;
        p.validate()?;
        crate::ops::normalize(&mut p.root);
        Ok(p)
    }
}

impl Window {
    /// The whole window as JSON with `{"format":1}`.
    pub fn to_json(&self) -> String {
        to_json(self)
    }

    /// Reads a window, strictly: nothing is repaired but the counters (`next_pane`, `next_tab`
    /// are raised above every id) and the weights (see `MIN_SHARE`).
    pub fn from_json(s: &str) -> Result<Window, LayoutError> {
        let mut w: Window = from_json(s)?;
        w.raise_counters();
        w.validate()?;
        for p in &mut w.pages {
            crate::ops::normalize(&mut p.root);
        }
        Ok(w)
    }

    /// Checks every rule: pages and tree within the limits, pane, page and view ids unique,
    /// ids valid, weights finite and positive, stack, dock and window `active` in range,
    /// focus and zoom inside their page, counters above all ids, `state` within its limit.
    pub fn validate(&self) -> Result<(), LayoutError> {
        if self.pages.is_empty() {
            return bad("no page");
        }
        if self.pages.len() > MAX_PAGES {
            return Err(LayoutError::TooMany("pages"));
        }
        if self.active >= self.pages.len() {
            return bad("active page out of range");
        }
        let mut seen = Seen::default();
        let mut tabs = HashSet::new();
        for p in &self.pages {
            if p.id.0 == u64::MAX {
                return bad("page id out of range");
            }
            if !tabs.insert(p.id) {
                return Err(LayoutError::DuplicatePage(p.id));
            }
            page(p, &mut seen)?;
        }
        let mut views = HashSet::new();
        dock(&self.left, &mut views)?;
        dock(&self.right, &mut views)?;
        if self.pages.iter().any(|p| p.id.0 >= self.next_tab)
            || seen.panes.iter().any(|id| id.0 >= self.next_pane)
        {
            return bad("a counter is not above all ids");
        }
        Ok(())
    }

    /// Raises the counters above every id (a hand-written file may lack them).
    pub(crate) fn raise_counters(&mut self) {
        let max_pane = self
            .pages
            .iter()
            .flat_map(|p| p.root.leaves())
            .map(|l| l.id.0.saturating_add(1))
            .max()
            .unwrap_or(1);
        self.next_pane = self.next_pane.max(max_pane).max(1);
        let max_tab = self
            .pages
            .iter()
            .map(|p| p.id.0.saturating_add(1))
            .max()
            .unwrap_or(1);
        self.next_tab = self.next_tab.max(max_tab).max(1);
    }

    /// The tab page with this id.
    pub fn page(&self, id: TabId) -> Option<&Page> {
        self.pages.iter().find(|p| p.id == id)
    }
}

fn to_json<T: serde::Serialize>(v: &T) -> String {
    let mut value = serde_json::to_value(v).unwrap_or(Value::Null);
    if let Value::Object(map) = &mut value {
        map.insert("format".to_owned(), Value::from(FORMAT));
    }
    value.to_string()
}

/// Size, JSON syntax (serde_json refuses nesting beyond 128 levels), format number, shape.
fn from_json<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, LayoutError> {
    if s.len() > MAX_JSON_BYTES {
        return Err(LayoutError::TooLarge("the layout file"));
    }
    let mut value: Value = serde_json::from_str(s).map_err(|e| LayoutError::Json(e.to_string()))?;
    let Value::Object(map) = &mut value else {
        return Err(LayoutError::Json("not an object".to_owned()));
    };
    match map.remove("format") {
        Some(Value::Number(n)) if n.as_u64() == Some(u64::from(FORMAT)) => {}
        Some(Value::Number(n)) => return Err(LayoutError::Format(n.as_u64().unwrap_or(0))),
        _ => return Err(LayoutError::Json("no format number".to_owned())),
    }
    serde_json::from_value(value).map_err(|e| LayoutError::Json(e.to_string()))
}
