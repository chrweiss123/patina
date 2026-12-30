// SPDX-License-Identifier: MIT OR Apache-2.0
//! The trees: the sidebar view (narrow), the board (the top of the pane, full width), the status
//! bar item and the pane header badge. Pure functions of the state, so they are tested natively.
//! Only the SDK builder and design token names are used: no RGB, no sizes in pixels but widths.

use patina_plugin_sdk::*;

use crate::data::{Alarm, Sev, SEVERITIES};
use crate::state::State;
use crate::text::{age, tr, Lang};

pub struct Ctx {
    pub lang: Lang,
    pub state: State,
    pub all: Vec<Alarm>,
    pub hide_acked: bool,
}

impl Ctx {
    pub fn new(lang: Lang, state: State, hide_acked: bool) -> Ctx {
        let all = state.alarms();
        Ctx {
            lang,
            state,
            all,
            hide_acked,
        }
    }

    fn count(&self, sev: Sev) -> usize {
        self.all.iter().filter(|a| a.sev == sev).count()
    }

    fn t(&self, key: &str) -> &'static str {
        tr(self.lang, key)
    }
}

fn bold(text: &str) -> Span {
    Span {
        bold: true,
        ..span(text)
    }
}

fn dim(text: &str) -> Span {
    Span {
        dim: true,
        small: true,
        ..span(text)
    }
}

fn mono(text: &str) -> Span {
    Span {
        mono: true,
        dim: true,
        small: true,
        ..span(text)
    }
}

fn status_text(c: &Ctx, a: &Alarm) -> &'static str {
    match c.state.status(a) {
        Some(s) => c.t(s.id()),
        None => c.t("acked"),
    }
}

/// The five tiles with the counts; a click on one filters to its severity.
fn tiles(ui: &mut Ui, c: &Ctx) -> Vec<u32> {
    SEVERITIES
        .iter()
        .map(|&sev| {
            let n = c.count(sev).to_string();
            ui.tile(
                &format!("tile-{}", sev.id()),
                c.t(sev.id()),
                &n,
                sev.color(),
                c.state.only == Some(sev),
            )
        })
        .collect()
}

/// The search field and the saved filter set.
fn search_row(ui: &mut Ui, c: &Ctx) -> u32 {
    let input = ui.input("search", &c.state.query, c.t("search"), 250);
    ui.width(input, Length::Fill(1));
    // A set that matches neither "day" nor "night" shows as the placeholder-less custom entry.
    let set = c.state.set().unwrap_or("custom");
    let select = ui.select(
        "set",
        &[
            ("day", c.t("set-day")),
            ("night", c.t("set-night")),
            ("custom", c.t("set-custom")),
        ],
        set,
    );
    ui.row(vec![input, select])
}

/// The active filters as chips that can be removed, and the place to add one.
fn chips(ui: &mut Ui, c: &Ctx) -> u32 {
    let mut cells = Vec::new();
    if let Some(sev) = c.state.only {
        let label = format!("{}: {}", c.t("filter-only"), c.t(sev.id()));
        cells.push(ui.chip("chip-only", &label, sev.color(), true));
    }
    if c.state.min5 {
        cells.push(ui.chip("chip-min5", c.t("filter-severity"), Color::Accent, true));
    }
    if c.state.no_storage {
        cells.push(ui.chip("chip-storage", c.t("filter-team"), Color::Danger, true));
    }
    if !c.state.min5 || !c.state.no_storage {
        cells.push(ui.add_chip("add-filter", c.t("add-filter")));
    }
    if c.state.any_filter() {
        let reset = ui.button("reset", c.t("reset"));
        cells.push(reset);
    }
    ui.row_wrap(cells)
}

fn ack_button(ui: &mut Ui, c: &Ctx, a: &Alarm) -> u32 {
    if c.state.is_acked(a.key) {
        ui.styled(c.t("acked-button"), Color::Success, false)
    } else {
        ui.styled_button("ack", c.t("ack"), ButtonStyle::Primary)
    }
}

/// What opens under a row: team, status, the age, and the button that acknowledges.
fn details(ui: &mut Ui, c: &Ctx, a: &Alarm) -> u32 {
    let facts = ui.rich(vec![
        dim(&format!("{}: ", c.t("team"))),
        bold(a.team),
        dim(&format!("   {}: ", c.t("col-status"))),
        bold(status_text(c, a)),
        dim(&format!("   {}: ", c.t("col-since"))),
        bold(&age(c.lang, a.age)),
    ]);
    let message = ui.text(a.message);
    let button = ack_button(ui, c, a);
    let col = ui.column(vec![message, facts, button]);
    ui.boxed(col, 6.0, 8.0, Frame::Inset)
}

fn item_of(ui: &mut Ui, c: &Ctx, a: &Alarm, row: u32) -> ListItem {
    let expand = details(ui, c, a);
    item(
        a.key,
        row,
        Some(expand),
        c.state.is_open(a.key),
        Some(a.sev.color()),
    )
}

/// A row of the narrow list: host and check above, the message below, the age on the right.
fn narrow_row(ui: &mut Ui, c: &Ctx, a: &Alarm) -> ListItem {
    let head = ui.line(vec![bold(a.host), span("  "), mono(a.check)]);
    let message = ui.line(vec![span(a.message)]);
    let left = ui.column(vec![head, message]);
    ui.width(left, Length::Fill(1));
    let since = ui.line(vec![dim(&age(c.lang, a.age))]);
    let row = ui.row(vec![left, since]);
    item_of(ui, c, a, row)
}

