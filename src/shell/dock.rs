// SPDX-License-Identifier: GPL-3.0-or-later
//! A side dock: stacked view tabs at the top (text tabs, the active one underlined, a badge slot
//! per tab, a width readout while the handle is dragged), the active view below, a handle on the
//! inner edge for the width. Dragging a tab out of the strip drags the view (it becomes a pane,
//! see [`super::drop_overlay`]). The pure part is [`width_after`] and [`readout`].

use crate::present_view::text;
use iced::widget::{column, container, row};
use iced::{Alignment, Background, Element, Length, Padding};
use patina_ids::{DockId, ViewId};
use patina_layout::{Axis, MAX_DOCK_WIDTH, MIN_DOCK_WIDTH};
use patina_tokens::Tokens;

use super::grip::{grip, GripEvent};
use super::split::Sink;
use super::stack::{tab_strip, Look, StripEvent, TabSpec};
use super::style::{color, muted};
use super::{Payload, ShellMsg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Below this share of the smallest width a drag collapses the dock.
pub const COLLAPSE_BELOW: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WidthChange {
    Set(f32),
    Collapse,
}

/// The width of a dock after its handle moved by `delta` pixels to the right (to the left is
/// negative). The handle of a left dock is on its right edge, the one of a right dock on its
/// left edge, so the same drag grows one and shrinks the other.
pub fn width_after(width: f32, delta: f32, side: Side, min: f32, max: f32) -> WidthChange {
    let raw = match side {
        Side::Left => width + delta,
        Side::Right => width - delta,
    };
    if !raw.is_finite() || raw < min * COLLAPSE_BELOW {
        return WidthChange::Collapse;
    }
    let (min, max) = (min.max(1.0), max.max(min.max(1.0)));
    WidthChange::Set(raw.clamp(min, max))
}

/// The readout while dragging ("470 px").
pub fn readout(width: f32) -> String {
    format!("{} px", width.round() as i64)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewTab {
    pub id: ViewId,
    pub title: String,
    pub badge: Option<String>,
}

pub struct Dock<'a, M> {
    pub id: DockId,
    pub side: Side,
    pub width: f32,
    /// Smallest width the views allow (at least `MIN_DOCK_WIDTH`) and the largest the window allows.
    pub min_width: f32,
    pub max_width: f32,
    pub tabs: Vec<ViewTab>,
    pub active: usize,
    /// The handle is held: show the width.
    pub dragging: bool,
    /// Room at the right of the tab row (a count, a menu button).
    pub trailing: Option<Element<'a, M>>,
    /// The active view; built by the caller (nothing is built for the others).
    pub body: Element<'a, M>,
    /// Shown when no view is docked.
    pub empty_hint: String,
}

pub fn dock<'a, M: Clone + 'a>(t: &Tokens, d: Dock<'a, M>, sink: Sink<'a, M>) -> Element<'a, M> {
    let c = t.color;
    let s = t.space;
    let id = d.id;
    let tabs: Vec<TabSpec> = d
        .tabs
        .iter()
        .map(|v| TabSpec {
            title: v.title.clone(),
            closable: false,
            badge: v.badge.clone(),
            payload: Some(Payload::View(v.id.clone())),
        })
        .collect();
    let strip_sink = sink.clone();
    let strip = tab_strip(tabs, d.active, Look::Underline, *t, move |e| {
        strip_sink(match e {
            StripEvent::Select(index) => ShellMsg::DockSelect { dock: id, index },
            StripEvent::Reorder { from, to } => ShellMsg::DockReorder { dock: id, from, to },
            StripEvent::Drag(payload, pos) => ShellMsg::DragMove { payload, pos },
            StripEvent::Drop(payload, pos) => ShellMsg::DragEnd { payload, pos },
            StripEvent::Cancel | StripEvent::Close(_) => ShellMsg::DragCancel,
        })
    });
    let mut head = row![container(strip).width(Length::Fill)]
        .align_y(Alignment::Center)
        .spacing(s.s)
        .padding(Padding::from([0.0, s.m]));
    if d.dragging {
        head = head.push(muted(t, readout(d.width)));
    }
    if let Some(trailing) = d.trailing {
        head = head.push(trailing);
    }
    let rule = container("")
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_| container::Style {
            background: Some(Background::Color(color(c.border))),
            ..container::Style::default()
        });
    let body: Element<'a, M> = if d.tabs.is_empty() {
        container(
            text(d.empty_hint)
                .size(t.font.ui_size)
                .color(color(c.text_muted)),
        )
        .center(Length::Fill)
        .into()
    } else {
        container(d.body)
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true)
            .into()
    };
    let content = container(column![head, rule, body])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(color(c.surface))),
            ..container::Style::default()
        });
    let (min, max, width, side) = (
        d.min_width.max(MIN_DOCK_WIDTH),
        d.max_width.min(MAX_DOCK_WIDTH),
        d.width,
        d.side,
    );
    let handle_sink = sink.clone();
    let handle = grip(
        Axis::Vertical,
        4.0,
        Some(color(c.border)),
        color(c.border_strong),
        color(c.accent),
        move |e| match e {
            GripEvent::Start => Some(handle_sink(ShellMsg::DockDragging { dock: id, on: true })),
            GripEvent::End => Some(handle_sink(ShellMsg::DockDragging {
                dock: id,
                on: false,
            })),
            GripEvent::Double => Some(handle_sink(ShellMsg::DockCollapse { dock: id })),
            GripEvent::Drag(px) => {
                Some(handle_sink(match width_after(width, px, side, min, max) {
                    WidthChange::Set(w) => ShellMsg::DockResize { dock: id, width: w },
                    WidthChange::Collapse => ShellMsg::DockCollapse { dock: id },
                }))
            }
        },
    );
    let inner: Element<'a, M> = match d.side {
        Side::Left => row![content, handle].into(),
        Side::Right => row![handle, content].into(),
    };
    container(inner)
        .width(Length::Fixed(d.width))
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_drag_grows_a_left_dock_and_shrinks_a_right_one() {
        assert_eq!(
            width_after(300.0, 40.0, Side::Left, 200.0, 800.0),
            WidthChange::Set(340.0)
        );
        assert_eq!(
            width_after(300.0, 40.0, Side::Right, 200.0, 800.0),
            WidthChange::Set(260.0)
        );
        assert_eq!(
            width_after(300.0, -40.0, Side::Right, 200.0, 800.0),
            WidthChange::Set(340.0)
        );
    }

    #[test]
    fn the_width_stays_between_the_limits() {
        assert_eq!(
            width_after(300.0, 900.0, Side::Left, 200.0, 800.0),
            WidthChange::Set(800.0)
        );
        assert_eq!(
            width_after(300.0, -150.0, Side::Left, 200.0, 800.0),
            WidthChange::Set(200.0)
        );
        // up to half of the minimum it holds at the minimum, below that it collapses
        assert_eq!(
            width_after(300.0, -200.0, Side::Left, 200.0, 800.0),
            WidthChange::Set(200.0)
        );
        assert_eq!(
            width_after(300.0, -201.0, Side::Left, 200.0, 800.0),
            WidthChange::Collapse
        );
        assert_eq!(
            width_after(300.0, -300.0, Side::Left, 200.0, 800.0),
            WidthChange::Collapse
        );
        assert_eq!(
            width_after(300.0, f32::NAN, Side::Left, 200.0, 800.0),
            WidthChange::Collapse
        );
        // a max below the min never inverts the range
        assert_eq!(
            width_after(300.0, 0.0, Side::Left, 200.0, 100.0),
            WidthChange::Set(200.0)
        );
    }

    #[test]
    fn the_readout() {
        assert_eq!(readout(470.0), "470 px");
        assert_eq!(readout(469.6), "470 px");
    }
}
