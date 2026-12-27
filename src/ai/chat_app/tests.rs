// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the AI chat with a fake AI server on 127.0.0.1 (never the real network).

use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::keyboard::{Key, Modifiers};

use super::*;
use crate::ai::fake_server::Server;
use crate::ai::log::RequestLog;
use crate::ai::provider::{Config, Kind, Provider};
use crate::plugin::secret::MemoryStore;
use crate::settings_ai::{Field, Msg as PageMsg};
use crate::settings_ui::{Category, Message as UiMessage};
use crate::test_dir::TempDir;
use crate::test_env::key_press;

/// Runs the work the chat started, as its threads would, until none is left.
fn run_jobs(app: &mut App) {
    for _ in 0..20 {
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

fn provider(kind: Kind, url: &str, approved: bool) -> Provider {
    Provider {
        id: "p1".into(),
        name: "Here".into(),
        kind,
        url: url.into(),
        model: "llama3:8b".into(),
        approved: approved.then(|| url.to_owned()),
    }
}

/// An app with the assistant on, `provider` set up, and the request log in `state`.
fn app_with(provider: Provider, state: &std::path::Path) -> App {
    let mut app = crate::test_env::app();
    app.ai.config = Config {
        enabled: true,
        providers: vec![provider],
    };
    app.ai.log = Arc::new(Mutex::new(RequestLog::open(Some(state))));
    app
}

/// Ctrl+Shift+Alt+A.
fn shortcut(app: &mut App) {
    let _ = app.update(key_press(
        Key::Character("A".into()),
        Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
        None,
    ));
}

fn ask(app: &mut App, question: &str) {
    ui(app, Msg::Question(question.into()));
    ui(app, Msg::Send);
}

fn last_turn(app: &App) -> &Turn {
    app.w.ai.chat.turns.last().expect("a question")
}

fn log_entries(app: &App) -> Vec<log::Entry> {
    app.ai.log.lock().unwrap().entries().cloned().collect()
}

/// A finished command block `command` with `output` in the focused pane.
fn finished_block(app: &App, command: &str, output: &str) -> BlockRef {
    let session = &app.focused().session;
    crate::blocks::tests::feed_session(
        session,
        &crate::blocks::tests::command_output(command, output, 2),
    );
    crate::blocks::tests::feed_session(session, "\x1b]133;A\x07$ \x1b]133;B\x07");
    BlockRef {
        pane: app.focused().id,
        block: session.take_finished()[0].block.id,
    }
}

#[test]
fn a_chat_round_trip_with_both_apis_streams_the_answer() {
    for (kind, url_suffix, path) in [
        (Kind::Ollama, "", "/api/chat"),
        (Kind::OpenAi, "/v1", "/v1/chat/completions"),
    ] {
        let server = Server::start();
        server.set_reply("Disk full. Free space first.");
        let state = TempDir::new();
        let url = format!("{}{url_suffix}", server.url());
        let mut app = app_with(provider(kind, &url, true), &state.join("state"));
        shortcut(&mut app);
        assert!(app.w.sidebar.shows(sidebar::Panel::Ai) && app.w.sidebar.focused);
        let _ = app.view();
        ask(&mut app, "why does this fail?");
        assert_eq!(last_turn(&app).state, TurnState::Waiting);
        assert!(app.w.ai.question.is_empty());
        let _ = app.view();
        run_jobs(&mut app);
        let turn = last_turn(&app);
        assert_eq!(turn.answer, "Disk full. Free space first.");
        assert!(matches!(turn.state, TurnState::Answered { .. }), "{kind:?}");
        let seen = server.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            (seen[0].method.as_str(), seen[0].path.as_str()),
            ("POST", path)
        );
        let body: serde_json::Value = serde_json::from_str(&seen[0].body).unwrap();
        assert_eq!(body["model"], "llama3:8b");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["content"], "why does this fail?");
        // No key saved: no Authorization header.
        assert_eq!(seen[0].header("authorization"), None);
        // One line in the request log, with sizes and nothing of the content.
        let entries = log_entries(&app);
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(
            (
                entry.purpose.as_str(),
                entry.outcome.as_str(),
                entry.level.as_str()
            ),
            ("chat", "ok", "-")
        );
        assert_eq!(entry.sent, seen[0].body.len() as u64);
        assert!(entry.received > 0);
        // A second question sends the first with its answer.
        ask(&mut app, "and then?");
        run_jobs(&mut app);
        let body: serde_json::Value = serde_json::from_str(&server.seen()[1].body).unwrap();
        assert_eq!(body["messages"].as_array().unwrap().len(), 4);
        assert_eq!(
            body["messages"][2]["content"],
            "Disk full. Free space first."
        );
        let _ = app.view();
    }
}

