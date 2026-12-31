// SPDX-License-Identifier: GPL-3.0-or-later
//! Sessions and layouts with every kind of pane, on the real app (temporary folders only).

use super::rig;
use super::*;
use crate::bars_store::{self, Place, Side};
use crate::pages::Axis;
use crate::test_dir::TempDir;
use crate::{session_state, App, Message};
use patina_ids::PaneKind;

/// The alarm demo with a second pane type that embeds a terminal.
fn demo_script() -> String {
    rig::ALARMS_LUA.replace(
        "opens_with = \"open-board\"}},",
        "opens_with = \"open-board\"}, {kind = \"shell\", title = \"view-board\", embeds_terminal = true, opens_with = \"open-board\"}},",
    )
}

fn place(app: &mut App, view: &str, place: Place) {
    let _ = app.update(crate::Message::Customize(Msg::Place(
        view.to_owned(),
        place,
    )));
}

/// (kind, state) of every leaf of every tab, in order.
fn leaves(snapshot: &session_state::Snapshot) -> Vec<Vec<(String, serde_json::Value)>> {
    snapshot
        .tabs
        .iter()
        .map(|tab| {
            tab.page
                .root
                .leaves()
                .into_iter()
                .map(|l| (l.kind.as_str().to_owned(), l.state.clone()))
                .collect()
        })
        .collect()
}

#[test]
fn every_pane_kind_survives_a_restart_with_and_without_its_plugin() {
    let data = TempDir::sub("patina");
    let dir = TempDir::sub("b1-session");
    let file = dir.0.join("session.json");
    let script = demo_script();
    let docks = rig::ALARMS
        .docks
        .replace("pane = [\"board\"]", "pane = [\"board\", \"shell\"]");
    let demo = rig::Demo {
        script: &script,
        docks: &docks,
        ..rig::ALARMS
    };
    let mut app = crate::test_env::app();
    rig::install_and_start(&mut app, &data, &demo);
    let _ = app.open_plugin_pane_as("alarms", "board", false, false);
    let _ = app.open_plugin_pane_as("alarms", "shell", false, false);
    let _ = app.run_user_command("ui.customize");
    place(&mut app, "plugin.alarms.alarms", Place::Pane);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    let size = crate::grid_size_of(&app.focused().session);
    let foreign = app
        .foreign_pane(
            size,
            PaneKind("x.gone".to_owned()),
            serde_json::json!({"a": [1, 2]}),
        )
        .expect("a pane");
    app.split_in(Axis::Horizontal, foreign);
    let _ = app.open_plugin_pane_as("alarms", "board", true, false);
    let first = app.snapshot();
    let kinds = leaves(&first);
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    assert_eq!(kinds[0].len(), 5, "{kinds:?}");
    session_state::save(&file, &first).unwrap();

    // Plugin gone: the panes come back as they were saved and are saved again unchanged.
    let (back, _task) = App::with_state(Some(crate::test_env::shell()), Some(file.clone()), true);
    assert_eq!(back.w.tabs.len(), 2);
    let again = back.snapshot();
    let strip =
        |l: Vec<Vec<(String, serde_json::Value)>>| -> Vec<Vec<(String, serde_json::Value, bool)>> {
            l.into_iter()
                .map(|t| {
                    t.into_iter()
                        .map(|(k, s)| {
                            let view = s.get("plugin_view").cloned().unwrap_or_default();
                            (k, view, s.get("a").is_some())
                        })
                        .collect()
                })
                .collect()
        };
    assert_eq!(strip(leaves(&again)), strip(kinds));
    let _ = back.view();
}

#[test]
fn splitting_deeper_than_the_layout_allows_leaves_a_readable_session() {
    let dir = TempDir::sub("b1-deep");
    let file = dir.0.join("session.json");
    let mut app = crate::test_env::app();
    for i in 0..40 {
        app.split_focused(if i % 2 == 0 {
            Axis::Vertical
        } else {
            Axis::Horizontal
        });
    }
    let page = app.tab().panes.page().clone();
    patina_layout::Page::from_json(&page.to_json()).expect("a valid page");
    assert_eq!(app.tab().panes.len(), page.panes().len());
    session_state::save(&file, &app.snapshot()).unwrap();
    let loaded = session_state::load(&file).expect("the session reads back");
    assert_eq!(loaded.tabs[0].leaf_count(), app.tab().panes.len());
}

