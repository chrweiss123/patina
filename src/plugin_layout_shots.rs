// SPDX-License-Identifier: GPL-3.0-or-later
//! The example's real sidebar in the app: `testdata/plugins/alarm-list-layout.json` (and the
//! same answer with the first item open) is what the alarm-list example sends for its 40
//! invented alarms (a test in the example keeps the files current). Here the answer goes
//! through the real parser (API 5) into a plugin sidebar of an [`App`] with the sidebar width
//! set through the width state (340, 560 and 900 px), and into a pane
//! (340, 560 and 900 px), and is laid out: nothing is laid out past the body, the tiles stay
//! in one row, the grid of an open item has its columns, and the list builds only what is in
//! view. API 3 and 4 trees are laid out at 340, 560 and 900 px (regression).
//!
//! The ignored test `shots` draws whole windows with the software renderer into PNG files in
//! the folder named by `PATINA_SCREENS_DIR`, for looking at.

use std::sync::Arc;
use std::time::Duration;

use iced::advanced::layout::Limits;
use iced::advanced::widget::{operation, Id, Operation, Tree};
use iced::{Rectangle, Size, Vector};
use serde_json::{json, Value};

use crate::plugin::{fixtures, CallError, Caller};
use crate::plugin_app::Plugins;
use crate::plugin_panel_app::{Msg, Open};
use crate::plugin_view_app::Place;
use crate::App;

const MANIFEST: &str = include_str!("../examples/plugins/alarm-list/manifest.toml");
const CLOSED: &str = include_str!("../testdata/plugins/alarm-list-layout.json");
const OPEN: &str = include_str!("../testdata/plugins/alarm-list-layout-open.json");
const PLUGIN: &str = "alarm-list";
const PANEL: &str = "alarms";
const WIDTHS: [f32; 3] = [340.0, 560.0, 900.0];
/// The widths the sidebar is checked at (the example allows 300 px and more).
const SIDEBAR_WIDTHS: [f32; 3] = [340.0, 560.0, 900.0];
const WINDOW: Size = Size::new(1440.0, 900.0);

/// Never answers by itself: the tests hand the answers in.
struct Silent;

impl Caller for Silent {
    fn call(&self, _: &str, _: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
        Err(CallError::Busy)
    }
}

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).expect("the fixture is JSON")
}

/// An app with the example plugin (`manifest`), its window `window` big.
fn app_with(manifest: &str, window: Size) -> App {
    let mut app = crate::test_env::app();
    app.plugins = Plugins::with(vec![fixtures::installed_from(manifest)], Arc::new(Silent));
    app.w.window_width = window.width;
    app.w.window_height = window.height;
    app
}

/// Answers the call of the view that runs with `answer` (through the real parser).
fn answer(app: &mut App, plugin: &str, panel: &str, answer: &Value) {
    let call = app
        .plugin_channels
        .get(plugin, panel)
        .and_then(|channel| channel.calling)
        .expect("a call runs");
    let message = Msg::Answer {
        call,
        plugin: plugin.to_owned(),
        panel: panel.to_owned(),
        load: app.plugins.generation,
        result: Arc::new(Ok(serde_json::to_vec(answer).unwrap())),
    };
    let _ = app.update(crate::Message::Sidebar(crate::sidebar::Msg::PluginPanel(
        message,
    )));
}

/// The example's sidebar open `sidebar` px wide (set like a drag would) in a 1440 × 900 window,
/// showing `value`.
fn sidebar_showing(value: &Value, sidebar: f32) -> App {
    let mut app = app_with(MANIFEST, WINDOW);
    app.sidebar_widths.set(PLUGIN, PANEL, Some(sidebar));
    let _ = app.open_plugin_panel(PLUGIN, PANEL);
    answer(&mut app, PLUGIN, PANEL, value);
    let open = sidebar_open(&app);
    assert_eq!(open.error, None);
    assert!(open.layout.is_some(), "the answer is a layout");
    assert_eq!(app.plugin_sidebar_width(&app.w), sidebar);
    app
}

fn sidebar_open(app: &App) -> &Open {
    app.w.plugin_panel.open.as_ref().expect("a sidebar is open")
}

