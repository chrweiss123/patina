// SPDX-License-Identifier: GPL-3.0-or-later
//! As many windows as allowed (their state; no real windows in tests), tabs moved between
//! them, the session of all of them written and read back, then all closed but the first.

use std::time::Duration;

use super::{settings, Harness, Spec};
use crate::keymap::Action;
use crate::windows::MAX_WINDOWS;

pub(crate) const SPEC: Spec = Spec {
    name: "many_windows",
    rounds: 4,
    budget: Duration::from_secs(90),
    hwm_cap_mib: 1024,
    heap_noise_mib: 0,
    settings,
};

pub(crate) fn round(h: &mut Harness, _: usize) -> Result<(), String> {
    let first = h.app.w.key;
    while h.app.window_count() < MAX_WINDOWS {
        let before = h.app.window_count();
        let _ = h.app.open_window_for_test();
        // A second tab in each new window, to be moved on.
        h.action(Action::NewTab);
        if h.app.window_count() <= before {
            return Err("no further window opened".into());
        }
    }
    h.note("windows", h.app.window_count().into());
    // Every window gives its last tab to the next one.
    let keys: Vec<_> = h.app.windows().map(|win| win.key).collect();
    for pair in keys.windows(2) {
        h.app.make_acting(pair[0]);
        if h.app.w.tabs.len() < 2 {
            continue;
        }
        let id = h.app.w.tabs.last().map(|tab| tab.id).ok_or("no tab")?;
        let _ = h.app.move_tab_to(id, Some(pair[1]), None);
    }
    let current = h.app.current;
    h.app.make_acting(current);
    for pane in h.panes() {
        let marker = h.start(pane, "echo window", false)?;
        if !h.wait_for(pane, &marker, Duration::from_secs(20))? {
            return Err(format!("pane {pane} did not answer"));
        }
    }
    // The session of all windows survives writing and reading.
    let snapshot = h.app.snapshot();
    let file = h.file("session.json", b"");
    crate::session_state::save(&file, &snapshot).map_err(|error| error.to_string())?;
    let read = crate::session_state::load(&file).ok_or("the session does not read back")?;
    if read.windows.len() != h.app.window_count() || read.tabs.len() != snapshot.tabs.len() {
        return Err(format!(
            "the session has {} windows and {} tabs, the app {} and {}",
            read.windows.len(),
            read.tabs.len(),
            h.app.window_count(),
            snapshot.tabs.len()
        ));
    }
    // All windows but the first close.
    loop {
        let other = h.app.windows().map(|win| win.key).find(|key| *key != first);
        let Some(key) = other else {
            break;
        };
        let before = h.app.window_count();
        h.app.make_acting(key);
        let _ = h.app.close_window();
        let current = h.app.current;
        h.app.make_acting(current);
        if h.app.window_count() >= before {
            return Err("a window did not close".into());
        }
    }
    h.idle(Duration::from_millis(200))
}
