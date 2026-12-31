// SPDX-License-Identifier: GPL-3.0-or-later
//! The terminal as a user feels it, with the rebuilt shell around it: what keys, pastes and
//! program output do with every module on and with every module off.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::modules::BUILTINS;
use crate::test_env::{app, key_press};
use crate::{App, Message};

fn sent(app: &App) -> Vec<u8> {
    app.focused().session.take_sent()
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        let s = c.to_string();
        let _ = app.update(key_press(
            Key::Character(s.as_str().into()),
            Modifiers::empty(),
            Some(&s),
        ));
    }
}

fn all_off(app: &mut App) {
    for module in BUILTINS {
        let _ = app.switch_module(module.id, false);
    }
}

#[test]
fn keys_and_pastes_reach_the_shell_with_every_module_on_and_off() {
    for off in [false, true] {
        let mut app = app();
        if off {
            all_off(&mut app);
        }
        let _ = sent(&app);
        type_text(&mut app, "ls");
        assert_eq!(sent(&app), b"ls", "off={off}");
        let _ = app.update(key_press(
            Key::Character("c".into()),
            Modifiers::CTRL,
            Some("\u{3}"),
        ));
        assert_eq!(sent(&app), b"\x03", "off={off}");
        let _ = app.update(key_press(
            Key::Named(Named::Enter),
            Modifiers::empty(),
            None,
        ));
        assert_eq!(sent(&app), b"\r", "off={off}");
        let _ = app.update(Message::Paste(Some("echo one".into())));
        assert_eq!(sent(&app), b"echo one", "off={off}");
        let _ = app.update(Message::Paste(Some("echo a\necho b\n".into())));
        assert_eq!(sent(&app), b"echo a\recho b\r", "off={off}");
        let _ = app.update(key_press(
            Key::Named(Named::ArrowLeft),
            Modifiers::CTRL,
            None,
        ));
        assert_eq!(sent(&app), b"\x1bb", "off={off}");
    }
}

/// The word keys type into the shell prompt; with a dock panel holding the keyboard they would
/// delete or move over words of a command line the user is not looking at.
#[test]
fn word_keys_stay_in_a_dock_panel_that_has_the_keyboard() {
    use crate::sidebar::Panel;
    for panel in [Panel::Files, Panel::Hosts, Panel::Runbooks] {
        let mut app = app();
        let _ = app.toggle_sidebar(panel);
        assert!(app.w.sidebar.focused, "{panel:?}");
        let _ = sent(&app);
        for (key, text) in [
            (Named::Backspace, Some("\u{8}")),
            (Named::Delete, None),
            (Named::ArrowLeft, None),
            (Named::ArrowRight, None),
        ] {
            let _ = app.update(key_press(Key::Named(key), Modifiers::CTRL, text));
            assert_eq!(sent(&app), b"", "{panel:?} {key:?}");
        }
        // Escape gives the keyboard back: the keys type again.
        let _ = app.update(key_press(
            Key::Named(Named::Escape),
            Modifiers::empty(),
            None,
        ));
        let _ = sent(&app);
        let _ = app.update(key_press(
            Key::Named(Named::ArrowLeft),
            Modifiers::CTRL,
            None,
        ));
        assert_eq!(sent(&app), b"\x1bb", "{panel:?}");
    }
}

