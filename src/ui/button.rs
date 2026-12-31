// SPDX-License-Identifier: GPL-3.0-or-later
//! Buttons: a text button in four kinds and an icon-only button that always carries its
//! label as a tooltip (the accessible name where iced has no other).

use iced::widget::{button, row, Button};
use iced::{Border, Color, Element, Padding};

use super::icon::{icon, Name};
use super::style::label;
use super::tokens::{mix, tokens, Look};
use crate::fonts;
use crate::present_view::text;
use crate::tip::{tip, Position};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The one main action of a view (accent fill).
    Primary,
    Secondary,
    /// Destructive: discard, remove.
    Danger,
    /// No fill until hovered (toolbars, rows).
    Ghost,
}

/// The style of a button of `kind`.
pub fn style(kind: Kind) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let look: Look = tokens();
        let c = &look.c;
        let (hot, down, off) = (
            status == button::Status::Hovered,
            status == button::Status::Pressed,
            status == button::Status::Disabled,
        );
        let (fill, fg, edge): (Option<Color>, Color, Color) = match kind {
            Kind::Primary if off => (Some(c.raised), c.disabled, c.border),
            Kind::Primary => (
                Some(if down {
                    c.accent.pressed
                } else if hot {
                    c.accent.hover
                } else {
                    c.accent.base
                }),
                c.accent.on,
                Color::TRANSPARENT,
            ),
            Kind::Secondary if off => (Some(c.raised), c.disabled, c.border),
            Kind::Secondary => (
                Some(if down || hot {
                    mix(c.raised, c.text, if down { 0.14 } else { 0.07 })
                } else {
                    c.raised
                }),
                c.text,
                c.border_strong,
            ),
            Kind::Danger if off => (Some(c.raised), c.disabled, c.border),
            Kind::Danger => (
                Some(if down || hot {
                    mix(c.danger.soft, c.danger.solid, if down { 0.3 } else { 0.15 })
                } else {
                    c.danger.soft
                }),
                c.danger.text,
                c.danger.solid,
            ),
            Kind::Ghost if off => (None, c.disabled, Color::TRANSPARENT),
            Kind::Ghost => (
                (hot || down).then_some(c.raised),
                if hot || down { c.text } else { c.muted },
                Color::TRANSPARENT,
            ),
        };
        button::Style {
            background: fill.map(iced::Background::Color),
            text_color: fg,
            border: Border {
                color: edge,
                width: if edge.a > 0.0 { 1.0 } else { 0.0 },
                radius: look.radius.l.into(),
            },
            shadow: iced::Shadow::default(),
            snap: false,
        }
    }
}

/// A text button; add `.on_press(message)` (no message: disabled).
pub fn button_of<'a, M: Clone + 'a>(label_text: impl Into<String>, kind: Kind) -> Button<'a, M> {
    let look = tokens();
    button(
        text(label_text.into())
            .size(look.font.body)
            .font(fonts::UI_MEDIUM),
    )
    .padding(Padding::from([look.space.s + look.space.xxs, look.space.l]))
    .style(style(kind))
}

/// A text button with an icon before the label.
pub fn button_icon<'a, M: Clone + 'a>(
    name: Name,
    label_text: impl Into<String>,
    kind: Kind,
) -> Button<'a, M> {
    let look = tokens();
    let fg = match kind {
        Kind::Primary => look.c.accent.on,
        Kind::Danger => look.c.danger.text,
        _ => look.c.text,
    };
    button(
        row![
            icon(name, 16.0, fg),
            label(label_text, look.font.body, fg).font(fonts::UI_MEDIUM)
        ]
        .spacing(look.space.s)
        .align_y(iced::Alignment::Center),
    )
    .padding(Padding::from([look.space.s + look.space.xxs, look.space.l]))
    .style(style(kind))
}

/// An icon-only button. `help` is its name: shown as a tooltip and the one text a screen
/// reader (or a person who does not know the icon) gets. `on_press` of `None` disables it.
pub fn icon_button<'a, M: Clone + 'a>(
    name: Name,
    help: impl Into<String>,
    kind: Kind,
    on_press: Option<M>,
) -> Element<'a, M> {
    let look = tokens();
    let fg = match kind {
        Kind::Primary => look.c.accent.on,
        Kind::Danger => look.c.danger.text,
        Kind::Ghost | Kind::Secondary => look.c.muted,
    };
    let inner = button(icon(name, 16.0, fg))
        .padding(Padding::from(look.space.s))
        .style(style(kind))
        .on_press_maybe(on_press);
    tip(inner, help, Position::Bottom)
}
