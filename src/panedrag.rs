// SPDX-License-Identifier: GPL-3.0-or-later
//! Dragging a pane by its name pill to another place in its tab.
//!
//! This file holds the drag state machine (a press on the pill, a small threshold
//! so that a click stays a click, the pane under the pointer and the zone of it, release
//! or cancel), the geometry of the drop zones, and the transparent canvas laid over
//! every pane while a drag is going on, which draws the zone and reports the pointer.
//! The tree operations themselves are in `panelayout.rs`.

use iced::alignment::Vertical;
use iced::mouse;
use iced::widget::canvas::{self, Action, Frame, Geometry, Path, Program, Stroke, Text};
use iced::widget::text::{Alignment, LineHeight, Shaping};
use iced::{Pixels, Point, Rectangle, Renderer, Size, Theme};

use crate::panelayout::{Side, Zone};
use crate::session::PaneId;
use crate::theme;
use crate::titlebar::TabId;

/// How far the pointer has to move before a press on the name becomes a drag, in
/// design pixels (follows the interface scale).
pub fn threshold() -> f32 {
    theme::dim::scaled(6.0)
}

/// Share of a pane's width / height that each edge zone takes.
pub const EDGE_SHARE: f32 = 0.25;

/// The zone of a pane of the given size at `point` (relative to the pane); `None`
/// outside the pane. The nearest edge wins in the corners, where two zones meet;
/// everything inside the edge strips is the centre.
pub fn zone_at(size: Size, point: Point) -> Option<Zone> {
    if size.width <= 0.0
        || size.height <= 0.0
        || point.x < 0.0
        || point.y < 0.0
        || point.x >= size.width
        || point.y >= size.height
    {
        return None;
    }
    let (fx, fy) = (point.x / size.width, point.y / size.height);
    let distances = [
        (fx, Side::Left),
        (1.0 - fx, Side::Right),
        (fy, Side::Top),
        (1.0 - fy, Side::Bottom),
    ];
    // The first of equal distances wins, so the result does not flicker on a diagonal.
    let (nearest, side) =
        distances.into_iter().fold(
            (f32::MAX, Side::Left),
            |best, d| if d.0 < best.0 { d } else { best },
        );
    Some(if nearest < EDGE_SHARE {
        Zone::Edge(side)
    } else {
        Zone::Center
    })
}

/// The area a zone covers inside a pane of the given size.
pub fn zone_rect(size: Size, zone: Zone) -> Rectangle {
    let (w, h) = (size.width, size.height);
    match zone {
        Zone::Edge(Side::Left) => Rectangle::new(Point::ORIGIN, Size::new(w * EDGE_SHARE, h)),
        Zone::Edge(Side::Right) => Rectangle::new(
            Point::new(w * (1.0 - EDGE_SHARE), 0.0),
            Size::new(w * EDGE_SHARE, h),
        ),
        Zone::Edge(Side::Top) => Rectangle::new(Point::ORIGIN, Size::new(w, h * EDGE_SHARE)),
        Zone::Edge(Side::Bottom) => Rectangle::new(
            Point::new(0.0, h * (1.0 - EDGE_SHARE)),
            Size::new(w, h * EDGE_SHARE),
        ),
        Zone::Center => Rectangle::new(
            Point::new(w * EDGE_SHARE, h * EDGE_SHARE),
            Size::new(w * (1.0 - 2.0 * EDGE_SHARE), h * (1.0 - 2.0 * EDGE_SHARE)),
        ),
    }
}

/// How far a drag has come.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// Pressed, not moved far enough yet. `origin` is where the pointer was seen first.
    Pending { origin: Option<Point> },
    /// Dragging. `target` is the pane and zone under the pointer.
    Active {
        position: Point,
        target: Option<(PaneId, Zone)>,
    },
}

/// A drag of a pane name in a tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub tab: TabId,
    pub pane: PaneId,
    phase: Phase,
}