const COLUMNS: [(&str, f32); 7] = [
    ("col-severity", 120.0),
    ("col-host", 130.0),
    ("col-check", 170.0),
    ("col-message", 0.0),
    ("col-team", 70.0),
    ("col-status", 100.0),
    ("col-since", 70.0),
];

fn sized(ui: &mut Ui, node: u32, col: usize) -> u32 {
    match COLUMNS[col].1 {
        w if w > 0.0 => ui.width(node, Length::Fixed(w)),
        _ => ui.width(node, Length::Fill(1)),
    }
}

/// A row of the board: one cell per column.
fn wide_row(ui: &mut Ui, c: &Ctx, a: &Alarm) -> ListItem {
    let badge = ui.badge(
        &format!("{} · {}", a.sev.level(), c.t(a.sev.id())),
        a.sev.color(),
    );
    let host = ui.line(vec![bold(a.host)]);
    let check = ui.line(vec![mono(a.check)]);
    let message = ui.line(vec![span(a.message)]);
    let team = ui.line(vec![span(a.team)]);
    let status = ui.line(vec![span(status_text(c, a))]);
    let since = ui.line(vec![dim(&age(c.lang, a.age))]);
    let cells = [badge, host, check, message, team, status, since];
    let cells: Vec<u32> = cells
        .into_iter()
        .enumerate()
        .map(|(i, n)| sized(ui, n, i))
        .collect();
    let row = ui.row(cells);
    item_of(ui, c, a, row)
}

fn list(ui: &mut Ui, c: &Ctx, wide: bool) -> u32 {
    let items = c
        .state
        .shown(&c.all, c.hide_acked)
        .iter()
        .map(|a| {
            if wide {
                wide_row(ui, c, a)
            } else {
                narrow_row(ui, c, a)
            }
        })
        .collect();
    ui.list("alarms", items, if wide { 36 } else { 52 }, c.t("none"))
}

/// The sidebar view: tiles, search, filters, the list.
pub fn sidebar(c: &Ctx) -> Tree {
    let mut ui = Ui::new();
    let tiles = tiles(&mut ui, c);
    let tiles = ui.grid(5, 6.0, tiles);
    let search = search_row(&mut ui, c);
    let chips = chips(&mut ui, c);
    let refresh = ui.button("refresh", c.t("refresh"));
    let board = ui.styled_button("open-board", c.t("open-board"), ButtonStyle::Secondary);
    let actions = ui.row(vec![refresh, board]);
    let top = ui.column(vec![tiles, search, chips, actions]);
    ui.boxed(top, 8.0, 8.0, Frame::None);
    let list = list(&mut ui, c, false);
    let scroll = ui.scroll(list);
    ui.height(scroll, Length::Fill(1));
    let root = ui.column(vec![top, scroll]);
    ui.height(root, Length::Fill(1));
    ui.finish(root)
}

/// The top of the board pane (the terminal below it belongs to Patina): the title, the tiles
/// and search in one line, the filters, the table.
pub fn board(c: &Ctx) -> Tree {
    let mut ui = Ui::new();
    let title = ui.rich(vec![Span {
        large: true,
        ..bold(c.t("title"))
    }]);
    let shown = c.state.shown(&c.all, c.hide_acked).len();
    let counts = ui.rich(vec![dim(&format!(
        "{shown} {} {} · {} {}",
        c.t("of"),
        c.all.len(),
        c.t("refreshed"),
        c.state.tick
    ))]);
    let mut head = vec![title, counts];
    for tile in tiles(&mut ui, c) {
        head.push(ui.width(tile, Length::Fixed(120.0)));
    }
    let search = search_row(&mut ui, c);
    ui.width(search, Length::Fill(1));
    head.push(search);
    let head = ui.row(head);
    ui.boxed(head, 10.0, 10.0, Frame::None);
    let chips = chips(&mut ui, c);
    let chips = ui.column(vec![chips]);
    ui.boxed(chips, 0.0, 10.0, Frame::None);
    let sep = ui.separator();
    let heads: Vec<u32> = COLUMNS
        .iter()
        .enumerate()
        .map(|(i, (key, _))| {
            let n = ui.line(vec![dim(c.t(key))]);
            sized(&mut ui, n, i)
        })
        .collect();
    let heads = ui.row(heads);
    let list = list(&mut ui, c, true);
    let scroll = ui.scroll(list);
    ui.height(scroll, Length::Fill(1));
    let root = ui.column(vec![head, chips, sep, heads, scroll]);
    ui.boxed(root, 6.0, 0.0, Frame::None);
    ui.height(root, Length::Fill(1));
    ui.finish(root)
}

/// The status bar item: the title and a badge per severity that has alarms.
pub fn summary(c: &Ctx) -> Tree {
    let mut ui = Ui::new();
    let mut cells = vec![ui.styled(c.t("title"), Color::Default, true)];
    for sev in SEVERITIES {
        let n = c.count(sev);
        if n > 0 {
            cells.push(ui.badge(&n.to_string(), sev.color()));
        }
    }
    let root = ui.row(cells);
    ui.finish(root)
}

/// The pane header badge: the worst severity and how many alarms are that bad or worse.
pub fn pane_badge(c: &Ctx) -> Tree {
    let mut ui = Ui::new();
    let worst = SEVERITIES.into_iter().find(|s| c.count(*s) > 0);
    let root = match worst {
        Some(sev) => {
            let n: usize = SEVERITIES
                .iter()
                .filter(|s| s.level() >= sev.level())
                .map(|s| c.count(*s))
                .sum();
            ui.badge(&format!("{} {n}", c.t("title")), sev.color())
        }
        None => ui.badge(c.t("title"), Color::Success),
    };
    ui.finish(root)
}

#[cfg(test)]
mod tests;