#[test]
fn a_split_the_depth_limit_refuses_says_so_and_adds_no_pane() {
    let mut app = crate::test_env::app();
    let mut said = None;
    for i in 0..40 {
        let before = app.tab().panes.len();
        app.w.toast = None;
        app.split_focused(if i % 2 == 0 {
            Axis::Vertical
        } else {
            Axis::Horizontal
        });
        if app.tab().panes.len() == before {
            said = Some(app.w.toast.is_some());
            break;
        }
    }
    assert_eq!(said, Some(true), "the refused split shows a notice");
    let before = app.tab().panes.len();
    app.split_focused(Axis::Vertical);
    assert_eq!(app.tab().panes.len(), before);
}

#[test]
fn the_window_draws_at_tiny_sizes_with_a_dock_and_customise_mode() {
    let data = TempDir::sub("patina");
    let mut app = crate::test_env::app();
    rig::install_and_start(&mut app, &data, &rig::ALARMS);
    for _ in 0..3 {
        app.split_focused(Axis::Vertical);
        app.split_focused(Axis::Horizontal);
    }
    let _ = app.open_plugin_pane_as("alarms", "board", false, false);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    rig::fetch_trees(&mut app);
    for customise in [false, true] {
        if customise {
            let _ = app.run_user_command("ui.customize");
        }
        for (w, h) in [
            (1u32, 1u32),
            (2, 40),
            (40, 2),
            (120, 80),
            (321, 199),
            (700, 300),
        ] {
            app.w.window_width = w as f32;
            app.w.window_height = h as f32;
            let pixels = super::tests::render(app.view(), iced::Size::new(w as f32, h as f32), 1.0);
            assert_eq!(pixels.len(), (w * h * 4) as usize);
        }
    }
}

#[test]
fn a_preview_pane_comes_back_when_its_module_is_switched_on_again() {
    let dir = TempDir::sub("b1-preview");
    let text = dir.0.join("note.txt");
    std::fs::write(&text, "hello\n").unwrap();
    let mut app = crate::test_env::app();
    let _ = app.open_preview(text.to_str().unwrap(), None);
    let id = app.focused().id;
    assert!(app.previews.contains_key(&id));
    let _ = app.switch_module("preview", false);
    assert!(app.previews.is_empty());
    // The pane keeps its place and its path while the module is off.
    let kept = app.snapshot();
    let state = &kept.tabs[0].page.root.leaves().last().unwrap().state;
    assert_eq!(state["path"], text.to_str().unwrap());
    let _ = app.switch_module("preview", true);
    assert!(
        app.previews.contains_key(&id),
        "the pane shows its file again, not the placeholder"
    );
}

/// An app with the demo plugin running and a board pane, a pane with a terminal and a sidebar
/// view as a pane in the first tab.
fn app_with_plugin_panes(data: &TempDir) -> App {
    let script = demo_script();
    let docks = rig::ALARMS
        .docks
        .replace("pane = [\"board\"]", "pane = [\"board\", \"shell\"]");
    let demo = rig::Demo {
        script: &script,
        docks: &docks,
        ..rig::ALARMS
    };
    let mut app = crate::test_env::app();
    rig::install_and_start(&mut app, data, &demo);
    let _ = app.open_plugin_pane_as("alarms", "board", false, false);
    let _ = app.open_plugin_pane_as("alarms", "shell", false, false);
    let _ = app.run_user_command("ui.customize");
    place(&mut app, "plugin.alarms.alarms", Place::Pane);
    let _ = app.toggle_plugin_panel("alarms", "alarms");
    app
}

fn draw(app: &App) {
    let size = (900u32, 600u32);
    let pixels = super::tests::render(
        app.view(),
        iced::Size::new(size.0 as f32, size.1 as f32),
        1.0,
    );
    assert_eq!(pixels.len(), (size.0 * size.1 * 4) as usize);
}

#[test]
fn panes_of_a_plugin_that_stops_and_runs_again_keep_their_place_and_get_their_trees() {
    let data = TempDir::sub("patina");
    let mut app = app_with_plugin_panes(&data);
    let before = app.snapshot();
    assert_eq!(app.plugin_pane_keys().len(), 3);
    rig::fetch_trees(&mut app);
    draw(&app);
    app.plugins.stop("alarms");
    app.plugin_drop_gone_views();
    app.bars_refresh();
    assert_eq!(app.plugin_pane_keys().len(), 3, "the panes stay");
    draw(&app);
    // What is saved while the plugin is off is what was saved while it ran.
    assert_eq!(leaves(&app.snapshot()), leaves(&before));
    // It runs again: the panes ask for their trees again.
    let job = app.plugins.prepare_load("alarms").expect("it loads");
    let instance = job.instance();
    let result = job.run();
    app.plugins.finish_load("alarms", instance, result);
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }
    app.bars_refresh();
    assert_eq!(
        app.plugin_wanted_trees().len(),
        3,
        "{:?}",
        app.plugin_wanted_trees()
    );
    rig::fetch_trees(&mut app);
    draw(&app);
}

