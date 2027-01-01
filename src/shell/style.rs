// SPDX-License-Identifier: GPL-3.0-or-later
//! The one place where design tokens become iced values, plus the small look-alike parts the
//! shell and its tests share (chips and buttons of the mockups).

use crate::present_view::text;
use iced::widget::{button, container};
use iced::{border, Background, Border, Color, Element, Length, Padding};
use patina_tokens::{Rgba, Tokens};

use crate::fonts::{UI_FONT, UI_MEDIUM};

pub use crate::tokens_iced::{color, tone, with_alpha, Tone};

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
    outlined(
        t,
        text(label)
            .size(t.font.small)
            .font(UI_MEDIUM)
            .wrapping(text::Wrapping::None)
            .into(),
        msg,
    )
}

/// An outlined button that holds only an icon; `help` names it in a tooltip.
pub fn outline_icon_button<'a, M: Clone + 'a>(
    t: &Tokens,
    icon: crate::ui::Name,
    help: impl Into<String>,
    msg: M,
) -> Element<'a, M> {
    // As tall as the text of an outlined text button, so both kinds line up in a row.
    let side = t.font.small * 1.3;
    let glyph = container(crate::ui::icon::sized(icon, side, color(t.color.text)))
        .center_y(Length::Fixed(side));
    crate::tip::tip(
        outlined(t, glyph.into(), msg),
        help,
        crate::tip::Position::Bottom,
    )
}

fn outlined<'a, M: Clone + 'a>(t: &Tokens, content: Element<'a, M>, msg: M) -> Element<'a, M> {
    let (border_c, hover, fg, radius) = (
        color(t.color.border_strong),
        color(t.color.selected),
        color(t.color.text),
        t.radius.m,
    );
    button(content)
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
