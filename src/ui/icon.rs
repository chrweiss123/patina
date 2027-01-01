// SPDX-License-Identifier: GPL-3.0-or-later
//! The line icon set: Hugeicons Free (MIT, `assets/icons/hugeicons/`, with its licence),
//! monochrome, tinted by the colour the caller passes (usually a text token; the accent for an
//! active item).
//!
//! ```ignore
//! ui::icon(Name::Lock, 16.0, look.c.muted)    // 16 design px, multiplied by the interface scale
//! ```
//!
//! Each icon is an SVG file built into the program and read once, on its first use: paths
//! (`M L H V C Q Z`, absolute) and circles on the 24 grid, stroked, drawn with the canvas widget
//! (no font, no SVG crate). `ci/hugeicons_svg.py` writes the files from the Hugeicons package;
//! the glyphs of `crate::icons` are drawn from the same files with [`stroke`].
//! `Name::ALL` lists the icons; the gallery test reads each one, checks that it stays inside the
//! grid and builds it at several sizes.

use std::sync::OnceLock;

use iced::widget::canvas::{self, Canvas, Geometry, LineCap, LineJoin, Path, Program, Stroke};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::theme::dim;

/// Stroke width on the 24 grid (every Hugeicons file says so; the test checks it).
const STROKE: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Name {
    /// Settings: general.
    Sliders,
    /// Settings: appearance.
    Palette,
    Terminal,
    Keyboard,
    /// Hosts.
    Server,
    /// Connections (a chain).
    Links,
    /// Modules.
    Grid,
    /// AI.
    Sparkles,
    Shield,
    /// Relay and sharing.
    Share,
    Plug,
    /// Advanced.
    Gear,
    Search,
    Close,
    Check,
    Lock,
    Unlock,
    Eye,
    EyeOff,
    /// Three dots: a row's menu.
    More,
    Plus,
    Trash,
    Copy,
    Info,
    Warning,
    Error,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    Key,
    Clock,
    History,
    /// The panic button: an octagon with a stop square.
    Stop,
    Folder,
    Download,
    Refresh,
    Pencil,
    /// An external link: open in the browser.
    Link,
    /// A hardware security key.
    UsbKey,
    /// The resize grip in the corner of a window.
    Grip,
}

impl Name {
    pub const ALL: [Name; 41] = [
        Name::Sliders,
        Name::Palette,
        Name::Terminal,
        Name::Keyboard,
        Name::Server,
        Name::Links,
        Name::Grid,
        Name::Sparkles,
        Name::Shield,
        Name::Share,
        Name::Plug,
        Name::Gear,
        Name::Search,
        Name::Close,
        Name::Check,
        Name::Lock,
        Name::Unlock,
        Name::Eye,
        Name::EyeOff,
        Name::More,
        Name::Plus,
        Name::Trash,
        Name::Copy,
        Name::Info,
        Name::Warning,
        Name::Error,
        Name::ChevronLeft,
        Name::ChevronRight,
        Name::ChevronDown,
        Name::ChevronUp,
        Name::Key,
        Name::Clock,
        Name::History,
        Name::Stop,
        Name::Folder,
        Name::Download,
        Name::Refresh,
        Name::Pencil,
        Name::Link,
        Name::UsbKey,
        Name::Grip,
    ];
}