/// How many random sequences a test runs (`PATINA_TEST_SEQUENCES` for a longer hunt).
fn seeds() -> u64 {
    std::env::var("PATINA_TEST_SEQUENCES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(60)
}

/// A small deterministic generator for the sequence test.
struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Every pane of every tab of the window: the page and its contents agree, the focus is a pane.
fn check_tabs(app: &App, step: &str) {
    for tab in &app.w.tabs {
        let page = tab.panes.page();
        assert!(page.validate().is_ok(), "{step}: {:?}", page.validate());
        let leaves = page.panes();
        assert_eq!(leaves.len(), tab.panes.len(), "{step}");
        assert!(tab.panes.contains(tab.panes.focus()), "{step}: focus");
        for (id, pane) in tab.panes.iter() {
            assert_eq!(id, pane.id, "{step}");
            let size = pane.session.window_size();
            assert!(
                size.num_cols >= 1 && size.num_lines >= 1,
                "{step}: {size:?}"
            );
        }
    }
    assert!(app.w.active < app.w.tabs.len(), "{step}: active tab");
    for id in app.previews.keys() {
        assert!(
            app.any_pane(*id).is_some(),
            "{step}: a preview of a closed pane"
        );
    }
}

#[test]
fn random_layout_sequences_keep_the_tabs_consistent() {
    let dir = crate::test_dir::TempDir::new();
    let file = dir.0.join("note.md");
    std::fs::write(&file, "# Title\n\ntext\n").unwrap();
    let file = file.display().to_string();
    const IDS: &[&str] = &[
        "tab.new",
        "pane.split.right",
        "pane.split.down",
        "pane.split.right",
        "pane.close",
        "pane.focus.left",
        "pane.focus.right",
        "pane.focus.up",
        "pane.focus.down",
        "pane.move.left",
        "pane.move.right",
        "pane.move.up",
        "pane.move.down",
        "pane.maximize",
        "tab.next",
        "tab.prev",
        "tab.close",
        "tab.move.left",
        "tab.move.right",
        "reopen.closed",
        "broadcast.menu",
        "broadcast.start.tab",
        "broadcast.stop",
        "broadcast.input.toggle",
        "view.zoom.in",
        "view.zoom.out",
        "view.zoom.reset",
        "window.new",
    ];
    for seed in 1..=seeds() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ (seed * 7919));
        let mut app = app();
        let mut log = Vec::new();
        let mut most = 0;
        for step in 0..70 {
            let what = match rng.next(10) {
                0..=6 => {
                    let id = IDS[rng.next(IDS.len())];
                    let _ = app.run_user_command(id);
                    id.to_owned()
                }
                7 => {
                    let _ = app.update(Message::Paste(Some("echo x\n".into())));
                    "paste".to_owned()
                }
                8 if rng.next(2) == 0 => {
                    let _ = app.open_preview(&file, None);
                    "preview".to_owned()
                }
                8 => {
                    let size =
                        iced::Size::new(40.0 + rng.next(900) as f32, 20.0 + rng.next(500) as f32);
                    let id = app.focused().id;
                    let _ = app.update(Message::View(id, crate::view::ViewEvent::Resized(size)));
                    format!("resize {size:?}")
                }
                _ => {
                    let _ = app.focused().session.take_sent();
                    let focused = app.focused();
                    let plain = app.top_modal(false).is_none()
                        && focused.status.is_running()
                        && focused.ring.is_none()
                        && focused.search.is_none()
                        && focused.rename.is_none()
                        && app.w.tab_rename.is_none()
                        && app.w.broadcast_menu.is_none()
                        && app.pick_click.is_none()
                        && !app.focused().is_content_only()
                        && !app.w.input_line_focused;
                    type_text(&mut app, "a");
                    if plain {
                        assert_eq!(
                            app.focused().session.take_sent(),
                            b"a",
                            "seed {seed} step {step}: {log:?}"
                        );
                    }
                    "type".to_owned()
                }
            };
            // A question (close a running program, a protected tab) is answered with Escape.
            for _ in 0..3 {
                if app.top_modal(false).is_some() {
                    let _ = app.update(key_press(
                        Key::Named(Named::Escape),
                        Modifiers::empty(),
                        None,
                    ));
                }
            }
            log.push(what);
            // `update` does this after every message; the commands here run without one.
            let _ = app.previews_due();
            check_tabs(&app, &format!("seed {seed} step {step}: {log:?}"));
            most = most.max(app.w.tabs.iter().map(|t| t.panes.len()).sum());
            // The focused pane takes a typed character.
            if app.top_modal(false).is_none() && app.focused().status.is_running() {
                let _ = app.focused().session.take_sent();
            }
        }
        if seed % 100 == 0 {
            eprintln!("seed {seed}: most panes {most}, tabs {}", app.w.tabs.len());
        }
    }
}

/// A dialog, the customise mode, the bars or a dock panel has the keyboard: nothing typed
/// reaches a shell then.
fn ui_holds_keys(app: &App) -> bool {
    app.top_modal(false).is_some()
        || app.w.customize.is_some()
        || app.w.bar_focus.is_some()
        || (app.w.sidebar.open.is_some() && app.w.sidebar.focused)
}

