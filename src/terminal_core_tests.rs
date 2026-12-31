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
        || app.focused().search.is_some()
        || app.focused().rename.is_some()
        || app.w.tab_rename.is_some()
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

/// One frame of `app` in a `size` window, as a window shows it: laid out, one redraw event,
/// drawn. What the widgets asked for (the sizes of their canvases) is returned.
fn frame(app: &App, size: iced::Size) -> Vec<Message> {
    frame_with(app, size, &[])
}

/// [`frame`], then the `events` (a pointer position and an event each) through the same
/// widgets, so that a canvas keeps its state (a drag, a click count) between them.
fn frame_with(app: &App, size: iced::Size, events: &[(iced::Point, iced::Event)]) -> Vec<Message> {
    use iced::advanced::layout::Limits;
    use iced::advanced::renderer::{Headless, Style};
    use iced::advanced::widget::Tree;
    use iced::advanced::{clipboard, Layout, Renderer as _, Shell};
    let mut renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        crate::fonts::UI_FONT,
        iced::Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut element = app.view();
    let mut tree = Tree::new(&element);
    let limits = Limits::new(iced::Size::ZERO, size);
    let mut node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    let bounds = iced::Rectangle::with_size(size);
    let redraw = iced::Event::Window(iced::window::Event::RedrawRequested(
        iced::time::Instant::now(),
    ));
    let mut messages = Vec::new();
    let mut shell = Shell::new(&mut messages);
    element.as_widget_mut().update(
        &mut tree,
        &redraw,
        Layout::new(&node),
        iced::mouse::Cursor::Unavailable,
        &renderer,
        &mut clipboard::Null,
        &mut shell,
        &bounds,
    );
    if shell.is_layout_invalid() {
        node = element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits);
    }
    drop(shell);
    if !events.is_empty() {
        messages.clear();
    }
    for (at, event) in events {
        let mut shell = Shell::new(&mut messages);
        element.as_widget_mut().update(
            &mut tree,
            event,
            Layout::new(&node),
            iced::mouse::Cursor::Available(*at),
            &renderer,
            &mut clipboard::Null,
            &mut shell,
            &bounds,
        );
    }
    // Replaying events needs no picture.
    if !events.is_empty() {
        drop(element);
        return messages;
    }
    renderer.reset(bounds);
    let theme = app.theme();
    element.as_widget().draw(
        &tree,
        &mut renderer,
        &theme,
        &Style {
            text_color: theme.palette().text,
        },
        Layout::new(&node),
        iced::mouse::Cursor::Unavailable,
        &bounds,
    );
    drop(element);
    messages
}

#[test]
fn frames_at_odd_window_sizes_lay_out_draw_and_fit_the_grids() {
    use crate::sidebar::Panel;
    for size in [
        (1280.0, 800.0),
        (640.0, 400.0),
        (300.0, 200.0),
        (120.0, 80.0),
        (40.0, 30.0),
        (1.0, 1.0),
        (0.0, 0.0),
        (3000.0, 2000.0),
    ] {
        let size = iced::Size::new(size.0, size.1);
        for state in 0..6 {
            let mut app = app();
            app.split_focused(crate::pages::Axis::Vertical);
            app.split_focused(crate::pages::Axis::Horizontal);
            match state {
                1 => {
                    let _ = app.toggle_sidebar(Panel::Files);
                }
                2 => {
                    let _ = app.run_user_command("pane.maximize");
                }
                3 => {
                    let _ = app.run_user_command("ui.customize");
                }
                4 => {
                    let _ = app.run_user_command("settings.open");
                }
                5 => {
                    let _ = app.toggle_sidebar(Panel::Hosts);
                    let _ = app.run_user_command("search.pane");
                }
                _ => {}
            }
            for _ in 0..3 {
                let messages = frame(&app, size);
                for m in messages {
                    let _ = app.update(m);
                }
            }
            let cell = app.metrics;
            for (_, pane) in app.tab().panes.iter() {
                let g = pane.session.window_size();
                assert!(g.num_cols >= 1 && g.num_lines >= 1);
                // A grid that fits its canvas (once the canvas holds at least one cell).
                if pane.area.width >= cell.width && pane.area.height >= cell.height {
                    assert!(
                        f32::from(g.num_cols) * cell.width <= pane.area.width + 1.0
                            && f32::from(g.num_lines) * cell.height <= pane.area.height + 1.0,
                        "{size:?} state {state}: {g:?} in {:?}",
                        pane.area
                    );
                }
            }
        }
    }
}

