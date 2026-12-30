// SPDX-License-Identifier: GPL-3.0-or-later
//! The shell drawn offscreen: a window like mockup 1 (left dock with three view tabs, two
//! terminal panes with headers and footers, a 470 px dock on the right, page tabs on top, a
//! status line below), made of made-up content only. The tests lay it out at three window
//! sizes and check the layout (nothing outside its parent, dividers where the weights say,
//! minimum sizes) and the events (a drag on a divider, on a dock handle, on a tab). The ignored
//! test `shots` writes PNG files into the folder named by `PATINA_SCREENS_DIR`.

use std::rc::Rc;

use iced::advanced::layout::{Layout, Limits, Node as LNode};
use iced::advanced::renderer::{Headless, Style};
use iced::advanced::widget::{Id, Operation, Tree};
use iced::advanced::{clipboard, mouse, Renderer as _, Shell};
use iced::widget::{column, container, row, text, Space};
use iced::{Alignment, Background, Element, Event, Length, Padding, Point, Rectangle, Size};
use patina_ids::{DockId, PaneId, PaneKind, ViewId};
use patina_layout::{Axis, Edge, Leaf, Node, Window};
use patina_tokens::Tokens;

use super::dock::{dock, Dock, Side, ViewTab};
use super::drop_overlay::drop_overlay;
use super::pane_frame::{frame_id, pane_frame, Frame};
use super::stack::{tab_strip, Look, StripEvent, TabSpec};
use super::style::{chip, color, dot, muted, outline_button, Tone};
use super::tree::{node_view, Views};
use super::{Payload, ShellMsg};
use crate::fonts::{TERMINAL_FONT, UI_FONT, UI_MEDIUM};

const SIZES: [Size; 3] = [
    Size::new(1000.0, 700.0),
    Size::new(1440.0, 900.0),
    Size::new(2560.0, 1440.0),
];
const TOP: f32 = 46.0;
const STATUS: f32 = 28.0;
const PAD: f32 = 8.0;

/// Dock widths of the demo: 300 and 470 px, less in a small window (a real app keeps the
/// middle usable the same way).
fn dock_widths(size: Size) -> (f32, f32) {
    (
        300.0_f32.min(size.width * 0.22).round(),
        470.0_f32.min(size.width * 0.35).round(),
    )
}

fn fonts() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut fs = iced::advanced::graphics::text::font_system()
            .write()
            .unwrap();
        for bytes in crate::fonts::FONT_FILES {
            fs.load_font(std::borrow::Cow::Borrowed(bytes));
        }
    });
}

// ---- the made-up window ----

struct Demo {
    win: Window,
    t: Tokens,
    left_dock: bool,
    dragging_right: bool,
    /// The drop zones shown over this pane.
    drop: Option<(PaneId, Edge)>,
}

fn demo(size: Size) -> Demo {
    let mut win = Window::new(Leaf::new(PaneId(1), PaneKind("terminal".into())));
    let second = win.new_leaf(PaneKind("terminal".into()));
    win.split(PaneId(1), Axis::Horizontal, second, true)
        .unwrap();
    // 62 : 38 as in the mockup
    win.resize(&[], 0, 0.12).unwrap();
    for (v, d) in [
        ("files.tree", DockId::LEFT),
        ("secrets.list", DockId::LEFT),
        ("case.file", DockId::LEFT),
        ("alarms.list", DockId::RIGHT),
        ("ai.chat", DockId::RIGHT),
    ] {
        let at = win.dock(d).unwrap().views.len();
        win.dock_view(ViewId(v.into()), d, at).unwrap();
    }
    let (l, r) = dock_widths(size);
    win.set_dock_width(DockId::LEFT, l).unwrap();
    win.set_dock_width(DockId::RIGHT, r).unwrap();
    Demo {
        win,
        t: Tokens::dark(),
        left_dock: true,
        dragging_right: false,
        drop: None,
    }
}

fn sink<'a>() -> Rc<dyn Fn(ShellMsg) -> ShellMsg + 'a> {
    Rc::new(|m| m)
}

fn mono<'a>(t: &Tokens, s: &'a str) -> Element<'a, ShellMsg> {
    text(s)
        .font(TERMINAL_FONT)
        .size(t.font.mono_size)
        .wrapping(text::Wrapping::None)
        .into()
}

fn lines<'a>(t: &Tokens, ls: &[&'a str]) -> Element<'a, ShellMsg> {
    let mut c = column![]
        .spacing(2.0)
        .padding(Padding::from([t.space.m, t.space.l]));
    for l in ls {
        c = c.push(mono(t, l));
    }
    c.into()
}