/// What a finished drag means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// Released before the threshold: a click on the name.
    Click(PaneId),
    /// Released over a zone of another pane.
    Drop {
        pane: PaneId,
        onto: PaneId,
        zone: Zone,
    },
    /// Released over nothing, or over the dragged pane itself.
    Nothing,
}

impl Drag {
    /// The button went down on the name of `pane`.
    pub fn press(tab: TabId, pane: PaneId) -> Self {
        Self {
            tab,
            pane,
            phase: Phase::Pending { origin: None },
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::Active { .. })
    }

    /// The pointer moved to `point` (window coordinates). Returns whether the picture changes.
    /// The first position seen after the press counts as the starting point.
    pub fn moved(&mut self, point: Point) -> bool {
        match &mut self.phase {
            Phase::Pending { origin } => match *origin {
                None => {
                    *origin = Some(point);
                    false
                }
                Some(start) => {
                    if (point.x - start.x).hypot(point.y - start.y) >= threshold() {
                        self.phase = Phase::Active {
                            position: point,
                            target: None,
                        };
                        true
                    } else {
                        false
                    }
                }
            },
            Phase::Active { position, .. } => {
                let changed = *position != point;
                *position = point;
                changed
            }
        }
    }

    /// Where the pointer is while dragging.
    #[cfg(test)]
    pub fn position(&self) -> Option<Point> {
        match self.phase {
            Phase::Active { position, .. } => Some(position),
            Phase::Pending { .. } => None,
        }
    }

    /// The pane and zone under the pointer, while dragging.
    #[cfg(test)]
    pub fn target(&self) -> Option<(PaneId, Zone)> {
        match self.phase {
            Phase::Active { target, .. } => target,
            Phase::Pending { .. } => None,
        }
    }

    /// A pane reports what is under the pointer. Leaving a pane only clears the target
    /// if it was this pane's (another pane may have been entered in the same moment).
    pub fn hover(&mut self, over: PaneId, zone: Option<Zone>) {
        if let Phase::Active { target, .. } = &mut self.phase {
            match zone {
                Some(zone) => *target = Some((over, zone)),
                None if matches!(*target, Some((pane, _)) if pane == over) => *target = None,
                None => {}
            }
        }
    }

    /// The button was released.
    pub fn release(self) -> Outcome {
        match self.phase {
            Phase::Pending { .. } => Outcome::Click(self.pane),
            Phase::Active {
                target: Some((onto, zone)),
                ..
            } if onto != self.pane => Outcome::Drop {
                pane: self.pane,
                onto,
                zone,
            },
            Phase::Active { .. } => Outcome::Nothing,
        }
    }
}

/// Message of the drop overlay of a pane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Msg {
    /// What is under the pointer in this pane (`None`: the pointer is not in it).
    Hover(PaneId, Option<Zone>),
}

/// The transparent layer over a pane while a drag is going on.
pub struct Overlay {
    pub pane: PaneId,
    /// This is the pane being dragged: it is not a target.
    pub source: bool,
    /// Name of the dragged pane, shown next to the pointer in the pane under it.
    pub label: String,
}

