// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame of a pane: a header row (fields on the left, buttons on the right, a "more"
//! button at the end; what does not fit is dropped, see [`super::bar`]), the body, an optional
//! footer row, rounded corners and the focus ring. The header is the handle for dragging the
//! pane. Colours and spacing come from the tokens.

use iced::widget::{column, container, Id};
use iced::{border, Background, Border, Element, Length, Padding};
use patina_ids::PaneId;
use patina_tokens::Tokens;

use super::bar::bar;
use super::drag::drag_source;
use super::split::Sink;
use super::style::{color, outline_icon_button};
use super::{Payload, ShellMsg};

/// The widget id of the frame of `pane` (what the offscreen tests look for).
pub fn frame_id(pane: PaneId) -> Id {
    Id::from(format!("pane-{}", pane.0))
}

pub struct Frame<'a, M> {
    pub pane: PaneId,
    pub focused: bool,
    /// Header fields from the left (the first is kept longest) and buttons from the right.
    pub left: Vec<Element<'a, M>>,
    pub right: Vec<Element<'a, M>>,
    /// Show the "more" button (its menu is the caller's, on `ShellMsg::HeaderMore`).
    pub more: bool,
    pub body: Element<'a, M>,
    /// Footer items; no footer when both are empty.
    pub footer_left: Vec<Element<'a, M>>,
    pub footer_right: Vec<Element<'a, M>>,
}

/// The frame as an element; its size is the area it is given.
pub fn pane_frame<'a, M: Clone + 'a>(
    t: &Tokens,
    f: Frame<'a, M>,
    sink: Sink<'a, M>,
) -> Element<'a, M> {
    let c = t.color;
    let (r_outer, s) = (t.radius.l, t.space);
    let inner = (r_outer - 1.0).max(0.0);
    let more = f.more.then(|| {
        outline_icon_button(
            t,
            crate::ui::Name::More,
            crate::i18n::tr("More"),
            sink(ShellMsg::HeaderMore { pane: f.pane }),
        )
    });
    let header = bar(f.left, f.right, more, s.s, Padding::from([s.s, s.m]), 34.0);
    let header = container(drag_source(header, Payload::Pane(f.pane), sink.clone()))
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(color(c.pane_header))),
            border: Border {
                radius: border::top(inner),
                ..Border::default()
            },
            ..container::Style::default()
        });
    let rule = || {
        container("")
            .width(Length::Fill)
            .height(Length::Fixed(1.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(color(c.border))),
                ..container::Style::default()
            })
    };
    let body = container(f.body)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| container::Style {
            background: Some(Background::Color(color(c.pane))),
            ..container::Style::default()
        });
    let mut col = column![header, rule(), body];
    if !(f.footer_left.is_empty() && f.footer_right.is_empty()) {
        let footer = container(bar(
            f.footer_left,
            f.footer_right,
            None,
            s.m,
            Padding::from([s.xs + 2.0, s.m]),
            28.0,
        ))
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(color(c.pane_header))),
            border: Border {
                radius: border::bottom(inner),
                ..Border::default()
            },
            ..container::Style::default()
        });
        col = col.push(rule()).push(footer);
    }
    let ring = if f.focused { c.accent } else { c.border };
    // 1 px of padding: the border is drawn first and the header must not paint over it
    container(col)
        .padding(1.0)
        .id(frame_id(f.pane))
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| container::Style {
            border: Border {
                color: color(ring),
                width: 1.0,
                radius: r_outer.into(),
            },
            ..container::Style::default()
        })
        .into()
}
