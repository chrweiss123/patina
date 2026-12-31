// SPDX-License-Identifier: GPL-3.0-or-later
//! The dialog frame: a header (optional tinted icon, title), a body, a row of buttons at the
//! right and an optional footnote. It is as wide as its content up to `max_width` and shrinks
//! with the window (no fixed width), so it stays usable in a resized window. `.modal(..)` puts
//! it on the dimmed layer.

use iced::widget::{column, container, row, space};
use iced::{Alignment, Element, Length};

use super::icon::{icon, Name};
use super::style::{boxed, label, Hue};
use super::tokens::tokens;
use crate::fonts;
use crate::overlay::{self, Place};

pub struct Dialog<'a, M> {
    title: String,
    mark: Option<(Name, Hue)>,
    body: Option<Element<'a, M>>,
    buttons: Vec<Element<'a, M>>,
    footnote: Option<String>,
    max_width: f32,
}

impl<'a, M: Clone + 'a> Dialog<'a, M> {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            mark: None,
            body: None,
            buttons: Vec::new(),
            footnote: None,
            max_width: 520.0,
        }
    }

    /// A tinted icon tile before the title (the warning mark of "Unsaved changes").
    pub fn mark(mut self, name: Name, hue: Hue) -> Self {
        self.mark = Some((name, hue));
        self
    }

    pub fn body(mut self, body: impl Into<Element<'a, M>>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// The buttons, left to right; the main action last.
    pub fn buttons(mut self, buttons: Vec<Element<'a, M>>) -> Self {
        self.buttons = buttons;
        self
    }

    pub fn footnote(mut self, text: impl Into<String>) -> Self {
        self.footnote = Some(text.into());
        self
    }

    /// The widest the frame gets, in design pixels (before the interface scale).
    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = width;
        self
    }

    /// On the dimmed layer, centred. `on_dismiss`: the message for a click beside the dialog
    /// (`None`: it stays open).
    pub fn modal(self, on_dismiss: Option<M>) -> Element<'a, M> {
        overlay::modal(Element::from(self), Place::Center, on_dismiss, 1.0)
    }
}

impl<'a, M: Clone + 'a> From<Dialog<'a, M>> for Element<'a, M> {
    fn from(d: Dialog<'a, M>) -> Self {
        let look = tokens();
        let c = &look.c;
        let mut head = row![].spacing(look.space.m).align_y(Alignment::Center);
        if let Some((name, hue)) = d.mark {
            let tone = hue.tone(&look);
            head = head.push(
                container(icon(name, 20.0, tone.text))
                    .padding(look.space.s)
                    .style(boxed(tone.soft, tone.soft, 0.0, look.radius.l)),
            );
        }
        head = head.push(label(d.title, look.font.heading, c.text).font(fonts::UI_SEMIBOLD));
        let mut col = column![head].spacing(look.space.l);
        if let Some(body) = d.body {
            col = col.push(body);
        }
        if !d.buttons.is_empty() {
            col = col.push(
                row![space::horizontal()]
                    .extend(d.buttons)
                    .spacing(look.space.m)
                    .align_y(Alignment::Center),
            );
        }
        if let Some(note) = d.footnote {
            col = col.push(label(note, look.font.small, c.muted));
        }
        container(col)
            .padding(look.space.xxl)
            .max_width(crate::theme::dim::scaled(d.max_width))
            .width(Length::Fill)
            .style(boxed(c.card, c.border_strong, 1.0, look.radius.xl))
            .into()
    }
}
