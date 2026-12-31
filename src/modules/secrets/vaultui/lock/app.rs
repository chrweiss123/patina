// SPDX-License-Identifier: GPL-3.0-or-later
//! What the application does for the lock bar and the page "Locking & notices".

use iced::Task;

use super::bar::{self, BarData, BarMsg};
use crate::modules::secrets::session::QuickMode;
use crate::{App, Message};

impl App {
    /// What the bar shows (`None`: the module is off).
    pub(crate) fn secrets_lock_data(&self) -> Option<BarData> {
        if !self.secrets_on() {
            return None;
        }
        let rules = self.secret_rules();
        let notice = self
            .secrets
            .notice()
            .filter(|_| rules.notice)
            .map(|notice| (notice.time_text(), notice.reason.cause()));
        Some(BarData {
            notice,
            unlocked: self.secrets.is_unlocked(),
            pending: self.secrets_pending(),
            expiry_minutes: u32::try_from(rules.pending.as_secs() / 60).unwrap_or(30),
        })
    }

    /// The bar after an automatic lock and the waiting accesses (`None`: nothing to show). Built
    /// outside the focus scopes: it takes no keyboard focus.
    pub(crate) fn secrets_lock_bar(&self) -> Option<iced::Element<'_, Message>> {
        bar::view(self.secrets_lock_data()?, &self.secrets_ui.bar)
    }

    pub(crate) fn secrets_lock_bar_message(&mut self, msg: BarMsg) -> Task<Message> {
        match msg {
            BarMsg::Toggle => {
                self.secrets_ui.bar.expanded = !self.secrets_ui.bar.expanded;
                Task::none()
            }
            BarMsg::Dismiss => {
                self.secrets.dismiss_notice();
                Task::none()
            }
            BarMsg::Unlock => {
                if self
                    .secrets
                    .quick_offer()
                    .is_some_and(|(mode, _)| mode != QuickMode::Off)
                {
                    return self.secrets_quick_unlock();
                }
                self.secrets_open_page()
            }
            BarMsg::OpenPage => self.secrets_open_page(),
            BarMsg::Release(id) => self.secrets_pending_release(id),
            BarMsg::Deny(id) => self.secrets_pending_deny(id),
        }
    }

    /// The Secrets page (where the unlock prompt is).
    fn secrets_open_page(&mut self) -> Task<Message> {
        self.open_settings();
        self.settings_message(crate::settings_ui::Message::Select(
            crate::settings_ui::Category::Secrets,
        ))
    }

    /// The page "Locking & notices" opened: which quick unlock modes work here.
    pub(crate) fn secrets_lock_page_opened(&mut self) {
        let keyring = self.secrets.quick_unavailable(QuickMode::Keyring);
        let tpm = self.secrets.quick_unavailable(QuickMode::Tpm);
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.secrets_lock.support = super::Support {
                checked: true,
                keyring,
                tpm,
            };
        }
    }
}
