// SPDX-License-Identifier: GPL-3.0-or-later
//! The settings schema, values, validation and search.
//!
//! A module adds a [`Section`] of [`Item`]s to the [`Schema`]; the [`Store`] holds the user's
//! values over the defaults and reads and writes the settings file (a small TOML subset, only
//! values that differ from the default). The crate needs no GUI and no Fluent: texts are
//! [`patina_ids::MsgRef`]s, resolved through [`Titles`] when searching.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
#![forbid(unsafe_code)]

mod schema;
mod search;
mod store;
mod toml;
mod value;

pub use schema::{Item, Schema, SchemaBuilder, SchemaError, Section};
pub use search::{fold, search, Field, Hit, Titles, MAX_HITS};
pub use store::{Issue, IssueKind, Store, MAX_ISSUES};
pub use toml::MAX_INPUT;
pub use value::{Choice, Invalid, Kind, Value, MAX_DEPTH, MAX_LIST, MAX_TEXT};

#[cfg(test)]
mod tests;
