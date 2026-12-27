// SPDX-License-Identifier: GPL-3.0-or-later
//! Line icons drawn by hand (independent of system fonts) after the design's
//! 24-unit icons: header and window buttons, menu entries, list marks.

use crate::theme::dim;
use iced::widget::canvas::{self, Canvas, Geometry, LineCap, LineJoin, Path, Program, Stroke};
use iced::{Color, Element, Point, Radians, Rectangle, Renderer, Size, Theme};

/// The icon set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Plus,
    Search,
    Gear,
    Broadcast,
    Minimize,
    Maximize,
    Restore,
    Close,
    /// The small x on a tab.
    TabClose,
    Copy,
    Paste,
    SelectAll,
    SplitBeside,
    SplitBelow,
    Pencil,
    /// A list with bullets (host lists).
    List,
    ChevronUp,
    ChevronDown,
    Check,
    Warning,
    /// Settings pages: general (clock), appearance (palette), terminal (prompt),
    /// shortcuts (keyboard), hosts (server).
    Clock,
    Palette,
    Prompt,
    Keyboard,
    Server,
    /// Snippets: angle brackets with a slash.
    Snippet,
    /// A four-pointed star: the extras.
    Sparkle,
    /// A padlock: a protected tab.
    Lock,
    /// A pushpin: pinning a tab.
    Pin,
    /// A bell: the bell rang in a tab in the background.
    Bell,
    /// Performance meter: a chip (CPU), a memory module, a half dial (load, pressure, the
    /// settings page), arrows (received, sent), a shield (VPN), a disk, a thermometer, a fan,
    /// a graphics card, a battery, a bolt (charging), an hourglass (uptime), swap arrows.
    Cpu,
    Memory,
    Gauge,
    ArrowDown,
    ArrowUp,
    Shield,
    Disk,
    Thermometer,
    Fan,
    Gpu,
    Battery,
    Bolt,
    Hourglass,
    Swap,
    /// Trigger → action (the Rules page, "Create rule from this block").
    Rule,
    /// A pipe with an arrow through it: SSH tunnels.
    Tunnel,
    /// An eye: presentation mode.
    Eye,
    /// A screen and a phone: remote access, paired devices.
    Devices,
}

impl Glyph {
    /// Icon size in design px (before the interface scale) and stroke width in 24-unit design coordinates.
    pub fn spec(self) -> (f32, f32) {
        match self {
            Glyph::Plus => (15.0, 2.0),
            Glyph::Search | Glyph::Gear | Glyph::Broadcast | Glyph::Eye | Glyph::Devices => {
                (17.0, 2.0)
            }
            Glyph::Minimize | Glyph::Maximize | Glyph::Restore | Glyph::Close => (11.0, 2.4),
            Glyph::TabClose => (12.0, 2.2),
            Glyph::Copy
            | Glyph::Paste
            | Glyph::SelectAll
            | Glyph::SplitBeside
            | Glyph::SplitBelow
            | Glyph::Pencil
            | Glyph::List => (15.0, 2.0),
            Glyph::ChevronUp | Glyph::ChevronDown => (15.0, 2.2),
            Glyph::Check => (12.0, 3.0),
            Glyph::Warning => (20.0, 2.0),
            Glyph::Clock
            | Glyph::Palette
            | Glyph::Prompt
            | Glyph::Keyboard
            | Glyph::Server
            | Glyph::Snippet
            | Glyph::Sparkle
            | Glyph::Rule
            | Glyph::Tunnel => (16.0, 2.0),
            Glyph::Lock | Glyph::Pin | Glyph::Bell => (15.0, 2.0),
            Glyph::Cpu
            | Glyph::Memory
            | Glyph::Gauge
            | Glyph::ArrowDown
            | Glyph::ArrowUp
            | Glyph::Shield
            | Glyph::Disk
            | Glyph::Thermometer
            | Glyph::Fan
            | Glyph::Gpu
            | Glyph::Battery
            | Glyph::Bolt
            | Glyph::Hourglass
            | Glyph::Swap => (14.0, 2.0),
        }
    }
}

pub struct GlyphProgram {
    glyph: Glyph,
    color: Color,
    /// Icon size in (already scaled) px; `None`: the glyph's own, scaled.
    icon: Option<f32>,
}