#[test]
fn a_closed_tab_with_plugin_panes_and_shells_opens_again_as_it_was() {
    let data = TempDir::sub("patina");
    let mut app = app_with_plugin_panes(&data);
    app.new_tab();
    let before = leaves(&app.snapshot());
    let _ = app.close_tab(0);
    assert_eq!(app.w.tabs.len(), 1);
    let _ = app.run_user_command("reopen.closed");
    assert_eq!(app.w.tabs.len(), 2);
    let after = leaves(&app.snapshot());
    assert_eq!(after[1], before[0]);
    draw(&app);
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) % n.max(1) as u64) as usize
    }
}

/// Every tab holds a valid page that matches its panes, pane ids are unique over the window, and
/// the session the window would write is read back as it is.
fn assert_sound(app: &App, what: &str) {
    let mut seen = std::collections::HashSet::new();
    for tab in &app.w.tabs {
        let page = tab.panes.page();
        patina_layout::Page::from_json(&page.to_json())
            .unwrap_or_else(|e| panic!("{what}: {e}: {}", page.to_json()));
        assert_eq!(tab.panes.len(), page.panes().len(), "{what}");
        for pane in page.panes() {
            assert!(seen.insert(pane.id.0), "{what}: pane {} twice", pane.id.0);
        }
        assert!(tab.panes.contains(tab.panes.focus()), "{what}");
    }
    let snapshot = app.snapshot();
    let text = serde_json::to_string(&snapshot).unwrap();
    let back: session_state::Snapshot =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(back, snapshot, "{what}");
    assert!(session_state::sanitize(back).is_some(), "{what}");
}

#[test]
fn random_tab_and_pane_operations_keep_every_page_sound() {
    use crate::keymap::Action;
    let data = TempDir::sub("patina");
    let ops = [
        Action::NewTab,
        Action::NextTab,
        Action::PrevTab,
        Action::MoveTabLeft,
        Action::MoveTabRight,
        Action::SplitBelow,
        Action::SplitBeside,
        Action::SplitBeside,
        Action::ClosePane,
        Action::CloseTab,
        Action::FocusLeft,
        Action::FocusRight,
        Action::FocusUp,
        Action::FocusDown,
        Action::MaximizePane,
        Action::MovePaneLeft,
        Action::MovePaneRight,
        Action::MovePaneUp,
        Action::MovePaneDown,
        Action::ReopenClosed,
    ];
    for seed in [1u64, 7] {
        let mut app = app_with_plugin_panes(&data);
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        if seed == 7 {
            // To the depth the layout allows and beyond.
            for i in 0..36 {
                app.split_focused(if i % 2 == 0 {
                    Axis::Vertical
                } else {
                    Axis::Horizontal
                });
            }
            assert_sound(&app, "deep");
        }
        for step in 0..25 {
            let tabs = app.w.tabs.len();
            let lone = tabs == 1 && app.tab().panes.len() == 1;
            let op = ops[rng.below(ops.len())];
            if lone && matches!(op, Action::ClosePane | Action::CloseTab) {
                continue;
            }
            let what = format!("seed {seed} step {step} {op:?}");
            match rng.below(14) {
                0 => {
                    let _ = app.open_plugin_pane_as("alarms", "board", rng.below(3) == 0, false);
                }
                1 => {
                    let _ = app.open_plugin_pane_as("alarms", "shell", false, false);
                }
                2 | 3 => {
                    // A drag by the name pill, with something changing before the drop.
                    let ids = app.tab().panes.order();
                    let (a, b) = (ids[rng.below(ids.len())], ids[rng.below(ids.len())]);
                    let zone = [
                        crate::panelayout::Zone::Center,
                        crate::panelayout::Zone::Edge(crate::panelayout::Side::Left),
                        crate::panelayout::Zone::Edge(crate::panelayout::Side::Bottom),
                        crate::panelayout::Zone::Edge(crate::panelayout::Side::Top),
                    ][rng.below(4)];
                    let _ = app.update(Message::PaneDragPress(a));
                    let _ = app.update(Message::PaneDragMove(iced::Point::new(100.0, 100.0)));
                    let _ = app.update(Message::PaneDragMove(iced::Point::new(300.0, 100.0)));
                    let _ = app.update(Message::PaneDrop(crate::panedrag::Msg::Hover(
                        b,
                        Some(zone),
                    )));
                    if rng.below(3) == 0 {
                        let _ = app.run_action(op);
                    }
                    let _ = app.update(Message::PaneDragRelease);
                }
                _ => {
                    let _ = app.run_action(op);
                }
            }
            assert_sound(&app, &what);
            if step % 15 == 0 {
                draw(&app);
            }
        }
    }
}

