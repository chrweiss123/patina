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
//! API 5 adds a colour of their own to badges, header bar entries and cards
//! ([`Badge::color`], [`StatusEntry::color`], [`Card::color`]; it wins over the level), and up
//! to [`MAX_CARD_ACTIONS`] buttons on a card ([`Card::action`]). A click on a button is a
//! [`Call::CardAction`](crate::Call::CardAction) with the button's id and the card's host name;
//! answer as for a command (it may open one of the plugin's sidebars with
//! [`Action::OpenPanel`](crate::Action::OpenPanel)). An API 4 plugin must not set either:
//! Patina refuses the answer.
//!
//! Every text is plain text in one line; Patina cuts it to the limits below.

use serde::Serialize;

pub use crate::display::Tone;
use crate::panel::{ButtonStyle, Color, Variant};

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
pub use crate::limits::{MAX_CARD_ACTIONS, MAX_CARD_ACTION_LABEL};

/// An entry in the header bar: a short text, its level and an optional tooltip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StatusEntry {
    pub text: String,
    pub level: Tone,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
    /// A colour of its own instead of the level's (API 5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

impl StatusEntry {
    pub fn new(text: &str, level: Tone) -> Self {
        Self {
            text: text.to_owned(),
            level,
            tip: None,
            color: None,
        }
    }

    pub fn tip(mut self, tip: &str) -> Self {
        self.tip = Some(tip.to_owned());
        self
    }

    /// A colour of its own (API 5; an older plugin must not set it).
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
}

/// A badge for the panes to `host` (compared without case).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Badge {
    pub host: String,
    pub text: String,
    pub level: Tone,
    /// A colour of its own instead of the level's (API 5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

impl Badge {
    pub fn new(host: &str, text: &str, level: Tone) -> Self {
        Self {
            host: host.to_owned(),
            text: text.to_owned(),
            level,
            color: None,
        }
    }

    /// A colour of its own (API 5; an older plugin must not set it).
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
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
    /// A colour of its own for its head instead of the level's (API 5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// Its buttons (API 5, at most [`MAX_CARD_ACTIONS`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<CardButton>,
}

/// A button of a card (API 5): a click is a [`Call::CardAction`](crate::Call::CardAction)
/// with its id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CardButton {
    /// 1 to 64 letters, digits and `-_.:`, unique in the card.
    pub id: String,
    /// One line; Patina shows the first [`MAX_CARD_ACTION_LABEL`] characters.
    pub label: String,
    #[serde(skip_serializing_if = "is_secondary")]
    pub style: ButtonStyle,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(skip_serializing_if = "is_solid")]
    pub variant: Variant,
}

fn is_secondary(style: &ButtonStyle) -> bool {
    *style == ButtonStyle::Secondary
}

fn is_solid(variant: &Variant) -> bool {
    *variant == Variant::Solid
}

impl CardButton {
    pub fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            style: ButtonStyle::Secondary,
            color: None,
            variant: Variant::Solid,
        }
    }

    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    /// A colour of its own instead of the style's.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }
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

    /// A colour of its own for its head (API 5; an older plugin must not set it).
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// One more button (API 5); past [`MAX_CARD_ACTIONS`] it is left out, since Patina would
    /// refuse the card.
    pub fn action(mut self, button: CardButton) -> Self {
        if self.actions.len() < MAX_CARD_ACTIONS {
            self.actions.push(button);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api5_cards_carry_a_colour_and_buttons_in_patinas_format() {
        let card = Card::new("web01")
            .line("CPU high")
            .color(Color::Orange)
            .action(CardButton::new("connect", "Connect").style(ButtonStyle::Primary))
            .action(
                CardButton::new("ack", "Ack")
                    .color(Color::Danger)
                    .variant(Variant::Soft),
            );
        assert_eq!(
            serde_json::to_value(&card).unwrap(),
            serde_json::json!({
                "title": "web01",
                "lines": ["CPU high"],
                "level": "info",
                "color": "orange",
                "actions": [
                    {"id": "connect", "label": "Connect", "style": "primary"},
                    {"id": "ack", "label": "Ack", "color": "danger", "variant": "soft"}
                ]
            })
        );
        let full = (0..9).fold(Card::new("t"), |card, i| {
            card.action(CardButton::new(&format!("b{i}"), "B"))
        });
        assert_eq!(full.actions.len(), MAX_CARD_ACTIONS);
        // Without the API 5 parts the JSON is the API 4 one.
        assert_eq!(
            serde_json::to_value(Badge::new("db1", "ok", Tone::Ok)).unwrap(),
            serde_json::json!({"host": "db1", "text": "ok", "level": "ok"})
        );
        assert_eq!(
            serde_json::to_value(StatusEntry::new("3", Tone::Warning).color(Color::Purple))
                .unwrap()["color"],
            "purple"
        );
    }
}
