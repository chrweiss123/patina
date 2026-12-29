// SPDX-License-Identifier: GPL-3.0-or-later
//! API 4: what a plugin adds to Patina's own interface, declared in its manifest, each with a
//! right of its own (the app's part is `plugin_extend_app.rs`):
//!
//! * context menu entries (`[[menu]]`, `on = "pane" | "selection" | "host"`, the rights
//!   `menu.pane`, `menu.selection`, `menu.host`): a click makes a `menu` call that carries only
//!   what the entry is for (the selection for a selection entry, the host name for a host entry);
//! * cards on host names under the pointer (`hover.host`): a `hover` call with the host name,
//!   answered with `{"card": {...}}`;
//! * badges in the header row of panes (`pane.badge`): a background answer names hosts and their
//!   badge (`{"pane_badges": [...]}`); Patina puts them on the panes to those hosts, so the
//!   plugin never learns which panes are open;
//! * entries in the header bar (`status.bar`): an answer carries up to two short entries
//!   (`{"status_bar": [...]}`), shown beside the meter with the plugin named in the tooltip;
//! * default shortcuts of its commands (`shortcut` in a `[[command]]`, the right `shortcut`).
//!
//! Plain Rust without the interface (the fuzz crate compiles it): answers are read and cut to
//! their limits here. Every text is one line of plain text; like the header element's, it is
//! kept up to [`super::display::RAW_FACTOR`] times its limit and cut only where it is shown,
//! after the masking of presentation mode.

use serde::Deserialize;

use super::api::OutputError;
use super::display::{Tone, RAW_FACTOR};
use super::Right;
use crate::i18n::tr;

/// `[[menu]]` tables a manifest may have.
pub const MAX_MENUS: usize = 8;
/// Badges one answer may name.
pub const MAX_BADGES: usize = 64;
/// Longest badge text shown, in characters.
pub const MAX_BADGE_CHARS: usize = 24;
/// Longest title of a card shown, in characters.
pub const MAX_CARD_TITLE: usize = 60;
/// Lines of a card, and the longest line shown, in characters.
pub const MAX_CARD_LINES: usize = 8;
pub const MAX_CARD_LINE: usize = 120;
/// Title bar entries one plugin may have, and the longest text shown, in characters.
pub const MAX_STATUS: usize = 2;
pub const MAX_STATUS_CHARS: usize = 24;
/// Longest host name a badge may name (as `hosts::validate_host`).
const MAX_HOST: usize = 253;

/// What a context menu entry is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum On {
    Pane,
    Selection,
    Host,
}

impl On {
    pub const ALL: [On; 3] = [On::Pane, On::Selection, On::Host];

    /// The value of `on` in the manifest and in the `menu` call.
    pub fn id(self) -> &'static str {
        match self {
            On::Pane => "pane",
            On::Selection => "selection",
            On::Host => "host",
        }
    }

    pub fn from_id(id: &str) -> Option<On> {
        On::ALL.into_iter().find(|on| on.id() == id)
    }

    /// The right that entries of this kind need.
    pub fn right(self) -> Right {
        match self {
            On::Pane => Right::MenuPane,
            On::Selection => Right::MenuSelection,
            On::Host => Right::MenuHost,
        }
    }
}

/// A context menu entry of the manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuDef {
    pub id: String,
    pub title: String,
    pub title_de: Option<String>,
    pub on: On,
}

impl MenuDef {
    pub fn title_in(&self, lang: crate::i18n::Lang) -> &str {
        super::manifest::localized(&self.title, self.title_de.as_deref(), lang)
    }
}

/// A badge for the panes to `host` (lower case).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    pub host: String,
    pub text: String,
    pub tone: Tone,
}

/// An entry of a plugin in the title bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusEntry {
    pub text: String,
    pub tone: Tone,
    pub tip: Option<String>,
}

/// A card on a host name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    pub lines: Vec<String>,
    pub tone: Tone,
}

/// A card as a pane draws it: the plugin's title and its card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownCard {
    pub plugin: String,
    pub card: Card,
}

