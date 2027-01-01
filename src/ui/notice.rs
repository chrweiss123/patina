// SPDX-License-Identifier: GPL-3.0-or-later
//! Messages to the user: the inline notice (info, success, warning, error), the empty state of
//! a list or page and the toast with an action ("Saved · Undo").

use std::time::Duration;

use iced::widget::{button, column, container, row, space};
use iced::{Alignment, Border, Element, Length, Padding};

use super::button::{icon_button, Kind};
use super::icon::{icon, Name};
use super::style::{boxed, label, Hue};
use super::tokens::tokens;
use crate::fonts;
use crate::i18n::tr;

/// How long a toast with an action stays (long enough to reach "Undo").
pub const TOAST_FOR: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Success,
    Warning,
    Error,
}

impl Severity {
    pub const ALL: [Severity; 4] = [
        Severity::Info,
        Severity::Success,
        Severity::Warning,
        Severity::Error,
    ];

    pub fn hue(self) -> Hue {
        match self {
            Severity::Info => Hue::Info,
            Severity::Success => Hue::Success,
            Severity::Warning => Hue::Warning,
            Severity::Error => Hue::Danger,
        }
    }

    pub fn icon(self) -> Name {
        match self {
            Severity::Info => Name::Info,
            Severity::Success => Name::Check,
            Severity::Warning => Name::Warning,
            Severity::Error => Name::Error,
        }
    }
}

/// An inline message: icon, optional bold title, text and an optional action button.
pub struct Notice<'a, M> {
    severity: Severity,
    text: String,
    title: Option<String>,
    action: Option<Element<'a, M>>,
}

impl<'a, M: 'a> Notice<'a, M> {
    pub fn new(severity: Severity, text: impl Into<String>) -> Self {
        Self {
            severity,
            text: text.into(),
            title: None,
            action: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn action(mut self, action: impl Into<Element<'a, M>>) -> Self {
        self.action = Some(action.into());
        self
    }
}

impl<'a, M: 'a> From<Notice<'a, M>> for Element<'a, M> {
    fn from(n: Notice<'a, M>) -> Self {
        let look = tokens();
        let tone = n.severity.hue().tone(&look);
        let mut body = column![].spacing(look.space.xxs).width(Length::Fill);
        if let Some(title) = n.title {
            body = body.push(label(title, look.font.body, tone.text).font(fonts::UI_SEMIBOLD));
        }
        body = body.push(label(n.text, look.font.body, tone.text));
        let mut line = row![icon(n.severity.icon(), 18.0, tone.text), body]
            .spacing(look.space.m)
            .align_y(Alignment::Start);
        if let Some(action) = n.action {
            line = line.push(action);
        }
        container(line)
            .padding(Padding::from([look.space.m, look.space.l]))
            .width(Length::Fill)
            .style(boxed(tone.soft, tone.solid, 1.0, look.radius.l))
            .into()
    }
}

/// What a list or page shows when there is nothing yet: an icon, a title, a hint and an
/// optional action ("New secret").
pub struct EmptyState<'a, M> {
    icon: Name,
    title: String,
    hint: Option<String>,
    action: Option<Element<'a, M>>,
}

impl<'a, M: 'a> EmptyState<'a, M> {
    pub fn new(icon: Name, title: impl Into<String>) -> Self {
        Self {
            icon,
            title: title.into(),
            hint: None,
            action: None,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn action(mut self, action: impl Into<Element<'a, M>>) -> Self {
        self.action = Some(action.into());
        self
    }
}

impl<'a, M: 'a> From<EmptyState<'a, M>> for Element<'a, M> {
    fn from(e: EmptyState<'a, M>) -> Self {
        let look = tokens();
        let c = &look.c;
        let mut col = column![
            icon(e.icon, 32.0, c.muted),
            label(e.title, look.font.heading, c.text).font(fonts::UI_SEMIBOLD),
        ]
        .spacing(look.space.m)
        .align_x(Alignment::Center);
        if let Some(hint) = e.hint {
            col = col.push(label(hint, look.font.body, c.muted).center());
        }
        if let Some(action) = e.action {
            col = col.push(action);
        }
        container(col.max_width(look.font.body * 28.0))
            .padding(look.space.xxl)
            .center_x(Length::Fill)
            .into()
    }
}

/// "Saved · Undo": a pill with a check, the text, an optional action link and a close button.
/// The caller keeps the toast for [`TOAST_FOR`] and removes it on `dismiss`.
pub fn toast<'a, M: Clone + 'a>(
    text: impl Into<String>,
    action: Option<(String, M)>,
    dismiss: M,
) -> Element<'a, M> {
    let look = tokens();
    let c = &look.c;
    let mut line = row![
        icon(Name::Check, 16.0, c.success.text),
        label(text, look.font.body, c.text)
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center);
    if let Some((name, message)) = action {
        line = line.push(link(name, message));
    }
    line = line
        .push(space::horizontal().width(look.space.xs))
        .push(icon_button(
            Name::Close,
            tr("Close"),
            Kind::Ghost,
            Some(dismiss),
        ));
    container(line)
        .padding(Padding::from([look.space.xs, look.space.l]))
        .style(boxed(c.raised, c.border_strong, 1.0, look.radius.l))
        .into()
}

/// A text-only action in the accent colour ("Undo", "reset").
pub fn link<'a, M: Clone + 'a>(text: impl Into<String>, on_press: M) -> Element<'a, M> {
    let look = tokens();
    linked(
        label(text, look.font.body, look.c.accent.text)
            .font(fonts::UI_MEDIUM)
            .into(),
        on_press,
    )
}

/// A link that leaves Patina (it opens the browser): the text with the link icon after it.
pub fn link_out<'a, M: Clone + 'a>(text: impl Into<String>, on_press: M) -> Element<'a, M> {
    let look = tokens();
    linked(
        iced::widget::row![
            label(text, look.font.body, look.c.accent.text).font(fonts::UI_MEDIUM),
            super::icon(super::Name::Link, 14.0, look.c.accent.text)
        ]
        .spacing(look.space.xs)
        .align_y(iced::Alignment::Center)
        .into(),
        on_press,
    )
}

fn linked<'a, M: Clone + 'a>(content: Element<'a, M>, on_press: M) -> Element<'a, M> {
    let look = tokens();
    button(content)
        .padding(Padding::from([look.space.xxs, look.space.xs]))
        .style(move |_, status| {
            let look = tokens();
            let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hot.then(|| look.c.accent.soft.into()),
                text_color: look.c.accent.text,
                border: Border {
                    radius: look.radius.s.into(),
                    ..Border::default()
                },
                shadow: iced::Shadow::default(),
                snap: false,
            }
        })
        .on_press(on_press)
        .into()
}
