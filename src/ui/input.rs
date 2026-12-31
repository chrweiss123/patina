// SPDX-License-Identifier: GPL-3.0-or-later
//! The look of a text field: inset fill, a strong edge, the accent edge while it has the
//! focus. Use it with `text_input(..).style(ui::input_style(radius))`.

use iced::{Background, Border};

use crate::present_view::text_input;

use super::tokens::tokens;

/// The style of a text field with corner `radius` (design pixels already scaled, e.g.
/// `tokens().radius.l`).
pub fn input_style(radius: f32) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let look = tokens();
        let c = &look.c;
        let focused = matches!(status, text_input::Status::Focused { .. });
        let hot = matches!(status, text_input::Status::Hovered);
        text_input::Style {
            background: Background::Color(c.inset),
            border: Border {
                color: if focused {
                    c.accent.base
                } else if hot {
                    c.muted
                } else {
                    c.border_strong
                },
                width: 1.0,
                radius: radius.into(),
            },
            icon: c.muted,
            placeholder: c.muted,
            value: c.text,
            selection: c.accent.soft,
        }
    }
}