#[derive(Deserialize)]
struct RawAnswer {
    #[serde(default)]
    pane_badges: Option<serde_json::Value>,
    #[serde(default)]
    card: Option<serde_json::Value>,
    #[serde(default)]
    status_bar: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStatus {
    text: String,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    tip: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBadge {
    host: String,
    text: String,
    #[serde(default)]
    level: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCard {
    #[serde(default)]
    title: String,
    #[serde(default)]
    lines: Vec<String>,
    #[serde(default)]
    level: Option<String>,
}

fn invalid(what: &'static str) -> OutputError {
    OutputError::Invalid(tr(what).to_owned())
}

/// The level names of the header element (`display::header`).
fn tone(level: Option<&str>) -> Result<Tone, OutputError> {
    Ok(match level {
        None | Some("info") => Tone::Info,
        Some("ok") => Tone::Ok,
        Some("warning") => Tone::Warning,
        Some("error") => Tone::Error,
        Some("neutral") => Tone::Neutral,
        Some(_) => return Err(invalid("the level is ok, info, warning, error or neutral")),
    })
}

fn raw(bytes: &[u8]) -> Option<RawAnswer> {
    // Not JSON at all: `parse_output` has said so already.
    serde_json::from_slice(bytes).ok()
}

/// The badges of a background answer (`None` without `pane_badges`: the old ones stay; an empty
/// list takes them away). Each names a host (a valid host name, compared without case) and a
/// text; a broken badge refuses the answer.
pub fn parse_badges(bytes: &[u8]) -> Result<Option<Vec<Badge>>, OutputError> {
    let Some(value) = raw(bytes).and_then(|raw| raw.pane_badges) else {
        return Ok(None);
    };
    let list: Vec<RawBadge> = serde_json::from_value(value)
        .map_err(|_| invalid("the badges are not in the format of the plugin API"))?;
    if list.len() > MAX_BADGES {
        return Err(invalid("too many badges"));
    }
    let mut badges = Vec::with_capacity(list.len());
    for badge in list {
        let host = badge.host.to_ascii_lowercase();
        if host.len() > MAX_HOST || !crate::hosts::validate_host(&host) {
            return Err(invalid("a badge names no valid host"));
        }
        let text = super::shown(&badge.text, MAX_BADGE_CHARS * RAW_FACTOR);
        if text.is_empty() {
            return Err(invalid("an empty badge"));
        }
        badges.push(Badge {
            host,
            text,
            tone: tone(badge.level.as_deref())?,
        });
    }
    Ok(Some(badges))
}

/// The title bar entries of an answer (`None` without `status_bar`: the old ones stay; an empty
/// list takes them away). At most [`MAX_STATUS`]; a broken entry refuses the answer.
pub fn parse_status_bar(bytes: &[u8]) -> Result<Option<Vec<StatusEntry>>, OutputError> {
    let Some(value) = raw(bytes).and_then(|raw| raw.status_bar) else {
        return Ok(None);
    };
    let list: Vec<RawStatus> = serde_json::from_value(value)
        .map_err(|_| invalid("the header bar entries are not in the format of the plugin API"))?;
    if list.len() > MAX_STATUS {
        return Err(invalid("too many header bar entries"));
    }
    let mut entries = Vec::with_capacity(list.len());
    for entry in list {
        let text = super::shown(&entry.text, MAX_STATUS_CHARS * RAW_FACTOR);
        if text.is_empty() {
            return Err(invalid("an empty header bar entry"));
        }
        let tip = entry
            .tip
            .map(|tip| super::shown(&tip, super::display::MAX_TIP_CHARS * RAW_FACTOR))
            .filter(|tip| !tip.is_empty());
        entries.push(StatusEntry {
            text,
            tone: tone(entry.level.as_deref())?,
            tip,
        });
    }
    Ok(Some(entries))
}

/// The card of a `hover` answer (`None`: the plugin has none for the host).
pub fn parse_card(bytes: &[u8]) -> Result<Option<Card>, OutputError> {
    let Some(value) = raw(bytes).and_then(|raw| raw.card) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let card: RawCard = serde_json::from_value(value)
        .map_err(|_| invalid("the card is not in the format of the plugin API"))?;
    if card.lines.len() > MAX_CARD_LINES {
        return Err(invalid("a card has too many lines"));
    }
    let title = super::shown(&card.title, MAX_CARD_TITLE * RAW_FACTOR);
    let lines: Vec<String> = card
        .lines
        .iter()
        .map(|line| super::shown(line, MAX_CARD_LINE * RAW_FACTOR))
        .collect();
    if title.is_empty() && lines.iter().all(String::is_empty) {
        return Err(invalid("an empty card"));
    }
    Ok(Some(Card {
        title,
        lines,
        tone: tone(card.level.as_deref())?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_bar_entries_are_short_plain_and_at_most_two() {
        let answer = br#"{"status_bar":[{"text":"3 open\u202e","level":"warning","tip":"Open alarms"},{"text":"ok"}]}"#;
        let entries = parse_status_bar(answer).unwrap().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "3 open", "hidden characters go");
        assert_eq!(entries[0].tone, Tone::Warning);
        assert_eq!(entries[0].tip.as_deref(), Some("Open alarms"));
        assert_eq!(entries[1].tone, Tone::Info);
        let long = format!(r#"{{"status_bar":[{{"text":"{}"}}]}}"#, "x".repeat(500));
        let cut = parse_status_bar(long.as_bytes()).unwrap().unwrap();
        assert_eq!(cut[0].text.chars().count(), MAX_STATUS_CHARS * RAW_FACTOR);
        assert_eq!(parse_status_bar(br#"{"actions":[]}"#), Ok(None));
        assert_eq!(
            parse_status_bar(br#"{"status_bar":[]}"#),
            Ok(Some(Vec::new()))
        );
        for broken in [
            r#"{"status_bar":[{"text":"a"},{"text":"b"},{"text":"c"}]}"#,
            r#"{"status_bar":[{"text":"  "}]}"#,
            r#"{"status_bar":[{"text":"a","level":"pink"}]}"#,
            r#"{"status_bar":[{"text":"a","click":"x"}]}"#,
            r#"{"status_bar":"a"}"#,
        ] {
            assert!(parse_status_bar(broken.as_bytes()).is_err(), "{broken}");
        }
    }

    #[test]
    fn badges_name_valid_hosts_and_a_text() {
        let answer = br#"{"pane_badges":[{"host":"Web01.example.org","text":"2 alarms","level":"warning"},{"host":"db1","text":"ok\u202e","level":"ok"}]}"#;
        let badges = parse_badges(answer).unwrap().unwrap();
        assert_eq!(badges.len(), 2);
        assert_eq!(badges[0].host, "web01.example.org");
        assert_eq!(badges[0].tone, Tone::Warning);
        assert_eq!(badges[1].text, "ok", "hidden characters go");
        assert_eq!(parse_badges(br#"{"actions":[]}"#), Ok(None));
        assert_eq!(parse_badges(br#"{"pane_badges":[]}"#), Ok(Some(Vec::new())));
        for broken in [
            r#"{"pane_badges":[{"host":"a b","text":"x"}]}"#,
            r#"{"pane_badges":[{"host":"-x","text":"x"}]}"#,
            r#"{"pane_badges":[{"host":"x","text":"  "}]}"#,
            r#"{"pane_badges":[{"host":"x","text":"y","level":"pink"}]}"#,
            r#"{"pane_badges":[{"host":"x","text":"y","colour":"red"}]}"#,
            r#"{"pane_badges":{"host":"x"}}"#,
        ] {
            assert!(parse_badges(broken.as_bytes()).is_err(), "{broken}");
        }
        let many: Vec<String> = (0..=MAX_BADGES)
            .map(|i| format!(r#"{{"host":"h{i}","text":"t"}}"#))
            .collect();
        let many = format!(r#"{{"pane_badges":[{}]}}"#, many.join(","));
        assert!(parse_badges(many.as_bytes()).is_err());
    }

    #[test]
    fn cards_are_plain_lines_within_limits() {
        let card =
            parse_card(br#"{"card":{"title":"web01","lines":["CPU high","\u001b[31mred"]}}"#)
                .unwrap()
                .unwrap();
        assert_eq!(card.title, "web01");
        assert_eq!(card.lines.len(), 2);
        assert!(!card.lines[1].contains('\u{1b}'), "no control characters");
        assert_eq!(card.tone, Tone::Info);
        assert_eq!(parse_card(b"{}"), Ok(None));
        assert_eq!(parse_card(br#"{"card":null}"#), Ok(None));
        let long = "x".repeat(10_000);
        let card = parse_card(format!(r#"{{"card":{{"title":"{long}"}}}}"#).as_bytes())
            .unwrap()
            .unwrap();
        assert!(card.title.chars().count() <= MAX_CARD_TITLE * RAW_FACTOR);
        for broken in [
            r#"{"card":{}}"#,
            r#"{"card":{"title":"t","html":"<b>"}}"#,
            r#"{"card":{"title":"t","level":"x"}}"#,
            r#"{"card":"text"}"#,
        ] {
            assert!(parse_card(broken.as_bytes()).is_err(), "{broken}");
        }
        let lines = ["\"l\""; MAX_CARD_LINES + 1].join(",");
        assert!(parse_card(format!(r#"{{"card":{{"lines":[{lines}]}}}}"#).as_bytes()).is_err());
    }

    #[test]
    fn menu_kinds_read_back_and_have_rights_of_their_own() {
        for on in On::ALL {
            assert_eq!(On::from_id(on.id()), Some(on));
        }
        let rights: std::collections::BTreeSet<Right> = On::ALL.map(On::right).into();
        assert_eq!(rights.len(), 3);
        assert_eq!(On::from_id("tab"), None);
    }
}
