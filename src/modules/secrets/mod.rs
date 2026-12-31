// SPDX-License-Identifier: GPL-3.0-or-later
//! The `secrets` module: Patina Secrets, the encrypted vault, its providers and the access of
//! scripts. See `docs/modules.md`.
//!
//! * `module.rs`: the manifest, the command, and what the module stops when it goes off;
//! * `vault/`: the vault (format, key derivation, locked memory, masking, security key), pure;
//! * `providers/`, `sources/`: the password managers (KeePass, Bitwarden, Secret Service) and
//!   their wiring in the app;
//! * `access/`: the socket that serves scripts, the broker and the approval card;
//! * `app.rs`, `card.rs`, `settings.rs`: the app side, the secret card and the page "Secrets";
//! * `de_*.rs`: the German texts of the module's own, keyed by the English text;
//! * `locales/{en,de}.ftl`: the texts of the manifest and the command.

pub(crate) mod access;
pub(crate) mod app;
pub(crate) mod card;
pub mod de_secret_access;
pub mod de_secret_providers;
pub mod de_secret_sources;
pub mod de_secrets_ui;
pub mod de_secrets_vault;
mod module;
pub mod providers;
pub mod session;
pub mod settings;
pub mod sources;
pub mod tools;
pub mod vault;
pub mod vault2;
pub mod vaultui;

pub(super) use module::MODULE;

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "secrets";