#[test]
fn nothing_is_attached_unless_the_user_attaches_it() {
    let server = Server::start();
    let state = TempDir::new();
    let mut app = app_with(
        provider(Kind::Ollama, &server.url(), true),
        &state.join("s"),
    );
    crate::blocks::tests::feed_session(&app.focused().session, "secret-output-4711\r\n");
    shortcut(&mut app);
    ask(&mut app, "hello");
    run_jobs(&mut app);
    assert!(!server.seen()[0].body.contains("secret-output-4711"));
    assert!(last_turn(&app).attachments.is_empty());
    // Attached by hand: shown first, removable, then sent.
    ui(&mut app, Msg::AttachOutput);
    assert_eq!(app.w.ai.chat.pending.len(), 1);
    assert!(app.w.ai.chat.pending[0].text.contains("secret-output-4711"));
    ui(&mut app, Msg::Detach(0));
    assert!(app.w.ai.chat.pending.is_empty());
    ask(&mut app, "still nothing?");
    run_jobs(&mut app);
    assert!(!server.seen()[1].body.contains("secret-output-4711"));
    ui(&mut app, Msg::AttachOutput);
    let _ = app.view();
    ask(&mut app, "what is this?");
    run_jobs(&mut app);
    let body = &server.seen()[2].body;
    assert!(body.contains("secret-output-4711"));
    assert!(body.contains("Terminal output (last 100 lines)"));
    assert!(app.w.ai.chat.pending.is_empty(), "sent with the question");
    // Nothing selected, no block: a note, nothing attached.
    ui(&mut app, Msg::AttachSelection);
    ui(&mut app, Msg::AttachBlock);
    assert!(app.w.ai.chat.pending.is_empty());
    assert!(app.w.ai.notice.is_some());
}

#[test]
fn the_block_menu_attaches_its_block() {
    let server = Server::start();
    let state = TempDir::new();
    let mut app = app_with(
        provider(Kind::Ollama, &server.url(), true),
        &state.join("s"),
    );
    let target = finished_block(&app, "make", "error: no rule\r\n");
    let _ = app.update(Message::Menu(crate::menu::Message::Block(
        crate::menu::BlockOp::AskAi,
        target,
    )));
    assert!(app.w.sidebar.shows(sidebar::Panel::Ai));
    assert_eq!(app.w.ai.chat.pending.len(), 1);
    assert!(app.w.ai.chat.pending[0].text.starts_with("$ make"));
    assert!(app.w.ai.chat.pending[0].text.contains("error: no rule"));
    // The menu offers it while the assistant is ready.
    let mut menu = crate::menu::State {
        block: Some(target),
        ..crate::menu::State::at(iced::Point::ORIGIN)
    };
    app.finish_menu(target.pane, &mut menu);
    assert!(menu.setup.ai);
    let ask_ai = crate::menu::Message::Block(crate::menu::BlockOp::AskAi, target);
    assert!(crate::menu::extras(&menu)
        .iter()
        .any(|extra| extra.message == ask_ai));
    app.ai.config.enabled = false;
    app.finish_menu(target.pane, &mut menu);
    assert!(!menu.setup.ai, "not offered while the assistant is off");
}

#[test]
fn a_command_goes_into_the_input_without_enter() {
    let server = Server::start();
    server.set_reply(
        "Check it:\n```sh\ndf -h /var\n```\nand\n```sh\nfor d in a b; do\n  du -sh $d\ndone\n```\n",
    );
    let state = TempDir::new();
    let mut app = app_with(
        provider(Kind::Ollama, &server.url(), true),
        &state.join("s"),
    );
    shortcut(&mut app);
    ask(&mut app, "disk?");
    run_jobs(&mut app);
    let TurnState::Answered { commands, .. } = &last_turn(&app).state else {
        panic!("answered");
    };
    assert_eq!(commands.len(), 2);
    let _ = app.view();
    ui(
        &mut app,
        Msg::PutIntoInput {
            turn: 0,
            command: 0,
        },
    );
    assert_eq!(app.focused().line.line(), "df -h /var");
    assert!(!app.w.sidebar.focused, "the keys go back to the terminal");
    // Nothing ran: no command block ended.
    std::thread::sleep(Duration::from_millis(200));
    assert!(app.focused().session.take_finished().is_empty());
    // Several lines into a shell without bracketed paste (the tests' shell): refused.
    let before = app.focused().line.line().to_owned();
    ui(
        &mut app,
        Msg::PutIntoInput {
            turn: 0,
            command: 1,
        },
    );
    assert_eq!(app.focused().line.line(), before);
}