/// The example as a pane beside the terminal (no sidebar), showing `value`.
fn pane_showing(value: &Value, window: Size) -> (App, crate::session::PaneId) {
    let mut app = app_with(MANIFEST, window);
    let _ = app.open_plugin_view(PLUGIN, PANEL, false);
    answer(&mut app, PLUGIN, PANEL, value);
    let id = app.focused().id;
    let open = app
        .plugin_open(Place::Pane(id))
        .expect("the pane shows the view");
    assert_eq!(open.error, None);
    assert!(open.layout.is_some());
    (app, id)
}

/// A text, a container or a scrollable as laid out, with the view of the scrollable it is in.
#[derive(Debug)]
struct Shown {
    text: Option<String>,
    bounds: Rectangle,
    clip: Option<Rectangle>,
}

/// Everything an element lays out that an operation sees: texts, containers and scrollables,
/// each with the view of the innermost scrollable around it (its content may be taller).
#[derive(Default)]
struct Seen {
    shown: Vec<Shown>,
    scrolls: Vec<(Option<Id>, Rectangle)>,
    clips: Vec<Option<Rectangle>>,
    next: Option<Rectangle>,
}

impl Seen {
    fn clip(&self) -> Option<Rectangle> {
        self.clips.last().copied().flatten()
    }

    fn push(&mut self, text: Option<&str>, bounds: Rectangle) {
        self.next = None;
        let clip = self.clip();
        self.shown.push(Shown {
            text: text.map(str::to_owned),
            bounds,
            clip,
        });
    }

    /// The bounds of the texts that are exactly `text`.
    fn texts(&self, text: &str) -> Vec<Rectangle> {
        self.shown
            .iter()
            .filter(|shown| shown.text.as_deref() == Some(text))
            .map(|shown| shown.bounds)
            .collect()
    }
}

impl Operation for Seen {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let clip = self.next.take().or_else(|| self.clip());
        self.clips.push(clip);
        operate(self);
        self.clips.pop();
    }

    fn container(&mut self, _id: Option<&Id>, bounds: Rectangle) {
        self.push(None, bounds);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        _translation: Vector,
        _state: &mut dyn operation::Scrollable,
    ) {
        self.push(None, bounds);
        self.scrolls.push((id.cloned(), bounds));
        // Its content is what is traversed next.
        self.next = Some(bounds);
    }

    fn text(&mut self, _id: Option<&Id>, bounds: Rectangle, text: &str) {
        self.push(Some(text), bounds);
    }
}

/// Lays `element` out in `size` (and draws it, as a frame would): what it shows.
fn placed(mut element: iced::Element<'_, crate::Message>, size: Size) -> Seen {
    use iced::advanced::renderer::Style;
    use iced::advanced::Renderer as _;
    let mut renderer = iced::futures::executor::block_on(
        <iced::Renderer as iced::advanced::renderer::Headless>::new(
            crate::fonts::UI_FONT,
            iced::Pixels(14.0),
            Some("tiny-skia"),
        ),
    )
    .expect("a renderer without a GPU");
    let mut tree = Tree::new(&element);
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &Limits::new(Size::ZERO, size));
    let layout = iced::advanced::Layout::new(&node);
    let bounds = Rectangle::with_size(size);
    renderer.reset(bounds);
    let theme = iced::Theme::Dark;
    element.as_widget().draw(
        &tree,
        &mut renderer,
        &theme,
        &Style {
            text_color: theme.palette().text,
        },
        layout,
        iced::mouse::Cursor::Unavailable,
        &bounds,
    );
    let mut seen = Seen::default();
    element
        .as_widget_mut()
        .operate(&mut tree, layout, &renderer, &mut seen);
    seen
}

/// Nothing of `seen` lies outside `body` (what a scrollable holds only across: it may be
/// taller than its view).
fn inside(seen: &Seen, body: Rectangle, what: &str) {
    const SLACK: f32 = 0.5;
    assert!(seen.shown.len() > 10, "{what}: {:?}", seen.shown);
    for shown in &seen.shown {
        let b = shown.bounds;
        let across = b.x >= body.x - SLACK && b.x + b.width <= body.x + body.width + SLACK;
        let down = shown.clip.is_some()
            || (b.y >= body.y - SLACK && b.y + b.height <= body.y + body.height + SLACK);
        assert!(across && down, "{what}: {shown:?} is outside {body:?}");
    }
}

