// SPDX-License-Identifier: GPL-3.0-or-later
//! The tools of the model, the invisible channel, autonomous mode and the panic button, as the
//! application drives them (a fake provider; no network, no ssh).

use super::*;
use crate::modules::ai::exec::Failed;
use crate::modules::probe::CSA;

const READ_PANE: &str = "```tool\n{\"tool\":\"read_pane\",\"pane\":1,\"last\":20}\n```\n";

fn channel(app: &mut App) {
    app.settings.agent.place = ExecPlace::Channel;
    app.settings.agent.autonomous = true;
}

/// The agent without the listing of the working folder (the tests send no file names).
pub(super) fn no_folder(app: &mut App) {
    ui(app, Msg::Open);
    ui(app, Msg::Folder(String::new()));
}

/// One round without the last folder work: the channel jobs a reply started wait in
/// `agent_io` (their commands "run") until the test runs or drops them.
fn request_only(app: &mut App) {
    run_io(app);
    let jobs = std::mem::take(&mut app.ai.jobs);
    run_jobs(app, jobs);
}

fn user_messages(server: &Server) -> Vec<String> {
    let seen = server.seen();
    let last: serde_json::Value = serde_json::from_str(&seen.last().unwrap().body).unwrap();
    last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "user")
        .map(|m| m["content"].as_str().unwrap().to_owned())
        .collect()
}

fn log_purposes(app: &App) -> Vec<String> {
    let log = app.ai.log.lock().unwrap();
    log.entries().map(|e| e.purpose.clone()).collect()
}

#[test]
fn read_pane_returns_the_pane_and_a_finished_command_becomes_a_hint() {
    let server = Server::start();
    server.set_reply(READ_PANE);
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    prompt(&mut app, "make", "build-error-42\r\n");
    no_folder(&mut app);
    start(&mut app, "what failed?");
    run_once(&mut app);
    // Reading is free by default: no dialog, the text went into the conversation.
    assert!(app.w.pending_run.is_none());
    assert!(run(&app)
        .messages
        .iter()
        .any(|m| m.content.contains("build-error-42")));
    assert!(run(&app).watched.contains(&0));
    // A command that ends in the watched pane is a short hint with the next request, never a
    // request of its own.
    server.set_reply("Nothing more.");
    run_once(&mut app);
    let requests = server.seen().len();
    prompt(&mut app, "make again", "fine\r\n");
    assert_eq!(server.seen().len(), requests);
    ui(&mut app, Msg::Input("and now?".into()));
    ui(&mut app, Msg::Submit);
    run_once(&mut app);
    let sent = user_messages(&server);
    let hint = sent
        .iter()
        .find(|m| m.starts_with("Events"))
        .unwrap_or_else(|| panic!("no hint in {} messages", sent.len()));
    assert!(hint.contains("pane 1: a command finished (exit code 0)"));
    // The hint says that a command ended, never the command or what it printed.
    assert!(!hint.contains("make again") && !hint.contains("fine"));
}

#[test]
fn a_read_command_runs_beside_the_pane_and_leaves_the_pane_alone() {
    let server = Server::start();
    server.set_reply("```tool\n{\"tool\":\"run\",\"command\":\"echo hello-channel\"}\n```\n");
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    channel(&mut app);
    no_folder(&mut app);
    start(&mut app, "say hello");
    run_once(&mut app);
    let step = proposal_steps(&app)[0];
    assert!(app.w.pending_run.is_none());
    // Nothing was typed into the pane, whatever the thread of the channel prints.
    assert_eq!(screen(&app).matches("hello-channel").count(), 0);
    server.set_reply("It says hello.");
    run_once(&mut app);
    assert!(
        matches!(
            state_of(&app, step),
            ProposalState::Ran { .. } | ProposalState::OutputSent(_)
        ),
        "{:?}",
        state_of(&app, step)
    );
    assert!(stays_silent(&app, "hello-channel"));
    assert!(user_messages(&server)
        .iter()
        .any(|m| m.contains("hello-channel")));
    assert!(log_purposes(&app).contains(&"exec".to_owned()));
}

#[test]
fn a_command_that_changes_something_is_typed_after_approval_even_on_the_channel() {
    let server = Server::start();
    server
        .set_reply("```tool\n{\"tool\":\"run\",\"command\":\"touch /tmp/patina-agent-w\"}\n```\n");
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    channel(&mut app);
    no_folder(&mut app);
    start(&mut app, "touch");
    run_once(&mut app);
    let step = proposal_steps(&app)[0];
    assert_eq!(state_of(&app, step), ProposalState::Open);
    assert!(stays_silent(&app, "patina-agent-w"));
    ui(&mut app, Msg::Review(step));
    assert!(app.w.pending_run.is_some());
}

