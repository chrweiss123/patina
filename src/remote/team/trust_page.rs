// SPDX-License-Identifier: GPL-3.0-or-later
//! The end-to-end trust anchor on the pages: whether a member counts as checked by this
//! device (this device, a paired device, confirmed by a checked member, or not confirmed),
//! the "New device with access" banners of the Relay library, the confirmation that asks to
//! compare the fingerprint out of band, and the first-steps hint for an admin who trusts
//! nobody yet. Folder keys go out only after such a confirmation, never on their own; the
//! rules themselves live in `trust.rs` and `share.rs`.

use std::collections::BTreeSet;

use iced::widget::{column, row, space};
use iced::{Alignment, Element, Length};
use patina_link::team::MemberId;

use super::trust::{NewDevice, Trust};
use crate::i18n::{fill, tr};
use crate::present_view::text;
use crate::settings_pages::{button_of, muted, note_hint};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

/// The members whose banners "Not now" hid, per relay: for this run of Patina only, so they
/// come back after a restart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotNow(BTreeSet<(String, MemberId)>);

impl NotNow {
    pub fn hide(&mut self, relay: &str, member: MemberId) {
        self.0.insert((relay.to_owned(), member));
    }

    pub fn hidden(&self, relay: &str, member: &MemberId) -> bool {
        self.0.contains(&(relay.to_owned(), *member))
    }

    /// Forgets a removed relay.
    pub fn retain(&mut self, known: impl Fn(&str) -> bool) {
        self.0.retain(|(relay, _)| known(relay));
    }

    /// The banners that are still shown.
    pub fn filter(&self, relay: &str, devices: Vec<NewDevice>) -> Vec<NewDevice> {
        devices
            .into_iter()
            .filter(|d| !self.hidden(relay, &d.member))
            .collect()
    }
}

/// A member's name in presentation mode: hidden like the neighbouring rows.
pub fn shown_name(name: &str, index: usize) -> String {
    if crate::present_view::active() {
        fill(tr("Device {n}"), &[("n", &(index + 1).to_string())])
    } else if name.is_empty() {
        tr("unnamed device").to_owned()
    } else {
        name.to_owned()
    }
}

/// A fingerprint in presentation mode: hidden.
pub fn shown_fingerprint(fingerprint: &str) -> String {
    if crate::present_view::active() {
        "••••••••".to_owned()
    } else {
        fingerprint.to_owned()
    }
}

/// The trust state as a label ("this device", "paired device …", "confirmed by …", "not
/// confirmed"); the names in it are hidden in presentation mode.
pub fn label(trust: &Trust) -> String {
    if !crate::present_view::active() {
        return trust.label();
    }
    match trust {
        Trust::Paired { .. } => fill(tr("paired device “{name}”"), &[("name", "…")]),
        Trust::Vouched { .. } => fill(tr("confirmed by {who}"), &[("who", "…")]),
        Trust::ThisDevice | Trust::Unconfirmed => trust.label(),
    }
}

/// The first-steps hint for an admin who trusts no other member yet.
pub fn first_steps<'a>() -> Element<'a, Message> {
    note_hint(
        tr("To share with others, pair your other devices or your colleagues' devices (Remote access → Devices, 8-digit comparison), then confirm them here.")
            .to_owned(),
    )
}

/// What the banner and its confirmation send.
pub struct Actions {
    /// Opens the confirmation (`None`: not offered on this folder).
    pub ask: Option<Message>,
    pub not_now: Message,
    pub cancel: Message,
    pub confirm: Message,
}

/// The banner of a new device in a folder, or its confirmation when that is open.
pub fn banner<'a>(
    device: &NewDevice,
    index: usize,
    asking: bool,
    idle: bool,
    actions: Actions,
) -> Element<'a, Message> {
    let name = shown_name(&device.name, index);
    let fingerprint = shown_fingerprint(&device.fingerprint);
    if asking {
        let title = fill(tr("Confirm “{name}”?"), &[("name", &name)]);
        return column![
            text(title).size(dim::font_ui()),
            muted(label(&device.trust)),
            muted(tr("Compare this fingerprint with the device's owner out of band, by phone or in person, never over the relay or a message it could change:").to_owned()),
            text(fingerprint).size(dim::font_ui()),
            muted(tr("Confirm only if it matches. Patina then hands this device the keys of this folder and of its subfolders that it may read and you manage, and other members see that you confirmed it.").to_owned()),
            row![
                space::horizontal(),
                button_of(tr("Cancel"), ButtonKind::Secondary, Some(actions.cancel)),
                button_of(
                    tr("Confirm device"),
                    ButtonKind::Primary,
                    idle.then_some(actions.confirm)
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center),
        ]
        .spacing(dim::space_xs())
        .width(Length::Fill)
        .into();
    }
    let who = format!("{name} · {fingerprint}");
    let headline = fill(
        tr("New device with access: {who} ({trust})"),
        &[("who", &who), ("trust", &label(&device.trust))],
    );
    let explain = if !device.trust.is_trusted() {
        tr("It gets no folder key from this device. Pair with it first (Remote access → Devices, 8-digit comparison), or ask a member who did to confirm it.")
    } else if actions.ask.is_some() {
        tr("Confirm it to hand it the folder key. Keys never go out on their own.")
    } else {
        tr("Only a member who manages this folder and holds its key can hand it the key.")
    };
    let mut buttons = row![space::horizontal()]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
    if let Some(ask) = actions.ask {
        buttons = buttons.push(button_of(
            tr("Confirm device"),
            ButtonKind::Primary,
            idle.then_some(ask),
        ));
    }
    buttons = buttons.push(button_of(
        tr("Not now"),
        ButtonKind::Secondary,
        Some(actions.not_now),
    ));
    column![note_hint(headline), muted(explain.to_owned()), buttons]
        .spacing(dim::space_xs())
        .width(Length::Fill)
        .into()
}