fn mouse(event: iced::mouse::Event) -> iced::Event {
    iced::Event::Mouse(event)
}

const SIZE: iced::Size = iced::Size::new(800.0, 600.0);

/// An app with one pane that has been laid out once (its grid fits the window), and the
/// pixel of the middle of cell (`column`, `row`) of that pane: found by asking the canvas
/// where a press counts as column 1, row 1.
fn laid_out() -> (App, impl Fn(usize, usize) -> iced::Point) {
    use iced::mouse::{Button, Event};
    let mut app = app();
    for m in frame(&app, SIZE) {
        let _ = app.update(m);
    }
    crate::blocks::tests::feed_session(&app.focused().session, "\x1b[?1000h\x1b[?1006h");
    let cell = app.metrics;
    let _ = sent(&app);
    // The (column, row), counted from 1, a press at `at` is reported as.
    let reported = |at: iced::Point| -> Option<(usize, usize)> {
        let events = [
            (at, mouse(Event::CursorMoved { position: at })),
            (at, mouse(Event::ButtonPressed(Button::Left))),
        ];
        frame_with(&app, SIZE, &events)
            .iter()
            .find_map(|m| match m {
                Message::View(_, crate::view::ViewEvent::Press(bytes)) => {
                    let text = String::from_utf8_lossy(bytes).into_owned();
                    let mut parts = text
                        .strip_prefix("\x1b[<0;")?
                        .trim_end_matches('M')
                        .split(';');
                    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
                }
                _ => None,
            })
    };
    // Where cell `n` begins along one axis: the first position that reports it (a bisection).
    let edge =
        |along: &dyn Fn(f32) -> iced::Point, pick: &dyn Fn((usize, usize)) -> usize, size: f32| {
            let n = pick(reported(along(300.0)).expect("a pointer inside the pane"));
            let (mut lo, mut hi) = (300.0 - size * n as f32, 300.0);
            while hi - lo > 0.05 {
                let mid = (lo + hi) / 2.0;
                match reported(along(mid)).map(pick) {
                    Some(m) if m == n => hi = mid,
                    _ => lo = mid,
                }
            }
            hi - size * (n - 1) as f32
        };
    let ox = edge(&|x| iced::Point::new(x, 300.0), &|c| c.0, cell.width);
    let oy = edge(&|y| iced::Point::new(300.0, y), &|c| c.1, cell.height);
    crate::blocks::tests::feed_session(&app.focused().session, "\x1b[?1000l\x1b[?1006l");
    (app, move |column, row| {
        iced::Point::new(
            ox + (column as f32 + 0.5) * cell.width,
            oy + (row as f32 + 0.5) * cell.height,
        )
    })
}

/// Presses and releases the left button `times` in a row at `at`.
fn clicks(at: iced::Point, times: usize) -> Vec<(iced::Point, iced::Event)> {
    use iced::mouse::{Button, Event};
    let mut events = vec![(at, mouse(Event::CursorMoved { position: at }))];
    for _ in 0..times {
        events.push((at, mouse(Event::ButtonPressed(Button::Left))));
        events.push((at, mouse(Event::ButtonReleased(Button::Left))));
    }
    events
}

fn selected(app: &App) -> Option<String> {
    app.focused().session.copy_text(false)
}

