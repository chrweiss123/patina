// SPDX-License-Identifier: GPL-3.0-or-later
//! Stand-in for the application side of Patina Secrets (`src/modules/secrets/app.rs`) in the fuzz
//! crate: the real module needs `App` and `Message` of `main.rs`. The command palette's
//! entries compile against this copy of its command.

/// What the palette asks for (as in `src/modules/secrets/app.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cmd {
    List,
    Show(String),
}

/// What a running job of the vault is (as in `src/modules/secrets/app.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Working {
    Creating,
    Unlocking,
    Quick,
    Job,
    Importing,
}
