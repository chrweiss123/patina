// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the input editor in the app. The panes run `sleep` behind a shell that ignores
//! Ctrl+C: the terminal itself echoes what reaches them, and prompts are fed as output.

use std::time::{Duration, Instant};

use crate::session::Shell;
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
    type_into(&mut app, pane, "rm -rf");
    // The hint beside the field says it before Enter.
    let live = app.focused().editor.as_ref().unwrap().live.clone();
    assert_eq!(
        live.map(|hint| (hint.rule, hint.hosts.len())),
        Some(("rm -rf".to_owned(), 1))
    );
    let found = app.any_pane(pane).unwrap();
    assert!(bar(found, app.metrics, &app.keymap, true, true).is_some());
    type_into(&mut app, pane, " /tmp/x");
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
    assert!(!app.editor_free(&app.w));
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
    // What an input method composes is typed text: not cleaned (typographic quotes stay, no
    // toast), but control characters still never get in.
    app.w.toast = None;
    let composed =
        text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new("\u{7}„x“".to_owned())));
    let _ = app.update(Message::Editor(pane, Msg::Action(composed)));
    assert_eq!(field(&app, pane), "echo ab[31m\nls„x“");
    assert!(app.w.toast.is_none());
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
    let _ = app.snippet_send("uptime".to_owned(), false, None);
    assert_eq!(field(&app, pane), "uptime");
    no_echo(&app, pane, "uptime");
    // A snippet with "Send Enter" goes out through the editor's checks.
    let _ = app.snippet_send(" -p".to_owned(), true, None);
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
    let _ = app.snippet_send("whoami".to_owned(), false, None);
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
    // The paste key reads the clipboard through the app (a paste, cleaned there).
    let paste = press_of(Key::Character("v".into()), Modifiers::CTRL, None, true);
    assert!(matches!(
        key_binding(paste, ctx, &app.keymap, true, id),
        Some(Binding::Custom(Message::Editor(pane, Msg::PasteKey))) if pane == id
    ));
    // Copy and cut go through the app too (masked in presentation mode).
    let selected = keys::Ctx {
        has_selection: true,
        ..ctx
    };
    let copy = press_of(
        Key::Character("c".into()),
        Modifiers::CTRL | Modifiers::SHIFT,
        None,
        true,
    );
    assert!(matches!(
        key_binding(copy, selected, &app.keymap, true, id),
        Some(Binding::Custom(Message::Editor(pane, Msg::CopyKey { cut: false }))) if pane == id
    ));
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

/// The commands of the input history for `key`.
fn kept(app: &App, key: &str) -> Vec<String> {
    app.editor_history
        .entries(key)
        .map(|entry| entry.command.clone())
        .collect()
}

/// The history key of the test prompt ("admin@web-01:~$ ").
const HOST: &str = "web-01";

/// Types `text` into the field and sends it; waits for the terminal's echo.
fn send(app: &mut App, pane: PaneId, text: &str) {
    type_into(app, pane, text);
    command(app, pane, Command::Submit);
    wait_for_echo(app, pane, text.trim_start());
    feed(app, pane, &format!("\r\n{PROMPT}"));
}

