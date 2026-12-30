// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the semantic search with the fake AI server on 127.0.0.1 (never the real network).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::*;
use crate::modules::ai::fake_server::Server;
use crate::modules::ai::log::RequestLog;
use crate::modules::ai::provider::Config;
use crate::test_dir::TempDir;

/// Runs the work that was started, as its threads would, until none is left.
fn run_jobs(app: &mut App) {
    for _ in 0..50 {
        let jobs = std::mem::take(&mut app.ai.jobs);
        if jobs.is_empty() {
            return;
        }
        for job in jobs {
            let mut messages = Vec::new();
            job(&mut |message| messages.push(message));
            for message in messages {
                let _ = app.update(message);
            }
        }
    }
    panic!("the work never ends");
}

fn ui(app: &mut App, message: Msg) {
    let _ = app.update(panel_message(message));
}

fn provider(url: &str) -> Provider {
    Provider {
        id: "p1".into(),
        name: "Ollama here".into(),
        kind: crate::modules::ai::provider::Kind::Ollama,
        url: url.into(),
        model: "llama3:8b".into(),
        approved: Some(url.into()),
    }
}

const LOG: &str = "# Patina evidence log 1\n\
    # Started: 2026-12-25T09:59:58.000Z\n\
    # Host: db-live-1.example.com\n\
    2026-12-25T10:00:01.123Z $ df -h\n\
    2026-12-25T10:00:01.130Z | /dev/sda1 100% full disk\n\
    2026-12-25T10:00:01.300Z = 1 177\n\
    2026-12-25T10:00:10.000Z $ systemctl restart nginx\n\
    2026-12-25T10:00:10.200Z = 0 200\n";

/// An app with the search on, `provider` set up, the index, the request log and the
/// recordings (one evidence log, one case) under `dir`, and two commands in the history.
fn app_in(dir: &Path, provider: Provider) -> App {
    let mut app = crate::test_env::app();
    app.ai.config = Config {
        enabled: true,
        providers: vec![provider],
    };
    app.ai.log = Arc::new(Mutex::new(RequestLog::open(Some(&dir.join("state")))));
    app.settings.search.enabled = true;
    app.semsearch.folder = Some(search_index::folder(&dir.join("state")));
    let logs = dir.join("logs");
    std::fs::create_dir(&logs).unwrap();
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(logs.join("web-1-20261225-095958.log"), LOG).unwrap();
    crate::modules::case::file::store::create(
        &crate::modules::case::file::store::folder(&logs),
        "INC-7",
        "Nginx restart loop",
        1_798_192_800_000,
    )
    .unwrap();
    app.settings.recording.folder = logs.to_string_lossy().into_owned();
    let _ = app
        .editor_history
        .record("", 1_766_519_000, "cargo build --release");
    let _ = app
        .editor_history
        .record("web01", 1_766_519_340, "tail -f /var/log/syslog");
    app
}

fn embed_requests(server: &Server) -> usize {
    server
        .seen()
        .iter()
        .filter(|seen| seen.path == "/api/embed")
        .count()
}

