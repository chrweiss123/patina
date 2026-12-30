// SPDX-License-Identifier: GPL-3.0-or-later
//! Stand-ins for types of crates that are written in parallel (`patina-commands`,
//! `patina-settings`, `patina-tokens`), coded against the signatures of `docs/architecture-3.md`.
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

/// Colour token names (`patina-tokens`): the base names, each also with `_bg` and `_text`.
const COLORS: &[&str] = &[
    "bg",
    "surface",
    "surface_raised",
    "border",
    "text",
    "text_muted",
    "accent",
    "on_accent",
    "success",
    "info",
    "yellow",
    "orange",
    "red",
    "purple",
];

/// True when `name` is a colour token (`Tokens::color_named` of `patina-tokens`).
pub fn is_color_token(name: &str) -> bool {
    let base = name
        .strip_suffix("_bg")
        .or_else(|| name.strip_suffix("_text"))
        .unwrap_or(name);
    COLORS.contains(&base) || COLORS.contains(&name)
}
