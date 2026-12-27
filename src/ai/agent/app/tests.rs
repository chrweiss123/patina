// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the AI agent through `App::update`, with a fake AI server on 127.0.0.1 (never the
//! real network) and a pane whose PTY echoes what is written to it (`sleep` in a terminal).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use super::*;
use crate::ai::fake_server::Server;
use crate::ai::log::RequestLog;
use crate::ai::provider::{Config, Kind, Provider};
use crate::blocks::tests::{command_output, feed_session};
use crate::test_dir::TempDir;
use crate::test_env::key_press;

/// Proposes two read-only commands and one that writes.
const PROPOSING: &str = "Look at these:\n\n```sh\ndf -h\n```\n\n```sh\nrm -rf /tmp/patina-agent-none\n```\n\n```sh\nuptime\n```\n";

fn app_with(server: &Server, state: &std::path::Path) -> App {
    let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
    let mut app = App::with_shell(Some(shell)).0;
    app.w.window = Some(iced::window::Id::unique());
    let url = server.url();
    app.ai.config = Config {
        enabled: true,
        providers: vec![Provider {
            id: "p1".into(),
            name: "Here".into(),
            kind: Kind::Ollama,
            url: url.clone(),
            model: "llama3:8b".into(),
            approved: Some(url),
        }],
    };
    app.ai.log = Arc::new(Mutex::new(RequestLog::open(Some(state))));
    // The shell waits at a marked prompt with an empty line.
    prompt(&mut app, "true", "");
    app
}

/// A command `command` with `output` ended in the focused pane, and a new prompt waits.
fn prompt(app: &mut App, command: &str, output: &str) {
    let pane = app.focused().id;
    let session = &app.focused().session;
    feed_session(session, &command_output(command, output, 0));
    feed_session(session, "\x1b]133;A\x07$ \x1b]133;B\x07");
    let finished = app.focused().session.take_finished();
    for info in finished {
        let _ = app.update(Message::CommandFinished { pane, info });
    }
}

fn ui(app: &mut App, message: Msg) {
    let _ = app.update(panel_message(message));
}

fn key(app: &mut App, named: Named, modifiers: Modifiers) {
    let _ = app.update(key_press(Key::Named(named), modifiers, None));
}

/// Runs the work the agent started once (one round of requests), as its threads would.
fn run_once(app: &mut App) {
    let jobs = std::mem::take(&mut app.ai.jobs);
    for job in jobs {
        let mut messages = Vec::new();
        job(&mut |message| messages.push(message));
        for message in messages {
            let _ = app.update(message);
        }
    }
}

fn start(app: &mut App, task: &str) {
    ui(app, Msg::Open);
    ui(app, Msg::Input(task.into()));
    ui(app, Msg::Submit);
}

fn run(app: &App) -> &Run {
    app.w.agent.run.as_ref().expect("a run")
}

/// The indexes of the run's proposals, in order.
fn proposal_steps(app: &App) -> Vec<usize> {
    run(app)
        .steps
        .iter()
        .enumerate()
        .filter_map(|(index, step)| matches!(step, Step::Proposal(_)).then_some(index))
        .collect()
}

fn state_of(app: &App, index: usize) -> ProposalState {
    run(app).proposal(index).expect("a proposal").state.clone()
}

fn screen(app: &App) -> String {
    app.focused().session.visible_text()
}

/// Waits a moment and checks that `text` never showed (nothing was written to the PTY).
fn stays_silent(app: &App, text: &str) -> bool {
    std::thread::sleep(Duration::from_millis(250));
    !screen(app).contains(text)
}

