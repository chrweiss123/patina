// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the input editor in the app. The panes run `sleep` behind a shell that ignores
//! Ctrl+C: the terminal itself echoes what reaches them, and prompts are fed as output.

use std::time::{Duration, Instant};

use alacritty_terminal::tty::Shell;
use iced::widget::pane_grid::Axis;

use super::*;
use crate::config;
use crate::test_env::key_press as press;

const PROMPT: &str = "admin@web-01:~$ ";

fn program() -> Shell {
    Shell::new(
        crate::test_env::sh(),
        vec!["-c".to_owned(), "trap '' INT; exec sleep 600".to_owned()],
    )
}

fn app_with(settings: config::Settings, program: Shell) -> App {
    let mut app = App::with_settings(Some(program), None, settings).0;
    app.w.window = Some(iced::window::Id::unique());
    app
}

/// An app whose new panes start with the editor.
fn app() -> App {
    let mut settings = config::Settings::default();
    settings.editor.enabled = true;
    app_with(settings, program())
}

/// Output as the pane's program would print it, then the wake-up. The echo of earlier keys
/// comes first (while it arrives, the terminal is busy and the editor keeps its last look).
fn feed(app: &mut App, pane: PaneId, text: &str) {
    settle(app, pane);
    let session = &app.any_pane(pane).expect("pane").session;
    crate::blocks::tests::feed_session(session, text);
    let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
}

/// Waits until the pane's screen has not changed for a moment.
fn settle(app: &App, pane: PaneId) {
    let end = Instant::now() + Duration::from_secs(3);
    let mut last = screen(app, pane);
    let mut still = Instant::now();
    while Instant::now() < end && still.elapsed() < Duration::from_millis(150) {
        std::thread::sleep(Duration::from_millis(25));
        let now = screen(app, pane);
        if now != last {
            last = now;
            still = Instant::now();
        }
    }
}

fn screen(app: &App, pane: PaneId) -> String {
    app.any_pane(pane).expect("pane").session.visible_text()
}

fn wait_for_echo(app: &App, pane: PaneId, text: &str) {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if screen(app, pane).contains(text) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("no echo of {text:?} in:\n{}", screen(app, pane));
}

/// Nothing with `text` reached the pane (its terminal would have echoed it by now).
fn no_echo(app: &App, pane: PaneId, text: &str) {
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !screen(app, pane).contains(text),
        "{text:?} reached the pane:\n{}",
        screen(app, pane)
    );
}

fn gate(app: &App, pane: PaneId) -> Gate {
    app.any_pane(pane)
        .and_then(|pane| pane.editor.as_ref())
        .expect("editor")
        .gate
}

fn field(app: &App, pane: PaneId) -> String {
    app.any_pane(pane)
        .and_then(|pane| pane.editor.as_ref())
        .expect("editor")
        .text()
}

/// Types into the field as the text field does while it has the keyboard focus.
fn type_into(app: &mut App, pane: PaneId, text: &str) {
    for c in text.chars() {
        let edit = if c == '\n' {
            text_editor::Edit::Enter
        } else {
            text_editor::Edit::Insert(c)
        };
        let _ = app.update(Message::Editor(
            pane,
            Msg::Action(text_editor::Action::Edit(edit)),
        ));
    }
}

fn command(app: &mut App, pane: PaneId, command: Command) {
    let _ = app.update(Message::Editor(pane, Msg::Key(command)));
}

/// A key no field took (the field did not have the keyboard focus, or it is disabled).
fn key(app: &mut App, key: Key, modifiers: Modifiers, text: Option<&str>) {
    let _ = app.update(press(key, modifiers, text));
}

fn letter(app: &mut App, c: &str) {
    key(app, Key::Character(c.into()), Modifiers::empty(), Some(c));
}

/// The focused pane, its program started and its prompt shown: the editor takes the keys.
fn ready(app: &mut App) -> PaneId {
    let pane = app.focused().id;
    feed(app, pane, PROMPT);
    assert_eq!(gate(app, pane), Gate::Active, "{}", screen(app, pane));
    pane
}

