// SPDX-License-Identifier: GPL-3.0-or-later
//! What the dialogs ask of the application.

use iced::Task;

use super::Request;
use crate::{App, Message};

impl App {
    pub(crate) fn secrets_dialog_request(&mut self, request: Request) -> Task<Message> {
        match request {}
    }
}
