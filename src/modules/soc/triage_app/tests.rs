// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of triage sets in the application: the approval flow (nothing runs before Run), the
//! run one command after the other, the timeout, Stop, the guard's refusal and the case file.
//! Panes run `sleep` (no shell): what Patina sends is read back from the session, the shell's
//! marks and output are fed in; nothing reaches a network or a real host.

use super::*;
use crate::modules::soc::triage::Loaded;
use crate::session::Shell;
use iced::keyboard::key::Named;

fn app() -> App {
    let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
    let mut app = App::with_shell(Some(shell)).0;
    app.w.window = Some(iced::window::Id::unique());
    app
}

fn feed(app: &App, pane: PaneId, text: &str) {
    crate::blocks::tests::feed_session(&app.any_pane(pane).expect("pane").session, text);
}

const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

/// The shell ran `command` with `output` and exit code `exit`, and shows its next prompt; the
/// finished block is reported as the app would report it.
fn finish(app: &mut App, pane: PaneId, command: &str, output: &str, exit: i32) {
    feed(
        app,
        pane,
        &format!("{command}\r\n\x1b]133;C\x07{output}\x1b]133;D;{exit}\x07{PROMPT}"),
    );
    let finished = app.any_pane(pane).expect("pane").session.take_finished();
    for info in finished {
        let _ = app.update(Message::CommandFinished { pane, info });
    }
}

fn sent(app: &App, pane: PaneId) -> String {
    String::from_utf8_lossy(&app.any_pane(pane).expect("pane").session.take_sent()).into_owned()
}

fn test_set() -> Set {
    triage::parse(
        "test",
        "name = \"ops-day look\"\ntimeout = 5\ncommands = [\"who\", \"uptime\"]",
        false,
        &[],
    )
    .expect("set")
}

/// The card opened with the test set first.
fn opened(app: &mut App) -> PaneId {
    let pane = app.focused().id;
    let _ = app.open_triage();
    let card = app.w.triage.as_mut().expect("card");
    card.loaded = Loaded {
        sets: vec![test_set()],
        refused: Vec::new(),
    };
    pane
}

fn ui(app: &mut App, msg: Msg) {
    let _ = app.triage_event(Event::Ui(msg));
}

fn card(app: &App) -> &triage_card::State {
    app.w.triage.as_ref().expect("card")
}

fn run(app: &App) -> &Run {
    card(app).run.as_ref().expect("run")
}

#[test]
fn the_card_offers_the_built_in_sets_and_sends_nothing_before_run() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let mut app = app();
    let pane = app.focused().id;
    feed(&app, pane, PROMPT);
    let _ = app.open_triage();
    assert_eq!(card(&app).loaded.sets.len(), 3);
    assert_eq!(card(&app).stage, Stage::List);
    triage_card::rebuild(card(&app));
    // Down, Enter: the approval of the second set; nothing is sent.
    let _ = app.triage_key(&Key::Named(Named::ArrowDown), Modifiers::empty(), false);
    let _ = app.triage_key(&Key::Named(Named::Enter), Modifiers::empty(), false);
    assert_eq!(card(&app).stage, Stage::Approve);
    assert_eq!(card(&app).selected, 1);
    triage_card::rebuild(card(&app));
    // Enter presses Cancel (the focus starts there), which closes without running.
    let _ = app.triage_key(&Key::Named(Named::Enter), Modifiers::empty(), false);
    assert!(app.w.triage.is_none());
    assert_eq!(sent(&app, pane), "");
}