#[test]
fn clicks_in_a_pane_select_a_character_range_a_word_and_a_line() {
    let (mut app, at) = laid_out();
    crate::blocks::tests::feed_session(
        &app.focused().session,
        "\x1bc\x1b[?1000l\x1b[?1006lhello world foo\r\nsecond line here\r\n",
    );
    // A double click on "world" selects the word, a triple click the line.
    for (times, want) in [(2, "world"), (3, "hello world foo")] {
        for m in frame_with(&app, SIZE, &clicks(at(8, 0), times)) {
            let _ = app.update(m);
        }
        assert_eq!(
            selected(&app).as_deref().map(str::trim_end),
            Some(want),
            "{times} clicks"
        );
    }
    // A drag from "second" to "line" selects between the two cells.
    use iced::mouse::{Button, Event};
    // The left half of the first cell, the left half of the cell after the last one.
    let (from, to) = (
        iced::Point::new(at(0, 1).x - 3.0, at(0, 1).y),
        iced::Point::new(at(10, 1).x - 3.0, at(10, 1).y),
    );
    let events = [
        (from, mouse(Event::CursorMoved { position: from })),
        (from, mouse(Event::ButtonPressed(Button::Left))),
        (to, mouse(Event::CursorMoved { position: to })),
        (to, mouse(Event::ButtonReleased(Button::Left))),
    ];
    for m in frame_with(&app, SIZE, &events) {
        let _ = app.update(m);
    }
    assert_eq!(selected(&app).as_deref(), Some("second lin"));
}

#[test]
fn a_program_that_asks_for_the_mouse_gets_the_reports_and_shift_keeps_the_selection() {
    use iced::mouse::{Button, Event, ScrollDelta};
    let (mut app, at) = laid_out();
    crate::blocks::tests::feed_session(
        &app.focused().session,
        "\x1bc\x1b[?1000h\x1b[?1006hhello world\r\n",
    );
    let _ = sent(&app);
    let p = at(2, 3);
    let events = [
        (p, mouse(Event::CursorMoved { position: p })),
        (p, mouse(Event::ButtonPressed(Button::Left))),
        (p, mouse(Event::ButtonReleased(Button::Left))),
        (p, mouse(Event::ButtonPressed(Button::Right))),
        (p, mouse(Event::ButtonReleased(Button::Right))),
    ];
    for m in frame_with(&app, SIZE, &events) {
        let _ = app.update(m);
    }
    assert_eq!(
        String::from_utf8_lossy(&sent(&app)),
        "\x1b[<0;3;4M\x1b[<0;3;4m\x1b[<2;3;4M\x1b[<2;3;4m"
    );
    assert_eq!(
        selected(&app),
        None,
        "a program that owns the mouse selects nothing"
    );
    // The wheel is a report too (3 lines per notch).
    let events = [(
        p,
        mouse(Event::WheelScrolled {
            delta: ScrollDelta::Lines { x: 0.0, y: -1.0 },
        }),
    )];
    for m in frame_with(&app, SIZE, &events) {
        let _ = app.update(m);
    }
    assert_eq!(
        String::from_utf8_lossy(&sent(&app)),
        "\x1b[<65;3;4M".repeat(3)
    );
    // With Shift held the terminal selects as usual, nothing goes to the program.
    let events = [
        (
            p,
            iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
                iced::keyboard::Modifiers::SHIFT,
            )),
        ),
        (p, mouse(Event::CursorMoved { position: p })),
        (p, mouse(Event::ButtonPressed(Button::Left))),
        (p, mouse(Event::ButtonReleased(Button::Left))),
    ];
    let messages = frame_with(&app, SIZE, &events);
    assert!(messages
        .iter()
        .any(|m| matches!(m, Message::View(_, crate::view::ViewEvent::Select(_)))));
    for m in messages {
        let _ = app.update(m);
    }
    assert_eq!(sent(&app), b"");
}