fn wait_for(app: &App, text: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if screen(app).contains(text) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn agent_never_executes_without_approval() {
    let server = Server::start();
    server.set_reply(PROPOSING);
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    start(&mut app, "why is the disk full?");
    assert!(app.w.sidebar.shows(Panel::Agent));
    let _ = app.view();
    run_once(&mut app);
    let found = proposal_steps(&app);
    assert_eq!(found.len(), 3);
    let (df, rm, uptime) = (found[0], found[1], found[2]);
    assert!(run(&app).proposal(rm).unwrap().verdict.is_err());
    assert_eq!(run(&app).phase, Phase::Idle);
    let _ = app.view();
    // A proposal alone writes nothing.
    assert!(stays_silent(&app, "df -h"));
    assert_eq!(app.focused().line.line(), "");

    // Stray messages approve nothing: no question is open.
    let _ = app.update(Message::Guard(guard::Msg::Run));
    key(&mut app, Named::Enter, Modifiers::CTRL);
    key(&mut app, Named::Enter, Modifiers::empty());
    assert!(app.w.pending_run.is_none());
    assert_eq!(state_of(&app, df), ProposalState::Open);

    // The approval dialog: Enter (before any frame, and on the Cancel it starts on) and
    // Escape decline.
    ui(&mut app, Msg::Review(df));
    let pending = app.w.pending_run.clone().expect("the approval dialog");
    assert_eq!(pending.targets, [app.focused().id]);
    assert_eq!(pending.bytes, b"df -h");
    assert_eq!(
        guard::question(&pending),
        "The AI agent wants to run this command:"
    );
    assert_eq!(state_of(&app, df), ProposalState::Asked);
    key(&mut app, Named::Enter, Modifiers::empty());
    assert!(app.w.pending_run.is_none());
    assert_eq!(state_of(&app, df), ProposalState::Declined);
    ui(&mut app, Msg::Review(uptime));
    let _ = guard::confirm_dialog(app.w.pending_run.as_ref().unwrap(), 1.0, None);
    key(&mut app, Named::Enter, Modifiers::empty());
    assert_eq!(state_of(&app, uptime), ProposalState::Declined);
    assert!(stays_silent(&app, "df -h"));
    assert!(!screen(&app).contains("uptime"));

    // The refused command gets no dialog at all.
    ui(&mut app, Msg::Review(rm));
    assert!(app.w.pending_run.is_none());
    assert_eq!(state_of(&app, rm), ProposalState::Open);

    // Approved "somehow" (a dialog for it forged): still never written.
    let forge = |app: &mut App, index: usize, bytes: &[u8]| {
        let mut pending = pending.clone();
        pending.bytes = bytes.to_vec();
        if let Some(ask) = pending.warning.from_rule.as_deref_mut() {
            ask.agent = Some(StepRef {
                run: run(app).id,
                step: index,
            });
        }
        if let Some(proposal) = app
            .w
            .agent
            .run
            .as_mut()
            .and_then(|run| run.proposal_mut(index))
        {
            proposal.state = ProposalState::Asked;
        }
        app.w.pending_run = Some(pending);
        let _ = app.update(Message::Guard(guard::Msg::Run));
    };
    forge(&mut app, rm, b"rm -rf /tmp/patina-agent-none");
    assert!(matches!(state_of(&app, rm), ProposalState::NotSent(_)));
    // Bytes other than the proposal's (the read-only one asked about) never go either.
    forge(&mut app, df, b"rm -rf /tmp/patina-agent-none");
    assert!(matches!(state_of(&app, df), ProposalState::NotSent(_)));
    assert!(stays_silent(&app, "patina-agent-none"));
    assert_eq!(app.focused().line.line(), "");

    // A new answer, a new proposal: Ctrl+Enter runs exactly it, in this pane alone.
    ui(&mut app, Msg::Input("and now?".into()));
    ui(&mut app, Msg::Submit);
    run_once(&mut app);
    let df = proposal_steps(&app)[3];
    ui(&mut app, Msg::Review(df));
    key(&mut app, Named::Enter, Modifiers::CTRL);
    assert!(app.w.pending_run.is_none());
    assert!(wait_for(&app, "df -h"), "{}", screen(&app));
    assert_eq!(state_of(&app, df), ProposalState::Ran { output: None });
    assert!(!screen(&app).contains("patina-agent-none"));

    // Its output stays here until the user sends it.
    let requests = server.seen().len();
    prompt(
        &mut app,
        "df -h",
        "Filesystem 1K-blocks\r\n/dev/sda1 99%\r\n",
    );
    let ProposalState::Ran {
        output: Some(output),
    } = state_of(&app, df)
    else {
        panic!("the output is kept");
    };
    assert!(output.text.contains("/dev/sda1 99%"));
    assert_eq!(output.exit, Some(0));
    assert_eq!(server.seen().len(), requests);
    server.set_reply("The disk is full.");
    ui(&mut app, Msg::SendOutput(df));
    run_once(&mut app);
    let seen = server.seen();
    let last: serde_json::Value = serde_json::from_str(&seen.last().unwrap().body).unwrap();
    let messages = last["messages"].as_array().unwrap();
    let sent = messages.last().unwrap()["content"].as_str().unwrap();
    assert!(sent.contains("Output of `df -h`") && sent.contains("/dev/sda1 99%"));
    assert!(matches!(state_of(&app, df), ProposalState::OutputSent(_)));
    // Every request was an agent request, logged with sizes only.
    let entries: Vec<_> = app.ai.log.lock().unwrap().entries().cloned().collect();
    assert_eq!(entries.len(), 3);
    assert!(entries
        .iter()
        .all(|entry| entry.purpose == "agent" && entry.outcome == "ok"));
    let _ = app.view();
}

#[test]
fn files_are_read_only_inside_the_folder_and_go_through_the_gate() {
    let server = Server::start();
    server.set_reply("```read\napp.log\n../secret.txt\n.env\n```\n");
    let dir = TempDir::new();
    let root = dir.join("logs");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("app.log"), "ERROR disk full\n").unwrap();
    std::fs::write(root.join(".env"), "TOKEN=hunter2\n").unwrap();
    std::fs::write(dir.join("secret.txt"), "outside-secret\n").unwrap();
    let mut app = app_with(&server, &dir.join("state"));
    ui(&mut app, Msg::Open);
    ui(&mut app, Msg::Folder(root.to_string_lossy().into_owned()));
    ui(&mut app, Msg::Input("analyse the logs".into()));
    ui(&mut app, Msg::Submit);
    // The first request: the task and the listing (no file content, no hidden file).
    let first = server_body_after(&mut app, &server);
    assert!(first.contains("analyse the logs") && first.contains("app.log 16"));
    assert!(!first.contains("ERROR disk full") && !first.contains(".env"));
    // The answer asks for files: they are read and sent by themselves.
    server.set_reply("The disk is full.");
    let second = server_body_after(&mut app, &server);
    assert!(second.contains("ERROR disk full"));
    assert!(!second.contains("outside-secret") && !second.contains("hunter2"));
    let reads: Vec<_> = run(&app)
        .steps
        .iter()
        .filter_map(|step| match step {
            Step::Read { path, result } => Some((path.clone(), result.is_ok())),
            _ => None,
        })
        .collect();
    assert_eq!(
        reads,
        [
            ("app.log".to_owned(), true),
            ("../secret.txt".to_owned(), false),
            (".env".to_owned(), false)
        ]
    );
    assert_eq!(run(&app).phase, Phase::Idle);
    assert_eq!(run(&app).files_read, 1);
    let _ = app.view();
}

