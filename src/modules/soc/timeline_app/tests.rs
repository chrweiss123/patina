// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the timeline card in the application: the blocks of all panes, the jump, the
//! case file link and the export path. Panes run `sleep` (no shell); their output and marks
//! are fed directly, nothing reaches a network.

use super::*;
use crate::modules::case::file::store;
use crate::modules::soc::timeline::Kind;
use crate::session::Shell;

fn app() -> App {
    let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
    let mut app = App::with_shell(Some(shell)).0;
    app.w.window = Some(iced::window::Id::unique());
    app
}

fn feed(app: &App, pane: crate::session::PaneId, text: &str) {
    let session = &app.any_pane(pane).expect("pane").session;
    crate::blocks::tests::feed_session(session, text);
}

/// The card with what the background work would have read.
fn opened(app: &mut App) {
    let _ = app.open_timeline();
    let (panes, logs) = app.timeline_gather();
    let logs = read_logs(logs);
    let events = timeline::merge(&panes, &logs);
    let generation = app.w.timeline.as_ref().expect("card").generation;
    let _ = app.timeline_event(Event::Loaded(generation, Arc::new(events), Arc::new(logs)));
}

fn ui(app: &mut App, msg: Msg) {
    let _ = app.timeline_event(Event::Ui(msg));
}

fn card(app: &App) -> &timeline_card::State {
    app.w.timeline.as_ref().expect("card")
}

fn two_panes() -> (App, u64, u64) {
    let mut app = app();
    let first = app.focused().id;
    feed(
        &app,
        first,
        &crate::blocks::tests::command_output("who", "ops pts/0\r\n", 0),
    );
    app.new_tab();
    let second = app.focused().id;
    feed(
        &app,
        second,
        &crate::blocks::tests::command_output("uptime", "up 3 days\r\n", 3),
    );
    feed(&app, second, "\x1b]133;A\x07$ \x1b]133;B\x07");
    (app, first, second)
}

#[test]
fn the_card_lists_the_blocks_of_every_pane_by_time() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let (mut app, first, second) = two_panes();
    opened(&mut app);
    let card = card(&app);
    assert!(!card.loading);
    let rows: Vec<(&str, Option<i32>, Source)> = card
        .events
        .iter()
        .map(|event| (event.text.as_str(), event.exit, event.source))
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, "who");
    assert!(matches!(rows[0].2, Source::Block { pane, .. } if pane == first));
    assert_eq!((rows[1].0, rows[1].1), ("uptime", Some(3)));
    assert!(matches!(rows[1].2, Source::Block { pane, .. } if pane == second));
    // Every row says where it is (the tab), and the filter by pane works on that.
    assert_ne!(card.events[0].label, card.events[1].label);
    assert_eq!(card.labels.len(), 2);
    ui(&mut app, Msg::Pane(true));
    assert_eq!(card_shown(&app), 1);
    ui(&mut app, Msg::Pane(false));
    assert_eq!(card_shown(&app), 2);
    ui(&mut app, Msg::Kind(Kind::Logged, true));
    assert_eq!(card_shown(&app), 0);
    ui(&mut app, Msg::Kind(Kind::Logged, false));
    ui(&mut app, Msg::Text("UPT".into()));
    assert_eq!(card_shown(&app), 1);
    timeline_card::rebuild(card_ref(&app));
}

fn card_shown(app: &App) -> usize {
    card(app).shown.len()
}

fn card_ref(app: &App) -> &timeline_card::State {
    card(app)
}

#[test]
fn enter_jumps_to_the_block_in_its_pane_and_selects_it() {
    let (mut app, first, _) = two_panes();
    opened(&mut app);
    // The cursor on the first row (the block of the first tab), Enter.
    let _ = app.timeline_key(
        &Key::Named(iced::keyboard::key::Named::ArrowDown),
        Modifiers::empty(),
    );
    let _ = app.timeline_key(
        &Key::Named(iced::keyboard::key::Named::Enter),
        Modifiers::empty(),
    );
    assert!(app.w.timeline.is_none(), "the card closes for the block");
    assert_eq!(app.focused().id, first);
    let block = blocks::lock(app.focused().session.blocks())
        .iter()
        .next()
        .map(|block| block.id);
    assert_eq!(app.focused().blocks.selected, block);
}