#[test]
fn the_history_keeps_what_went_out_per_host_and_never_a_password() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.0.join("state").join(history::FILE_NAME);
    let mut app = app();
    app.editor_history = History::open(Some(path.clone()), HistoryMode::File, 1000, true).0;
    let pane = ready(&mut app);
    assert_eq!(
        app.focused()
            .editor
            .as_ref()
            .unwrap()
            .history_key
            .as_deref(),
        Some(HOST)
    );
    send(&mut app, pane, "uptime");
    assert_eq!(kept(&app, HOST), ["uptime"]);
    // A line that starts with a space is sent, never kept.
    send(&mut app, pane, " export TOKEN=x");
    assert_eq!(kept(&app, HOST), ["uptime"]);
    // So is a text of several lines with such a line.
    type_into(&mut app, pane, "echo a\n export TOKEN=y");
    command(&mut app, pane, Command::Submit);
    wait_for_echo(&app, pane, "TOKEN=y");
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    assert_eq!(kept(&app, HOST), ["uptime"]);
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(file.contains("uptime") && !file.contains("TOKEN"), "{file}");
    // Even if the field took the keys at a password prompt (one that came after the last
    // look), what it sends to a pane that waits for a secret is not kept.
    feed(&mut app, pane, "\r\n[sudo] password for chris: ");
    assert_eq!(gate(&app, pane), Gate::Password);
    app.any_pane_mut(pane)
        .unwrap()
        .editor
        .as_mut()
        .unwrap()
        .gate = Gate::Active;
    type_into(&mut app, pane, "hunter2");
    command(&mut app, pane, Command::Submit);
    wait_for_echo(&app, pane, "hunter2");
    assert_eq!(kept(&app, HOST), ["uptime"]);
    assert!(!std::fs::read_to_string(&path).unwrap().contains("hunter2"));
    // At a password prompt the keys go to the program, never into the field.
    feed(&mut app, pane, "\r\n[sudo] password for chris: ");
    assert_eq!(gate(&app, pane), Gate::Password);
    for c in ["s", "3", "c"] {
        letter(&mut app, c);
    }
    wait_for_echo(&app, pane, "chris: s3c");
    assert_eq!(field(&app, pane), "");
    assert_eq!(kept(&app, HOST), ["uptime"]);
    key(&mut app, Key::Named(Named::Enter), Modifiers::empty(), None);
    // A held and cancelled command is not kept; Run keeps it.
    let mut settings = app.settings.clone();
    settings.broadcast.confirm_commands = vec!["rm -rf".to_owned()];
    let _ = app.update(Message::settings_changed(settings));
    feed(&mut app, pane, &format!("\r\n{PROMPT}"));
    app.any_pane_mut(pane).unwrap().live = true;
    type_into(&mut app, pane, "rm -rf /tmp/x");
    command(&mut app, pane, Command::Submit);
    let _ = app.update(Message::Guard(crate::guard::Msg::Cancel));
    assert_eq!(kept(&app, HOST), ["uptime"]);
    command(&mut app, pane, Command::Submit);
    let _ = app.update(Message::Guard(crate::guard::Msg::Run));
    assert_eq!(kept(&app, HOST), ["rm -rf /tmp/x", "uptime"]);
}

#[test]
fn up_and_down_and_the_grey_rest_come_from_this_hosts_history() {
    let mut app = app();
    for (at, command) in [(1, "git status"), (2, "make"), (3, "git log")] {
        app.editor_history.record(HOST, at, command);
    }
    app.editor_history.record("other", 4, "rm -rf ~/elsewhere");
    let pane = ready(&mut app);
    command(&mut app, pane, Command::HistoryPrev);
    assert_eq!(field(&app, pane), "git log");
    command(&mut app, pane, Command::HistoryPrev);
    assert_eq!(field(&app, pane), "make");
    command(&mut app, pane, Command::HistoryPrev);
    assert_eq!(field(&app, pane), "git status");
    command(&mut app, pane, Command::HistoryPrev);
    assert_eq!(
        field(&app, pane),
        "git status",
        "the oldest; nothing of other hosts"
    );
    command(&mut app, pane, Command::HistoryNext);
    assert_eq!(field(&app, pane), "make");
    command(&mut app, pane, Command::HistoryNext);
    command(&mut app, pane, Command::HistoryNext);
    assert_eq!(field(&app, pane), "", "past the newest: the draft again");
    // With a draft: only the commands that start with it.
    type_into(&mut app, pane, "git");
    command(&mut app, pane, Command::HistoryPrev);
    assert_eq!(field(&app, pane), "git log");
    command(&mut app, pane, Command::HistoryPrev);
    assert_eq!(field(&app, pane), "git status");
    command(&mut app, pane, Command::HistoryNext);
    command(&mut app, pane, Command::HistoryNext);
    assert_eq!(field(&app, pane), "git");
    // The grey rest: the newest that fits; Tab or → (Accept) takes it, nothing is sent.
    type_into(&mut app, pane, " s");
    let ed = app.focused().editor.as_ref().unwrap();
    assert_eq!(ed.ghost.as_deref(), Some("tatus"));
    assert!(ed.ctx().ghost);
    command(&mut app, pane, Command::Accept);
    assert_eq!(field(&app, pane), "git status");
    no_echo(&app, pane, "git status");
    // Off in the settings: no grey rest.
    let mut settings = app.settings.clone();
    settings.editor.suggestions = false;
    let _ = app.update(Message::settings_changed(settings));
    command(&mut app, pane, Command::Clear);
    type_into(&mut app, pane, "ma");
    assert_eq!(app.focused().editor.as_ref().unwrap().ghost, None);
}

