// SPDX-License-Identifier: GPL-3.0-or-later
//! Team libraries: snippets, runbooks, host lists, rules and shared plugin data that a team
//! keeps in a git repository, fetched and published by the user's click.
//!
//! - `layout.rs`: the fixed folder structure of the repository, the checks of URL and branch;
//! - `manifest.rs`: `patina-library.toml`;
//! - `items.rs`: the items and their canonical text;
//! - `merge.rs`: the three-way merge item by item, the conflicts and their resolution;
//! - `git.rs`: the system git, started without a shell;
//! - `store.rs`: Patina's folder of libraries and what it last synced;
//! - `allowed.rs`: the `[library]` table of the system policy.
//!
//! The application side (jobs off the UI thread, applying to Patina's own files) is
//! `library_app.rs`, the settings page `settings_library.rs`.
//!
//! The rest of the interface marks items that came from a library with [`badge`]: the lists
//! of snippets, rules, host lists and runbooks ask it for each row.

pub mod allowed;
pub mod git;
pub mod items;
pub mod layout;
pub mod manifest;
pub mod merge;
pub mod store;

use std::cell::RefCell;
use std::collections::HashMap;

pub use layout::Kind;

thread_local! {
    /// (kind, name here) → the name of the library the item came from. Set by the application
    /// after every change of a library (the views run on the same thread).
    static BADGES: RefCell<HashMap<(Kind, String), String>> = RefCell::new(HashMap::new());
}

/// The libraries' items from now on.
pub fn set_badges(badges: HashMap<(Kind, String), String>) {
    BADGES.with(|cell| *cell.borrow_mut() = badges);
}

/// "Library: Ops team" for an item of `kind` called `name` that came from a library.
pub fn badge(kind: Kind, name: &str) -> Option<String> {
    BADGES.with(|cell| {
        cell.borrow().get(&(kind, name.to_owned())).map(|library| {
            crate::i18n::fill(crate::i18n::tr("Library: {name}"), &[("name", library)])
        })
    })
}