#[test]
fn the_wheel_scrolls_the_history_and_moves_a_full_screen_program() {
    use iced::mouse::{Event, ScrollDelta};
    let (mut app, at) = laid_out();
    let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    crate::blocks::tests::feed_session(&app.focused().session, &lines);
    let p = at(2, 3);
    let wheel = |y: f32| {
        [(
            p,
            mouse(Event::WheelScrolled {
                delta: ScrollDelta::Lines { x: 0.0, y },
            }),
        )]
    };
    assert_eq!(offset(&app), 0);
    for m in frame_with(&app, SIZE, &wheel(1.0)) {
        let _ = app.update(m);
    }
    assert!(offset(&app) > 0, "into the history");
    for m in frame_with(&app, SIZE, &wheel(-5.0)) {
        let _ = app.update(m);
    }
    assert_eq!(offset(&app), 0, "and back");
    // A full-screen program without the mouse: the wheel is the arrow keys.
    crate::blocks::tests::feed_session(&app.focused().session, "\x1b[?1049h");
    let _ = sent(&app);
    for m in frame_with(&app, SIZE, &wheel(1.0)) {
        let _ = app.update(m);
    }
    let up = String::from_utf8_lossy(&sent(&app)).into_owned();
    assert!(up.contains("\x1b[A") || up.contains("\x1bOA"), "{up:?}");
}

fn offset(app: &App) -> usize {
    app.focused().session.term.lock().grid().display_offset()
}

#[test]
fn a_divider_drag_through_the_widgets_resizes_both_panes_and_selects_nothing() {
    use iced::mouse::{Button, Event};
    let mut app = app();
    app.split_focused(crate::pages::Axis::Vertical);
    for m in frame(&app, SIZE) {
        let _ = app.update(m);
    }
    let cols = |app: &App| -> Vec<u16> {
        app.tab()
            .panes
            .iter()
            .map(|(_, pane)| pane.session.window_size().num_cols)
            .collect()
    };
    let before = cols(&app);
    assert_eq!(before.len(), 2);
    let y = 300.0;
    let mut dragged = false;
    for x in (0..800).step_by(2) {
        let (from, to) = (
            iced::Point::new(x as f32, y),
            iced::Point::new(x as f32 + 120.0, y),
        );
        let events = [
            (from, mouse(Event::CursorMoved { position: from })),
            (from, mouse(Event::ButtonPressed(Button::Left))),
            (to, mouse(Event::CursorMoved { position: to })),
            (to, mouse(Event::ButtonReleased(Button::Left))),
        ];
        let messages = frame_with(&app, SIZE, &events);
        if !messages
            .iter()
            .any(|m| matches!(m, Message::Shell(crate::shell::ShellMsg::Resize { .. })))
        {
            continue;
        }
        // The terminals under the drag saw no mouse at all.
        assert!(!messages
            .iter()
            .any(|m| matches!(m, Message::View(_, crate::view::ViewEvent::Select(_)))));
        for m in messages {
            let _ = app.update(m);
        }
        dragged = true;
        break;
    }
    assert!(dragged, "a press on the divider starts a resize");
    for m in frame(&app, SIZE) {
        let _ = app.update(m);
    }
    let after = cols(&app);
    assert!(
        after[0] > before[0] && after[1] < before[1],
        "{before:?} -> {after:?}"
    );
    for (_, pane) in app.tab().panes.iter() {
        assert!(!pane.session.has_selection());
    }
}

#[test]
fn a_click_in_a_pane_gives_it_the_focus_and_the_keyboard_back_from_a_dock() {
    use crate::sidebar::Panel;
    let mut app = app();
    app.split_focused(crate::pages::Axis::Vertical);
    let second = app.focused().id;
    let first = app.tab().panes.order()[0];
    assert_ne!(first, second);
    let _ = app.toggle_sidebar(Panel::Files);
    for m in frame(&app, SIZE) {
        let _ = app.update(m);
    }
    assert!(app.w.sidebar.focused);
    // A click somewhere in the window: the pane under it takes the focus (and the keyboard);
    // every other place in the window leaves things as they are.
    let mut clicked = false;
    for x in (0..800).step_by(20) {
        let at = iced::Point::new(x as f32, 300.0);
        let messages = frame_with(&app, SIZE, &clicks(at, 1));
        if messages.iter().any(
            |m| matches!(m, Message::View(id, crate::view::ViewEvent::Select(_)) if *id == first),
        ) {
            for m in messages {
                let _ = app.update(m);
            }
            clicked = true;
            break;
        }
    }
    assert!(clicked, "a click on the first pane");
    assert_eq!(app.focused().id, first);
    assert!(!app.w.sidebar.focused, "the keyboard is in the pane");
    let _ = sent(&app);
    type_text(&mut app, "q");
    assert_eq!(sent(&app), b"q");
}

