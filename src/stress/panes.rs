// SPDX-License-Identifier: GPL-3.0-or-later
//! Many tabs and panes at once: 40 tabs, one of them split into 16 panes, output in every
//! pane, then all closed but one. Shells, threads and files must all go again.

use std::time::Duration;

use super::{settings, Harness, Spec};
use crate::keymap::Action;

/// The growth of memory in use this scenario may show without a leak. With 55 panes the
/// resident heap swung by up to ~200 MiB between rounds, on every version (CI after rounds 1
/// to 4: 432, 247, 354, 487 MiB on 0.8; 342, 326, 427, 495 MiB on 0.9), more than the plain
/// rule allows. (Measured before the rule counted the memory in use only, see
/// `mem::Mem::live_kib`; kept until CI shows the swing is gone.) A leak of the big things (a terminal with its scrollback, ~25 MiB per pane, over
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
    // The terminals of the panes about to close must be freed.
    let terms = h.terms(&panes);
    h.close_to_one_pane()?;
    h.terms_freed(&terms, Duration::from_secs(10))?;
    h.note("tabs", tabs.into());
    h.note("panes", count.into());
    h.idle(Duration::from_millis(200))
}