/// The body of the window's sidebar laid out as the sidebar does.
fn sidebar_body(app: &App) -> (Seen, Size) {
    let open = sidebar_open(app);
    let width = app.plugin_sidebar_body_width(&app.w);
    let height = crate::plugin_sidebar_width::body_height(app.w.window_height);
    let size = Size::new(width, height);
    (
        placed(app.plugin_panel_body(open, width, height), size),
        size,
    )
}

/// The number of different columns (left edges) of `bounds`.
fn columns(bounds: &[Rectangle]) -> usize {
    let mut lefts: Vec<i32> = bounds.iter().map(|b| b.x.round() as i32).collect();
    lefts.sort_unstable();
    lefts.dedup_by(|a, b| (*a - *b).abs() <= 1);
    lefts.len()
}

const TILES: [&str; 5] = ["Emergency", "Critical", "Major", "Minor", "Info"];
const FIELDS: [&str; 6] = [
    "Team",
    "Assignee",
    "Escalated to",
    "Monitoring",
    "Site",
    "Since",
];

/// The bounds of the texts that show tile label `label`, whole or cut with "…".
fn tile_labels(seen: &Seen, label: &str) -> Vec<Rectangle> {
    seen.shown
        .iter()
        .filter(|shown| {
            shown.text.as_deref().is_some_and(|text| {
                text == label
                    || text
                        .strip_suffix('…')
                        .is_some_and(|cut| label.starts_with(cut))
            })
        })
        .map(|shown| shown.bounds)
        .collect()
}

/// The tiles: once each, inside the body; with `one_row` on one line from left to right.
fn tiles(seen: &Seen, one_row: bool, what: &str) {
    let tiles: Vec<Rectangle> = TILES
        .iter()
        .map(|label| {
            let found = tile_labels(seen, label);
            assert_eq!(found.len(), 1, "{what}: tile {label}: {found:?}");
            found[0]
        })
        .collect();
    if one_row {
        for pair in tiles.windows(2) {
            assert!((pair[0].y - pair[1].y).abs() <= 1.0, "{what}: {tiles:?}");
            assert!(pair[0].x + pair[0].width <= pair[1].x, "{what}: {tiles:?}");
        }
    }
}

/// The labels of the open item's fields: all shown, in how many columns.
fn field_columns(seen: &Seen, what: &str) -> usize {
    let fields: Vec<Rectangle> = FIELDS
        .iter()
        .map(|label| {
            let found = seen.texts(label);
            assert_eq!(found.len(), 1, "{what}: field {label}: {found:?}");
            found[0]
        })
        .collect();
    columns(&fields)
}

/// The items built: one badge ("5 · Emergency") each.
fn built_items(seen: &Seen) -> usize {
    seen.shown
        .iter()
        .filter_map(|shown| shown.text.as_deref())
        .filter(|text| {
            text.split_once(" · ")
                .is_some_and(|(level, name)| level.len() == 1 && TILES.contains(&name))
        })
        .count()
}

/// At most the items that fit into the list's view and the overscan on both sides; the view of
/// the list.
fn only_visible_items(seen: &Seen, scope: &str, what: &str) -> Rectangle {
    let list = crate::plugin_layout_view::list_scroll_id(scope, PANEL);
    let view = seen
        .scrolls
        .iter()
        .find(|(id, _)| id.as_ref().is_some_and(|id| *id == list))
        .map(|(_, bounds)| *bounds);
    let view = view.expect("the list scrolls");
    let built = built_items(seen);
    // Before the list has told its height (the first frame), 1200 px are assumed.
    let height = view.height.max(1200.0);
    let row = crate::theme::dim::scaled(56.0 + 6.0);
    let most = (height / row).ceil() as usize + 1 + 2 * crate::plugin_layout_view::OVERSCAN;
    assert!(
        built > 0 && built <= most && built < 40,
        "{what}: {built} items built, at most {most}"
    );
    view
}