/// A finished command with an exit status, then an empty prompt.
const FAILED_COMMAND: &str = "\x1bc\x1b]133;A\x07$ \x1b]133;B\x07false\r\n\x1b]133;C\x07\x1b]133;D;1\x07\x1b]133;A\x07$ \x1b]133;B\x07";

#[test]
fn a_click_on_the_exit_marker_opens_the_menu_of_the_block_only_while_the_module_is_on() {
    for on in [true, false] {
        let (mut app, at) = laid_out();
        if !on {
            let _ = app.switch_module(crate::modules::blocks::ID, false);
        }
        crate::blocks::tests::feed_session(&app.focused().session, FAILED_COMMAND);
        let origin = at(0, 0);
        let mut opened = false;
        for dx in (-40..30).step_by(2) {
            let p = iced::Point::new(origin.x + dx as f32, origin.y);
            for m in frame_with(&app, SIZE, &clicks(p, 1)) {
                let _ = app.update(m);
            }
            opened |= app.w.menu.is_some();
            app.w.menu = None;
        }
        assert_eq!(opened, on, "module on: {on}");
    }
}

#[test]
fn hostile_output_never_breaks_drawing() {
    const PIECES: &[&str] = &[
        "plain text ",
        "日本語テキスト",
        "e\u{301}\u{302}\u{303}",
        "👩‍👩‍👧‍👦",
        "\u{200b}\u{200d}",
        "\u{202e}rtl",
        "\t",
        "\r\n",
        "\r",
        "\n",
        "\x1b[1m",
        "\x1b[3m",
        "\x1b[4:3m",
        "\x1b[58;5;196m",
        "\x1b[7m",
        "\x1b[8m",
        "\x1b[9m",
        "\x1b[0m",
        "\x1b[38;2;1;2;3m",
        "\x1b[48;5;250m",
        "\x1b[2J",
        "\x1b[H",
        "\x1b[999;999H",
        "\x1b[?25l",
        "\x1b[?25h",
        "\x1b[?1049h",
        "\x1b[?1049l",
        "\x1b[5S",
        "\x1b[3T",
        "\x1b[10@",
        "\x1b[10P",
        "\x1b[5L",
        "\x1b[5M",
        "\x1b[3b",
        "\x1b#8",
        "\x1b(0qqqq\x1b(B",
        "\x1b]8;;http://example.test/\x07link\x1b]8;;\x07",
        "\x1b]133;A\x07",
        "\x1b]133;B\x07",
        "\x1b]133;C\x07",
        "\x1b]133;D;1\x07",
        "\x1b]0;title\x07",
        "\x1b]7;file:///tmp\x07",
        "\x1b]52;c;aGVsbG8=\x07",
        "\x1b_Gf=24,s=1,v=1,a=T;AAAA\x1b\\",
        "\x1b[?2004h",
        "\x1b[>1u",
        "\x1b[?1004h",
        "\x1b[?1000h\x1b[?1006h",
        "\x1b[=5u",
        "\x1bc",
        "\x07",
        "\x08",
        "\x1b[?7l",
        "\x1b[?6h",
        "\x1b[2;3r",
        "\x1b[r",
        "\x1b[?69h\x1b[2;5s",
        "\x1b[1;1;3;3$z",
        "\x1b[?5h",
        "\x1b[?5l",
    ];
    for seed in 1..=15u64 {
        let mut rng = Rng(0x1234_5678_9ABC_DEF1 ^ (seed * 6151));
        let mut app = app();
        app.split_focused(crate::pages::Axis::Vertical);
        for m in frame(&app, SIZE) {
            let _ = app.update(m);
        }
        for round in 0..6 {
            let mut text = String::new();
            for _ in 0..300 {
                text.push_str(PIECES[rng.next(PIECES.len())]);
            }
            for (_, pane) in app.tab().panes.iter() {
                crate::blocks::tests::feed_session(&pane.session, &text);
            }
            let size = [
                (800.0, 600.0),
                (200.0, 100.0),
                (50.0, 40.0),
                (1500.0, 900.0),
            ][rng.next(4)];
            let messages = frame(&app, iced::Size::new(size.0, size.1));
            for m in messages {
                let _ = app.update(m);
            }
            let _ = round;
        }
    }
}