const WEB: [&str; 8] = [
    "web-fra-12$ grep -c \" 403 \" access.log",
    "1294",
    "web-fra-12$ awk '{print $1}' access.log | sort | uniq -c | sort -rn | head -3",
    "   1188 203.0.113.45",
    "     74 198.51.100.7",
    "     32 192.0.2.18",
    "web-fra-12$ _",
    "",
];
const SW: [&str; 6] = [
    "netops@sw-core-02> show interfaces terse | match \"ge-0/0/1[0-3]\"",
    "ge-0/0/10    up    up",
    "ge-0/0/11    up    down",
    "ge-0/0/12    up    up",
    "ge-0/0/13    up    up",
    "netops@sw-core-02> _",
];

fn pane<'a>(d: &'a Demo, leaf: &'a Leaf) -> Element<'a, ShellMsg> {
    let t = &d.t;
    let first = leaf.id == PaneId(1);
    let focused = d.win.pages[0].focus == leaf.id;
    let (left, right, footer, body): (
        Vec<Element<'a, ShellMsg>>,
        Vec<Element<'a, ShellMsg>>,
        Vec<Element<'a, ShellMsg>>,
        _,
    ) = if first {
        (
            vec![
                dot(t.color.success),
                text("chrweiss@web-fra-12")
                    .size(t.font.ui_size)
                    .font(UI_MEDIUM)
                    .wrapping(text::Wrapping::None)
                    .into(),
                muted(t, "/etc/nginx"),
                chip(t, "SoD · 1 unit failed", Tone::Orange),
                chip(t, "Alarms 1", Tone::Red),
            ],
            vec![
                outline_button(t, "Compare", ShellMsg::DragCancel),
                outline_button(t, "To case file", ShellMsg::DragCancel),
            ],
            vec![
                dot(t.color.success),
                muted(t, "Evidence log"),
                muted(t, "IOCs: 2 marked"),
                muted(t, "AI: off"),
            ],
            lines(t, &WEB),
        )
    } else {
        (
            vec![
                dot(t.color.success),
                text("netops@sw-core-02")
                    .size(t.font.ui_size)
                    .font(UI_MEDIUM)
                    .wrapping(text::Wrapping::None)
                    .into(),
                muted(t, "Juniper EX4650 · Junos 23.4"),
                chip(t, "NOC · 46/48 up", Tone::Success),
                chip(t, "2 with errors", Tone::Yellow),
            ],
            vec![outline_button(t, "Interfaces", ShellMsg::DragCancel)],
            vec![],
            lines(t, &SW),
        )
    };
    pane_frame(
        t,
        Frame {
            pane: leaf.id,
            focused,
            left,
            right,
            more: true,
            body,
            footer_left: footer,
            footer_right: vec![],
        },
        sink(),
    )
}

fn alarm_rows<'a>(t: &Tokens) -> Element<'a, ShellMsg> {
    let tiles = [
        "Emergency 1",
        "Alarm 3",
        "Critical 9",
        "Error 21",
        "Warning 112",
    ];
    let tones = [
        Tone::Purple,
        Tone::Red,
        Tone::Orange,
        Tone::Yellow,
        Tone::Info,
    ];
    let mut tile_row = row![].spacing(t.space.s);
    for (s, tone) in tiles.iter().zip(tones) {
        tile_row = tile_row.push(chip(t, *s, tone));
    }
    let data = [
        (
            "db-ber-03",
            "mysql_replication",
            "Replication stopped: Slave_SQL_Running = No",
            "3 min",
            t.color.purple,
        ),
        (
            "lb-fra-01",
            "haproxy_backend",
            "Backend web_pool: 0 of 4 servers up",
            "6 min",
            t.color.red,
        ),
        (
            "web-fra-12",
            "service_nginx",
            "nginx.service failed (exit-code), address in use",
            "9 min",
            t.color.orange,
        ),
        (
            "mx-ham-02",
            "disk_root",
            "/ is 97% full (1.2 GB free)",
            "14 min",
            t.color.red,
        ),
        (
            "k8s-node-07",
            "kubelet_ready",
            "Node NotReady for 5m",
            "22 min",
            t.color.orange,
        ),
        (
            "backup-ber-01",
            "backup_job",
            "Job nightly-vm failed: snapshot timeout",
            "1 h",
            t.color.yellow,
        ),
    ];
    let mut list = column![].spacing(t.space.s);
    for (host, check, msg, age, c) in data {
        let bar = container(Space::new())
            .width(Length::Fixed(3.0))
            .height(Length::Fixed(34.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(color(c))),
                border: iced::border::rounded(2.0),
                ..container::Style::default()
            });
        list = list.push(
            row![
                bar,
                column![
                    row![
                        text(host)
                            .size(t.font.ui_size + 1.0)
                            .font(UI_MEDIUM)
                            .wrapping(text::Wrapping::None),
                        muted(t, check)
                    ]
                    .spacing(t.space.s),
                    text(msg)
                        .size(t.font.small + 1.0)
                        .wrapping(text::Wrapping::None),
                ]
                .width(Length::Fill),
                muted(t, age),
            ]
            .spacing(t.space.m)
            .align_y(Alignment::Center),
        );
    }
    column![tile_row, list]
        .spacing(t.space.l)
        .padding(t.space.l)
        .into()
}