#[test]
fn the_list_offers_history_and_snippets_and_only_fills_the_field() {
    let mut settings = config::Settings::default();
    settings.editor.enabled = true;
    settings.snippets.list = vec![
        crate::snippets::Snippet {
            name: "deploy".to_owned(),
            text: "ansible-playbook site.yml".to_owned(),
            ..crate::snippets::Snippet::default()
        },
        crate::snippets::Snippet {
            name: "restart".to_owned(),
            text: "systemctl restart {{unit}}".to_owned(),
            ..crate::snippets::Snippet::default()
        },
    ];
    let mut app = app_with(settings, program());
    app.editor_history.record(HOST, 1, "uptime");
    app.editor_history.record(HOST, 2, "df -h");
    let pane = ready(&mut app);
    command(&mut app, pane, Command::OpenList);
    let list = app
        .focused()
        .editor
        .as_ref()
        .unwrap()
        .list
        .as_ref()
        .unwrap();
    let texts: Vec<&str> = list.items.iter().map(|item| item.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "df -h",
            "uptime",
            "ansible-playbook site.yml",
            "systemctl restart {{unit}}"
        ]
    );
    assert!(list_overlay(app.focused(), app.metrics).is_some());
    command(&mut app, pane, Command::ListMove(1));
    command(&mut app, pane, Command::ListMove(-2));
    assert_eq!(
        app.focused()
            .editor
            .as_ref()
            .unwrap()
            .list
            .as_ref()
            .unwrap()
            .selected,
        3,
        "round"
    );
    command(&mut app, pane, Command::ListMove(-2));
    command(&mut app, pane, Command::ListPick);
    assert_eq!(field(&app, pane), "uptime");
    assert!(app.focused().editor.as_ref().unwrap().list.is_none());
    no_echo(&app, pane, "uptime");
    // Typing filters the list; a snippet goes in the way snippets do.
    command(&mut app, pane, Command::Clear);
    command(&mut app, pane, Command::OpenList);
    type_into(&mut app, pane, "depl");
    let list = app
        .focused()
        .editor
        .as_ref()
        .unwrap()
        .list
        .as_ref()
        .unwrap();
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].label, "deploy");
    let _ = app.update(Message::Editor(pane, Msg::ListClick(0)));
    assert_eq!(field(&app, pane), "ansible-playbook site.yml");
    // A snippet with placeholders: the card asks first.
    command(&mut app, pane, Command::Clear);
    command(&mut app, pane, Command::OpenList);
    type_into(&mut app, pane, "restart");
    command(&mut app, pane, Command::ListPick);
    assert!(app.w.snippet_card.is_some());
    // Esc closes the list and keeps the text.
    let _ = app.update(Message::SnippetCard(crate::snippet_card::Msg::Cancel));
    command(&mut app, pane, Command::Clear);
    command(&mut app, pane, Command::OpenList);
    type_into(&mut app, pane, "zzz");
    assert!(app
        .focused()
        .editor
        .as_ref()
        .unwrap()
        .list
        .as_ref()
        .unwrap()
        .items
        .is_empty());
    command(&mut app, pane, Command::ListClose);
    assert!(app.focused().editor.as_ref().unwrap().list.is_none());
    assert_eq!(field(&app, pane), "zzz");
}

