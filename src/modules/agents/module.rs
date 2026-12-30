// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `agents` module. It adds no command: it looks at the foreground of local
//! panes, marks a tab and tells you when an agent waits, lists the running agents in the command
//! palette and offers to resume one after a restart. Its settings are the rows of the section
//! `agents` of the settings table (`notifications.agents`, `notifications.agent_quiet_secs`), which
//! the module owns: the page shows them only while the module is on.
//!
//! Switched off, no pane is looked at any more, the timer stops, the palette lists no agent and
//! the resume bar is hidden. The agents known so far are forgotten, and so are the "waits" marks
//! of the tabs. The offer to resume an agent after a restart is kept (hidden) for when the module
//! comes back, and the settings stay.

use patina_docks::Contributions;

use crate::modules::Builtin;
use crate::notify::TabMark;
use crate::App;

pub(crate) const MODULE: Builtin = Builtin {
    id: super::ID,
    needs: &[],
    default_on: true,
    en: include_str!("locales/en.ftl"),
    de: include_str!("locales/de.ftl"),
    contributes: Contributions::default,
    on_enable: |_| {},
    on_disable,
    run: |_, _| None,
};

fn on_disable(app: &mut App) {
    for win in app.windows_mut() {
        for tab in &mut win.tabs {
            if tab.finished == Some(TabMark::Waiting) {
                tab.finished = None;
            }
            for (_, pane) in tab.panes.iter_mut() {
                pane.agent.forget();
            }
        }
    }
}
