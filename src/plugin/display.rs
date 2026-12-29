// SPDX-License-Identifier: GPL-3.0-or-later
//! What a plugin of API 3 shows besides its commands: notices (short messages at the bottom of
//! the window, with a level, a duration and an optional button), its element in the header
//! (text, icon, colour, tooltip, a click) and desktop notifications (the right `notify`).
//!
//! Plain Rust without the interface (the fuzz crate compiles it): the answer's parts are read
//! and cut to their limits here, the app shows them (`plugin_display.rs`). Text is made one
//! line without hidden characters ([`super::shown`]); an icon is a name from a fixed list of
//! Patina's own icons, never an image of the plugin. The limits are generous: they only keep a
//! broken plugin from filling the screen.

use std::ops::RangeInclusive;

use serde::Deserialize;

/// A notice, header text, tooltip and notification body are kept up to this many times their
/// limit when they are read, and cut to the limit only where they are shown, after the masking
/// of presentation mode: a name cut in two ("bas…") would no longer be found.
pub const RAW_FACTOR: usize = 4;
/// Longest notice, in characters.
pub const MAX_NOTICE_CHARS: usize = 200;
/// How long a notice stays, in seconds (default [`DEFAULT_NOTICE_SECS`]).
pub const NOTICE_SECS: RangeInclusive<u32> = 1..=120;
pub const DEFAULT_NOTICE_SECS: u32 = 6;
/// Longest label of a button, in characters.
pub const MAX_LABEL_CHARS: usize = 24;
/// Longest text of the header element, in characters (the header shows the start, the tooltip
/// all of it).
pub const MAX_HEADER_CHARS: usize = 120;
/// Longest tooltip of the header element, in characters.
pub const MAX_TIP_CHARS: usize = 300;
/// How long a header element with `secs` stays (without: until the plugin changes it).
pub const HEADER_SECS: RangeInclusive<u32> = 1..=86_400;
/// Counters of one header element (API 4), and of a plugin of API 5.
pub const MAX_COUNTERS: usize = 4;
pub const MAX_COUNTERS_V5: usize = 8;
/// Longest line at the foot of a plugin's settings page, in characters (API 5).
pub const MAX_FOOTER_CHARS: usize = 200;
/// Longest title and body of a desktop notification, in characters.
pub const MAX_NOTIFY_TITLE: usize = 60;
pub const MAX_NOTIFY_BODY: usize = 200;

/// The icons a header element may name: Patina's own (`plugin_display::glyph` draws them).
pub const ICONS: [&str; 30] = [
    "alert",
    "arrow-down",
    "arrow-up",
    "battery",
    "bell",
    "bolt",
    "check",
    "clock",
    "cpu",
    "disk",
    "eye",
    "fan",
    "gauge",
    "gear",
    "hourglass",
    "keyboard",
    "list",
    "lock",
    "memory",
    "pencil",
    "pin",
    "prompt",
    "rule",
    "search",
    "server",
    "shield",
    "sparkle",
    "swap",
    "thermometer",
    "tunnel",
];

/// How urgent a notice is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    #[default]
    Info,
    Warning,
    Error,
}

/// The colour of the header element, mapped to the theme's colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    Ok,
    #[default]
    Info,
    Warning,
    Error,
    Neutral,
}

/// What a click on a notice's button or on the header element does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Click {
    /// Runs one of the plugin's commands (as from the palette: the right `palette` and a
    /// command of its manifest).
    Command(String),
    /// Opens one of the plugin's sidebars (by its id).
    Panel(String),
}

/// A notice: shown at the bottom of the window with the plugin's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub level: Level,
    pub secs: u32,
    /// A button: its label and what it does.
    pub action: Option<(String, Click)>,
}

/// The plugin's element in the header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// May be empty when there is an icon.
    pub text: String,
    /// One of [`ICONS`].
    pub icon: Option<&'static str>,
    pub tone: Tone,
    pub tip: Option<String>,
    pub click: Option<Click>,
    /// Seconds it stays; `None`: until the plugin changes it or stops.
    pub secs: Option<u32>,
    /// Numbers after the text, each in a colour of its own (API 4).
    pub counters: Vec<(u32, super::ui::Color)>,
}

/// A desktop notification (right `notify`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desktop {
    pub title: String,
    pub body: String,
}

#[derive(Deserialize)]
pub(super) struct RawNotice {
    text: String,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    secs: Option<u32>,
    #[serde(default)]
    action: Option<RawButton>,
}

#[derive(Deserialize)]
struct RawButton {
    label: String,
    #[serde(flatten)]
    click: RawClick,
}