fn tree_rows<'a>(t: &Tokens) -> Element<'a, ShellMsg> {
    let mut c = column![muted(t, "web-fra-12 · follows the pane")]
        .spacing(t.space.s)
        .padding(t.space.m);
    for l in [
        "▾ /etc/nginx",
        "    ▸ conf.d",
        "    ▸ sites-enabled",
        "    ▾ snippets",
        "        · ssl.conf",
        "        · headers.conf",
        "      · nginx.conf",
        "      · mime.types",
        "      · fastcgi_params",
    ] {
        c = c.push(mono(t, l));
    }
    c.into()
}

fn tabs<'a>(d: &Demo, ids: &[(&'a str, &'a str)]) -> Vec<ViewTab> {
    let _ = d;
    ids.iter()
        .map(|(id, title)| ViewTab {
            id: ViewId((*id).into()),
            title: (*title).into(),
            badge: None,
        })
        .collect()
}

fn view<'a>(d: &'a Demo, size: Size) -> Element<'a, ShellMsg> {
    let t = &d.t;
    let c = t.color;
    let views = Views {
        t: *t,
        sink: sink(),
        leaf: Rc::new(move |l| pane(d, l)),
        tab: Rc::new(|n| TabSpec::new(format!("{n:?}").chars().take(8).collect::<String>())),
        min_size: 80.0,
    };
    let page = &d.win.pages[d.win.active];
    let center = container(node_view(&views, &page.root, &[])).id("center");
    let mut mid: Element<'a, ShellMsg> = container(center)
        .padding(PAD)
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    if let Some((target, edge)) = d.drop {
        // the overlay is placed over the pane the geometry says
        let (l, r) = dock_widths(size);
        let area = Size::new(
            size.width - if d.left_dock { l } else { 0.0 } - r - 2.0 * PAD,
            size.height - TOP - STATUS - 2.0 * PAD,
        );
        let g = d.win.geometry(
            page.id,
            patina_layout::Size {
                width: area.width,
                height: area.height,
            },
        );
        if let Some(r) = g.rect(target) {
            let rect = Rectangle::new(
                Point::new(r.x + PAD, r.y + PAD),
                Size::new(r.width, r.height),
            );
            mid = iced::widget::stack![mid, drop_overlay(rect, Some(edge), *t)].into();
        }
    }
    let wd = |dk: DockId| d.win.dock(dk).unwrap().width;
    let left = dock(
        t,
        Dock {
            id: DockId::LEFT,
            side: Side::Left,
            width: wd(DockId::LEFT),
            min_width: 200.0,
            max_width: 700.0,
            tabs: tabs(
                d,
                &[
                    ("files.tree", "Files"),
                    ("secrets.list", "Secrets"),
                    ("case.file", "Case file"),
                ],
            ),
            active: 0,
            dragging: false,
            trailing: None,
            body: tree_rows(t),
            empty_hint: "No view here".into(),
        },
        sink(),
    );
    let right = dock(
        t,
        Dock {
            id: DockId::RIGHT,
            side: Side::Right,
            width: wd(DockId::RIGHT),
            min_width: 300.0,
            max_width: 900.0,
            tabs: tabs(d, &[("alarms.list", "Alarms"), ("ai.chat", "AI assistant")]),
            active: 0,
            dragging: d.dragging_right,
            trailing: None,
            body: alarm_rows(t),
            empty_hint: "No view here".into(),
        },
        sink(),
    );
    let pages = tab_strip(
        vec![
            TabSpec::new("Local"),
            TabSpec::new("web-fra-12"),
            TabSpec::new("sw-core-02"),
        ],
        1,
        Look::Pill,
        *t,
        |e| match e {
            StripEvent::Select(index) => ShellMsg::StackSelect {
                path: vec![],
                index,
            },
            _ => ShellMsg::DragCancel,
        },
    );
    let top = container(
        row![
            container(pages).width(Length::Fixed(330.0)),
            Space::new().width(Length::Fill),
            chip(t, "Alarms  1  3  9  21", Tone::Neutral),
            chip(t, "CPU 7% · RAM 41% · ↓ 2.1M", Tone::Neutral),
            chip(t, "Relay", Tone::Success),
        ]
        .spacing(t.space.m)
        .align_y(Alignment::Center)
        .padding(Padding::from([0.0, t.space.l])),
    )
    .height(Length::Fixed(TOP))
    .center_y(Length::Fixed(TOP))
    .width(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(color(c.surface))),
        ..container::Style::default()
    });
    let status = container(
        row![
            dot(c.success),
            muted(t, "Relay private connected"),
            muted(t, "Secrets locked"),
            muted(t, "Broadcast off"),
            Space::new().width(Length::Fill),
            muted(t, "bash · UTF-8 · 132×40"),
        ]
        .spacing(t.space.l)
        .align_y(Alignment::Center)
        .padding(Padding::from([0.0, t.space.l])),
    )
    .height(Length::Fixed(STATUS))
    .center_y(Length::Fixed(STATUS))
    .width(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(color(c.surface))),
        ..container::Style::default()
    });
    let body = if d.left_dock {
        row![left, mid, right]
    } else {
        row![mid, right]
    };
    container(column![top, body.height(Length::Fill), status])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(color(c.bg))),
            text_color: Some(color(c.text)),
            ..container::Style::default()
        })
        .into()
}

