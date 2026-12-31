// SPDX-License-Identifier: GPL-3.0-or-later
//! `plugin.toml` of plugin API 7, read strictly.
//!
//! One TOML file, parsed by the `toml` crate into structs that refuse unknown keys. Every text is
//! one line without control, bidi or invisible characters (a manifest cannot dress itself up in
//! the UI), every list has a limit, and every error names the place and what to change. Nothing
//! half-understood is installed: the first problem refuses the whole file.
//!
//! ```toml
//! id = "alarm-list"                  # [a-z0-9-], at most 40 characters; the folder name
//! name = "Alarm list"
//! version = "1.2.0"                  # X.Y.Z
//! api = 7                           # or api = "7.1" for a plugin that needs the 7.1 additions
//! authors = ["Jane Doe <jane@example.org>"]
//! license = "MIT OR Apache-2.0"
//! description = "Shows the open alarms of a monitoring server."
//! component = "plugin.wasm"          # or: script = "main.lua" (and modules = ["util.lua"])
//! icon = "icon.png"                  # optional
//!
//! [[rights]]                         # what the plugin asks for, each with a reason
//! id = "net.fetch"
//! why = "Reads the alarm list from the monitoring server."
//!
//! [net]                              # targets of net.fetch: name = "host" or "host:port", https only
//! monitoring = "monitor.example.org"
//!
//! [docks]                            # what init registers; checked by `registration::check`
//! sidebar = ["alarms"]
//! command = ["refresh"]
//!
//! [[settings]]                       # one page of the settings window
//! id = "general"
//! title = "settings-general"         # ids of messages of l10n/en.ftl
//! [[settings.items]]
//! key = "interval"
//! title = "setting-interval"
//! kind = "integer"
//! min = 10
//! max = 3600
//! default = 60
//!
//! [l10n]
//! files = ["l10n/en.ftl", "l10n/de.ftl"]
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;

use super::net::{self, HostEntry, NetSchema};
use crate::cleantext::is_hidden;

/// The API this module reads and writes: the one constant of the plugin interface
/// (`patina_ids::PLUGIN_API`).
pub const API: u32 = patina_ids::PLUGIN_API;
/// The newest minor version of the API this Patina runs (`api = "7.1"`).
pub const API_MINOR: u32 = patina_ids::PLUGIN_API_MINOR;
pub const MAX_MANIFEST: usize = 64 << 10;
pub const MAX_ID: usize = 40;
pub const MAX_NAME: usize = 60;
pub const MAX_DESCRIPTION: usize = 200;
pub const MAX_AUTHOR: usize = 80;
pub const MAX_AUTHORS: usize = 8;
pub const MAX_LICENSE: usize = 80;
pub const MAX_WHY: usize = 160;
pub const MAX_RIGHTS: usize = 48;
pub const MAX_DOCK_IDS: usize = 64;
pub const MAX_DOCK_ID: usize = 64;
pub const MAX_TARGETS: usize = net::MAX_HOSTS;
pub const MAX_TARGET_NAME: usize = 32;
pub const MAX_L10N: usize = 16;
pub const MAX_MODULES: usize = 16;
pub const MAX_SECTIONS: usize = 8;
pub const MAX_ITEMS: usize = 32;
pub const MAX_CHOICES: usize = 32;
/// The colour names a choice of a setting may use (design tokens, never a raw colour).
pub const CHOICE_COLORS: &[&str] = &["accent", "success", "warning", "danger", "info", "purple"];
pub const MAX_MSG_ID: usize = 64;
pub const MAX_TEXT_DEFAULT: usize = 1024;
/// A key of a setting, as everywhere (`[a-z0-9._-]`).
pub const MAX_KEY: usize = 64;
/// Patina commands a plugin may name in `[commands] patina`.
pub const MAX_PATINA_COMMANDS: usize = 16;
/// Entries of `[docks.enabled_by]`.
pub const MAX_ENABLED_BY: usize = 64;

/// A problem in plugin.toml: where, and what to change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestError {
    /// `line 3, column 7`, `rights[2].id`, ... (empty: the file as a whole).
    pub at: String,
    pub message: String,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.at.is_empty() {
            write!(f, "plugin.toml: {}", self.message)
        } else {
            write!(f, "plugin.toml, {}: {}", self.at, self.message)
        }
    }
}

impl std::error::Error for ManifestError {}

fn fail<T>(at: impl Into<String>, message: impl Into<String>) -> Result<T, ManifestError> {
    Err(ManifestError {
        at: at.into(),
        message: message.into(),
    })
}

// ---------------------------------------------------------------------------
// The result
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    /// Plain `X.Y.Z`.
    pub version: String,
    pub authors: Vec<String>,
    pub license: String,
    pub description: String,
    /// The minor version of API 7 the plugin needs: 0 for `api = 7`, 1 for `api = "7.1"`. A
    /// plugin of 7.0 runs unchanged; the additions of 7.1 (see [`RIGHTS_71`]) need 1.
    pub api_minor: u32,
    pub entry: Entry,
    /// More Lua files the script may `require` (flat names), only with `script`.
    pub modules: Vec<String>,
    pub icon: Option<String>,
    /// In the order of the file, each right once.
    pub rights: Vec<RightAsk>,
    pub docks: Docks,
    /// The Patina commands the plugin may ask to run (`[commands] patina`), with the right
    /// `commands.patina`; the user still confirms each run.
    pub patina_commands: Vec<String>,
    /// The targets of `net.fetch`, by name.
    pub net: Vec<NetTarget>,
    pub settings: Vec<SettingsSection>,
    /// `l10n/<lang>.ftl`, sorted.
    pub l10n: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A WebAssembly component (file name).
    Component(String),
    /// A Lua script (file name).
    Script(String),
}