#[derive(Deserialize, Default)]
struct RawClick {
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    panel: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct RawHeader {
    #[serde(default)]
    text: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    tip: Option<String>,
    #[serde(default)]
    click: Option<RawClick>,
    #[serde(default)]
    secs: Option<u32>,
    /// Read only for an API 4 plugin (an older one's are ignored, whatever they hold).
    #[serde(default)]
    counters: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCounter {
    count: u32,
    #[serde(default)]
    color: Option<String>,
}

/// The line at the foot of a plugin's settings page (API 5 `settings_footer`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawFooter {
    text: String,
    #[serde(default)]
    color: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct RawNotify {
    title: String,
    #[serde(default)]
    body: String,
}

/// A click: exactly one of a command and a panel, each a valid name.
fn click(raw: RawClick) -> Result<Click, &'static str> {
    match (raw.command, raw.panel) {
        (Some(id), None) if super::valid_name(&id) => Ok(Click::Command(id)),
        (None, Some(id)) if super::valid_name(&id) => Ok(Click::Panel(id)),
        _ => Err("a click names one command or one panel"),
    }
}

pub(super) fn notice(raw: RawNotice) -> Result<Notice, &'static str> {
    let text = super::shown(&raw.text, MAX_NOTICE_CHARS * RAW_FACTOR);
    if text.is_empty() {
        return Err("an empty notice");
    }
    let level = match raw.level.as_deref() {
        None | Some("info") => Level::Info,
        Some("warning") => Level::Warning,
        Some("error") => Level::Error,
        Some(_) => return Err("the level of a notice is info, warning or error"),
    };
    let action = match raw.action {
        None => None,
        Some(button) => {
            let label = super::shown(&button.label, MAX_LABEL_CHARS);
            if label.is_empty() {
                return Err("a button without a label");
            }
            Some((label, click(button.click)?))
        }
    };
    Ok(Notice {
        text,
        level,
        secs: raw
            .secs
            .unwrap_or(DEFAULT_NOTICE_SECS)
            .clamp(*NOTICE_SECS.start(), *NOTICE_SECS.end()),
        action,
    })
}

/// The most counters a header element of a plugin of API `api` may have.
pub fn max_counters(api: u32) -> usize {
    if api >= 5 {
        MAX_COUNTERS_V5
    } else {
        MAX_COUNTERS
    }
}

/// The header element (`None` for `null`: the plugin takes its element away) of a plugin of API
/// `api`: from API 4 on it may have counters (an older one's are not read, as before), up to
/// [`max_counters`].
pub(super) fn header(raw: Option<RawHeader>, api: u32) -> Result<Option<Header>, &'static str> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let v4 = api >= 4;
    let raw_counters: Vec<RawCounter> = match raw.counters.filter(|_| v4) {
        None => Vec::new(),
        Some(value) => {
            serde_json::from_value(value).map_err(|_| "a counter has a count and a colour")?
        }
    };
    if raw_counters.len() > max_counters(api) {
        return Err(if api >= 5 {
            "a header element has at most 8 counters"
        } else {
            "a header element has at most 4 counters"
        });
    }
    let mut counters = Vec::with_capacity(raw_counters.len());
    for counter in raw_counters {
        let color = match counter.color.as_deref() {
            None => super::ui::Color::Default,
            Some(name) => super::ui::Color::from_name(name, true).ok_or("an unknown colour")?,
        };
        counters.push((counter.count, color));
    }
    let text = super::shown(&raw.text, MAX_HEADER_CHARS * RAW_FACTOR);
    // An unknown icon is left out (a newer plugin on an older Patina still shows its text).
    let icon = raw
        .icon
        .and_then(|name| ICONS.iter().copied().find(|known| *known == name));
    if text.is_empty() && icon.is_none() && counters.is_empty() {
        return Err("a header element needs a text or a known icon");
    }
    let tone = match raw.level.as_deref() {
        None | Some("info") => Tone::Info,
        Some("ok") => Tone::Ok,
        Some("warning") => Tone::Warning,
        Some("error") => Tone::Error,
        Some("neutral") => Tone::Neutral,
        Some(_) => {
            return Err("the level of a header element is ok, info, warning, error or neutral")
        }
    };
    Ok(Some(Header {
        text,
        icon,
        tone,
        tip: raw
            .tip
            .map(|tip| super::shown(&tip, MAX_TIP_CHARS * RAW_FACTOR))
            .filter(|tip| !tip.is_empty()),
        click: raw.click.map(click).transpose()?,
        secs: raw
            .secs
            .map(|secs| secs.clamp(*HEADER_SECS.start(), *HEADER_SECS.end())),
        counters,
    }))
}