#[test]
fn new_panes_follow_the_setting_and_the_shortcut_switches_one_pane() {
    let mut plain = app_with(config::Settings::default(), program());
    assert!(plain.focused().editor.is_none());
    let mut app = app();
    let pane = app.focused().id;
    assert!(app.focused().editor.is_some());
    // Ctrl+Shift+J switches it off and on again.
    key(
        &mut app,
        Key::Character("j".into()),
        Modifiers::CTRL | Modifiers::SHIFT,
        None,
    );
    assert!(app.focused().editor.is_none());
    let _ = app.update(Message::Menu(crate::menu::Message::Choose(
        crate::keymap::Action::ToggleEditor,
    )));
    assert!(app.focused().editor.is_some());
    // A split pane starts with it too.
    app.split_focused(Axis::Vertical);
    assert!(app.focused().editor.is_some() && app.focused().id != pane);
    // Changing the setting switches every open pane to the new value.
    let mut settings = app.settings.clone();
    settings.editor.enabled = false;
    let _ = app.update(Message::settings_changed(settings));
    assert!(app.tab().ordered_panes().all(|pane| pane.editor.is_none()));
    let mut settings = plain.settings.clone();
    settings.editor.enabled = true;
    let _ = plain.update(Message::settings_changed(settings));
    assert!(plain.focused().editor.is_some());
}

#[test]
fn the_editor_takes_the_keys_only_at_a_recognised_prompt() {
    let mut app = app();
    let pane = app.focused().id;
    // A bare "$ " is no recognised prompt: keys go to the program.
    feed(&mut app, pane, "$ ");
    assert_eq!(gate(&app, pane), Gate::NoPrompt);
    assert!(app.editor_field().is_none());
    letter(&mut app, "q");
    wait_for_echo(&app, pane, "$ q");
    assert_eq!(field(&app, pane), "");
    // What was typed into the shell's line keeps the editor waiting until it is sent.
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    assert_eq!(gate(&app, pane), Gate::LineDirty, "q is still on the line");
    key(&mut app, Key::Named(Named::Enter), Modifiers::empty(), None);
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    assert_eq!(gate(&app, pane), Gate::Active);
    assert_eq!(
        app.editor_field(),
        Some(&app.focused().editor.as_ref().unwrap().id)
    );
    // A prompt the shell integration marked counts without the user@host highlight.
    let mut settings = config::Settings::default();
    settings.editor.enabled = true;
    settings.terminal.highlight_user_host = false;
    let mut marked = app_with(settings, program());
    let pane = marked.focused().id;
    feed(&mut marked, pane, PROMPT);
    assert_eq!(
        gate(&marked, pane),
        Gate::NoPrompt,
        "no highlight, no marks"
    );
    feed(&mut marked, pane, "\r\n\x1b]133;A\x07$ \x1b]133;B\x07");
    assert_eq!(gate(&marked, pane), Gate::Active);
}

#[test]
fn keys_at_a_password_prompt_go_to_the_program_and_never_into_the_field() {
    let mut app = app();
    let pane = ready(&mut app);
    type_into(&mut app, pane, "sudo -v");
    command(&mut app, pane, Command::Submit);
    wait_for_echo(&app, pane, "sudo -v");
    assert_eq!(field(&app, pane), "");
    feed(&mut app, pane, "\r\n[sudo] password for chris: ");
    assert_eq!(gate(&app, pane), Gate::Password);
    assert!(app.editor_field().is_none());
    for c in ["h", "u", "n", "t", "e", "r", "2"] {
        letter(&mut app, c);
    }
    wait_for_echo(&app, pane, "chris: hunter2");
    assert_eq!(field(&app, pane), "");
    // The field is shown without its action (it takes nothing), with the state as its text.
    let found = app.any_pane(pane).unwrap();
    assert!(bar(found, app.metrics, &app.keymap, true, true).is_some());
    assert_eq!(
        Gate::Password.state_text(),
        Some("Password prompt – keys go straight to the program and are not kept.")
    );
    // A program that reads with echo off at a prompt that looks like any other.
    let mut settings = config::Settings::default();
    settings.editor.enabled = true;
    let hidden = Shell::new(
        crate::test_env::sh(),
        vec![
            "-c".to_owned(),
            format!("stty -echo; printf '{PROMPT}'; exec sleep 600"),
        ],
    );
    let mut app = app_with(settings, hidden);
    let pane = app.focused().id;
    wait_for_echo(&app, pane, "admin@web-01");
    let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
    assert!(app.any_pane(pane).unwrap().session.echo_hidden());
    assert_eq!(gate(&app, pane), Gate::Password);
    letter(&mut app, "s");
    assert_eq!(field(&app, pane), "");
}