#[test]
fn the_settings_and_the_policy_decide_where_the_history_is_kept() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.0.join("state").join(history::FILE_NAME);
    let mut app = app();
    app.editor_history = History::open(Some(path.clone()), HistoryMode::File, 1000, true).0;
    let pane = ready(&mut app);
    send(&mut app, pane, "uptime");
    assert!(path.exists());
    // "This session only": the file goes, the memory stays.
    let mut settings = app.settings.clone();
    settings.editor.history = HistoryMode::Memory;
    let _ = app.update(Message::settings_changed(settings.clone()));
    assert!(!path.exists());
    assert_eq!(kept(&app, HOST), ["uptime"]);
    // Off: nothing is kept.
    settings.editor.history = HistoryMode::Off;
    let _ = app.update(Message::settings_changed(settings.clone()));
    assert!(kept(&app, HOST).is_empty());
    send(&mut app, pane, "df -h");
    assert!(kept(&app, HOST).is_empty());
    // A policy keeps the file from being read, and never deletes it.
    let hosts = vec![(
        HOST.to_owned(),
        std::collections::VecDeque::from([history::Entry {
            at: 1,
            command: "ls".to_owned(),
        }]),
    )];
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, history::serialize(&hosts)).unwrap();
    crate::policy::set_policy_for_test(crate::policy::Policy {
        editor_history: HistoryMode::Memory,
        ..crate::policy::Policy::unrestricted()
    });
    let wanted = config::EditorSettings::default();
    let (held, notices) = open_history_at(Some(path.clone()), &wanted, true);
    assert!(notices.is_empty() && held.hosts().is_empty());
    assert!(path.exists());
    settings.editor.history = HistoryMode::File;
    let _ = app.update(Message::settings_changed(settings));
    assert!(path.exists() && kept(&app, HOST).is_empty());
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    let (read, _) = open_history_at(Some(path.clone()), &wanted, true);
    assert_eq!(read.hosts(), [(HOST.to_owned(), 1)]);
}

#[test]
fn a_hosts_history_is_deleted_from_the_settings_or_the_palette() {
    let mut app = app();
    app.editor_history.record(HOST, 1, "uptime");
    app.editor_history.record(history::LOCAL, 2, "cargo test");
    let pane = ready(&mut app);
    app.open_settings();
    let shown = |app: &App| app.settings_dialog.as_ref().unwrap().editor.hosts.clone();
    assert_eq!(
        shown(&app),
        [(history::LOCAL.to_owned(), 1), (HOST.to_owned(), 1)]
    );
    let _ = app.settings_message(crate::settings_ui::Message::Editor(
        settings_editor::Msg::AskDelete(settings_editor::Confirm::Host(history::LOCAL.to_owned())),
    ));
    let _ = app.settings_message(crate::settings_ui::Message::Editor(
        settings_editor::Msg::Confirmed,
    ));
    assert_eq!(shown(&app), [(HOST.to_owned(), 1)]);
    // The palette names the focused pane's host and deletes its history.
    assert_eq!(app.palette_editor_history().as_deref(), Some(HOST));
    let _ = app.run_palette_command(crate::palette_entries::Command::ClearEditorHistory);
    assert!(kept(&app, HOST).is_empty());
    assert_eq!(app.palette_editor_history(), None);
    assert!(shown(&app).is_empty());
    let _ = pane;
}

#[test]
fn the_marks_follow_the_cursor_over_lines() {
    let at = |line, column| text_editor::Position { line, column };
    let text = "echo (a)\nls \"b";
    assert_eq!(
        marks(text, at(0, 5)),
        (
            Some((5, 7)),
            Some(lex::Unclosed {
                at: 12,
                quote: true
            })
        )
    );
    assert_eq!(
        marks(text, at(0, 8)).0,
        Some((5, 7)),
        "just left of the cursor"
    );
    assert_eq!(marks(text, at(1, 0)).0, None);
    assert_eq!(marks(text, at(7, 99)).0, None);
    assert_eq!(place(text, 5), (0, 5));
    assert_eq!(place(text, 12), (1, 3));
    assert_eq!(place(text, 99), (1, 5));
    // Without a live rule there is no hint.
    let mut app = app();
    let pane = ready(&mut app);
    type_into(&mut app, pane, "rm -rf /");
    assert_eq!(app.focused().editor.as_ref().unwrap().live, None);
}

