// SPDX-License-Identifier: GPL-3.0-or-later
//! The command registry and key bindings with contexts.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
//!
//! * [`Registry`] holds the [`Command`]s; [`Registry::authorize`] is what runs before an
//!   [`Executor`] runs one, whoever the [`Caller`] is.
//! * [`Keymap`] holds the [`Binding`]s: [`Chord`] + `when` -> command, from defaults, plugins and
//!   the user.
//! * [`Args`] are the typed, bounded arguments of a call.
//!
//! Pure data: no I/O, no threads, no GUI. The rights engine is not known here: the caller passes
//! a [`RightCheck`].
#![forbid(unsafe_code)]

mod args;
mod chord;
mod keymap;
mod registry;

pub use args::{
    ArgError, ArgKind, ArgSpec, ArgValue, Args, MAX_ARGS, MAX_CHOICES, MAX_NAME_LEN, MAX_TEXT_LEN,
    MAX_TOTAL_TEXT,
};
pub use chord::{Chord, ChordKey, NamedKey, ParseError, Reserved, MAX_CHORD_TEXT};
pub use keymap::{
    BindError, Binding, Conflict, Keymap, Lookup, OverrideIssue, OverrideProblem, Source,
    MAX_BINDINGS,
};
pub use registry::{
    Caller, Command, Executor, NoRights, Outcome, Registry, RegistryError, RightCheck, RunError,
    CORE_OWNER, MAX_COMMANDS, MAX_COMMANDS_PER_OWNER,
};
