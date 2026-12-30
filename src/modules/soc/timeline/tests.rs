// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the timeline: merge and sort, filters, the case link and the exports (golden files
//! in `testdata/timeline/`, invented data only).

use super::*;
use crate::modules::case::file::tests::T0;

fn ctx(pane: &str, host: &str, user: &str) -> Context {
    Context {
        pane: Some(pane.into()),
        host: Some(host.into()),
        user: Some(user.into()),
    }
}

fn block(id: u64, started: Millis, command: &str, exit: Option<i32>) -> BlockFacts {
    BlockFacts {
        block: id,
        started,
        millis: Some(200),
        exit,
        command: command.into(),
    }
}

/// An evidence log of pane `pane` on `host`: `uptime` (logged by the pane's block too), a
/// host change, a note and a command only the log still knows.
fn log_text() -> String {
    let stamp = |offset: u64| format::stamp(T0 + offset);
    format!(
        "# Patina evidence log 1\n# Started: {}\n# Pane: web-1\n# Host: web-1.example.com\n# User: ops\n\
         {} $ last -n 3\n{} | ops pts/0 192.0.2.10\n{} = 0 40\n\
         {} $ uptime\n{} | 10:00 up 3 days\n{} = 0 12\n\
         {} @ host db-1.example.net\n\
         {} ! input at a password prompt not recorded\n",
        stamp(0),
        stamp(1_000),
        stamp(1_010),
        stamp(1_040),
        stamp(5_000),
        stamp(5_005),
        stamp(5_012),
        stamp(6_000),
        stamp(7_000),
    )
}

fn sample() -> (Vec<PaneBlocks>, Vec<PaneLog>) {
    let panes = vec![
        PaneBlocks {
            pane: 1,
            label: "1: web · web-1".into(),
            context: ctx("web-1", "web-1.example.com", "ops"),
            blocks: vec![
                block(7, T0 + 5_400, "uptime", Some(0)),
                block(8, T0 + 9_000, "ss -tupan", Some(1)),
            ],
        },
        PaneBlocks {
            pane: 2,
            label: "2: db · db-2".into(),
            context: ctx("db-2", "db-2.example.net", "root"),
            blocks: vec![block(3, T0 + 2_000, "who", Some(0))],
        },
    ];
    let logs = vec![PaneLog {
        pane: Some(1),
        label: "1: web · web-1".into(),
        log: Arc::new(format::parse(&log_text())),
    }];
    (panes, logs)
}

#[test]
fn blocks_and_logs_merge_into_one_sorted_list() {
    let (panes, logs) = sample();
    let events = merge(&panes, &logs);
    let shape: Vec<(u64, Kind, &str, bool)> = events
        .iter()
        .map(|event| (event.at - T0, event.kind, event.text.as_str(), event.logged))
        .collect();
    assert_eq!(
        shape,
        [
            (1_000, Kind::Logged, "last -n 3", false),
            (2_000, Kind::Command, "who", false),
            // The log's `uptime` is the pane's block: listed once, marked as logged.
            (5_400, Kind::Command, "uptime", true),
            (6_000, Kind::Context, "host: db-1.example.net", false),
            (
                7_000,
                Kind::Note,
                "input at a password prompt not recorded",
                false
            ),
            (9_000, Kind::Command, "ss -tupan", false),
        ]
    );
    // The log's facts: exit code and duration of its command; the host after the change.
    assert_eq!(events[0].exit, Some(0));
    assert_eq!(events[0].millis, Some(40));
    assert_eq!(events[0].host, "web-1.example.com");
    assert_eq!(events[4].host, "db-1.example.net");
    assert_eq!(events[1].source, Source::Block { pane: 2, block: 3 });
    assert!(matches!(
        events[0].source,
        Source::Log {
            log: 0,
            part: Some(0),
            ..
        }
    ));
}

#[test]
fn a_log_command_of_another_pane_or_time_is_not_folded() {
    let (mut panes, mut logs) = sample();
    // The block is too far from the log's command.
    panes[0].blocks[0].started = T0 + 5_000 + SAME_COMMAND_MS + 1;
    let events = merge(&panes, &logs);
    assert_eq!(
        events.iter().filter(|event| event.text == "uptime").count(),
        2
    );
    // A log of no pane folds nothing.
    panes[0].blocks[0].started = T0 + 5_400;
    logs[0].pane = None;
    let events = merge(&panes, &logs);
    assert_eq!(
        events.iter().filter(|event| event.text == "uptime").count(),
        2
    );
}