impl Program<Msg> for Overlay {
    type State = Option<Zone>;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Msg>> {
        let canvas::Event::Mouse(_) = event else {
            return None;
        };
        let zone = if self.source {
            None
        } else {
            cursor
                .position_in(bounds)
                .and_then(|p| zone_at(bounds.size(), p))
        };
        // Only changes are reported; the layer swallows the mouse while dragging.
        if zone != *state {
            *state = zone;
            return Some(Action::publish(Msg::Hover(self.pane, zone)).and_capture());
        }
        Some(Action::capture())
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let t = theme::tokens();
        let mut frame = Frame::new(renderer, bounds.size());
        let size = bounds.size();
        let radius = theme::dim::radius_pane();
        if self.source {
            // The pane being moved is dimmed a little.
            frame.fill(
                &Path::rounded_rectangle(Point::ORIGIN, size, radius.into()),
                t.fill_faint,
            );
            return vec![frame.into_geometry()];
        }
        let pointer = cursor.position_in(bounds);
        let zone = pointer.and_then(|p| zone_at(size, p));
        if let Some(zone) = zone {
            let area = zone_rect(size, zone);
            let shape =
                Path::rounded_rectangle(area.position(), area.size(), (radius / 2.0).into());
            match zone {
                Zone::Edge(_) => {
                    frame.fill(&shape, t.verdigris_soft_strong);
                    frame.stroke(
                        &shape,
                        Stroke::default()
                            .with_color(t.verdigris)
                            .with_width(theme::dim::scaled_hairline(2.0)),
                    );
                }
                // The swap zone: an outline, so both panes stay readable.
                Zone::Center => {
                    frame.fill(&shape, t.verdigris_soft);
                    frame.stroke(
                        &shape,
                        Stroke::default()
                            .with_color(t.verdigris_border)
                            .with_width(theme::dim::scaled_hairline(2.0)),
                    );
                }
            }
        }
        if let (Some(p), false) = (pointer, self.label.is_empty()) {
            let font_size = theme::dim::font_caption();
            let pad = theme::dim::space_m();
            let width = crate::view::ui_text_width(&self.label, font_size) + 2.0 * pad;
            let height = font_size + 2.0 * theme::dim::space_xs();
            // Beside the pointer, kept inside the pane.
            let x = (p.x + theme::dim::space_xl()).min((size.width - width).max(0.0));
            let y = (p.y + theme::dim::space_xl()).min((size.height - height).max(0.0));
            let pill = Path::rounded_rectangle(
                Point::new(x, y),
                Size::new(width, height),
                theme::dim::radius_pill().min(height / 2.0).into(),
            );
            frame.fill(&pill, t.verdigris);
            frame.fill_text(Text {
                content: self.label.clone(),
                position: Point::new(x + pad, y + height / 2.0),
                max_width: f32::INFINITY,
                color: t.on_verdigris,
                size: Pixels(font_size),
                line_height: LineHeight::default(),
                font: crate::fonts::UI_SEMIBOLD,
                align_x: Alignment::Left,
                align_y: Vertical::Center,
                shaping: Shaping::Basic,
            });
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        mouse::Interaction::Grabbing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        width: 400.0,
        height: 200.0,
    };

    fn zone(x: f32, y: f32) -> Option<Zone> {
        zone_at(SIZE, Point::new(x, y))
    }

    #[test]
    fn zones_follow_the_nearest_edge_within_a_quarter() {
        assert_eq!(zone(10.0, 100.0), Some(Zone::Edge(Side::Left)));
        assert_eq!(zone(390.0, 100.0), Some(Zone::Edge(Side::Right)));
        assert_eq!(zone(200.0, 5.0), Some(Zone::Edge(Side::Top)));
        assert_eq!(zone(200.0, 195.0), Some(Zone::Edge(Side::Bottom)));
        assert_eq!(zone(200.0, 100.0), Some(Zone::Center));
        // The borders of the strips: a quarter is the edge, from there on the centre.
        assert_eq!(zone(99.0, 100.0), Some(Zone::Edge(Side::Left)));
        assert_eq!(zone(100.0, 100.0), Some(Zone::Center));
        assert_eq!(zone(301.0, 100.0), Some(Zone::Edge(Side::Right)));
        assert_eq!(zone(300.0, 100.0), Some(Zone::Center));
        assert_eq!(zone(200.0, 49.0), Some(Zone::Edge(Side::Top)));
        assert_eq!(zone(200.0, 50.0), Some(Zone::Center));
    }

    #[test]
    fn corners_go_to_the_nearer_edge_in_proportion() {
        // Near the top-left corner: x is 5/400 = 1.25 % from the left, y is 10/200 = 5 % from the top.
        assert_eq!(zone(5.0, 10.0), Some(Zone::Edge(Side::Left)));
        assert_eq!(zone(20.0, 2.0), Some(Zone::Edge(Side::Top)));
        // Exactly on the diagonal the same side wins every time.
        assert_eq!(zone(10.0, 5.0), zone(10.0, 5.0));
        assert_eq!(zone(10.0, 5.0), Some(Zone::Edge(Side::Left)));
        assert_eq!(zone(395.0, 190.0), Some(Zone::Edge(Side::Right)));
        assert_eq!(zone(380.0, 198.0), Some(Zone::Edge(Side::Bottom)));
        assert_eq!(zone(390.0, 195.0), Some(Zone::Edge(Side::Right)));
    }

    #[test]
    fn outside_or_empty_panes_have_no_zone() {
        assert_eq!(zone(-1.0, 10.0), None);
        assert_eq!(zone(10.0, -0.5), None);
        assert_eq!(zone(400.0, 10.0), None);
        assert_eq!(zone(10.0, 200.0), None);
        assert_eq!(zone_at(Size::new(0.0, 100.0), Point::new(0.0, 0.0)), None);
        assert_eq!(zone_at(Size::new(100.0, 0.0), Point::new(0.0, 0.0)), None);
    }

    #[test]
    fn zones_work_at_any_size_and_scale() {
        for size in [
            Size::new(60.0, 60.0),
            Size::new(1920.0, 1080.0),
            Size::new(333.3, 77.7),
        ] {
            // The centre of a pane is always the swap zone, the middle of each border an edge.
            assert_eq!(
                zone_at(size, Point::new(size.width / 2.0, size.height / 2.0)),
                Some(Zone::Center)
            );
            assert_eq!(
                zone_at(size, Point::new(1.0, size.height / 2.0)),
                Some(Zone::Edge(Side::Left))
            );
            assert_eq!(
                zone_at(size, Point::new(size.width - 1.0, size.height / 2.0)),
                Some(Zone::Edge(Side::Right))
            );
            assert_eq!(
                zone_at(size, Point::new(size.width / 2.0, 1.0)),
                Some(Zone::Edge(Side::Top))
            );
            assert_eq!(
                zone_at(size, Point::new(size.width / 2.0, size.height - 1.0)),
                Some(Zone::Edge(Side::Bottom))
            );
            // The rectangles lie inside the pane and match the zone at their middle.
            for z in [
                Zone::Center,
                Zone::Edge(Side::Left),
                Zone::Edge(Side::Right),
                Zone::Edge(Side::Top),
                Zone::Edge(Side::Bottom),
            ] {
                let r = zone_rect(size, z);
                assert!(
                    r.x >= 0.0
                        && r.y >= 0.0
                        && r.x + r.width <= size.width + 0.01
                        && r.y + r.height <= size.height + 0.01,
                    "{z:?} {r:?}"
                );
                if z == Zone::Center {
                    assert_eq!(zone_at(size, r.center()), Some(z));
                }
            }
        }
        for percent in [70, 100, 200] {
            theme::dim::with_ui_scale(percent, || {
                let t = threshold();
                assert!(
                    (t - 6.0 * percent as f32 / 100.0).abs() < 1.0,
                    "{percent}: {t}"
                );
            });
        }
    }

    #[test]
    fn a_press_without_enough_movement_is_a_click() {
        let mut drag = Drag::press(1, 7);
        assert!(!drag.moved(Point::new(100.0, 100.0)));
        let near = threshold() - 1.0;
        assert!(!drag.moved(Point::new(100.0 + near, 100.0)));
        assert!(!drag.is_active());
        assert_eq!(drag.release(), Outcome::Click(7));
        // A release without any movement is a click too.
        assert_eq!(Drag::press(1, 7).release(), Outcome::Click(7));
    }

    #[test]
    fn moving_past_the_threshold_starts_the_drag() {
        let mut drag = Drag::press(1, 7);
        drag.moved(Point::new(100.0, 100.0));
        assert!(drag.moved(Point::new(100.0, 100.0 + threshold())));
        assert!(drag.is_active());
        assert_eq!(
            drag.position(),
            Some(Point::new(100.0, 100.0 + threshold()))
        );
        // Later moves are plain position changes.
        assert!(drag.moved(Point::new(5.0, 5.0)));
        assert!(!drag.moved(Point::new(5.0, 5.0)));
        assert!(drag.is_active());
    }

    #[test]
    fn the_threshold_grows_with_the_interface_scale() {
        theme::dim::with_ui_scale(200, || {
            let mut drag = Drag::press(1, 7);
            drag.moved(Point::new(0.0, 0.0));
            assert!(!drag.moved(Point::new(8.0, 0.0)));
            assert!(drag.moved(Point::new(12.0, 0.0)));
        });
    }

    #[test]
    fn hovering_sets_and_clears_the_target() {
        let mut drag = Drag::press(1, 7);
        // Nothing to hover before the drag started.
        drag.hover(8, Some(Zone::Center));
        assert_eq!(drag.target(), None);
        drag.moved(Point::new(0.0, 0.0));
        drag.moved(Point::new(50.0, 0.0));
        drag.hover(8, Some(Zone::Edge(Side::Left)));
        assert_eq!(drag.target(), Some((8, Zone::Edge(Side::Left))));
        // Entering pane 9 and leaving 8 may arrive in either order.
        drag.hover(9, Some(Zone::Center));
        drag.hover(8, None);
        assert_eq!(drag.target(), Some((9, Zone::Center)));
        drag.hover(9, None);
        assert_eq!(drag.target(), None);
    }

    #[test]
    fn release_outcomes() {
        let active = |target: Option<(PaneId, Zone)>| {
            let mut drag = Drag::press(1, 7);
            drag.moved(Point::new(0.0, 0.0));
            drag.moved(Point::new(100.0, 0.0));
            if let Some((pane, zone)) = target {
                drag.hover(pane, Some(zone));
            }
            drag
        };
        assert_eq!(
            active(Some((8, Zone::Edge(Side::Top)))).release(),
            Outcome::Drop {
                pane: 7,
                onto: 8,
                zone: Zone::Edge(Side::Top)
            }
        );
        assert_eq!(
            active(Some((8, Zone::Center))).release(),
            Outcome::Drop {
                pane: 7,
                onto: 8,
                zone: Zone::Center
            }
        );
        // Over nothing, or over itself: no change.
        assert_eq!(active(None).release(), Outcome::Nothing);
        assert_eq!(active(Some((7, Zone::Center))).release(), Outcome::Nothing);
    }

    #[test]
    fn the_overlay_reports_only_changes_and_ignores_the_source() {
        let overlay = Overlay {
            pane: 8,
            source: false,
            label: "x".to_owned(),
        };
        let bounds = Rectangle::new(Point::new(100.0, 100.0), SIZE);
        let mut state = None;
        let event = canvas::Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(110.0, 200.0),
        });
        let over = |p: Point| mouse::Cursor::Available(p);
        let first = overlay.update(&mut state, &event, bounds, over(Point::new(110.0, 200.0)));
        assert!(first.is_some());
        assert_eq!(state, Some(Zone::Edge(Side::Left)));
        // Same zone again: swallowed, no message.
        let again = overlay.update(&mut state, &event, bounds, over(Point::new(120.0, 200.0)));
        assert!(again.is_some());
        assert_eq!(state, Some(Zone::Edge(Side::Left)));
        // Leaving the pane reports `None`.
        overlay.update(&mut state, &event, bounds, over(Point::new(900.0, 900.0)));
        assert_eq!(state, None);
        // The dragged pane itself never becomes a target.
        let source = Overlay {
            pane: 7,
            source: true,
            label: "x".to_owned(),
        };
        let mut state = None;
        source.update(&mut state, &event, bounds, over(Point::new(300.0, 200.0)));
        assert_eq!(state, None);
    }
}
