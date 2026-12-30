// SPDX-License-Identifier: GPL-3.0-or-later
//! Markdown blocks as iced widgets. Links are text with an underline; a click is a
//! [`Msg::Link`] and nothing else, so the owner decides (link checks). Images are the ones
//! the owner loaded next to the file, else their alt text.

use crate::present_view::span;
use iced::widget::text::{Span, Wrapping};
use iced::widget::{column, container, image as picture, rich_text, row, scrollable, space};
use iced::{border, Background, Border, Element, Font, Length, Padding};
use patina_tokens::Tokens;

use super::{Msg, State};
use crate::fonts::{TERMINAL_FONT, UI_FONT, UI_SEMIBOLD};
use crate::modules::preview::markdown::{Align, Block, Document, Inline, Table};
use crate::shell::style::color;

/// The text column is no wider than this (design pixels).
const MEASURE: f32 = 820.0;

pub fn view<'a>(s: &'a State, m: &'a Document, t: &Tokens) -> Element<'a, Msg> {
    let body = column(blocks(s, &m.blocks, t, 0)).spacing(t.space.l);
    scrollable(
        container(container(body).max_width(MEASURE))
            .padding(Padding::from([t.space.xl, t.space.xl]))
            .width(Length::Fill),
    )
    .id(s.scroll_id())
    .direction(scrollable::Direction::Both {
        vertical: crate::theme::scrollbar(),
        horizontal: crate::theme::scrollbar(),
    })
    .on_scroll(|v| {
        let o = v.absolute_offset();
        Msg::Scrolled(o.x, o.y, v.bounds().height)
    })
    .style(crate::theme::scrollbar_style)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

#[derive(Clone, Default)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    /// The visible text of the link and its target.
    link: Option<(String, String)>,
}

fn spans<'a>(
    v: &'a [Inline],
    st: &Style,
    t: &Tokens,
    out: &mut Vec<Span<'a, (String, String), Font>>,
) {
    for i in v {
        match i {
            Inline::Text(x) => out.push(styled(span(x.as_str()), st, t)),
            Inline::Code(x) => out.push(
                span(x.as_str())
                    .font(TERMINAL_FONT)
                    .size(t.font.mono_size)
                    .color(color(t.color.accent_text))
                    .background(Background::Color(color(t.color.surface_raised)))
                    .border(border::rounded(t.radius.s))
                    .padding(Padding::from([0.0, 3.0])),
            ),
            Inline::Emph(x) => spans(
                x,
                &Style {
                    italic: true,
                    ..st.clone()
                },
                t,
                out,
            ),
            Inline::Strong(x) => spans(
                x,
                &Style {
                    bold: true,
                    ..st.clone()
                },
                t,
                out,
            ),
            Inline::Strike(x) => spans(
                x,
                &Style {
                    strike: true,
                    ..st.clone()
                },
                t,
                out,
            ),
            Inline::Link { text, url } => spans(
                text,
                &Style {
                    link: Some((crate::modules::preview::markdown::plain(text), url.clone())),
                    ..st.clone()
                },
                t,
                out,
            ),
            Inline::Image { alt, .. } => {
                let label = if alt.is_empty() {
                    "image".to_owned()
                } else {
                    alt.clone()
                };
                out.push(
                    styled(span(format!("[{label}]")), st, t).color(color(t.color.text_muted)),
                );
            }
            Inline::Break => out.push(span("\n")),
        }
    }
}

fn styled<'a>(
    sp: Span<'a, (String, String), Font>,
    st: &Style,
    t: &Tokens,
) -> Span<'a, (String, String), Font> {
    let mut sp = sp;
    if st.bold {
        sp = sp.font(UI_SEMIBOLD);
    }
    if st.italic {
        sp = sp.font(Font {
            style: iced::font::Style::Italic,
            weight: if st.bold {
                iced::font::Weight::Semibold
            } else {
                iced::font::Weight::Normal
            },
            ..UI_FONT
        });
        sp = sp.color(color(t.color.accent_text));
    }
    if st.strike {
        sp = sp.strikethrough(true).color(color(t.color.text_muted));
    }
    if let Some(url) = &st.link {
        sp = sp
            .link(url.clone())
            .underline(true)
            .color(color(t.color.accent));
    }
    sp
}

fn images<'a>(v: &'a [Inline], out: &mut Vec<(&'a str, &'a str)>) {
    for i in v {
        match i {
            Inline::Image { alt, url } => out.push((alt, url)),
            Inline::Emph(x) | Inline::Strong(x) | Inline::Strike(x) => images(x, out),
            Inline::Link { text, .. } => images(text, out),
            _ => {}
        }
    }
}

fn paragraph<'a>(
    s: &'a State,
    v: &'a [Inline],
    size: f32,
    font: Font,
    c: iced::Color,
    t: &Tokens,
) -> Element<'a, Msg> {
    let mut sp = Vec::new();
    spans(v, &Style::default(), t, &mut sp);
    let mut imgs = Vec::new();
    images(v, &mut imgs);
    let loaded: Vec<Element<'a, Msg>> = imgs
        .into_iter()
        .filter_map(|(_, url)| s.images.get(url).and_then(Option::as_ref))
        .map(|h| -> Element<'a, Msg> {
            if crate::present_view::generation().is_some() {
                return crate::present_view::text(
                    crate::i18n::tr(crate::graphics::paint::HIDDEN_LABEL).to_owned(),
                )
                .size(size)
                .color(color(t.color.text_muted))
                .into();
            }
            container(picture(h.clone()).content_fit(iced::ContentFit::ScaleDown))
                .max_width(MEASURE)
                .into()
        })
        .collect();
    let text = rich_text(sp)
        .size(size)
        .font(font)
        .color(c)
        .line_height(1.5)
        .wrapping(Wrapping::WordOrGlyph)
        .on_link_click(|(text, url)| Msg::Link(text, url));
    if loaded.is_empty() {
        text.into()
    } else {
        column![text].extend(loaded).spacing(t.space.m).into()
    }
}