/// The line at the foot of the settings page: one line of at most [`MAX_FOOTER_CHARS`]
/// characters (hidden characters removed) and a colour of API 5 (`default` without one).
pub(crate) fn footer(raw: RawFooter) -> Result<(String, super::ui::Color), &'static str> {
    if raw.text.chars().count() > MAX_FOOTER_CHARS {
        return Err("the settings footer is longer than 200 characters");
    }
    let text = super::shown(&raw.text, MAX_FOOTER_CHARS);
    if text.is_empty() {
        return Err("an empty settings footer (null takes it away)");
    }
    let color = match raw.color.as_deref() {
        None => super::ui::Color::Default,
        Some(name) => super::ui::Color::from_name(name, true).ok_or("an unknown colour")?,
    };
    Ok((text, color))
}

pub(super) fn desktop(raw: RawNotify) -> Result<Desktop, &'static str> {
    // As Patina's own notifications: no markup of notification bodies.
    let title = crate::notify::clean(&raw.title, MAX_NOTIFY_TITLE);
    if title.is_empty() {
        return Err("a desktop notification without a title");
    }
    Ok(Desktop {
        title,
        body: crate::notify::clean(&raw.body, MAX_NOTIFY_BODY * RAW_FACTOR),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw<T: serde::de::DeserializeOwned>(json: &str) -> T {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn notices_are_cut_and_checked() {
        let n = notice(raw(r#"{"text":"3 new alarms"}"#)).unwrap();
        assert_eq!(
            n,
            Notice {
                text: "3 new alarms".into(),
                level: Level::Info,
                secs: DEFAULT_NOTICE_SECS,
                action: None
            }
        );
        let n = notice(raw(
            r#"{"text":"x\u202ey","level":"error","secs":9999,"action":{"label":"Open","panel":"alarms"}}"#,
        ))
        .unwrap();
        assert_eq!(n.text, "xy", "hidden characters go");
        assert_eq!(n.level, Level::Error);
        assert_eq!(n.secs, *NOTICE_SECS.end());
        assert_eq!(
            n.action,
            Some(("Open".into(), Click::Panel("alarms".into())))
        );
        let long = notice(raw(&format!(r#"{{"text":"{}"}}"#, "a".repeat(999)))).unwrap();
        // Cut to the limit only when shown (after the masking of presentation mode).
        assert_eq!(long.text.chars().count(), MAX_NOTICE_CHARS * RAW_FACTOR);
        for bad in [
            r#"{"text":"  "}"#,
            r#"{"text":"x","level":"panic"}"#,
            r#"{"text":"x","action":{"label":"","command":"a"}}"#,
            r#"{"text":"x","action":{"label":"Go"}}"#,
            r#"{"text":"x","action":{"label":"Go","command":"a","panel":"b"}}"#,
            r#"{"text":"x","action":{"label":"Go","command":"../a"}}"#,
        ] {
            assert!(notice(raw(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn header_elements_need_a_text_or_a_known_icon() {
        assert_eq!(header(None, 3), Ok(None), "null takes it away");
        let h = header(Some(raw(
            r#"{"text":"2 alarms","icon":"bell","level":"error","tip":"Open alarms: 2","click":{"command":"show"},"secs":0}"#,
        )), 3)
        .unwrap()
        .unwrap();
        assert_eq!(h.icon, Some("bell"));
        assert_eq!(h.tone, Tone::Error);
        assert_eq!(h.click, Some(Click::Command("show".into())));
        assert_eq!(h.secs, Some(1), "at least a second");
        let unknown = header(Some(raw(r#"{"text":"x","icon":"/etc/passwd"}"#)), 3)
            .unwrap()
            .unwrap();
        assert_eq!(unknown.icon, None);
        assert_eq!(unknown.tone, Tone::Info);
        assert_eq!(unknown.secs, None, "stays");
        let icon_only = header(Some(raw(r#"{"icon":"server","level":"ok"}"#)), 3)
            .unwrap()
            .unwrap();
        assert!(icon_only.text.is_empty() && icon_only.tone == Tone::Ok);
        for bad in [
            r#"{}"#,
            r#"{"icon":"nope"}"#,
            r#"{"text":"x","level":"red"}"#,
            r#"{"text":"x","click":{}}"#,
        ] {
            assert!(header(Some(raw(bad)), 3).is_err(), "{bad}");
        }
        // API 4: counters in colours of their own, also without a text; an older plugin's are
        // not read.
        let counters = r#"{"counters":[{"count":3,"color":"purple"},{"count":0}]}"#;
        assert!(header(Some(raw(counters)), 3).is_err());
        let h = header(Some(raw(counters)), 4).unwrap().unwrap();
        assert_eq!(
            h.counters,
            vec![
                (3, super::super::ui::Color::Purple),
                (0, super::super::ui::Color::Default)
            ]
        );
        let old = header(Some(raw(r#"{"text":"x","counters":[{"count":1}]}"#)), 3);
        assert!(old.unwrap().unwrap().counters.is_empty());
        let junk = header(Some(raw(r#"{"text":"x","counters":"junk"}"#)), 3);
        assert!(
            junk.is_ok(),
            "an older plugin's are ignored, whatever they hold"
        );
        for bad in [
            r#"{"counters":[{"count":-1}]}"#,
            r#"{"counters":{"count":1}}"#,
            r#"{"counters":[{"count":1,"color":"pink"}]}"#,
            r#"{"counters":[{"count":1,"tip":"x"}]}"#,
            r#"{"counters":[{"count":1},{"count":2},{"count":3},{"count":4},{"count":5}]}"#,
        ] {
            assert!(header(Some(raw(bad)), 4).is_err(), "{bad}");
        }
        // API 5: up to 8 counters; API 4 keeps its 4.
        let eight = r#"{"counters":[{"count":1},{"count":2},{"count":3},{"count":4},{"count":5},{"count":6},{"count":7},{"count":8,"color":"orange"}]}"#;
        assert_eq!(
            header(Some(raw(eight)), 5).unwrap().unwrap().counters.len(),
            8
        );
        assert!(header(Some(raw(eight)), 4).is_err(), "API 4 stays at 4");
        let nine = eight.replace(r#"{"count":1},"#, r#"{"count":1},{"count":9},"#);
        assert!(header(Some(raw(&nine)), 5).is_err());
        assert_eq!(max_counters(4), MAX_COUNTERS);
        assert_eq!(max_counters(5), MAX_COUNTERS_V5);
        let mut sorted = ICONS;
        sorted.sort_unstable();
        assert_eq!(sorted, ICONS, "sorted, without doubles");
        assert!(ICONS.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn desktop_notifications_hold_no_markup() {
        let d = desktop(raw(r#"{"title":"<b>Alarm</b>","body":"Rack 4 & 5\nhot"}"#)).unwrap();
        assert_eq!(d.title, "bAlarm/b");
        assert_eq!(d.body, "Rack 4 5 hot", "white space runs made one");
        assert!(desktop(raw(r#"{"title":"<>"}"#)).is_err());
    }

    #[test]
    fn a_settings_footer_is_one_short_line_in_a_colour() {
        let footer_of =
            |json: &str| footer(serde_json::from_str::<RawFooter>(json).map_err(|_| "x")?);
        assert_eq!(
            footer_of(r#"{"text":"last fetch 12:00\u202e\nok","color":"success"}"#),
            Ok((
                "last fetch 12:00 ok".to_owned(),
                super::super::ui::Color::Success
            ))
        );
        assert_eq!(
            footer_of(r#"{"text":"x"}"#),
            Ok(("x".to_owned(), super::super::ui::Color::Default))
        );
        let long = format!(r#"{{"text":"{}"}}"#, "x".repeat(MAX_FOOTER_CHARS + 1));
        assert!(footer_of(&long).is_err());
        let fits = format!(r#"{{"text":"{}"}}"#, "x".repeat(MAX_FOOTER_CHARS));
        assert!(footer_of(&fits).is_ok());
        for bad in [
            r#"{"text":"  "}"#,
            r#"{"text":"x","color":"pink"}"#,
            r#"{"text":"x","html":"<b>"}"#,
        ] {
            assert!(footer_of(bad).is_err(), "{bad}");
        }
    }

    /// A sidebar's answer (`ui::parse_answer`) carries the footer and up to 8 counters from
    /// API 5 on; an API 4 one is refused or limited as before.
    #[test]
    fn sidebar_answers_carry_the_api5_display_actions() {
        use super::super::ui::{parse_answer, PanelAction};
        let footer = br#"{"actions":[{"settings_footer":{"text":"ok"}},{"settings_footer":null}]}"#;
        let answer = parse_answer(footer, 5).unwrap();
        assert!(matches!(
            answer.actions.as_slice(),
            [
                PanelAction::SettingsFooter(Some(_)),
                PanelAction::SettingsFooter(None)
            ]
        ));
        assert!(parse_answer(footer, 4).is_err());
        let long = format!(
            r#"{{"actions":[{{"settings_footer":{{"text":"{}"}}}}]}}"#,
            "x".repeat(MAX_FOOTER_CHARS + 1)
        );
        assert!(parse_answer(long.as_bytes(), 5).is_err());
        let counters: Vec<String> = (0..MAX_COUNTERS_V5)
            .map(|n| format!(r#"{{"count":{n}}}"#))
            .collect();
        let header = format!(
            r#"{{"actions":[{{"header":{{"counters":[{}]}}}}]}}"#,
            counters.join(",")
        );
        assert!(parse_answer(header.as_bytes(), 5).is_ok());
        assert!(parse_answer(header.as_bytes(), 4).is_err());
    }
}
