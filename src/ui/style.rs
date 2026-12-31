// SPDX-License-Identifier: GPL-3.0-or-later
//! What the blocks share: the hue of a badge, a notice or a tone, a container style from the
//! tokens, the focus ring and a text helper. Blocks call these; so can other code.

use iced::widget::container;
use iced::{Background, Border, Color, Element};

use super::tokens::{Look, Tone};
use crate::present_view::text;

/// A colour family for badges, pills, notices and dots. `Danger` is red, `Warning` yellow,
/// `Info` blue, `Purple` the "touch" colour, `Accent` the user's accent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hue {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
    Info,
    Purple,
}

impl Hue {
    /// The hue a design token name stands for (`success`, `danger`, ...); `None` for any other
    /// text, so a plugin can never name a raw colour.
    pub fn named(name: &str) -> Option<Hue> {
        Some(match name {
            "accent" => Hue::Accent,
            "success" => Hue::Success,
            "warning" => Hue::Warning,
            "danger" => Hue::Danger,
            "info" => Hue::Info,
            "purple" => Hue::Purple,
            _ => return None,
        })
    }

    pub const ALL: [Hue; 7] = [
        Hue::Neutral,
        Hue::Accent,
        Hue::Success,
        Hue::Warning,
        Hue::Danger,
        Hue::Info,
        Hue::Purple,
    ];

    /// The tone (soft fill, text on it, solid) of this hue.
    pub fn tone(self, look: &Look) -> Tone {
        let c = &look.c;
        match self {
            Hue::Neutral => Tone {
                solid: c.muted,
                soft: c.raised,
                text: c.text,
            },
            Hue::Accent => Tone {
                solid: c.accent.base,
                soft: c.accent.soft,
                text: c.accent.text,
            },
            Hue::Success => c.success,
            Hue::Warning => c.warning,
            Hue::Danger => c.danger,
            Hue::Info => c.info,
            Hue::Purple => c.purple,
        }
    }
}

/// A container style: `fill`, a `border` of `width` and a corner `radius`.
pub fn boxed(
    fill: Color,
    border: Color,
    width: f32,
    radius: f32,
) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(fill)),
        border: Border {
            color: border,
            width,
            radius: radius.into(),
        },
        ..container::Style::default()
    }
}

/// `element` with the keyboard focus ring around it while `focused` (nothing moves when it
/// appears). iced buttons and switches do not report keyboard focus themselves: the caller's
/// focus handling (`focus.rs`) says which one is focused.
pub fn ring<'a, M: 'a>(
    element: impl Into<Element<'a, M>>,
    focused: bool,
    radius: f32,
) -> Element<'a, M> {
    crate::focus::ring(element, focused, radius)
}

/// A line of text in `color`.
pub fn label<'a>(content: impl Into<String>, size: f32, color: Color) -> iced::widget::Text<'a> {
    text(content.into()).size(size).color(color)
}
