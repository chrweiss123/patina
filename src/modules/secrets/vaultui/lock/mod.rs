// SPDX-License-Identifier: GPL-3.0-or-later
//! Locking and notices (mockup 06): the page "Locking & notices", the bar after an automatic
//! lock with the accesses that wait, and the lock in the status bar.
//!
//! * `page`: the rules as rows with a dot for their kind (free, with warning, fixed);
//! * `bar`: the notice bar under the tab bar (no keyboard focus), pending accesses;
//! * `app`: what the application does for them.
//!
//! The settings themselves are items of the schema (`secrets.lock_*`): the controls send
//! `items::Msg::Set`, so staging, the list of changes and "reset" work as on every page. Only
//! the two rules of the kind "with warning" ask first ([`Ask`]).

use iced::Element;
use patina_settings::Value;

use crate::i18n::tr;
use crate::modules::secrets::session::{QuickMode, RuleId, Unavailable};
use crate::settings_ui::Message;
use crate::ui::{self, Hue};

#[cfg(not(fuzzing))]
pub mod app;
#[cfg(not(fuzzing))]
pub mod bar;
pub mod de;
pub mod page;
#[cfg(test)]
mod tests;

/// What the user is asked to confirm before a rule gets weaker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// "Lock when the screen locks" off.
    ScreenLockOff,
    /// Quick unlock on (keyring or TPM).
    Quick(QuickMode),
}

impl Ask {
    pub fn rule(self) -> RuleId {
        match self {
            Ask::ScreenLockOff => RuleId::ScreenLock,
            Ask::Quick(_) => RuleId::QuickUnlock,
        }
    }

    /// The setting key and the value the confirmed change sets.
    fn change(self) -> (&'static str, Value) {
        match self {
            Ask::ScreenLockOff => ("secrets.lock_on_screen_lock", Value::Bool(false)),
            Ask::Quick(mode) => ("secrets.quick_unlock", Value::Text(mode.id().to_owned())),
        }
    }
}

/// Whether the quick unlock modes work on this machine (looked up when the page opens: the
/// keyring and the TPM are asked).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Support {
    pub checked: bool,
    pub keyring: Option<Unavailable>,
    pub tpm: Option<Unavailable>,
}

impl Support {
    pub fn of(&self, mode: QuickMode) -> Option<Unavailable> {
        match mode {
            QuickMode::Off => None,
            QuickMode::Keyring => self.keyring,
            QuickMode::Tpm => self.tpm,
        }
    }
}

#[derive(Debug, Default)]
pub struct State {
    pub support: Support,
    /// The warning dialog that asks.
    pub ask: Option<Ask>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Ask(Ask),
    /// "Turn off anyway" / "Turn on".
    Confirm,
    Cancel,
}

impl State {
    pub fn is_open(&self) -> bool {
        self.ask.is_some()
    }

    /// The change to stage when the user confirmed.
    pub fn update(&mut self, msg: Msg) -> Option<(&'static str, Value)> {
        match msg {
            Msg::Ask(ask) => {
                self.ask = Some(ask);
                None
            }
            Msg::Confirm => self.ask.take().map(Ask::change),
            Msg::Cancel => {
                self.ask = None;
                None
            }
        }
    }

    /// The warning as a layer over the window.
    pub fn view<'a>(&'a self) -> Option<Element<'a, Message>> {
        let ask = self.ask?;
        let look = ui::tokens();
        let (title, confirm) = match ask {
            Ask::ScreenLockOff => (
                tr("Turn off the lock with the screen?"),
                tr("Turn it off anyway"),
            ),
            Ask::Quick(_) => (tr("Turn on quick unlock?"), tr("Turn it on")),
        };
        let warning = ask.rule().warning().unwrap_or_default();
        let cancel = crate::focus::control(
            ui::button_of(tr("Cancel"), ui::Kind::Secondary)
                .on_press(Message::SecretsLock(Msg::Cancel)),
            crate::focus::Spec::press(Some(Message::SecretsLock(Msg::Cancel))),
            look.radius.l,
        );
        let go = crate::focus::control(
            ui::button_of(confirm, ui::Kind::Danger).on_press(Message::SecretsLock(Msg::Confirm)),
            crate::focus::Spec::press(Some(Message::SecretsLock(Msg::Confirm))),
            look.radius.l,
        );
        Some(
            ui::Dialog::new(title)
                .mark(ui::Name::Warning, Hue::Warning)
                .body(ui::label(warning, look.font.body, look.c.text))
                .buttons(vec![cancel, go])
                .footnote(tr("Nothing changes until you press “Apply” on the page."))
                .modal(Some(Message::SecretsLock(Msg::Cancel))),
        )
    }
}
