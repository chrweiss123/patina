// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a plugin of API 4 adds to Patina's own interface, each with a right of its own:
//!
//! - context menu entries (`[[menu]]` in the manifest, rights `menu.pane`, `menu.selection`,
//!   `menu.host`): a click is a [`Call::Menu`](crate::Call::Menu) with only what the entry is
//!   for ([`Request::selection`](crate::Request::selection) for a selection entry,
//!   [`Request::host`](crate::Request::host) for a host entry); answer as for a command;
//! - cards on host names under the pointer (right `hover.host`): a
//!   [`Call::Hover`](crate::Call::Hover) with the host name, answered with [`Card`]
//!   ([`Response::card`](crate::Response::card)); Patina keeps it a minute;
//! - badges in the header row of panes (right `pane.badge`): a background answer names hosts
//!   and their badge ([`Response::pane_badges`](crate::Response::pane_badges)); Patina puts them
//!   on the panes to those hosts;
//! - up to two short entries in Patina's header bar (right `status.bar`): an answer carries
//!   them ([`Response::status_bar`](crate::Response::status_bar)), shown beside the meter with
//!   the plugin named in the tooltip;
//! - default shortcuts of commands (`shortcut` in a `[[command]]`, right `shortcut`).
//!
//! Every text is plain text in one line; Patina cuts it to the limits below.

use serde::Serialize;

pub use crate::display::Tone;

/// Longest badge text shown.
pub const MAX_BADGE_CHARS: usize = 24;
/// Badges one answer may name.
pub const MAX_BADGES: usize = 64;
/// Longest card title and line shown, and the most lines of a card.
pub const MAX_CARD_TITLE: usize = 60;
pub const MAX_CARD_LINE: usize = 120;
pub const MAX_CARD_LINES: usize = 8;

/// Entries in the header bar a plugin may have, and the longest text shown.
pub const MAX_STATUS: usize = 2;
pub const MAX_STATUS_CHARS: usize = 24;

/// An entry in the header bar: a short text, its level and an optional tooltip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StatusEntry {
    pub text: String,
    pub level: Tone,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
}

impl StatusEntry {
    pub fn new(text: &str, level: Tone) -> Self {
        Self {
            text: text.to_owned(),
            level,
            tip: None,
        }
    }

    pub fn tip(mut self, tip: &str) -> Self {
        self.tip = Some(tip.to_owned());
        self
    }
}

/// A badge for the panes to `host` (compared without case).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Badge {
    pub host: String,
    pub text: String,
    pub level: Tone,
}

impl Badge {
    pub fn new(host: &str, text: &str, level: Tone) -> Self {
        Self {
            host: host.to_owned(),
            text: text.to_owned(),
            level,
        }
    }
}

/// A card on a host name: a title and up to [`MAX_CARD_LINES`] lines.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Card {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<String>,
    pub level: Tone,
}

impl Card {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.to_owned(),
            ..Self::default()
        }
    }

    /// One more line; past [`MAX_CARD_LINES`] it is left out, since Patina would refuse the card.
    pub fn line(mut self, line: &str) -> Self {
        if self.lines.len() < MAX_CARD_LINES {
            self.lines.push(line.to_owned());
        }
        self
    }

    pub fn level(mut self, level: Tone) -> Self {
        self.level = level;
        self
    }
}