/// With one pane and one tab the keys that move between panes and tabs belong to the program
/// (tmux, vim and readline bind Alt+arrows and Ctrl+PageUp).
#[test]
fn keys_that_move_between_panes_and_tabs_reach_the_program_while_there_is_nothing_to_move_to() {
    let mut app = app();
    let keys = [
        (Named::ArrowLeft, Modifiers::ALT, b"\x1b[1;3D".as_slice()),
        (Named::ArrowRight, Modifiers::ALT, b"\x1b[1;3C"),
        (Named::ArrowUp, Modifiers::ALT, b"\x1b[1;3A"),
        (Named::ArrowDown, Modifiers::ALT, b"\x1b[1;3B"),
        (Named::PageUp, Modifiers::CTRL, b"\x1b[5;5~"),
        (Named::PageDown, Modifiers::CTRL, b"\x1b[6;5~"),
    ];
    let _ = sent(&app);
    for (key, modifiers, bytes) in &keys {
        let _ = app.update(key_press(Key::Named(*key), *modifiers, None));
        assert_eq!(sent(&app), *bytes, "{key:?}");
    }
    // With two panes and two tabs the shortcuts take them again.
    let _ = app.run_user_command("tab.new");
    app.split_focused(crate::pages::Axis::Vertical);
    for (key, modifiers, _) in &keys {
        let _ = app.update(key_press(Key::Named(*key), *modifiers, None));
        assert_eq!(sent(&app), b"", "{key:?}");
    }
}

#[test]
fn random_mouse_and_commands_through_the_widgets_keep_the_tabs_consistent() {
    use iced::mouse::{Button, Event, ScrollDelta};
    const IDS: &[&str] = &[
        "tab.new",
        "pane.split.right",
        "pane.split.down",
        "pane.close",
        "pane.maximize",
        "files.toggle",
        "runbooks.toggle",
        "ui.customize",
        "settings.open",
        "palette.open",
        "search.pane",
        "tab.next",
        "tab.close",
        "reopen.closed",
        "broadcast.start.tab",
        "broadcast.stop",
    ];
    for seed in 1..=seeds() / 4 {
        let mut rng = Rng(0x0F0F_1234_ABCD_9876 ^ (seed * 48_271));
        let mut app = app();
        let mut log = Vec::new();
        for step in 0..40 {
            if rng.next(5) == 0 {
                let id = IDS[rng.next(IDS.len())];
                let _ = app.run_user_command(id);
                log.push(id.to_owned());
            } else {
                let mut events = Vec::new();
                let mut at = iced::Point::new(rng.next(800) as f32, rng.next(600) as f32);
                for _ in 0..1 + rng.next(5) {
                    if rng.next(3) == 0 {
                        at = iced::Point::new(rng.next(800) as f32, rng.next(600) as f32);
                    }
                    let button = [Button::Left, Button::Right, Button::Middle][rng.next(3)];
                    let event = match rng.next(5) {
                        0 => Event::CursorMoved { position: at },
                        1 => Event::ButtonPressed(button),
                        2 => Event::ButtonReleased(button),
                        3 => Event::WheelScrolled {
                            delta: ScrollDelta::Lines {
                                x: 0.0,
                                y: rng.next(7) as f32 - 3.0,
                            },
                        },
                        _ => Event::CursorLeft,
                    };
                    events.push((at, mouse(event)));
                }
                log.push(format!("mouse {events:?}"));
                let size = [
                    SIZE,
                    iced::Size::new(300.0, 200.0),
                    iced::Size::new(1600.0, 1000.0),
                ][rng.next(3)];
                let messages = frame_with(&app, size, &events);
                for m in messages {
                    let _ = app.update(m);
                }
            }
            for _ in 0..3 {
                if app.top_modal(false).is_some() {
                    let _ = app.update(key_press(
                        Key::Named(Named::Escape),
                        Modifiers::empty(),
                        None,
                    ));
                }
            }
            let _ = app.previews_due();
            check_tabs(&app, &format!("seed {seed} step {step}: {log:?}"));
        }
    }
}

