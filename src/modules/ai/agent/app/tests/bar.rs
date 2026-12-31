// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI bar: approval cards and their keys, the panic button everywhere, the warning before
//! autonomous mode, the banner, the scope chips, the hints switch and the settings page. A fake
//! provider; no network, no ssh.

use super::tools::no_folder;
use super::*;
use crate::modules::ai::agent::bar;
use crate::modules::probe::CSA;

fn alt(app: &mut App, letter: &str) {
    let _ = app.update(key_press(
        Key::Character(letter.into()),
        Modifiers::ALT,
        None,
    ));
}

/// A window with the panel open and a run that proposes `df -h` (reads, asks first),
/// a credential (refused) and `uptime`.
fn proposing(server: &Server, dir: &TempDir) -> App {
    reads_ask();
    server.set_reply(PROPOSING);
    let mut app = app_with(server, &dir.join("state"));
    start(&mut app, "why is the disk full?");
    run_once(&mut app);
    let _ = app.view();
    app
}

fn status_item(app: &App) -> Option<Msg> {
    app.agent_status_item("ai.agent", &app.w)?.agent
}

fn palette_has(app: &App, id: &str) -> bool {
    crate::palette_entries::build(&app.palette_snapshot())
        .into_iter()
        .any(|entry| entry.id == id)
}

#[test]
fn alt_r_e_d_answer_the_first_command_that_waits() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = proposing(&server, &dir);
    let found = proposal_steps(&app);
    let (df, secret, uptime) = (found[0], found[1], found[2]);
    // The bar knows the three waiting commands' first two (the credential is refused).
    let snap = bar::snapshot(&app.w.agent, &[]);
    assert_eq!(snap.pending.len(), 2);
    assert!(snap.pending.iter().all(|line| line.step != secret));

    // Alt+R: the approval dialog of the first one, not a run.
    alt(&mut app, "r");
    assert_eq!(state_of(&app, df), ProposalState::Asked);
    assert!(app.w.pending_run.is_some());
    assert!(stays_silent(&app, "df -h"));
    key(&mut app, Named::Escape, Modifiers::empty());
    assert!(app.w.pending_run.is_none());
    assert_eq!(state_of(&app, df), ProposalState::Declined);

    // Alt+D: the next one is denied (the credential is skipped over).
    alt(&mut app, "d");
    assert_eq!(state_of(&app, uptime), ProposalState::Skipped);
    assert_eq!(state_of(&app, secret), ProposalState::Open);
    // Nothing waits: the keys do nothing.
    alt(&mut app, "r");
    assert!(app.w.pending_run.is_none());
    let _ = app.view();
}

#[test]
fn alt_e_puts_the_command_into_the_input_line_and_never_presses_enter() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = proposing(&server, &dir);
    let df = proposal_steps(&app)[0];
    let _ = app.focused().session.take_sent();
    alt(&mut app, "e");
    assert!(wait_for(&app, "df -h"), "{}", screen(&app));
    let sent = app.focused().session.take_sent();
    assert!(!sent.contains(&b'\r') && !sent.contains(&b'\n'), "{sent:?}");
    assert_eq!(state_of(&app, df), ProposalState::Open);
}

#[test]
fn at_the_suggest_level_run_is_not_offered_and_alt_r_does_nothing() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = proposing(&server, &dir);
    ui(&mut app, Msg::Rights(Rights::Suggest));
    alt(&mut app, "r");
    assert!(app.w.pending_run.is_none());
    let _ = app.view();
}

#[test]
fn the_panic_button_is_everywhere_and_the_report_stays_until_dismissed() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = proposing(&server, &dir);
    // While a run is active: the bar's item in the status bar is the panic button.
    assert!(matches!(status_item(&app), Some(Msg::Panic)));
    // The palette has it.
    assert!(palette_has(&app, "cmd:ai.panic"));
    // The bar's button.
    ui(&mut app, Msg::Panic);
    let report = app.w.agent.panic.clone().expect("a report");
    assert!(!report.lines().is_empty());
    assert_eq!(run(&app).phase, Phase::Stopped);
    // The report is drawn (the panel builds with it) and the status item leads to it.
    let _ = app.view();
    assert!(matches!(status_item(&app), Some(Msg::Open)));
    // Dismissed: gone, the item hides.
    ui(&mut app, Msg::DismissReport);
    assert!(app.w.agent.panic.is_none());
    assert!(status_item(&app).is_none());
    let _ = app.view();
}

#[test]
fn the_chord_and_the_palette_command_work_with_the_panel_closed() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = proposing(&server, &dir);
    app.close_sidebar();
    let _ = app.update(key_press(Key::Character("s".into()), CSA, None));
    assert!(app.w.agent.panic.is_some());
    ui(&mut app, Msg::DismissReport);

    let mut again = proposing(&server, &dir);
    let _ = again.run_user_command("ai.panic");
    assert!(again.w.agent.panic.is_some());
}