#[test]
fn the_index_is_built_searched_kept_up_to_date_and_deleted() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_in(dir.path(), provider(&server.url()));
    // Opening the panel reads the index (none yet) and builds it.
    ui(&mut app, Msg::Show);
    assert!(app.w.sidebar.shows(sidebar::Panel::Search));
    run_jobs(&mut app);
    let index = app.semsearch.index.clone().expect("read");
    // Two commands, two log commands, the case's first entry.
    assert_eq!(index.len(), 5, "{:?}", app.semsearch.status);
    assert_eq!(index.dims, crate::modules::ai::fake_server::DIMS);
    assert_eq!(
        app.semsearch.status.as_deref(),
        Some("The index is up to date: 5 pieces.")
    );
    // On disk: private, no text of the sources.
    let folder = app.semsearch.folder.clone().unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&folder), 0o700);
    let meta = std::fs::read_to_string(folder.join("index.jsonl")).unwrap();
    assert_eq!(mode(&folder.join("index.jsonl")), 0o600);
    assert_eq!(mode(&folder.join("vectors.f32")), 0o600);
    for text in ["cargo build", "syslog", "df -h", "nginx", "Nginx"] {
        assert!(!meta.contains(text), "{text} in {meta}");
    }
    // Every request went through the gate into the request log, as "embed".
    assert!(embed_requests(&server) >= 1);
    let logged = app
        .ai
        .log
        .lock()
        .unwrap()
        .entries()
        .cloned()
        .collect::<Vec<_>>();
    assert!(logged
        .iter()
        .all(|entry| entry.purpose == "embed" && entry.outcome == "ok"));
    assert!(server.seen()[0]
        .body
        .contains("\"model\":\"nomic-embed-text\""));

    // A question: the log's command with the full disk comes first.
    ui(&mut app, Msg::Query("full disk".into()));
    ui(&mut app, Msg::Search);
    run_jobs(&mut app);
    let results = &app.w.search.results;
    assert!(!results.is_empty(), "{:?}", app.w.search.notice);
    assert_eq!(results[0].kind, Kind::Evidence);
    assert!(results[0].text.starts_with("$ df -h"));
    let _ = app.view();

    // A history result goes into the input, without Enter.
    ui(&mut app, Msg::Query("cargo build".into()));
    ui(&mut app, Msg::Search);
    run_jobs(&mut app);
    let at = app
        .w
        .search
        .results
        .iter()
        .position(|hit| hit.kind == Kind::History && hit.text == "cargo build --release")
        .expect("the command is found");
    ui(&mut app, Msg::Open(at));
    assert_eq!(app.focused().line.line(), "cargo build --release");

    // Nothing changed: an update sends nothing.
    let before = embed_requests(&server);
    ui(&mut app, Msg::Update);
    run_jobs(&mut app);
    assert_eq!(embed_requests(&server), before);
    // A new command: only it is sent.
    let _ = app
        .editor_history
        .record("", 1_766_519_999, "journalctl -u nginx");
    ui(&mut app, Msg::Update);
    run_jobs(&mut app);
    assert_eq!(embed_requests(&server), before + 1);
    assert_eq!(app.semsearch.index.as_ref().unwrap().len(), 6);
    let last = server.seen().last().unwrap().body.clone();
    assert!(last.contains("journalctl") && !last.contains("cargo"));
    // The index read back from disk is the one in memory.
    let read = search_index::load(&folder).unwrap().unwrap();
    assert_eq!(&read, app.semsearch.index.as_deref().unwrap());

    // Deleting asks first, then removes the files.
    ui(&mut app, Msg::AskDelete(true));
    assert!(app.w.search.confirm_delete);
    let _ = app.view();
    ui(&mut app, Msg::ConfirmDelete);
    run_jobs(&mut app);
    assert!(!folder.exists());
    assert!(app.semsearch.index.as_ref().unwrap().is_empty());
    assert!(app.w.search.results.is_empty());
    assert_eq!(
        app.semsearch.status.as_deref(),
        Some("The search index is deleted.")
    );
}

#[test]
fn a_case_result_opens_its_card_at_the_entry() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_in(dir.path(), provider(&server.url()));
    ui(&mut app, Msg::Show);
    run_jobs(&mut app);
    ui(&mut app, Msg::Query("nginx restart loop".into()));
    ui(&mut app, Msg::Search);
    run_jobs(&mut app);
    let at = app
        .w
        .search
        .results
        .iter()
        .position(|hit| hit.kind == Kind::Case)
        .expect("the case is found");
    assert_eq!(
        app.w.search.results[at].source,
        "INC-7 · Nginx restart loop"
    );
    ui(&mut app, Msg::Open(at));
    // The card opens at the entry; the case is read on a thread and then shown.
    let card = app.w.case_card.as_ref().expect("the card");
    assert_eq!(card.focus_entry, Some(1));
}

