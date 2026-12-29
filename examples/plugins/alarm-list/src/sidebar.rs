// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sidebar "alarms" as a layout tree of plugin API 5: a header row, a tile per severity, a
//! toolbar (search and filter set), the active filters as chips, and a keyed list of the alarms
//! whose items unfold their fields and buttons in place. Patina builds only the items in view,
//! keeps the open items and the scroll position by key, and counts the ages up by itself.
//!
//! After the first tree the plugin sends only what changed ([`answer`]): the header, the tiles
//! and the chips replaced, the list's items upserted, removed and reordered. For that it keeps
//! the keys of the items it sent and a fingerprint of each in the store ([`crate::SENT`]); an
//! `open` always sends the whole tree.
//!
//! The tree (ids in brackets):
//!
//! ```text
//! column
//! ├─ column [head]    row: "34 of 1,840 · updated 12 s", refresh, settings; error line
//! ├─ row [tiles]      five tiles, emergency to info (info dimmed)
//! ├─ row [toolbar]    input [search] (fill), select [set] (content)
//! ├─ row [chips]      chips [f-sev] [f-age] [f-rule-N] ✕, chip [add-filter] dashed, spacer,
//! │                   select [group]
//! └─ list [alarms]    item = row: badge "4 · Critical" (fixed width), column: host check · state
//!                     / message (one line), since
//!                     expand = grid of 3: team, assignee, escalated to, monitoring, site, since;
//!                     row (wrap): connect (primary), insert-host, insert-message, command, copy
//! ```

use std::collections::{BTreeMap, BTreeSet};

use patina_plugin_sdk::layout::{Choice, Item, List, Node, Span, Update, Width};
use patina_plugin_sdk::panel::Color;
use patina_plugin_sdk::Response;
use serde::{Deserialize, Serialize};

use crate::alarms::{Alarm, Cache, Severity};
use crate::filters::FilterSet;
use crate::t;
use crate::view::{self, Context};

/// The ids of the tree.
pub const HEAD: &str = "head";
pub const TILES: &str = "tiles";
pub const CHIPS: &str = "chips";
pub const LIST: &str = "alarms";
pub const REFRESH: &str = "refresh";
pub const SETTINGS: &str = "settings";
pub const SEARCH: &str = "search";
pub const SET: &str = "set";
pub const GROUP: &str = "group";
pub const ADD_FILTER: &str = "add-filter";
pub const CHIP_SEVERITY: &str = "f-sev";
pub const CHIP_AGE: &str = "f-age";
/// `f-rule-0`, `f-rule-1`, …: the rules of the filter set that are on.
pub const CHIP_RULE: &str = "f-rule-";
/// The buttons of an open item (the same ids in every item: the events name the item).
pub const CONNECT: &str = "connect";
pub const INSERT_HOST: &str = "insert-host";
pub const INSERT_MESSAGE: &str = "insert-message";
pub const COMMAND: &str = "command";
pub const COPY: &str = "copy";

/// The most items the list shows: every item is about 35 nodes, and Patina takes 100,000 nodes
/// per tree. More alarms than this: the worst ones, and a line that says so.
pub const MAX_SHOWN: usize = 2_000;
/// More changed items than this (or than half the list): the whole tree is simpler.
const MAX_UPSERTS: usize = 500;

/// The user's choices in the sidebar, kept in the store ([`crate::VIEW`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewState {
    /// The text of the search field.
    #[serde(default)]
    pub search: String,
    /// `true`: all alarms, the saved filters off ("Set: All alarms").
    #[serde(default)]
    pub all: bool,
    #[serde(default)]
    pub group: Group,
}

/// How the list is grouped: the items of one group come together, worst and newest first in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    #[default]
    Severity,
    Team,
    Site,
    /// Newest first.
    None,
}

impl Group {
    const ALL: [Group; 4] = [Group::Severity, Group::Team, Group::Site, Group::None];

    fn id(self) -> &'static str {
        match self {
            Group::Severity => "severity",
            Group::Team => "team",
            Group::Site => "site",
            Group::None => "none",
        }
    }

    pub fn of(id: &str) -> Option<Self> {
        Group::ALL.into_iter().find(|group| group.id() == id)
    }

    fn label(self, german: bool) -> &'static str {
        match self {
            Group::Severity => t(german, "Severity", "Schwere"),
            Group::Team => "Team",
            Group::Site => t(german, "Site", "Standort"),
            Group::None => t(german, "None", "Keine"),
        }
    }
}

