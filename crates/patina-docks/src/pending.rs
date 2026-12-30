// SPDX-License-Identifier: GPL-3.0-or-later
//! Stand-ins for types of crates that are written in parallel (`patina-commands`,
//! `patina-settings`), coded against the signatures of `docs/architecture-3.md`.
//! When such a crate lands, the item here is replaced by a re-export and its users keep compiling.

use patina_ids::{CommandId, ModuleId, MsgRef, Right};
use patina_when::When;

/// A command, as in `patina-commands`.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub id: CommandId,
    pub owner: ModuleId,
    pub title: MsgRef,
    pub category: &'static str,
    pub when: When,
    pub right: Option<Right>,
}

/// A key binding, as in `patina-commands` (the chord is its text form here).
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub chord: String,
    pub command: CommandId,
    pub when: When,
}

impl Binding {
    /// A short text that tells two bindings of one owner apart.
    pub fn key(&self) -> String {
        format!("{}@{}", self.command, self.chord)
    }
}

/// A settings section, as in `patina-settings`.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub id: String,
    pub owner: ModuleId,
    pub title: MsgRef,
    pub order: u32,
}

/// True when `name` is a colour token (`Tokens::color_named`): plugins name tokens, never RGB.
pub fn is_color_token(name: &str) -> bool {
    static TOKENS: std::sync::OnceLock<patina_tokens::Tokens> = std::sync::OnceLock::new();
    TOKENS
        .get_or_init(patina_tokens::Tokens::dark)
        .color_named(name)
        .is_some()
}