/// The SVG file of an icon.
fn source(name: Name) -> &'static str {
    macro_rules! file {
        ($f:literal) => {
            include_str!(concat!("../../assets/icons/hugeicons/", $f))
        };
    }
    match name {
        Name::Sliders => file!("sliders-vertical.svg"),
        Name::Palette => file!("paint-board.svg"),
        Name::Terminal => file!("command-line.svg"),
        Name::Keyboard => file!("keyboard.svg"),
        Name::Server => file!("server-stack01.svg"),
        Name::Links => file!("link01.svg"),
        Name::Grid => file!("dashboard-square01.svg"),
        Name::Sparkles => file!("sparkles.svg"),
        Name::Shield => file!("shield01.svg"),
        Name::Share => file!("share08.svg"),
        Name::Plug => file!("plug01.svg"),
        Name::Gear => file!("settings02.svg"),
        Name::Search => file!("search01.svg"),
        Name::Close => file!("cancel01.svg"),
        Name::Check => file!("tick02.svg"),
        Name::Lock => file!("square-lock02.svg"),
        Name::Unlock => file!("square-unlock02.svg"),
        Name::Eye => file!("view.svg"),
        Name::EyeOff => file!("view-off-slash.svg"),
        Name::More => file!("more-horizontal.svg"),
        Name::Plus => file!("plus-sign.svg"),
        Name::Trash => file!("delete02.svg"),
        Name::Copy => file!("copy01.svg"),
        Name::Info => file!("information-circle.svg"),
        Name::Warning => file!("alert02.svg"),
        Name::Error => file!("alert-circle.svg"),
        Name::ChevronLeft => file!("arrow-left01.svg"),
        Name::ChevronRight => file!("arrow-right01.svg"),
        Name::ChevronDown => file!("arrow-down01.svg"),
        Name::ChevronUp => file!("arrow-up01.svg"),
        Name::Key => file!("key01.svg"),
        Name::Clock => file!("clock01.svg"),
        Name::History => file!("history.svg"),
        Name::Stop => file!("octagon-x.svg"),
        Name::Folder => file!("folder01.svg"),
        Name::Download => file!("download04.svg"),
        Name::Refresh => file!("refresh.svg"),
        Name::Pencil => file!("pencil-edit02.svg"),
        Name::Link => file!("link-square02.svg"),
        Name::UsbKey => file!("usb-memory01.svg"),
        // Not an icon of the set: the three strokes in the corner of a window.
        Name::Grip => GRIP,
    }
}

const GRIP: &str = r#"<svg viewBox="0 0 24 24" stroke-width="1.5">
  <path d="M20 9L9 20M20 14L14 20M20 19L19 20" stroke-linecap="round"/>
</svg>"#;

/// A stroked shape of an icon on the 24 grid.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Path {
        cmds: Vec<Cmd>,
        cap: Cap,
        join: Join,
    },
    /// Centre x, y and radius.
    Circle(f32, f32, f32),
}

/// The end of an open stroke (`stroke-linecap`; SVG's default is `Butt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

/// A corner of a stroke (`stroke-linejoin`; SVG's default is `Miter`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    Miter,
    Round,
    Bevel,
}

/// One drawing command of a parsed path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Cubic([f32; 6]),
    Quad([f32; 4]),
    Close,
}

/// The shapes of an icon, read from its file on first use.
pub fn shapes(name: Name) -> &'static [Shape] {
    static READ: [OnceLock<Vec<Shape>>; Name::ALL.len()] = [const { OnceLock::new() }; 41];
    let at = Name::ALL.iter().position(|n| *n == name).unwrap_or(0);
    // A file that does not read is a bug the gallery test finds; the app then draws nothing.
    READ[at].get_or_init(|| read(source(name)).unwrap_or_default())
}

