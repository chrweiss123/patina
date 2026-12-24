// SPDX-License-Identifier: GPL-3.0-or-later
//! Large, broken and hostile output: millions of lines, random bytes, escape-sequence
//! soup and lines of many mebibytes.

use std::time::Duration;

use super::{payload, settings, Harness, Spec};

const MIB: usize = 1 << 20;

/// `seq` of two million lines, then 64 MiB of coloured text with wide characters.
pub(crate) const SPEC: Spec = Spec {
    name: "large_output",
    rounds: 4,
    budget: Duration::from_secs(120),
    hwm_cap_mib: 1024,
    heap_noise_mib: 0,
    settings,
};

pub(crate) fn round(h: &mut Harness, _: usize) -> Result<(), String> {
    let pane = h.focused();
    let last = h.n(2_000_000);
    h.run_with(pane, &format!("seq 1 {last}"), false)?;
    let shown = h
        .pane(pane)
        .ok_or("the pane is gone")?
        .session
        .visible_text();
    if !shown.lines().any(|line| line.trim() == last.to_string()) {
        return Err(format!(
            "the last line {last} is not on the screen:\n{shown}"
        ));
    }
    let size = h.n(64 * MIB);
    let path = h.payload("text", || payload::text(size));
    h.run_with(pane, &format!("cat '{}'", path.display()), false)
}

/// 16 MiB of random bytes per round (a new seed each round): the parser recovers.
pub(crate) mod binary {
    use super::*;

    pub(crate) const SPEC: Spec = Spec {
        name: "binary_garbage",
        rounds: 4,
        budget: Duration::from_secs(120),
        hwm_cap_mib: 1024,
        heap_noise_mib: 0,
        settings,
    };

    pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
        let pane = h.focused();
        let bytes = payload::garbage(index as u64 + 1, h.n(16 * MIB));
        h.cat(pane, "garbage", &bytes)?;
        h.check_titles(0)
    }
}

/// 16 MiB per round made of the parts of escape sequences: every parser state, huge
/// parameters, strings that never end, and titles with control characters: every title the
/// output sets is checked as the pane takes it (see `Harness::check_titles`).
pub(crate) mod structured {
    use super::*;

    pub(crate) const SPEC: Spec = Spec {
        name: "structured_garbage",
        rounds: 4,
        budget: Duration::from_secs(120),
        hwm_cap_mib: 1024,
        heap_noise_mib: 0,
        settings,
    };

    pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
        let pane = h.focused();
        let mut bytes = payload::structured(index as u64 + 100, h.n(16 * MIB));
        // A clipboard write and a title with control characters in between.
        bytes.extend_from_slice(b"\x1b]52;c;c2VjcmV0\x07\x1b]2;bad\x01\x7ftitle\x07");
        bytes.extend(payload::structured(index as u64 + 200, h.n(MIB)));
        h.cat(pane, "structured", &bytes)?;
        // At least the hostile title of each round came through (cleaned).
        h.check_titles(index + 1)
    }
}

/// 32 lines of 4 MiB and one of 64 MiB without a newline; the pane is resized while they
/// come in, and the grid ends with the last size.
pub(crate) mod long {
    use iced::Size;

    use crate::session::PaneId;

    use super::*;

    pub(crate) const SPEC: Spec = Spec {
        name: "long_lines",
        rounds: 4,
        budget: Duration::from_secs(120),
        hwm_cap_mib: 1024,
        heap_noise_mib: 0,
        settings,
    };

    pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
        let pane = h.focused();
        let (count, len, huge) = (h.n(32), h.n(4 * MIB), h.n(64 * MIB));
        let path = h.payload_parts("long", |write| {
            for line in 0..count {
                write(&payload::long_line(line, len));
            }
            let chunk = vec![b'z'; MIB];
            for _ in 0..huge / MIB {
                write(&chunk);
            }
            write(&vec![b'z'; huge % MIB]);
            write(b"\n");
        });
        let sizes = [
            Size::new(300.0, 200.0),
            Size::new(1180.0, 700.0),
            Size::new(90.0, 40.0),
            Size::new(2400.0, 1500.0),
        ];
        let mut last = sizes[index % sizes.len()];
        h.resize(pane, last);
        let marker = h.start(pane, &format!("cat '{}'", path.display()), true)?;
        for step in 0.. {
            if h.wait_for(pane, &marker, Duration::from_millis(30))? {
                break;
            }
            last = sizes[(index + step) % sizes.len()];
            h.resize(pane, last);
        }
        h.idle(Duration::from_millis(50))?;
        check_grid(h, pane, last)?;
        // Every round ends at the same size: the scrollback's memory depends on the width it
        // was last reflowed to, and the rounds are compared with each other.
        h.resize(pane, sizes[1]);
        h.idle(Duration::from_millis(50))?;
        check_grid(h, pane, sizes[1])
    }

    /// The pane's grid has the size the window size `last` gives.
    fn check_grid(h: &mut Harness, pane: PaneId, last: Size) -> Result<(), String> {
        let metrics = h.app.metrics;
        let pane = h.pane(pane).ok_or("the pane is gone")?;
        let want = crate::grid_size(last, pane.metrics(metrics));
        let have = pane.session.window_size();
        if (want.columns, want.lines) != (usize::from(have.num_cols), usize::from(have.num_lines)) {
            return Err(format!(
                "the grid is {}×{}, the last resize wants {}×{}",
                have.num_cols, have.num_lines, want.columns, want.lines
            ));
        }
        Ok(())
    }
}
