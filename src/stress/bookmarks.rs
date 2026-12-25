// SPDX-License-Identifier: GPL-3.0-or-later
//! A hundred bookmarks in the largest scrollback (100 000 lines): each round writes 60 000
//! lines, so part of the last round's bookmarks leaves the history, then sets 100 new ones
//! spread over the whole history and jumps between them by key and from the palette. The
//! bookmarks must stay on their text, the jumps must stay quick, and frames are drawn with
//! bookmarks in view.

use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Term;

use super::{Harness, Spec};
use crate::bookmarks::MAX_BOOKMARKS;
use crate::config;
use crate::keymap::Action;
use crate::palette_entries::Command;
use crate::session::{Listener, PaneId};

pub(crate) const SPEC: Spec = Spec {
    name: "many_bookmarks",
    rounds: 4,
    budget: Duration::from_secs(90),
    hwm_cap_mib: 1024,
    heap_noise_mib: 0,
    settings,
};

/// Lines per round (before `PATINA_STRESS_SCALE`).
const LINES: usize = 60_000;

/// The largest scrollback; a scaled run gets a smaller one that its first two rounds fill
/// too (the growth rule is measured from there).
fn settings() -> config::Settings {
    let mut settings = super::settings();
    let lines = (LINES as f64 * super::scale() * 1.5) as u32;
    settings.terminal.scrollback_lines = lines.clamp(1000, config::MAX_SCROLLBACK_LINES);
    settings
}

pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
    let pane = h.focused();
    let lines = h.n(LINES);
    let path = h.payload(&format!("bookmarks-{index}"), || {
        (0..lines)
            .map(|n| format!("bm r{index} line {n}\n"))
            .collect::<String>()
            .into_bytes()
    });
    h.run_with(pane, &format!("cat '{}'", path.display()), false)?;

    // What is left of the last round's bookmarks still sits on its text.
    let left = check_all(h, pane)?;
    if index > 0 && left >= MAX_BOOKMARKS {
        return Err(format!(
            "{left} bookmarks left after {lines} new lines: none left the history"
        ));
    }
    h.note("bookmarks_left", left.into());
    let _ = h.app.run_comfort_command(Command::ClearBookmarks);

    // A hundred new ones, spread over the whole history (the first visible row is marked).
    let history = with_term(h, pane, |term| term.history_size())?;
    for i in 0..MAX_BOOKMARKS {
        scroll_to(h, pane, history * (i + 1) / (MAX_BOOKMARKS + 1))?;
        h.action(Action::ToggleBookmark);
    }
    let count = h.app.comfort_info().bookmarks.len();
    if count != MAX_BOOKMARKS {
        return Err(format!("{count} bookmarks set, {MAX_BOOKMARKS} expected"));
    }

    // From the bottom to the oldest one and back down by key.
    scroll_to(h, pane, 0)?;
    let started = Instant::now();
    for _ in 0..MAX_BOOKMARKS {
        h.action(Action::PrevBookmark);
    }
    let oldest = history * MAX_BOOKMARKS / (MAX_BOOKMARKS + 1);
    let offset = with_term(h, pane, |term| term.grid().display_offset())?;
    if offset != oldest {
        return Err(format!("the jumps up ended at {offset}, not at {oldest}"));
    }
    for _ in 0..MAX_BOOKMARKS {
        h.action(Action::NextBookmark);
    }
    let offset = with_term(h, pane, |term| term.grid().display_offset())?;
    if offset != 0 {
        return Err(format!(
            "the jumps down ended at {offset}, not at the bottom"
        ));
    }
    let jumps = started.elapsed();
    h.note("jumps_ms", (jumps.as_millis() as u64).into());
    if jumps > Duration::from_secs(10) {
        return Err(format!("200 jumps took {jumps:?}"));
    }
    let checked = check_all(h, pane)?;
    if checked != MAX_BOOKMARKS {
        return Err(format!(
            "{checked} bookmarks listed, {MAX_BOOKMARKS} expected"
        ));
    }

    // Frames with bookmarks in view, then back to the bottom for the next round.
    scroll_to(h, pane, history / 2)?;
    h.idle(Duration::from_millis(100))?;
    scroll_to(h, pane, 0)?;
    h.idle(Duration::from_millis(200))
}

/// Runs `f` on the terminal of `pane`.
fn with_term<R>(
    h: &Harness,
    pane: PaneId,
    f: impl FnOnce(&mut Term<Listener>) -> R,
) -> Result<R, String> {
    let pane = h.pane(pane).ok_or("the pane is gone")?;
    let mut term = pane.session.term.lock();
    Ok(f(&mut term))
}

/// Scrolls `pane` so that `offset` lines of the history are below its first row.
fn scroll_to(h: &Harness, pane: PaneId, offset: usize) -> Result<(), String> {
    with_term(h, pane, |term| {
        let current = term.grid().display_offset() as i64;
        term.scroll_display(Scroll::Delta((offset as i64 - current) as i32));
    })?;
    if let Some(pane) = h.pane(pane) {
        pane.cache.clear();
    }
    Ok(())
}

/// Jumps to each bookmark from the palette: the first visible row must show its text. How
/// many there are.
fn check_all(h: &mut Harness, pane: PaneId) -> Result<usize, String> {
    let infos = h.app.comfort_info().bookmarks;
    for info in &infos {
        let _ = h.app.run_comfort_command(Command::JumpBookmark(info.id));
        let top = with_term(h, pane, |term| {
            let grid = term.grid();
            let line = Line(-(grid.display_offset() as i32));
            (0..grid.columns())
                .map(|col| grid[line][Column(col)].c)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })?;
        if top != info.label {
            return Err(format!("the bookmark {:?} shows {top:?}", info.label));
        }
    }
    Ok(infos.len())
}