impl ViewState {
    /// The filters in force: the saved ones, or none for "All alarms".
    pub fn filters(&self, saved: &FilterSet) -> FilterSet {
        if self.all {
            FilterSet::default()
        } else {
            saved.clone()
        }
    }
}

/// What the plugin sent last: the keys of the list in order, and a fingerprint of each item.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub items: Vec<(String, u64)>,
}

/// The alarms the list shows: those the filters let through and the search finds, in the order
/// of the grouping; at most [`MAX_SHOWN`].
pub fn listed<'a>(
    cache: &'a Cache,
    filters: &FilterSet,
    view: &ViewState,
    now: u64,
) -> Vec<&'a Alarm> {
    let needle = view.search.trim().to_lowercase();
    let mut alarms: Vec<&Alarm> = view::shown(&cache.alarms, filters, now)
        .into_iter()
        .filter(|alarm| needle.is_empty() || found(alarm, &needle))
        .collect();
    // `shown` is worst and newest first; a stable sort keeps that inside a group.
    match view.group {
        Group::Severity => {}
        Group::Team => alarms.sort_by(|a, b| a.team.cmp(&b.team)),
        Group::Site => alarms.sort_by(|a, b| a.site.cmp(&b.site)),
        Group::None => alarms.sort_by(|a, b| b.since.cmp(&a.since)),
    }
    alarms
}

fn found(alarm: &Alarm, needle: &str) -> bool {
    [
        &alarm.host,
        &alarm.source,
        &alarm.text,
        &alarm.team,
        &alarm.site,
    ]
    .iter()
    .any(|field| field.to_lowercase().contains(needle))
}

/// The answer for the sidebar: the whole tree when `sent` is `None` (an `open`) or when much
/// changed, else an update of the header, the tiles, the chips and the list. Gives back what
/// was sent, for the store.
pub fn answer(
    cache: &Cache,
    saved: &FilterSet,
    view: &ViewState,
    cx: &Context<'_>,
    sent: Option<&Sent>,
) -> (Response, Sent) {
    let filters = view.filters(saved);
    let alarms = listed(cache, &filters, view, cx.now);
    let shown = alarms.len();
    let items: Vec<Item> = alarms
        .iter()
        .take(MAX_SHOWN)
        .map(|alarm| item(alarm, cx))
        .collect();
    let now_sent = Sent {
        items: items
            .iter()
            .map(|item| (item.key.clone(), fingerprint(item)))
            .collect(),
    };
    let head = head(cache, shown, cx);
    let tiles = tiles(&alarms, cx.german);
    let chips = chips(saved, view, cx.german);
    if let Some(update) = sent.and_then(|sent| list_update(LIST, sent, &items, &now_sent)) {
        let mut ops = vec![
            Update::replace(head),
            Update::replace(tiles),
            Update::replace(chips),
        ];
        ops.extend(update);
        return (Response::update(ops), now_sent);
    }
    let german = cx.german;
    let list = List::new(LIST)
        .item_height(56)
        .spacing(6)
        .empty(t(german, "No alarms.", "Keine Alarme."))
        .items(items);
    let tree = Node::column([
        head,
        tiles,
        toolbar(saved, view, german),
        chips,
        list.into(),
    ])
    .spacing(10);
    (Response::layout(tree), now_sent)
}

/// Title, counts, the age of the list, the buttons; below it what went wrong, if anything.
fn head(cache: &Cache, shown: usize, cx: &Context<'_>) -> Node {
    let german = cx.german;
    let mut meta = vec![Node::text(&format!(
        "{} {} {}",
        thousands(shown, german),
        t(german, "of", "von"),
        thousands(cache.alarms.len(), german)
    ))
    .dim()];
    if cache.fetched_ms > 0 {
        meta.push(
            Node::since((cache.fetched_ms / 1000) as i64)
                .prefix(t(german, "· updated ", "· aktualisiert vor "))
                .dim(),
        );
    } else {
        meta.push(Node::text(t(german, "· not fetched yet", "· noch nicht abgerufen")).dim());
    }
    // No title of its own: the sidebar's (and the pane's) header shows the panel's title.
    let row = Node::row(
        [
            meta,
            vec![
                Node::spacer().width(Width::Fill),
                Node::icon_button(REFRESH, "refresh"),
                Node::icon_button(SETTINGS, "gear"),
            ],
        ]
        .concat(),
    )
    .spacing(6);
    let mut lines = vec![row];
    if let Some(error) = &cache.error {
        lines.push(
            Node::text(&format!(
                "{}: {error}",
                t(german, "Last fetch failed", "Letzter Abruf fehlgeschlagen")
            ))
            .color(Color::Warning)
            .small(),
        );
    }
    if shown > MAX_SHOWN {
        lines.push(
            Node::text(&format!(
                "{} {}",
                t(german, "Showing the worst", "Gezeigt: die schlimmsten"),
                thousands(MAX_SHOWN, german)
            ))
            .dim()
            .small(),
        );
    }
    Node::column(lines).spacing(4).id(HEAD)
}

