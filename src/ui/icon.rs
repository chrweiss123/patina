// SPDX-License-Identifier: GPL-3.0-or-later
//! The line icon set: one stroke style (1.75 units on a 24 grid, round caps and joins),
//! monochrome, tinted by the colour the caller passes (usually a text token).
//!
//! ```ignore
//! ui::icon(Name::Lock, 16.0, look.c.muted)    // 16 design px, multiplied by the interface scale
//! ```
//!
//! Icons are data: a few paths (`M L H V C Q Z`, absolute), circles, rounded rectangles and
//! filled dots on the 24 grid, drawn with the canvas widget (no font, no SVG crate). `Name::ALL`
//! lists them; the gallery test builds each at several sizes and checks that every path parses
//! and stays inside the grid.

use iced::widget::canvas::{self, Canvas, Geometry, LineCap, LineJoin, Path, Program, Stroke};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::theme::dim;

/// Stroke width on the 24 grid.
const STROKE: f32 = 1.75;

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

/// A drawing part on the 24 grid.
#[derive(Clone, Copy, Debug)]
pub enum Part {
    Path(&'static str),
    /// Centre x, y and radius; stroked.
    Circle(f32, f32, f32),
    /// x, y, width, height, corner radius; stroked.
    Rect(f32, f32, f32, f32, f32),
    /// Centre x, y and radius; filled.
    Dot(f32, f32, f32),
}

use Part::{Circle, Dot, Path as P, Rect};

pub fn parts(name: Name) -> &'static [Part] {
    match name {
        Name::Sliders => &[
            P("M6 4V20"),
            P("M12 4V20"),
            P("M18 4V20"),
            P("M3.5 9H8.5"),
            P("M9.5 15H14.5"),
            P("M15.5 7H20.5"),
        ],
        Name::Palette => &[
            P("M12 3C7 3 3 7 3 12C3 17 7 21 12 21C13.5 21 14.5 20 14.5 18.8C14.5 17.5 13.5 17 13.5 15.8C13.5 14.7 14.4 14 15.5 14H17C19.2 14 21 12.4 21 10.2C21 6.1 17 3 12 3Z"),
            Dot(7.5, 11.0, 1.1),
            Dot(10.0, 7.5, 1.1),
            Dot(14.5, 7.5, 1.1),
        ],
        Name::Terminal => &[P("M5 7L10 12L5 17"), P("M13 18H20")],
        Name::Keyboard => &[
            Rect(2.5, 6.0, 19.0, 12.0, 2.5),
            Dot(6.5, 10.0, 0.9),
            Dot(10.0, 10.0, 0.9),
            Dot(13.5, 10.0, 0.9),
            Dot(17.0, 10.0, 0.9),
            P("M7.5 14H16.5"),
        ],
        Name::Server => &[
            Rect(3.5, 4.0, 17.0, 6.5, 1.8),
            Rect(3.5, 13.5, 17.0, 6.5, 1.8),
            Dot(7.0, 7.25, 0.9),
            Dot(7.0, 16.75, 0.9),
        ],
        Name::Links => &[
            P("M10.5 7L12.5 5C14 3.5 16.5 3.5 18 5C19.5 6.5 19.5 9 18 10.5L16 12.5"),
            P("M13.5 17L11.5 19C10 20.5 7.5 20.5 6 19C4.5 17.5 4.5 15 6 13.5L8 11.5"),
            P("M9.5 14.5L14.5 9.5"),
        ],
        Name::Grid => &[
            Rect(4.0, 4.0, 6.5, 6.5, 1.5),
            Rect(13.5, 4.0, 6.5, 6.5, 1.5),
            Rect(4.0, 13.5, 6.5, 6.5, 1.5),
            Rect(13.5, 13.5, 6.5, 6.5, 1.5),
        ],
        Name::Sparkles => &[
            P("M10 4C10.6 8.6 11.4 9.4 16 10C11.4 10.6 10.6 11.4 10 16C9.4 11.4 8.6 10.6 4 10C8.6 9.4 9.4 8.6 10 4Z"),
            P("M18 14C18.3 16.2 18.8 16.7 21 17C18.8 17.3 18.3 17.8 18 20C17.7 17.8 17.2 17.3 15 17C17.2 16.7 17.7 16.2 18 14Z"),
        ],
        Name::Shield => &[P(
            "M12 3L19.5 6V11.5C19.5 16 16.3 19.5 12 21C7.7 19.5 4.5 16 4.5 11.5V6Z",
        )],
        Name::Share => &[
            Circle(6.0, 12.0, 2.5),
            Circle(18.0, 6.0, 2.5),
            Circle(18.0, 18.0, 2.5),
            P("M8.2 10.8L15.8 7.2"),
            P("M8.2 13.2L15.8 16.8"),
        ],
        Name::Plug => &[
            P("M9 3V8"),
            P("M15 3V8"),
            P("M6 8H18V12C18 15.3 15.3 18 12 18C8.7 18 6 15.3 6 12Z"),
            P("M12 18V21"),
        ],
        Name::Gear => &[
            Circle(12.0, 12.0, 3.6),
            P("M12 3V5.7"),
            P("M12 18.3V21"),
            P("M3 12H5.7"),
            P("M18.3 12H21"),
            P("M16.5 7.5L18.4 5.6"),
            P("M7.5 7.5L5.6 5.6"),
            P("M16.5 16.5L18.4 18.4"),
            P("M7.5 16.5L5.6 18.4"),
        ],
        Name::Search => &[Circle(10.5, 10.5, 6.5), P("M15.5 15.5L20 20")],
        Name::Close => &[P("M6 6L18 18"), P("M18 6L6 18")],
        Name::Check => &[P("M5 12.5L10 17.5L19 7")],
        Name::Lock => &[
            Rect(5.0, 10.5, 14.0, 10.0, 2.0),
            P("M8 10.5V8C8 5.8 9.8 4 12 4C14.2 4 16 5.8 16 8V10.5"),
            Dot(12.0, 15.5, 1.2),
        ],
        Name::Unlock => &[
            Rect(5.0, 10.5, 14.0, 10.0, 2.0),
            P("M8 10.5V8C8 5.8 9.8 4 12 4C13.9 4 15.5 5.2 15.9 7"),
            Dot(12.0, 15.5, 1.2),
        ],
        Name::Eye => &[
            P("M2.5 12C5 7.5 8.3 5.5 12 5.5C15.7 5.5 19 7.5 21.5 12C19 16.5 15.7 18.5 12 18.5C8.3 18.5 5 16.5 2.5 12Z"),
            Circle(12.0, 12.0, 3.0),
        ],
        Name::EyeOff => &[
            P("M2.5 12C5 7.5 8.3 5.5 12 5.5C15.7 5.5 19 7.5 21.5 12C19 16.5 15.7 18.5 12 18.5C8.3 18.5 5 16.5 2.5 12Z"),
            Circle(12.0, 12.0, 3.0),
            P("M4 4L20 20"),
        ],
        Name::More => &[Dot(6.0, 12.0, 1.6), Dot(12.0, 12.0, 1.6), Dot(18.0, 12.0, 1.6)],
        Name::Plus => &[P("M12 5V19"), P("M5 12H19")],
        Name::Trash => &[
            P("M4 7H20"),
            P("M9 7V4.5H15V7"),
            P("M6 7L7 20H17L18 7"),
            P("M10 11V16"),
            P("M14 11V16"),
        ],
        Name::Copy => &[Rect(9.0, 9.0, 11.0, 11.0, 2.0), P("M5 15V7C5 5.3 6.3 4 8 4H15")],
        Name::Info => &[Circle(12.0, 12.0, 9.0), P("M12 11V16.5"), Dot(12.0, 7.8, 1.0)],
        Name::Warning => &[
            P("M12 3.5L21.5 20H2.5Z"),
            P("M12 10V14.5"),
            Dot(12.0, 17.3, 1.0),
        ],
        Name::Error => &[Circle(12.0, 12.0, 9.0), P("M9 9L15 15"), P("M15 9L9 15")],
        Name::ChevronLeft => &[P("M15 5L8 12L15 19")],
        Name::ChevronRight => &[P("M9 5L16 12L9 19")],
        Name::ChevronDown => &[P("M5 9L12 16L19 9")],
        Name::ChevronUp => &[P("M5 15L12 8L19 15")],
        Name::Key => &[
            Circle(8.0, 15.0, 4.5),
            P("M11.2 11.8L20 3"),
            P("M16.5 6.5L19 9"),
        ],
        Name::Clock => &[Circle(12.0, 12.0, 9.0), P("M12 7V12L15.5 14")],
        Name::History => &[
            P("M4 12C4 7.6 7.6 4 12 4C16.4 4 20 7.6 20 12C20 16.4 16.4 20 12 20C9.6 20 7.5 19 6 17.3"),
            P("M4 7V12H9"),
            P("M12 8V12L15 14"),
        ],
        Name::Stop => &[
            P("M8.5 3H15.5L21 8.5V15.5L15.5 21H8.5L3 15.5V8.5Z"),
            Rect(9.0, 9.0, 6.0, 6.0, 1.0),
        ],
        Name::Folder => &[P(
            "M3 7C3 5.9 3.9 5 5 5H9.5L12 7.5H19C20.1 7.5 21 8.4 21 9.5V17C21 18.1 20.1 19 19 19H5C3.9 19 3 18.1 3 17Z",
        )],
        Name::Download => &[P("M12 4V15"), P("M7 10.5L12 15.5L17 10.5"), P("M5 20H19")],
        Name::Refresh => &[
            P("M20 12C20 7.6 16.4 4 12 4C9.2 4 6.8 5.4 5.3 7.5"),
            P("M5 4V8H9"),
            P("M4 12C4 16.4 7.6 20 12 20C14.8 20 17.2 18.6 18.7 16.5"),
            P("M19 20V16H15"),
        ],
        Name::Pencil => &[
            P("M4 20L5 15.5L15.5 5C16.3 4.2 17.7 4.2 18.5 5L19 5.5C19.8 6.3 19.8 7.7 19 8.5L8.5 19Z"),
            P("M13.5 7L17 10.5"),
        ],
        Name::Link => &[
            P("M13 4H20V11"),
            P("M20 4L11 13"),
            P("M18 14V18C18 19.1 17.1 20 16 20H6C4.9 20 4 19.1 4 18V8C4 6.9 4.9 6 6 6H10"),
        ],
        Name::UsbKey => &[
            Rect(9.0, 2.5, 6.0, 5.0, 0.8),
            Rect(7.0, 7.5, 10.0, 14.0, 2.0),
            Dot(10.6, 5.0, 0.6),
            Dot(13.4, 5.0, 0.6),
            Dot(12.0, 16.0, 1.3),
        ],
        Name::Grip => &[P("M20 9L9 20"), P("M20 14L14 20"), P("M20 19L19 20")],
    }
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

/// Parses `M L H V C Q Z` (absolute, numbers separated by space or comma, no exponents).
pub fn parse(d: &str) -> Result<Vec<Cmd>, String> {
    let mut out = Vec::new();
    let mut cur = (0.0f32, 0.0f32);
    let mut chars = d.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() || c == ',' {
            continue;
        }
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
                if c.is_ascii_digit() || c == '.' || (c == '-' && num.is_empty()) {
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
        cur = match *out.last().unwrap_or(&Cmd::Close) {
            Cmd::Move(x, y) | Cmd::Line(x, y) => (x, y),
            Cmd::Cubic(v) => (v[4], v[5]),
            Cmd::Quad(v) => (v[2], v[3]),
            Cmd::Close => cur,
        };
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
        let k = side / 24.0;
        let (left, top) = ((bounds.width - side) / 2.0, (bounds.height - side) / 2.0);
        let p = |x: f32, y: f32| Point::new(left + x * k, top + y * k);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let stroke = Stroke::default()
            .with_width((STROKE * k).max(1.25))
            .with_color(self.color)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);
        for part in parts(self.name) {
            match *part {
                Part::Path(d) => {
                    let cmds = parse(d).unwrap_or_default();
                    let path = Path::new(|b| {
                        for cmd in &cmds {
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
                    frame.stroke(&path, stroke);
                }
                Part::Circle(x, y, r) => frame.stroke(&Path::circle(p(x, y), r * k), stroke),
                Part::Rect(x, y, w, h, r) => frame.stroke(
                    &Path::rounded_rectangle(p(x, y), Size::new(w * k, h * k), (r * k).into()),
                    stroke,
                ),
                Part::Dot(x, y, r) => frame.fill(&Path::circle(p(x, y), r * k), self.color),
            }
        }
        vec![frame.into_geometry()]
    }
}

/// A square icon of `size` design px (multiplied by the interface scale) in `color`.
pub fn icon<'a, M: 'a>(name: Name, size: f32, color: Color) -> Element<'a, M> {
    let side = dim::scaled(size);
    Canvas::new(Drawing { name, color })
        .width(Length::Fixed(side))
        .height(Length::Fixed(side))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses_and_stays_on_the_grid() {
        let on = |v: f32| (0.0..=24.0).contains(&v);
        for name in Name::ALL {
            let parts = parts(name);
            assert!(!parts.is_empty(), "{name:?}");
            for part in parts {
                match *part {
                    Part::Path(d) => {
                        let cmds = parse(d).unwrap_or_else(|e| panic!("{name:?}: {e}"));
                        assert!(!cmds.is_empty(), "{name:?}");
                        for cmd in cmds {
                            let all: Vec<f32> = match cmd {
                                Cmd::Move(x, y) | Cmd::Line(x, y) => vec![x, y],
                                Cmd::Cubic(v) => v.to_vec(),
                                Cmd::Quad(v) => v.to_vec(),
                                Cmd::Close => vec![],
                            };
                            assert!(all.iter().all(|v| on(*v)), "{name:?}: {d}");
                        }
                    }
                    Part::Circle(x, y, r) | Part::Dot(x, y, r) => {
                        assert!(on(x - r) && on(x + r) && on(y - r) && on(y + r), "{name:?}");
                    }
                    Part::Rect(x, y, w, h, r) => {
                        assert!(
                            on(x) && on(y) && on(x + w) && on(y + h) && r * 2.0 <= w.min(h),
                            "{name:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_list_names_every_icon_once() {
        let mut seen: Vec<Name> = Name::ALL.to_vec();
        seen.sort_by_key(|n| format!("{n:?}"));
        seen.dedup();
        assert_eq!(seen.len(), 41);
    }

    #[test]
    fn the_parser_reads_h_v_and_rejects_nonsense() {
        assert_eq!(
            parse("M1 2H5V7Z").unwrap(),
            vec![
                Cmd::Move(1.0, 2.0),
                Cmd::Line(5.0, 2.0),
                Cmd::Line(5.0, 7.0),
                Cmd::Close
            ]
        );
        assert!(parse("M1").is_err());
        assert!(parse("X1 2").is_err());
        assert!(parse("M1 2 L-3.5,4").is_ok());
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