#[test]
fn a_set_runs_one_command_after_the_other_after_the_approval() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let dir = crate::test_dir::TempDir::new();
    let mut app = app();
    app.settings.recording.folder = dir.path().display().to_string();
    let pane = opened(&mut app);
    feed(&app, pane, PROMPT);
    ui(&mut app, Msg::Approve);
    assert_eq!(sent(&app, pane), "");
    // Ctrl+Enter runs: the evidence log starts and the first command goes.
    let _ = app.triage_key(&Key::Named(Named::Enter), Modifiers::CTRL, false);
    assert_eq!(card(&app).stage, Stage::Running);
    assert_eq!(sent(&app, pane), "who\r");
    assert!(app.any_pane(pane).expect("pane").recording.is_some());
    assert_eq!(run(&app).steps[0], Status::Running);
    // The second waits for the first to end.
    let id = run(&app).id;
    let _ = app.triage_event(Event::Next(id, 1));
    assert_eq!(sent(&app, pane), "");
    finish(&mut app, pane, "who", "ops pts/0\r\n", 0);
    assert!(matches!(
        run(&app).steps[0],
        Status::Done {
            exit: Some(0),
            cut: false,
            ..
        }
    ));
    let _ = app.triage_event(Event::Next(id, 1));
    assert_eq!(sent(&app, pane), "uptime\r");
    // A timer of the first command that comes late changes nothing.
    let _ = app.triage_event(Event::Timeout(id, 0));
    assert_eq!(run(&app).steps[1], Status::Running);
    finish(&mut app, pane, "uptime", "up 3 days\r\n", 2);
    let _ = app.triage_event(Event::Next(id, 2));
    assert_eq!(card(&app).stage, Stage::Done);
    assert_eq!(run(&app).finished(), 2);
    assert!(matches!(
        run(&app).steps[1],
        Status::Done { exit: Some(2), .. }
    ));
    triage_card::rebuild(card(&app));
    // The log has the notes of the set (the output is in it as for any command).
    app.stop_all_recordings();
    let log = std::fs::read_dir(dir.path())
        .expect("folder")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "log"))
        .expect("log");
    let end = std::time::Instant::now() + Duration::from_secs(5);
    let mut text = String::new();
    while std::time::Instant::now() < end && !text.contains("command 2 of 2") {
        std::thread::sleep(Duration::from_millis(20));
        text = std::fs::read_to_string(&log).expect("log text");
    }
    assert!(
        text.contains("triage set \"ops-day look\" started: 2 commands"),
        "{text}"
    );
    assert!(text.contains("command 2 of 2: uptime"), "{text}");
    // Escape closes the ended run.
    let _ = app.triage_key(&Key::Named(Named::Escape), Modifiers::empty(), false);
    assert!(app.w.triage.is_none());
}

#[test]
fn a_command_that_takes_too_long_gets_ctrl_c_and_ends_the_set() {
    let mut app = app();
    let pane = opened(&mut app);
    feed(&app, pane, PROMPT);
    ui(&mut app, Msg::Approve);
    ui(&mut app, Msg::Run);
    assert_eq!(sent(&app, pane), "who\r");
    let id = run(&app).id;
    let _ = app.triage_event(Event::Timeout(id, 0));
    assert_eq!(sent(&app, pane), "\x03");
    assert_eq!(card(&app).stage, Stage::Done);
    assert_eq!(run(&app).steps, [Status::TimedOut, Status::Skipped]);
    assert!(run(&app).ended.is_some());
    // Its late end brings nothing more.
    finish(&mut app, pane, "who", "x\r\n", 0);
    let _ = app.triage_event(Event::Next(id, 1));
    assert_eq!(sent(&app, pane), "");
}

#[test]
fn escape_stops_a_running_set() {
    let mut app = app();
    let pane = opened(&mut app);
    feed(&app, pane, PROMPT);
    ui(&mut app, Msg::Approve);
    ui(&mut app, Msg::Run);
    let _ = sent(&app, pane);
    // A click beside the card does not close it while it runs; Escape stops.
    ui(&mut app, Msg::Close);
    assert!(app.w.triage.is_some());
    let _ = app.triage_key(&Key::Named(Named::Escape), Modifiers::empty(), false);
    assert_eq!(sent(&app, pane), "\x03");
    assert_eq!(run(&app).steps, [Status::Stopped, Status::Skipped]);
    assert_eq!(card(&app).stage, Stage::Done);
}

