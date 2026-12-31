// SPDX-License-Identifier: GPL-3.0-or-later
//! The bar items of the built-in features: what the head bar, the pane header and footer and the
//! status bar show of Patina itself, as data. Every item has an owner (the module whose switch
//! removes it, or `core`), a bar, a place in the default order and whether it is on by default;
//! the defaults reproduce the look before customise mode existed. The window draws an item by its
//! [`Core`] key; what it looks like stays in the code that always drew it.
//!
//! Plugins add items through the dock points (`ActiveContributions`); these are the ones of the
//! built-in modules, merged into the same lists by [`add_to`].

use patina_docks::{ActiveContributions, Bar, BarItem, ItemContent, ItemRef, Owned};
use patina_ids::{ModuleId, MsgRef, ViewId};
use patina_when::When;

/// What a built-in item is, for the code that draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Core {
    // head bar
    Tunnels,
    Automatic,
    Search,
    Meter,
    Presentation,
    Broadcast,
    Clock,
    // pane header
    UserHost,
    Git,
    HostBadges,
    HostNote,
    // pane footer
    PaneSize,
    // status bar
    BroadcastTargets,
    TunnelsRunning,
    SecretsState,
    ClockStatus,
    /// The AI agent's panic button (only while the agent is active).
    AiAgent,
}

struct Def {
    owner: &'static str,
    id: &'static str,
    bar: Bar,
    /// The title in English (a key of the i18n tables).
    title: &'static str,
    default_on: bool,
    order: i32,
    core: Core,
}

const fn def(
    owner: &'static str,
    id: &'static str,
    bar: Bar,
    title: &'static str,
    default_on: bool,
    order: i32,
    core: Core,
) -> Def {
    Def {
        owner,
        id,
        bar,
        title,
        default_on,
        order,
        core,
    }
}

// The head bar's orders: tunnels and automatic stand before the plugins' items (order 0 and up),
// the search button, the meter and the two buttons after them, as the bar always drew them.
const ITEMS: &[Def] = &[
    def(
        "tunnels",
        "pill",
        Bar::TopBar,
        "Tunnels",
        true,
        -300,
        Core::Tunnels,
    ),
    def(
        "core",
        "automatic",
        Bar::TopBar,
        "Automatic rules",
        true,
        -200,
        Core::Automatic,
    ),
    def(
        "core",
        "search",
        Bar::TopBar,
        "Search",
        true,
        100,
        Core::Search,
    ),
    def(
        "core",
        "meter",
        Bar::TopBar,
        "CPU / RAM / network",
        true,
        200,
        Core::Meter,
    ),
    def(
        "presentation",
        "button",
        Bar::TopBar,
        "Presentation mode",
        true,
        300,
        Core::Presentation,
    ),
    def(
        "broadcast",
        "button",
        Bar::TopBar,
        "Broadcast",
        true,
        400,
        Core::Broadcast,
    ),
    def(
        "core",
        "clock",
        Bar::TopBar,
        "Clock",
        false,
        150,
        Core::Clock,
    ),
    def(
        "core",
        "user-host",
        Bar::PaneHeader,
        "User and host",
        true,
        100,
        Core::UserHost,
    ),
    def("core", "git", Bar::PaneHeader, "Git", true, 200, Core::Git),
    def(
        "core",
        "host-badges",
        Bar::PaneHeader,
        "Host badges",
        true,
        300,
        Core::HostBadges,
    ),
    def(
        "core",
        "host-note",
        Bar::PaneHeader,
        "Host note",
        true,
        400,
        Core::HostNote,
    ),
    def(
        "core",
        "pane-size",
        Bar::PaneFooter,
        "Pane size",
        false,
        100,
        Core::PaneSize,
    ),
    def(
        "broadcast",
        "targets",
        Bar::StatusBar,
        "Broadcast targets",
        false,
        100,
        Core::BroadcastTargets,
    ),
    def(
        "tunnels",
        "running",
        Bar::StatusBar,
        "Tunnels running",
        false,
        200,
        Core::TunnelsRunning,
    ),
    def(
        "secrets",
        "state",
        Bar::StatusBar,
        "Secrets state",
        false,
        300,
        Core::SecretsState,
    ),
    def(
        "ai",
        "agent",
        Bar::StatusBar,
        "AI agent",
        true,
        50,
        Core::AiAgent,
    ),
    def(
        "core",
        "clock-status",
        Bar::StatusBar,
        "Clock",
        false,
        400,
        Core::ClockStatus,
    ),
];