/// The list of the sidebar was scrolled by `offset` px and is `height` px high (what the list
/// tells after its first frame).
fn scrolled(app: &mut App, offset: u32, height: f32) {
    let message = Msg::Layout(crate::plugin_layout_view::LayoutMsg::Scrolled(
        PANEL.to_owned(),
        offset,
        height as u32,
    ));
    let _ = app.update(crate::Message::Sidebar(crate::sidebar::Msg::PluginPanel(
        message,
    )));
}

#[test]
fn the_example_sidebar_lays_out_inside_its_body_at_every_width() {
    for sidebar in SIDEBAR_WIDTHS {
        let what = format!("sidebar {sidebar}");
        let mut app = sidebar_showing(&fixture(CLOSED), sidebar);
        let (seen, size) = sidebar_body(&app);
        inside(&seen, Rectangle::with_size(size), &what);
        tiles(&seen, sidebar >= 560.0, &what);
        let view = only_visible_items(&seen, &sidebar_open(&app).scope, &what);
        // Once the list told its height, and scrolled to the end: still only what is in view.
        for offset in [0, 10_000] {
            scrolled(&mut app, offset, view.height);
            let (seen, _) = sidebar_body(&app);
            inside(&seen, Rectangle::with_size(size), &what);
            let built = built_items(&seen);
            let row = crate::theme::dim::scaled(56.0 + 6.0);
            let most =
                (view.height / row).ceil() as usize + 1 + 2 * crate::plugin_layout_view::OVERSCAN;
            assert!(
                built > 0 && built <= most,
                "{what} at {offset}: {built} > {most}"
            );
        }
        // The whole window too: what the sidebar shows stays left of the window's edge.
        let window = placed(app.view(), WINDOW);
        let edge = WINDOW.width - crate::theme::dim::pane_gap() + 0.5;
        let left = edge - crate::theme::dim::scaled(sidebar);
        for shown in window.shown.iter().filter(|shown| shown.bounds.x >= left) {
            assert!(
                shown.bounds.x + shown.bounds.width <= edge,
                "{what}: {shown:?}"
            );
        }
        assert_eq!(tile_labels(&window, "Emergency").len(), 1, "{what}");
    }
}

#[test]
fn an_open_item_shows_its_fields_in_three_columns_where_they_fit() {
    // The example's grid asks for 3 columns of at least 140 px: 3 where they fit, fewer in the
    // narrow sidebar.
    let value = fixture(OPEN);
    let grid = &value["layout"]["children"][4]["items"][0]["expand"]["children"][0];
    assert_eq!(grid["type"], "grid");
    assert_eq!(grid["min_column_width"], 140);
    for sidebar in SIDEBAR_WIDTHS {
        let what = format!("sidebar {sidebar}");
        let app = sidebar_showing(&value, sidebar);
        let (seen, size) = sidebar_body(&app);
        inside(&seen, Rectangle::with_size(size), &what);
        let columns = field_columns(&seen, &what);
        if sidebar >= 560.0 {
            assert_eq!(columns, 3, "{what}");
        } else {
            assert!((1..3).contains(&columns), "{what}: {columns}");
        }
        for button in ["Connect", "Insert host", "All fields"] {
            assert_eq!(seen.texts(button).len(), 1, "{what}: {button}");
        }
        only_visible_items(&seen, &sidebar_open(&app).scope, &what);
    }

    // Without the minimum width: 3 columns at every width.
    let mut value = fixture(OPEN);
    let grid = &mut value["layout"]["children"][4]["items"][0]["expand"]["children"][0];
    grid.as_object_mut().unwrap().remove("min_column_width");
    for sidebar in SIDEBAR_WIDTHS {
        let what = format!("sidebar {sidebar}, no min_column_width");
        let app = sidebar_showing(&value, sidebar);
        let (seen, size) = sidebar_body(&app);
        inside(&seen, Rectangle::with_size(size), &what);
        assert_eq!(field_columns(&seen, &what), 3, "{what}");
    }
}

