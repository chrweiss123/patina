// SPDX-License-Identifier: GPL-3.0-or-later
//! Resizing in quick succession while output floods in: from a single pixel to 8000 × 4000,
//! with the split between two panes dragged back and forth.

use std::time::Duration;

use iced::Size;

use super::{settings, Harness, Spec};
use crate::keymap::Action;
use crate::Message;

pub(crate) const SPEC: Spec = Spec {
    name: "fast_resize",
    rounds: 4,
    budget: Duration::from_secs(90),
    hwm_cap_mib: 1024,
    heap_noise_mib: 0,
    settings,
};

const SIZES: [Size; 4] = [
    Size::new(1.0, 1.0),
    Size::new(640.0, 360.0),
    Size::new(1200.0, 800.0),
    Size::new(8000.0, 4000.0),
];

pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
    if index == 0 {
        h.action(Action::SplitBeside);
    }
    let pane = h.focused();
    let panes = h.panes();
    let bytes = h.n(50_000_000);
    let marker = h.start(
        pane,
        &format!("yes 'patina stress output line' | head -c {bytes}"),
        false,
    )?;
    let resizes = h.n(3000) / SPEC.rounds;
    let mut done = false;
    let mut step = 0;
    while step < resizes || !done {
        let size = SIZES[step % SIZES.len()];
        for id in &panes {
            h.resize(*id, size);
        }
        h.resize_window(size);
        // The first divider of the first split goes to and fro.
        let delta = if step % 2 == 0 { 0.2 } else { -0.2 };
        let _ = h.app.update(Message::Shell(crate::shell::ShellMsg::Resize {
            path: Vec::new(),
            index: 0,
            delta,
        }));
        step += 1;
        if !done {
            done = h.wait_for(pane, &marker, Duration::from_millis(1))?;
        }
    }
    // The last size wins.
    let last = Size::new(1200.0, 800.0);
    for id in &panes {
        h.resize(*id, last);
    }
    h.resize_window(last);
    h.idle(Duration::from_millis(50))?;
    let metrics = h.app.metrics;
    for id in &panes {
        let pane = h.pane(*id).ok_or("a pane is gone")?;
        let want = crate::grid_size(last, pane.metrics(metrics));
        let have = pane.session.window_size();
        if (want.columns, want.lines) != (usize::from(have.num_cols), usize::from(have.num_lines)) {
            return Err(format!(
                "pane {id}: the grid is {}×{}, the last resize wants {}×{}",
                have.num_cols, have.num_lines, want.columns, want.lines
            ));
        }
    }
    Ok(())
}