/// Reads the `<path>` and `<circle>` elements of an icon file and its stroke width.
pub fn read(svg: &str) -> Result<Vec<Shape>, String> {
    let width = attr(svg.split('>').next().unwrap_or(""), "stroke-width");
    if width.is_some_and(|w| w.parse::<f32>().ok() != Some(STROKE)) {
        return Err(format!("stroke width {width:?} is not {STROKE}"));
    }
    let mut out = Vec::new();
    for element in svg.split('<').skip(1) {
        let tag: String = element
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect();
        let number = |key: &str| {
            attr(element, key)
                .and_then(|v| v.parse::<f32>().ok())
                .ok_or_else(|| format!("{tag} without a number {key}"))
        };
        match tag.as_str() {
            "path" => out.push(Shape::Path {
                cmds: parse(attr(element, "d").ok_or("path without d")?)?,
                cap: match attr(element, "stroke-linecap") {
                    Some("round") => Cap::Round,
                    Some("square") => Cap::Square,
                    _ => Cap::Butt,
                },
                join: match attr(element, "stroke-linejoin") {
                    Some("round") => Join::Round,
                    Some("bevel") => Join::Bevel,
                    _ => Join::Miter,
                },
            }),
            "circle" => out.push(Shape::Circle(number("cx")?, number("cy")?, number("r")?)),
            "svg" | "" => {}
            other => return Err(format!("element {other} is not drawn")),
        }
    }
    if out.is_empty() {
        return Err("no shapes".into());
    }
    Ok(out)
}

/// The value of attribute `key` in the text of one element (`key="value"`).
fn attr<'a>(element: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = element;
    while let Some(at) = rest.find(key) {
        let before = rest[..at].chars().last();
        let after = &rest[at + key.len()..];
        if before.is_some_and(char::is_whitespace) && after.starts_with("=\"") {
            return after[2..].split('"').next();
        }
        rest = after;
    }
    None
}

/// Parses `M L H V C Q Z` (absolute; numbers separated by space, comma or a sign, no
/// exponents). Numbers after a command's own repeat it, those after `M` are lines (as in SVG).
pub fn parse(d: &str) -> Result<Vec<Cmd>, String> {
    let mut out = Vec::new();
    let (mut cur, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    let mut chars = d.chars().peekable();
    let mut last: Option<char> = None;
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace() || *c == ',') {
            chars.next();
        }
        let Some(&c) = chars.peek() else { break };
        let c = if c.is_ascii_alphabetic() {
            chars.next();
            c
        } else {
            match last {
                Some('M') => 'L',
                Some(l) if l != 'Z' => l,
                _ => return Err(format!("a number without a command in {d:?}")),
            }
        };
        let want = match c {
            'M' | 'L' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'Q' => 4,
            'Z' => 0,
            other => return Err(format!("unknown command {other:?}")),
        };
        let mut n = Vec::with_capacity(want);
        while n.len() < want {
            while chars.peek().is_some_and(|c| c.is_whitespace() || *c == ',') {
                chars.next();
            }
            let mut num = String::new();
            while let Some(&c) = chars.peek() {
                let dot_again = c == '.' && num.contains('.');
                if (c.is_ascii_digit() || c == '.' || (c == '-' && num.is_empty())) && !dot_again {
                    num.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            n.push(
                num.parse::<f32>()
                    .map_err(|_| format!("bad number {num:?} in {d:?}"))?,
            );
        }
        out.push(match c {
            'M' => Cmd::Move(n[0], n[1]),
            'L' => Cmd::Line(n[0], n[1]),
            'H' => Cmd::Line(n[0], cur.1),
            'V' => Cmd::Line(cur.0, n[0]),
            'C' => Cmd::Cubic([n[0], n[1], n[2], n[3], n[4], n[5]]),
            'Q' => Cmd::Quad([n[0], n[1], n[2], n[3]]),
            _ => Cmd::Close,
        });
        cur = match out[out.len() - 1] {
            Cmd::Move(x, y) => {
                start = (x, y);
                (x, y)
            }
            Cmd::Line(x, y) => (x, y),
            Cmd::Cubic(v) => (v[4], v[5]),
            Cmd::Quad(v) => (v[2], v[3]),
            Cmd::Close => start,
        };
        last = Some(c);
    }
    Ok(out)
}

struct Drawing {
    name: Name,
    color: Color,
}

impl<M> Program<M> for Drawing {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let side = bounds.width.min(bounds.height);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        stroke(
            &mut frame,
            shapes(self.name),
            bounds.size(),
            side,
            self.color,
        );
        vec![frame.into_geometry()]
    }
}