#[test]
fn under_a_palette_dialog_or_card_the_field_takes_neither_focus_nor_keys() {
    let mut app = app();
    let pane = app.focused().id;
    // The palette opens while a command runs; the prompt comes back under it.
    let _ = app.toggle_palette();
    assert!(app.w.palette.is_some());
    feed(&mut app, pane, PROMPT);
    assert_eq!(gate(&app, pane), Gate::Active);
    assert!(!app.editor_free(&app.w));
    assert_eq!(
        app.editor_refocus(pane).units(),
        0,
        "the palette keeps the focus"
    );
    assert_eq!(app.editor_refresh(pane, true).units(), 0);
    app.editor_of(pane).unwrap().set_text("echo stolen");
    command(&mut app, pane, Command::Submit);
    type_into(&mut app, pane, "x");
    assert_eq!(field(&app, pane), "echo stolen");
    no_echo(&app, pane, "echo stolen");
    // Closed: the field has the keys again.
    let _ = app.toggle_palette();
    assert!(app.w.palette.is_none() && app.editor_free(&app.w));
    assert!(app.editor_refocus(pane).units() > 0);
    // The settings dialog in this window does the same.
    app.open_settings();
    assert!(!app.editor_free(&app.w));
    assert_eq!(app.editor_refocus(pane).units(), 0);
}

#[test]
fn a_background_windows_editor_moves_no_focus() {
    // Output as the program prints it; the test handles the wake-up itself, so it sees
    // the task the editor's refresh returns.
    fn quietly(app: &App, pane: PaneId, text: &str) {
        settle(app, pane);
        crate::blocks::tests::feed_session(&app.any_pane(pane).expect("pane").session, text);
    }
    let mut app = app();
    app.w.window = Some(iced::window::Id::unique());
    let first = app.w.key;
    let pane = app.focused().id;
    let second = app.open_window_for_test();
    assert_eq!(app.current, second);
    // The command in the first window ends while the user types in the second one: the
    // gate follows, but no focus operation reaches the second window's fields.
    app.make_acting(first);
    let wakeup = |app: &mut App| {
        let (index, handle) = app.locate(pane).expect("in the first window");
        app.pane_wakeup(index, handle).units()
    };
    quietly(&app, pane, PROMPT);
    assert_eq!(wakeup(&mut app), 0);
    assert_eq!(gate(&app, pane), Gate::Active);
    assert_eq!(app.editor_refresh(pane, true).units(), 0);
    // A full-screen program starts there: no unfocus operation either.
    quietly(&app, pane, "\x1b[?1049h");
    assert_eq!(wakeup(&mut app), 0);
    assert_eq!(gate(&app, pane), Gate::FullScreen);
    // The same in the current window moves the focus.
    app.make_current(first);
    quietly(&app, pane, &format!("\x1b[?1049l\r\n{PROMPT}"));
    assert!(wakeup(&mut app) > 0);
    assert_eq!(gate(&app, pane), Gate::Active);
    quietly(&app, pane, "\x1b[?1049h");
    assert!(wakeup(&mut app) > 0);
}

