// SPDX-License-Identifier: GPL-3.0-or-later
//! The screens of the vault, built from the blocks of `ui/` (mockups 04 to 06):
//!
//! * `page`: the Secrets page (status pill, protection bar, the entries, scripts), in three
//!   parts the settings can show apart (`entries_view`, `vault_view`, `scripts_view`);
//! * `table`: "Entries & sources": source chips, one table over the vault and the unlocked
//!   password managers, the detail area with copy and show;
//! * `dialogs`: "Create vault", changing parameters, the key, the password and the factors,
//!   the recovery code, backup and restore, and the question about a vault of 3.0;
//! * `lock`: the page "Locking & notices", the bar after an automatic lock, pending accesses;
//! * `extras`: the health check, the password generator, rotation reminders, the access log.
//!
//! Every part keeps its own `State`, `Msg` and `Request`; the page state
//! ([`super::settings::State`]) holds them and routes. What a part needs of the application
//! comes in through [`super::settings::Shown`] (data only, never a value), what it wants done
//! leaves as a `Request` that the `app.rs` of the part runs.

pub mod de_page;
pub mod dialogs;
pub mod extras;
pub mod lock;
pub mod page;
pub mod table;

#[cfg(test)]
mod tests;