impl Entry {
    pub fn file(&self) -> &str {
        match self {
            Entry::Component(f) | Entry::Script(f) => f,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RightAsk {
    pub id: String,
    pub why: String,
}

/// The dock points the plugin registers in `init`, by their ids without the plugin's prefix.
/// The settings sections are in [`Manifest::settings`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Docks {
    pub sidebar: Vec<String>,
    pub pane: Vec<String>,
    pub pane_header: Vec<String>,
    pub pane_footer: Vec<String>,
    pub mark: Vec<String>,
    pub hover: Vec<String>,
    pub menu: Vec<String>,
    pub command: Vec<String>,
    pub topbar: Vec<String>,
    pub statusbar: Vec<String>,
    /// The plugin marks text with the `marks` export, without a declared rule (7.1).
    pub code_marks: bool,
    /// `kind.id` of a contribution → the key of a flag setting that switches it on (7.1).
    pub enabled_by: BTreeMap<String, String>,
}

impl Docks {
    /// The lists of ids by the name `enabled_by` uses for them.
    fn lists(&self) -> [(&'static str, &Vec<String>); 10] {
        [
            ("sidebar", &self.sidebar),
            ("pane", &self.pane),
            ("pane_header", &self.pane_header),
            ("pane_footer", &self.pane_footer),
            ("mark", &self.mark),
            ("hover", &self.hover),
            ("menu", &self.menu),
            ("command", &self.command),
            ("topbar", &self.topbar),
            ("statusbar", &self.statusbar),
        ]
    }

    /// The right each non-empty list needs, with the list.
    pub fn used(&self) -> Vec<(&'static str, &[String])> {
        [
            ("dock.sidebar", &self.sidebar),
            ("dock.pane", &self.pane),
            ("dock.pane.header", &self.pane_header),
            ("dock.pane.footer", &self.pane_footer),
            ("dock.mark", &self.mark),
            ("dock.hover", &self.hover),
            ("dock.menu", &self.menu),
            ("dock.command", &self.command),
            ("dock.topbar", &self.topbar),
            ("dock.statusbar", &self.statusbar),
        ]
        .into_iter()
        .filter(|(right, ids)| !ids.is_empty() || (*right == "dock.mark" && self.code_marks))
        .map(|(right, ids)| (right, ids.as_slice()))
        .collect()
    }
}

/// A target of `net.fetch`: https to this host and port only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetTarget {
    pub name: String,
    pub host: HostEntry,
}

impl NetTarget {
    /// `name=host[:port]`: how a consent record writes it.
    pub fn id(&self) -> String {
        format!("{}={}", self.name, self.host.id())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsSection {
    pub id: String,
    /// The id of a message of l10n/en.ftl.
    pub title: String,
    pub items: Vec<SettingItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingItem {
    pub key: String,
    pub title: String,
    pub help: Option<String>,
    pub kind: SettingKind,
    pub default: SettingValue,
    /// A `when` expression (empty: always).
    pub applies: String,
    pub restart: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingKind {
    Flag,
    Integer {
        min: i64,
        max: i64,
        step: i64,
    },
    Number {
        min: f64,
        max: f64,
        step: f64,
    },
    Text {
        secret: bool,
        multiline: bool,
    },
    /// `(value, label, color)`: the label is a message id, the colour (7.1) the name of a token
    /// of [`CHOICE_COLORS`] the value is shown in.
    Choice(Vec<(String, String, Option<String>)>),
    /// A button on the settings page that runs one of the plugin's own commands (7.1). It holds
    /// no value. `label` is a message id; without one the button says "Run".
    Button {
        command: String,
        label: Option<String>,
    },
    /// Rows the plugin writes with `settings.set` and the user only reads (7.1): the value is
    /// JSON text, see [`crate::plugin::tree`].
    Tree,
    /// The name of a colour token.
    Color,
    /// An address the user types (API 7.1): the value is `host[:port]` or empty. See
    /// [`NetSchema`] for what it may be.
    NetTarget(NetSchema),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    Flag(bool),
    Integer(i64),
    Number(f64),
    Text(String),
}

impl Manifest {
    /// What the user approves with the right `net.fetch`: the `[net]` targets (`name=host`) and
    /// the schema of every `net_target` setting (`key=~schema`, see [`NetSchema::key`]). A schema
    /// that changes with an update is a new question, like a new target.
    pub fn consent_targets(&self) -> Vec<String> {
        let mut out: Vec<String> = self.net.iter().map(NetTarget::id).collect();
        out.extend(self.net_target_ids().into_values());
        out
    }

    /// The `net_target` settings: key → the id of its schema in a consent record.
    pub fn net_target_ids(&self) -> BTreeMap<String, String> {
        self.settings
            .iter()
            .flat_map(|s| &s.items)
            .filter_map(|i| match &i.kind {
                SettingKind::NetTarget(schema) => {
                    Some((i.key.clone(), format!("{}={}", i.key, schema.key())))
                }
                _ => None,
            })
            .collect()
    }

    pub fn asks(&self, right: &str) -> bool {
        self.rights.iter().any(|r| r.id == right)
    }

    /// Every file of the package besides plugin.toml and the hash list and signature, sorted.
    pub fn files(&self) -> Vec<String> {
        let mut files: BTreeSet<String> = BTreeSet::new();
        files.insert(self.entry.file().to_owned());
        files.extend(self.modules.iter().cloned());
        files.extend(self.icon.iter().cloned());
        files.extend(self.l10n.iter().cloned());
        files.into_iter().collect()
    }

    #[cfg(any(test, fuzzing))]
    /// The facts of the manifest, one per line (golden files of the tests and fuzz targets).
    pub fn summary(&self) -> String {
        let mut out = format!(
            "{} {} (api {API})\nname: {}\nauthors: {}\nlicense: {}\n",
            self.id,
            self.version,
            self.name,
            self.authors.join("; "),
            self.license
        );
        match &self.entry {
            Entry::Component(f) => out += &format!("component: {f}\n"),
            Entry::Script(f) => out += &format!("script: {f}\n"),
        }
        if !self.modules.is_empty() {
            out += &format!("modules: {}\n", self.modules.join(", "));
        }
        if let Some(icon) = &self.icon {
            out += &format!("icon: {icon}\n");
        }
        if self.api_minor > 0 {
            out += &format!("api-minor: {}\n", self.api_minor);
        }
        for r in &self.rights {
            out += &format!("right: {}\n", r.id);
        }
        if !self.patina_commands.is_empty() {
            out += &format!("patina commands: {}\n", self.patina_commands.join(", "));
        }
        if self.docks.code_marks {
            out += "code marks\n";
        }
        for (key, setting) in &self.docks.enabled_by {
            out += &format!("enabled by: {key} = {setting}\n");
        }
        for (right, ids) in self.docks.used() {
            out += &format!("{right}: {}\n", ids.join(", "));
        }
        for t in &self.net {
            out += &format!("net: {}\n", t.id());
        }
        for s in &self.settings {
            let keys: Vec<&str> = s.items.iter().map(|i| i.key.as_str()).collect();
            out += &format!("settings {}: {}\n", s.id, keys.join(", "));
            for i in &s.items {
                match &i.kind {
                    SettingKind::Button { command, .. } => {
                        out += &format!("button {}: command {command}\n", i.key);
                    }
                    SettingKind::Tree => out += &format!("tree {}\n", i.key),
                    SettingKind::Choice(list) if list.iter().any(|c| c.2.is_some()) => {
                        let colours: Vec<String> = list
                            .iter()
                            .filter_map(|(v, _, c)| Some(format!("{v}={}", c.as_ref()?)))
                            .collect();
                        out += &format!("choice colours {}: {}\n", i.key, colours.join(", "));
                    }
                    _ => {}
                }
                if let SettingKind::NetTarget(n) = &i.kind {
                    let ports: Vec<String> = n.ports.iter().map(u16::to_string).collect();
                    out += &format!(
                        "net target {}: host {} ports {} ip {} private {}\n",
                        i.key,
                        n.host.as_deref().unwrap_or("-"),
                        ports.join(","),
                        n.ip,
                        n.private
                    );
                }
            }
        }
        if !self.l10n.is_empty() {
            out += &format!("l10n: {}\n", self.l10n.join(", "));
        }
        out
    }
}

// ---------------------------------------------------------------------------
// The rights a plugin may ask for
// ---------------------------------------------------------------------------

/// The rights of plugin API 7 (docs/plugins/src/interface.md); `events.<kind>` is any kind.
pub const RIGHTS: &[&str] = &[
    "log",
    "net.fetch",
    "store",
    "secrets.use",
    "secrets.list",
    "pane.read",
    "pane.selection",
    "pane.cwd",
    "pane.send",
    "commands.run",
    "events.publish",
    "ui.toast",
    "clipboard.write",
    "settings",
    "timer",
    "dock.sidebar",
    "dock.pane",
    "dock.pane.header",
    "dock.pane.footer",
    "dock.mark",
    "dock.hover",
    "dock.menu",
    "dock.command",
    "dock.topbar",
    "dock.statusbar",
    "dock.settings",
    "dock.refresh",
    // API 7.1
    "commands.patina",
    "dock.open",
    "pane.host",
    "files.dialog",
];

/// The rights added in API 7.1: a manifest that asks for one says `api = "7.1"`.
pub const RIGHTS_71: &[&str] = &["commands.patina", "dock.open", "pane.host", "files.dialog"];
/// Whether `id` is a right a plugin may ask for.
pub fn right_known(id: &str) -> bool {
    if RIGHTS.contains(&id) {
        return true;
    }
    id.strip_prefix("events.").is_some_and(|kind| {
        !kind.is_empty()
            && kind.len() <= 40
            && kind
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// The known right closest to `id`, if it is close enough to be a typo.
fn closest_right(id: &str) -> Option<&'static str> {
    RIGHTS
        .iter()
        .map(|known| (edit_distance(id, known), *known))
        .filter(|(d, known)| *d <= 2.max(known.len() / 5))
        .min()
        .map(|(_, known)| known)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

// ---------------------------------------------------------------------------
// Raw (serde) shapes
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Head {
    api: Option<toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: String,
    name: String,
    version: String,
    #[allow(dead_code, reason = "checked in the first pass")]
    api: toml::Value,
    authors: Vec<String>,
    license: String,
    description: String,
    component: Option<String>,
    script: Option<String>,
    #[serde(default)]
    modules: Vec<String>,
    icon: Option<String>,
    #[serde(default)]
    rights: Vec<RawRight>,
    #[serde(default)]
    docks: RawDocks,
    #[serde(default)]
    commands: RawCommands,
    #[serde(default)]
    net: BTreeMap<String, String>,
    #[serde(default)]
    settings: Vec<RawSection>,
    l10n: Option<RawL10n>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRight {
    id: String,
    why: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDocks {
    #[serde(default)]
    sidebar: Vec<String>,
    #[serde(default)]
    pane: Vec<String>,
    #[serde(default)]
    pane_header: Vec<String>,
    #[serde(default)]
    pane_footer: Vec<String>,
    #[serde(default)]
    mark: Vec<String>,
    #[serde(default)]
    hover: Vec<String>,
    #[serde(default)]
    menu: Vec<String>,
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    topbar: Vec<String>,
    #[serde(default)]
    statusbar: Vec<String>,
    #[serde(default)]
    code_marks: bool,
    #[serde(default)]
    enabled_by: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCommands {
    #[serde(default)]
    patina: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawL10n {
    files: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSection {
    id: String,
    title: String,
    #[serde(default)]
    items: Vec<RawItem>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItem {
    key: String,
    title: String,
    help: Option<String>,
    kind: String,
    min: Option<toml::Value>,
    max: Option<toml::Value>,
    step: Option<toml::Value>,
    secret: Option<bool>,
    multiline: Option<bool>,
    choices: Option<Vec<RawChoice>>,
    schemes: Option<Vec<String>>,
    ports: Option<Vec<toml::Value>>,
    host: Option<String>,
    ip: Option<bool>,
    private: Option<bool>,
    command: Option<String>,
    label: Option<String>,
    default: Option<toml::Value>,
    #[serde(default)]
    applies: String,
    #[serde(default)]
    restart: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChoice {
    value: String,
    label: String,
    color: Option<String>,
}

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

/// One line of text: not empty, nothing hidden or bidi, no white space at the ends.
fn line(at: &str, text: &str, max: usize) -> Result<(), ManifestError> {
    if text.is_empty() {
        return fail(at, "must not be empty");
    }
    if text.trim() != text {
        return fail(at, "must not start or end with white space");
    }
    if text.chars().count() > max {
        return fail(at, format!("is longer than {max} characters"));
    }
    if let Some(c) = text
        .chars()
        .find(|c| is_hidden(*c) || (c.is_whitespace() && *c != ' '))
    {
        return fail(
            at,
            format!(
                "holds a control or invisible character (U+{:04X}); write plain text on one line",
                u32::from(c)
            ),
        );
    }
    Ok(())
}

pub fn valid_plugin_id(id: &str) -> bool {
    super::valid_name(id) && id.len() <= MAX_ID
}

/// The id of a Fluent message: ASCII letters, digits, `-` and `_`, starting with a letter.
pub fn valid_msg_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= MAX_MSG_ID
        && b[0].is_ascii_alphabetic()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_')
}

fn msg(at: &str, id: &str) -> Result<(), ManifestError> {
    if valid_msg_id(id) {
        Ok(())
    } else {
        fail(
            at,
            format!("{id:?} is no message id (letters, digits, - and _, starting with a letter; it names a message of l10n/en.ftl)"),
        )
    }
}

/// A flat file name `name.ext` of lower-case letters, digits, `-`, `_` and `.`.
pub fn valid_file(name: &str, ext: &str) -> bool {
    name.strip_suffix(ext)
        .and_then(|s| s.strip_suffix('.'))
        .is_some_and(|s| {
            !s.is_empty()
                && s.len() <= 40
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        })
}

fn file_name(at: &str, name: &str, ext: &str) -> Result<(), ManifestError> {
    if valid_file(name, ext) {
        Ok(())
    } else {
        fail(
            at,
            format!("{name:?} must be a plain file name like \"plugin.{ext}\" (lower-case letters, digits, - and _, no folder) ending in .{ext}"),
        )
    }
}

/// `l10n/<lang>.ftl` with a language like `en`, `de`, `pt-br`.
pub fn valid_l10n(path: &str) -> bool {
    path.strip_prefix("l10n/")
        .and_then(|p| p.strip_suffix(".ftl"))
        .is_some_and(|l| {
            let mut parts = l.split('-');
            let first = parts.next().unwrap_or("");
            let rest_ok = parts.all(|p| {
                (2..=8).contains(&p.len())
                    && p.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            });
            (2..=3).contains(&first.len())
                && first.bytes().all(|b| b.is_ascii_lowercase())
                && rest_ok
        })
}

fn l10n_path(at: &str, path: &str) -> Result<(), ManifestError> {
    if valid_l10n(path) {
        Ok(())
    } else {
        fail(
            at,
            format!("{path:?} must look like \"l10n/en.ftl\" or \"l10n/pt-br.ftl\""),
        )
    }
}

fn dock_ids(at: &str, ids: &[String]) -> Result<(), ManifestError> {
    if ids.len() > MAX_DOCK_IDS {
        return fail(at, format!("lists more than {MAX_DOCK_IDS} ids"));
    }
    let mut seen = BTreeSet::new();
    for (i, id) in ids.iter().enumerate() {
        let here = format!("{at}[{i}]");
        if id.len() > MAX_DOCK_ID || !patina_ids::valid_id(id) {
            return fail(
                here,
                format!("{id:?} is no valid id (a-z, 0-9, . _ - only, at most {MAX_DOCK_ID} characters, no empty part)"),
            );
        }
        if !seen.insert(id) {
            return fail(here, format!("{id:?} is listed twice"));
        }
    }
    Ok(())
}

/// `[docks.enabled_by]`: each key `kind.id` names a contribution the manifest declares.
fn enabled_by(d: &Docks) -> Result<(), ManifestError> {
    if d.enabled_by.len() > MAX_ENABLED_BY {
        return fail(
            "docks.enabled_by",
            format!("has more than {MAX_ENABLED_BY} entries"),
        );
    }
    for (key, setting) in &d.enabled_by {
        let at = format!("docks.enabled_by.{key}");
        let declared = key.split_once('.').is_some_and(|(kind, id)| {
            d.lists()
                .iter()
                .any(|(name, ids)| *name == kind && ids.iter().any(|i| i == id))
        });
        if !declared {
            return fail(at, "is not `kind.id` of a contribution declared in [docks] (kinds: sidebar, pane, pane_header, pane_footer, mark, hover, menu, command, topbar, statusbar)");
        }
        if setting.len() > MAX_KEY || !patina_ids::valid_id(setting) {
            return fail(at, format!("{setting:?} is no valid setting key"));
        }
    }
    Ok(())
}

/// `[commands] patina`: ids of Patina's own commands. Whether a command exists, and whether it is
/// one a plugin may ask for, is decided when it runs (the registry is not known here).
fn patina_commands(ids: Vec<String>) -> Result<Vec<String>, ManifestError> {
    if ids.len() > MAX_PATINA_COMMANDS {
        return fail(
            "commands.patina",
            format!("lists more than {MAX_PATINA_COMMANDS} commands"),
        );
    }
    let mut seen = BTreeSet::new();
    for (i, id) in ids.iter().enumerate() {
        let at = format!("commands.patina[{i}]");
        if id.len() > MAX_DOCK_ID || !patina_ids::valid_id(id) {
            return fail(at, format!("{id:?} is no command id (a-z, 0-9, . _ -)"));
        }
        if id.starts_with("plugin.") {
            return fail(
                at,
                format!("{id:?} is the command of a plugin; plugin commands need the right \"commands.run\" and no entry here"),
            );
        }
        if !seen.insert(id) {
            return fail(at, format!("{id:?} is listed twice"));
        }
    }
    Ok(ids)
}

fn position(text: &str, offset: usize) -> String {
    let offset = offset.min(text.len());
    let before = &text[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    format!("line {line}, column {column}")
}

fn toml_error(text: &str, e: &toml::de::Error) -> ManifestError {
    ManifestError {
        at: e
            .span()
            .map(|s| position(text, s.start))
            .unwrap_or_default(),
        // The first line only: the rest is a drawing of the source.
        message: e
            .message()
            .lines()
            .next()
            .unwrap_or("not valid TOML")
            .to_owned(),
    }
}

/// Reads plugin.toml.
pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
    if text.len() > MAX_MANIFEST {
        return fail("", format!("is larger than {} KiB", MAX_MANIFEST >> 10));
    }
    // The API first: a manifest of another API is told so, not told about its unknown keys.
    let head: Head = toml::from_str(text).map_err(|e| toml_error(text, &e))?;
    let api_minor = match head.api {
        Some(toml::Value::Integer(n)) if n == i64::from(API) => 0,
        // Patina 2.x ran APIs 1 to 6; a package of any of them never runs here.
        Some(toml::Value::Integer(n)) if n < i64::from(API) => {
            return fail(
                "api",
                format!("api = {n}: this plugin was built for Patina 2.x; Patina 3 runs plugins of API {API} only, see the plugin documentation for how to port it"),
            )
        }
        Some(toml::Value::Integer(n)) => {
            return fail("api", format!("api = {n} needs a newer Patina than this one (this one runs API {API})"))
        }
        // `"7.1"`: the plugin needs at least that minor version. A Patina of 3.0 (API 7.0) does
        // not know the form and refuses the file, so a store or a repository can keep it from
        // an older Patina.
        Some(toml::Value::String(v)) => match api_minor(&v) {
            Some(minor) if (1..=API_MINOR).contains(&minor) => minor,
            Some(0) => return fail("api", format!("write api = {API} for a plugin of API {API}.0")),
            Some(minor) => {
                return fail("api", format!("api = \"{API}.{minor}\" needs a newer Patina than this one (this one runs API {API}.{API_MINOR})"))
            }
            None => return fail("api", format!("must be the number {API} or a text like \"{API}.{API_MINOR}\"")),
        },
        Some(_) => return fail("api", format!("must be the number {API} or a text like \"{API}.{API_MINOR}\"")),
        None => return fail("", format!("api = {API} is missing")),
    };
    let raw: Raw = toml::from_str(text).map_err(|e| toml_error(text, &e))?;
    build(raw, api_minor)
}

/// `7.N` of `api = "7.N"`.
fn api_minor(v: &str) -> Option<u32> {
    let minor = v.strip_prefix(&format!("{API}."))?;
    if minor.is_empty() || minor.len() > 3 || !minor.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // No leading zero: one way to write a version.
    if minor.len() > 1 && minor.starts_with('0') {
        return None;
    }
    minor.parse().ok()
}

fn build(raw: Raw, api_minor: u32) -> Result<Manifest, ManifestError> {
    if !valid_plugin_id(&raw.id) {
        return fail(
            "id",
            format!("{:?} is no plugin id (lower-case letters, digits and -, at most {MAX_ID} characters, not starting with -)", raw.id),
        );
    }
    line("name", &raw.name, MAX_NAME)?;
    if crate::updater::parse_version(&raw.version).is_none() || raw.version.len() > 20 {
        return fail(
            "version",
            format!("{:?} is not a version of the form X.Y.Z", raw.version),
        );
    }
    if raw.authors.is_empty() || raw.authors.len() > MAX_AUTHORS {
        return fail("authors", format!("needs 1 to {MAX_AUTHORS} authors"));
    }
    for (i, a) in raw.authors.iter().enumerate() {
        line(&format!("authors[{i}]"), a, MAX_AUTHOR)?;
    }
    line("license", &raw.license, MAX_LICENSE)?;
    line("description", &raw.description, MAX_DESCRIPTION)?;

    let entry = match (&raw.component, &raw.script) {
        (Some(c), None) => {
            file_name("component", c, "wasm")?;
            Entry::Component(c.clone())
        }
        (None, Some(s)) => {
            file_name("script", s, "lua")?;
            Entry::Script(s.clone())
        }
        (None, None) => {
            return fail(
                "",
                "names no code: set component = \"plugin.wasm\" or script = \"main.lua\"",
            )
        }
        (Some(_), Some(_)) => {
            return fail(
                "script",
                "component and script are both set; a plugin is one or the other",
            )
        }
    };
    if raw.modules.len() > MAX_MODULES {
        return fail("modules", format!("lists more than {MAX_MODULES} files"));
    }
    if !raw.modules.is_empty() && matches!(entry, Entry::Component(_)) {
        return fail(
            "modules",
            "belongs to a script (Lua files); a component has none",
        );
    }
    let mut files: BTreeSet<&str> = BTreeSet::new();
    files.insert(entry.file());
    for (i, m) in raw.modules.iter().enumerate() {
        let at = format!("modules[{i}]");
        file_name(&at, m, "lua")?;
        if !files.insert(m) {
            return fail(
                at,
                format!("{m:?} is listed twice (or is the script itself)"),
            );
        }
    }
    if let Some(icon) = &raw.icon {
        file_name("icon", icon, "png")?;
        if !files.insert(icon) {
            return fail("icon", "has the name of another file");
        }
    }

    // Rights.
    if raw.rights.len() > MAX_RIGHTS {
        return fail("rights", format!("asks for more than {MAX_RIGHTS} rights"));
    }
    let mut rights: Vec<RightAsk> = Vec::new();
    for (i, r) in raw.rights.iter().enumerate() {
        let at = format!("rights[{i}].id");
        if !right_known(&r.id) {
            let hint = closest_right(&r.id)
                .map_or_else(String::new, |k| format!(" (did you mean {k:?}?)"));
            return fail(at, format!("{:?} is not a right of API 7{hint}", r.id));
        }
        if api_minor < 1 && RIGHTS_71.contains(&r.id.as_str()) {
            return fail(
                at,
                format!("{:?} is a right of API 7.1; write api = \"7.1\" (Patina 3.0 does not know it and refuses the plugin)", r.id),
            );
        }
        if rights.iter().any(|known| known.id == r.id) {
            return fail(at, format!("{:?} is asked for twice", r.id));
        }
        line(&format!("rights[{i}].why"), &r.why, MAX_WHY)?;
        rights.push(RightAsk {
            id: r.id.clone(),
            why: r.why.clone(),
        });
    }

    // Dock points.
    let d = raw.docks;
    for (at, ids) in [
        ("docks.sidebar", &d.sidebar),
        ("docks.pane", &d.pane),
        ("docks.pane_header", &d.pane_header),
        ("docks.pane_footer", &d.pane_footer),
        ("docks.mark", &d.mark),
        ("docks.hover", &d.hover),
        ("docks.menu", &d.menu),
        ("docks.command", &d.command),
        ("docks.topbar", &d.topbar),
        ("docks.statusbar", &d.statusbar),
    ] {
        dock_ids(at, ids)?;
    }
    if api_minor < 1 && (d.code_marks || !d.enabled_by.is_empty()) {
        return fail(
            "docks",
            "code_marks and enabled_by are API 7.1; write api = \"7.1\"",
        );
    }
    let docks = Docks {
        sidebar: d.sidebar,
        pane: d.pane,
        pane_header: d.pane_header,
        pane_footer: d.pane_footer,
        mark: d.mark,
        hover: d.hover,
        menu: d.menu,
        command: d.command,
        topbar: d.topbar,
        statusbar: d.statusbar,
        code_marks: d.code_marks,
        enabled_by: d.enabled_by,
    };
    enabled_by(&docks)?;

    // Patina commands.
    if api_minor < 1 && !raw.commands.patina.is_empty() {
        return fail("commands", "is API 7.1; write api = \"7.1\"");
    }
    let patina_commands = patina_commands(raw.commands.patina)?;

    // Network targets.
    if raw.net.len() > MAX_TARGETS {
        return fail("net", format!("has more than {MAX_TARGETS} targets"));
    }
    let mut targets = Vec::new();
    let mut hosts = BTreeSet::new();
    for (name, host) in &raw.net {
        let at = format!("net.{name}");
        let name_ok = !name.is_empty()
            && name.len() <= MAX_TARGET_NAME
            && name.as_bytes()[0] != b'-'
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !name_ok {
            return fail("net", format!("the target name {name:?} must be lower-case letters, digits and - (at most {MAX_TARGET_NAME})"));
        }
        let Some(entry) = net::parse_host_entry(host) else {
            return fail(
                at,
                format!("{host:?} is not a host name with an optional port (host or host:port; lower-case DNS name, no scheme, no IP address, no wildcard, no path; requests are https only)"),
            );
        };
        if !hosts.insert(entry.clone()) {
            return fail(
                at,
                format!("{host:?} is the target of another name as well"),
            );
        }
        targets.push(NetTarget {
            name: name.clone(),
            host: entry,
        });
    }

    // l10n.
    let mut l10n: Vec<String> = Vec::new();
    if let Some(l) = &raw.l10n {
        if l.files.len() > MAX_L10N {
            return fail("l10n.files", format!("lists more than {MAX_L10N} files"));
        }
        for (i, f) in l.files.iter().enumerate() {
            let at = format!("l10n.files[{i}]");
            l10n_path(&at, f)?;
            if l10n.contains(f) {
                return fail(at, format!("{f:?} is listed twice"));
            }
            l10n.push(f.clone());
        }
        l10n.sort();
    }

    let settings = sections(raw.settings, api_minor)?;

    let m = Manifest {
        id: raw.id,
        name: raw.name,
        version: raw.version,
        authors: raw.authors,
        license: raw.license,
        description: raw.description,
        api_minor,
        entry,
        modules: raw.modules,
        icon: raw.icon,
        rights,
        docks,
        patina_commands,
        net: targets,
        settings,
        l10n,
    };
    consistent(&m)?;
    Ok(m)
}

/// Rights and what the manifest declares belong together: nothing is asked that is not used and
/// nothing is used that is not asked.
fn consistent(m: &Manifest) -> Result<(), ManifestError> {
    let right_at = |id: &str| {
        m.rights
            .iter()
            .position(|r| r.id == id)
            .map_or_else(|| "rights".to_owned(), |i| format!("rights[{i}]"))
    };
    for (right, ids) in m.docks.used() {
        if !m.asks(right) {
            return fail(
                "docks",
                format!("registers {} but plugin.toml does not ask for the right {right:?}; add it to [[rights]]", ids.join(", ")),
            );
        }
    }
    let used: BTreeSet<&str> = m.docks.used().into_iter().map(|(r, _)| r).collect();
    let settings_used = !m.settings.is_empty();
    for r in &m.rights {
        let dock_use = match r.id.as_str() {
            "dock.settings" => Some(settings_used),
            "dock.refresh" => None,
            "dock.open" => Some(!m.docks.sidebar.is_empty()),
            id if id.starts_with("dock.") => Some(used.contains(id)),
            _ => None,
        };
        if dock_use == Some(false) {
            return fail(
                right_at(&r.id),
                format!("asks for {:?} but plugin.toml declares nothing for it; remove the right (or declare the ids in [docks] / [[settings]])", r.id),
            );
        }
    }
    if settings_used && !m.asks("dock.settings") {
        return fail(
            "settings",
            "defines settings pages but plugin.toml does not ask for the right \"dock.settings\"; add it to [[rights]]",
        );
    }
    if !m.patina_commands.is_empty() && !m.asks("commands.patina") {
        return fail("commands", "names Patina commands but plugin.toml does not ask for the right \"commands.patina\"; add it to [[rights]]");
    }
    if m.patina_commands.is_empty() && m.asks("commands.patina") {
        return fail(
            right_at("commands.patina"),
            "asks for \"commands.patina\" but [commands] patina lists no command; add the ids or remove the right",
        );
    }
    if m.docks.code_marks && !(m.asks("dock.mark") && m.asks("pane.read")) {
        return fail(
            "docks.code_marks",
            "needs the rights \"dock.mark\" and \"pane.read\": the `marks` export reads the text of a pane",
        );
    }
    for (key, setting) in &m.docks.enabled_by {
        let flag = m
            .settings
            .iter()
            .flat_map(|s| &s.items)
            .any(|i| i.key == *setting && matches!(i.kind, SettingKind::Flag));
        if !flag {
            return fail(
                format!("docks.enabled_by.{key}"),
                format!("{setting:?} is no setting of kind \"flag\" in [[settings]]"),
            );
        }
    }
    for i in m.settings.iter().flat_map(|s| &s.items) {
        if let SettingKind::Button { command, .. } = &i.kind {
            if !m.docks.command.contains(command) {
                return fail(
                    "settings",
                    format!(
                        "the button {:?} names the command {command:?}, which is not in [docks] command",
                        i.key
                    ),
                );
            }
        }
    }
    let typed: Vec<&str> = m
        .settings
        .iter()
        .flat_map(|s| &s.items)
        .filter(|i| matches!(i.kind, SettingKind::NetTarget(_)))
        .map(|i| i.key.as_str())
        .collect();
    if typed.len() > MAX_TARGETS {
        return fail(
            "settings",
            format!("has more than {MAX_TARGETS} settings of the kind net_target"),
        );
    }
    // Both kinds of target are the `target` of `net.fetch`: a name is one or the other.
    if let Some(name) = typed.iter().find(|k| m.net.iter().any(|t| t.name == **k)) {
        return fail(
            "net",
            format!("the target name {name:?} is also the key of a net_target setting"),
        );
    }
    if (!m.net.is_empty() || !typed.is_empty()) && !m.asks("net.fetch") {
        return fail("net", "names targets but plugin.toml does not ask for the right \"net.fetch\"; add it to [[rights]]");
    }
    if m.net.is_empty() && typed.is_empty() && m.asks("net.fetch") {
        return fail(
            right_at("net.fetch"),
            "asks for \"net.fetch\" but there is no [net] target or net_target setting; add one (name = \"host\") or remove the right",
        );
    }
    if m.asks("settings") && !settings_used {
        return fail(
            right_at("settings"),
            "asks for \"settings\" but defines no [[settings]] page; add one or remove the right",
        );
    }
    let has_ids = !used.is_empty() || settings_used;
    if has_ids && !m.l10n.iter().any(|f| f == "l10n/en.ftl") {
        return fail(
            "l10n",
            "titles are ids of messages, so l10n/en.ftl is needed: add [l10n] files = [\"l10n/en.ftl\"] (and the file)",
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

fn sections(raw: Vec<RawSection>, api_minor: u32) -> Result<Vec<SettingsSection>, ManifestError> {
    if raw.len() > MAX_SECTIONS {
        return fail("settings", format!("has more than {MAX_SECTIONS} pages"));
    }
    let mut out: Vec<SettingsSection> = Vec::new();
    let mut keys: BTreeSet<String> = BTreeSet::new();
    for (s, sec) in raw.into_iter().enumerate() {
        let at = format!("settings[{s}]");
        if sec.id.len() > MAX_DOCK_ID || !patina_ids::valid_id(&sec.id) {
            return fail(format!("{at}.id"), format!("{:?} is no valid id", sec.id));
        }
        if out.iter().any(|k| k.id == sec.id) {
            return fail(format!("{at}.id"), format!("{:?} is used twice", sec.id));
        }
        msg(&format!("{at}.title"), &sec.title)?;
        if sec.items.is_empty() || sec.items.len() > MAX_ITEMS {
            return fail(
                format!("{at}.items"),
                format!("needs 1 to {MAX_ITEMS} items"),
            );
        }
        let mut items = Vec::new();
        for (i, it) in sec.items.into_iter().enumerate() {
            let at = format!("{at}.items[{i}]");
            if it.key.len() > MAX_KEY || !patina_ids::valid_id(&it.key) {
                return fail(
                    format!("{at}.key"),
                    format!("{:?} is no valid key (a-z, 0-9, . _ -)", it.key),
                );
            }
            if !keys.insert(it.key.clone()) {
                return fail(format!("{at}.key"), format!("{:?} is used twice", it.key));
            }
            items.push(item(&at, it, api_minor)?);
        }
        out.push(SettingsSection {
            id: sec.id,
            title: sec.title,
            items,
        });
    }
    Ok(out)
}

fn int(at: &str, v: &Option<toml::Value>, key: &str) -> Result<Option<i64>, ManifestError> {
    match v {
        None => Ok(None),
        Some(toml::Value::Integer(n)) => Ok(Some(*n)),
        Some(_) => fail(format!("{at}.{key}"), "must be a whole number"),
    }
}

fn float(at: &str, v: &Option<toml::Value>, key: &str) -> Result<Option<f64>, ManifestError> {
    match v {
        None => Ok(None),
        Some(toml::Value::Float(n)) if n.is_finite() => Ok(Some(*n)),
        #[allow(clippy::cast_precision_loss, reason = "settings bounds are small")]
        Some(toml::Value::Integer(n)) => Ok(Some(*n as f64)),
        Some(_) => fail(format!("{at}.{key}"), "must be a number"),
    }
}

/// The schema of a `net_target` setting and its default.
fn net_target(at: &str, it: &RawItem) -> Result<(SettingKind, SettingValue), ManifestError> {
    let here = |k: &str| format!("{at}.{k}");
    // The key is the `target` of `net.fetch`: the rules of a target name.
    if it.key.len() > MAX_TARGET_NAME
        || it.key.as_bytes()[0] == b'-'
        || !it
            .key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return fail(
            here("key"),
            format!("the key of a net_target setting is a target name: lower-case letters, digits and - (at most {MAX_TARGET_NAME})"),
        );
    }
    if let Some(schemes) = &it.schemes {
        if schemes.len() != 1 || schemes[0] != "https" {
            return fail(
                here("schemes"),
                "only schemes = [\"https\"] is possible: plugins reach the network over https only",
            );
        }
    }
    let ports = match &it.ports {
        None => vec![443],
        Some(list) => {
            let mut ports: Vec<u16> = Vec::new();
            for p in list {
                match p {
                    toml::Value::Integer(n) if (1..=65535).contains(n) => {
                        let n = u16::try_from(*n).unwrap_or(443);
                        if ports.contains(&n) {
                            return fail(here("ports"), format!("{n} is listed twice"));
                        }
                        ports.push(n);
                    }
                    _ => return fail(here("ports"), "must be port numbers from 1 to 65535"),
                }
            }
            if ports.is_empty() || ports.len() > net::MAX_SCHEMA_PORTS {
                return fail(
                    here("ports"),
                    format!("needs 1 to {} ports", net::MAX_SCHEMA_PORTS),
                );
            }
            ports
        }
    };
    let ip = it.ip.unwrap_or(false);
    let private = it.private.unwrap_or(false);
    if let Some(host) = &it.host {
        if !net::valid_host_pattern(host) {
            return fail(
                here("host"),
                format!("{host:?} is no host pattern (a lower-case DNS name, or *.name with at least two labels behind the *.)"),
            );
        }
    } else if !ip {
        return fail(
            here("host"),
            "needs a host pattern (host = \"*.example.org\"), or ip = true for IP addresses only",
        );
    }
    let schema = NetSchema {
        host: it.host.clone(),
        ports,
        ip,
        private,
    };
    let default = match &it.default {
        Some(toml::Value::String(s)) if s.is_empty() => String::new(),
        Some(toml::Value::String(s)) => match net::parse_target(s, &schema) {
            // An address the plugin chose is no address the user typed: the user approved the
            // schema, not a server (`default` of a plugin would be a target at once).
            Ok(_) => {
                return fail(
                    here("default"),
                    "the user types the address; leave default = \"\" (a default would be a server nobody typed)",
                )
            }
            Err(why) => {
                return fail(
                    here("default"),
                    format!("{s:?} does not fit the schema: {why}"),
                )
            }
        },
        _ => {
            return fail(
                here("default"),
                "an address setting needs default = \"\" (the user types the address)",
            )
        }
    };
    Ok((SettingKind::NetTarget(schema), SettingValue::Text(default)))
}

fn item(at: &str, it: RawItem, api_minor: u32) -> Result<SettingItem, ManifestError> {
    msg(&format!("{at}.title"), &it.title)?;
    if let Some(h) = &it.help {
        msg(&format!("{at}.help"), h)?;
    }
    if it.applies.len() > 256 || it.applies.chars().any(is_hidden) {
        return fail(
            format!("{at}.applies"),
            "must be a short one-line expression",
        );
    }
    // Which extra keys belong to which kind.
    let allowed: &[&str] = match it.kind.as_str() {
        "flag" | "color" => &[],
        "integer" | "number" => &["min", "max", "step"],
        "text" => &["secret", "multiline"],
        "choice" => &["choices"],
        "net_target" => &["schemes", "ports", "host", "ip", "private"],
        "button" => &["command", "label"],
        "tree" => &[],
        other => {
            return fail(
                format!("{at}.kind"),
                format!("{other:?} is not a kind (flag, integer, number, text, choice, color, net_target, button or tree)"),
            )
        }
    };
    if matches!(it.kind.as_str(), "net_target" | "button" | "tree") && api_minor < 1 {
        return fail(
            format!("{at}.kind"),
            format!("{} is API 7.1; write api = \"7.1\"", it.kind),
        );
    }
    for (key, given) in [
        ("min", it.min.is_some()),
        ("max", it.max.is_some()),
        ("step", it.step.is_some()),
        ("secret", it.secret.is_some()),
        ("multiline", it.multiline.is_some()),
        ("choices", it.choices.is_some()),
        ("schemes", it.schemes.is_some()),
        ("ports", it.ports.is_some()),
        ("host", it.host.is_some()),
        ("ip", it.ip.is_some()),
        ("private", it.private.is_some()),
        ("command", it.command.is_some()),
        ("label", it.label.is_some()),
    ] {
        if given && !allowed.contains(&key) {
            return fail(
                format!("{at}.{key}"),
                format!("does not belong to the kind {:?}", it.kind),
            );
        }
    }
    let here = |k: &str| format!("{at}.{k}");
    let (kind, default) = match it.kind.as_str() {
        "flag" => match &it.default {
            Some(toml::Value::Boolean(b)) => (SettingKind::Flag, SettingValue::Flag(*b)),
            _ => return fail(here("default"), "a flag needs default = true or false"),
        },
        "integer" => {
            let (min, max, step) = (
                int(at, &it.min, "min")?.unwrap_or(i64::MIN / 2),
                int(at, &it.max, "max")?.unwrap_or(i64::MAX / 2),
                int(at, &it.step, "step")?.unwrap_or(1),
            );
            if min > max || step < 1 {
                return fail(
                    here("min"),
                    "min must not be above max, and step at least 1",
                );
            }
            match &it.default {
                Some(toml::Value::Integer(n)) if (min..=max).contains(n) => {
                    (SettingKind::Integer { min, max, step }, SettingValue::Integer(*n))
                }
                _ => return fail(here("default"), format!("an integer setting needs a whole number between {min} and {max} as default")),
            }
        }
        "number" => {
            let (min, max, step) = (
                float(at, &it.min, "min")?.unwrap_or(-1e15),
                float(at, &it.max, "max")?.unwrap_or(1e15),
                float(at, &it.step, "step")?.unwrap_or(1.0),
            );
            if min > max || step <= 0.0 {
                return fail(here("min"), "min must not be above max, and step above 0");
            }
            match float(at, &it.default, "default")? {
                Some(n) if (min..=max).contains(&n) => (
                    SettingKind::Number { min, max, step },
                    SettingValue::Number(n),
                ),
                _ => {
                    return fail(
                        here("default"),
                        format!(
                            "a number setting needs a number between {min} and {max} as default"
                        ),
                    )
                }
            }
        }
        "text" => {
            let secret = it.secret.unwrap_or(false);
            match &it.default {
                Some(toml::Value::String(s))
                    if s.len() <= MAX_TEXT_DEFAULT
                        && (!secret || s.is_empty())
                        && !s.chars().any(|c| c.is_control() && c != '\n') =>
                {
                    (
                        SettingKind::Text {
                            secret,
                            multiline: it.multiline.unwrap_or(false),
                        },
                        SettingValue::Text(s.clone()),
                    )
                }
                _ => {
                    return fail(
                        here("default"),
                        "a text setting needs a short text as default (empty for a secret one)",
                    )
                }
            }
        }
        "choice" => {
            let Some(raw) = &it.choices else {
                return fail(
                    here("choices"),
                    "a choice needs choices = [{ value = \"a\", label = \"msg-id\" }, ...]",
                );
            };
            if raw.is_empty() || raw.len() > MAX_CHOICES {
                return fail(here("choices"), format!("needs 1 to {MAX_CHOICES} choices"));
            }
            let mut list: Vec<(String, String, Option<String>)> = Vec::new();
            for (c, ch) in raw.iter().enumerate() {
                let cat = format!("{at}.choices[{c}]");
                if ch.value.is_empty() || ch.value.len() > 64 || ch.value.chars().any(is_hidden) {
                    return fail(format!("{cat}.value"), "must be a short one-line text");
                }
                msg(&format!("{cat}.label"), &ch.label)?;
                if let Some(color) = &ch.color {
                    if api_minor < 1 {
                        return fail(
                            format!("{cat}.color"),
                            "a colour on a choice is API 7.1; write api = \"7.1\"",
                        );
                    }
                    if !CHOICE_COLORS.contains(&color.as_str()) {
                        return fail(
                            format!("{cat}.color"),
                            format!("{color:?} is none of {}", CHOICE_COLORS.join(", ")),
                        );
                    }
                }
                if list.iter().any(|(v, _, _)| *v == ch.value) {
                    return fail(
                        format!("{cat}.value"),
                        format!("{:?} is used twice", ch.value),
                    );
                }
                list.push((ch.value.clone(), ch.label.clone(), ch.color.clone()));
            }
            match &it.default {
                Some(toml::Value::String(s)) if list.iter().any(|(v, _, _)| v == s) => {
                    (SettingKind::Choice(list), SettingValue::Text(s.clone()))
                }
                _ => {
                    return fail(
                        here("default"),
                        "the default must be the value of one of the choices",
                    )
                }
            }
        }
        "net_target" => net_target(at, &it)?,
        "button" => {
            // No value: the default is absent or "".
            if it.default.as_ref().is_some_and(|d| d.as_str() != Some("")) {
                return fail(
                    here("default"),
                    "a button holds no value; leave default out",
                );
            }
            let Some(command) = it.command.clone() else {
                return fail(
                    here("command"),
                    "a button needs command = \"<id of a command in [docks]>\"",
                );
            };
            if command.len() > MAX_DOCK_ID || !patina_ids::valid_id(&command) {
                return fail(
                    here("command"),
                    format!("{command:?} is no valid command id"),
                );
            }
            if let Some(label) = &it.label {
                msg(&here("label"), label)?;
            }
            (
                SettingKind::Button {
                    command,
                    label: it.label.clone(),
                },
                SettingValue::Text(String::new()),
            )
        }
        "tree" => {
            if it.default.as_ref().is_some_and(|d| d.as_str() != Some("")) {
                return fail(
                    here("default"),
                    "rows are written by the plugin; leave default out",
                );
            }
            (SettingKind::Tree, SettingValue::Text(String::new()))
        }
        _ => {
            // color: the name of a design token.
            match &it.default {
                Some(toml::Value::String(s)) if valid_msg_id(s) => {
                    (SettingKind::Color, SettingValue::Text(s.clone()))
                }
                _ => {
                    return fail(
                        here("default"),
                        "a colour setting needs the name of a colour token as default (\"accent\")",
                    )
                }
            }
        }
    };
    Ok(SettingItem {
        key: it.key,
        title: it.title,
        help: it.help,
        kind,
        default,
        applies: it.applies,
        restart: it.restart,
    })
}

#[cfg(test)]
mod tests;