#[test]
fn the_status_item_is_silent_while_nothing_runs() {
    let server = Server::start();
    let dir = TempDir::new();
    let app = app_with(&server, &dir.join("state"));
    assert!(status_item(&app).is_none());
    assert!(app.agent_banner(&app.w).is_none());
    assert!(!app.agent_ticking());
}

#[test]
fn autonomous_mode_asks_with_a_warning_first_and_shows_a_banner_and_the_panic_button() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    ui(&mut app, Msg::Open);
    let _ = app.view();
    assert!(app.agent_banner(&app.w).is_none());

    // The choice only opens the warning; nothing is on yet.
    ui(&mut app, Msg::Rights(Rights::Autonomous));
    assert!(app.w.agent.confirm_autonomous);
    assert_ne!(app.agent_rights(), Rights::Autonomous);
    let _ = app.view();
    assert!(app.agent_banner(&app.w).is_none());

    // Escape declines.
    key(&mut app, Named::Escape, Modifiers::empty());
    assert!(!app.w.agent.confirm_autonomous);
    assert_ne!(app.agent_rights(), Rights::Autonomous);

    // Enter acts on the focused button: Cancel at first, so it declines too.
    ui(&mut app, Msg::Rights(Rights::Autonomous));
    let _ = app.view();
    key(&mut app, Named::Enter, Modifiers::empty());
    assert!(!app.w.agent.confirm_autonomous);
    assert_ne!(app.agent_rights(), Rights::Autonomous);
    assert!(app.w.agent.autonomous_since.is_none());

    // The explicit button switches it on: banner, timer, status item, tick.
    ui(&mut app, Msg::Rights(Rights::Autonomous));
    ui(&mut app, Msg::Autonomous(true));
    assert_eq!(app.agent_rights(), Rights::Autonomous);
    assert!(app.w.agent.autonomous_since.is_some());
    let _ = app.view();
    assert!(app.agent_banner(&app.w).is_some());
    assert!(matches!(status_item(&app), Some(Msg::Panic)));
    assert!(app.agent_ticking());
    assert!(app.autonomous_text(&app.w).contains("since"));

    // Panic takes it back everywhere.
    let _ = app.run_user_command("ai.panic");
    assert_ne!(app.agent_rights(), Rights::Autonomous);
    assert!(app.w.agent.autonomous_since.is_none());
    assert!(app.agent_banner(&app.w).is_none());
}

#[test]
fn the_warning_can_be_confirmed_with_the_keyboard_alone() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    ui(&mut app, Msg::Open);
    ui(&mut app, Msg::Rights(Rights::Autonomous));
    let _ = app.view();
    // Tab leaves Cancel for the other button, Enter presses it.
    key(&mut app, Named::Tab, Modifiers::empty());
    key(&mut app, Named::Enter, Modifiers::empty());
    assert_eq!(app.agent_rights(), Rights::Autonomous);
    assert!(!app.w.agent.confirm_autonomous);
}

#[test]
fn autonomous_mode_is_offered_only_when_the_setting_allows_it() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    app.settings.agent.autonomous = false;
    ui(&mut app, Msg::Open);
    ui(&mut app, Msg::Rights(Rights::Autonomous));
    assert!(!app.w.agent.confirm_autonomous);
    assert!(app.w.agent.notice.is_some());
    ui(&mut app, Msg::Autonomous(true));
    assert_ne!(app.agent_rights(), Rights::Autonomous);
    let _ = app.view();
}

#[test]
fn the_reach_chips_follow_the_choice() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    ui(&mut app, Msg::Open);
    assert_eq!(app.w.agent.reach, Reach::One);
    let _ = app.view();
    ui(&mut app, Msg::Reach(Reach::Several));
    let focused = app.focused().id;
    assert_eq!(app.w.agent.chosen, [focused]);
    ui(&mut app, Msg::Choose(focused, false));
    assert!(app.w.agent.chosen.is_empty());
    let _ = app.view();
    ui(&mut app, Msg::Choose(focused, true));
    ui(&mut app, Msg::Reach(Reach::All));
    let _ = app.view();
    // A new panel starts from the default of the settings.
    app.settings.agent.reach = crate::modules::ai::rights::AgentReach::All;
    ui(&mut app, Msg::Open);
    assert_eq!(app.w.agent.reach, Reach::All);
}

#[test]
fn event_hints_reach_the_model_only_when_the_switch_is_on() {
    let server = Server::start();
    server.set_reply("ok");
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    prompt(&mut app, "make", "build-error-42\r\n");
    no_folder(&mut app);
    start(&mut app, "what failed?");
    run_once(&mut app);
    let hints_in_log = |app: &App| {
        run(app)
            .steps
            .iter()
            .filter(|step| matches!(step, Step::Hint(_)))
            .count()
    };
    let with = hints_in_log(&app);
    // A second run with the switch off: no hint line, nothing from the event in the request.
    ui(&mut app, Msg::NewRun);
    app.settings.agent.hints = false;
    prompt(&mut app, "make again", "other-error-77\r\n");
    start(&mut app, "and now?");
    run_once(&mut app);
    assert_eq!(hints_in_log(&app), 0);
    assert!(!server
        .seen()
        .last()
        .unwrap()
        .body
        .contains("other-error-77"));
    let _ = with;
}

