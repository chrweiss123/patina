// SPDX-License-Identifier: GPL-3.0-or-later
//! The settings window generated from the schema: one table of the plain settings of the core
//! (`table.rs`), the schema built from it, the texts, and the bridge between the schema values
//! and `config::Settings`.

mod bridge;
pub mod file;
mod rights;
mod schema;
mod table;
mod titles;

pub use bridge::{apply, is_plain, plain_values};
pub use schema::core_schema;
pub use titles::{Catalog, SearchTitles};

#[cfg(test)]
mod tests;