/// Draws an icon of `side` px centred in `bounds`, for widgets that draw themselves.
pub fn draw(renderer: &mut Renderer, name: Name, bounds: Rectangle, side: f32, color: Color) {
    use iced::advanced::graphics::geometry::Renderer as _;
    use iced::advanced::Renderer as _;
    let mut frame = canvas::Frame::new(renderer, bounds.size());
    stroke(&mut frame, shapes(name), bounds.size(), side, color);
    let geometry = frame.into_geometry();
    renderer.with_translation(iced::Vector::new(bounds.x, bounds.y), |renderer| {
        renderer.draw_geometry(geometry);
    });
}

/// Strokes `shapes` as a square icon of `side` px centred in an area of `area`.
pub fn stroke(frame: &mut canvas::Frame, shapes: &[Shape], area: Size, side: f32, color: Color) {
    let k = side / 24.0;
    let (left, top) = ((area.width - side) / 2.0, (area.height - side) / 2.0);
    let p = |x: f32, y: f32| Point::new(left + x * k, top + y * k);
    // Never thinner than 1.25 px: at 16 px a stroke of 1.5 units would be 1 px and blur.
    let stroke = Stroke::default()
        .with_width((STROKE * k).max(1.25))
        .with_color(color);
    for shape in shapes {
        match shape {
            Shape::Path { cmds, cap, join } => {
                let path = Path::new(|b| {
                    for cmd in cmds {
                        match *cmd {
                            Cmd::Move(x, y) => b.move_to(p(x, y)),
                            Cmd::Line(x, y) => b.line_to(p(x, y)),
                            Cmd::Cubic(v) => {
                                b.bezier_curve_to(p(v[0], v[1]), p(v[2], v[3]), p(v[4], v[5]));
                            }
                            Cmd::Quad(v) => b.quadratic_curve_to(p(v[0], v[1]), p(v[2], v[3])),
                            Cmd::Close => b.close(),
                        }
                    }
                });
                let cap = match cap {
                    Cap::Butt => LineCap::Butt,
                    Cap::Round => LineCap::Round,
                    Cap::Square => LineCap::Square,
                };
                let join = match join {
                    Join::Miter => LineJoin::Miter,
                    Join::Round => LineJoin::Round,
                    Join::Bevel => LineJoin::Bevel,
                };
                frame.stroke(&path, stroke.with_line_cap(cap).with_line_join(join));
            }
            Shape::Circle(x, y, r) => frame.stroke(&Path::circle(p(*x, *y), r * k), stroke),
        }
    }
}

/// A square icon of `size` design px (multiplied by the interface scale) in `color`.
pub fn icon<'a, M: 'a>(name: Name, size: f32, color: Color) -> Element<'a, M> {
    sized(name, dim::scaled(size), color)
}