#[test]
fn unapproved_and_plain_http_providers_are_refused_before_any_connection() {
    let server = Server::start();
    let state = TempDir::new();
    let mut app = app_with(
        provider(Kind::Ollama, &server.url(), false),
        &state.join("s"),
    );
    shortcut(&mut app);
    ask(&mut app, "anyone?");
    assert!(app.ai.jobs.is_empty());
    assert!(app.w.ai.chat.turns.is_empty());
    assert!(app.w.ai.notice.is_some());
    // Approved for another URL: refused too.
    app.ai.config.providers[0].approved = Some("http://127.0.0.1:1".into());
    let unapproved = app.ai.config.providers[0].clone();
    let route: Route = Arc::new(|_| Message::Sidebar(sidebar::Msg::Close));
    let refused = app.ai_request(gate::Request::chat(unapproved, Vec::new()), route.clone());
    assert!(matches!(refused, Err(Refused::NotApproved)));
    // Plain http to another computer, even "approved" in the file.
    let plain = provider(Kind::Ollama, "http://example.org", true);
    app.ai.config.providers = vec![plain.clone()];
    let refused = app.ai_request(gate::Request::chat(plain, Vec::new()), route);
    assert!(matches!(refused, Err(Refused::Url(_))));
    // The policy forbids it: refused whatever is set up.
    app.ai.config.providers = vec![provider(Kind::Ollama, &server.url(), true)];
    crate::policy::set_policy_for_test(crate::policy::Policy {
        ai: crate::policy::AiPolicy::strictest(),
        ..crate::policy::Policy::unrestricted()
    });
    ask(&mut app, "anyone?");
    assert!(app.ai.jobs.is_empty());
    let _ = app.view();
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    // The master switch off: refused too.
    app.ai.config.enabled = false;
    ask(&mut app, "anyone?");
    assert!(app.ai.jobs.is_empty());
    assert_eq!(server.connections(), 0, "no request reached the server");
    // Every refusal of the gate is in the log, as refused, with nothing sent (the first question
    // never reached the gate: the chat had no approved provider to choose).
    let entries = log_entries(&app);
    assert_eq!(entries.len(), 4);
    assert!(entries
        .iter()
        .all(|entry| entry.outcome == "refused" && entry.sent == 0));
}

#[test]
fn the_key_goes_to_the_keyring_and_the_header_never_to_files_or_logs() {
    const KEY: &str = "sk-test-secret-4242";
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = crate::test_env::app();
    let store = Arc::new(MemoryStore::default());
    app.ai.set_store(store.clone());
    app.ai.path = Some(dir.join("config").join("ai.toml"));
    let state = dir.join("state");
    app.ai.log = Arc::new(Mutex::new(RequestLog::open(Some(&state))));
    // Settings → AI assistant: switch on, add the provider with its key, approve it.
    app.open_settings();
    let page = |app: &mut App, msg: PageMsg| {
        let _ = app.update(Message::Settings(UiMessage::Ai(msg)));
    };
    let _ = app.update(Message::Settings(UiMessage::Select(Category::Ai)));
    run_jobs(&mut app);
    let _ = app.view();
    page(&mut app, PageMsg::Enable(true));
    page(&mut app, PageMsg::Add);
    page(&mut app, PageMsg::Kind(Kind::OpenAi));
    page(&mut app, PageMsg::Edit(Field::Name, "Cloud".into()));
    page(
        &mut app,
        PageMsg::Edit(Field::Url, format!("{}/v1", server.url())),
    );
    page(&mut app, PageMsg::Edit(Field::Model, "gpt-test".into()));
    page(
        &mut app,
        PageMsg::Key(crate::plugin::secret::SecretText::new(KEY.into())),
    );
    page(&mut app, PageMsg::Save);
    assert!(
        app.ai.config.providers.is_empty(),
        "nothing before the approval"
    );
    let _ = app.view();
    page(&mut app, PageMsg::Confirm);
    run_jobs(&mut app);
    assert!(app.ai.config.enabled);
    assert!(app.ai.config.providers[0].is_approved());
    assert_eq!(store.kept("ai:p1")[0].1, KEY);
    assert_eq!(
        app.settings_dialog
            .as_ref()
            .unwrap()
            .ai
            .data
            .key_states
            .get("p1"),
        Some(&Ok(TokenState::Set))
    );
    // The models of the provider (a request through the gate).
    page(&mut app, PageMsg::ListModels);
    run_jobs(&mut app);
    assert_eq!(
        app.ai.models.get("p1"),
        Some(&Ok(vec!["gpt-mini".to_owned(), "gpt-test".to_owned()]))
    );
    let _ = app.view();
    // A chat sends the key in the header only.
    shortcut(&mut app);
    ask(&mut app, "hi");
    run_jobs(&mut app);
    let seen = server.seen();
    assert_eq!(seen.len(), 2);
    for request in &seen {
        assert_eq!(
            request.header("authorization"),
            Some(format!("Bearer {KEY}").as_str())
        );
        assert!(!request.body.contains(KEY));
    }
    // Neither the settings file nor the request log nor the state's Debug has it.
    let file = std::fs::read_to_string(dir.join("config").join("ai.toml")).unwrap();
    assert!(file.contains("gpt-test") && !file.contains(KEY));
    let log = std::fs::read_to_string(state.join(log::FILE_NAME)).unwrap();
    assert_eq!(log.lines().count(), 2);
    assert!(!log.contains(KEY));
    assert!(!format!("{:?}", app.ai).contains(KEY));
    assert!(!format!("{:?}", app.settings_dialog.as_ref().unwrap().ai).contains(KEY));
    // Removing the provider removes its key.
    app.open_settings();
    page(&mut app, PageMsg::Select("p1".into()));
    page(&mut app, PageMsg::Delete);
    page(&mut app, PageMsg::Confirm);
    run_jobs(&mut app);
    assert!(app.ai.config.providers.is_empty());
    assert!(store.kept("ai:p1").is_empty());
}