#[test]
fn the_editor_is_off_in_full_screen_programs() {
    let mut app = app();
    let pane = ready(&mut app);
    type_into(&mut app, pane, "draft");
    feed(&mut app, pane, "\x1b[?1049h");
    assert_eq!(gate(&app, pane), Gate::FullScreen);
    assert!(!Gate::FullScreen.shows_bar());
    let found = app.any_pane(pane).unwrap();
    assert!(bar(found, app.metrics, &app.keymap, true, true).is_none());
    assert!(app.editor_field().is_none() && app.refocus_target().is_none());
    letter(&mut app, "a");
    wait_for_echo(&app, pane, "a");
    // Keys of a full-screen program say nothing about the shell's line: back at a prompt
    // the editor returns with its text.
    feed(&mut app, pane, "\x1b[?1049l");
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    assert_eq!(gate(&app, pane), Gate::Active);
    assert_eq!(field(&app, pane), "draft");
}

#[test]
fn enter_sends_the_text_and_enter_and_clears_the_field() {
    let mut app = app();
    let pane = ready(&mut app);
    type_into(&mut app, pane, "echo one");
    command(&mut app, pane, Command::Submit);
    wait_for_echo(&app, pane, "echo one");
    assert_eq!(field(&app, pane), "");
    // An empty field sends Enter alone.
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    command(&mut app, pane, Command::Submit);
    assert!(app.any_pane(pane).unwrap().line.line().is_empty());
    // Two lines go as one text with line breaks (no bracketed paste here: as Enter each).
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    type_into(&mut app, pane, "echo a\necho b");
    assert_eq!(field(&app, pane), "echo a\necho b");
    command(&mut app, pane, Command::Submit);
    wait_for_echo(&app, pane, "echo b");
    assert_eq!(field(&app, pane), "");
}

#[test]
fn live_protection_holds_the_editors_command_and_keeps_its_text() {
    let mut settings = config::Settings::default();
    settings.editor.enabled = true;
    settings.broadcast.confirm_commands = vec!["rm -rf".to_owned()];
    let mut app = app_with(settings, program());
    let pane = ready(&mut app);
    app.any_pane_mut(pane).unwrap().live = true;
    type_into(&mut app, pane, "rm -rf /tmp/x");
    command(&mut app, pane, Command::Submit);
    let held = app
        .w
        .pending_run
        .as_ref()
        .expect("the confirmation is open");
    assert_eq!(held.origin, Origin::Editor(pane));
    assert_eq!(held.warning.rule, "rm -rf");
    assert_eq!(field(&app, pane), "rm -rf /tmp/x");
    // While it is open, the field takes nothing.
    assert!(!keys_free(&app.w));
    type_into(&mut app, pane, "zzz");
    assert_eq!(field(&app, pane), "rm -rf /tmp/x");
    let _ = app.update(Message::Guard(crate::guard::Msg::Cancel));
    assert!(app.w.pending_run.is_none());
    assert_eq!(field(&app, pane), "rm -rf /tmp/x", "Cancel keeps the text");
    no_echo(&app, pane, "rm -rf");
    // Again, and Run: sent once, the field is empty.
    command(&mut app, pane, Command::Submit);
    assert!(app.w.pending_run.is_some());
    let _ = app.update(Message::Guard(crate::guard::Msg::Run));
    wait_for_echo(&app, pane, "rm -rf /tmp/x");
    assert_eq!(field(&app, pane), "");
    assert_eq!(screen(&app, pane).matches("rm -rf /tmp/x").count(), 1);
}

