// SPDX-License-Identifier: GPL-3.0-or-later
//! The `blocks` module: what the user does with a command block (the header with its buttons,
//! the commands, the menu entries). See `docs/modules.md` for how a module is built.
//!
//! * `module.rs`: the manifest: commands, what happens when it goes off;
//! * `app.rs`: the app side (the state a pane keeps about its blocks, the header layer, copy,
//!   save, rerun, jump between blocks, the scrollback entries of the menu);
//! * `header.rs`: the card over a hovered or selected block;
//! * `locales/{en,de}.ftl`: the module's own texts.
//!
//! The detection of the blocks (`blocks.rs`: the shell integration marks, the guessed blocks) is
//! the core's: the done notices, the jump between prompts, the evidence log, the rules and the
//! SOC tools read the blocks whether the module is on or not.

pub(crate) mod app;
pub(crate) mod header;
mod module;
#[cfg(test)]
mod tests;

pub(super) use module::MODULE;

/// The id of the module.
pub(crate) const ID: &str = "blocks";
