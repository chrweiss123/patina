// SPDX-License-Identifier: GPL-3.0-or-later
//! The one place where design tokens become iced values, plus the small look-alike parts the
//! shell and its tests share (chips and buttons of the mockups).

use iced::widget::{button, container, text};
use iced::{border, Background, Border, Color, Element, Length, Padding};
use patina_tokens::{Rgba, Tokens};

use crate::fonts::{UI_FONT, UI_MEDIUM};

pub fn color(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, f32::from(c.a) / 255.0)
}

/// `c` with the given opacity (for overlays).
pub fn with_alpha(c: Rgba, a: f32) -> Color {
    Color { a, ..color(c) }
}

/// The colour family of a chip or badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Info,
    Yellow,
    Orange,
    Red,
    Purple,
}

/// Fill and text colour of a tone.
pub fn tone(t: &Tokens, tone: Tone) -> (Color, Color) {
    let c = &t.color;
    let (bg, fg) = match tone {
        Tone::Neutral => (c.surface_raised, c.text),
        Tone::Accent => (c.accent_bg, c.accent_text),
        Tone::Success => (c.success_bg, c.success_text),
        Tone::Info => (c.info_bg, c.info_text),
        Tone::Yellow => (c.yellow_bg, c.yellow_text),
        Tone::Orange => (c.orange_bg, c.orange_text),
        Tone::Red => (c.red_bg, c.red_text),
        Tone::Purple => (c.purple_bg, c.purple_text),
    };
    (color(bg), color(fg))
}

/// A field or badge of a header: a rounded fill with a short text.
pub fn chip<'a, M: 'a>(
    t: &Tokens,
    label: impl text::IntoFragment<'a>,
    tone_: Tone,
) -> Element<'a, M> {
    let (bg, fg) = tone(t, tone_);
    let radius = t.radius.m;
    container(
        text(label)
            .size(t.font.small)
            .font(UI_MEDIUM)
            .wrapping(text::Wrapping::None),
    )
    .padding(Padding::from([3.5, t.space.m]))
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        text_color: Some(fg),
        border: border::rounded(radius),
        ..container::Style::default()
    })
    .into()
}

/// A plain text in the muted colour (paths, hints).
pub fn muted<'a, M: 'a>(t: &Tokens, label: impl text::IntoFragment<'a>) -> Element<'a, M> {
    text(label)
        .size(t.font.small)
        .font(UI_FONT)
        .color(color(t.color.text_muted))
        .wrapping(text::Wrapping::None)
        .into()
}

/// An outlined button as in the mockups ("Compare", "Interfaces").
pub fn outline_button<'a, M: Clone + 'a>(
    t: &Tokens,
    label: impl text::IntoFragment<'a>,
    msg: M,
) -> Element<'a, M> {
    let (border_c, hover, fg, radius) = (
        color(t.color.border_strong),
        color(t.color.selected),
        color(t.color.text),
        t.radius.m,
    );
    button(
        text(label)
            .size(t.font.small)
            .font(UI_MEDIUM)
            .wrapping(text::Wrapping::None),
    )
    .padding(Padding::from([4.5, t.space.m]))
    .on_press(msg)
    .style(move |_, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then_some(Background::Color(hover)),
        text_color: fg,
        border: Border {
            color: border_c,
            width: 1.0,
            radius: radius.into(),
        },
        ..button::Style::default()
    })
    .into()
}

/// The status dot in front of a host name.
pub fn dot<'a, M: 'a>(c: Rgba) -> Element<'a, M> {
    container(text(""))
        .width(Length::Fixed(8.0))
        .height(Length::Fixed(8.0))
        .style(move |_| container::Style {
            background: Some(Background::Color(color(c))),
            border: border::rounded(4.0),
            ..container::Style::default()
        })
        .into()
}

/// The width of `label` in the UI font at `size` (what a tab or a bar item needs).
pub fn text_width(label: &str, size: f32, font: iced::Font) -> f32 {
    use iced::advanced::text::{self, Paragraph as _};
    type P = <iced::Renderer as text::Renderer>::Paragraph;
    let t = text::Text {
        content: label,
        bounds: iced::Size::INFINITE,
        size: iced::Pixels(size),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Basic,
        wrapping: text::Wrapping::None,
    };
    P::with_text(t).min_bounds().width.ceil()
}

/// How a label is drawn.
#[derive(Clone, Copy)]
pub struct Ink {
    pub size: f32,
    pub font: iced::Font,
    pub color: Color,
    pub centred: bool,
}

/// Draws `label` in the box `at`, left aligned (or centred) and centred vertically, clipped to
/// `clip`.
pub fn draw_label(
    renderer: &mut iced::Renderer,
    label: &str,
    at: iced::Rectangle,
    ink: Ink,
    clip: iced::Rectangle,
) {
    let Ink {
        size,
        font,
        color: c,
        centred,
    } = ink;
    use iced::advanced::text::{self, Renderer as _};
    renderer.fill_text(
        text::Text {
            content: label.to_owned(),
            bounds: at.size(),
            size: iced::Pixels(size),
            line_height: text::LineHeight::default(),
            font,
            align_x: if centred {
                text::Alignment::Center
            } else {
                text::Alignment::Default
            },
            align_y: iced::alignment::Vertical::Center,
            shaping: text::Shaping::Basic,
            wrapping: text::Wrapping::None,
        },
        if centred {
            iced::Point::new(at.center_x(), at.center_y())
        } else {
            iced::Point::new(at.x, at.center_y())
        },
        c,
        clip,
    );
}
