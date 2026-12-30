// SPDX-License-Identifier: GPL-3.0-or-later
//! The `agents` module on and off: the detection of coding agents, the palette list, the "waits"
//! mark and the resume bar are there while it is on and gone while it is off; the settings stay.

use std::time::{Duration, Instant};

use super::detect::{by_program, State, Tracker};
use crate::notify::TabMark;
use crate::App;

fn app() -> App {
    crate::test_env::app()
}

fn settings_have_agents(app: &mut App) -> bool {
    app.open_settings();
    let dialog = app.settings_dialog.as_ref().expect("the settings open");
    let section = dialog.schema.sections.iter().any(|s| s.id == "agents");
    let rows = ["notifications.agents", "notifications.agent_quiet_secs"]
        .iter()
        .map(|key| dialog.schema.item(key).is_some())
        .collect::<Vec<_>>();
    assert!(
        rows.iter().all(|row| *row == section),
        "the section and its rows come and go together"
    );
    app.settings_dialog = None;
    section
}

/// A pane that has an agent in its foreground, as the detection would have found it.
fn with_working_agent(app: &mut App) {
    let claude = by_program("claude").expect("claude is a known agent");
    let pane = app.focused_mut();
    pane.agent.tracker = Some(Tracker::new(claude, Instant::now()));
    assert_eq!(pane.agent.tracker.unwrap().state(), State::Working);
}

#[test]
fn the_manifest_adds_no_command_and_needs_nothing() {
    let manifest = super::MODULE.manifest();
    assert!(manifest.needs.is_empty());
    assert!(manifest.default_on);
    assert!(manifest.contributes.commands.is_empty());
    assert!(crate::keymap::table_parts("agents").0.is_empty());
}

#[test]
fn off_nothing_is_looked_at_listed_marked_or_offered_and_on_brings_it_back() {
    let mut app = app();
    assert!(app.agents_on());
    assert!(settings_have_agents(&mut app));
    with_working_agent(&mut app);
    app.w.tabs[0].finished = Some(TabMark::Waiting);
    app.focused_mut().agent.resume = by_program("codex");
    assert_eq!(app.agent_infos().len(), 1);
    assert!(app.agents_timer_wanted());

    let _ = app.switch_module("agents", false);
    assert!(!app.agents_on());
    // Forgotten: no tracker, no mark, nothing in the palette, no timer.
    assert!(app.focused().agent.tracker.is_none());
    assert_eq!(app.w.tabs[0].finished, None);
    assert!(app.agent_infos().is_empty());
    assert!(!app.agents_timer_wanted());
    // New output does not start a detection.
    let on = app.agents_on();
    app.focused_mut().agent_output(on, Instant::now());
    assert!(app.focused().agent.tracker.is_none());
    // The tick does nothing even with a tracker (a stale one).
    with_working_agent(&mut app);
    app.agents_tick(Instant::now() + Duration::from_secs(600));
    assert_eq!(app.w.tabs[0].finished, None);
    assert!(app.agent_infos().is_empty());
    // The resume offer is hidden but kept, the settings are gone from the page, the values stay.
    assert!(app.focused().agent.resume.is_some());
    assert!(app.agent_bar(app.focused(), 800.0).is_none());
    assert!(!settings_have_agents(&mut app));
    assert!(app.settings.notifications.agents);

    let _ = app.switch_module("agents", true);
    assert!(app.agents_on());
    assert!(settings_have_agents(&mut app));
    assert!(app.agent_bar(app.focused(), 800.0).is_some());
}

struct ResetLanguage;
impl Drop for ResetLanguage {
    fn drop(&mut self) {
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}

#[test]
fn the_german_texts_come_from_the_modules_own_catalogue() {
    let _reset = ResetLanguage;
    let mut app = app();
    crate::i18n::set_language(crate::i18n::Lang::De);
    let _ = app.switch_module("agents", false);
    assert_eq!(
        app.w.toast.as_ref().unwrap().text,
        "Coding-Agents ist ausgeschaltet."
    );
}
