// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the user sees: the sidebar "alarms" (tiles and a table), the sidebar "filters" (the
//! editor), the element in the header, the entry in the header bar, the card on host names and
//! the notice about new critical alarms. Patina draws all of it in its own style; the plugin
//! only names colours and icons.

use patina_plugin_sdk::display::{Click, Header, Level, Notice, Tone};
use patina_plugin_sdk::extend::{Card, StatusEntry};
use patina_plugin_sdk::panel::{
    ButtonStyle, Cell, Color, Column, Element, Property, Row, RowAction, Table, Tile,
};
use patina_plugin_sdk::MAX_SEND;

use crate::alarms::{Alarm, Cache, Severity};
use crate::filters::FilterSet;
use crate::{t, LIST};

/// The id of the table, and of the row actions and buttons of the sidebars.
pub const TABLE: &str = "alarms";
pub const OPEN_HOST: &str = "open-host";
pub const TO_INPUT: &str = "to-input";
pub const FETCH: &str = "fetch";
pub const EDIT: &str = "edit";
pub const EXPORT: &str = "export";
pub const IMPORT: &str = "import";

/// What a view needs besides the alarms.
pub struct Context<'a> {
    pub german: bool,
    /// Now, in Unix seconds (from the request: the sandbox has no clock).
    pub now: u64,
    /// The local time zone's offset from UTC, in seconds.
    pub offset: i64,
    /// The settings field `user` (empty: none).
    pub user: &'a str,
    /// The settings field `input`.
    pub input: &'a str,
}

/// The sidebar "alarms": a line about the filters and the fetch, a tile per severity, two
/// buttons, the table.
pub fn list(cache: &Cache, filters: &FilterSet, cx: &Context<'_>) -> Vec<Element> {
    let german = cx.german;
    let shown = shown(&cache.alarms, filters, cx.now);
    let mut summary = format!(
        "{} {} {} · {}",
        shown.len(),
        t(german, "of", "von"),
        cache.alarms.len(),
        filter_line(filters, german),
    );
    if cache.fetched_ms > 0 {
        summary += &format!(
            " · {} {}",
            t(german, "fetched", "abgerufen"),
            clock(cache.fetched_ms / 1000, cx.offset)
        );
    }
    let mut tree = vec![Element::Text {
        text: summary,
        style: patina_plugin_sdk::panel::TextStyle::Dim,
        color: Color::Default,
    }];
    if let Some(error) = &cache.error {
        tree.push(Element::Text {
            text: format!(
                "{}: {error}",
                t(german, "Last fetch failed", "Letzter Abruf fehlgeschlagen")
            ),
            style: patina_plugin_sdk::panel::TextStyle::Body,
            color: Color::Warning,
        });
    }
    tree.push(Element::Tiles {
        items: Severity::ALL
            .iter()
            .map(|&level| {
                let count = shown.iter().filter(|alarm| alarm.severity == level).count();
                Tile::new(level.label(german), &count.to_string(), color(level))
            })
            .collect(),
    });
    tree.push(Element::Row {
        children: vec![
            Element::button(FETCH, t(german, "Fetch now", "Jetzt abrufen")),
            Element::button(EDIT, t(german, "Edit filters", "Filter bearbeiten")),
        ],
    });
    tree.push(Element::Table(table(&shown, cx)));
    tree
}

/// The sidebar "filters": the editor and the buttons for export and import.
pub fn filters(filters: &FilterSet, german: bool) -> Vec<Element> {
    vec![
        Element::text(t(
            german,
            "Which alarms the list, the header and the notices show.",
            "Welche Alarme Liste, Kopfleiste und Hinweise zeigen.",
        )),
        Element::form(&filters.form(german)),
        Element::Divider,
        Element::Row {
            children: vec![
                Element::button(EXPORT, t(german, "Export…", "Exportieren…")),
                Element::button(IMPORT, t(german, "Import…", "Importieren…")),
            ],
        },
    ]
}

/// The alarms the filters let through, worst and newest first (the groups of the table appear
/// in this order).
pub fn shown<'a>(alarms: &'a [Alarm], filters: &FilterSet, now: u64) -> Vec<&'a Alarm> {
    let mut shown: Vec<&Alarm> = alarms
        .iter()
        .filter(|alarm| filters.matches(alarm, now))
        .collect();
    shown.sort_by(|a, b| b.severity.cmp(&a.severity).then(b.since.cmp(&a.since)));
    shown
}