/// A tile per severity with the count of the listed alarms; the lowest one dimmed.
fn tiles(alarms: &[&Alarm], german: bool) -> Node {
    Node::row(Severity::ALL.map(|level| {
        let count = alarms
            .iter()
            .filter(|alarm| alarm.severity == level)
            .count();
        let tile = Node::tile(
            level.label(german),
            &thousands(count, german),
            view::color(level),
        )
        .width(Width::Fill);
        if level == Severity::Info {
            tile.dim()
        } else {
            tile
        }
    }))
    .spacing(6)
    .id(TILES)
}

/// The search field and the filter set.
fn toolbar(saved: &FilterSet, view: &ViewState, german: bool) -> Node {
    let mine = if saved.name.is_empty() {
        t(german, "My filters", "Meine Filter").to_owned()
    } else {
        saved.name.clone()
    };
    let set = t(german, "Set", "Set");
    Node::row([
        Node::input(SEARCH)
            .placeholder(t(
                german,
                "Search host, message or check …",
                "Host, Meldung oder Check suchen …",
            ))
            .icon_name("search")
            .value(&view.search)
            .width(Width::Fill),
        Node::select(
            SET,
            [
                Choice::new("mine", &format!("{set}: {mine}")),
                Choice::new(
                    "all",
                    &format!("{set}: {}", t(german, "All alarms", "Alle Alarme")),
                ),
            ],
        )
        .value(if view.all { "all" } else { "mine" })
        .width(Width::Content),
    ])
    .spacing(6)
    .id("toolbar")
}

/// The filters in force as chips with a ✕, "+ Filter", and the grouping.
fn chips(saved: &FilterSet, view: &ViewState, german: bool) -> Node {
    let mut chips = Vec::new();
    if !view.all {
        if saved.min_severity > Severity::Info {
            let level = saved.min_severity;
            chips.push(
                Node::chip(&format!(
                    "{} ≥ {} {}",
                    t(german, "Severity", "Schwere"),
                    level.number(),
                    level.label(german)
                ))
                .removable()
                .id(CHIP_SEVERITY),
            );
        }
        if saved.max_age_min > 0 {
            chips.push(
                Node::chip(&format!(
                    "{} < {} min",
                    t(german, "Age", "Alter"),
                    saved.max_age_min
                ))
                .removable()
                .id(CHIP_AGE),
            );
        }
        for (index, rule) in saved
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.enabled)
        {
            chips.push(
                Node::chip(&rule.label(german))
                    .removable()
                    .id(&format!("{CHIP_RULE}{index}")),
            );
        }
    }
    chips.push(
        Node::chip(t(german, "+ Filter", "+ Filter"))
            .dashed()
            .id(ADD_FILTER),
    );
    chips.push(Node::spacer().width(Width::Fill));
    let group = t(german, "Group", "Gruppe");
    chips.push(
        Node::select(
            GROUP,
            Group::ALL.map(|g| Choice::new(g.id(), &format!("{group}: {}", g.label(german)))),
        )
        .value(view.group.id())
        .width(Width::Content),
    );
    Node::row(chips).wrap().spacing(6).id(CHIPS)
}