impl<M> Program<M> for GlyphProgram {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let (default_icon, units) = self.glyph.spec();
        let icon = self.icon.unwrap_or_else(|| dim::scaled(default_icon));
        let k = icon / 24.0;
        let (left, top) = ((bounds.width - icon) / 2.0, (bounds.height - icon) / 2.0);
        let p = |x: f32, y: f32| Point::new(left + x * k, top + y * k);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let stroke = Stroke::default()
            .with_width(units * k)
            .with_color(self.color)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);
        let line = |frame: &mut canvas::Frame, a: (f32, f32), b: (f32, f32)| {
            frame.stroke(&Path::line(p(a.0, a.1), p(b.0, b.1)), stroke);
        };
        // An arc of the circle around (12, 12), angles in degrees (y points down).
        let arc = |frame: &mut canvas::Frame, radius: f32, from: f32, to: f32| {
            let arc = canvas::path::Arc {
                center: p(12.0, 12.0),
                radius: radius * k,
                start_angle: Radians(from.to_radians()),
                end_angle: Radians(to.to_radians()),
            };
            frame.stroke(&Path::new(|b| b.arc(arc)), stroke);
        };
        match self.glyph {
            Glyph::Plus => {
                line(&mut frame, (12.0, 5.0), (12.0, 19.0));
                line(&mut frame, (5.0, 12.0), (19.0, 12.0));
            }
            Glyph::Search => {
                frame.stroke(&Path::circle(p(11.0, 11.0), 6.5 * k), stroke);
                line(&mut frame, (16.0, 16.0), (20.0, 20.0));
            }
            Glyph::Gear => {
                // Eight teeth around a ring, with the hub in the middle.
                let at = |radius: f32, degrees: f32| {
                    let (sin, cos) = degrees.to_radians().sin_cos();
                    p(12.0 + radius * cos, 12.0 + radius * sin)
                };
                let outline = Path::new(|b| {
                    for tooth in 0..8 {
                        let centre = tooth as f32 * 45.0;
                        let points = [
                            (7.3, centre - 17.0),
                            (9.6, centre - 10.0),
                            (9.6, centre + 10.0),
                            (7.3, centre + 17.0),
                        ];
                        for (i, (radius, degrees)) in points.into_iter().enumerate() {
                            if tooth == 0 && i == 0 {
                                b.move_to(at(radius, degrees));
                            } else {
                                b.line_to(at(radius, degrees));
                            }
                        }
                    }
                    b.close();
                });
                frame.stroke(&outline, stroke);
                frame.stroke(&Path::circle(p(12.0, 12.0), 3.0 * k), stroke);
            }
            Glyph::Broadcast => {
                frame.stroke(&Path::circle(p(12.0, 12.0), 2.0 * k), stroke);
                for radius in [6.0, 10.0] {
                    arc(&mut frame, radius, -45.0, 45.0);
                    arc(&mut frame, radius, 135.0, 225.0);
                }
            }
            Glyph::Eye => {
                let lid = Path::new(|b| {
                    b.move_to(p(2.5, 12.0));
                    b.quadratic_curve_to(p(12.0, 2.5), p(21.5, 12.0));
                    b.quadratic_curve_to(p(12.0, 21.5), p(2.5, 12.0));
                    b.close();
                });
                frame.stroke(&lid, stroke);
                frame.stroke(&Path::circle(p(12.0, 12.0), 3.0 * k), stroke);
            }
            Glyph::Devices => {
                // A screen on its foot, and a phone in front of its right corner.
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(2.5, 4.0),
                        Size::new(14.0 * k, 10.0 * k),
                        (1.5 * k).into(),
                    ),
                    stroke,
                );
                line(&mut frame, (9.5, 14.0), (9.5, 18.0));
                line(&mut frame, (6.0, 18.5), (12.0, 18.5));
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(15.0, 9.0),
                        Size::new(6.5 * k, 11.5 * k),
                        (1.5 * k).into(),
                    ),
                    stroke,
                );
            }
            Glyph::Minimize => line(&mut frame, (6.0, 12.0), (18.0, 12.0)),
            Glyph::Maximize => {
                let square = Path::rounded_rectangle(
                    p(6.0, 6.0),
                    Size::new(12.0 * k, 12.0 * k),
                    (2.0 * k).into(),
                );
                frame.stroke(&square, stroke);
            }
            Glyph::Restore => {
                let front = Path::rounded_rectangle(
                    p(5.5, 9.0),
                    Size::new(9.5 * k, 9.5 * k),
                    (1.5 * k).into(),
                );
                frame.stroke(&front, stroke);
                let back = Path::new(|b| {
                    b.move_to(p(9.0, 9.0));
                    b.line_to(p(9.0, 5.5));
                    b.line_to(p(18.5, 5.5));
                    b.line_to(p(18.5, 15.0));
                    b.line_to(p(15.0, 15.0));
                });
                frame.stroke(&back, stroke);
            }
            Glyph::Close | Glyph::TabClose => {
                line(&mut frame, (6.0, 6.0), (18.0, 18.0));
                line(&mut frame, (18.0, 6.0), (6.0, 18.0));
            }
            Glyph::Copy => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(9.0, 9.0),
                        Size::new(11.0 * k, 11.0 * k),
                        (2.0 * k).into(),
                    ),
                    stroke,
                );
                let back = Path::new(|b| {
                    b.move_to(p(5.0, 15.0));
                    b.line_to(p(5.0, 6.0));
                    b.quadratic_curve_to(p(5.0, 3.0), p(8.0, 3.0));
                    b.line_to(p(15.0, 3.0));
                });
                frame.stroke(&back, stroke);
            }
            Glyph::Paste => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(6.0, 4.0),
                        Size::new(12.0 * k, 17.0 * k),
                        (2.0 * k).into(),
                    ),
                    stroke,
                );
                let clip = Path::new(|b| {
                    b.move_to(p(9.0, 4.0));
                    b.line_to(p(15.0, 4.0));
                    b.line_to(p(15.0, 7.0));
                    b.line_to(p(9.0, 7.0));
                    b.close();
                });
                frame.stroke(&clip, stroke);
            }
            Glyph::SelectAll => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(4.0, 4.0),
                        Size::new(16.0 * k, 16.0 * k),
                        (2.0 * k).into(),
                    ),
                    stroke,
                );
                line(&mut frame, (8.0, 10.0), (16.0, 10.0));
                line(&mut frame, (8.0, 14.0), (13.0, 14.0));
            }
            Glyph::SplitBeside | Glyph::SplitBelow => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(3.0, 4.0),
                        Size::new(18.0 * k, 16.0 * k),
                        (2.0 * k).into(),
                    ),
                    stroke,
                );
                if self.glyph == Glyph::SplitBeside {
                    line(&mut frame, (12.0, 4.0), (12.0, 20.0));
                } else {
                    line(&mut frame, (3.0, 12.0), (21.0, 12.0));
                }
            }
            Glyph::Pencil => {
                let outline = Path::new(|b| {
                    b.move_to(p(4.0, 20.0));
                    b.line_to(p(8.0, 20.0));
                    b.line_to(p(19.0, 9.0));
                    b.line_to(p(15.0, 5.0));
                    b.line_to(p(4.0, 16.0));
                    b.close();
                });
                frame.stroke(&outline, stroke);
            }
            Glyph::List => {
                for y in [7.0, 12.0, 17.0] {
                    line(&mut frame, (9.0, y), (20.0, y));
                    frame.fill(&Path::circle(p(4.8, y), 1.1 * k), self.color);
                }
            }
            Glyph::ChevronUp | Glyph::ChevronDown => {
                let (from, tip) = if self.glyph == Glyph::ChevronUp {
                    (15.0, 9.0)
                } else {
                    (9.0, 15.0)
                };
                line(&mut frame, (6.0, from), (12.0, tip));
                line(&mut frame, (12.0, tip), (18.0, from));
            }
            Glyph::Check => {
                line(&mut frame, (5.0, 12.5), (9.5, 17.0));
                line(&mut frame, (9.5, 17.0), (19.0, 7.5));
            }
            Glyph::Warning => {
                let triangle = Path::new(|b| {
                    b.move_to(p(12.0, 4.0));
                    b.line_to(p(21.0, 19.5));
                    b.line_to(p(3.0, 19.5));
                    b.close();
                });
                frame.stroke(&triangle, stroke);
                line(&mut frame, (12.0, 10.0), (12.0, 14.0));
                frame.fill(&Path::circle(p(12.0, 16.8), 1.0 * k), self.color);
            }
            Glyph::Clock => {
                frame.stroke(&Path::circle(p(12.0, 12.0), 9.0 * k), stroke);
                line(&mut frame, (12.0, 8.0), (12.0, 12.0));
                line(&mut frame, (12.0, 12.0), (15.0, 14.0));
            }
            Glyph::Palette => {
                frame.stroke(&Path::circle(p(12.0, 12.0), 9.0 * k), stroke);
                for (x, y) in [(7.5, 11.0), (10.5, 7.5), (15.0, 7.5)] {
                    frame.fill(&Path::circle(p(x, y), 1.2 * k), self.color);
                }
                frame.fill(&Path::circle(p(14.5, 15.5), 1.2 * k), self.color);
            }
            Glyph::Prompt => {
                line(&mut frame, (5.0, 8.0), (10.0, 12.0));
                line(&mut frame, (10.0, 12.0), (5.0, 16.0));
                line(&mut frame, (12.0, 17.0), (19.0, 17.0));
            }
            Glyph::Keyboard => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(3.0, 6.0),
                        Size::new(18.0 * k, 12.0 * k),
                        (2.0 * k).into(),
                    ),
                    stroke,
                );
                for x in [7.0, 11.0, 15.0] {
                    frame.fill(&Path::circle(p(x, 10.0), 1.0 * k), self.color);
                }
                line(&mut frame, (7.0, 14.0), (17.0, 14.0));
            }
            Glyph::Snippet => {
                line(&mut frame, (9.0, 7.0), (4.0, 12.0));
                line(&mut frame, (4.0, 12.0), (9.0, 17.0));
                line(&mut frame, (15.0, 7.0), (20.0, 12.0));
                line(&mut frame, (20.0, 12.0), (15.0, 17.0));
                line(&mut frame, (13.5, 6.0), (10.5, 18.0));
            }
            Glyph::Sparkle => {
                // Concave sides: each edge bows in towards the centre.
                let star = Path::new(|b| {
                    b.move_to(p(12.0, 3.0));
                    b.quadratic_curve_to(p(13.2, 10.8), p(21.0, 12.0));
                    b.quadratic_curve_to(p(13.2, 13.2), p(12.0, 21.0));
                    b.quadratic_curve_to(p(10.8, 13.2), p(3.0, 12.0));
                    b.quadratic_curve_to(p(10.8, 10.8), p(12.0, 3.0));
                    b.close();
                });
                frame.stroke(&star, stroke);
            }
            Glyph::Lock => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(5.0, 11.0),
                        Size::new(14.0 * k, 10.0 * k),
                        (2.0 * k).into(),
                    ),
                    stroke,
                );
                let shackle = Path::new(|b| {
                    b.move_to(p(8.0, 11.0));
                    b.line_to(p(8.0, 7.5));
                    b.arc(canvas::path::Arc {
                        center: p(12.0, 7.5),
                        radius: 4.0 * k,
                        start_angle: Radians(std::f32::consts::PI),
                        end_angle: Radians(2.0 * std::f32::consts::PI),
                    });
                    b.line_to(p(16.0, 11.0));
                });
                frame.stroke(&shackle, stroke);
            }
            Glyph::Bell => {
                let bell = Path::new(|b| {
                    b.move_to(p(6.5, 16.0));
                    b.line_to(p(6.5, 11.0));
                    b.arc(canvas::path::Arc {
                        center: p(12.0, 11.0),
                        radius: 5.5 * k,
                        start_angle: Radians(std::f32::consts::PI),
                        end_angle: Radians(2.0 * std::f32::consts::PI),
                    });
                    b.line_to(p(17.5, 16.0));
                    b.line_to(p(19.5, 18.0));
                    b.line_to(p(4.5, 18.0));
                    b.close();
                });
                frame.stroke(&bell, stroke);
                line(&mut frame, (12.0, 3.5), (12.0, 5.5));
                line(&mut frame, (10.5, 21.0), (13.5, 21.0));
            }
            Glyph::Pin => {
                let head = Path::new(|b| {
                    b.move_to(p(9.0, 3.5));
                    b.line_to(p(15.0, 3.5));
                    b.line_to(p(14.0, 9.0));
                    b.line_to(p(17.5, 13.5));
                    b.line_to(p(6.5, 13.5));
                    b.line_to(p(10.0, 9.0));
                    b.close();
                });
                frame.stroke(&head, stroke);
                line(&mut frame, (12.0, 13.5), (12.0, 20.5));
            }
            Glyph::Cpu => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(6.0, 6.0),
                        Size::new(12.0 * k, 12.0 * k),
                        (2.0 * k).into(),
                    ),
                    stroke,
                );
                frame.stroke(
                    &Path::rectangle(p(10.0, 10.0), Size::new(4.0 * k, 4.0 * k)),
                    stroke,
                );
                for at in [9.5, 14.5] {
                    line(&mut frame, (at, 2.5), (at, 6.0));
                    line(&mut frame, (at, 18.0), (at, 21.5));
                    line(&mut frame, (2.5, at), (6.0, at));
                    line(&mut frame, (18.0, at), (21.5, at));
                }
            }
            Glyph::Memory => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(3.0, 7.0),
                        Size::new(18.0 * k, 9.0 * k),
                        (1.5 * k).into(),
                    ),
                    stroke,
                );
                for x in [7.5, 12.0, 16.5] {
                    line(&mut frame, (x, 10.0), (x, 13.0));
                }
                for x in [6.0, 10.0, 14.0, 18.0] {
                    line(&mut frame, (x, 16.0), (x, 19.0));
                }
            }
            Glyph::Gauge => {
                arc(&mut frame, 9.0, 180.0, 360.0);
                line(&mut frame, (3.0, 12.0), (3.0, 16.0));
                line(&mut frame, (21.0, 12.0), (21.0, 16.0));
                line(&mut frame, (12.0, 14.0), (16.5, 8.0));
                frame.fill(&Path::circle(p(12.0, 14.0), 1.6 * k), self.color);
            }
            Glyph::ArrowDown | Glyph::ArrowUp => {
                let (tip, tail) = if self.glyph == Glyph::ArrowDown {
                    (19.0, 5.0)
                } else {
                    (5.0, 19.0)
                };
                let wing = if self.glyph == Glyph::ArrowDown {
                    tip - 6.0
                } else {
                    tip + 6.0
                };
                line(&mut frame, (12.0, tail), (12.0, tip));
                line(&mut frame, (6.0, wing), (12.0, tip));
                line(&mut frame, (18.0, wing), (12.0, tip));
            }
            Glyph::Shield => {
                let shield = Path::new(|b| {
                    b.move_to(p(12.0, 3.0));
                    b.line_to(p(19.5, 6.0));
                    b.line_to(p(19.5, 11.5));
                    b.quadratic_curve_to(p(19.5, 18.0), p(12.0, 21.0));
                    b.quadratic_curve_to(p(4.5, 18.0), p(4.5, 11.5));
                    b.line_to(p(4.5, 6.0));
                    b.close();
                });
                frame.stroke(&shield, stroke);
            }
            Glyph::Disk => {
                let body = Path::new(|b| {
                    b.move_to(p(4.5, 6.5));
                    b.line_to(p(4.5, 17.5));
                    b.quadratic_curve_to(p(12.0, 22.0), p(19.5, 17.5));
                    b.line_to(p(19.5, 6.5));
                });
                frame.stroke(&body, stroke);
                let top = Path::new(|b| {
                    b.move_to(p(4.5, 6.5));
                    b.quadratic_curve_to(p(12.0, 2.0), p(19.5, 6.5));
                    b.quadratic_curve_to(p(12.0, 11.0), p(4.5, 6.5));
                });
                frame.stroke(&top, stroke);
            }
            Glyph::Thermometer => {
                let tube = Path::new(|b| {
                    b.move_to(p(10.0, 14.5));
                    b.line_to(p(10.0, 5.0));
                    b.arc(canvas::path::Arc {
                        center: p(12.0, 5.0),
                        radius: 2.0 * k,
                        start_angle: Radians(std::f32::consts::PI),
                        end_angle: Radians(2.0 * std::f32::consts::PI),
                    });
                    b.line_to(p(14.0, 14.5));
                });
                frame.stroke(&tube, stroke);
                frame.stroke(&Path::circle(p(12.0, 17.5), 3.5 * k), stroke);
                line(&mut frame, (12.0, 9.0), (12.0, 15.0));
            }
            Glyph::Fan => {
                frame.fill(&Path::circle(p(12.0, 12.0), 1.8 * k), self.color);
                for degrees in [0.0f32, 120.0, 240.0] {
                    let blade = Path::new(|b| {
                        let at = |radius: f32, offset: f32| {
                            let (sin, cos) = (degrees + offset).to_radians().sin_cos();
                            p(12.0 + radius * cos, 12.0 + radius * sin)
                        };
                        b.move_to(at(2.5, 0.0));
                        b.quadratic_curve_to(at(9.0, -25.0), at(9.0, 25.0));
                        b.quadratic_curve_to(at(6.0, 40.0), at(2.5, 0.0));
                    });
                    frame.stroke(&blade, stroke);
                }
            }
            Glyph::Gpu => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(3.0, 6.0),
                        Size::new(18.0 * k, 11.0 * k),
                        (2.0 * k).into(),
                    ),
                    stroke,
                );
                frame.stroke(&Path::circle(p(9.0, 11.5), 3.0 * k), stroke);
                line(&mut frame, (15.0, 10.0), (18.0, 10.0));
                line(&mut frame, (15.0, 13.0), (18.0, 13.0));
                line(&mut frame, (6.0, 17.0), (6.0, 20.0));
            }
            Glyph::Battery => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(2.5, 7.0),
                        Size::new(16.5 * k, 10.0 * k),
                        (2.0 * k).into(),
                    ),
                    stroke,
                );
                line(&mut frame, (21.5, 10.5), (21.5, 13.5));
                frame.fill(
                    &Path::rectangle(p(5.5, 10.0), Size::new(7.0 * k, 4.0 * k)),
                    self.color,
                );
            }
            Glyph::Bolt => {
                let bolt = Path::new(|b| {
                    b.move_to(p(13.5, 2.5));
                    b.line_to(p(5.5, 13.5));
                    b.line_to(p(11.5, 13.5));
                    b.line_to(p(10.5, 21.5));
                    b.line_to(p(18.5, 10.5));
                    b.line_to(p(12.5, 10.5));
                    b.close();
                });
                frame.stroke(&bolt, stroke);
            }
            Glyph::Hourglass => {
                line(&mut frame, (6.0, 3.5), (18.0, 3.5));
                line(&mut frame, (6.0, 20.5), (18.0, 20.5));
                let glass = Path::new(|b| {
                    b.move_to(p(7.5, 3.5));
                    b.line_to(p(16.5, 20.5));
                    b.move_to(p(16.5, 3.5));
                    b.line_to(p(7.5, 20.5));
                });
                frame.stroke(&glass, stroke);
            }
            Glyph::Rule => {
                frame.stroke(&Path::circle(p(6.0, 6.0), 2.5 * k), stroke);
                line(&mut frame, (6.0, 8.5), (6.0, 15.0));
                line(&mut frame, (6.0, 15.0), (19.0, 15.0));
                line(&mut frame, (15.5, 11.5), (19.0, 15.0));
                line(&mut frame, (15.5, 18.5), (19.0, 15.0));
            }
            Glyph::Tunnel => {
                frame.stroke(
                    &Path::rounded_rectangle(
                        p(2.0, 6.0),
                        Size::new(20.0 * k, 12.0 * k),
                        (6.0 * k).into(),
                    ),
                    stroke,
                );
                line(&mut frame, (7.0, 12.0), (17.0, 12.0));
                line(&mut frame, (13.5, 9.0), (17.0, 12.0));
                line(&mut frame, (13.5, 15.0), (17.0, 12.0));
            }
            Glyph::Swap => {
                line(&mut frame, (4.0, 8.0), (18.0, 8.0));
                line(&mut frame, (14.5, 4.5), (18.0, 8.0));
                line(&mut frame, (14.5, 11.5), (18.0, 8.0));
                line(&mut frame, (20.0, 16.0), (6.0, 16.0));
                line(&mut frame, (9.5, 12.5), (6.0, 16.0));
                line(&mut frame, (9.5, 19.5), (6.0, 16.0));
            }
            Glyph::Server => {
                for top in [4.0, 13.0] {
                    frame.stroke(
                        &Path::rounded_rectangle(
                            p(3.0, top),
                            Size::new(18.0 * k, 7.0 * k),
                            (2.0 * k).into(),
                        ),
                        stroke,
                    );
                    frame.fill(&Path::circle(p(7.0, top + 3.5), 1.0 * k), self.color);
                }
            }
        }
        vec![frame.into_geometry()]
    }
}

pub fn glyph_canvas<M>(
    glyph: Glyph,
    color: Color,
    icon: Option<f32>,
    width: f32,
    height: f32,
) -> Canvas<GlyphProgram, M> {
    Canvas::new(GlyphProgram { glyph, color, icon })
        .width(width)
        .height(height)
}

/// A square icon of `size` px (the glyph fills it at its own size) for rows and labels.
pub fn icon<'a, M: 'a>(glyph: Glyph, color: Color, size: f32) -> Element<'a, M> {
    glyph_canvas(glyph, color, None, size, size).into()
}
