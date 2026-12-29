// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a plugin of API 3 shows: notices at the bottom of the window ([`Notice`]), its own
//! element in the header ([`Header`], right `status`; counters API 4) and desktop notifications
//! ([`Desktop`], right `notify`). Patina draws them in its own style: a plugin names a level and
//! an icon from [`ICONS`], never a colour or an image. Patina cuts every text to the limits in
//! `limits.rs`.

use serde::Serialize;

/// The icons a header element may name (Patina's own; an unknown name is left out).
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    Info,
    Warning,
    Error,
}

/// The colour of the header element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Ok,
    #[default]
    Info,
    Warning,
    Error,
    Neutral,
}

/// What a click on a notice's button or on the header element does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Click {
    /// Runs one of the plugin's commands (needs the right `palette`).
    Command(String),
    /// Opens one of the plugin's sidebars.
    Panel(String),
}

/// The button of a notice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Button {
    pub label: String,
    #[serde(flatten)]
    pub click: Click,
}

/// A notice: shown at the bottom of the window with the plugin's name, for `secs` seconds (1 to
/// 120, default 6). No right needed; at most 10 a minute.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub text: String,
    pub level: Level,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secs: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Button>,
}

impl Notice {
    pub fn new(text: &str, level: Level) -> Self {
        Self {
            text: text.to_owned(),
            level,
            ..Self::default()
        }
    }

    pub fn secs(mut self, secs: u32) -> Self {
        self.secs = Some(secs);
        self
    }

    /// A button that runs the plugin's command `id`.
    pub fn command(mut self, label: &str, id: &str) -> Self {
        self.action = Some(Button {
            label: label.to_owned(),
            click: Click::Command(id.to_owned()),
        });
        self
    }

    /// A button that opens the plugin's sidebar `id`.
    pub fn panel(mut self, label: &str, id: &str) -> Self {
        self.action = Some(Button {
            label: label.to_owned(),
            click: Click::Panel(id.to_owned()),
        });
        self
    }
}

/// The plugin's element in the header (right `status`): it stays until the plugin sends another
/// one or `None`, or for `secs` seconds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Header {
    /// May be empty when there is an icon.
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub level: Tone,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub click: Option<Click>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secs: Option<u32>,
    /// Numbers after the text, each in a colour of its own (API 4, at most [`MAX_COUNTERS`];
    /// API 5 at most [`MAX_COUNTERS_V5`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub counters: Vec<Counter>,
}

/// Counters of one header element (API 4; Patina refuses an element with more), and of a
/// plugin of API 5.
pub const MAX_COUNTERS: usize = 4;
pub const MAX_COUNTERS_V5: usize = 8;

/// A counter of the header element (API 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Counter {
    pub count: u32,
    pub color: super::panel::Color,
}

impl Header {
    pub fn new(text: &str, level: Tone) -> Self {
        Self {
            text: text.to_owned(),
            level,
            ..Self::default()
        }
    }

    /// One of [`ICONS`].
    pub fn icon(mut self, name: &str) -> Self {
        self.icon = Some(name.to_owned());
        self
    }

    pub fn tip(mut self, tip: &str) -> Self {
        self.tip = Some(tip.to_owned());
        self
    }

    pub fn click(mut self, click: Click) -> Self {
        self.click = Some(click);
        self
    }

    pub fn secs(mut self, secs: u32) -> Self {
        self.secs = Some(secs);
        self
    }

    /// One more counter after the text (API 4); past [`MAX_COUNTERS`] it is left out, since
    /// Patina would refuse the whole element.
    pub fn counter(mut self, count: u32, color: super::panel::Color) -> Self {
        if self.counters.len() < MAX_COUNTERS {
            self.counters.push(Counter { count, color });
        }
        self
    }

    /// [`Header::counter`] for a plugin of API 5: up to [`MAX_COUNTERS_V5`] counters. Patina
    /// shows the element only when the header has room for all of it.
    pub fn counter_v5(mut self, count: u32, color: super::panel::Color) -> Self {
        if self.counters.len() < MAX_COUNTERS_V5 {
            self.counters.push(Counter { count, color });
        }
        self
    }
}

/// The line at the foot of the plugin's settings page (API 5,
/// [`Action::SettingsFooter`](crate::Action::SettingsFooter)): one line of at most
/// [`MAX_SETTINGS_FOOTER`](crate::limits::MAX_SETTINGS_FOOTER) characters, with a colour dot
/// before it. Patina keeps it while the plugin runs, until the plugin sets another or `None`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Footer {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<super::panel::Color>,
}

impl Footer {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            color: None,
        }
    }

    pub fn color(mut self, color: super::panel::Color) -> Self {
        self.color = Some(color);
        self
    }
}

/// A desktop notification (right `notify`): Patina puts the plugin's title in front of `title`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Desktop {
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
}