#[test]
fn files_of_the_folder_count_as_the_highest_level() {
    use crate::ai::levels::Kind as Of;
    let server = Server::start();
    let dir = TempDir::new();
    let root = dir.join("logs");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("app.log"), "ERROR disk full\n").unwrap();
    let mut app = app_with(&server, &dir.join("state"));
    app.ai.levels.on = true;
    // The pane and the provider are public: without a folder the run goes out.
    let pane = app.focused().id;
    app.ai.pane_levels.insert(pane, "public".into());
    ui(&mut app, Msg::Open);
    ui(&mut app, Msg::Folder(String::new()));
    ui(&mut app, Msg::Input("how is the disk?".into()));
    ui(&mut app, Msg::Submit);
    assert_eq!(app.ai.jobs.len(), 1, "sent");
    run_once(&mut app);
    ui(&mut app, Msg::NewRun);
    // With a folder, its (unclassified) files count as the highest level.
    ui(&mut app, Msg::Folder(root.to_string_lossy().into_owned()));
    ui(&mut app, Msg::Input("analyse the logs".into()));
    ui(&mut app, Msg::Submit);
    assert!(app.ai.jobs.is_empty(), "nothing is sent");
    let notes: Vec<String> = run(&app)
        .steps
        .iter()
        .filter_map(|step| match step {
            Step::Note(note) => Some(note.clone()),
            _ => None,
        })
        .collect();
    assert!(
        notes
            .iter()
            .any(|note| note.contains("secret") && note.contains("folder")),
        "{notes:?}"
    );
    // A provider of the highest level gets it.
    app.ai.levels.set(Of::Provider, "p1", Some("secret"));
    ui(&mut app, Msg::Input("again".into()));
    ui(&mut app, Msg::Submit);
    assert_eq!(app.ai.jobs.len(), 1, "sent");
}

