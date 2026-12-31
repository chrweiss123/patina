// SPDX-License-Identifier: GPL-3.0-or-later
//! The segmented control: "Off | For patterns | For all systems". One segment is selected
//! (accent soft fill, strong text); the rest are muted. Segments share the width equally, or
//! take only what their label needs with `.compact()`.

use iced::widget::{button, container, row};
use iced::{Border, Color, Element, Length, Padding};

use super::style::{boxed, ring};
use super::tokens::{tokens, Look};
use crate::fonts;
use crate::present_view::text;

pub struct Segmented<'a, T, M> {
    options: Vec<(T, String)>,
    selected: T,
    on_select: Box<dyn Fn(T) -> M + 'a>,
    focused: bool,
    compact: bool,
    group: Option<u32>,
}

impl<'a, T: Copy + PartialEq + 'a, M: Clone + 'a> Segmented<'a, T, M> {
    /// `options`: value and label. `selected` is the current value.
    pub fn new(options: Vec<(T, String)>, selected: T, on_select: impl Fn(T) -> M + 'a) -> Self {
        Self {
            options,
            selected,
            on_select: Box::new(on_select),
            focused: false,
            compact: false,
            group: None,
        }
    }

    /// Draw the keyboard focus ring around the control.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Each segment is a stop of the keyboard focus in radio group `group` (`focus::new_group`):
    /// the arrow keys move between them and choose, Tab stops at the chosen one. The ring is
    /// drawn on the focused segment; `.focused(..)` is not used then.
    pub fn focus_group(mut self, group: u32) -> Self {
        self.group = Some(group);
        self
    }

    /// Segments as wide as their labels (a row such as "1 min 5 min 15 min").
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
}

fn segment_style(selected: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let look: Look = tokens();
        let c = &look.c;
        let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if selected {
                Some(c.accent.soft.into())
            } else if hot {
                Some(c.raised.into())
            } else {
                None
            },
            text_color: if selected || hot { c.text } else { c.muted },
            border: Border {
                color: if selected {
                    c.accent.base
                } else {
                    Color::TRANSPARENT
                },
                width: if selected { 1.0 } else { 0.0 },
                radius: look.radius.m.into(),
            },
            shadow: iced::Shadow::default(),
            snap: false,
        }
    }
}

impl<'a, T: Copy + PartialEq + 'a, M: Clone + 'static> From<Segmented<'a, T, M>>
    for Element<'a, M>
{
    fn from(s: Segmented<'a, T, M>) -> Self {
        let look = tokens();
        let c = &look.c;
        let width = if s.compact {
            Length::Shrink
        } else {
            Length::Fill
        };
        let segments = s.options.into_iter().map(|(value, name)| {
            let on = value == s.selected;
            let label = text(name)
                .size(look.font.body)
                .font(if on {
                    fonts::UI_SEMIBOLD
                } else {
                    fonts::UI_FONT
                })
                .center();
            let message = (s.on_select)(value);
            let seg = button(label)
                .width(width)
                .padding(Padding::from([look.space.s, look.space.l]))
                .style(segment_style(on))
                .on_press(message.clone());
            match s.group {
                Some(group) => crate::focus::control(
                    seg,
                    crate::focus::Spec::radio(group, on, message),
                    look.radius.m,
                ),
                None => Element::from(seg),
            }
        });
        let track = container(row(segments).spacing(look.space.xxs).width(width))
            .padding(look.space.xxs + 1.0)
            .width(width)
            .style(boxed(c.inset, c.border_strong, 1.0, look.radius.l + 3.0));
        ring(track, s.focused, look.radius.l + 3.0)
    }
}