#[test]
fn broadcast_reaches_the_included_panes_and_several_lines_ask_first() {
    let mut app = app();
    let first = app.focused().id;
    app.split_focused(Axis::Vertical);
    app.split_focused(Axis::Horizontal);
    let ids: Vec<PaneId> = app.tab().ordered_panes().map(|pane| pane.id).collect();
    assert_eq!(ids.len(), 3);
    let index = app.w.active;
    app.set_broadcast(index, true);
    let excluded = *ids.iter().find(|id| **id != first).unwrap();
    app.toggle_excluded(excluded);
    let source = *ids
        .iter()
        .find(|id| **id != first && **id != excluded)
        .unwrap();
    let included = [first, source];
    let (index, handle) = app.locate(source).unwrap();
    assert_eq!(index, app.w.active);
    app.set_focus(handle);
    for id in &ids {
        feed(&mut app, *id, PROMPT);
    }
    assert_eq!(gate(&app, source), Gate::Active);
    type_into(&mut app, source, "echo hi");
    command(&mut app, source, Command::Submit);
    for id in included {
        wait_for_echo(&app, id, "echo hi");
    }
    no_echo(&app, excluded, "echo hi");
    assert_eq!(field(&app, source), "");
    // Two lines for two panes: the question first, in the editor's words.
    for id in &ids {
        feed(&mut app, *id, &format!("\r\n{PROMPT}"));
    }
    type_into(&mut app, source, "echo x1\necho x2");
    command(&mut app, source, Command::Submit);
    let pending = app.w.pending_paste.clone().expect("the question is open");
    assert!(pending.editor && pending.source == source);
    assert_eq!(broadcast::question(&pending), "Send 2 lines to 2 panes?");
    assert_eq!(field(&app, source), "echo x1\necho x2");
    let _ = app.update(Message::Broadcast(broadcast::Msg::ConfirmPaste));
    for id in included {
        wait_for_echo(&app, id, "echo x2");
    }
    no_echo(&app, excluded, "echo x2");
    assert_eq!(field(&app, source), "");
}

#[test]
fn a_paste_goes_into_the_field_cleaned_and_sends_nothing() {
    let mut settings = config::Settings::default();
    settings.editor.enabled = true;
    settings.extras.clean_paste = true;
    let mut app = app_with(settings, program());
    let pane = ready(&mut app);
    let _ = app.update(Message::Paste(Some(
        "echo a\u{202e}b\x1b[31m\nls".to_owned(),
    )));
    assert_eq!(field(&app, pane), "echo ab[31m\nls");
    assert!(app.w.toast.is_some(), "the cleaning says so");
    assert!(app.any_pane(pane).unwrap().line.line().is_empty());
    no_echo(&app, pane, "echo");
    // The field's own paste (Ctrl+V) is cleaned the same way.
    let pasted = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new("\u{7}x".to_owned())));
    let _ = app.update(Message::Editor(pane, Msg::Action(pasted)));
    assert_eq!(field(&app, pane), "echo ab[31m\nlsx");
}

#[test]
fn escape_gives_normal_input_until_the_next_prompt() {
    let mut app = app();
    let pane = ready(&mut app);
    type_into(&mut app, pane, "kept");
    command(&mut app, pane, Command::Escape);
    assert_eq!(gate(&app, pane), Gate::Escaped);
    letter(&mut app, "x");
    wait_for_echo(&app, pane, "$ x");
    assert_eq!(field(&app, pane), "kept");
    // Esc with text on the shell's line goes to the shell.
    key(
        &mut app,
        Key::Named(Named::Escape),
        Modifiers::empty(),
        None,
    );
    assert_eq!(gate(&app, pane), Gate::Escaped);
    // Enter there, and the next prompt: back to the editor. (Right after Esc the shell's
    // line editor reads Enter as Alt+Enter: the second one sends the line.)
    key(&mut app, Key::Named(Named::Enter), Modifiers::empty(), None);
    key(&mut app, Key::Named(Named::Enter), Modifiers::empty(), None);
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    assert_eq!(gate(&app, pane), Gate::Active);
    assert_eq!(field(&app, pane), "kept");
    // Esc again, and Esc at the clean line: back at once (that Esc is not sent).
    command(&mut app, pane, Command::Escape);
    assert_eq!(gate(&app, pane), Gate::Escaped);
    key(
        &mut app,
        Key::Named(Named::Escape),
        Modifiers::empty(),
        None,
    );
    assert_eq!(gate(&app, pane), Gate::Active);
    assert!(app.any_pane(pane).unwrap().line.line().is_empty());
}