#[test]
fn random_customise_operations_keep_the_stored_bars_a_file_that_reads_back() {
    use crate::bars_store;
    use crate::shell::{Payload, ShellMsg};
    use iced::keyboard::{key::Named, Key, Modifiers};
    let data = TempDir::sub("patina");
    let modules: Vec<String> = app_with_plugin_panes(&data)
        .modules
        .rows()
        .iter()
        .map(|row| row.id.clone())
        .collect();
    assert!(modules.len() >= 10, "{modules:?}");
    let views = [
        "plugin.alarms.alarms",
        "files.tree",
        "hosts.cockpit",
        "x.nope",
    ];
    let keys = [
        Named::Tab,
        Named::ArrowUp,
        Named::ArrowDown,
        Named::ArrowLeft,
        Named::ArrowRight,
        Named::Enter,
        Named::Delete,
    ];
    for seed in [3u64, 42] {
        let mut app = app_with_plugin_panes(&data);
        let _ = app.run_user_command("ui.customize");
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for step in 0..40 {
            let what = format!("seed {seed} step {step}");
            let entries: Vec<ItemRef> = app
                .w
                .customize
                .as_ref()
                .map(|s| s.entries.iter().map(|e| e.r.clone()).collect())
                .unwrap_or_default();
            match rng.below(9) {
                0 => {
                    let key = keys[rng.below(keys.len())];
                    let _ = app.customize_key(&Key::Named(key), Modifiers::empty());
                }
                1 | 2 if !entries.is_empty() => {
                    let r = entries[rng.below(entries.len())].clone();
                    let bar = patina_docks::Bar::ALL[rng.below(4)];
                    let _ = app.customize_message(Msg::Shell(ShellMsg::DragMove {
                        payload: payload_of(&r),
                        pos: Point::new(10.0, 10.0),
                    }));
                    let _ = app.customize_message(Msg::Hover(Some((bar, rng.below(70)))));
                    let _ = app.customize_message(Msg::Shell(if rng.below(5) == 0 {
                        ShellMsg::DragCancel
                    } else {
                        ShellMsg::DragEnd {
                            payload: Payload::Item(format!("{}:{}", r.owner, r.item)),
                            pos: Point::new(10.0, 10.0),
                        }
                    }));
                }
                3 => {
                    let view = views[rng.below(views.len())];
                    let at = Place::ALL[rng.below(4)];
                    let _ = app.customize_message(Msg::Place(view.to_owned(), at));
                }
                4 => {
                    let id = &modules[rng.below(modules.len())];
                    let _ = app.switch_module(id, rng.below(2) == 0);
                }
                5 if rng.below(8) == 0 => {
                    let _ = app.customize_message(Msg::Reset);
                }
                6 => {
                    let _ = app.customize_message(Msg::Search(
                        ["", "a", "é", "alarm"][rng.below(4)].to_owned(),
                    ));
                }
                7 => {
                    let _ = app.customize_message(Msg::Done);
                    let _ = app.run_user_command("ui.customize");
                }
                _ => {}
            }
            let stored = &app.bars.stored;
            let text = bars_store::serialize(stored);
            let read = bars_store::parse(&text);
            assert!(!read.unusable, "{what}: {text}");
            assert_eq!(read.dropped, 0, "{what}: {text}");
            assert_eq!(&read.stored, stored, "{what}: {text}");
            stored
                .layout
                .validate()
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            if step % 40 == 0 {
                draw(&app);
            }
        }
    }
}

/// A random JSON value to put in place of another.
fn odd_value(rng: &mut Rng) -> serde_json::Value {
    use serde_json::json;
    match rng.below(14) {
        0 => json!(null),
        1 => json!(true),
        2 => json!(-1),
        3 => json!(0),
        4 => json!(u64::MAX),
        5 => json!(1.5e300),
        6 => json!(""),
        7 => json!("terminal"),
        8 => json!("plugin.alarms.board"),
        9 => json!("\u{0}\u{202e}x"),
        10 => json!([]),
        11 => json!({}),
        12 => json!({"plugin": "alarms", "panel": "board", "terminal": true, "view": true}),
        _ => json!("a".repeat(70_000)),
    }
}

