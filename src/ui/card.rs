// SPDX-License-Identifier: GPL-3.0-or-later
//! The card: a section of a page with an optional title, subtitle and a control at the top
//! right (a "Groups …" button), around any body.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Length};

use super::style::{boxed, label};
use super::tokens::tokens;
use crate::fonts;

pub struct Card<'a, M> {
    body: Element<'a, M>,
    title: Option<String>,
    subtitle: Option<String>,
    action: Option<Element<'a, M>>,
}

impl<'a, M: 'a> Card<'a, M> {
    pub fn new(body: impl Into<Element<'a, M>>) -> Self {
        Self {
            body: body.into(),
            title: None,
            subtitle: None,
            action: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// A control at the right end of the title row.
    pub fn action(mut self, action: impl Into<Element<'a, M>>) -> Self {
        self.action = Some(action.into());
        self
    }
}

impl<'a, M: 'a> From<Card<'a, M>> for Element<'a, M> {
    fn from(card: Card<'a, M>) -> Self {
        let look = tokens();
        let c = &look.c;
        let mut parts: Vec<Element<'a, M>> = Vec::new();
        if card.title.is_some() || card.action.is_some() {
            let mut head = column![].spacing(look.space.xs).width(Length::Fill);
            if let Some(title) = card.title {
                head = head.push(label(title, look.font.heading, c.text).font(fonts::UI_SEMIBOLD));
            }
            if let Some(subtitle) = card.subtitle {
                head = head.push(label(subtitle, look.font.body, c.muted));
            }
            let mut top = row![head].spacing(look.space.m).align_y(Alignment::Start);
            if let Some(action) = card.action {
                top = top.push(action);
            }
            parts.push(top.into());
        } else if let Some(subtitle) = card.subtitle {
            parts.push(label(subtitle, look.font.body, c.muted).into());
        }
        parts.push(card.body);
        container(column(parts).spacing(look.space.l))
            .padding(look.space.xl)
            .width(Length::Fill)
            .style(boxed(c.card, c.border, 1.0, look.radius.xl))
            .into()
    }
}