/// A square icon of `side` px as given (already scaled: next to text sized in real px).
pub fn sized<'a, M: 'a>(name: Name, side: f32, color: Color) -> Element<'a, M> {
    Canvas::new(Drawing { name, color })
        .width(Length::Fixed(side))
        .height(Length::Fixed(side))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_reads_and_stays_on_the_grid() {
        let on = |v: f32| (0.0..=24.0).contains(&v);
        for name in Name::ALL {
            let shapes = read(source(name)).unwrap_or_else(|e| panic!("{name:?}: {e}"));
            assert_eq!(super::shapes(name), &shapes[..], "{name:?}");
            for shape in shapes {
                match shape {
                    Shape::Path { cmds, .. } => {
                        assert!(matches!(cmds.first(), Some(Cmd::Move(..))), "{name:?}");
                        for cmd in cmds {
                            let all: Vec<f32> = match cmd {
                                Cmd::Move(x, y) | Cmd::Line(x, y) => vec![x, y],
                                Cmd::Cubic(v) => v.to_vec(),
                                Cmd::Quad(v) => v.to_vec(),
                                Cmd::Close => vec![],
                            };
                            assert!(all.iter().all(|v| on(*v)), "{name:?}: {cmd:?}");
                        }
                    }
                    Shape::Circle(x, y, r) => {
                        assert!(on(x - r) && on(x + r) && on(y - r) && on(y + r), "{name:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_file_of_the_set_is_used_and_carries_the_licence() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons/hugeicons");
        let licence = std::fs::read_to_string(dir.join("LICENSE.md")).expect("licence");
        assert!(licence.contains("MIT License") && licence.contains("Hugeicons"));
        let glyphs = crate::icons::Glyph::ALL
            .iter()
            .map(|g| crate::icons::source(*g));
        let used: Vec<&str> = Name::ALL.iter().map(|n| source(*n)).chain(glyphs).collect();
        for entry in std::fs::read_dir(&dir).expect("folder") {
            let path = entry.expect("entry").path();
            if path.extension().is_some_and(|e| e == "svg") {
                let text = std::fs::read_to_string(&path).expect("file");
                assert!(
                    used.contains(&text.as_str()),
                    "{} is not used",
                    path.display()
                );
            }
        }
    }

    #[test]
    fn the_list_names_every_icon_once() {
        let mut seen: Vec<Name> = Name::ALL.to_vec();
        seen.sort_by_key(|n| format!("{n:?}"));
        seen.dedup();
        assert_eq!(seen.len(), Name::ALL.len());
    }

    #[test]
    fn the_parser_reads_repeats_h_v_and_rejects_nonsense() {
        assert_eq!(
            parse("M1 2H5V7Z").unwrap(),
            vec![
                Cmd::Move(1.0, 2.0),
                Cmd::Line(5.0, 2.0),
                Cmd::Line(5.0, 7.0),
                Cmd::Close
            ]
        );
        // Numbers after M are lines, after L more lines; a sign or a second dot starts a number.
        assert_eq!(
            parse("M1 2 3 4L5-6.5.5 7").unwrap(),
            vec![
                Cmd::Move(1.0, 2.0),
                Cmd::Line(3.0, 4.0),
                Cmd::Line(5.0, -6.5),
                Cmd::Line(0.5, 7.0),
            ]
        );
        assert!(parse("M1").is_err());
        assert!(parse("X1 2").is_err());
        assert!(parse("1 2").is_err());
        assert!(parse("M1 2ZL3").is_err());
        assert!(parse("M1 2 L-3.5,4").is_ok());
    }

    #[test]
    fn the_reader_takes_paths_and_circles_and_refuses_the_rest() {
        let ok = r#"<svg stroke-width="1.5"><path d="M1 1L2 2" stroke-linecap="round"/><circle cx="12" cy="12" r="3"/></svg>"#;
        let shapes = read(ok).unwrap();
        assert_eq!(shapes.len(), 2);
        assert!(matches!(
            shapes[0],
            Shape::Path {
                cap: Cap::Round,
                join: Join::Miter,
                ..
            }
        ));
        assert!(read(r#"<svg stroke-width="2"><path d="M1 1L2 2"/></svg>"#).is_err());
        assert!(read(r#"<svg><rect x="1" y="1" width="2" height="2"/></svg>"#).is_err());
        assert!(read(r#"<svg><circle cx="1" r="2"/></svg>"#).is_err());
        assert!(read("<svg></svg>").is_err());
        // An attribute is found by its whole name (`d` is not the end of `id`).
        assert!(read(r#"<svg><path id="x"/></svg>"#).is_err());
    }

    #[test]
    fn icons_build_at_every_scale() {
        for scale in [70, 200] {
            dim::with_ui_scale(scale, || {
                for name in Name::ALL {
                    let _: Element<'_, ()> = icon(name, 16.0, Color::BLACK);
                }
            });
        }
    }
}
