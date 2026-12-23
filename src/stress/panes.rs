// SPDX-License-Identifier: GPL-3.0-or-later
//! Many tabs and panes at once: 40 tabs, one of them split into 16 panes, output in every
//! pane, then all closed but one. Shells, threads and files must all go again.

use std::time::Duration;

use super::{settings, Harness, Spec};
use crate::keymap::Action;

pub(crate) const SPEC: Spec = Spec {
    name: "many_panes_tabs",
    rounds: 4,
    budget: Duration::from_secs(150),
    hwm_cap_mib: 1536,
    settings,
};

pub(crate) fn round(h: &mut Harness, _: usize) -> Result<(), String> {
    for _ in 1..h.n(40) {
        h.action(Action::NewTab);
    }
    for split in 1..h.n(16) {
        h.action(if split % 2 == 0 {
            Action::SplitBelow
        } else {
            Action::SplitBeside
        });
    }
    let panes = h.panes();
    let lines = h.n(20_000);
    let mut markers = Vec::new();
    for pane in &panes {
        markers.push((*pane, h.start(*pane, &format!("seq 1 {lines}"), false)?));
    }
    let limit = Duration::from_secs(60);
    for (pane, marker) in markers {
        if !h.wait_for(pane, &marker, limit)? {
            return Err(format!("pane {pane}: no end within {limit:?}"));
        }
    }
    let (tabs, count) = (h.app.w.tabs.len(), panes.len());
    while h.app.w.tabs.len() > 1 {
        let before = h.app.w.tabs.len();
        h.action(Action::CloseTab);
        if h.app.w.tabs.len() >= before {
            return Err("a tab did not close (a question?)".into());
        }
    }
    while h.app.tab().panes.len() > 1 {
        let before = h.app.tab().panes.len();
        h.action(Action::ClosePane);
        if h.app.tab().panes.len() >= before {
            return Err("a pane did not close (a question?)".into());
        }
    }
    h.note("tabs", tabs.into());
    h.note("panes", count.into());
    h.idle(Duration::from_millis(200))
}