#[test]
fn tab_without_a_suggestion_hands_the_line_to_the_shell() {
    let mut app = app();
    let pane = ready(&mut app);
    type_into(&mut app, pane, "ech");
    command(&mut app, pane, Command::ShellComplete);
    wait_for_echo(&app, pane, "$ ech");
    assert_eq!(field(&app, pane), "");
    assert_eq!(gate(&app, pane), Gate::Escaped);
    // Several lines: nothing happens.
    key(&mut app, Key::Named(Named::Enter), Modifiers::empty(), None);
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    assert_eq!(gate(&app, pane), Gate::Active);
    type_into(&mut app, pane, "a\nb");
    command(&mut app, pane, Command::ShellComplete);
    assert_eq!(field(&app, pane), "a\nb");
}

#[test]
fn ctrl_c_clears_the_field_and_an_empty_field_passes_it_on() {
    let mut app = app();
    let pane = ready(&mut app);
    type_into(&mut app, pane, "half a comm");
    // The key arrives while the field lost the keyboard focus: the same as in the field.
    key(
        &mut app,
        Key::Character("c".into()),
        Modifiers::CTRL,
        Some("\u{3}"),
    );
    assert_eq!(field(&app, pane), "");
    no_echo(&app, pane, "^C");
    key(
        &mut app,
        Key::Character("c".into()),
        Modifiers::CTRL,
        Some("\u{3}"),
    );
    wait_for_echo(&app, pane, "^C");
}

#[test]
fn keys_without_the_keyboard_focus_still_land_in_the_field() {
    let mut app = app();
    let pane = ready(&mut app);
    for c in ["l", "s"] {
        letter(&mut app, c);
    }
    key(
        &mut app,
        Key::Named(Named::Space),
        Modifiers::empty(),
        Some(" "),
    );
    letter(&mut app, "x");
    key(
        &mut app,
        Key::Named(Named::Backspace),
        Modifiers::empty(),
        None,
    );
    assert_eq!(field(&app, pane), "ls ");
    // Ctrl+U deletes to the start of the line, Ctrl+Z (no action) is dropped.
    key(&mut app, Key::Character("u".into()), Modifiers::CTRL, None);
    assert_eq!(field(&app, pane), "");
    key(&mut app, Key::Character("z".into()), Modifiers::CTRL, None);
    no_echo(&app, pane, "ls");
    no_echo(&app, pane, "^Z");
    // Shortcuts still work while editing: a new tab.
    letter(&mut app, "w");
    let tabs = app.w.tabs.len();
    key(
        &mut app,
        Key::Character("t".into()),
        Modifiers::CTRL | Modifiers::SHIFT,
        None,
    );
    assert_eq!(app.w.tabs.len(), tabs + 1);
    assert_eq!(field(&app, pane), "w");
    // Enter without the focus sends.
    app.w.active = 0;
    assert_eq!(app.focused().id, pane);
    key(&mut app, Key::Named(Named::Enter), Modifiers::empty(), None);
    wait_for_echo(&app, pane, "$ w");
    assert_eq!(field(&app, pane), "");
}

