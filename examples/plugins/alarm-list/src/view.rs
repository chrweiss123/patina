// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the user sees outside the alarm sidebar (that is `sidebar.rs`): the sidebar "filters"
//! (the editor), the element in the header, the entry in the header bar, the card on host names
//! and the notice about new critical alarms, and the helpers for times and commands. Patina
//! draws all of it in its own style; the plugin only names colours and icons.

use patina_plugin_sdk::display::{Click, Header, Level, Notice, Tone};
use patina_plugin_sdk::extend::{Card, StatusEntry};
use patina_plugin_sdk::panel::{Color, Element};
use patina_plugin_sdk::MAX_SEND;

use crate::alarms::{Alarm, Cache, Severity};
use crate::filters::FilterSet;
use crate::{t, LIST};

/// The buttons of the sidebar "filters".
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

/// The alarms the filters let through, worst and newest first.
pub fn shown<'a>(alarms: &'a [Alarm], filters: &FilterSet, now: u64) -> Vec<&'a Alarm> {
    let mut shown: Vec<&Alarm> = alarms
        .iter()
        .filter(|alarm| filters.matches(alarm, now))
        .collect();
    shown.sort_by(|a, b| b.severity.cmp(&a.severity).then(b.since.cmp(&a.since)));
    shown
}

/// The colour of a severity (badges, tiles, header counters).
pub fn color(severity: Severity) -> Color {
    match severity {
        Severity::Emergency => Color::Purple,
        Severity::Critical => Color::Danger,
        Severity::Major => Color::Orange,
        Severity::Minor => Color::Yellow,
        Severity::Info => Color::Info,
    }
}

/// The element in the header: the emergency (only when there is one), critical and major
/// alarms the filters let through as counters in their colours, the element's colour by the
/// worst of them; a click opens the sidebar.
pub fn header(cache: &Cache, filters: &FilterSet, cx: &Context<'_>) -> Header {
    let german = cx.german;
    let shown = shown(&cache.alarms, filters, cx.now);
    let count = |level: Severity| shown.iter().filter(|alarm| alarm.severity == level).count();
    let emergency = count(Severity::Emergency);
    let (critical, major) = (
        emergency + count(Severity::Critical),
        count(Severity::Major),
    );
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
    for (count, level) in [
        (emergency, Severity::Emergency),
        (critical - emergency, Severity::Critical),
        (major, Severity::Major),
    ] {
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
            Severity::Emergency | Severity::Critical => Tone::Error,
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
pub(crate) fn filter_line(filters: &FilterSet, german: bool) -> String {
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

/// `HH:MM` of Unix seconds `secs` in the local time zone.
pub(crate) fn clock(secs: u64, offset: i64) -> String {
    let local = secs as i64 + offset;
    format!(
        "{:02}:{:02}",
        local.rem_euclid(86_400) / 3600,
        local.rem_euclid(3600) / 60
    )
}

/// `YYYY-MM-DD HH:MM` of Unix seconds `secs` in the local time zone.
pub(crate) fn clock_date(secs: u64, offset: i64) -> String {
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

    pub fn cx() -> Context<'static> {
        Context {
            german: false,
            now: 1_767_229_200,
            offset: 3600,
            user: "",
            input: "journalctl -n 200 -u {source}",
        }
    }

    /// `count` invented alarms, the severities in turn from emergency to info (the generator
    /// of the tests with many alarms).
    pub fn many(count: usize) -> Vec<Alarm> {
        (0..count)
            .map(|index| Alarm {
                id: format!("a-{index}"),
                host: format!("host-{:04}.example.com", index % 500),
                severity: Severity::ALL[index % 5],
                source: [
                    "disk_root",
                    "backup_job",
                    "service_http",
                    "cron",
                    "ntp_offset",
                ][index % 5]
                    .to_owned(),
                text: format!("Alarm number {index} with a text of a usual length"),
                since: 1_767_229_200 - (index as u64 * 37) % 86_400,
                state: ["", "assigned", "escalated"][index % 3].to_owned(),
                team: ["ops-day", "ops-night"][index % 2].to_owned(),
                assignee: if index % 3 == 0 {
                    String::new()
                } else {
                    format!("ops-{}", index % 7)
                },
                escalated_to: if index % 3 == 2 {
                    "ops-night on call".to_owned()
                } else {
                    String::new()
                },
                monitoring: "monitor".to_owned(),
                site: ["site-a", "site-b", "site-c"][index % 3].to_owned(),
            })
            .collect()
    }

    #[test]
    fn the_header_counts_and_takes_the_colour_of_the_worst() {
        let mut cache = Cache {
            fetched_ms: 1,
            error: None,
            alarms: many(10),
        };
        let header = header(&cache, &FilterSet::default(), &cx());
        assert_eq!(
            (header.text.as_str(), header.level),
            ("Alarms", Tone::Error)
        );
        assert_eq!(
            header
                .counters
                .iter()
                .map(|c| (c.count, c.color))
                .collect::<Vec<_>>(),
            [(2, Color::Purple), (2, Color::Danger), (2, Color::Orange)]
        );
        assert!(header
            .tip
            .as_deref()
            .unwrap()
            .starts_with("4 critical · 2 major\n"));
        assert_eq!(header.click, Some(Click::Panel(LIST.to_owned())));
        // Without an emergency there is no purple counter.
        cache
            .alarms
            .retain(|alarm| alarm.severity != Severity::Emergency);
        assert_eq!(header_of(&cache).counters.len(), 2);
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
    fn commands_only_where_patina_would_take_them() {
        let mut alarm = many(1).remove(0);
        assert_eq!(
            input_line("journalctl -u {source} # {id}", &alarm).as_deref(),
            Some("journalctl -u disk_root # a-0")
        );
        alarm.source = "disk; rm -rf /".to_owned();
        assert_eq!(input_line("journalctl -u {source}", &alarm), None);
        assert_eq!(input_line("uptime", &alarm).as_deref(), Some("uptime"));
        assert_eq!(input_line("  ", &alarm), None);
        assert!(host_ok("db-01.example.com"));
        assert!(
            !host_ok("db 1") && !host_ok("-x.example.com") && !host_ok("a..b") && !host_ok("::1")
        );
        assert!(user_ok("ops") && !user_ok("-o") && !user_ok("a b"));
    }

    #[test]
    fn times_are_local() {
        // 2026-01-01 00:00 UTC is 01:00 in Berlin in winter.
        assert_eq!(clock_date(1_767_225_600, 3600), "2026-01-01 01:00");
        assert_eq!(clock_date(1_767_225_600, -3600), "2025-12-31 23:00");
    }

    #[test]
    fn the_notice_names_the_first_hosts() {
        let alarms = many(20);
        let urgent: Vec<&Alarm> = alarms.iter().filter(|a| a.severity.urgent()).collect();
        let first = notice(&urgent, false);
        assert_eq!(first.text, "8 new critical alarms: host-0000.example.com, host-0001.example.com, host-0005.example.com, …");
        assert_eq!(first.level, Level::Error);
        assert_eq!(
            notice(&urgent[..1], true).text,
            "Neuer kritischer Alarm: host-0000.example.com"
        );
    }
}