/// Every JSON pointer of `value`.
fn pointers(value: &serde_json::Value, at: &str, out: &mut Vec<String>) {
    out.push(at.to_owned());
    match value {
        serde_json::Value::Object(map) => map
            .iter()
            .for_each(|(k, v)| pointers(v, &format!("{at}/{k}"), out)),
        serde_json::Value::Array(list) => list
            .iter()
            .enumerate()
            .for_each(|(i, v)| pointers(v, &format!("{at}/{i}"), out)),
        _ => {}
    }
}

/// Replaces, removes or repeats one value of `value`.
fn mutate(value: &mut serde_json::Value, rng: &mut Rng) {
    let mut all = Vec::new();
    pointers(value, "", &mut all);
    let at = all[1 + rng.below(all.len() - 1)].clone();
    let (parent, last) = at.rsplit_once('/').unwrap();
    let Some(holder) = value.pointer_mut(parent) else {
        return;
    };
    match (holder, rng.below(8)) {
        (serde_json::Value::Object(map), 0) => {
            map.remove(last);
        }
        (serde_json::Value::Array(list), 0) => {
            let copy = list[last.parse::<usize>().unwrap()].clone();
            list.push(copy);
        }
        _ => *value.pointer_mut(&at).unwrap() = odd_value(rng),
    }
}

#[test]
fn a_session_file_with_odd_values_anywhere_never_breaks_the_start() {
    let data = TempDir::sub("patina");
    let dir = TempDir::sub("b1-odd");
    let file = dir.0.join("session.json");
    let mut app = app_with_plugin_panes(&data);
    let size = crate::grid_size_of(&app.focused().session);
    let foreign = app
        .foreign_pane(
            size,
            PaneKind("x.gone".to_owned()),
            serde_json::json!({"a": 1}),
        )
        .expect("a pane");
    app.split_in(Axis::Horizontal, foreign);
    app.new_tab();
    app.split_focused(Axis::Vertical);
    let good = serde_json::to_value(app.snapshot()).unwrap();
    drop(app);
    std::fs::write(&file, serde_json::to_vec(&good).unwrap()).unwrap();
    assert!(
        session_state::load(&file).is_some(),
        "the untouched file loads"
    );
    let (mut loaded, mut refused) = (0, 0);
    for seed in 1..=12u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut value = good.clone();
        for _ in 0..1 + rng.below(3) {
            mutate(&mut value, &mut rng);
        }
        std::fs::write(&file, serde_json::to_vec(&value).unwrap()).unwrap();
        let Some(snapshot) = session_state::load(&file) else {
            refused += 1;
            continue;
        };
        loaded += 1;
        let again = serde_json::to_string(&snapshot).unwrap();
        let back: session_state::Snapshot = serde_json::from_str(&again).unwrap();
        assert_eq!(back, snapshot, "seed {seed}: {value}");
        let (restored, _task) =
            App::with_state(Some(crate::test_env::shell()), Some(file.clone()), true);
        assert!(!restored.w.tabs.is_empty(), "seed {seed}");
        assert_sound(&restored, &format!("seed {seed}"));
        if seed % 5 == 0 {
            draw(&restored);
        }
    }
    // The split between loaded and refused depends on the snapshot shape: no fixed count.
    let _ = (loaded, refused);
}

/// Frames of one window drawn one after the other with the same widget tree, as the toolkit
/// does: the tree is reconciled with every new view, so a widget whose kind changed at the
/// same place must not meet the state of the old one.
struct Frames {
    renderer: iced::Renderer,
    tree: Option<iced::advanced::widget::Tree>,
}

impl Frames {
    fn new() -> Self {
        use iced::advanced::renderer::Headless;
        let _ = super::tests::render::<Message>(
            iced::widget::space().into(),
            iced::Size::new(1.0, 1.0),
            1.0,
        );
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            crate::fonts::UI_FONT,
            iced::Pixels(14.0),
            Some("tiny-skia"),
        ))
        .expect("a renderer without a GPU");
        Self {
            renderer,
            tree: None,
        }
    }

    fn show(&mut self, app: &App, size: iced::Size) {
        use iced::advanced::layout::Limits;
        use iced::advanced::renderer::Style;
        use iced::advanced::widget::Tree;
        use iced::advanced::Renderer as _;
        let mut element = app.view();
        match &mut self.tree {
            Some(tree) => tree.diff(element.as_widget()),
            none => *none = Some(Tree::new(&element)),
        }
        let tree = self.tree.as_mut().unwrap();
        let node = element.as_widget_mut().layout(
            tree,
            &self.renderer,
            &Limits::new(iced::Size::ZERO, size),
        );
        let bounds = iced::Rectangle::with_size(size);
        self.renderer.reset(bounds);
        let theme = iced::Theme::Dark;
        let layout = iced::advanced::layout::Layout::new(&node);
        let mut messages: Vec<Message> = Vec::new();
        let mut shell = iced::advanced::Shell::new(&mut messages);
        let mut clipboard = iced::advanced::clipboard::Null;
        for (x, y) in [(size.width / 2.0, size.height / 2.0), (3.0, 3.0)] {
            let cursor = iced::mouse::Cursor::Available(iced::Point::new(x, y));
            element.as_widget_mut().update(
                tree,
                &iced::Event::Mouse(iced::mouse::Event::CursorMoved {
                    position: iced::Point::new(x, y),
                }),
                layout,
                cursor,
                &self.renderer,
                &mut clipboard,
                &mut shell,
                &bounds,
            );
            element.as_widget().draw(
                tree,
                &mut self.renderer,
                &theme,
                &Style {
                    text_color: theme.palette().text,
                },
                layout,
                cursor,
                &bounds,
            );
        }
    }
}