#[test]
fn a_row_of_a_closed_pane_says_so() {
    let (mut app, _, _) = two_panes();
    opened(&mut app);
    let mut events = (*card(&app).events).clone();
    events[0].source = Source::Block {
        pane: 9999,
        block: 1,
    };
    let logs = Arc::clone(&card(&app).logs);
    app.w
        .timeline
        .as_mut()
        .expect("card")
        .set_events(Arc::new(events), logs);
    ui(&mut app, Msg::Jump(0));
    assert!(app.w.timeline.is_some());
    assert!(card(&app)
        .notice
        .as_ref()
        .is_some_and(|(_, problem)| *problem));
}

#[test]
fn ticked_rows_go_into_the_case_file_once_and_are_marked() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let dir = crate::test_dir::TempDir::new();
    let (mut app, _, _) = two_panes();
    app.settings.recording.folder = dir.path().display().to_string();
    opened(&mut app);
    // Without a case: the card says what to do.
    ui(&mut app, Msg::Tick(1));
    ui(&mut app, Msg::AddToCase);
    assert!(card(&app)
        .notice
        .as_ref()
        .is_some_and(|(text, problem)| *problem && text.contains("Open or create a case")));
    let folder = store::folder(dir.path());
    let (path, case) = store::create(&folder, "INC-7", "ops-day", 1_798_192_800_000).expect("case");
    let _ = app.case_event(crate::modules::case::app::Event::Created(Ok((
        path.clone(),
        Arc::new(case),
    ))));
    app.w.case_card = None;
    let (events, logs) = {
        let card = card(&app);
        (Arc::clone(&card.events), Arc::clone(&card.logs))
    };
    // The entry of the ticked row: the command with its output from the pane.
    let drafts = app.timeline_drafts(&events, &logs, &[1]);
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].title, "uptime");
    assert_eq!(drafts[0].text, "up 3 days");
    assert_eq!(drafts[0].exit, Some(3));
    ui(&mut app, Msg::AddToCase);
    assert!(card(&app).ticked.is_empty());
    // What the background work does, then its answer.
    let case = store::append(&path, &drafts[0], 1_798_192_900_000).expect("added");
    let _ = app.update(Message::Case(crate::modules::case::app::Event::Appended {
        path,
        added: 1,
        case: Some(Arc::new(case)),
        error: None,
    }));
    assert_eq!(card(&app).in_case, [false, true]);
    // Again: nothing more goes in.
    ui(&mut app, Msg::Tick(1));
    ui(&mut app, Msg::AddToCase);
    assert!(card(&app)
        .notice
        .as_ref()
        .is_some_and(|(text, _)| text.contains("has these rows already")));
    timeline_card::rebuild(card(&app));
}

#[test]
fn the_export_path_is_checked_before_anything_is_written() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let (mut app, _, _) = two_panes();
    opened(&mut app);
    for (path, problem) in [
        ("", "Type the path"),
        ("relative.md", "must start with"),
        ("/tmp/x.txt", "extension"),
        ("/tmp/.hidden.md", "cannot be used"),
    ] {
        ui(&mut app, Msg::Path(path.into()));
        ui(&mut app, Msg::Export);
        assert!(
            card(&app)
                .notice
                .as_ref()
                .is_some_and(|(text, bad)| *bad && text.contains(problem)),
            "{path}"
        );
    }
    // The extension follows the format.
    ui(&mut app, Msg::Path("/tmp/out.md".into()));
    ui(&mut app, Msg::Format(timeline::Format::Csv));
    assert_eq!(card(&app).path, "/tmp/out.csv");
    let home = std::path::Path::new("/home/ops");
    assert_eq!(
        timeline::export_path("~/t.json", Some(home), timeline::Format::Json),
        Ok(home.join("t.json"))
    );
    assert_eq!(
        timeline::export_path("~/t.json", None, timeline::Format::Json),
        Err(timeline::PathError::NotAbsolute)
    );
    assert_eq!(
        timeline::export_path("/tmp/a\u{7}.csv", None, timeline::Format::Csv),
        Err(timeline::PathError::Invalid)
    );
}

#[test]
fn a_late_reading_does_not_replace_a_newer_one() {
    let (mut app, _, _) = two_panes();
    opened(&mut app);
    let old = card(&app).generation;
    let _ = app.timeline_event(Event::Ui(Msg::Refresh));
    let _ = app.timeline_event(Event::Loaded(old, Arc::new(Vec::new()), Arc::default()));
    assert_eq!(card(&app).events.len(), 2);
    assert!(card(&app).loading);
}