#[test]
fn a_set_stops_when_the_pane_is_on_another_host() {
    let mut app = app();
    let pane = opened(&mut app);
    feed(&app, pane, PROMPT);
    ui(&mut app, Msg::Approve);
    ui(&mut app, Msg::Run);
    assert_eq!(sent(&app, pane), "who\r");
    // As if the connection had dropped back to another host's prompt.
    app.w
        .triage
        .as_mut()
        .expect("card")
        .run
        .as_mut()
        .expect("run")
        .target
        .host = "web-1.example.com".to_owned();
    finish(&mut app, pane, "who", "ops pts/0", 0);
    let _ = app.triage_event(Event::Next(run(&app).id, 1));
    assert_eq!(sent(&app, pane), "");
    assert_eq!(run(&app).steps[1], Status::Skipped);
    assert_eq!(card(&app).stage, Stage::Done);
}

#[test]
fn a_set_does_not_start_when_the_host_changed_since_the_card_opened() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let mut app = app();
    let pane = opened(&mut app);
    feed(&app, pane, PROMPT);
    ui(&mut app, Msg::Approve);
    let state = app.w.triage.as_mut().expect("card");
    let chosen = state.target;
    state.targets[chosen].host = "web-1.example.com".to_owned();
    ui(&mut app, Msg::Run);
    assert_eq!(sent(&app, pane), "");
    assert_eq!(card(&app).stage, Stage::Approve);
    assert!(card(&app)
        .notice
        .as_deref()
        .is_some_and(|notice| notice.contains("not on the host the card showed")));
}

#[test]
fn without_a_prompt_nothing_starts() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let mut app = app();
    let pane = opened(&mut app);
    ui(&mut app, Msg::Approve);
    ui(&mut app, Msg::Run);
    assert_eq!(card(&app).stage, Stage::Approve);
    assert!(card(&app)
        .notice
        .as_ref()
        .is_some_and(|notice| notice.contains("no prompt")));
    assert_eq!(sent(&app, pane), "");
}

#[test]
fn the_live_host_guard_refuses_a_set_whose_command_became_dangerous() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let mut app = app();
    let pane = opened(&mut app);
    feed(&app, pane, PROMPT);
    ui(&mut app, Msg::Approve);
    // The user's guard list changed after the card opened.
    app.settings
        .broadcast
        .confirm_commands
        .push("uptime".into());
    ui(&mut app, Msg::Run);
    assert_eq!(card(&app).stage, Stage::Approve);
    assert!(card(&app)
        .notice
        .as_ref()
        .is_some_and(|notice| notice.contains("command 2") && notice.contains("dangerous")));
    assert_eq!(sent(&app, pane), "");
}

#[test]
fn each_command_goes_into_the_open_case_file() {
    let dir = crate::test_dir::TempDir::new();
    let mut app = app();
    let folder = crate::modules::case::file::store::folder(dir.path());
    let (path, case) =
        crate::modules::case::file::store::create(&folder, "INC-9", "ops-day", 1_798_192_800_000)
            .expect("case");
    let _ = app.case_event(crate::modules::case::app::Event::Created(Ok((
        path,
        std::sync::Arc::new(case),
    ))));
    app.w.case_card = None;
    let pane = opened(&mut app);
    feed(&app, pane, PROMPT);
    // The card names the case.
    let _ = app.open_triage();
    assert!(card(&app)
        .case
        .as_deref()
        .is_some_and(|case| case.contains("INC-9")));
    app.w.triage.as_mut().expect("card").loaded.sets = vec![test_set()];
    ui(&mut app, Msg::Approve);
    ui(&mut app, Msg::Run);
    // The note that the set starts.
    assert_eq!(run(&app).to_case, 1);
    finish(&mut app, pane, "who", "ops pts/0\r\n", 0);
    assert_eq!(run(&app).to_case, 2);
}

