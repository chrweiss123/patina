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
/// Counters of one header element (API 4).
pub const MAX_COUNTERS: usize = 4;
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

/// The header element (`None` for `null`: the plugin takes its element away); `v4`: the
/// plugin is of API 4 and may have counters (an older one's are not read, as before).
pub(super) fn header(raw: Option<RawHeader>, v4: bool) -> Result<Option<Header>, &'static str> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let raw_counters: Vec<RawCounter> = match raw.counters.filter(|_| v4) {
        None => Vec::new(),
        Some(value) => {
            serde_json::from_value(value).map_err(|_| "a counter has a count and a colour")?
        }
    };
    if raw_counters.len() > MAX_COUNTERS {
        return Err("a header element has at most 4 counters");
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
        assert_eq!(header(None, false), Ok(None), "null takes it away");
        let h = header(Some(raw(
            r#"{"text":"2 alarms","icon":"bell","level":"error","tip":"Open alarms: 2","click":{"command":"show"},"secs":0}"#,
        )), false)
        .unwrap()
        .unwrap();
        assert_eq!(h.icon, Some("bell"));
        assert_eq!(h.tone, Tone::Error);
        assert_eq!(h.click, Some(Click::Command("show".into())));
        assert_eq!(h.secs, Some(1), "at least a second");
        let unknown = header(Some(raw(r#"{"text":"x","icon":"/etc/passwd"}"#)), false)
            .unwrap()
            .unwrap();
        assert_eq!(unknown.icon, None);
        assert_eq!(unknown.tone, Tone::Info);
        assert_eq!(unknown.secs, None, "stays");
        let icon_only = header(Some(raw(r#"{"icon":"server","level":"ok"}"#)), false)
            .unwrap()
            .unwrap();
        assert!(icon_only.text.is_empty() && icon_only.tone == Tone::Ok);
        for bad in [
            r#"{}"#,
            r#"{"icon":"nope"}"#,
            r#"{"text":"x","level":"red"}"#,
            r#"{"text":"x","click":{}}"#,
        ] {
            assert!(header(Some(raw(bad)), false).is_err(), "{bad}");
        }
        // API 4: counters in colours of their own, also without a text; an older plugin's are
        // not read.
        let counters = r#"{"counters":[{"count":3,"color":"purple"},{"count":0}]}"#;
        assert!(header(Some(raw(counters)), false).is_err());
        let h = header(Some(raw(counters)), true).unwrap().unwrap();
        assert_eq!(
            h.counters,
            vec![
                (3, super::super::ui::Color::Purple),
                (0, super::super::ui::Color::Default)
            ]
        );
        let old = header(Some(raw(r#"{"text":"x","counters":[{"count":1}]}"#)), false);
        assert!(old.unwrap().unwrap().counters.is_empty());
        let junk = header(Some(raw(r#"{"text":"x","counters":"junk"}"#)), false);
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
            assert!(header(Some(raw(bad)), true).is_err(), "{bad}");
        }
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
}
