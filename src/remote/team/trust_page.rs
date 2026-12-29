// SPDX-License-Identifier: GPL-3.0-or-later
//! The end-to-end trust anchor on the pages: whether a member counts as checked by this
//! device (this device, a paired device, confirmed by a checked member, or not confirmed),
//! the "New device with access" banners of the Relay library, the confirmation that asks to
//! compare the fingerprint out of band, and the first-steps hint for an admin who trusts
//! nobody yet. Folder keys go out only after such a confirmation, never on their own; the
//! rules themselves live in `trust.rs` and `share.rs`.

use std::collections::{BTreeMap, BTreeSet};

use iced::widget::{column, row, space};
use iced::{Alignment, Element, Length};
use patina_link::team::{FolderId, MemberId, Rights};

use super::ledger::Slot;
use super::share::{FolderView, SyncStatus};
use crate::i18n::{fill, tr};
use crate::present_view::text;
use crate::settings_pages::{button_of, muted, note_hint};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

/// How this device sees a member, with the names resolved for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrustView {
    ThisDevice,
    /// Paired with this device (CPace, 8-digit comparison); the pairing's name.
    Paired {
        name: String,
    },
    /// Confirmed by a checked member; that member's name (or short fingerprint).
    Confirmed {
        by: String,
    },
    Unconfirmed,
}

impl TrustView {
    /// Whether the member counts as checked (in this device's trust set).
    pub fn checked(&self) -> bool {
        !matches!(self, TrustView::Unconfirmed)
    }
}

/// A member that may read a folder but is not checked by this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDevice {
    pub folder: FolderId,
    pub member: MemberId,
    /// The name from the log (empty for Admins by code and the first Admin).
    pub name: String,
    /// The fingerprint to compare out of band.
    pub fingerprint: String,
}

/// What the pages show of one relay's trust, made from its slot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// How this device sees each Active member.
    pub trust: BTreeMap<MemberId, TrustView>,
    /// Per folder, the members not checked by this device that may read it.
    pub new_devices: Vec<NewDevice>,
    /// This device is an Admin and trusts no other member yet.
    pub first_steps: bool,
}

impl Seen {
    pub fn of(slot: &Slot) -> Self {
        let _ = slot;
        Seen::default()
    }
}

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

/// Whether "Confirm device" is offered on `folder`: this device manages it (only managers may
/// wrap its key) and holds its current key.
pub fn may_confirm(folder: &FolderView) -> bool {
    folder.rights.contains(Rights::MANAGE)
        && !matches!(
            folder.status,
            SyncStatus::WaitingForKey | SyncStatus::NoAccess
        )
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
/// confirmed"); names are hidden in presentation mode.
pub fn label(trust: &TrustView) -> String {
    let hidden = |name: &str| {
        if crate::present_view::active() {
            "…".to_owned()
        } else {
            name.to_owned()
        }
    };
    match trust {
        TrustView::ThisDevice => tr("this device").to_owned(),
        TrustView::Paired { name } => fill(tr("paired device {name}"), &[("name", &hidden(name))]),
        TrustView::Confirmed { by } => {
            fill(tr("confirmed by {member}"), &[("member", &hidden(by))])
        }
        TrustView::Unconfirmed => tr("not confirmed").to_owned(),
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
            muted(tr("Compare this fingerprint with the device's owner out of band, by phone or in person, never over the relay or a message it could change:").to_owned()),
            text(fingerprint).size(dim::font_ui()),
            muted(tr("Confirm only if it matches. Patina then hands this device the keys of the folders you manage, and other members see that you confirmed it.").to_owned()),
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
    let headline = fill(
        tr("New device with access: {name} · {fingerprint}"),
        &[("name", &name), ("fingerprint", &fingerprint)],
    );
    let explain = if actions.ask.is_some() {
        tr("It gets no folder key until a checked member confirms it.")
    } else {
        tr("It gets no folder key until a checked member confirms it. Only a member who manages this folder and holds its key can do that.")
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
