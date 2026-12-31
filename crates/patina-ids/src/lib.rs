// SPDX-License-Identifier: GPL-3.0-or-later
//! Ids shared by all crates of Patina 3.0 (PaneId, CommandId, ModuleId, MsgRef, ...).
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::fmt;

/// The plugin API of this Patina: the one number `plugin.toml` (`api = 7`), the WIT package
/// (`patina:plugin@7.1.0`), the package format and the repository list name. Plugins of Patina
/// 2.x had APIs 1 to 6 and never pass for this one.
pub const PLUGIN_API: u32 = 7;

/// The minor version of the plugin API: 7.1 added to 7.0 without taking anything away, so that a
/// plugin of API 7.0 runs as before. A plugin that uses what came with 7.1 says `api = "7.1"` in
/// plugin.toml, which an older Patina (or a repository for it) refuses.
pub const PLUGIN_API_MINOR: u32 = 1;

/// A numeric id: stable for the life of a session, never reused.
macro_rules! numeric_id {
    ($($(#[$m:meta])* $name:ident($t:ty);)*) => {$(
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub $t);
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{}", self.0) }
        }
    )*};
}

numeric_id! {
    /// A pane. Stable for the life of the pane.
    PaneId(u64);
    /// A tab page.
    TabId(u64);
    /// A dock: `DockId::LEFT` or `DockId::RIGHT`.
    DockId(u8);
}

impl DockId {
    pub const LEFT: DockId = DockId(0);
    pub const RIGHT: DockId = DockId(1);
}

/// Why a string is no valid id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdError(pub String);

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "not a valid id: {:?} (ASCII a-z 0-9 . _ - only, 1 to 128 characters, no empty part)",
            self.0
        )
    }
}
impl std::error::Error for IdError {}

/// An id string is ASCII `[a-z0-9._-]`, 1 to 128 characters, and has no empty `.` part.
pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.split('.').all(|part| !part.is_empty())
        && s.bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
}

macro_rules! string_id {
    ($($(#[$m:meta])* $name:ident;)*) => {$(
        $(#[$m])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);
        impl $name {
            /// The id when `s` is a valid id string.
            pub fn parse(s: &str) -> Result<Self, IdError> {
                if valid_id(s) { Ok(Self(s.to_owned())) } else { Err(IdError(s.to_owned())) }
            }
            pub fn as_str(&self) -> &str { &self.0 }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
        }
    )*};
}

string_id! {
    /// A dock view: `<owner>.<name>`, e.g. `files.tree`.
    ViewId;
    /// A command: `pane.split.right`, `ai.ask`, `plugin.alarm-list.refresh`.
    CommandId;
    /// A module: built-in `ai`, `files`, ...; a plugin is `plugin.<id>`.
    ModuleId;
    /// A plugin, as in its manifest.
    PluginId;
    /// The key of an inventory entry.
    HostKey;
    /// A kind of pane: `terminal`, `preview`, `plugin.alarm-list.board`.
    PaneKind;
    /// A right: `net.fetch`, `pane.read`, `dock.sidebar`, `secrets.read`. A pattern may end in `.*`
    /// (see `patina-rights`).
    Right;
}

/// The id of a Fluent message of the owner module. Never display text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MsgRef(pub String);

impl MsgRef {
    pub fn new(id: &str) -> Self {
        Self(id.to_owned())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl PaneKind {
    /// The kind of an ordinary terminal pane.
    pub fn terminal() -> Self {
        Self("terminal".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_ascii_words_joined_by_dots() {
        for ok in [
            "ai",
            "pane.split.right",
            "plugin.alarm-list.refresh",
            "a_b.c-1",
        ] {
            assert!(CommandId::parse(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "Ai",
            "a..b",
            ".a",
            "a.",
            "a b",
            "ä",
            "a/b",
            &"x".repeat(129),
        ] {
            assert!(CommandId::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ids_serialize_as_plain_values() {
        assert_eq!(serde_json::to_string(&PaneId(7)).unwrap(), "7");
        assert_eq!(
            serde_json::to_string(&ModuleId("ai".into())).unwrap(),
            "\"ai\""
        );
    }
}