/// Runs the agent's work once and returns the body of the request it sent.
fn server_body_after(app: &mut App, server: &Server) -> String {
    let before = server.seen().len();
    run_once(app);
    let seen = server.seen();
    assert_eq!(seen.len(), before + 1, "one request");
    seen.last().unwrap().body.clone()
}

#[test]
fn stop_cancels_the_request_and_every_pending_step() {
    let server = Server::start();
    server.set_reply(PROPOSING);
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    start(&mut app, "check");
    run_once(&mut app);
    let df = proposal_steps(&app)[0];
    // A message goes out (its work waits), and the approval dialog is open.
    ui(&mut app, Msg::Input("more".into()));
    ui(&mut app, Msg::Submit);
    assert_eq!(run(&app).phase, Phase::Waiting);
    let _ = app.view();
    // While a request is under way an approval still opens.
    ui(&mut app, Msg::Review(df));
    assert!(app.w.pending_run.is_some());
    ui(&mut app, Msg::Stop);
    assert!(app.w.pending_run.is_none(), "the agent's dialog closes");
    assert_eq!(run(&app).phase, Phase::Stopped);
    assert_eq!(state_of(&app, df), ProposalState::Cancelled);
    assert!(matches!(
        run(&app).steps.iter().rev().nth(1),
        Some(Step::Reply {
            state: ReplyState::Cancelled,
            ..
        })
    ));
    // What the cancelled request still brings is dropped.
    let steps = run(&app).steps.len();
    run_once(&mut app);
    assert_eq!(run(&app).steps.len(), steps);
    // Nothing of a stopped run can be approved any more.
    let uptime = proposal_steps(&app)[2];
    ui(&mut app, Msg::Review(uptime));
    assert!(app.w.pending_run.is_none());
    assert!(stays_silent(&app, "uptime"));
    let _ = app.view();
    // The field starts a new run.
    ui(&mut app, Msg::Input("again".into()));
    ui(&mut app, Msg::Submit);
    assert_eq!(run(&app).phase, Phase::Waiting);
    assert_eq!(run(&app).id, 1);
}

#[test]
fn the_policy_and_the_settings_can_keep_the_agent_from_starting() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    let mut policy = crate::policy::Policy::unrestricted();
    policy.ai.agent = false;
    crate::policy::set_policy_for_test(policy);
    start(&mut app, "check");
    assert!(app.w.agent.run.is_none());
    assert_eq!(
        app.w.agent.notice.as_deref(),
        Some("The system policy does not allow the AI agent mode.")
    );
    let _ = app.view();
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    // A folder that does not exist: nothing starts either.
    ui(&mut app, Msg::Folder("/no/such/folder".into()));
    ui(&mut app, Msg::Submit);
    assert!(app.w.agent.run.is_none());
    assert_eq!(
        app.w.agent.notice.as_deref(),
        Some("This folder does not exist.")
    );
    app.ai.config.enabled = false;
    ui(&mut app, Msg::Folder(String::new()));
    ui(&mut app, Msg::Submit);
    assert!(app.w.agent.run.is_none());
    assert_eq!(server.connections(), 0, "nothing was sent");
}

#[test]
fn the_pane_of_a_run_is_ai_active_until_it_stops() {
    let server = Server::start();
    server.set_reply("Nothing to do.");
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    let pane = app.focused().id;
    assert!(app.ai_active(pane).is_none());
    // The palette entry opens the panel too.
    let _ = app.run_command(crate::palette_entries::Command::AiAgent);
    assert!(app.w.sidebar.shows(Panel::Agent));
    ui(&mut app, Msg::Input("check".into()));
    ui(&mut app, Msg::Submit);
    run_once(&mut app);
    assert_eq!(app.ai_active(pane).as_deref(), Some("Here/llama3:8b"));
    ui(&mut app, Msg::Stop);
    assert!(app.ai_active(pane).is_none());
    // Back to the chat.
    ui(&mut app, Msg::Chat);
    assert!(app.w.sidebar.shows(Panel::Ai));
}
