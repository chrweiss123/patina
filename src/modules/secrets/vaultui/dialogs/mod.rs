// SPDX-License-Identifier: GPL-3.0-or-later
//! The dialogs of the vault: a modal layer over the settings dialog. While one is open its
//! controls are the only stops of the keyboard focus (`focus::disable_before`), Escape cancels.

use iced::Element;

use crate::modules::secrets::settings::Shown;
use crate::settings_ui::Message;

pub mod app;
pub mod de;

/// Which dialog to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// "Create vault" (mockup 05).
    Create,
}

#[derive(Debug, Default)]
pub struct State {
    open: Option<Open>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Open(Open),
    /// Escape or "Cancel".
    Cancel,
}

/// What a dialog wants done by the application.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {}

impl State {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn update(&mut self, msg: Msg, _shown: &Shown) -> Option<Request> {
        match msg {
            Msg::Open(which) => self.open = Some(which),
            Msg::Cancel => self.open = None,
        }
        None
    }

    /// The vault locked: whatever was typed or shown goes.
    pub fn locked(&mut self) {
        self.open = None;
    }

    /// The dialog as a layer over the whole window (`None`: none is open).
    pub fn view<'a>(&'a self, _shown: &'a Shown) -> Option<Element<'a, Message>> {
        None
    }
}