#[test]
fn views_drawn_one_after_the_other_with_one_widget_tree_never_meet_a_foreign_state() {
    use crate::keymap::Action;
    let data = TempDir::sub("patina");
    let ops = [
        Action::NewTab,
        Action::NextTab,
        Action::PrevTab,
        Action::SplitBelow,
        Action::SplitBeside,
        Action::ClosePane,
        Action::CloseTab,
        Action::MaximizePane,
        Action::MovePaneLeft,
        Action::MovePaneDown,
        Action::ReopenClosed,
        Action::TogglePluginPanel,
        Action::ToggleHostCockpit,
        Action::ToggleRunbooks,
        Action::CommandPalette,
        Action::OpenSettings,
        Action::ShowShortcuts,
    ];
    for seed in [5u64, 17] {
        let mut app = app_with_plugin_panes(&data);
        rig::fetch_trees(&mut app);
        let mut frames = Frames::new();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for step in 0..50 {
            let lone = app.w.tabs.len() == 1 && app.tab().panes.len() == 1;
            let op = ops[rng.below(ops.len())];
            if lone && matches!(op, Action::ClosePane | Action::CloseTab) {
                continue;
            }
            match rng.below(14) {
                0 => {
                    let _ = app.open_plugin_pane_as("alarms", "board", rng.below(3) == 0, false);
                }
                1 => {
                    let _ = app.open_plugin_pane_as("alarms", "shell", false, false);
                }
                2 => {
                    let _ = app.run_user_command("ui.customize");
                }
                3 => {
                    let _ = app.switch_module("preview", rng.below(2) == 0);
                }
                4 => {
                    let _ = app.open_preview("/etc/hostname", None);
                }
                5 => {
                    let _ = app.update(Message::Key(iced::keyboard::Event::KeyReleased {
                        key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                        modified_key: iced::keyboard::Key::Named(
                            iced::keyboard::key::Named::Escape,
                        ),
                        physical_key: iced::keyboard::key::Physical::Unidentified(
                            iced::keyboard::key::NativeCode::Unidentified,
                        ),
                        location: iced::keyboard::Location::Standard,
                        modifiers: iced::keyboard::Modifiers::empty(),
                    }));
                }
                _ => {
                    let _ = app.run_action(op);
                }
            }
            let size = [(900.0, 600.0), (240.0, 120.0), (1500.0, 900.0)][rng.below(3)];
            app.w.window_width = size.0;
            app.w.window_height = size.1;
            frames.show(&app, iced::Size::new(size.0, size.1));
            let _ = step;
        }
    }
}

#[test]
fn a_closed_pane_with_a_terminal_under_a_plugin_view_opens_again_with_its_view() {
    let data = TempDir::sub("patina");
    let mut app = app_with_plugin_panes(&data);
    let embedded = app
        .all_panes()
        .find(|p| p.plugin_view.as_deref().is_some_and(|o| o.terminal))
        .map(|p| p.id)
        .expect("a pane with a terminal");
    let before = app.all_panes().count();
    let (_, handle) = app.locate(embedded).unwrap();
    let _ = app.close_pane(handle);
    assert_eq!(app.all_panes().count(), before - 1);
    let _ = app.run_user_command("reopen.closed");
    assert_eq!(app.all_panes().count(), before);
    assert!(
        app.all_panes().any(|p| p
            .plugin_view
            .as_deref()
            .is_some_and(|o| o.terminal && o.kind == "shell")),
        "the pane type of the plugin is back on the terminal"
    );
    assert_sound(&app, "reopened");
    draw(&app);
}