fn blocks<'a>(s: &'a State, v: &'a [Block], t: &Tokens, depth: usize) -> Vec<Element<'a, Msg>> {
    v.iter().map(|b| block(s, b, t, depth)).collect()
}

fn block<'a>(s: &'a State, b: &'a Block, t: &Tokens, depth: usize) -> Element<'a, Msg> {
    let body = t.font.ui_size + 1.0;
    match b {
        Block::Heading(level, v) => {
            let size = match level {
                1 => 24.0,
                2 => 19.0,
                3 => 16.0,
                _ => body,
            };
            let h = paragraph(s, v, size, UI_SEMIBOLD, color(t.color.text), t);
            if *level <= 2 {
                let line = color(t.color.border);
                container(column![
                    h,
                    space::vertical().height(Length::Fixed(t.space.s)),
                    container("")
                        .width(Length::Fill)
                        .height(Length::Fixed(1.0))
                        .style(move |_| container::Style {
                            background: Some(Background::Color(line)),
                            ..container::Style::default()
                        })
                ])
                .into()
            } else {
                h
            }
        }
        Block::Para(v) => paragraph(s, v, body, UI_FONT, color(t.color.text), t),
        Block::Code { lines, .. } => {
            let fill_c = color(t.color.pane_header);
            let line_c = color(t.color.border);
            let r = t.radius.m;
            let text = lines
                .iter()
                .map(|l| if l.is_empty() { " " } else { l.as_str() })
                .collect::<Vec<_>>()
                .join("\n");
            container(
                scrollable(
                    crate::present_view::text(text)
                        .font(TERMINAL_FONT)
                        .size(t.font.mono_size)
                        .wrapping(Wrapping::None),
                )
                .direction(scrollable::Direction::Horizontal(crate::theme::scrollbar())),
            )
            .padding(t.space.l)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(fill_c)),
                border: Border {
                    color: line_c,
                    width: 1.0,
                    radius: r.into(),
                },
                ..container::Style::default()
            })
            .into()
        }
        Block::Quote(v) => {
            let bar = color(t.color.border_strong);
            row![
                container("")
                    .width(Length::Fixed(3.0))
                    .height(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(bar)),
                        border: border::rounded(2.0),
                        ..container::Style::default()
                    }),
                column(blocks(s, v, t, depth + 1)).spacing(t.space.m),
            ]
            .spacing(t.space.l)
            .height(Length::Shrink)
            .into()
        }
        Block::List { start, items } => {
            let mut rows: Vec<Element<'a, Msg>> = Vec::new();
            for (n, item) in items.iter().enumerate() {
                let marker = match (item.checked, start) {
                    (Some(true), _) => "☑".to_owned(),
                    (Some(false), _) => "☐".to_owned(),
                    (None, Some(first)) => format!("{}.", first + n as u64),
                    (None, None) => if depth.is_multiple_of(2) {
                        "•"
                    } else {
                        "◦"
                    }
                    .to_owned(),
                };
                rows.push(
                    row![
                        container(
                            crate::present_view::text(marker)
                                .size(body)
                                .line_height(1.5)
                                .color(color(t.color.text_muted))
                        )
                        .width(Length::Fixed(26.0))
                        .align_x(iced::alignment::Horizontal::Right),
                        column(blocks(s, &item.blocks, t, depth + 1)).spacing(t.space.s),
                    ]
                    .spacing(t.space.m)
                    .into(),
                );
            }
            column(rows).spacing(t.space.s).into()
        }
        Block::Rule => {
            let line = color(t.color.border_strong);
            container("")
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(line)),
                    ..container::Style::default()
                })
                .into()
        }
        Block::Table(tb) => table(s, tb, t),
    }
}

fn table<'a>(s: &'a State, tb: &'a Table, t: &Tokens) -> Element<'a, Msg> {
    let body = t.font.ui_size + 1.0;
    let line = color(t.color.border);
    let head_fill = color(t.color.pane_header);
    let align = |i: usize| match tb.align.get(i) {
        Some(Align::Center) => iced::alignment::Horizontal::Center,
        Some(Align::Right) => iced::alignment::Horizontal::Right,
        _ => iced::alignment::Horizontal::Left,
    };
    let make_row = |cells: &'a [Vec<Inline>], head: bool| -> Element<'a, Msg> {
        let cells = cells.iter().enumerate().map(|(i, c)| {
            container(paragraph(
                s,
                c,
                body,
                if head { UI_SEMIBOLD } else { UI_FONT },
                color(t.color.text),
                t,
            ))
            .width(Length::FillPortion(1))
            .align_x(align(i))
            .padding(Padding::from([t.space.s, t.space.m]))
            .into()
        });
        container(row(cells))
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: head.then_some(Background::Color(head_fill)),
                border: Border {
                    color: line,
                    width: 0.0,
                    radius: 0.0.into(),
                },
                ..container::Style::default()
            })
            .into()
    };
    let mut col = column![make_row(&tb.head, true)];
    for r in &tb.rows {
        col = col.push(
            container("")
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(line)),
                    ..container::Style::default()
                }),
        );
        col = col.push(make_row(r, false));
    }
    container(col)
        .width(Length::Fill)
        .style(move |_| container::Style {
            border: Border {
                color: line,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}
