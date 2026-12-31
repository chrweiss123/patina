// SPDX-License-Identifier: GPL-3.0-or-later
//! The card on the target device that asks whether a trusted device or a guest may connect.
//! It comes only for paired devices that completed the handshake (unknown devices never get
//! this far, see `access.rs`). "Deny" is the safe default: Enter, Escape and a click beside the
//! card deny; letting in needs Tab to a button and Enter or Space, or a click. Without an
//! answer the connection is refused after a minute. For a device with a security key the card
//! first asks for its touch and offers only "Deny".

use crate::present_view::text;
use iced::widget::text::Wrapping;
use iced::widget::{column, row};
use iced::{Element, Length};

use patina_link::Rights;

use super::access::Question;
use super::policy::{level_label, rights_label};
use crate::focus::{self, Scope, Spec};
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, ButtonKind, PillKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Refuse (the default).
    Deny,
    /// Let it in to watch only.
    View,
    /// Let it in with what it asked for.
    Allow,
}

impl Msg {
    /// The rights the answer gives (`None`: refused).
    pub fn rights(self, question: &Question) -> Option<Rights> {
        match self {
            Msg::Deny => None,
            Msg::View => Some(Rights::VIEW),
            Msg::Allow => Some(question.rights),
        }
    }
}

/// The question in the card's header. `name`: the device's name as shown (masked in
/// presentation mode).
pub fn heading(name: &str) -> String {
    fill(tr("“{name}” wants to connect"), &[("name", name)])
}

/// The card. `shown`: the control the keyboard focus ring is on.
pub fn dialog<'a>(
    question: &Question,
    name: &str,
    route: &str,
    anim: f32,
    shown: Option<usize>,
) -> Element<'a, Msg> {
    let t = theme::tokens();
    let header = row![
        overlay::icon_tile(Glyph::Shield, PillKind::Copper),
        text(heading(name))
            .size(theme::dim::font_heading())
            .font(crate::fonts::UI_SEMIBOLD)
            .wrapping(Wrapping::WordOrGlyph)
            .width(Length::Fill),
    ]
    .spacing(theme::dim::space_l())
    .align_y(iced::Alignment::Center);
    let detail = fill(
        tr("{level} · via {route} · fingerprint {fingerprint}"),
        &[
            ("level", level_label(question.level)),
            ("route", route),
            ("fingerprint", &question.fingerprint.short()),
        ],
    );
    let asks = fill(
        tr("It asks for: {rights}"),
        &[("rights", &rights_label(question.rights))],
    );
    let mut content = column![
        header,
        text(detail)
            .size(theme::dim::font_ui())
            .wrapping(Wrapping::WordOrGlyph)
            .color(t.text_secondary),
        overlay::inset(text(asks).size(theme::dim::font_ui()).color(t.text_icon))
            .padding([theme::dim::space_m(), theme::dim::space_l()])
            .width(Length::Fill),
    ]
    .spacing(theme::dim::scaled(14.0));
    if let Some(end) = question.expires_at {
        content = content.push(overlay::hint(fill(
            tr("Access ends at {time} at the latest."),
            &[("time", &super::page::local_time(end))],
        )));
    }
    content = content.push(overlay::hint(if question.touch {
        tr("Touch your security key within 30 seconds to go on. Enter denies.")
    } else {
        tr("Only allow what you expect: compare the fingerprint with the other device if in doubt. Enter denies.")
    }));
    let radius = theme::dim::radius_button_large();
    let view_only = question.rights != Rights::VIEW && question.rights.contains(Rights::VIEW);
    let buttons = focus::scoped(Scope::RemoteConfirm, shown, || {
        let mut buttons = row![
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(tr("Deny"), ButtonKind::Secondary, Some(Msg::Deny)),
                Spec::press(Some(Msg::Deny)),
                radius
            ),
        ]
        .spacing(theme::dim::space_m());
        if question.touch {
            return buttons;
        }
        if view_only {
            buttons = buttons.push(focus::control(
                overlay::action(tr("Watch only"), ButtonKind::Secondary, Some(Msg::View)),
                Spec::press(Some(Msg::View)),
                radius,
            ));
        }
        buttons.push(focus::control(
            overlay::action(tr("Allow"), ButtonKind::Primary, Some(Msg::Allow)),
            Spec::press(Some(Msg::Allow)),
            radius,
        ))
    });
    let card = overlay::card(content.push(buttons), CardKind::Panel, anim)
        .padding(theme::dim::scaled(22.0))
        .width(Length::Fixed(theme::dim::confirm_width()));
    overlay::modal(card, Place::Center, Some(Msg::Deny), anim)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::devices::access::ConnectionId;
    use patina_link::{Fingerprint, TrustLevel};

    #[test]
    fn the_answers_give_at_most_what_was_asked_and_the_card_builds() {
        let question = Question {
            id: ConnectionId(1),
            name: "Laptop".into(),
            fingerprint: Fingerprint([1; 32]),
            level: TrustLevel::Trusted,
            rights: Rights::VIEW.union(Rights::TYPE),
            expires_at: Some(2_000_000_000),
            route: "relay home".into(),
            touch: false,
        };
        assert_eq!(Msg::Deny.rights(&question), None);
        assert_eq!(Msg::View.rights(&question), Some(Rights::VIEW));
        assert_eq!(Msg::Allow.rights(&question), Some(question.rights));
        assert_eq!(heading("Laptop"), "“Laptop” wants to connect");
        let _ = dialog(&question, "Laptop", "relay home", 1.0, Some(0));
        let touch = Question {
            touch: true,
            ..question
        };
        let _ = dialog(&touch, "Laptop", "relay home", 1.0, Some(0));
    }
}