/// The table: grouped by severity, a badge per row, and rows that unfold their details and the
/// two row actions in place. Patina sorts, filters (the field above the table) and
/// scrolls it by itself: only the rows in view are drawn, so thousands of rows are fine.
pub fn table(shown: &[&Alarm], cx: &Context<'_>) -> Table {
    let german = cx.german;
    let columns = vec![
        Column::new("severity", t(german, "Severity", "Schweregrad")).width(2),
        Column::new("host", "Host").width(3),
        Column::new("source", t(german, "Source", "Quelle")).width(2),
        Column::new("text", t(german, "Alarm", "Alarm")).width(5),
        Column::new("age", t(german, "Age", "Alter"))
            .width(1)
            .right(),
    ];
    let rows = shown.iter().map(|alarm| row(alarm, cx)).collect();
    let mut table = Table::new(TABLE, columns)
        .search()
        .actions(vec![
            RowAction::new(OPEN_HOST, t(german, "Open host", "Host öffnen"))
                .style(ButtonStyle::Primary),
            RowAction::new(TO_INPUT, t(german, "Command to input", "Befehl in Eingabe")),
        ])
        .empty(t(german, "No alarms.", "Keine Alarme."))
        .expandable(2)
        .rows(rows);
    table.placeholder = Some(t(german, "Filter the list", "Liste filtern").to_owned());
    table
}

fn row(alarm: &Alarm, cx: &Context<'_>) -> Row {
    let german = cx.german;
    let color = color(alarm.severity);
    let age = cx.now.saturating_sub(alarm.since);
    let since = if alarm.since > 0 {
        clock_date(alarm.since, cx.offset)
    } else {
        "–".to_owned()
    };
    // Only the actions this alarm can do: Patina refuses an answer with an invalid host, so the
    // plugin offers "Open host" only for a name it would accept.
    let mut actions = Vec::new();
    if host_ok(&alarm.host) && (cx.user.is_empty() || user_ok(cx.user)) {
        actions.push(OPEN_HOST);
    }
    if input_line(cx.input, alarm).is_some() {
        actions.push(TO_INPUT);
    }
    let row = Row::new(
        &alarm.id,
        vec![
            Cell::badge(alarm.severity.label(german), color).sort(alarm.severity as u8),
            Cell::text(&alarm.host),
            Cell::text(&alarm.source),
            Cell::text(&alarm.text),
            if alarm.since > 0 {
                Cell::text(&age_text(age, german)).sort(age)
            } else {
                Cell::text("–")
            },
        ],
    )
    .color(color)
    .group(alarm.severity.label(german))
    // Host and source are columns already; the details add what a column may cut or leave out.
    .detail(vec![
        Property::new("Id", &alarm.id),
        Property::new(t(german, "Since", "Seit"), &since),
        Property::new(t(german, "Text", "Text"), &alarm.text),
    ]);
    // Without a list a row offers every action of the table: shorter for thousands of rows.
    if actions.len() == 2 {
        row
    } else {
        row.actions(&actions)
    }
}

fn color(severity: Severity) -> Color {
    match severity {
        Severity::Critical => Color::Danger,
        Severity::Major => Color::Orange,
        Severity::Minor => Color::Info,
        Severity::Info => Color::Dim,
    }
}