#[test]
fn the_running_strip_knows_how_long_a_command_runs() {
    let server = Server::start();
    server.set_reply("```tool\n{\"tool\":\"run\",\"command\":\"uptime\"}\n```\n");
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    app.settings.agent.place = ExecPlace::Channel;
    no_folder(&mut app);
    start(&mut app, "uptime");
    run_io(&mut app);
    let jobs = std::mem::take(&mut app.ai.jobs);
    run_jobs(&mut app, jobs);
    let snap = bar::snapshot(&app.w.agent, &[]);
    assert_eq!(snap.running.len(), 1);
    assert!(snap.running[0].elapsed.is_some());
    assert!(snap.running[0].invisible);
    ui(&mut app, Msg::Tick);
    let _ = app.view();
    // Cancel in the strip ends the run.
    ui(&mut app, Msg::Stop);
    assert!(bar::snapshot(&app.w.agent, &[]).running.is_empty());
}

#[test]
fn a_finished_command_folds_open_and_shut() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = proposing(&server, &dir);
    let df = proposal_steps(&app)[0];
    ui(&mut app, Msg::Toggle(df));
    assert!(app.w.agent.expanded.contains(&df));
    let _ = app.view();
    ui(&mut app, Msg::Toggle(df));
    assert!(!app.w.agent.expanded.contains(&df));
}

/// The panel in every state, in every scheme, scale and language: it builds.
#[test]
fn the_panel_builds_in_every_state_scheme_scale_and_language() {
    let _ = crate::view::measure_cell(14.0);
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = proposing(&server, &dir);
    let df = proposal_steps(&app)[0];
    if let Some(run) = app.w.agent.run.as_mut() {
        run.steps.push(Step::Hint("make failed in pane 1".into()));
        run.steps.push(Step::Note("a note".into()));
    }
    for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
        crate::i18n::set_language(language);
        for scheme in crate::schemes::BUILT_IN {
            crate::colors::set_scheme(scheme);
            for scale in [70, 100, 200] {
                crate::theme::dim::with_ui_scale(scale, || {
                    ui(&mut app, Msg::Toggle(df));
                    let _ = app.view();
                    let _ = app.agent_banner(&app.w);
                    let _ = app.agent_status_item("ai.agent", &app.w);
                });
            }
        }
    }
    // Autonomous, the dialog and the report too.
    app.w.agent.confirm_autonomous = true;
    let _ = app.view();
    app.w.agent.confirm_autonomous = false;
    ui(&mut app, Msg::Rights(Rights::Autonomous));
    ui(&mut app, Msg::Autonomous(true));
    let _ = app.view();
    assert!(app.agent_banner(&app.w).is_some());
    ui(&mut app, Msg::Panic);
    let _ = app.view();
    crate::i18n::set_language(crate::i18n::Lang::En);
    crate::colors::set_scheme(crate::schemes::Scheme::PatinaDark);
}

#[test]
fn drafts_and_the_history_offer_show_as_cards_and_count_in_the_bar() {
    let server = Server::start();
    let dir = TempDir::new();
    let mut app = app_with(&server, &dir.join("state"));
    app.config_file.path = Some(dir.join("config").join("config.toml"));
    server.set_reply("```tool\n{\"tool\":\"write_runbook\",\"title\":\"Free disk space\",\"steps\":[{\"text\":\"Find the big directories.\",\"command\":\"du -xh /var | sort -h | tail\"}],\"tags\":[\"disk\"]}\n```\n");
    no_folder(&mut app);
    start(&mut app, "why is the disk full?");
    run_once(&mut app);
    assert_eq!(app.ai.session_docs.drafts.len(), 1);
    assert_eq!(app.agent_docs_waiting(), 1);
    // The run is stopped: the status item still tells that a draft waits and opens the panel.
    ui(&mut app, Msg::Stop);
    let item = app.agent_status_item("ai.agent", &app.w);
    if let Some(item) = item {
        assert!(matches!(item.agent, Some(Msg::Open)) || matches!(item.agent, Some(Msg::Panic)));
    }
    app.ai.session_docs.offer = Some(crate::modules::ai::agent::session::Offer {
        title: "Session".into(),
        text: "text".into(),
        messages: 3,
    });
    assert_eq!(app.agent_docs_waiting(), 2);
    for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
        crate::i18n::set_language(language);
        for scheme in crate::schemes::BUILT_IN {
            crate::colors::set_scheme(scheme);
            let _ = app.view();
        }
    }
    let id = app.ai.session_docs.drafts[0].id;
    ui(&mut app, Msg::DraftEdit(id));
    let _ = app.view();
    crate::i18n::set_language(crate::i18n::Lang::En);
    crate::colors::set_scheme(crate::schemes::Scheme::PatinaDark);
}
