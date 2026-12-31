// SPDX-License-Identifier: GPL-3.0-or-later
//! Chips and badges: a small label on a soft fill, the access chips of secrets (free, confirm,
//! touch, blocked) and the status pill (a dot and a text).

use iced::widget::{container, row};
use iced::{Alignment, Element};

use super::style::{boxed, label, Hue};
use super::tokens::tokens;
use crate::fonts;
use crate::i18n::tr;

/// A small label in `hue`; never wraps.
pub fn badge<'a, M: 'a>(text: impl Into<String>, hue: Hue) -> Element<'a, M> {
    let look = tokens();
    let tone = hue.tone(&look);
    container(
        label(text, look.font.small, tone.text)
            .font(fonts::UI_MEDIUM)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([look.space.xxs, look.space.m])
    .style(boxed(tone.soft, tone.soft, 0.0, look.radius.s))
    .into()
}

/// What a script may do with a secret (and, with the same colours, any other access level).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// "free": no question asked.
    Free,
    /// "confirm": the user confirms each use.
    Confirm,
    /// "touch": confirmed and a security key is touched.
    Touch,
    /// "blocked": never.
    Blocked,
}

impl Access {
    pub const ALL: [Access; 4] = [
        Access::Free,
        Access::Confirm,
        Access::Touch,
        Access::Blocked,
    ];

    pub fn hue(self) -> Hue {
        match self {
            Access::Free => Hue::Success,
            Access::Confirm => Hue::Info,
            Access::Touch => Hue::Purple,
            Access::Blocked => Hue::Danger,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Access::Free => tr("free"),
            Access::Confirm => tr("confirm"),
            Access::Touch => tr("touch"),
            Access::Blocked => tr("blocked"),
        }
    }
}

/// The chip of an access level.
pub fn access_chip<'a, M: 'a>(access: Access) -> Element<'a, M> {
    badge(access.label(), access.hue())
}

/// A small dot in `hue`.
pub fn dot<'a, M: 'a>(hue: Hue) -> Element<'a, M> {
    let look = tokens();
    let tone = hue.tone(&look);
    container(iced::widget::space::horizontal())
        .width(look.space.s + 1.0)
        .height(look.space.s + 1.0)
        .style(boxed(tone.solid, tone.solid, 0.0, look.radius.pill))
        .into()
}

/// A pill with a coloured dot: "Vault unlocked · locks in 8 min".
pub fn status_pill<'a, M: 'a>(text: impl Into<String>, hue: Hue) -> Element<'a, M> {
    let look = tokens();
    let tone = hue.tone(&look);
    let dot = dot::<M>(hue);
    container(
        row![dot, label(text, look.font.body, tone.text)]
            .spacing(look.space.s)
            .align_y(Alignment::Center),
    )
    .padding([look.space.xs + 1.0, look.space.l])
    .style(boxed(tone.soft, tone.soft, 0.0, look.radius.pill))
    .into()
}