/// The element in the header: the critical and the major alarms the filters let through as
/// counters in their colours, the element's colour by the worst of them; a click opens the
/// sidebar.
pub fn header(cache: &Cache, filters: &FilterSet, cx: &Context<'_>) -> Header {
    let german = cx.german;
    let shown = shown(&cache.alarms, filters, cx.now);
    let count = |level: Severity| shown.iter().filter(|alarm| alarm.severity == level).count();
    let (critical, major) = (count(Severity::Critical), count(Severity::Major));
    let (text, tone) = if critical + major > 0 {
        let tone = if critical > 0 {
            Tone::Error
        } else {
            Tone::Warning
        };
        (t(german, "Alarms", "Alarme").to_owned(), tone)
    } else if !shown.is_empty() {
        (
            format!("{} {}", shown.len(), t(german, "alarms", "Alarme")),
            Tone::Info,
        )
    } else {
        (t(german, "No alarms", "Keine Alarme").to_owned(), Tone::Ok)
    };
    // The counters have no labels: the tooltip says what they count.
    let mut tip = if critical + major > 0 {
        format!(
            "{critical} {} · {major} {}\n",
            t(german, "critical", "kritisch"),
            t(german, "major", "hoch")
        )
    } else {
        String::new()
    };
    tip += &format!(
        "{} {} {} · {}",
        shown.len(),
        t(german, "of", "von"),
        cache.alarms.len(),
        filter_line(filters, german)
    );
    let tone = match &cache.error {
        Some(error) => {
            tip += &format!(
                "\n{}: {error}",
                t(german, "Last fetch failed", "Letzter Abruf fehlgeschlagen")
            );
            if cache.fetched_ms == 0 {
                Tone::Neutral
            } else {
                tone
            }
        }
        None => tone,
    };
    let mut header = Header::new(&text, tone)
        .icon("bell")
        .tip(&tip)
        .click(Click::Panel(LIST.to_owned()));
    for (count, level) in [(critical, Severity::Critical), (major, Severity::Major)] {
        if count > 0 {
            header = header.counter(count as u32, color(level));
        }
    }
    header
}

/// The entry in Patina's header bar: when the list was fetched, or that the last fetch failed.
pub fn fetch_entry(cache: &Cache, cx: &Context<'_>) -> StatusEntry {
    let german = cx.german;
    match &cache.error {
        Some(error) => StatusEntry::new(
            t(german, "fetch failed", "Abruf fehlgeschlagen"),
            Tone::Warning,
        )
        .tip(error),
        None if cache.fetched_ms > 0 => StatusEntry::new(
            &format!(
                "{} {}",
                t(german, "fetched", "abgerufen"),
                clock(cache.fetched_ms / 1000, cx.offset)
            ),
            Tone::Ok,
        ),
        None => StatusEntry::new(t(german, "not fetched", "nicht abgerufen"), Tone::Neutral),
    }
}

/// The alarms of `host` (compared without case) the filters let through, worst first.
pub fn of_host<'a>(cache: &'a Cache, filters: &FilterSet, host: &str, now: u64) -> Vec<&'a Alarm> {
    shown(&cache.alarms, filters, now)
        .into_iter()
        .filter(|alarm| alarm.host.eq_ignore_ascii_case(host))
        .collect()
}

/// The card on a host name in a pane: its open alarms, worst first. `None`: no card.
pub fn card(alarms: &[&Alarm], host: &str, german: bool) -> Option<Card> {
    let worst = alarms.first()?.severity;
    let mut card = Card::new(host)
        .level(match worst {
            Severity::Critical => Tone::Error,
            Severity::Major => Tone::Warning,
            _ => Tone::Info,
        })
        .line(&open_alarms(alarms.len(), german));
    // Card::line leaves out what does not fit.
    for alarm in alarms {
        card = card.line(&format!(
            "{} · {}: {}",
            alarm.severity.label(german),
            alarm.source,
            alarm.text
        ));
    }
    Some(card)
}

/// The notice about critical alarms that are new since the last fetch; a button opens the list.
pub fn notice(fresh: &[&Alarm], german: bool) -> Notice {
    let hosts: Vec<&str> = fresh
        .iter()
        .take(3)
        .map(|alarm| alarm.host.as_str())
        .collect();
    let more = if fresh.len() > 3 { ", …" } else { "" };
    let text = if fresh.len() == 1 {
        format!(
            "{}: {}{more}",
            t(german, "New critical alarm", "Neuer kritischer Alarm"),
            hosts.join(", ")
        )
    } else {
        format!(
            "{} {}: {}{more}",
            fresh.len(),
            t(german, "new critical alarms", "neue kritische Alarme"),
            hosts.join(", ")
        )
    };
    Notice::new(&text, Level::Error)
        .secs(20)
        .panel(t(german, "Show", "Anzeigen"), LIST)
}

/// "Filter “Night shift”: 2 of 3 rules on" or "no filter".
fn filter_line(filters: &FilterSet, german: bool) -> String {
    let (on, all) = filters.counts();
    if all == 0 && filters.min_severity == Severity::Info && filters.max_age_min == 0 {
        return t(german, "no filter", "kein Filter").to_owned();
    }
    let name = if filters.name.is_empty() {
        t(german, "Filter", "Filter").to_owned()
    } else {
        format!("{} „{}“", t(german, "Filter", "Filter"), filters.name)
    };
    format!(
        "{name}: {on} {} {all} {}",
        t(german, "of", "von"),
        t(german, "rules on", "Regeln an")
    )
}