/// Escape, Tab and the arrows are the program's (vim, readline) while no dialog, dock panel or
/// field holds the keyboard, also with a dock open and the meter or a toast showing.
#[test]
fn escape_and_tab_reach_the_program_with_a_dock_open_but_not_holding_the_keyboard() {
    use crate::sidebar::Panel;
    let mut app = app();
    let _ = app.toggle_sidebar(Panel::Files);
    app.w.sidebar.focused = false;
    app.show_toast("a toast".to_owned());
    let _ = sent(&app);
    for (key, bytes) in [
        (Named::Escape, b"\x1b".as_slice()),
        (Named::Tab, b"\t"),
        (Named::ArrowUp, b"\x1b[A"),
        (Named::Enter, b"\r"),
    ] {
        let _ = app.update(key_press(Key::Named(key), Modifiers::empty(), None));
        assert_eq!(sent(&app), bytes, "{key:?}");
    }
}

#[test]
fn a_pane_whose_program_ended_gets_no_typed_bytes() {
    let mut app = app();
    app.focused_mut().status = crate::connection::Status::Ended { code: Some(0) };
    let _ = sent(&app);
    for (key, modifiers, text) in [
        (Key::Named(Named::ArrowLeft), Modifiers::CTRL, None),
        (Key::Named(Named::Backspace), Modifiers::CTRL, None),
        (Key::Character("a".into()), Modifiers::empty(), Some("a")),
        (Key::Character("c".into()), Modifiers::CTRL, Some("\u{3}")),
    ] {
        let _ = app.update(key_press(key, modifiers, text));
    }
    let _ = app.update(Message::Paste(Some("echo x\n".into())));
    assert_eq!(sent(&app), b"");
}

#[test]
fn a_program_with_the_kitty_protocol_gets_nothing_while_a_dock_panel_holds_the_keyboard() {
    use crate::sidebar::Panel;
    let mut app = app();
    // All keys as escape codes, with press, repeat and release events.
    crate::blocks::tests::feed_session(&app.focused().session, "\x1b[>11u");
    let _ = app.toggle_sidebar(Panel::Files);
    let _ = sent(&app);
    for (key, modifiers, text) in [
        (Key::Character("a".into()), Modifiers::empty(), Some("a")),
        (Key::Named(Named::ArrowLeft), Modifiers::CTRL, None),
        (Key::Named(Named::Backspace), Modifiers::CTRL, None),
        (Key::Named(Named::Enter), Modifiers::empty(), None),
    ] {
        let _ = app.update(key_press(key.clone(), modifiers, text));
        let _ = app.update(Message::Key(iced::keyboard::Event::KeyReleased {
            key: key.clone(),
            modified_key: key,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
        }));
    }
    assert_eq!(sent(&app), b"");
}

#[test]
fn typing_pasting_and_the_word_keys_scroll_back_to_the_bottom() {
    let mut app = app();
    let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    crate::blocks::tests::feed_session(&app.focused().session, &lines);
    for how in ["key", "paste", "word", "enter"] {
        app.focused().session.scroll(50);
        assert!(offset(&app) > 0);
        match how {
            "key" => type_text(&mut app, "a"),
            "paste" => {
                let _ = app.update(Message::Paste(Some("x".into())));
            }
            "word" => {
                let _ = app.update(key_press(
                    Key::Named(Named::ArrowLeft),
                    Modifiers::CTRL,
                    None,
                ));
            }
            _ => {
                let _ = app.update(key_press(
                    Key::Named(Named::Enter),
                    Modifiers::empty(),
                    None,
                ));
            }
        }
        assert_eq!(offset(&app), 0, "{how}");
    }
}

