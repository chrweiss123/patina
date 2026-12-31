// SPDX-License-Identifier: GPL-3.0-or-later
//! A stand-in for the part of `src/commands_app.rs` the palette entries ask (`commands_app.rs`
//! is bound to `App`, which the fuzz crate does not build).

use patina_ids::CommandId;

/// Every command is open: the system policy is not read here.
pub(crate) fn policy_leaves_open(_keymap: &crate::keymap::Keymap, _id: &CommandId) -> bool {
    true
}
