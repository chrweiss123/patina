// SPDX-License-Identifier: GPL-3.0-or-later
//! Memory per pane at the largest scrollback: four full-width panes, each filled past the
//! most lines a scrollback may hold (`config::MAX_SCROLLBACK_LINES`), measured against the
//! size of the cells alacritty keeps (24 bytes each), then all closed but one.

use std::time::Duration;

use alacritty_terminal::grid::Dimensions;
use iced::Size;

use super::{settle, Harness, Spec};
use crate::config;
use crate::keymap::Action;

const MIB: u64 = 1 << 20;

/// Bytes alacritty keeps per cell (character, colours, flags, extra pointer).
const CELL_BYTES: u64 = 24;

/// Panes, lines printed into each (more than the scrollback holds) and visible characters
/// per line.
const PANES: usize = 4;
const LINES: usize = 120_000;
const WIDTH: usize = 200;

/// Wide enough that a pane has more than 200 columns.
const WINDOW: Size = Size::new(1800.0, 1000.0);

fn full_scrollback() -> config::Settings {
    let mut settings = super::settings();
    settings.terminal.scrollback_lines = config::MAX_SCROLLBACK_LINES;
    settings
}

/// Four panes of 100 000 lines of over 200 columns hold about 2 GiB of cells; the cap leaves
/// room for the rest of the process and the allocator.
pub(crate) const SPEC: Spec = Spec {
    name: "scrollback_full",
    rounds: 3,
    budget: Duration::from_secs(180),
    hwm_cap_mib: 3072,
    heap_noise_mib: 64,
    settings: full_scrollback,
};

/// The most heap one pane with a full scrollback of `lines` rows of `cols` columns may use:
/// a quarter above its cells, plus 8 MiB for everything else of a pane.
pub(crate) fn allowed_per_pane(lines: u64, cols: u64) -> u64 {
    lines * cols * CELL_BYTES * 5 / 4 + 8 * MIB
}

pub(crate) fn round(h: &mut Harness, _: usize) -> Result<(), String> {
    h.resize_window(WINDOW);
    for _ in 1..PANES {
        h.action(Action::SplitBelow);
    }
    h.idle(Duration::from_millis(300))?;
    let panes = h.panes();
    if panes.len() != PANES {
        return Err(format!("{} panes instead of {PANES}", panes.len()));
    }
    let lines = h.n(LINES);
    let path = h.payload("scrollback", || {
        let mut out = Vec::with_capacity(lines * (WIDTH + 12));
        for line in 0..lines {
            let text = format!("{line:>8} ");
            out.extend_from_slice(text.as_bytes());
            out.extend((text.len()..WIDTH).map(|col| b'a' + (col % 26) as u8));
            out.push(b'\n');
        }
        out
    });
    let before = settle(h)?;
    for pane in &panes {
        h.run_with(*pane, &format!("cat '{}'", path.display()), false)?;
    }
    let after = settle(h)?;
    let mut cols = u64::MAX;
    let mut history = usize::MAX;
    for pane in &panes {
        let pane = h.pane(*pane).ok_or("a pane is gone")?;
        let term = pane.session.term.lock();
        cols = cols.min(term.columns() as u64);
        history = history.min(term.grid().history_size());
    }
    let wanted = (config::MAX_SCROLLBACK_LINES as usize).min(lines);
    if history + 64 < wanted {
        return Err(format!(
            "a scrollback holds {history} lines, {wanted} expected"
        ));
    }
    let per_pane = after.anon_kib.saturating_sub(before.anon_kib) * 1024 / PANES as u64;
    let allowed = allowed_per_pane(history as u64, cols);
    h.note("cols", cols.into());
    h.note("history_lines", history.into());
    h.note("per_pane_mib", (per_pane / MIB).into());
    h.note("allowed_per_pane_mib", (allowed / MIB).into());
    if per_pane > allowed {
        return Err(format!(
            "a pane with a full scrollback holds {} MiB, at most {} MiB allowed",
            per_pane / MIB,
            allowed / MIB
        ));
    }
    let terms = h.terms(&panes);
    h.close_to_one_pane()?;
    h.terms_freed(&terms, Duration::from_secs(10))?;
    h.idle(Duration::from_millis(200))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allowance_is_the_cells_and_a_quarter_plus_8_mib() {
        // 100 000 lines of 200 columns: 457.8 MiB of cells, 572 MiB with the quarter, + 8.
        assert_eq!(allowed_per_pane(100_000, 200) / MIB, 580);
        assert_eq!(allowed_per_pane(0, 200), 8 * MIB);
    }
}