#[test]
fn hostile_texts_become_one_short_line_and_the_list_is_bounded() {
    let panes = vec![PaneBlocks {
        pane: 1,
        label: "evil\n\u{202e}title".into(),
        context: ctx("p\u{1b}[31m", "h", "u"),
        blocks: (0..(MAX_EVENTS as u64 + 10))
            .map(|n| block(n, T0 + n, &"x".repeat(MAX_TEXT_CHARS * 2), None))
            .collect(),
    }];
    let events = merge(&panes, &[]);
    assert_eq!(events.len(), MAX_EVENTS);
    // The newest are kept.
    assert_eq!(events[0].at, T0 + 10);
    assert_eq!(events[0].label, "evil title");
    assert!(!events[0].pane.contains('\u{1b}'));
    assert!(events[0].text.chars().count() <= MAX_TEXT_CHARS + 1);
}

#[test]
fn a_log_without_times_gives_no_events() {
    let log = format::parse("# Patina output log\njust some output\nmore\n");
    assert_eq!(log.kind, LogKind::Legacy);
    let logs = vec![PaneLog {
        pane: None,
        label: "x".into(),
        log: Arc::new(log),
    }];
    assert!(merge(&[], &logs).is_empty());
}

#[test]
fn filters_by_pane_host_kind_and_text() {
    let (panes, logs) = sample();
    let events = merge(&panes, &logs);
    let all = Filter::default();
    assert_eq!(all.apply(&events).len(), events.len());
    let pane = Filter {
        pane: Some("2: db · db-2".into()),
        ..Filter::default()
    };
    assert_eq!(pane.apply(&events), [1]);
    let host = Filter {
        host: Some("db-1.example.net".into()),
        ..Filter::default()
    };
    assert_eq!(host.apply(&events), [3, 4]);
    let kinds = Filter {
        kinds: [Kind::Command].into(),
        ..Filter::default()
    };
    assert_eq!(kinds.apply(&events), [1, 2, 5]);
    let text = Filter {
        text: "  UPTIME ".into(),
        ..Filter::default()
    };
    assert_eq!(text.apply(&events), [2]);
    // The text also finds the user and where.
    let user = Filter {
        text: "root".into(),
        ..Filter::default()
    };
    assert_eq!(user.apply(&events), [1]);
    let both = Filter {
        kinds: [Kind::Command, Kind::Logged].into(),
        text: "s".into(),
        ..Filter::default()
    };
    assert_eq!(both.apply(&events), [0, 2, 5]);
    let (labels, hosts) = labels_and_hosts(&events);
    assert_eq!(labels, ["1: web · web-1", "2: db · db-2"]);
    assert_eq!(
        hosts,
        ["db-1.example.net", "db-2.example.net", "web-1.example.com"]
    );
}

#[test]
fn added_events_are_found_in_the_case_file() {
    let (panes, logs) = sample();
    let events = merge(&panes, &logs);
    let mut case_entries = Vec::new();
    let open = Draft {
        title: "ops-day".into(),
        ..Draft::default()
    };
    case_entries.push(case::next_entry("INC-7", None, &open, T0));
    let mut case = Case {
        entries: case_entries,
        broken: None,
    };
    assert!(events.iter().all(|event| !in_case(&case, event)));
    for event in [&events[2], &events[4]] {
        let entry = case::next_entry(
            "INC-7",
            case.entries.last(),
            &draft(event, "10:00 up 3 days".into()),
            T0 + 60_000,
        );
        case.entries.push(entry);
    }
    let found: Vec<bool> = events.iter().map(|event| in_case(&case, event)).collect();
    assert_eq!(found, [false, false, true, false, true, false]);
    assert_eq!(in_case_all(&case, &events), found);
    // The entries hold what the events said.
    let block = &case.entries[1];
    assert_eq!(block.kind, CaseKind::Block);
    assert_eq!(block.title, "uptime");
    assert_eq!(block.text, "10:00 up 3 days");
    assert_eq!(block.when, Some(T0 + 5_400));
    assert_eq!(block.pane, "web-1");
    let note = &case.entries[2];
    assert_eq!(note.kind, CaseKind::Note);
    assert_eq!(note.text, "input at a password prompt not recorded");
    // Another pane with the same command at the same time is another event.
    let mut other = events[2].clone();
    other.pane = "web-9".into();
    assert!(!in_case(&case, &other));
}

#[test]
fn a_logged_command_brings_its_output_from_the_log() {
    let (_, logs) = sample();
    assert_eq!(
        log_output(&logs[0].log, 1, 1000),
        ("10:00 up 3 days".to_owned(), false)
    );
    assert_eq!(log_output(&logs[0].log, 1, 4), ("10:0".to_owned(), true));
    assert_eq!(log_output(&logs[0].log, 99, 1000), (String::new(), false));
}

