// SPDX-License-Identifier: GPL-3.0-or-later
//! The extras of the Secrets page: health check, password generator, rotation reminders and the
//! access log.

use iced::Element;

use crate::modules::secrets::settings::Shown;
use crate::settings_ui::Message;

pub mod app;
pub mod de;

#[derive(Debug, Default)]
pub struct State {}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {}

/// What the extras want done by the application.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {}

impl State {
    pub fn update(&mut self, msg: Msg, _shown: &Shown) -> Option<Request> {
        match msg {}
    }

    /// The vault locked: findings and typed text go.
    pub fn locked(&mut self) {}

    /// The cards the page shows below the table (the health check); empty while there is
    /// nothing to show.
    pub fn cards<'a>(&'a self, _shown: &'a Shown) -> Vec<Element<'a, Message>> {
        Vec::new()
    }
}
