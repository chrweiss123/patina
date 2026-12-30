// SPDX-License-Identifier: GPL-3.0-or-later
//! The settings window generated from the schema: one table of the plain settings of the core
//! (`table.rs`), the schema built from it, the texts, and the bridge between the schema values
//! and `config::Settings`.

mod bridge;
pub mod file;
mod hooks;
pub mod items;
pub mod page;
mod rights;
mod schema;
pub mod search;
#[cfg(test)]
mod shots;
mod table;
pub mod terms;
mod titles;

#[cfg(test)]
pub use bridge::apply;
pub use schema::{core_schema, core_schema_for, is_core_section};
pub use titles::Catalog;

#[cfg(test)]
mod tests;
