// SPDX-License-Identifier: GPL-3.0-or-later
//! The parts of a settings-style page: the page header, a navigation item and a field row
//! (label, help, control, "Default: …" and "changed · reset").

use iced::widget::{button, column, container, row, space};
use iced::{Alignment, Border, Element, Length, Padding};

use super::icon::{icon, Name};
use super::notice::link;
use super::style::{label, ring};
use super::tokens::tokens;
use crate::fonts;
use crate::i18n::tr;
use crate::tip::{tip, Position};

/// Title and one line of description, with an optional control at the right.
pub fn page_header<'a, M: 'a>(
    title: impl Into<String>,
    description: impl Into<String>,
    trailing: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let look = tokens();
    let c = &look.c;
    let mut line = row![column![
        label(title, look.font.title, c.text).font(fonts::UI_SEMIBOLD),
        label(description, look.font.body, c.muted),
    ]
    .spacing(look.space.xs)
    .width(Length::Fill)]
    .align_y(Alignment::Center);
    if let Some(t) = trailing {
        line = line.push(t);
    }
    line.into()
}

/// An entry of the navigation at the left: icon, label, a lock on pages whose changes are
/// confirmed first. `sub` indents it under its parent.
pub struct NavItem<M> {
    icon: Name,
    label: String,
    on_press: M,
    selected: bool,
    locked: bool,
    sub: bool,
    focused: bool,
}

impl<M: Clone> NavItem<M> {
    pub fn new(icon: Name, label: impl Into<String>, on_press: M) -> Self {
        Self {
            icon,
            label: label.into(),
            on_press,
            selected: false,
            locked: false,
            sub: false,
            focused: false,
        }
    }

    pub fn selected(mut self, v: bool) -> Self {
        self.selected = v;
        self
    }

    pub fn locked(mut self, v: bool) -> Self {
        self.locked = v;
        self
    }

    pub fn sub(mut self, v: bool) -> Self {
        self.sub = v;
        self
    }

    /// Draw the keyboard focus ring.
    pub fn focused(mut self, v: bool) -> Self {
        self.focused = v;
        self
    }
}

impl<'a, M: Clone + 'a> From<NavItem<M>> for Element<'a, M> {
    fn from(n: NavItem<M>) -> Self {
        let look = tokens();
        let c = &look.c;
        let selected = n.selected;
        let fg = if selected { c.text } else { c.muted };
        let mut line = row![
            icon(n.icon, 18.0, if selected { c.accent.text } else { c.muted }),
            label(n.label, look.font.body, fg)
                .font(if selected {
                    fonts::UI_MEDIUM
                } else {
                    fonts::UI_FONT
                })
                .width(Length::Fill),
        ]
        .spacing(look.space.m)
        .align_y(Alignment::Center);
        if n.locked {
            line = line.push(tip(
                icon(Name::Lock, 14.0, c.muted),
                tr("Changes are confirmed first"),
                Position::Right,
            ));
        }
        let indent = if n.sub { look.space.xl } else { 0.0 };
        let item = button(line)
            .width(Length::Fill)
            .padding(Padding::from([look.space.s + look.space.xxs, look.space.m]))
            .style(move |_, status| {
                let look = tokens();
                let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: if selected {
                        Some(look.c.accent.soft.into())
                    } else if hot {
                        Some(look.c.raised.into())
                    } else {
                        None
                    },
                    text_color: if selected || hot {
                        look.c.text
                    } else {
                        look.c.muted
                    },
                    border: Border {
                        radius: look.radius.l.into(),
                        ..Border::default()
                    },
                    shadow: iced::Shadow::default(),
                    snap: false,
                }
            })
            .on_press(n.on_press);
        container(ring(item, n.focused, look.radius.l))
            .padding(Padding::ZERO.left(indent))
            .width(Length::Fill)
            .into()
    }
}

/// Puts a control into something else (a page puts the "reset" link into its keyboard focus).
type Wrap<'a, M> = Box<dyn Fn(Element<'a, M>) -> Element<'a, M> + 'a>;

/// A setting: label and help at the left, the control at the right; below, "Default: X" and,
/// when the value differs from the default, "changed · reset" (which sends `on_reset`).
pub struct Field<'a, M> {
    label: String,
    control: Element<'a, M>,
    help: Option<String>,
    default_text: Option<String>,
    on_reset: Option<M>,
    pending: bool,
    stacked: bool,
    wrap_reset: Option<Wrap<'a, M>>,
}

impl<'a, M: Clone + 'a> Field<'a, M> {
    pub fn new(label: impl Into<String>, control: impl Into<Element<'a, M>>) -> Self {
        Self {
            label: label.into(),
            control: control.into(),
            help: None,
            default_text: None,
            on_reset: None,
            pending: false,
            stacked: false,
            wrap_reset: None,
        }
    }

    /// The change waits for "Apply" (a confirm page): "changed (not applied yet)".
    pub fn pending(mut self, pending: bool) -> Self {
        self.pending = pending;
        self
    }

    /// The control below the label, across the whole width (a segmented control with long
    /// labels, a text field), instead of at the right.
    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    /// Passes the "reset" link through `f` (a page puts it into its keyboard focus there).
    pub fn wrap_reset(mut self, f: impl Fn(Element<'a, M>) -> Element<'a, M> + 'a) -> Self {
        self.wrap_reset = Some(Box::new(f));
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// The default, in words ("Off"); shown as "Default: Off".
    pub fn default_text(mut self, text: impl Into<String>) -> Self {
        self.default_text = Some(text.into());
        self
    }

    /// Marks the value as changed and sends `message` for "reset". Leave unset at the default.
    pub fn changed(mut self, on_reset: M) -> Self {
        self.on_reset = Some(on_reset);
        self
    }
}

impl<'a, M: Clone + 'a> From<Field<'a, M>> for Element<'a, M> {
    fn from(f: Field<'a, M>) -> Self {
        let look = tokens();
        let c = &look.c;
        let mut text = column![label(f.label, look.font.body, c.text)]
            .spacing(look.space.xxs)
            .width(Length::Fill);
        if let Some(help) = f.help {
            text = text.push(label(help, look.font.small, c.muted));
        }
        let mut col = if f.stacked {
            column![text, f.control].spacing(look.space.s)
        } else {
            column![row![text, f.control]
                .spacing(look.space.l)
                .align_y(Alignment::Center)]
            .spacing(look.space.xs)
        };
        if f.default_text.is_some() || f.on_reset.is_some() || f.pending {
            let mut foot = row![].align_y(Alignment::Center);
            if let Some(default) = f.default_text {
                foot = foot.push(label(
                    tr("Default: {value}").replace("{value}", &default),
                    look.font.small,
                    c.muted,
                ));
            }
            foot = foot.push(space::horizontal());
            if f.pending {
                foot = foot.push(label(
                    tr("changed (not applied yet)"),
                    look.font.small,
                    c.warning.text,
                ));
            } else if let Some(reset) = f.on_reset {
                let reset = link(tr("reset"), reset);
                let reset = match &f.wrap_reset {
                    Some(wrap) => wrap(reset),
                    None => reset,
                };
                foot = foot
                    .push(label(tr("changed"), look.font.small, c.warning.text))
                    .push(label(" · ", look.font.small, c.muted))
                    .push(reset);
            }
            col = col.push(foot);
        }
        col.into()
    }
}