/// The line "Command to input" puts into the input editor: the template with the alarm's values
/// for `{host}`, `{source}` and `{id}`. These come from the server, so a value with anything but
/// letters, digits and `.-_@:` is not put into a command at all (the user would read it before
/// pressing Enter, but a template should not invite surprises). `None`: no such action.
pub fn input_line(template: &str, alarm: &Alarm) -> Option<String> {
    let safe = |value: &str| {
        !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-_@:".contains(c))
    };
    let mut line = template.to_owned();
    for (key, value) in [
        ("{host}", &alarm.host),
        ("{source}", &alarm.source),
        ("{id}", &alarm.id),
    ] {
        if line.contains(key) {
            if !safe(value) {
                return None;
            }
            line = line.replace(key, value);
        }
    }
    let line = line.trim();
    (!line.is_empty() && line.len() <= MAX_SEND && !line.chars().any(char::is_control))
        .then(|| line.to_owned())
}

/// A host name Patina's host picker accepts (DNS names; the template leaves IP addresses out).
pub fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// A user name Patina's host picker accepts.
pub fn user_ok(user: &str) -> bool {
    !user.is_empty()
        && user.len() <= 32
        && !user.starts_with('-')
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
}

/// "1 open alarm", "3 open alarms".
pub fn open_alarms(count: usize, german: bool) -> String {
    let text = match (count, german) {
        (1, false) => "open alarm",
        (_, false) => "open alarms",
        (1, true) => "offener Alarm",
        (_, true) => "offene Alarme",
    };
    format!("{count} {text}")
}

/// "45 s", "12 min", "3 h", "2 d".
fn age_text(secs: u64, german: bool) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        3600..86_400 => format!("{} h", secs / 3600),
        _ => format!("{} {}", secs / 86_400, t(german, "d", "T")),
    }
}

/// `HH:MM` of Unix seconds `secs` in the local time zone.
fn clock(secs: u64, offset: i64) -> String {
    let local = secs as i64 + offset;
    format!(
        "{:02}:{:02}",
        local.rem_euclid(86_400) / 3600,
        local.rem_euclid(3600) / 60
    )
}

/// `YYYY-MM-DD HH:MM` of Unix seconds `secs` in the local time zone.
fn clock_date(secs: u64, offset: i64) -> String {
    let local = secs as i64 + offset;
    let (year, month, day) = civil(local.div_euclid(86_400));
    format!("{year:04}-{month:02}-{day:02} {}", clock(secs, offset))
}