#[test]
fn an_evidence_result_opens_the_log_at_its_line() {
    let dir = TempDir::new();
    let path = dir.join("a.log");
    std::fs::write(&path, LOG).unwrap();
    let (text, line, cut) = semsearch::evidence_view(&path, 3).unwrap();
    assert!(!cut);
    assert_eq!(
        text.lines().nth(line - 1),
        Some("2026-12-25T10:00:10.000Z $ systemctl restart nginx")
    );
}

#[test]
fn nothing_is_sent_while_the_search_is_off_or_without_a_local_ollama() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_in(dir.path(), provider(&server.url()));
    app.settings.search.enabled = false;
    ui(&mut app, Msg::Show);
    ui(&mut app, Msg::Update);
    ui(&mut app, Msg::Query("disk".into()));
    ui(&mut app, Msg::Search);
    run_jobs(&mut app);
    assert_eq!(server.connections(), 0);
    assert!(app.w.search.notice.is_some());
    let _ = app.view();
    // On, but the only provider is not on this computer: refused before any connection.
    app.settings.search.enabled = true;
    app.ai.config.providers = vec![provider("https://ollama.example.org")];
    ui(&mut app, Msg::Update);
    run_jobs(&mut app);
    assert_eq!(
        app.semsearch.status.as_deref(),
        Some("No approved Ollama server on this computer: add one in Settings → AI assistant.")
    );
    // And the gate refuses such a request whoever sends it.
    let route: Route = Arc::new(|_| Message::Sidebar(sidebar::Msg::Close));
    let remote = app.ai.config.providers[0].clone();
    assert!(matches!(
        app.ai_request(gate::Request::embed(remote, vec!["x".into()]), route),
        Err(gate::Refused::NotLocal)
    ));
    assert!(app.ai.jobs.is_empty());
}

#[test]
fn the_settings_section_switches_chooses_and_deletes_after_asking() {
    use crate::settings_search::{Msg as SettingsMsg, State as SettingsState};
    use crate::settings_ui::{Category, Change, Message as UiMessage, Outcome};
    let mut state = SettingsState::default();
    assert!(!state.update(SettingsMsg::AskDelete(true)));
    assert!(state.confirm_delete);
    assert!(state.update(SettingsMsg::ConfirmDelete));
    assert!(!state.confirm_delete);
    // In the dialog: the confirmed question becomes the application's work.
    let mut app = crate::test_env::app();
    app.open_settings();
    let _ = app.settings_message(UiMessage::Select(Category::Ai));
    let settings = app.settings.clone();
    let keymap = app.keymap.clone();
    let dialog = app.settings_dialog.as_mut().unwrap();
    let outcome = dialog.update(
        UiMessage::Search(SettingsMsg::ConfirmDelete),
        &settings,
        &keymap,
    );
    assert_eq!(outcome, Outcome::DeleteSearchIndex);
    let changed = Change::SearchModel("mxbai-embed-large".into()).applied_to(&settings);
    assert_eq!(changed.search.model, "mxbai-embed-large");
    assert!(
        Change::SearchEnabled(true)
            .applied_to(&settings)
            .search
            .enabled
    );
    // The config file keeps them; a model name that is none falls back.
    let text = crate::config::serialize(&changed);
    assert!(text
        .contains("[search]\nenabled = false\nprovider = \"\"\nmodel = \"mxbai-embed-large\"\n"));
    assert_eq!(crate::config::parse(&text).settings.search, changed.search);
    let report = crate::config::parse("[search]\nenabled = true\nmodel = \"two words\"\n");
    assert!(report.settings.search.enabled);
    assert_eq!(
        report.settings.search.model,
        crate::config::DEFAULT_SEARCH_MODEL
    );
    assert_eq!(report.notices.len(), 1);
}