#[test]
fn one_host_failing_never_blocks_the_others() {
    let server = Server::start();
    server.set_reply("```tool\n{\"tool\":\"run\",\"command\":\"uptime\",\"panes\":[1,2]}\n```\n");
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    channel(&mut app);
    app.split_focused(crate::pages::Axis::Vertical);
    no_folder(&mut app);
    ui(&mut app, Msg::Reach(Reach::All));
    ui(&mut app, Msg::Input("uptime everywhere".into()));
    ui(&mut app, Msg::Submit);
    request_only(&mut app);
    let steps = proposal_steps(&app);
    assert_eq!(steps.len(), 2, "{:?}", run(&app).steps);
    // The first fails (a timeout), the second is answered by the real channel: both end.
    let index = steps[0];
    let id = run(&app).id;
    assert_eq!(state_of(&app, index), ProposalState::Executing);
    // The job of the first host is lost with its answer replaced by the failure.
    let mut jobs = std::mem::take(&mut app.ai.agent_io);
    assert_eq!(jobs.len(), 2);
    drop(jobs.remove(0));
    let _ = app.update(panel_message_exec(id, index, Err(Failed::TimedOut)));
    assert!(matches!(
        state_of(&app, index),
        ProposalState::Ran { output: Some(_) }
    ));
    run_jobs(&mut app, jobs);
    assert!(matches!(
        state_of(&app, steps[1]),
        ProposalState::Ran { .. } | ProposalState::OutputSent(_)
    ));
}

fn panel_message_exec(
    run: u64,
    index: usize,
    result: Result<crate::modules::ai::exec::Output, Failed>,
) -> Message {
    Message::Sidebar(sidebar::Msg::Agent(Msg::Exec { run, index, result }))
}

#[test]
fn autonomous_mode_runs_changes_alone_but_live_hosts_and_credentials_still_ask() {
    let server = Server::start();
    server.set_reply(
        "```sh\ntouch /tmp/patina-agent-auto > /tmp/patina-agent-auto2\n```\n```sh\ncat ~/.ssh/id_ed25519\n```\n",
    );
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    ui(&mut app, Msg::Rights(Rights::Autonomous));
    ui(&mut app, Msg::Autonomous(true));
    no_folder(&mut app);
    start(&mut app, "go");
    run_once(&mut app);
    let found = proposal_steps(&app);
    assert!(wait_for(&app, "patina-agent-auto"), "{}", screen(&app));
    assert!(run(&app).proposal(found[0]).unwrap().auto);
    // A credential stays denied even here.
    assert_eq!(state_of(&app, found[1]), ProposalState::Open);
    assert!(run(&app).proposal(found[1]).unwrap().verdict.is_err());
}

#[test]
fn a_policy_can_forbid_autonomous_mode() {
    crate::policy::set_text_for_test("version = 3\n[rights]\ndeny = [\"ai.agent.autonomous\"]\n");
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    ui(&mut app, Msg::Rights(Rights::Autonomous));
    ui(&mut app, Msg::Autonomous(true));
    assert_ne!(app.agent_rights(), Rights::Autonomous);
    assert!(app.w.agent.autonomous_since.is_none());
}

#[test]
fn panic_ends_everything_and_reports_it_whatever_has_the_keyboard() {
    let server = Server::start();
    server.set_reply(
        "```sh\ntouch /tmp/patina-agent-p1\n```\n```sh\ntouch /tmp/patina-agent-p2\n```\n",
    );
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    ui(&mut app, Msg::Rights(Rights::Autonomous));
    ui(&mut app, Msg::Autonomous(true));
    no_folder(&mut app);
    start(&mut app, "go");
    run_once(&mut app);
    // A dialog of something else is open: the chord still works.
    app.w.pending_run = None;
    let _ = app.update(key_press(Key::Character("s".into()), CSA, None));
    assert_eq!(app.agent_rights(), Rights::Confirm);
    assert!(app.w.agent.autonomous_since.is_none());
    let report = app.w.agent.panic.clone().expect("a report");
    assert!(report.was_autonomous);
    assert!(report.revoked.contains(&"autonomous"));
    assert_eq!(run(&app).phase, Phase::Stopped);
    assert!(notes(&app)
        .iter()
        .any(|n| n.contains("revoked") || n.contains("Panic")));
    // The log has counts only.
    assert!(log_purposes(&app).contains(&"panic".to_owned()));
    let log = app.ai.log.lock().unwrap();
    let panic = log.entries().find(|e| e.purpose == "panic").unwrap();
    assert!(!crate::modules::ai::log::format_line(panic).contains("patina-agent"));
}