#[test]
fn keys_never_reach_a_shell_while_a_dialog_or_dock_has_the_keyboard() {
    const IDS: &[&str] = &[
        "runbooks.toggle",
        "cockpit.toggle",
        "files.toggle",
        "ai.toggle",
        "panel.plugin.toggle",
        "clipboard.history",
        "presentation.toggle",
        "search.pane",
        "search.all",
        "palette.open",
        "settings.open",
        "snippets.open",
        "hosts.open",
        "ui.customize",
        "jobs.overview",
        "case.evidence.toggle",
        "workspace.switch",
        "shortcuts.show",
        "bars.focus",
        "editor.toggle",
        "pane.rename",
        "tab.rename",
        "tab.new",
        "pane.split.right",
        "pane.close",
        "tab.close",
        "tab.duplicate",
        "tab.pin.toggle",
        "search.semantic.open",
        "case.open",
        "soc.timeline",
        "soc.triage",
        "soc.decode",
        "soc.iocs.find",
        "ai.docs",
        "ai.agent",
        "relay.panel",
        "tunnels.list",
    ];
    let keys: Vec<(Key, Modifiers, Option<&str>)> = vec![
        (Key::Character("a".into()), Modifiers::empty(), Some("a")),
        (Key::Character("Z".into()), Modifiers::SHIFT, Some("Z")),
        (Key::Character("c".into()), Modifiers::CTRL, Some("\u{3}")),
        (Key::Character("d".into()), Modifiers::CTRL, Some("\u{4}")),
        (Key::Character("b".into()), Modifiers::ALT, Some("b")),
        (Key::Named(Named::Enter), Modifiers::empty(), None),
        (Key::Named(Named::Tab), Modifiers::empty(), None),
        (Key::Named(Named::Space), Modifiers::empty(), Some(" ")),
        (Key::Named(Named::Backspace), Modifiers::empty(), None),
        (Key::Named(Named::Delete), Modifiers::empty(), None),
        (Key::Named(Named::ArrowUp), Modifiers::empty(), None),
        (Key::Named(Named::ArrowDown), Modifiers::empty(), None),
        (Key::Named(Named::ArrowLeft), Modifiers::empty(), None),
        (Key::Named(Named::ArrowRight), Modifiers::CTRL, None),
        (Key::Named(Named::ArrowLeft), Modifiers::CTRL, None),
        (Key::Named(Named::Backspace), Modifiers::CTRL, None),
        (Key::Named(Named::Delete), Modifiers::CTRL, None),
        (Key::Named(Named::Home), Modifiers::empty(), None),
        (Key::Named(Named::End), Modifiers::empty(), None),
        (Key::Named(Named::PageUp), Modifiers::empty(), None),
        (Key::Named(Named::F5), Modifiers::empty(), None),
        (Key::Named(Named::Escape), Modifiers::empty(), None),
    ];
    for seed in 1..=seeds() {
        let mut rng = Rng(0xD1B5_4A32_D192_ED03 ^ (seed * 104_729));
        let mut app = app();
        let mut log = Vec::new();
        for step in 0..60 {
            if rng.next(3) == 0 {
                let id = IDS[rng.next(IDS.len())];
                let _ = app.run_user_command(id);
                log.push(id.to_owned());
            } else {
                let (key, modifiers, text) = &keys[rng.next(keys.len())];
                // With several windows the key may belong to another one than `app.w`.
                let held = ui_holds_keys(&app) && app.windows().count() == 1;
                for tab in &app.w.tabs {
                    for (_, pane) in tab.panes.iter() {
                        let _ = pane.session.take_sent();
                    }
                }
                let _ = app.update(key_press(key.clone(), *modifiers, *text));
                log.push(format!("{key:?}+{modifiers:?} held={held}"));
                if held {
                    for tab in &app.w.tabs {
                        for (_, pane) in tab.panes.iter() {
                            assert_eq!(
                                pane.session.take_sent(),
                                b"",
                                "seed {seed} step {step}: {log:?}"
                            );
                        }
                    }
                }
            }
            // `update` does this after every message; the commands here run without one.
            let _ = app.previews_due();
            check_tabs(&app, &format!("seed {seed} step {step}: {log:?}"));
        }
    }
}

/// With "Focus follows the mouse" the pointer takes the keyboard out of a dock panel, also into
/// the pane that was already focused.
#[test]
fn the_pointer_takes_the_keyboard_out_of_a_dock_panel() {
    use crate::sidebar::Panel;
    use crate::view::ViewEvent;
    let mut app = app();
    app.settings.extras.focus_follows_mouse = true;
    app.split_focused(crate::pages::Axis::Vertical);
    let id = app.focused().id;
    let _ = app.toggle_sidebar(Panel::Files);
    assert!(app.w.sidebar.focused);
    let _ = app.update(Message::View(id, ViewEvent::PointerEntered));
    app.follow_focus_tick(std::time::Instant::now() + std::time::Duration::from_secs(5));
    assert!(!app.w.sidebar.focused);
    assert!(app.w.sidebar.open.is_some(), "the panel stays open");
    let _ = sent(&app);
    type_text(&mut app, "x");
    assert_eq!(sent(&app), b"x");
}

/// Moving the focus to a neighbour pane with its shortcut takes the keyboard out of a dock panel.
#[test]
fn moving_the_pane_focus_takes_the_keyboard_out_of_a_dock_panel() {
    use crate::sidebar::Panel;
    let mut app = app();
    app.split_focused(crate::pages::Axis::Vertical);
    let _ = app.toggle_sidebar(Panel::Files);
    assert!(app.w.sidebar.focused);
    let _ = app.update(key_press(
        Key::Named(Named::ArrowLeft),
        Modifiers::ALT,
        None,
    ));
    assert!(!app.w.sidebar.focused);
    let _ = sent(&app);
    type_text(&mut app, "x");
    assert_eq!(sent(&app), b"x");
}