/// The built-in item `owner:item`, if it is one.
pub fn core_of(owner: &str, item: &str) -> Option<Core> {
    ITEMS
        .iter()
        .find(|d| d.owner == owner && d.id == item)
        .map(|d| d.core)
}

/// The English title of a built-in item (a key of the i18n tables).
pub fn title_of(owner: &str, item: &str) -> Option<&'static str> {
    ITEMS
        .iter()
        .find(|d| d.owner == owner && d.id == item)
        .map(|d| d.title)
}

/// The key of a built-in item, as the layout names it.
pub fn item_ref(core: Core) -> ItemRef {
    let d = ITEMS
        .iter()
        .find(|d| d.core == core)
        .expect("every Core has a definition");
    ItemRef {
        owner: ModuleId(d.owner.to_owned()),
        item: d.id.to_owned(),
    }
}

/// Puts the items of the built-in modules into `active`: those of `core` and of the modules for
/// which `enabled` says yes. The lists keep their order `(order, owner, id)`.
pub fn add_to(active: &mut ActiveContributions, enabled: impl Fn(&str) -> bool) {
    for d in ITEMS
        .iter()
        .filter(|d| d.owner == "core" || enabled(d.owner))
    {
        let owned = Owned {
            owner: ModuleId(d.owner.to_owned()),
            value: BarItem {
                id: d.id.to_owned(),
                bar: d.bar,
                title: MsgRef::new(d.title),
                applies: When::always(),
                default_on: d.default_on,
                order: d.order,
                // Drawn by the window itself: the view id only names it.
                content: ItemContent::View(ViewId(format!("{}.{}", d.owner, d.id))),
            },
        };
        let list = match d.bar {
            Bar::TopBar => &mut active.top_items,
            Bar::PaneHeader => &mut active.header_items,
            Bar::PaneFooter => &mut active.footer_items,
            Bar::StatusBar => &mut active.status_items,
        };
        list.push(owned);
    }
    for list in [
        &mut active.top_items,
        &mut active.header_items,
        &mut active.footer_items,
        &mut active.status_items,
    ] {
        list.sort_by(|x, y| {
            (x.value.order, &x.owner, &x.value.id).cmp(&(y.value.order, &y.owner, &y.value.id))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_valid_unique_and_findable() {
        let mut seen = std::collections::HashSet::new();
        for d in ITEMS {
            assert!(patina_ids::valid_id(d.owner) && patina_ids::valid_id(d.id));
            assert!(seen.insert((d.owner, d.id)), "{}:{} twice", d.owner, d.id);
            assert_eq!(core_of(d.owner, d.id), Some(d.core));
            assert_eq!(item_ref(d.core).item, d.id);
        }
    }

    #[test]
    fn an_item_of_a_module_that_is_off_is_not_added() {
        let mut on = ActiveContributions::default();
        add_to(&mut on, |_| true);
        let mut off = ActiveContributions::default();
        add_to(&mut off, |owner| owner != "broadcast");
        let has = |a: &ActiveContributions, o: &str| {
            Bar::ALL
                .into_iter()
                .flat_map(|b| a.bar_items(b))
                .any(|i| i.owner.as_str() == o)
        };
        assert!(has(&on, "broadcast") && !has(&off, "broadcast"));
        assert!(has(&off, "core"), "core items never go");
    }
}