#[test]
fn snippets_are_masked_before_they_are_cut() {
    let long = format!("{} secret-host.example.net", "x".repeat(SNIPPET_CHARS));
    assert!(snippet_text(&long).chars().count() <= SNIPPET_CHARS + 1);
    let text = "one\n\n two\nthree\nfour";
    assert_eq!(snippet_text(text), "one\ntwo\nthree");
}

#[test]
fn a_history_kept_off_the_disk_stays_out_of_the_index() {
    let mut app = crate::test_env::app();
    let max = app.settings.editor.history_max;
    let _ = app
        .editor_history
        .set_mode(crate::config::HistoryMode::Memory, max, false);
    let _ = app.editor_history.record("db-7", 1, "systemctl restart db");
    assert!(
        app.search_history().is_empty(),
        "the index would write it to disk"
    );
    let _ = app
        .editor_history
        .set_mode(crate::config::HistoryMode::File, max, false);
    assert!(!app.search_history().is_empty());
}

/// Results from a case file that is not open and from an evidence log name their hosts and
/// users: while presenting, the masking knows them (the list, and the log a result opens).
#[test]
fn the_names_of_results_are_masked_while_presenting() {
    use crate::modules::case::file::{store, Draft, Kind as CaseKind};
    let dir = TempDir::new();
    let logs = dir.join("logs");
    std::fs::create_dir(&logs).unwrap();
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o700)).unwrap();
    let log =
        LOG.replace("db-live-1.example.com", "lb-four") + "2026-12-25T10:00:11.000Z @ user dora\n";
    let log_name = "lb-four-20261225-095958.log";
    std::fs::write(logs.join(log_name), log).unwrap();
    let cases = store::folder(&logs);
    let (path, _) = store::create(&cases, "INC-9", "Outage", 1_798_192_800_000).unwrap();
    let draft = Draft {
        kind: Some(CaseKind::Note),
        host: "pg-seven".into(),
        user: "carol".into(),
        text: "vacuum stuck".into(),
        ..Draft::default()
    };
    let case = store::append(&path, &draft, 1_798_192_801_000).unwrap();
    let case_name = path.file_name().unwrap().to_str().unwrap().to_owned();
    let mut found: Vec<(search_index::Entry, f32)> = semsearch::case_pieces(&case_name, &case)
        .into_iter()
        .map(|piece| (piece.entry, 0.9))
        .collect();
    let read = crate::modules::case::evidence::store::read_log(&logs.join(log_name)).unwrap();
    found.extend(
        semsearch::evidence_pieces(log_name, &read)
            .into_iter()
            .map(|piece| (piece.entry, 0.8)),
    );
    let folders = semsearch::Folders {
        evidence: Some(logs.clone()),
        cases: Some(cases),
    };
    let hits = semsearch::resolve(&found, &Vec::new(), &folders);
    assert!(hits.iter().any(|hit| hit.kind == Kind::Case));
    assert!(hits.iter().any(|hit| hit.kind == Kind::Evidence));

    let mut app = crate::test_env::app();
    app.settings.presentation.mask = crate::modules::case::evidence::redact::Category::ALL.to_vec();
    let gen = app.w.search.gen;
    ui(
        &mut app,
        Msg::Resolved {
            gen,
            hits: Reply::new(hits),
        },
    );
    let _ = app.present_toggle();
    let masker = app.present_masker().expect("presenting");
    for name in ["pg-seven", "carol", "lb-four", "dora"] {
        assert!(
            masker.text(name).contains(crate::present::MASK),
            "{name} is masked"
        );
    }
    // The names stay known when the results are gone (a log a result opened stays open).
    app.w.search.results.clear();
    let _ = app.present_toggle();
    let _ = app.present_toggle();
    let masker = app.present_masker().expect("presenting");
    assert!(masker.text("pg-seven").contains(crate::present::MASK));
}
