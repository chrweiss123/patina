// SPDX-License-Identifier: GPL-3.0-or-later
//! What the extras ask of the application.

use iced::Task;

use super::Request;
use crate::{App, Message};

impl App {
    pub(crate) fn secrets_extras_request(&mut self, request: Request) -> Task<Message> {
        match request {}
    }
}