/// A session whose first tab holds a stack of three shells beside a fourth, as a hand-written or
/// future file may: the panes of a stack are real panes, one shown.
fn stack_session(file: &std::path::Path) {
    let leaf = |id: u64| serde_json::json!({"type": "leaf", "id": id, "kind": "terminal", "state": {"cwd": "/tmp"}});
    let page = serde_json::json!({
        "format": 1, "id": 1, "focus": 2,
        "root": {"type": "split", "axis": "vertical", "parts": [
            {"weight": 0.5, "node": {"type": "stack", "active": 1, "items": [leaf(1), leaf(2), leaf(3)]}},
            {"weight": 0.5, "node": {"type": "split", "axis": "horizontal", "parts": [
                {"weight": 0.5, "node": leaf(4)},
                {"weight": 0.5, "node": {"type": "stack", "active": 0, "items": [leaf(5), leaf(6)]}}]}}]}
    });
    let snapshot =
        serde_json::json!({"version": 2, "active": 0, "tabs": [{"page": page}, {"page": page}]});
    std::fs::write(file, serde_json::to_vec(&snapshot).unwrap()).unwrap();
}

#[test]
fn a_session_with_stacks_restores_draws_and_survives_every_operation() {
    use crate::keymap::Action;
    let dir = TempDir::sub("b1-stack");
    let file = dir.0.join("session.json");
    stack_session(&file);
    assert!(session_state::load(&file).is_some());
    let ops = [
        Action::NewTab,
        Action::NextTab,
        Action::PrevTab,
        Action::SplitBelow,
        Action::SplitBeside,
        Action::ClosePane,
        Action::CloseTab,
        Action::MaximizePane,
        Action::MovePaneLeft,
        Action::MovePaneRight,
        Action::MovePaneUp,
        Action::MovePaneDown,
        Action::FocusLeft,
        Action::FocusRight,
        Action::FocusUp,
        Action::FocusDown,
        Action::ReopenClosed,
    ];
    for seed in [2u64, 31] {
        let (mut app, _task) =
            App::with_state(Some(crate::test_env::shell()), Some(file.clone()), true);
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.tab().panes.len(), 6);
        let mut frames = Frames::new();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        frames.show(&app, iced::Size::new(900.0, 600.0));
        for step in 0..40 {
            let lone = app.w.tabs.len() == 1 && app.tab().panes.len() == 1;
            let op = ops[rng.below(ops.len())];
            if lone && matches!(op, Action::ClosePane | Action::CloseTab) {
                continue;
            }
            let _ = app.run_action(op);
            assert_sound(&app, &format!("seed {seed} step {step} {op:?}"));
            frames.show(&app, iced::Size::new(900.0, 600.0));
        }
    }
}

#[test]
fn plugin_panes_in_two_windows_come_back_in_their_windows_and_draw_without_the_plugin() {
    let data = TempDir::sub("patina");
    let dir = TempDir::sub("b1-windows");
    let file = dir.0.join("session.json");
    let script = demo_script();
    let docks = rig::ALARMS
        .docks
        .replace("pane = [\"board\"]", "pane = [\"board\", \"shell\"]");
    let demo = rig::Demo {
        script: &script,
        docks: &docks,
        ..rig::ALARMS
    };
    let (mut app, _) = App::with_state(Some(crate::test_env::shell()), Some(file.clone()), true);
    app.w.window = Some(iced::window::Id::unique());
    rig::install_and_start(&mut app, &data, &demo);
    let first = app.w.key;
    let _ = app.open_plugin_pane_as("alarms", "board", false, false);
    let second = app.open_window_for_test();
    app.win_mut(second).unwrap().window = Some(iced::window::Id::unique());
    let _ = app.open_plugin_pane_as("alarms", "shell", false, false);
    let _ = app.open_plugin_pane_as("alarms", "board", true, false);
    rig::fetch_trees(&mut app);
    assert_eq!(app.plugin_pane_keys().len(), 3);
    let snapshot = app.snapshot();
    assert_eq!(snapshot.window_counts(), [1, 2]);
    let before = leaves(&snapshot);
    app.save_session();
    let _ = first;
    drop(app);

    let (mut back, _task) =
        App::with_state(Some(crate::test_env::shell()), Some(file.clone()), true);
    assert_eq!(back.window_count(), 2);
    assert_eq!(leaves(&back.snapshot()), before);
    for key in back.window_keys() {
        let win = back.win_mut(key).unwrap();
        let id = *win.window.get_or_insert_with(iced::window::Id::unique);
        let pixels = super::tests::render(back.view_of(id), iced::Size::new(900.0, 600.0), 1.0);
        assert_eq!(pixels.len(), 900 * 600 * 4);
    }
}

