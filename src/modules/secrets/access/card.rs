// SPDX-License-Identifier: GPL-3.0-or-later
//! The approval card: which secrets a program asks for, who it is (as far as the system
//! says), and the answer. "Deny" is the default: Enter, Escape and a click beside the card
//! deny. "Allow once" is usable only a moment after the card asks (a key press already on its
//! way cannot approve), then by a click, or by Tab to it and Enter or Space. While the vault
//! is locked the card asks for the vault password first. Tab to "Allow once" disarms it for the
//! same moment again, so keys typed in one go never approve.

use iced::widget::text::Wrapping;
use iced::widget::{column, row};
use iced::{Element, Length};

use super::app::Msg;
use super::broker::Phase;
use crate::focus::{self, Scope, Spec};
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::modules::secrets::vault::Approval;
use crate::overlay::{self, CardKind, Place};
use crate::present_view::{secret_input, text};
use crate::theme::{self, ButtonKind, PillKind};

/// The keyboard focus slot of "Allow once" (after "Deny", slot 0).
pub const ALLOW_SLOT: usize = 1;

/// What the card shows; every text already passed through the presentation masking.
pub struct View<'a> {
    pub id: u64,
    /// The names asked for.
    pub names: Vec<String>,
    /// Program, command line, parent, folder (label, value).
    pub details: Vec<(&'static str, String)>,
    pub phase: Phase,
    pub level: Approval,
    pub armed: bool,
    pub seconds_left: u64,
    pub waiting: usize,
    pub password: &'a str,
    pub unlocking: bool,
    pub unlock_error: Option<&'a str>,
}

/// The card's heading.
pub fn heading(count: usize) -> String {
    if count == 1 {
        tr("A program asks for a secret").to_owned()
    } else {
        fill(
            tr("A program asks for {count} secrets"),
            &[("count", &count.to_string())],
        )
    }
}

/// The hint under the details, for the phase the request is in.
pub fn hint(view: &View<'_>) -> String {
    let seconds = view.seconds_left.to_string();
    match view.phase {
        Phase::Unlock => fill(
            tr("The vault is locked: unlock it to answer. Denied in {seconds} s."),
            &[("seconds", &seconds)],
        ),
        Phase::Touch => tr("Touch your security key now.").to_owned(),
        Phase::Ask => {
            let mut hint = fill(
                tr("The details come from the system and can be faked by the program: allow only what you expect. Denied in {seconds} s."),
                &[("seconds", &seconds)],
            );
            if view.level == Approval::ConfirmTouch {
                hint.push(' ');
                hint.push_str(tr("After “Allow once”, touch your security key."));
            }
            hint
        }
    }
}

pub fn dialog<'a>(view: &View<'_>, anim: f32, shown: Option<usize>) -> Element<'a, Msg> {
    let t = theme::tokens();
    let id = view.id;
    let header = row![
        overlay::icon_tile(Glyph::Lock, PillKind::Copper),
        text(heading(view.names.len()))
            .size(theme::dim::font_heading())
            .font(crate::fonts::UI_SEMIBOLD)
            .width(Length::Fill),
    ]
    .spacing(theme::dim::space_l())
    .align_y(iced::Alignment::Center);
    let names = overlay::inset(
        text(view.names.join(", "))
            .size(theme::dim::font_ui())
            .font(crate::fonts::UI_SEMIBOLD)
            .wrapping(Wrapping::WordOrGlyph)
            .color(t.text_icon),
    )
    .padding([theme::dim::space_m(), theme::dim::space_l()])
    .width(Length::Fill);
    let mut content = column![header, names].spacing(theme::dim::scaled(14.0));
    let mut details = column![].spacing(theme::dim::space_s());
    for (label, value) in &view.details {
        details = details.push(
            text(fill(tr(label), &[("value", value)]))
                .size(theme::dim::font_ui())
                .wrapping(Wrapping::WordOrGlyph)
                .color(t.text_secondary),
        );
    }
    content = content.push(details);
    if view.phase == Phase::Unlock {
        let mut field = secret_input(tr("Vault password"), view.password, true)
            .size(theme::dim::font_ui())
            .padding(theme::dim::scaled(8.0))
            .width(Length::Fill)
            .style(overlay::input_style(theme::dim::radius_button()));
        if !view.unlocking {
            field = field
                .on_input(|text| Msg::Password(super::app::PasswordText::new(text)))
                .on_submit(Msg::Unlock);
        }
        content = content.push(field);
        if view.unlocking {
            content = content.push(overlay::hint(tr(
                "Unlocking … (touch your security key if it blinks)",
            )));
        }
        if let Some(error) = view.unlock_error {
            content = content.push(overlay::hint_colored(error.to_owned(), t.copper_text));
        }
    }
    content = content.push(overlay::hint(hint(view)));
    if view.waiting > 0 {
        content = content.push(overlay::hint(fill(
            tr("{count} more requests are waiting."),
            &[("count", &view.waiting.to_string())],
        )));
    }
    let radius = theme::dim::radius_button_large();
    let phase = view.phase;
    let armed = view.armed;
    let can_unlock = !view.unlocking && !view.password.is_empty();
    let buttons = focus::scoped(Scope::SecretAccess, shown, || {
        let buttons = row![
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(tr("Deny"), ButtonKind::Secondary, Some(Msg::Deny(id))),
                Spec::press(Some(Msg::Deny(id))),
                radius
            ),
        ]
        .spacing(theme::dim::space_m());
        match phase {
            Phase::Unlock => {
                let unlock = can_unlock.then_some(Msg::Unlock);
                buttons.push(focus::control(
                    overlay::action(tr("Unlock"), ButtonKind::Primary, unlock.clone()),
                    Spec::press(unlock),
                    radius,
                ))
            }
            Phase::Ask => {
                let allow = armed.then_some(Msg::Allow(id));
                buttons.push(focus::control(
                    overlay::action(tr("Allow once"), ButtonKind::Primary, allow.clone()),
                    Spec::press(allow),
                    radius,
                ))
            }
            Phase::Touch => buttons,
        }
    });
    let card = overlay::card(content.push(buttons), CardKind::Panel, anim)
        .padding(theme::dim::scaled(22.0))
        .width(Length::Fixed(theme::dim::confirm_width()));
    overlay::modal(card, Place::Center, Some(Msg::Deny(id)), anim)
}