/// One alarm: the badge, host, check and state, the message, the age; unfolded the fields and
/// the buttons.
pub fn item(alarm: &Alarm, cx: &Context<'_>) -> Item {
    let german = cx.german;
    let level = alarm.severity;
    let mut first = vec![
        Span::new(&alarm.host).bold(),
        Span::new(&format!("  {}", alarm.source)).dim(),
    ];
    if !alarm.state.is_empty() {
        first.push(
            Span::new(&format!("  · {}", state_label(&alarm.state, german)))
                .dim()
                .small(),
        );
    }
    let node = Node::row([
        Node::badge(
            &format!("{} · {}", level.number(), level.label(german)),
            view::color(level),
        )
        .width(Width::Px(108.0)),
        Node::column([
            Node::spans(first).ellipsis(),
            Node::text(&alarm.text).ellipsis(),
        ])
        .spacing(2)
        .width(Width::Fill),
        if alarm.since > 0 {
            Node::since(alarm.since as i64).dim().small()
        } else {
            Node::text("–").dim().small()
        },
    ])
    .align(patina_plugin_sdk::layout::Align::Start)
    .spacing(10);
    let none = t(german, "– nobody –", "– niemand –");
    let or_none = |value: &str| {
        if value.is_empty() {
            none.to_owned()
        } else {
            value.to_owned()
        }
    };
    let field = |label: &str, value: Node| {
        Node::column([Node::text(label).dim().small(), value]).spacing(2)
    };
    let since = if alarm.since > 0 {
        Node::since(alarm.since as i64)
            .prefix(&format!("{} · ", view::clock_date(alarm.since, cx.offset)))
    } else {
        Node::text("–")
    };
    let fields = Node::grid(
        3,
        [
            field("Team", Node::text(&or_none(&alarm.team))),
            field(
                t(german, "Assignee", "Zugewiesen"),
                Node::text(&or_none(&alarm.assignee)),
            ),
            field(
                t(german, "Escalated to", "Eskaliert an"),
                Node::text(&or_none(&alarm.escalated_to)),
            ),
            field("Monitoring", Node::text(&or_none(&alarm.monitoring))),
            field(
                t(german, "Site", "Standort"),
                Node::text(&or_none(&alarm.site)),
            ),
            field(t(german, "Since", "Seit"), since),
        ],
    )
    // Fewer columns where three would cut the values (a narrow sidebar).
    .min_column_width(140)
    .spacing(8);
    // Only the buttons this alarm can do: Patina refuses an answer with an invalid host.
    let mut buttons = Vec::new();
    if view::host_ok(&alarm.host) && (cx.user.is_empty() || view::user_ok(cx.user)) {
        buttons.push(Node::button(CONNECT, t(german, "Connect", "Verbinden")).primary());
    }
    buttons.push(Node::button(
        INSERT_HOST,
        t(german, "Insert host", "Host einfügen"),
    ));
    buttons.push(Node::button(
        INSERT_MESSAGE,
        t(german, "Insert message", "Meldung einfügen"),
    ));
    if view::input_line(cx.input, alarm).is_some() {
        buttons.push(Node::button(COMMAND, t(german, "Command", "Befehl")));
    }
    buttons.push(Node::button(COPY, t(german, "All fields", "Alle Felder")));
    let expand = Node::column([fields, Node::row(buttons).wrap().spacing(6)]).spacing(10);
    Item::new(&alarm.id, node).expand(expand)
}

fn state_label(state: &str, german: bool) -> String {
    match (state, german) {
        ("escalated", true) => "eskaliert".to_owned(),
        ("assigned", true) => "zugewiesen".to_owned(),
        ("acknowledged", true) => "bestätigt".to_owned(),
        _ => state.to_owned(),
    }
}

/// All fields of an alarm, one per line ("All fields" copies them).
pub fn all_fields(alarm: &Alarm, cx: &Context<'_>) -> String {
    let since = if alarm.since > 0 {
        view::clock_date(alarm.since, cx.offset)
    } else {
        String::new()
    };
    [
        ("id", alarm.id.as_str()),
        ("host", &alarm.host),
        ("severity", alarm.severity.id()),
        ("check", &alarm.source),
        ("message", &alarm.text),
        ("state", &alarm.state),
        ("team", &alarm.team),
        ("assignee", &alarm.assignee),
        ("escalated_to", &alarm.escalated_to),
        ("monitoring", &alarm.monitoring),
        ("site", &alarm.site),
        ("since", &since),
    ]
    .iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(key, value)| format!("{key}: {value}"))
    .collect::<Vec<_>>()
    .join("\n")
}