#[test]
fn panic_drops_the_answer_of_a_command_on_the_channel() {
    let server = Server::start();
    server.set_reply("```tool\n{\"tool\":\"run\",\"command\":\"uptime\"}\n```\n");
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    channel(&mut app);
    no_folder(&mut app);
    start(&mut app, "uptime");
    request_only(&mut app);
    let step = proposal_steps(&app)[0];
    let id = run(&app).id;
    assert_eq!(state_of(&app, step), ProposalState::Executing);
    let _ = app.run_user_command("ai.panic");
    let report = app.w.agent.panic.clone().unwrap();
    assert_eq!(report.aborted.len(), 1);
    assert_eq!(
        report.aborted[0].1,
        crate::modules::ai::agent::panic::Abort::Killed
    );
    // The session ended with the panic: only the log is left, no proposal.
    assert!(proposal_steps(&app).is_empty());
    // A late answer changes nothing.
    let out = crate::modules::ai::exec::Output {
        text: "late".into(),
        exit: Some(0),
    };
    let steps = run(&app).steps.len();
    let _ = app.update(panel_message_exec(id, step, Ok(out)));
    assert_eq!(run(&app).steps.len(), steps);
    assert!(run(&app).messages.is_empty());
}

#[test]
fn panic_without_a_run_only_says_so() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    let _ = app.run_user_command("ai.panic");
    assert!(app.w.agent.panic.is_none());
}

#[test]
fn panic_without_a_run_still_takes_back_a_standing_level() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    ui(&mut app, Msg::Rights(Rights::AllowList));
    assert_eq!(app.w.agent.rights, Rights::AllowList);
    let _ = app.run_user_command("ai.panic");
    assert_eq!(app.w.agent.rights, Rights::Confirm);
    // A lower level (suggest, read) is not raised.
    ui(&mut app, Msg::Rights(Rights::Read));
    let _ = app.run_user_command("ai.panic");
    assert_eq!(app.w.agent.rights, Rights::Read);
}

#[test]
fn plugin_data_is_read_only_for_plugins_the_user_listed() {
    let server = Server::start();
    server.set_reply(
        "```tool\n{\"tool\":\"plugin_data\",\"plugin\":\"weather\",\"topic\":\"now\"}\n```\n",
    );
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    app.ai.plugin_data.publish("weather", "ai.now", "sunny-42");
    no_folder(&mut app);
    start(&mut app, "weather?");
    run_once(&mut app);
    // Not listed: refused, and the text never reaches the model.
    let sent = run(&app)
        .messages
        .iter()
        .map(|m| m.content.clone())
        .collect::<String>();
    assert!(!sent.contains("sunny-42"));
    app.settings.agent.plugins = vec!["weather".to_owned()];
    ui(&mut app, Msg::Stop);
    no_folder(&mut app);
    start(&mut app, "weather?");
    run_once(&mut app);
    let sent = run(&app)
        .messages
        .iter()
        .map(|m| m.content.clone())
        .collect::<String>();
    assert!(sent.contains("sunny-42"), "{sent}");
    assert!(run(&app).unclassified);
}

#[test]
fn read_file_refuses_a_credential_and_case_notes_need_an_open_case() {
    let server = Server::start();
    server.set_reply(
        "```tool\n{\"tool\":\"read_file\",\"pane\":1,\"path\":\"/home/u/.ssh/id_rsa\"}\n{\"tool\":\"case_note\",\"title\":\"t\",\"text\":\"x\"}\n```\n",
    );
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    no_folder(&mut app);
    start(&mut app, "look");
    run_once(&mut app);
    // The credential is shown as refused and never offered.
    let steps = proposal_steps(&app);
    assert_eq!(steps.len(), 1);
    assert!(run(&app).proposal(steps[0]).unwrap().verdict.is_err());
    assert!(stays_silent(&app, "id_rsa"));
    let sent = run(&app)
        .messages
        .iter()
        .map(|m| m.content.clone())
        .collect::<String>();
    assert!(
        sent.contains("case"),
        "{}",
        &sent[sent.len().saturating_sub(300)..]
    );
}

#[test]
fn a_note_of_the_agent_says_who_wrote_it_and_drops_control_characters() {
    use crate::modules::ai::toolcall::NoteKind;
    let draft = crate::modules::ai::agent::tools_app::note_draft(
        NoteKind::Evidence,
        "Disk\nfull\u{202e}",
        "a\u{7}b\nc",
    );
    assert_eq!(draft.title, "AI agent, evidence: Disk full");
    assert_eq!(draft.text, "ab\nc");
    let draft = crate::modules::ai::agent::tools_app::note_draft(NoteKind::Note, "x", "y");
    assert_eq!(draft.title, "AI agent: x");
}

#[test]
fn a_secret_in_a_note_of_the_agent_is_replaced_before_it_reaches_the_case_file() {
    use crate::modules::ai::toolcall::NoteKind;
    let draft = crate::modules::ai::agent::tools_app::note_draft(
        NoteKind::Note,
        "export API_TOKEN=abcdef0123456789abcdef0123456789",
        "found: export API_TOKEN=abcdef0123456789abcdef0123456789\nuptime",
    );
    assert!(!draft.title.contains("abcdef0123456789"), "{}", draft.title);
    assert!(!draft.text.contains("abcdef0123456789"), "{}", draft.text);
    assert!(draft.text.contains("uptime"));
}
