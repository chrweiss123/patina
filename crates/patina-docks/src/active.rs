// SPDX-License-Identifier: GPL-3.0-or-later
//! What the enabled modules add, merged in a fixed order, and the diff between two states.

use crate::bars::ItemRef;
use crate::contrib::{
    Bar, BarItem, Contributions, DockPoint, HoverCard, MarkRule, MenuItem, PaneType, SidebarView,
};
use crate::validate::binding_key;
use crate::{Binding, Command, Section};
use patina_ids::ModuleId;
use patina_when::Context;
use std::collections::BTreeSet;

/// A contribution with the module that adds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Owned<T> {
    pub owner: ModuleId,
    pub value: T,
}

/// The identity of one contribution, for diffs: the dock point, the owner and the id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContribKey {
    pub point: DockPoint,
    pub owner: ModuleId,
    pub id: String,
}

/// What changed between two states: ids that appeared and ids that went away.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveDiff {
    pub added: Vec<ContribKey>,
    pub removed: Vec<ContribKey>,
}

impl ActiveDiff {
    pub fn between(old: &BTreeSet<ContribKey>, new: &BTreeSet<ContribKey>) -> Self {
        Self {
            added: new.difference(old).cloned().collect(),
            removed: old.difference(new).cloned().collect(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

/// The contributions of the enabled modules. Order is fixed: modules by id, each in the order it
/// declared; bar items by `(order, owner, id)`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActiveContributions {
    pub views: Vec<Owned<SidebarView>>,
    pub pane_types: Vec<Owned<PaneType>>,
    pub header_items: Vec<Owned<BarItem>>,
    pub footer_items: Vec<Owned<BarItem>>,
    pub marks: Vec<Owned<MarkRule>>,
    pub hovers: Vec<Owned<HoverCard>>,
    pub menu: Vec<Owned<MenuItem>>,
    pub commands: Vec<Owned<Command>>,
    pub bindings: Vec<Owned<Binding>>,
    pub top_items: Vec<Owned<BarItem>>,
    pub status_items: Vec<Owned<BarItem>>,
    pub settings: Vec<Owned<Section>>,
    /// Dock points a plugin asked for and was not allowed (for the modules page).
    pub denied: Vec<(ModuleId, DockPoint)>,
}

fn own<T: Clone>(owner: &ModuleId, list: &[T]) -> Vec<Owned<T>> {
    list.iter()
        .cloned()
        .map(|value| Owned {
            owner: owner.clone(),
            value,
        })
        .collect()
}

impl ActiveContributions {
    /// Merges the contributions of the given modules (any input order).
    pub fn build<'a>(parts: impl IntoIterator<Item = (&'a ModuleId, &'a Contributions)>) -> Self {
        let mut parts: Vec<_> = parts.into_iter().collect();
        parts.sort_by(|a, b| a.0.cmp(b.0));
        let mut a = Self::default();
        for (o, c) in parts {
            a.views.extend(own(o, &c.views));
            a.pane_types.extend(own(o, &c.pane_types));
            a.header_items.extend(own(o, &c.header_items));
            a.footer_items.extend(own(o, &c.footer_items));
            a.marks.extend(own(o, &c.marks));
            a.hovers.extend(own(o, &c.hovers));
            a.menu.extend(own(o, &c.menu));
            a.commands.extend(own(o, &c.commands));
            a.bindings.extend(own(o, &c.bindings));
            a.top_items.extend(own(o, &c.top_items));
            a.status_items.extend(own(o, &c.status_items));
            a.settings.extend(own(o, &c.settings));
        }
        for list in [
            &mut a.header_items,
            &mut a.footer_items,
            &mut a.top_items,
            &mut a.status_items,
        ] {
            list.sort_by(|x, y| {
                (x.value.order, &x.owner, &x.value.id).cmp(&(y.value.order, &y.owner, &y.value.id))
            });
        }
        a.settings.sort_by_key(|s| s.value.order); // stable: ties keep the owner order
        a
    }

    pub fn bar_items(&self, bar: Bar) -> &[Owned<BarItem>] {
        match bar {
            Bar::PaneHeader => &self.header_items,
            Bar::PaneFooter => &self.footer_items,
            Bar::TopBar => &self.top_items,
            Bar::StatusBar => &self.status_items,
        }
    }

    /// The bar item an `ItemRef` names, in any bar.
    pub fn item(&self, r: &ItemRef) -> Option<&Owned<BarItem>> {
        Bar::ALL
            .into_iter()
            .flat_map(|b| self.bar_items(b))
            .find(|i| i.owner == r.owner && i.value.id == r.item)
    }

    /// The items of `bar` to draw now, in the user's order, where `applies` holds.
    pub fn visible_items<'a>(
        &'a self,
        bar: Bar,
        layout: &crate::BarLayout,
        ctx: &Context,
    ) -> Vec<&'a Owned<BarItem>> {
        layout
            .resolve(self)
            .layout
            .bar(bar)
            .iter()
            .filter_map(|r| self.item(r))
            .filter(|i| i.value.applies.eval(ctx))
            .collect()
    }

    /// The identity of every contribution, for [`ActiveDiff::between`].
    pub fn keys(&self) -> BTreeSet<ContribKey> {
        let mut k = BTreeSet::new();
        fn add<T>(
            k: &mut BTreeSet<ContribKey>,
            p: DockPoint,
            l: &[Owned<T>],
            id: impl Fn(&T) -> String,
        ) {
            k.extend(l.iter().map(|o| ContribKey {
                point: p,
                owner: o.owner.clone(),
                id: id(&o.value),
            }));
        }
        add(&mut k, DockPoint::Sidebar, &self.views, |v| v.id.0.clone());
        add(&mut k, DockPoint::Pane, &self.pane_types, |v| {
            v.kind.0.clone()
        });
        add(&mut k, DockPoint::PaneHeader, &self.header_items, |v| {
            v.id.clone()
        });
        add(&mut k, DockPoint::PaneFooter, &self.footer_items, |v| {
            v.id.clone()
        });
        add(&mut k, DockPoint::Mark, &self.marks, |v| v.id.clone());
        add(&mut k, DockPoint::Hover, &self.hovers, |v| v.id.clone());
        add(&mut k, DockPoint::Menu, &self.menu, |v| v.id.clone());
        add(&mut k, DockPoint::Command, &self.commands, |v| {
            v.id.0.clone()
        });
        add(&mut k, DockPoint::Command, &self.bindings, binding_key);
        add(&mut k, DockPoint::TopBar, &self.top_items, |v| v.id.clone());
        add(&mut k, DockPoint::StatusBar, &self.status_items, |v| {
            v.id.clone()
        });
        add(&mut k, DockPoint::Settings, &self.settings, |v| {
            v.id.clone()
        });
        k
    }
}