#[test]
fn a_snippet_picked_from_the_list_only_fills_the_field_even_with_send_enter() {
    let mut settings = config::Settings::default();
    settings.editor.enabled = true;
    settings.snippets.list = vec![
        crate::snippets::Snippet {
            name: "deploy".to_owned(),
            text: "echo deployed".to_owned(),
            enter: true,
            ..crate::snippets::Snippet::default()
        },
        crate::snippets::Snippet {
            name: "restart".to_owned(),
            text: "echo restart {{unit}}".to_owned(),
            enter: true,
            ..crate::snippets::Snippet::default()
        },
    ];
    let mut app = app_with(settings, program());
    let pane = ready(&mut app);
    command(&mut app, pane, Command::OpenList);
    type_into(&mut app, pane, "deploy");
    command(&mut app, pane, Command::ListPick);
    assert_eq!(field(&app, pane), "echo deployed");
    no_echo(&app, pane, "echo deployed");
    // With placeholders: the card asks, and keeps the focus; its result goes into the field.
    command(&mut app, pane, Command::Clear);
    command(&mut app, pane, Command::OpenList);
    type_into(&mut app, pane, "restart");
    command(&mut app, pane, Command::ListPick);
    assert!(app.w.snippet_card.is_some());
    assert!(!app.editor_free(&app.w));
    command(&mut app, pane, Command::Submit);
    let _ = app.update(Message::SnippetCard(crate::snippet_card::Msg::Input(
        0,
        "nginx".to_owned(),
    )));
    let _ = app.update(Message::SnippetCard(crate::snippet_card::Msg::Insert));
    assert!(app.w.snippet_card.is_none());
    assert_eq!(field(&app, pane), "echo restart nginx");
    no_echo(&app, pane, "echo restart");
    // The user's own Enter sends it.
    command(&mut app, pane, Command::Submit);
    wait_for_echo(&app, pane, "echo restart nginx");
}

#[test]
fn a_send_enter_snippet_through_the_editor_asks_before_it_reaches_several_panes() {
    let mut app = app();
    let first = app.focused().id;
    app.split_focused(Axis::Vertical);
    let ids: Vec<PaneId> = app.tab().ordered_panes().map(|pane| pane.id).collect();
    let index = app.w.active;
    app.set_broadcast(index, true);
    let (_, handle) = app.locate(first).unwrap();
    app.set_focus(handle);
    for id in &ids {
        feed(&mut app, *id, PROMPT);
    }
    assert_eq!(gate(&app, first), Gate::Active);
    let _ = app.snippet_send("echo one".to_owned(), true, None);
    let pending = app.w.pending_paste.clone().expect("the question is open");
    assert!(pending.editor && pending.source == first);
    assert_eq!(broadcast::question(&pending), "Send 1 line to 2 panes?");
    assert_eq!(field(&app, first), "echo one");
    for id in &ids {
        no_echo(&app, *id, "echo one");
    }
    let _ = app.update(Message::Broadcast(broadcast::Msg::ConfirmPaste));
    for id in &ids {
        wait_for_echo(&app, *id, "echo one");
    }
    assert_eq!(field(&app, first), "");
}

#[test]
fn a_shortcut_that_does_nothing_here_never_reaches_the_shell() {
    let mut app = app();
    let pane = ready(&mut app);
    // No failed command: the jump to one does not apply, and its key is not typed into the
    // shell.
    assert!(!app.focused().session.has_failed_blocks());
    let key_up = Key::Named(Named::ArrowUp);
    let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
    assert!(!app.shortcut_applies(crate::keymap::Action::PrevFailedPrompt));
    assert_eq!(app.key_action(&key_up, shift_alt, None), None);
    key(&mut app, key_up, shift_alt, None);
    no_echo(&app, pane, "[1;4A");
    assert_eq!(gate(&app, pane), Gate::Active);
}

#[test]
fn editors_switched_on_at_an_idle_prompt_take_the_keys_at_once() {
    let mut app = app_with(config::Settings::default(), program());
    let first = app.focused().id;
    app.split_focused(Axis::Vertical);
    let second = app.focused().id;
    for id in [first, second] {
        feed(&mut app, id, PROMPT);
    }
    let mut settings = app.settings.clone();
    settings.editor.enabled = true;
    let _ = app.update(Message::settings_changed(settings));
    // No output and no key since: both look at their prompt when the setting switches them.
    assert_eq!(gate(&app, first), Gate::Active);
    assert_eq!(gate(&app, second), Gate::Active);
}