/// The list update from what was `sent` to `items` (whose fingerprints are `now`): removed
/// keys, new and changed items, and the order when it is not the one Patina arrives at by
/// itself. `None` when the whole tree is the better answer (much changed); an empty `Vec` when
/// nothing changed.
pub fn list_update(list: &str, sent: &Sent, items: &[Item], now: &Sent) -> Option<Vec<Update>> {
    let before: BTreeMap<&str, u64> = sent.items.iter().map(|(k, f)| (k.as_str(), *f)).collect();
    let keys: BTreeSet<&str> = now.items.iter().map(|(k, _)| k.as_str()).collect();
    let remove: Vec<&str> = sent
        .items
        .iter()
        .map(|(k, _)| k.as_str())
        .filter(|k| !keys.contains(k))
        .collect();
    let upsert: Vec<Item> = items
        .iter()
        .zip(&now.items)
        .filter(|(_, (key, print))| before.get(key.as_str()) != Some(print))
        .map(|(item, _)| item.clone())
        .collect();
    if upsert.len() > MAX_UPSERTS.min(items.len() / 2 + 1) {
        return None;
    }
    // What Patina has after remove and upsert: the old order without the removed keys, the new
    // keys appended.
    let mut arrives: Vec<&str> = sent
        .items
        .iter()
        .map(|(k, _)| k.as_str())
        .filter(|k| keys.contains(k))
        .collect();
    arrives.extend(
        now.items
            .iter()
            .map(|(k, _)| k.as_str())
            .filter(|k| !before.contains_key(k)),
    );
    let wanted: Vec<&str> = now.items.iter().map(|(k, _)| k.as_str()).collect();
    if remove.is_empty() && upsert.is_empty() && arrives == wanted {
        return Some(Vec::new());
    }
    let mut update = Update::list(list).remove(remove).upsert(upsert);
    if arrives != wanted {
        update = update.order(wanted);
    }
    Some(vec![update])
}