#[test]
fn snippets_and_run_again_fill_the_field() {
    let mut app = app();
    let pane = ready(&mut app);
    let _ = app.snippet_send("uptime".to_owned(), false);
    assert_eq!(field(&app, pane), "uptime");
    no_echo(&app, pane, "uptime");
    // A snippet with "Send Enter" goes out through the editor's checks.
    let _ = app.snippet_send(" -p".to_owned(), true);
    wait_for_echo(&app, pane, "uptime -p");
    assert_eq!(field(&app, pane), "");
    // "Run again" replaces what is in the field.
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    type_into(&mut app, pane, "draft");
    assert!(app.editor_takes_rerun(pane, "make test"));
    assert_eq!(field(&app, pane), "make test");
    // Without the editor taking keys, a snippet takes its usual way.
    command(&mut app, pane, Command::Escape);
    assert!(!app.editor_takes_rerun(pane, "make"));
    let _ = app.snippet_send("whoami".to_owned(), false);
    wait_for_echo(&app, pane, "whoami");
    assert_eq!(field(&app, pane), "make test");
}

#[test]
fn the_fields_key_binding_follows_the_mapping() {
    let app = app();
    let id = app.focused().id;
    let press_of = |key: Key, modifiers: Modifiers, text: Option<&str>, focused: bool| KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Unidentified(NativeCode::Unidentified),
        modifiers,
        text: text.map(Into::into),
        status: if focused {
            Status::Focused { is_hovered: false }
        } else {
            Status::Active
        },
    };
    let ctx = keys::Ctx {
        single_line: true,
        at_end: true,
        first_line: true,
        last_line: true,
        ..keys::Ctx::default()
    };
    let enter = press_of(Key::Named(Named::Enter), Modifiers::empty(), None, true);
    assert!(matches!(
        key_binding(enter.clone(), ctx, &app.keymap, true, id),
        Some(Binding::Custom(Message::Editor(pane, Msg::Key(Command::Submit)))) if pane == id
    ));
    // Not while it cannot take keys, nor without the keyboard focus.
    assert!(key_binding(enter, ctx, &app.keymap, false, id).is_none());
    let unfocused = press_of(Key::Named(Named::Enter), Modifiers::empty(), None, false);
    assert!(key_binding(unfocused, ctx, &app.keymap, true, id).is_none());
    let shift_enter = press_of(Key::Named(Named::Enter), Modifiers::SHIFT, None, true);
    assert!(matches!(
        key_binding(shift_enter, ctx, &app.keymap, true, id),
        Some(Binding::Enter)
    ));
    let typed = press_of(
        Key::Character("a".into()),
        Modifiers::empty(),
        Some("a"),
        true,
    );
    assert!(matches!(
        key_binding(typed, ctx, &app.keymap, true, id),
        Some(Binding::Insert('a'))
    ));
    let new_tab = press_of(
        Key::Character("t".into()),
        Modifiers::CTRL | Modifiers::SHIFT,
        None,
        true,
    );
    assert!(key_binding(new_tab, ctx, &app.keymap, true, id).is_none());
    let kill = press_of(Key::Character("u".into()), Modifiers::CTRL, None, true);
    assert!(matches!(
        key_binding(kill, ctx, &app.keymap, true, id),
        Some(Binding::Sequence(steps)) if matches!(
            steps.as_slice(),
            [Binding::Select(text_editor::Motion::Home), Binding::Backspace]
        )
    ));
}

#[test]
fn tunnel_consoles_never_get_an_editor() {
    let mut app = app();
    let pane = app.focused().id;
    app.any_pane_mut(pane).unwrap().tunnel = Some("db".to_owned());
    app.any_pane_mut(pane).unwrap().editor = None;
    let _ = app.toggle_editor(pane);
    assert!(app.focused().editor.is_none());
    let mut settings = app.settings.clone();
    settings.editor.enabled = false;
    let _ = app.update(Message::settings_changed(settings.clone()));
    settings.editor.enabled = true;
    let _ = app.update(Message::settings_changed(settings));
    assert!(app.focused().editor.is_none());
}

#[test]
fn the_states_of_the_bar_are_translated() {
    for gate in [
        Gate::Password,
        Gate::Escaped,
        Gate::NoPrompt,
        Gate::LineDirty,
    ] {
        let text = gate.state_text().expect("a state line");
        assert!(crate::i18n::tests::has_german(text), "{text}");
    }
}