#[test]
fn times_are_shown_in_local_time_and_utc() {
    assert_eq!(utc_text(T0 + 1_234), "2026-12-25 10:00:01.234 UTC");
    assert_eq!(local_text(T0 + 1_234, 3600), "2026-12-25 11:00:01.234 +01");
    assert_eq!(local_text(T0, -9000), "2026-12-25 07:30:00.000 -02:30");
    assert_eq!(row_time(T0, 3600), "11:00:00 +01 · 10:00:00 UTC");
}

#[test]
fn csv_cells_cannot_become_formulas() {
    assert_eq!(csv_cell("=1+1"), "\"'=1+1\"");
    assert_eq!(csv_cell("+x"), "\"'+x\"");
    assert_eq!(csv_cell("-x"), "\"'-x\"");
    assert_eq!(csv_cell("@SUM(A1)"), "\"'@SUM(A1)\"");
    assert_eq!(csv_cell("say \"hi\", ok"), "\"say \"\"hi\"\", ok\"");
    assert_eq!(csv_cell("ls -la"), "\"ls -la\"");
}

/// The exports of the sample (the second and fifth event in the case), compared with the
/// golden files. `PATINA_WRITE_GOLDEN=1` writes them instead.
fn golden(name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/timeline")
        .join(name);
    if std::env::var_os("PATINA_WRITE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(actual, expected, "{name}");
}

fn exported(format: Format, categories: &[Category]) -> Rendered {
    let (panes, logs) = sample();
    let mut events = merge(&panes, &logs);
    // A hostile command: Markdown, a formula, a quote.
    events[5].text =
        "=cmd|' /C calc'!A0 [x](https://example.com) ``` \"q\" ping 198.51.100.7".into();
    let shown: Vec<&Event> = events.iter().collect();
    let in_case = [false, true, false, false, true, false];
    let options = redact::Options {
        categories: categories.iter().copied().collect(),
        ..redact::Options::default()
    };
    let meta = Meta {
        version: "9.9.9",
        language: Lang::En,
        now: T0 + 3_600_000,
    };
    render(&shown, &in_case, format, options, &meta, &|_| 3600)
}

#[test]
fn the_exports_match_the_golden_files() {
    for format in Format::ALL {
        let rendered = exported(format, &[]);
        assert_eq!(rendered.counts.values().sum::<usize>(), 0);
        golden(&format!("plain.{}", format.extension()), &rendered.text);
    }
    let json: serde_json::Value =
        serde_json::from_str(&exported(Format::Json, &[]).text).expect("valid JSON");
    assert_eq!(json["format"], JSON_FORMAT);
    assert_eq!(json["events"].as_array().map(Vec::len), Some(6));
    assert_eq!(json["events"][1]["in_case"], true);
}

#[test]
fn the_exports_are_redacted_like_the_evidence_log() {
    let categories = [Category::Ip, Category::Host, Category::User];
    for format in Format::ALL {
        let rendered = exported(format, &categories);
        assert!(rendered.counts.values().sum::<usize>() > 0);
        for secret in [
            "198.51.100.7",
            "web-1.example.com",
            "db-1.example.net",
            "ops",
        ] {
            assert!(
                !rendered.text.contains(secret),
                "{format:?}: {secret}\n{}",
                rendered.text
            );
        }
        golden(&format!("redacted.{}", format.extension()), &rendered.text);
    }
}

// ---- Attack tests (security review C5) ----

/// An event whose every field is hostile.
fn hostile_event(field: &str) -> Event {
    Event {
        at: T0,
        kind: Kind::Command,
        label: field.into(),
        pane: field.into(),
        host: field.into(),
        user: field.into(),
        text: field.into(),
        exit: Some(1),
        millis: Some(5),
        source: Source::Block { pane: 1, block: 1 },
        logged: false,
    }
}

fn render_one(event: &Event, format: Format, categories: &[Category]) -> Rendered {
    let options = redact::Options {
        categories: categories.iter().copied().collect(),
        ..redact::Options::default()
    };
    let meta = Meta {
        version: "9.9.9",
        language: Lang::En,
        now: T0,
    };
    render(&[event], &[false], format, options, &meta, &|_| 0)
}

#[test]
fn every_csv_column_is_guarded_against_formulas() {
    for field in [
        "=1+1",
        "+1+1",
        "-1+1",
        "@SUM(1)",
        "\t=1",
        "\r=1",
        "=cmd|' /C calc'!A0",
    ] {
        let rendered = render_one(&hostile_event(field), Format::Csv, &[]);
        let row = rendered.text.split("\r\n").nth(1).expect("a row");
        // Every cell is quoted; a guarded one starts with `"'`.
        for cell in row.split("\",\"") {
            let cell = cell.trim_matches('"');
            assert!(
                !cell.starts_with(['=', '+', '-', '@', '\t', '\r']),
                "{field:?} in {row:?}"
            );
        }
        // The text and the where/pane/host/user cells carry the guard.
        assert!(row.matches("\"'").count() >= 5, "{field:?} -> {row:?}");
    }
}

#[test]
fn markdown_cannot_be_broken_out_of_by_names_or_commands() {
    let evil = "[click](https://evil.example) ![i](x) <b>x</b> | `x` ***";
    let mut event = hostile_event(evil);
    event.text = "echo ``` ~~~ \n# heading".into();
    let text = render_one(&event, Format::Markdown, &[]).text;
    // The names are escaped: none of the characters that make a link, a tag, a table cell or
    // emphasis stands bare in the line that holds them.
    let line = text
        .lines()
        .find(|line| line.contains("Host:"))
        .expect("the line with the names");
    let mut escaped = false;
    for c in line.chars() {
        assert!(
            escaped || !matches!(c, '[' | ']' | '<' | '>' | '|' | '`' | '*'),
            "{c:?} bare in {line}"
        );
        escaped = !escaped && c == '\\';
    }
    // The command sits in a fence longer than any run of backticks inside it, on lines of
    // its own (the line break in it cannot become a heading).
    let open = text
        .lines()
        .find(|line| line.starts_with("````"))
        .expect("a fence of four or more backticks");
    assert!(
        open.chars().take_while(|c| *c == '`').count() >= 4,
        "{open}"
    );
    assert_eq!(
        text.lines().filter(|line| line.starts_with("````")).count(),
        2
    );
}

#[test]
fn redaction_reaches_every_field_of_every_format() {
    let mut event = hostile_event("x");
    event.label = "1: web · web-9.example.com".into();
    event.pane = "web-9.example.com".into();
    event.host = "web-9.example.com".into();
    event.user = "alice".into();
    event.text = "ssh alice@web-9.example.com 198.51.100.7 token=s3cr3t-Value-123456".into();
    for format in Format::ALL {
        let rendered = render_one(&event, format, &Category::ALL);
        for secret in ["web-9.example.com", "alice", "198.51.100.7"] {
            assert!(
                !rendered.text.contains(secret),
                "{format:?}: {secret} in\n{}",
                rendered.text
            );
        }
    }
}

#[test]
fn json_stays_valid_whatever_the_fields_hold() {
    for field in [
        "\u{0}\u{1b}[2J",
        "\"\\",
        "\u{2028}\u{202e}",
        "é\u{10ffff}",
        "}]{[",
    ] {
        let rendered = render_one(&hostile_event(field), Format::Json, &[]);
        let value: serde_json::Value = serde_json::from_str(&rendered.text).expect("valid JSON");
        assert_eq!(value["events"].as_array().map(Vec::len), Some(1));
    }
}

#[test]
fn export_paths_are_absolute_named_and_never_dot_files() {
    let home = std::path::Path::new("/home/ops");
    let md = Format::Markdown;
    for (typed, ok) in [
        ("~/t.md", true),
        ("/tmp/t.md", true),
        ("/tmp/t.MD", true),
        ("t.md", false),
        ("./t.md", false),
        ("~/.t.md", false),
        ("~/t.csv", false),
        ("~/t.md\n", true),
        ("~/t\u{0}.md", false),
        ("~/t\u{1b}.md", false),
        ("~/", false),
        ("~", false),
        ("/", false),
        ("", false),
        ("~/a/.md", false),
    ] {
        assert_eq!(
            super::export_path(typed, Some(home), md).is_ok(),
            ok,
            "{typed:?}"
        );
    }
    assert!(super::export_path("~/t.md", None, md).is_err());
    assert!(super::export_path(&format!("/{}.md", "a".repeat(5000)), Some(home), md).is_err());
}

#[test]
fn a_case_entry_made_from_an_event_is_cleaned_like_any_other() {
    // Titles and notes of events are one line; drafts keep no control character and the
    // output is the caller's (cut to what an entry holds).
    let mut event = hostile_event("x");
    event.text = "ls\u{1b}[31m -la\u{202e}".into();
    let (panes, _) = sample();
    let cleaned = merge(
        &[PaneBlocks {
            blocks: vec![block(1, T0, &event.text, None)],
            ..panes[0].clone()
        }],
        &[],
    );
    let draft = draft(&cleaned[0], String::new());
    assert!(
        !draft.title.chars().any(char::is_control),
        "{:?}",
        draft.title
    );
    assert!(!draft.title.contains('\u{202e}'));
}