/// The date of a day since 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::filters::{Rule, Which};

    fn cx() -> Context<'static> {
        Context {
            german: false,
            now: 1_767_229_200,
            offset: 3600,
            user: "",
            input: "journalctl -n 200 -u {source}",
        }
    }

    /// `count` alarms of every severity, the first ones critical.
    pub fn many(count: usize) -> Vec<Alarm> {
        (0..count)
            .map(|index| Alarm {
                id: format!("a-{index}"),
                host: format!("host-{:04}.example.com", index % 500),
                severity: Severity::ALL[index % 4],
                source: ["disk", "backup", "nginx", "cron"][index % 4].to_owned(),
                text: format!("Alarm number {index} with a text of a usual length"),
                since: 1_767_229_200 - (index as u64 * 37) % 86_400,
            })
            .collect()
    }

    #[test]
    fn a_table_of_2000_alarms_is_grouped_and_fits_easily() {
        let cache = Cache {
            fetched_ms: 1_767_229_200_000,
            error: None,
            alarms: many(2000),
        };
        let tree = list(&cache, &FilterSet::default(), &cx());
        let Element::Table(table) = tree.last().unwrap() else {
            panic!("the table comes last");
        };
        assert_eq!(table.rows.len(), 2000);
        // Worst first, so the groups appear from "Critical" to "Info".
        let mut groups: Vec<&str> = table
            .rows
            .iter()
            .filter_map(|row| row.group.as_deref())
            .collect();
        groups.dedup();
        assert_eq!(groups, ["Critical", "Major", "Minor", "Info"]);
        assert_eq!(table.rows[0].cells[0].sort, Some(serde_json::json!(3)));
        assert_eq!(table.rows[0].actions, None, "both actions: no list");
        // Far below Patina's limits (16 MiB per answer, 100,000 rows).
        let json = serde_json::to_vec(&tree).unwrap();
        assert!(json.len() < 1 << 20, "{} bytes", json.len());
        assert!(
            matches!(&tree[0], Element::Text { text, .. } if text.starts_with("2000 of 2000 · no filter · fetched 02:00"))
        );
        // A filter narrows the table and says so.
        let filters = FilterSet {
            name: "Disks".to_owned(),
            rules: vec![Rule {
                enabled: true,
                invert: false,
                field: Which::Source,
                pattern: "disk".to_owned(),
            }],
            ..FilterSet::default()
        };
        let tree = list(&cache, &filters, &cx());
        let Element::Table(table) = tree.last().unwrap() else {
            unreachable!()
        };
        assert_eq!(table.rows.len(), 500);
        assert!(
            matches!(&tree[0], Element::Text { text, .. } if text.contains("500 of 2000 · Filter „Disks“: 1 of 1 rules on"))
        );
    }

    #[test]
    fn the_header_counts_and_takes_the_colour_of_the_worst() {
        let mut cache = Cache {
            fetched_ms: 1,
            error: None,
            alarms: many(8),
        };
        let header = header(&cache, &FilterSet::default(), &cx());
        assert_eq!(
            (header.text.as_str(), header.level),
            ("Alarms", Tone::Error)
        );
        assert_eq!(
            header.counters.iter().map(|c| c.count).collect::<Vec<_>>(),
            [2, 2]
        );
        assert_eq!(header.click, Some(Click::Panel(LIST.to_owned())));
        cache
            .alarms
            .retain(|alarm| alarm.severity < Severity::Major);
        assert_eq!(header_of(&cache).level, Tone::Info);
        cache.alarms.clear();
        assert_eq!(header_of(&cache).text, "No alarms");
        assert_eq!(header_of(&cache).level, Tone::Ok);
        cache.error = Some("timeout".to_owned());
        cache.fetched_ms = 0;
        let failed = header_of(&cache);
        assert_eq!(failed.level, Tone::Neutral);
        assert!(failed.tip.unwrap().ends_with("Last fetch failed: timeout"));
    }

    fn header_of(cache: &Cache) -> Header {
        header(cache, &FilterSet::default(), &cx())
    }

    #[test]
    fn actions_only_where_patina_would_take_them() {
        let mut alarm = many(1).remove(0);
        assert_eq!(
            input_line("journalctl -u {source} # {id}", &alarm).as_deref(),
            Some("journalctl -u disk # a-0")
        );
        alarm.source = "disk; rm -rf /".to_owned();
        assert_eq!(input_line("journalctl -u {source}", &alarm), None);
        assert_eq!(input_line("uptime", &alarm).as_deref(), Some("uptime"));
        assert_eq!(input_line("  ", &alarm), None);
        assert!(host_ok("db-1.example.com"));
        assert!(
            !host_ok("db 1") && !host_ok("-x.example.com") && !host_ok("a..b") && !host_ok("::1")
        );
        assert!(user_ok("ops") && !user_ok("-o") && !user_ok("a b"));
        alarm.host = "bad host".to_owned();
        let row = row(&alarm, &cx());
        assert_eq!(row.actions, Some(Vec::new()));
    }

    #[test]
    fn times_are_local() {
        // 2026-01-01 00:00 UTC is 01:00 in Berlin in winter.
        assert_eq!(clock_date(1_767_225_600, 3600), "2026-01-01 01:00");
        assert_eq!(clock_date(1_767_225_600, -3600), "2025-12-31 23:00");
        assert_eq!(age_text(59, false), "59 s");
        assert_eq!(age_text(3600 * 5, false), "5 h");
        assert_eq!(age_text(86_400 * 2, true), "2 T");
    }

    #[test]
    fn the_notice_names_the_first_hosts() {
        let alarms = many(20);
        let critical: Vec<&Alarm> = alarms
            .iter()
            .filter(|a| a.severity == Severity::Critical)
            .collect();
        let first = notice(&critical, false);
        assert_eq!(first.text, "5 new critical alarms: host-0000.example.com, host-0004.example.com, host-0008.example.com, …");
        assert_eq!(first.level, Level::Error);
        assert_eq!(
            notice(&critical[..1], true).text,
            "Neuer kritischer Alarm: host-0000.example.com"
        );
    }
}