/// The example's header row and its texts: the age keeps the space after its prefix, and the
/// row starts with the count (the title is the sidebar's).
#[test]
fn the_example_header_says_how_old_the_list_is() {
    let app = sidebar_showing(&fixture(CLOSED), SIDEBAR_WIDTHS[0]);
    let (seen, _) = sidebar_body(&app);
    assert!(seen.texts("Alarms").is_empty(), "no second title");
    assert_eq!(seen.texts("40 of 40").len(), 1);
    let ages: Vec<&str> = seen
        .shown
        .iter()
        .filter_map(|shown| shown.text.as_deref())
        .filter(|text| text.starts_with("· updated"))
        .collect();
    assert_eq!(ages.len(), 1, "{ages:?}");
    assert!(ages[0].starts_with("· updated "), "{ages:?}");
}

#[test]
fn the_example_as_a_pane_lays_out_inside_its_room() {
    for (value, unfolded) in [(fixture(CLOSED), false), (fixture(OPEN), true)] {
        let (app, id) = pane_showing(&value, WINDOW);
        let open = app.plugin_open(Place::Pane(id)).unwrap();
        for width in WIDTHS {
            let what = format!("pane {width}, open item {unfolded}");
            let size = Size::new(width, 800.0);
            let seen = placed(app.plugin_panel_body(open, width, size.height), size);
            inside(&seen, Rectangle::with_size(size), &what);
            tiles(&seen, width >= 560.0, &what);
            if unfolded {
                let columns = field_columns(&seen, &what);
                if width >= 560.0 {
                    assert_eq!(columns, 3, "{what}");
                } else {
                    assert!((1..3).contains(&columns), "{what}: {columns}");
                }
            }
            only_visible_items(&seen, &open.scope, &what);
        }
        // The whole window with the pane beside the terminal, at two window widths.
        for window in [WINDOW, Size::new(1900.0, 1000.0)] {
            let seen = placed(app.view(), window);
            inside(
                &seen,
                Rectangle::with_size(window),
                &format!("window {window:?}"),
            );
            assert_eq!(
                tile_labels(&seen, "Emergency").len(),
                1,
                "window {window:?}"
            );
        }
    }
}

/// A plugin of API `api` with one sidebar.
fn manifest(api: u32) -> String {
    format!(
        "api = {api}\nname = \"alarms\"\nversion = \"1.0.0\"\nauthor = \"Test\"\n\
         description = \"Alarms.\"\nrights = [\"panel\"]\n\n[[panel]]\nid = \"list\"\ntitle = \"Alarms\"\n"
    )
}

/// A sidebar tree of API 3 and 4 like an alarm list: tiles (API 4), a text, properties, a table
/// of `rows` rows and buttons.
fn panel_tree(api: u32, rows: usize) -> Value {
    let rows: Vec<Value> = (0..rows)
        .map(|i| {
            json!({"key": format!("a-{i}"), "cells": [format!("db-{i:02}.example.com"), "Disk /var is 97 % full", "3"],
                   "detail": [{"label": "Team", "value": "ops-day"}, {"label": "Site", "value": "site-a"}]})
        })
        .collect();
    let mut tree = json!({"panel": [
        {"type": "tiles", "items": TILES.iter().map(|label| json!({"label": label, "value": "12"})).collect::<Vec<_>>()},
        {"type": "text", "text": "40 of 40 · updated 3 s ago", "style": "dim"},
        {"type": "properties", "items": [{"label": "Server", "value": "alarms.example.com"}]},
        {"type": "table", "id": "alarms", "columns": [{"id": "host", "title": "Host"}, {"id": "text", "title": "Message"}, {"id": "sev", "title": "#"}], "rows": rows},
        {"type": "button", "id": "refresh", "label": "Fetch now"},
    ]});
    if api < 4 {
        tree["panel"].as_array_mut().unwrap().remove(0);
    }
    tree
}

#[test]
fn api_3_and_4_sidebars_lay_out_at_the_same_widths_as_before() {
    for api in [3, 4] {
        for sidebar in WIDTHS {
            let what = format!("API {api}, sidebar {sidebar}");
            let mut app = app_with(&manifest(api), WINDOW);
            app.sidebar_widths.set("alarms", "list", Some(sidebar));
            let _ = app.open_plugin_panel("alarms", "list");
            answer(&mut app, "alarms", "list", &panel_tree(api, 200));
            let open = sidebar_open(&app);
            assert_eq!(open.error, None, "{what}");
            assert!(open.tree.is_some() && open.layout.is_none(), "{what}");
            assert_eq!(app.plugin_sidebar_width(&app.w), sidebar, "{what}");
            let (seen, size) = sidebar_body(&app);
            inside(&seen, Rectangle::with_size(size), &what);
            assert_eq!(seen.texts("Fetch now").len(), 1, "{what}");
            let _ = placed(app.view(), WINDOW);
        }
    }
}

