// SPDX-License-Identifier: GPL-3.0-or-later
//! What the `soc` module does to the app when it goes off or on.

use super::triage_card::Status;
use super::ID;
use crate::focus::{self, Scope};
use crate::App;

impl App {
    /// Whether the module is on.
    pub(crate) fn soc_on(&self) -> bool {
        self.modules.is_enabled(ID)
    }

    /// Whether the terminal marks indicators of compromise: the setting, and the module on.
    pub(crate) fn ioc_marks_on(&self) -> bool {
        self.settings.terminal.mark_iocs && self.soc_on()
    }

    /// Whether a timestamp under the pointer shows its UTC and local time: the setting, and the
    /// module on.
    pub(crate) fn time_hover_on(&self) -> bool {
        self.settings.terminal.time_hover && self.soc_on()
    }

    /// The module went off: the cards of the module close in every window (a triage set that
    /// runs is stopped first, with Ctrl+C to its pane), the panes are drawn without marks.
    pub(crate) fn soc_close_cards(&mut self) {
        self.for_each_window(|app| {
            if app.w.triage.as_ref().is_some_and(|card| card.running()) {
                app.triage_end(
                    Status::Stopped,
                    crate::modules::mt(ID, "triage-stopped-off").to_owned(),
                    true,
                );
            }
            app.w.triage = None;
            app.w.timeline = None;
            if app.w.decoder.take().is_some() {
                focus::clear(Scope::Decoder);
            }
            if app.w.iocs.take().is_some() {
                focus::clear(Scope::Iocs);
            }
            app.w.ioc_mark_menu = None;
        });
        self.apply_ioc_marks();
        self.apply_log_highlight();
    }
}
