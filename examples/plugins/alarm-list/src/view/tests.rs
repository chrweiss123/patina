// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// The shape Patina insists on: every node the child of one parent (or an item) and in range,
/// buttons and lists with an id, ids unique outside the list items.
fn well_formed(t: &Tree) {
    let mut used = vec![0u32; t.nodes.len()];
    used[t.root as usize] += 1;
    let mut ids = std::collections::BTreeSet::new();
    let mut in_items = std::collections::BTreeSet::new();
    for n in &t.nodes {
        for &c in &n.children {
            used[c as usize] += 1;
        }
        if let Kind::KeyedList(l) = &n.kind {
            for it in &l.items {
                used[it.node as usize] += 1;
                in_items.insert(it.node);
                if let Some(e) = it.expand {
                    used[e as usize] += 1;
                    in_items.insert(e);
                }
            }
        }
        if matches!(
            n.kind,
            Kind::Button(_) | Kind::Input(_) | Kind::KeyedList(_)
        ) {
            assert!(n.id.is_some());
        }
    }
    assert!(used.iter().all(|&u| u == 1), "{used:?}");
    // Nodes under items may repeat their ids (one button per item); the rest may not.
    let mut under = in_items.clone();
    loop {
        let more: Vec<u32> = t
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, _)| under.contains(&(*i as u32)))
            .flat_map(|(_, n)| n.children.clone())
            .filter(|c| !under.contains(c))
            .collect();
        if more.is_empty() {
            break;
        }
        under.extend(more);
    }
    for (i, n) in t.nodes.iter().enumerate() {
        if let (Some(id), false) = (&n.id, under.contains(&(i as u32))) {
            assert!(ids.insert(id.clone()), "{id} twice");
        }
    }
}

fn texts(t: &Tree) -> String {
    t.nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Text(t) => Some(t.spans.iter().map(|s| s.text.as_str()).collect::<String>()),
            Kind::Badge(b) => Some(b.text.clone()),
            Kind::Tile(t) => Some(format!("{}={}", t.label, t.value)),
            Kind::Chip(c) => Some(c.label.clone()),
            Kind::Button(b) => b.label.clone(),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn ctx(lang: Lang, state: State) -> Ctx {
    Ctx::new(lang, state, false)
}

#[test]
fn every_tree_is_well_formed_in_both_languages_and_with_filters() {
    let mut busy = State {
        min5: true,
        no_storage: true,
        only: Some(Sev::Critical),
        query: "x".into(),
        tick: 7,
        open: vec!["web-fra-12".into()],
        ..State::default()
    };
    busy.ack("web-fra-12");
    for state in [State::default(), busy] {
        for lang in [Lang::En, Lang::De] {
            let c = ctx(lang, state.clone());
            for t in [sidebar(&c), board(&c), summary(&c), pane_badge(&c)] {
                well_formed(&t);
            }
        }
    }
}

#[test]
fn the_sidebar_shows_tiles_with_counts_and_the_colours_of_the_severities() {
    let c = ctx(Lang::En, State::default());
    let t = sidebar(&c);
    let tiles: Vec<&Tile> = t
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Tile(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(tiles.len(), 5);
    assert_eq!(
        (tiles[0].label.as_str(), tiles[0].value.as_str()),
        ("Emergency", "1")
    );
    assert_eq!(tiles[0].color, Color::Purple);
    assert_eq!(tiles[1].color, Color::Danger);
    assert_eq!(tiles[2].color, Color::Orange);
    assert_eq!(tiles[3].color, Color::Yellow);
    assert_eq!(tiles[4].color, Color::Info);
    let list = t
        .nodes
        .iter()
        .find_map(|n| match &n.kind {
            Kind::KeyedList(l) => Some(l),
            _ => None,
        })
        .unwrap();
    assert_eq!(list.items.len(), 14);
    assert_eq!(list.items[0].key, "db-ber-03");
    assert_eq!(list.items[0].color, Some(Color::Purple));
    assert!(list.items.iter().all(|i| i.expand.is_some()));
    assert!(list.toggle_events);
}

#[test]
fn german_texts_use_umlauts() {
    let t = sidebar(&ctx(Lang::De, State::default()));
    let text = texts(&t);
    assert!(text.contains("Notfall=1"), "{text}");
    assert!(text.contains("Als Pane öffnen"), "{text}");
}

#[test]
fn filters_show_as_chips_and_narrow_the_list() {
    let mut s = State::default();
    s.apply_set("night");
    let t = sidebar(&ctx(Lang::En, s));
    let text = texts(&t);
    assert!(
        text.contains("Severity ≥ 5") && text.contains("Team ≠ storage"),
        "{text}"
    );
    assert!(!text.contains("+ Filter"));
    assert!(text.contains("Reset"));
    assert!(!text.contains("stor-ham-01"));
}

#[test]
fn an_acknowledged_alarm_has_no_ack_button_and_can_be_hidden() {
    let mut s = State::default();
    s.ack("web-fra-12");
    s.toggle("web-fra-12", true);
    let t = sidebar(&ctx(Lang::En, s.clone()));
    let buttons = t
        .nodes
        .iter()
        .filter(|n| matches!(&n.kind, Kind::Button(b) if b.label.as_deref() == Some("Acknowledge")))
        .count();
    assert_eq!(buttons, 13);
    assert!(texts(&t).contains("Acknowledged"));
    let hidden = Ctx::new(Lang::En, s, true);
    let t = sidebar(&hidden);
    assert!(!texts(&t).contains("web-fra-12"));
}

#[test]
fn the_board_is_a_table_and_the_summary_counts_every_severity() {
    let c = ctx(Lang::En, State::default());
    let b = board(&c);
    let text = texts(&b);
    assert!(text.contains("14 of 14"), "{text}");
    assert!(text.contains("8 · Emergency"));
    assert!(text.contains("Since"));
    let s = texts(&summary(&c));
    assert!(s.starts_with("Alarms|1|"), "{s}");
    // The badge names the worst severity and how many are that bad or worse.
    let badge = pane_badge(&c);
    assert_eq!(texts(&badge), "Alarms 1");
    let Kind::Badge(b) = &badge.nodes[0].kind else {
        panic!()
    };
    assert_eq!(b.color, Color::Purple);
}