#[test]
fn an_api_4_plugin_that_sends_the_example_layout_gets_no_layout() {
    // The keys of API 5 stay unknown to an older plugin: the answer is an empty v4 tree.
    let mut app = app_with(&manifest(4), WINDOW);
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, "alarms", "list", &fixture(CLOSED));
    let open = sidebar_open(&app);
    assert!(open.layout.is_none());
    let (seen, _) = sidebar_body(&app);
    assert!(seen.texts("Emergency").is_empty());
}

// ---- Pictures to look at ----

/// A few lines of a shell session in the (first) terminal pane.
pub(crate) fn terminal_lines(app: &App) {
    let terminal = app
        .tab()
        .panes
        .iter()
        .map(|(_, pane)| pane)
        .find(|pane| pane.plugin_view.is_none())
        .expect("a terminal pane");
    // The shell of the test may have printed a prompt: start on a clean line. The lines are
    // short since the grid keeps its size when a pane is split off (no resize runs here).
    let lines = "\r\x1b[2K\x1b]133;A\x07$ \x1b]133;B\x07ssh ops@db-01.example.com\r\n\
                 Last login: Thu Jan  1 01:52:11 2026\r\n\
                 \x1b]133;A\x07ops@db-01:~$ \x1b]133;B\x07systemctl is-failed replication\r\n\
                 failed\r\n\
                 \x1b]133;A\x07ops@db-01:~$ \x1b]133;B\x07";
    crate::blocks::tests::feed_session(&terminal.session, lines);
}

/// What `app` shows in a `size` window, as RGBA pixels: laid out, given one redraw event (the
/// widgets take their look from it, as in a window; without it every button looks disabled)
/// and drawn with the software renderer. Overlays (menus, tooltips) are not drawn.
pub(crate) fn raster(app: &App, size: Size) -> Vec<u8> {
    use iced::advanced::renderer::{Headless, Style};
    use iced::advanced::{clipboard, Layout, Renderer as _, Shell};
    let mut renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        crate::fonts::UI_FONT,
        iced::Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut element = app.view();
    let mut tree = Tree::new(&element);
    let limits = Limits::new(Size::ZERO, size);
    let mut node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    let bounds = Rectangle::with_size(size);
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
    renderer.screenshot(
        iced::Size::new(size.width as u32, size.height as u32),
        1.0,
        // What a window is cleared to: the gaps between the panes show it.
        theme.palette().background,
    )
}

/// Writes what `app` shows in a `size` window to `<dir>/<name>.png`.
pub(crate) fn shot(app: &App, size: Size, dir: &std::path::Path, name: &str) {
    let pixels = raster(app, size);
    let (width, height) = (size.width as u32, size.height as u32);
    assert_eq!(pixels.len(), (width * height * 4) as usize);
    let path = dir.join(format!("{name}.png"));
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    eprintln!("wrote {}", path.display());
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn shots() {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for sidebar in [SIDEBAR_WIDTHS[0], 560.0] {
        let app = sidebar_showing(&fixture(CLOSED), sidebar);
        terminal_lines(&app);
        shot(&app, WINDOW, &dir, &format!("sidebar-{sidebar}"));
        let app = sidebar_showing(&fixture(OPEN), sidebar);
        terminal_lines(&app);
        shot(&app, WINDOW, &dir, &format!("sidebar-{sidebar}-open"));
    }
    // As a pane beside the terminal: the window is split in two, so the pane is about half
    // as wide as the window.
    for (pane, window) in [
        (560, Size::new(1160.0, 900.0)),
        (900, Size::new(1840.0, 1000.0)),
    ] {
        let (app, _) = pane_showing(&fixture(OPEN), window);
        terminal_lines(&app);
        shot(&app, window, &dir, &format!("pane-{pane}-open"));
    }
}
