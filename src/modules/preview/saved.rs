// SPDX-License-Identifier: GPL-3.0-or-later
//! What a preview pane is saved as (session and layout files): the kind and the state, and how a
//! state read from a file is cleaned. Nothing here needs the app, so the layout code and the
//! fuzz harness use it alone.

use crate::session_state::LaunchSnap;
use serde::{Deserialize, Serialize};

/// The kind of a preview pane in a saved layout.
pub const PANE_KIND: &str = "preview";

/// The longest path kept (a hostile session file or drop).
pub(super) const MAX_PATH: usize = 4096;

/// What the pane is saved as.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Saved {
    pub path: String,
    pub launch: Option<LaunchSnap>,
}

/// The state of a saved preview leaf as a layout file keeps it: the path (only a usable one) and
/// the host (only a valid one, and then only with a path to read from there); nothing else.
pub fn clean_saved(state: &serde_json::Value) -> serde_json::Value {
    let saved: Saved = serde_json::from_value(state.clone()).unwrap_or_default();
    let launch = saved.launch.filter(LaunchSnap::is_valid);
    let path = if usable(&saved.path) {
        saved.path
    } else {
        String::new()
    };
    serde_json::to_value(Saved { path, launch }).unwrap_or_default()
}

/// Whether `path` may be read at all: not empty, not absurdly long, no NUL.
pub(super) fn usable(path: &str) -> bool {
    !path.is_empty() && path.len() <= MAX_PATH && !path.contains('\0')
}