#[test]
fn a_finished_command_becomes_a_block_entry() {
    let target = Target {
        pane: 1,
        label: "#1".into(),
        host: "db-1.example.net".into(),
        live: false,
        recording: true,
    };
    let context = crate::modules::case::evidence::Context {
        pane: Some("db-1".into()),
        host: Some("db-1.example.net".into()),
        user: Some("ops".into()),
    };
    let draft = step_draft(
        &target,
        &context,
        "who",
        Some(5),
        "ops pts/0".into(),
        Some(0),
    );
    assert_eq!(draft.kind, Some(Kind::Block));
    assert_eq!(
        (
            draft.pane.as_str(),
            draft.title.as_str(),
            draft.text.as_str()
        ),
        ("db-1", "who", "ops pts/0")
    );
    assert_eq!((draft.when, draft.exit), (Some(5), Some(0)));
    let note = command_note(&test_set(), 1, 2, "who\nreboot");
    assert_eq!(
        note,
        "triage set \"ops-day look\": command 1 of 2: who reboot"
    );
}

#[test]
fn refused_user_sets_are_named_when_the_card_opens() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let dir = crate::test_dir::TempDir::new();
    let mut app = crate::test_env::app_with_config(dir.path());
    let folder = triage::folder_beside(app.config_file.path.as_deref().expect("config"));
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("evil.toml"),
        "name = \"Evil\"\ncommands = [\"who; curl http://example.com/x\"]",
    )
    .expect("written");
    std::fs::write(
        folder.join("mine.toml"),
        "name = \"Mine\"\ncommands = [\"df -h\"]",
    )
    .expect("written");
    let _ = app.open_triage();
    let card = card(&app);
    assert_eq!(card.loaded.sets.len(), 4);
    assert_eq!(card.loaded.refused.len(), 1);
    assert!(card.loaded.refused[0].message().contains("evil.toml"));
    triage_card::rebuild(card);
}

#[test]
fn a_set_does_not_start_into_text_typed_at_the_prompt() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let mut app = app();
    let pane = opened(&mut app);
    feed(&app, pane, PROMPT);
    // Half a command at the prompt: the first command of the set would complete it.
    let _ = app.any_pane_mut(pane).expect("pane").line.feed(b"rm -rf ");
    ui(&mut app, Msg::Approve);
    ui(&mut app, Msg::Run);
    assert_eq!(card(&app).stage, Stage::Approve);
    assert!(card(&app)
        .notice
        .as_deref()
        .is_some_and(|notice| notice.contains("prompt is not empty")));
    assert_eq!(sent(&app, pane), "");
    // A line the shell changed in ways Patina cannot follow (history, completion) is no better.
    app.any_pane_mut(pane).expect("pane").line.reset();
    app.any_pane_mut(pane).expect("pane").line.mark_uncertain();
    ui(&mut app, Msg::Run);
    assert_eq!(card(&app).stage, Stage::Approve);
    assert_eq!(sent(&app, pane), "");
    // Cleared, it starts.
    app.any_pane_mut(pane).expect("pane").line.reset();
    ui(&mut app, Msg::Run);
    assert_eq!(card(&app).stage, Stage::Running);
    assert_eq!(sent(&app, pane), "who\r");
}

#[test]
fn a_set_in_a_pane_with_a_full_screen_program_or_an_estimated_prompt_does_not_start() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let mut app = app();
    let pane = opened(&mut app);
    // A prompt that only looks like one (no shell integration marks it).
    feed(&app, pane, "ops@web-1:~$ ");
    ui(&mut app, Msg::Approve);
    ui(&mut app, Msg::Run);
    assert_eq!(card(&app).stage, Stage::Approve);
    assert_eq!(sent(&app, pane), "");
    // A full-screen program that shows a marked prompt in its own screen.
    feed(&app, pane, "\x1b[?1049h");
    feed(&app, pane, PROMPT);
    ui(&mut app, Msg::Run);
    assert_eq!(card(&app).stage, Stage::Approve);
    assert_eq!(sent(&app, pane), "");
}