#[test]
fn the_request_log_has_no_content_and_is_private() {
    let server = Server::start();
    server.set_reply("unique-answer-text-77");
    let dir = TempDir::new();
    let state = dir.join("state");
    let mut app = app_with(provider(Kind::Ollama, &server.url(), true), &state);
    crate::blocks::tests::feed_session(&app.focused().session, "unique-output-text-66\r\n");
    shortcut(&mut app);
    ui(&mut app, Msg::AttachOutput);
    ask(&mut app, "unique-question-text-55");
    run_jobs(&mut app);
    let path = state.join(log::FILE_NAME);
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 1);
    for secret in [
        "unique-answer-text-77",
        "unique-output-text-66",
        "unique-question-text-55",
    ] {
        assert!(!text.contains(secret), "{secret}");
    }
    assert!(text.contains("\tHere\tllama3:8b\t-\tchat\t"));
    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&state), 0o700);
    // The palette's "AI request log" shows it in the panel.
    let _ = app.run_command(crate::palette_entries::Command::AiLog);
    assert!(app.w.ai.show_log);
    let _ = app.view();
}

#[test]
fn the_indicator_shows_while_a_pane_is_ai_active() {
    let server = Server::start();
    let state = TempDir::new();
    let mut app = app_with(
        provider(Kind::Ollama, &server.url(), true),
        &state.join("s"),
    );
    let pane = app.focused().id;
    crate::blocks::tests::feed_session(&app.focused().session, "out\r\n");
    assert_eq!(app.ai_indicator_text(pane), None);
    shortcut(&mut app);
    assert_eq!(
        app.ai_indicator_text(pane),
        None,
        "an open chat alone is no activity"
    );
    ui(&mut app, Msg::AttachOutput);
    assert_eq!(
        app.ai_indicator_text(pane).as_deref(),
        Some("AI mode • Here/llama3:8b")
    );
    let _ = app.view();
    ask(&mut app, "what?");
    assert!(
        app.ai_indicator_text(pane).is_some(),
        "while the request is under way"
    );
    run_jobs(&mut app);
    // The sidebar closed: the conversation and the indicator stay.
    shortcut(&mut app);
    assert!(!app.w.sidebar.shows(sidebar::Panel::Ai));
    assert!(app.ai_indicator_text(pane).is_some());
    let _ = app.view();
    ui(&mut app, Msg::NewChat);
    assert_eq!(app.ai_indicator_text(pane), None);
}

#[test]
fn a_request_can_be_cancelled_while_it_streams() {
    let server = Server::start();
    server.set_reply("one two three four five six");
    server.hold();
    let state = TempDir::new();
    let mut app = app_with(
        provider(Kind::Ollama, &server.url(), true),
        &state.join("s"),
    );
    shortcut(&mut app);
    ask(&mut app, "slow?");
    let job = app.ai.jobs.pop().expect("a request");
    let messages = Arc::new(Mutex::new(Vec::new()));
    let collected = messages.clone();
    let thread = std::thread::spawn(move || {
        job(&mut |message| collected.lock().unwrap().push(message));
    });
    while server.connections() == 0 {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(100));
    ui(&mut app, Msg::Cancel);
    assert_eq!(last_turn(&app).state, TurnState::Cancelled);
    server.release();
    thread.join().unwrap();
    let late: Vec<Message> = messages.lock().unwrap().drain(..).collect();
    for message in late {
        let _ = app.update(message);
    }
    assert_eq!(
        last_turn(&app).state,
        TurnState::Cancelled,
        "late answers are dropped"
    );
    assert_eq!(log_entries(&app)[0].outcome, "cancelled");
    // The next question goes out normally.
    ask(&mut app, "again");
    run_jobs(&mut app);
    assert!(matches!(last_turn(&app).state, TurnState::Answered { .. }));
}
