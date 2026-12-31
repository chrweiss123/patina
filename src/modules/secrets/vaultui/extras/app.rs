// SPDX-License-Identifier: GPL-3.0-or-later
//! What the extras ask of the application: the health check, the access log, a copy.

use iced::Task;

use super::Request;
use crate::modules::secrets::access::log as access_log;
use crate::modules::secrets::vault::SecretValue;
use crate::{App, Message};

impl App {
    pub(crate) fn secrets_extras_request(&mut self, request: Request) -> Task<Message> {
        match request {
            Request::CheckHealth => {
                // Names and numbers only; a few thousand HMACs at most, no thread needed.
                if let Some(report) = self.secrets_health() {
                    let now = crate::clock::now_secs();
                    if let Some(dialog) = &mut self.settings_dialog {
                        dialog.secrets.extras.set_report(report, now);
                    }
                }
                Task::none()
            }
            Request::LoadLog => {
                self.secrets_extras_load_log();
                Task::none()
            }
            Request::ClearLog => {
                access_log::clear();
                self.secret_sources.log.clear();
                self.secrets_extras_load_log();
                Task::none()
            }
            Request::Copy(value) => {
                self.secrets.touch();
                self.copy_secret(&SecretValue::new(value.as_str().as_bytes()))
            }
            // The page handles these itself (it owns the editor).
            Request::Open(_) | Request::Fill(_) => Task::none(),
        }
    }

    fn secrets_extras_load_log(&mut self) {
        let records = access_log::recent(access_log::KEEP);
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.secrets.extras.set_log(&records);
        }
    }

    /// The facts the extras show (called while the page is refreshed).
    pub(crate) fn secrets_extras_shown(&self) -> super::ExtrasShown {
        super::ExtrasShown {
            rotation_days: self.settings.secrets.rotation_days,
        }
    }
}