// ---- headless harness ----

struct Placed<'a> {
    element: Element<'a, ShellMsg>,
    tree: Tree,
    node: LNode,
    renderer: iced::Renderer,
    size: Size,
}

fn place<'a>(element: Element<'a, ShellMsg>, size: Size) -> Placed<'a> {
    fonts();
    let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        UI_FONT,
        iced::Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut element = element;
    let mut tree = Tree::new(&element);
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &Limits::new(Size::ZERO, size));
    Placed {
        element,
        tree,
        node,
        renderer,
        size,
    }
}

impl Placed<'_> {
    fn layout(&self) -> Layout<'_> {
        Layout::new(&self.node)
    }

    fn pixels(&mut self, cursor: mouse::Cursor) -> Vec<u8> {
        let bounds = Rectangle::with_size(self.size);
        self.renderer.reset(bounds);
        let theme = iced::Theme::Dark;
        self.element.as_widget().draw(
            &self.tree,
            &mut self.renderer,
            &theme,
            &Style {
                text_color: theme.palette().text,
            },
            Layout::new(&self.node),
            cursor,
            &bounds,
        );
        self.renderer.screenshot(
            Size::new(self.size.width as u32, self.size.height as u32),
            1.0,
            iced::Color::BLACK,
        )
    }

    /// Hands one event to the tree (the messages come back); a layout that became invalid is
    /// redone, as a window does between events.
    fn send(&mut self, event: Event, at: Option<Point>) -> Vec<ShellMsg> {
        let cursor = at.map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available);
        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        let bounds = Rectangle::with_size(self.size);
        self.element.as_widget_mut().update(
            &mut self.tree,
            &event,
            Layout::new(&self.node),
            cursor,
            &self.renderer,
            &mut clipboard::Null,
            &mut shell,
            &bounds,
        );
        messages
    }

    fn relayout(&mut self) {
        self.node = self.element.as_widget_mut().layout(
            &mut self.tree,
            &self.renderer,
            &Limits::new(Size::ZERO, self.size),
        );
    }

    fn mouse(&mut self, e: mouse::Event, at: Point) -> Vec<ShellMsg> {
        self.send(Event::Mouse(e), Some(at))
    }

    /// The bounds of the containers with an id.
    fn containers(&mut self) -> Vec<(Id, Rectangle)> {
        struct Ids(Vec<(Id, Rectangle)>);
        impl Operation for Ids {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
                if let Some(id) = id {
                    self.0.push((id.clone(), bounds));
                }
            }
        }
        let mut ids = Ids(Vec::new());
        let layout = Layout::new(&self.node);
        self.element
            .as_widget_mut()
            .operate(&mut self.tree, layout, &self.renderer, &mut ids);
        ids.0
    }

    fn bounds_of(&mut self, id: &Id) -> Rectangle {
        self.containers()
            .into_iter()
            .find(|(i, _)| i == id)
            .unwrap_or_else(|| panic!("no container {id:?}"))
            .1
    }
}