#[test]
fn docks_places_widths_and_module_switches_in_any_order_keep_the_sidebar_consistent() {
    use crate::sidebar::{self, Panel};
    let data = TempDir::sub("patina");
    let panels = [
        Panel::Runbooks,
        Panel::Hosts,
        Panel::Files,
        Panel::Ai,
        Panel::Agent,
        Panel::Search,
        Panel::Remote,
    ];
    let views = [
        "runbooks.panel",
        "hosts.cockpit",
        "files.tree",
        "ai.chat",
        "ai.agent",
        "search.panel",
        "remote.panel",
        "plugin.alarms.alarms",
    ];
    let module_ids = ["files", "ai", "relay", "preview", "presentation"];
    for seed in [4u64, 63] {
        let mut app = app_with_plugin_panes(&data);
        rig::fetch_trees(&mut app);
        let _ = app.run_user_command("ui.customize");
        let mut frames = Frames::new();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for step in 0..50 {
            let what = format!("seed {seed} step {step}");
            match rng.below(8) {
                0 | 1 => {
                    let panel = panels[rng.below(panels.len())];
                    let b = docks::builtin_of(panel).unwrap();
                    // The commands only offer the panels of modules that are on.
                    if b.module.is_empty() || app.modules.is_enabled(b.module) {
                        let _ = app.toggle_sidebar(panel);
                    }
                }
                2 => {
                    let _ = app.toggle_plugin_panel("alarms", "alarms");
                }
                3 | 4 => {
                    let view = views[rng.below(views.len())];
                    let at = Place::ALL[rng.below(4)];
                    let _ = app.customize_message(Msg::Place(view.to_owned(), at));
                }
                5 => {
                    let id = module_ids[rng.below(module_ids.len())];
                    let _ = app.switch_module(id, rng.below(2) == 0);
                }
                6 => {
                    let side = if rng.below(2) == 0 {
                        Side::Left
                    } else {
                        Side::Right
                    };
                    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::Resize(
                        side,
                        rng.below(2000) as i32 - 1000,
                    )));
                    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::Resized));
                }
                _ => {
                    let side = if rng.below(2) == 0 {
                        Side::Left
                    } else {
                        Side::Right
                    };
                    let shown: Vec<String> =
                        app.dock_views(side).into_iter().map(|v| v.id).collect();
                    if !shown.is_empty() {
                        let id = shown[rng.below(shown.len())].clone();
                        let _ = app.update(crate::Message::Sidebar(sidebar::Msg::Show(id)));
                    }
                }
            }
            // What is open stands in a dock, and its module is on.
            if let Some(panel) = app.w.sidebar.open.filter(|p| *p != Panel::Plugin) {
                let b = docks::builtin_of(panel).unwrap();
                assert!(
                    b.module.is_empty() || app.modules.is_enabled(b.module),
                    "{what}: {panel:?} is open but its module is off"
                );
                let side = app.sidebar_side(&app.w);
                assert!(
                    app.dock_views(side).iter().any(|v| v.id == b.view),
                    "{what}: {panel:?} is open but stands in no view of the {side:?} dock"
                );
            }
            let width = app.sidebar_width(&app.w);
            assert!(width >= bars_store::MIN_WIDTH as f32, "{what}: {width}");
            let size = [(1100.0, 700.0), (260.0, 150.0), (500.0, 300.0)][rng.below(3)];
            app.w.window_width = size.0;
            app.w.window_height = size.1;
            frames.show(&app, iced::Size::new(size.0, size.1));
        }
    }
}

#[test]
fn the_tree_of_a_closed_plugin_pane_is_not_kept() {
    let data = TempDir::sub("patina");
    let mut app = app_with_plugin_panes(&data);
    rig::fetch_trees(&mut app);
    let panes: Vec<_> = app
        .all_panes()
        .filter(|p| p.plugin_view.as_deref().is_some_and(|o| !o.view))
        .map(|p| p.id)
        .collect();
    assert_eq!(panes.len(), 2);
    let kept = app.plugins.trees.len();
    for id in panes {
        let (_, handle) = app.locate(id).unwrap();
        let _ = app.close_pane(handle);
    }
    // The next time the trees are asked for, what no pane holds is dropped.
    let _ = app.plugin_fetch_trees();
    assert!(
        app.plugins.trees.len() < kept,
        "{} trees of {kept} are still kept: {:?}",
        app.plugins.trees.len(),
        app.plugins.trees.keys().collect::<Vec<_>>()
    );
    assert!(app
        .plugins
        .trees
        .keys()
        .all(|k| k.kind != crate::plugin_app::TreeKind::Pane));
}