#[test]
fn a_selection_started_with_shift_in_a_mouse_program_stays_a_selection_after_shift_is_released() {
    use iced::mouse::{Button, Event};
    let (mut app, at) = laid_out();
    crate::blocks::tests::feed_session(
        &app.focused().session,
        "\x1bc\x1b[?1002h\x1b[?1006hhello world\r\n",
    );
    let _ = sent(&app);
    let (a, b) = (at(0, 0), at(6, 0));
    let shift = |m| iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(m));
    let events = [
        (a, shift(iced::keyboard::Modifiers::SHIFT)),
        (a, mouse(Event::CursorMoved { position: a })),
        (a, mouse(Event::ButtonPressed(Button::Left))),
        (a, shift(iced::keyboard::Modifiers::empty())),
        (b, mouse(Event::CursorMoved { position: b })),
        (b, mouse(Event::ButtonReleased(Button::Left))),
    ];
    let messages = frame_with(&app, SIZE, &events);
    for m in messages {
        let _ = app.update(m);
    }
    assert_eq!(sent(&app), b"", "nothing for the program");
    assert!(selected(&app).is_some_and(|text| text.contains("ello w")));
}

#[test]
fn a_selection_dragged_past_the_pane_edge_scrolls_the_history_until_it_is_let_go() {
    use crate::view::{Selecting, ViewEvent};
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line, Point, Side};
    use alacritty_terminal::selection::SelectionType;
    let mut app = app();
    // A history of numbered lines.
    let text: String = (0..300).map(|n| format!("line {n}\r\n")).collect();
    crate::blocks::tests::feed_session(&app.focused().session, &text);
    let id = app.focused().id;
    let offset = |app: &App| app.focused().session.term.lock().grid().display_offset();
    let bottom = |app: &App| app.focused().session.term.lock().screen_lines() as i32 - 1;
    let start = Selecting::Start {
        kind: SelectionType::Simple,
        point: Point::new(Line(bottom(&app) - 1), Column(2)),
        side: Side::Left,
    };
    let _ = app.update(Message::View(id, ViewEvent::Select(start)));
    assert_eq!(offset(&app), 0);
    // The pointer goes above the pane: each step shows older lines, the selection follows.
    let edge = Selecting::Edge {
        lines: 3,
        column: 5,
        side: Side::Right,
    };
    let _ = app.update(Message::View(id, ViewEvent::Select(edge)));
    assert_eq!(offset(&app), 3, "the first step comes at once");
    assert!(app.w.select_scroll.is_some());
    let _ = app.update(Message::SelectScrollTick);
    let _ = app.update(Message::SelectScrollTick);
    assert_eq!(offset(&app), 9);
    let text = app.focused().session.selection_text().expect("a selection");
    assert!(
        text.lines().count() > 9,
        "{} lines selected",
        text.lines().count()
    );
    // Back inside: it stops. Let go: it is over, a later tick does nothing.
    let back = Selecting::Edge {
        lines: 0,
        column: 5,
        side: Side::Right,
    };
    let _ = app.update(Message::View(id, ViewEvent::Select(back)));
    let _ = app.update(Message::SelectScrollTick);
    assert_eq!(offset(&app), 9);
    let _ = app.update(Message::View(
        id,
        ViewEvent::Select(Selecting::Edge {
            lines: -2,
            column: 5,
            side: Side::Right,
        }),
    ));
    assert_eq!(offset(&app), 7, "below the pane the history comes back");
    let _ = app.update(Message::View(id, ViewEvent::Select(Selecting::End)));
    assert!(app.w.select_scroll.is_none());
    let _ = app.update(Message::SelectScrollTick);
    assert_eq!(offset(&app), 7);
}