/// Every laid-out child lies inside its parent (empty nodes aside).
fn inside_parent(layout: Layout<'_>, what: &str) {
    const SLACK: f32 = 0.51;
    let p = layout.bounds();
    for child in layout.children() {
        let b = child.bounds();
        if b.width > 0.0 || b.height > 0.0 {
            assert!(
                b.x >= p.x - SLACK
                    && b.y >= p.y - SLACK
                    && b.x + b.width <= p.x + p.width + SLACK
                    && b.y + b.height <= p.y + p.height + SLACK,
                "{what}: {b:?} is outside its parent {p:?}"
            );
        }
        inside_parent(child, what);
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.6
}

fn press() -> mouse::Event {
    mouse::Event::ButtonPressed(mouse::Button::Left)
}

fn release() -> mouse::Event {
    mouse::Event::ButtonReleased(mouse::Button::Left)
}

fn moved(p: Point) -> mouse::Event {
    mouse::Event::CursorMoved { position: p }
}

// ---- the tests ----

#[test]
fn nothing_is_laid_out_outside_its_parent_at_three_window_sizes() {
    for size in SIZES {
        let d = demo(size);
        let p = place(view(&d, size), size);
        assert_eq!(p.layout().bounds().size(), size);
        inside_parent(p.layout(), &format!("{size:?}"));
    }
}

#[test]
fn the_panes_sit_where_the_model_geometry_says_and_dividers_follow_the_weights() {
    for size in SIZES {
        let d = demo(size);
        let mut p = place(view(&d, size), size);
        let area = p.bounds_of(&Id::from("center"));
        // the left dock, the right dock and the padding are what is left of the window
        let (l, r) = dock_widths(size);
        assert!(close(area.x, l + PAD), "{size:?} {area:?}");
        assert!(
            close(area.x + area.width, size.width - r - PAD),
            "{size:?} {area:?}"
        );
        assert!(
            close(area.y, TOP + PAD) && close(area.y + area.height, size.height - STATUS - PAD)
        );
        let tab = d.win.pages[0].id;
        let g = d.win.geometry(
            tab,
            patina_layout::Size {
                width: area.width,
                height: area.height,
            },
        );
        assert_eq!(g.panes.len(), 2);
        for (id, r) in &g.panes {
            let b = p.bounds_of(&frame_id(*id));
            assert!(
                close(b.x, area.x + r.x)
                    && close(b.y, area.y + r.y)
                    && close(b.width, r.width)
                    && close(b.height, r.height),
                "{size:?} pane {id:?}: laid out {b:?}, geometry {r:?} in {area:?}"
            );
        }
        // the divider between them lies where the weights put it: 62 % of the shared extent
        let share = (g.dividers[0].rect.y) / (area.height - g.dividers[0].rect.height);
        assert!((share - 0.62).abs() < 0.01, "{size:?}: {share}");
    }
}

#[test]
fn panes_and_docks_keep_their_minimum_sizes() {
    for size in SIZES {
        let d = demo(size);
        let mut p = place(view(&d, size), size);
        for (id, b) in p.containers() {
            if format!("{id:?}").contains("pane-") {
                assert!(
                    b.width >= 200.0 && b.height >= 120.0,
                    "{size:?} {id:?} {b:?}"
                );
            }
        }
    }
}

#[test]
fn dragging_a_divider_publishes_the_resize_of_the_dragged_distance() {
    let size = SIZES[1];
    let d = demo(size);
    let mut p = place(view(&d, size), size);
    let area = p.bounds_of(&Id::from("center"));
    let tab = d.win.pages[0].id;
    let g = d.win.geometry(
        tab,
        patina_layout::Size {
            width: area.width,
            height: area.height,
        },
    );
    let div = &g.dividers[0];
    let at = Point::new(
        area.x + div.rect.x + div.rect.width / 2.0,
        area.y + div.rect.y + 2.0,
    );
    assert!(p.mouse(press(), at).is_empty());
    let to = Point::new(at.x, at.y + 60.0);
    let out = p.mouse(moved(to), to);
    assert_eq!(out.len(), 1);
    let ShellMsg::Resize { path, index, delta } = &out[0] else {
        panic!("{out:?}")
    };
    assert!(path.is_empty() && *index == 0);
    assert!(close(delta * div.span, 60.0), "{delta} * {}", div.span);
    // A second move before the model changed reports only the rest.
    let to2 = Point::new(at.x, at.y + 80.0);
    let out = p.mouse(moved(to2), to2);
    let ShellMsg::Resize { delta, .. } = &out[0] else {
        panic!()
    };
    assert!(close(delta * div.span, 20.0));
    // The part below may not shrink under 80 px: a huge move is cut.
    let far = Point::new(at.x, at.y + 5000.0);
    let out = p.mouse(moved(far), far);
    let ShellMsg::Resize { delta, .. } = &out[0] else {
        panic!()
    };
    let below = g.panes[1].1.height;
    assert!(close(delta * div.span, below - 80.0 - 80.0), "{delta}");
    p.mouse(release(), far);
}

#[test]
fn a_double_click_on_a_divider_equalizes_and_a_click_elsewhere_does_not() {
    let size = SIZES[1];
    let d = demo(size);
    let mut p = place(view(&d, size), size);
    let area = p.bounds_of(&Id::from("center"));
    let g = d.win.geometry(
        d.win.pages[0].id,
        patina_layout::Size {
            width: area.width,
            height: area.height,
        },
    );
    let r = g.dividers[0].rect;
    let at = Point::new(area.x + r.x + 100.0, area.y + r.y + 2.0);
    p.mouse(press(), at);
    p.mouse(release(), at);
    let out = p.mouse(press(), at);
    assert_eq!(out, vec![ShellMsg::Equalize { path: vec![] }]);
    p.mouse(release(), at);
    // in the middle of a pane: nothing from the split
    let inside = Point::new(area.x + 300.0, area.y + 100.0);
    assert!(p
        .mouse(press(), inside)
        .iter()
        .all(|m| !matches!(m, ShellMsg::Equalize { .. } | ShellMsg::Resize { .. })));
}

#[test]
fn the_dock_handle_changes_the_width_and_collapses_at_the_limit() {
    let size = SIZES[1];
    let d = demo(size);
    let mut p = place(view(&d, size), size);
    // the left dock's handle: its right edge (the last 4 px of 300)
    let at = Point::new(dock_widths(size).0 - 2.0, 400.0);
    let out = p.mouse(press(), at);
    assert_eq!(
        out,
        vec![ShellMsg::DockDragging {
            dock: DockId::LEFT,
            on: true
        }]
    );
    let to = Point::new(at.x + 50.0, 400.0);
    assert_eq!(
        p.mouse(moved(to), to),
        vec![ShellMsg::DockResize {
            dock: DockId::LEFT,
            width: 350.0
        }]
    );
    // far to the right: the window's maximum for this dock (700)
    let far = Point::new(1300.0, 400.0);
    assert_eq!(
        p.mouse(moved(far), far),
        vec![ShellMsg::DockResize {
            dock: DockId::LEFT,
            width: 700.0
        }]
    );
    // dragged to the left edge: collapse
    p.relayout();
    let zero = Point::new(0.0, 400.0);
    assert_eq!(
        p.mouse(moved(zero), zero),
        vec![ShellMsg::DockCollapse { dock: DockId::LEFT }]
    );
    assert_eq!(
        p.mouse(release(), zero),
        vec![ShellMsg::DockDragging {
            dock: DockId::LEFT,
            on: false
        }]
    );
    // the right dock's handle is on its left edge: 1440 - 470 .. +4; dragging left grows it
    let at = Point::new(size.width - dock_widths(size).1 + 2.0, 400.0);
    p.mouse(press(), at);
    let to = Point::new(at.x - 30.0, 400.0);
    assert_eq!(
        p.mouse(moved(to), to),
        vec![ShellMsg::DockResize {
            dock: DockId::RIGHT,
            width: 500.0
        }]
    );
    p.mouse(release(), to);
    // double click collapses
    let at = Point::new(size.width - dock_widths(size).1 + 2.0, 300.0);
    p.mouse(press(), at);
    p.mouse(release(), at);
    assert_eq!(
        p.mouse(press(), at),
        vec![ShellMsg::DockCollapse {
            dock: DockId::RIGHT
        }]
    );
}

#[test]
fn a_dock_tab_is_picked_reordered_and_dragged_out_to_become_a_pane() {
    let size = SIZES[1];
    let d = demo(size);
    let mut p = place(view(&d, size), size);
    // the tab row of the left dock: y between TOP and TOP + 34; "Secrets" is the second tab
    let y = TOP + 17.0;
    let secrets = Point::new(130.0, y);
    let out = p.mouse(press(), secrets);
    assert_eq!(
        out,
        vec![ShellMsg::DockSelect {
            dock: DockId::LEFT,
            index: 1
        }]
    );
    // dragged inside the strip, to the right of "Case file": reordered on release
    let to = Point::new(270.0, y + 2.0);
    p.mouse(moved(to), to);
    let out = p.mouse(release(), to);
    assert_eq!(
        out,
        vec![ShellMsg::DockReorder {
            dock: DockId::LEFT,
            from: 1,
            to: 2
        }]
    );
    // dragged out into the window: the view is dragged, dropped over a pane it becomes one
    p.mouse(press(), secrets);
    let far = Point::new(700.0, 400.0);
    let out = p.mouse(moved(far), far);
    let payload = Payload::View(ViewId("secrets.list".into()));
    assert_eq!(
        out,
        vec![ShellMsg::DragMove {
            payload: payload.clone(),
            pos: far
        }]
    );
    let out = p.mouse(release(), far);
    assert_eq!(out, vec![ShellMsg::DragEnd { payload, pos: far }]);
}

#[test]
fn dragging_a_pane_header_drags_the_pane_but_its_buttons_still_click() {
    let size = SIZES[1];
    let d = demo(size);
    let mut p = place(view(&d, size), size);
    let b = p.bounds_of(&frame_id(PaneId(1)));
    let on_header = Point::new(b.x + b.width * 0.55, b.y + 16.0);
    p.mouse(press(), on_header);
    let to = Point::new(on_header.x + 30.0, on_header.y + 200.0);
    let out = p.mouse(moved(to), to);
    assert_eq!(
        out,
        vec![ShellMsg::DragMove {
            payload: Payload::Pane(PaneId(1)),
            pos: to
        }]
    );
    assert_eq!(
        p.mouse(release(), to),
        vec![ShellMsg::DragEnd {
            payload: Payload::Pane(PaneId(1)),
            pos: to
        }]
    );
    // Escape ends a drag without a drop
    p.mouse(press(), on_header);
    p.mouse(moved(to), to);
    let esc = Event::Keyboard(iced::keyboard::Event::KeyPressed {
        key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
        modified_key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
        physical_key: iced::keyboard::key::Physical::Unidentified(
            iced::keyboard::key::NativeCode::Unidentified,
        ),
        location: iced::keyboard::Location::Standard,
        modifiers: iced::keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    });
    assert_eq!(p.send(esc, Some(to)), vec![ShellMsg::DragCancel]);
}

#[test]
fn a_narrow_header_drops_items_instead_of_overflowing() {
    let size = Size::new(640.0, 480.0);
    let d = demo(size);
    let p = place(view(&d, size), size);
    inside_parent(p.layout(), "narrow");
}

#[test]
fn the_drop_overlay_is_laid_out_over_its_pane() {
    let size = SIZES[1];
    let mut d = demo(size);
    d.drop = Some((PaneId(2), Edge::Right));
    let p = place(view(&d, size), size);
    assert_eq!(p.layout().bounds().size(), size);
    inside_parent(p.layout(), "overlay");
}

/// A stack of three panes (the second shown) in an area of `size`.
fn stack_demo() -> (Demo, Node) {
    let d = demo(SIZES[1]);
    let leaf = |n| Node::Leaf(Leaf::new(PaneId(n), PaneKind("terminal".into())));
    (
        d,
        Node::Stack {
            items: vec![leaf(1), leaf(2), leaf(3)],
            active: 1,
        },
    )
}

fn stack_view<'a>(d: &'a Demo, node: &'a Node) -> Element<'a, ShellMsg> {
    let views = Views {
        t: d.t,
        sink: sink(),
        leaf: Rc::new(move |l| pane(d, l)),
        tab: Rc::new(|n| {
            let Node::Leaf(l) = n else {
                return TabSpec::new("?");
            };
            TabSpec {
                title: format!("shell {}", l.id.0),
                closable: l.id != PaneId(1),
                badge: (l.id == PaneId(3)).then(|| "3".to_owned()),
                payload: Some(Payload::Pane(l.id)),
            }
        }),
        min_size: 80.0,
    };
    container(node_view(&views, node, &[]))
        .padding(PAD)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[test]
fn a_stack_shows_one_item_under_its_tabs_and_tells_clicks_and_moves() {
    let size = Size::new(700.0, 420.0);
    let (d, node) = stack_demo();
    let mut p = place(stack_view(&d, &node), size);
    inside_parent(p.layout(), "stack");
    // only the shown item is built: one frame
    let frames: Vec<_> = p
        .containers()
        .into_iter()
        .filter(|(i, _)| format!("{i:?}").contains("pane-"))
        .collect();
    assert_eq!(frames.len(), 1);
    assert!(
        frames[0].1.y > PAD + 20.0,
        "the tabs are above the pane: {:?}",
        frames[0].1
    );
    let y = PAD + 16.0;
    // the first tab ("shell 1", not closable)
    let out = p.mouse(press(), Point::new(PAD + 30.0, y));
    assert_eq!(
        out,
        vec![ShellMsg::StackSelect {
            path: vec![],
            index: 0
        }]
    );
    p.mouse(release(), Point::new(PAD + 30.0, y));
    // the close button of the shown tab: near its right end; find the tab by its width
    let first = text_width_of("shell 1");
    let second_start = PAD + 4.0 + 2.0 * 10.0 + first + 4.0;
    let second_end = second_start + 20.0 + text_width_of("shell 2") + 4.0 + 16.0;
    let close_at = Point::new(second_end - 5.0 - 8.0, y);
    assert_eq!(
        p.mouse(press(), close_at),
        vec![ShellMsg::StackClose {
            path: vec![],
            index: 1
        }]
    );
    p.mouse(release(), close_at);
    // the second tab dragged out of the strip: the pane is dragged
    let on_tab = Point::new(second_start + 20.0, y);
    p.mouse(press(), on_tab);
    let away = Point::new(300.0, 300.0);
    assert_eq!(
        p.mouse(moved(away), away),
        vec![ShellMsg::DragMove {
            payload: Payload::Pane(PaneId(2)),
            pos: away
        }]
    );
    // back into the strip: the drag is called off, the tab is moved instead
    let back = Point::new(second_end + 120.0, y);
    let out = p.mouse(moved(back), back);
    assert_eq!(out, vec![ShellMsg::DragCancel]);
    assert_eq!(
        p.mouse(release(), back),
        vec![ShellMsg::StackReorder {
            path: vec![],
            from: 1,
            to: 2
        }]
    );
}

fn text_width_of(s: &str) -> f32 {
    fonts();
    super::style::text_width(s, Tokens::dark().font.ui_size, UI_FONT)
}

#[test]
fn many_tabs_in_a_narrow_strip_stay_inside_it() {
    let (d, _) = stack_demo();
    let leaf = |n| Node::Leaf(Leaf::new(PaneId(n), PaneKind("terminal".into())));
    let node = Node::Stack {
        items: (1..=12).map(leaf).collect(),
        active: 9,
    };
    let size = Size::new(360.0, 300.0);
    let mut p = place(stack_view(&d, &node), size);
    inside_parent(p.layout(), "many tabs");
    // the wheel scrolls without telling the app
    let at = Point::new(100.0, PAD + 16.0);
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -2.0 },
    });
    assert!(p.send(wheel, Some(at)).is_empty());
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
    let write = |pixels: Vec<u8>, size: Size, name: &str| {
        let (w, h) = (size.width as u32, size.height as u32);
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        let path = dir.join(format!("{name}.png"));
        let file = std::fs::File::create(&path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        eprintln!("wrote {}", path.display());
    };
    for size in SIZES {
        let d = demo(size);
        let mut p = place(view(&d, size), size);
        write(
            p.pixels(mouse::Cursor::Unavailable),
            size,
            &format!("shell-{}x{}", size.width, size.height),
        );
    }
    let (d, node) = stack_demo();
    let size = Size::new(700.0, 420.0);
    let mut p = place(stack_view(&d, &node), size);
    write(p.pixels(mouse::Cursor::Unavailable), size, "shell-stack");
    // while dragging: the width readout of the right dock, the drop zones over the second
    // pane, the pointer over the divider (hover colour)
    let size = SIZES[1];
    let mut d = demo(size);
    d.dragging_right = true;
    d.drop = Some((PaneId(2), Edge::Right));
    let mut p = place(view(&d, size), size);
    let area = p.bounds_of(&Id::from("center"));
    let g = d.win.geometry(
        d.win.pages[0].id,
        patina_layout::Size {
            width: area.width,
            height: area.height,
        },
    );
    let r = g.dividers[0].rect;
    let hover = Point::new(area.x + 200.0, area.y + r.y + 2.0);
    write(
        p.pixels(mouse::Cursor::Available(hover)),
        size,
        "shell-drag",
    );
}