#[test]
fn the_wheel_over_another_panes_field_leaves_the_focus() {
    let mut app = app();
    let first = app.focused().id;
    app.split_focused(Axis::Vertical);
    let second = app.focused().id;
    for id in [first, second] {
        feed(&mut app, id, PROMPT);
    }
    let focus = app.tab().focus;
    let _ = app.update(Message::Editor(
        first,
        Msg::Action(text_editor::Action::Scroll { lines: 1 }),
    ));
    assert_eq!(app.tab().focus, focus);
    assert_eq!(app.focused().id, second);
    // A click into it moves the focus.
    let _ = app.update(Message::Editor(
        first,
        Msg::Action(text_editor::Action::Click(iced::Point::ORIGIN)),
    ));
    assert_eq!(app.focused().id, first);
}

#[test]
fn changed_snippets_reach_the_suggestions_at_once() {
    let mut settings = config::Settings::default();
    settings.editor.enabled = true;
    settings.editor.suggestions = true;
    settings.snippets.list = vec![crate::snippets::Snippet {
        name: "zap".to_owned(),
        text: "zap-all-caches".to_owned(),
        ..crate::snippets::Snippet::default()
    }];
    let mut app = app_with(settings, program());
    let pane = ready(&mut app);
    type_into(&mut app, pane, "zap-");
    let ghost = |app: &App| app.focused().editor.as_ref().unwrap().ghost.clone();
    assert_eq!(ghost(&app).as_deref(), Some("all-caches"));
    // Deleted in the settings: no longer offered, without a new prompt.
    let mut settings = app.settings.clone();
    settings.snippets.list.clear();
    let _ = app.update(Message::settings_changed(settings));
    assert!(app.focused().editor.as_ref().unwrap().snippets.is_empty());
    assert_eq!(ghost(&app), None);
}

#[test]
fn the_list_hint_shows_only_when_there_is_an_entry_to_take() {
    assert_eq!(list_footer(true), None);
    assert_eq!(
        list_footer(false),
        Some(tr("Enter or Tab takes it, Esc closes."))
    );
}

#[test]
fn the_waiting_text_wraps_only_when_two_lines_fit_beside_the_field() {
    let two_lines = 2.0 * dim::font_caption() * NOTE_LINE_HEIGHT;
    assert_eq!(note_wrapping(two_lines - 1.0), Wrapping::None);
    assert_eq!(note_wrapping(two_lines), Wrapping::WordOrGlyph);
    // The default cells: a bar of one line has room for two lines of the text.
    let metrics = crate::view::measure_cell(config::DEFAULT_FONT_SIZE);
    assert_eq!(
        note_wrapping(field_height(1, metrics)),
        Wrapping::WordOrGlyph,
        "{metrics:?}"
    );
}

#[test]
fn copy_and_cut_in_presentation_mode_put_the_masked_text_into_the_clipboard() {
    let mut app = app();
    let pane = ready(&mut app);
    type_into(&mut app, pane, "ssh admin@10.20.30.40");
    app.settings.presentation.mask = crate::evidence::redact::Category::ALL.to_vec();
    let _ = app.present_toggle();
    let select_all = |app: &mut App| {
        let _ = app.update(Message::Editor(
            pane,
            Msg::Action(text_editor::Action::SelectAll),
        ));
    };
    for cut in [false, true] {
        select_all(&mut app);
        app.present.copies.borrow_mut().clear();
        let _ = app.update(Message::Editor(pane, Msg::CopyKey { cut }));
        let copies = app.present.copies.borrow().clone();
        assert_eq!(copies.len(), 1, "cut: {cut}");
        assert!(!copies[0].contains("10.20.30.40"), "{copies:?}");
        assert!(copies[0].contains(crate::present::MASK), "{copies:?}");
    }
    // Cut still takes the real text out of the field.
    assert_eq!(field(&app, pane), "");
}