/// A fingerprint of an item's JSON (FNV-1a): the same item gives the same number.
fn fingerprint(item: &Item) -> u64 {
    let json = serde_json::to_vec(item).unwrap_or_default();
    json.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// "1,840" (German "1.840").
pub fn thousands(count: usize, german: bool) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(if german { '.' } else { ',' });
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::{cx, many};
    use serde_json::{json, Value};

    fn cache(alarms: Vec<Alarm>) -> Cache {
        Cache {
            fetched_ms: 1_767_229_200_000,
            error: None,
            alarms,
        }
    }

    /// The nodes of a tree as Patina counts them (list items and spans included).
    fn nodes(value: &Value) -> usize {
        let Some(object) = value.as_object() else {
            return 0;
        };
        let mut count = usize::from(object.contains_key("type"));
        for key in ["children", "items"] {
            for child in object
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                count += nodes(child);
            }
        }
        for key in ["child", "node", "expand"] {
            count += object.get(key).map_or(0, nodes);
        }
        count
            + object
                .get("spans")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
    }

    #[test]
    fn numbers_get_their_separators() {
        assert_eq!(thousands(0, false), "0");
        assert_eq!(thousands(999, false), "999");
        assert_eq!(thousands(1840, false), "1,840");
        assert_eq!(thousands(1_234_567, true), "1.234.567");
    }

    #[test]
    fn the_list_is_capped_below_patinas_node_limit() {
        let cache = cache(many(2600));
        let (answer, sent) = answer(
            &cache,
            &FilterSet::default(),
            &ViewState::default(),
            &cx(),
            None,
        );
        let tree = serde_json::to_value(&answer).unwrap()["layout"].clone();
        assert_eq!(sent.items.len(), MAX_SHOWN);
        let count = nodes(&tree);
        assert!(count < 100_000, "{count} nodes");
        assert!(count > MAX_SHOWN * 30, "{count} nodes: the counter counts");
        let json = serde_json::to_vec(&tree).unwrap();
        assert!(json.len() < 8 << 20, "{} bytes", json.len());
        assert_eq!(
            tree["children"][0]["children"][0]["children"][0]["text"],
            "2,600 of 2,600"
        );
        assert_eq!(
            tree["children"][0]["children"][1]["text"],
            "Showing the worst 2,000"
        );
    }

    #[test]
    fn search_group_and_set_choose_the_items() {
        let cache = cache(many(30));
        let saved = FilterSet {
            min_severity: Severity::Major,
            ..FilterSet::default()
        };
        let mut view = ViewState::default();
        let keys = |view: &ViewState| -> Vec<String> {
            listed(&cache, &view.filters(&saved), view, cx().now)
                .iter()
                .map(|alarm| alarm.id.clone())
                .collect()
        };
        assert_eq!(keys(&view).len(), 18, "emergency, critical and major");
        view.all = true;
        assert_eq!(keys(&view).len(), 30);
        view.search = "SITE-C".to_owned();
        assert_eq!(keys(&view).len(), 10);
        view.search = "host-0007".to_owned();
        assert_eq!(keys(&view), ["a-7"]);
        view.search.clear();
        view.group = Group::Team;
        let teams: Vec<String> = listed(&cache, &view.filters(&saved), &view, cx().now)
            .iter()
            .map(|alarm| alarm.team.clone())
            .collect();
        assert!(teams.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(Group::of("site"), Some(Group::Site));
        assert_eq!(Group::of("x"), None);
    }

    #[test]
    fn only_what_changed_is_sent() {
        let cx = cx();
        let saved = FilterSet::default();
        let view = ViewState::default();
        let mut alarms = many(600);
        let (first, sent) = answer(&cache(alarms.clone()), &saved, &view, &cx, None);
        assert!(first.layout.is_some() && first.update.is_none());
        // The same list again: the header, tiles and chips, no list operation.
        let (same, again) = answer(&cache(alarms.clone()), &saved, &view, &cx, Some(&sent));
        assert_eq!(again, sent);
        let ops = serde_json::to_value(same.update.unwrap()).unwrap();
        assert_eq!(
            ops.as_array()
                .unwrap()
                .iter()
                .map(|op| op["replace"]["id"].clone())
                .collect::<Vec<_>>(),
            [json!("head"), json!("tiles"), json!("chips")]
        );
        // One alarm gone, one changed, one new (an emergency: it goes first, so the order too).
        let gone = alarms.remove(10).id;
        alarms[20].text = "Changed text".to_owned();
        let changed = alarms[20].id.clone();
        let mut new = many(1).remove(0);
        new.id = "a-new".to_owned();
        // Newer than the newest emergency (a-0, raised now).
        new.since = cx.now + 10;
        alarms.push(new);
        let (update, after) = answer(&cache(alarms.clone()), &saved, &view, &cx, Some(&sent));
        assert_eq!(after.items.len(), 600);
        assert_eq!(after.items[0].0, "a-new");
        let ops = serde_json::to_value(update.update.unwrap()).unwrap();
        let list = &ops[3];
        assert_eq!(list["list"], "alarms");
        assert_eq!(list["remove"], json!([gone]));
        let upserted: Vec<&str> = list["upsert"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["key"].as_str().unwrap())
            .collect();
        assert_eq!(
            upserted,
            ["a-new", changed.as_str()],
            "in the order of the list"
        );
        assert_eq!(list["order"].as_array().unwrap().len(), 600);
        assert_eq!(list["order"][0], "a-new");
        // Patina's view of the list after the operations is the list the plugin wants.
        let mut patina: Vec<String> = sent.items.iter().map(|(k, _)| k.clone()).collect();
        patina.retain(|key| *key != gone);
        patina.push("a-new".to_owned());
        let order: Vec<String> = serde_json::from_value(list["order"].clone()).unwrap();
        let mut sorted_order = order.clone();
        sorted_order.sort();
        patina.sort();
        assert_eq!(sorted_order, patina, "order names exactly the list's keys");
        // A new alarm at the end needs no order.
        let mut old = alarms.clone();
        let mut last = many(5).remove(4);
        last.id = "a-last".to_owned();
        last.since = 1;
        old.push(last);
        let (tail, _) = answer(&cache(old), &saved, &view, &cx, Some(&after));
        let ops = serde_json::to_value(tail.update.unwrap()).unwrap();
        assert_eq!(ops[3]["upsert"][0]["key"], "a-last");
        assert!(ops[3].get("order").is_none() && ops[3].get("remove").is_none());
        // Most of the list changed: the whole tree again.
        let other: Vec<Alarm> = many(600)
            .into_iter()
            .map(|mut alarm| {
                alarm.text += " (later)";
                alarm
            })
            .collect();
        let (full, _) = answer(&cache(other), &saved, &view, &cx, Some(&after));
        assert!(full.layout.is_some() && full.update.is_none());
    }

    #[test]
    fn the_fields_copy_as_lines() {
        let alarm = &many(3)[2];
        assert_eq!(
            all_fields(alarm, &cx()),
            "id: a-2\nhost: host-0002.example.com\nseverity: major\ncheck: service_http\n\
             message: Alarm number 2 with a text of a usual length\nstate: escalated\nteam: ops-day\n\
             assignee: ops-2\nescalated_to: ops-night on call\nmonitoring: monitor\nsite: site-c\n\
             since: 2026-01-01 01:58"
        );
    }
}
