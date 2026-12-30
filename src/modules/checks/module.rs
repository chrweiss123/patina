// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `checks` module. Its commands are still rows of `commands_table.rs` (owner
//! `checks`); move them here, with the menu entries, the bar items and the code, as `clipboard` did.

use crate::modules::Builtin;

pub(crate) const MODULE: Builtin = Builtin::new(
    "checks",
    &[],
    true,
    include_str!("locales/en.ftl"),
    include_str!("locales/de.ftl"),
);
