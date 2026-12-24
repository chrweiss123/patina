// SPDX-License-Identifier: GPL-3.0-or-later
//! Many tabs and panes at once: 40 tabs, one of them split into 16 panes, output in every
//! pane, then all closed but one. Shells, threads and files must all go again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{settings, Harness, Spec};
use crate::keymap::Action;

/// The growth of heap and stacks this scenario may show without a leak. With 55 panes glibc's
/// arenas swing by up to ~200 MiB between rounds, on every version (CI after rounds 1 to 4:
/// 432, 247, 354, 487 MiB on 0.8; 342, 326, 427, 495 MiB on 0.9), more than the plain rule
/// allows. A leak of the big things (a terminal with its scrollback, ~25 MiB per pane, over
/// 1 GiB a round) is still caught directly below; small per-pane leaks are under the noise.
const HEAP_NOISE_MIB: u64 = 192;

pub(crate) const SPEC: Spec = Spec {
    name: "many_panes_tabs",
    rounds: 4,
    budget: Duration::from_secs(150),
    hwm_cap_mib: 1536,
    heap_noise_mib: HEAP_NOISE_MIB,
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
    // The terminals (grid and scrollback: most of the memory) of the panes about to close.
    let terms: Vec<_> = panes
        .iter()
        .filter_map(|id| {
            h.app
                .pane_by_id(*id)
                .map(|pane| (*id, Arc::downgrade(&pane.session.term)))
        })
        .collect();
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
    // Every closed pane's terminal is freed once its reader thread has ended (a leak here
    // would be ~25 MiB per pane, whatever the allocator keeps).
    let kept = h.panes();
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let alive = terms
            .iter()
            .filter(|(id, term)| !kept.contains(id) && term.strong_count() > 0)
            .count();
        if alive == 0 {
            break;
        }
        if Instant::now() >= until {
            return Err(format!("{alive} closed pane(s) keep their terminal alive"));
        }
        h.idle(Duration::from_millis(50))?;
    }
    h.note("tabs", tabs.into());
    h.note("panes", count.into());
    h.idle(Duration::from_millis(200))
}
