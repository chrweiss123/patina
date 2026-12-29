// SPDX-License-Identifier: GPL-3.0-or-later
//! `manifest.toml` of a plugin: who made it, what it is called and which rights it asks for.
//!
//! The same TOML subset as Patina's own files (`config::parse_line`), read strictly: an unknown
//! key or table, a duplicate or an invalid value refuses the whole manifest (an author sees the
//! mistake at once, and nothing half-understood is installed). Every text is one line without
//! control, bidi or invisible characters, so a manifest cannot dress itself up in the UI.
//!
//! API 2 adds the servers a plugin may contact (`[network]`, with the right `network`), an API
//! token kept in the system keyring (`[secret]`: which header carries it to which of those
//! servers), a periodic `refresh` call, data channels it publishes for other plugins
//! (`[[channel]]`, with the right `channel.publish`) and the channels of other plugins it reads
//! (`reads`, with the right `channel.read`). An API 1 manifest is read exactly as before and may
//! not use them. Settings fields (`[[setting]]`, see `settings.rs`) are API 2 only as well.
//!
//! API 4 adds what a plugin puts into Patina's own interface (`extend.rs`): context menu
//! entries (`[[menu]]`), cards on host names, badges in pane headers and default shortcuts of
//! its commands (`shortcut`), each with a right of its own. An older manifest does not know
//! these rights and keys, so an API 3 plugin is read exactly as before.

use std::collections::BTreeSet;

use super::extend::{self, MenuDef, On};
use super::net::{self, HostEntry};
use super::settings::{self, ChoiceOption, Kind, Pattern, SettingDef};
use super::{valid_name, Right};
use crate::config::{parse_line, scan_array, Line, Value};
use crate::i18n::{fill, tr, Lang};

/// The newest plugin API this version speaks (1 to 6 are read; API 3 adds the features of
/// Patina 2.0.0, each gated with `api >= 3`, API 4 those of 2.2.0, gated with `api >= 4`, API 5
/// the layout of 2.3.1, gated with `api >= 5`, API 6 the IOC enrichment of 2.6.0 (the right
/// `ioc.enrich`), gated with `api >= 6`, while older plugins run unchanged).
pub const API: u32 = 6;
pub const MAX_TITLE: usize = 60;
pub const MAX_AUTHOR: usize = 80;
pub const MAX_DESCRIPTION: usize = 200;
pub const MAX_VERSION: usize = 20;
pub const MAX_COMMANDS: usize = 16;
/// `status_interval`: 0 (no periodic call) or this range in seconds.
pub const STATUS_INTERVAL: std::ops::RangeInclusive<u32> = 5..=3600;
/// `refresh_interval` (API 2): 0 (no periodic call) or this range in seconds.
pub const REFRESH_INTERVAL: std::ops::RangeInclusive<u32> = 30..=86400;
/// `timer_min_interval` (API 3): the shortest interval of the plugin's timers, in seconds
/// (`timer::SECS`; 1 when the manifest names none).
pub const TIMER_MIN_INTERVAL: std::ops::RangeInclusive<u32> = super::timer::SECS;
pub const MAX_SECRET_LABEL: usize = 40;
pub const MAX_SECRET_PREFIX: usize = 32;
/// `[[channel]]` tables a plugin may publish, and channels of other plugins it may read.
pub const MAX_CHANNELS: usize = 4;
pub const MAX_READS: usize = 4;
pub const MAX_CHANNEL_DESCRIPTION: usize = 120;
/// Headers a token may not go in: they frame the request or carry something else.
const FORBIDDEN_SECRET_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "content-type",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "te",
    "trailer",
    "upgrade",
    "cookie",
    "proxy-authorization",
    "proxy-connection",
    "user-agent",
    "accept",
    "accept-encoding",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub api: u32,
    pub name: String,
    pub version: String,
    pub title: String,
    pub title_de: Option<String>,
    pub author: String,
    pub description: String,
    pub description_de: Option<String>,
    /// In the order of the manifest, without duplicates.
    pub rights: Vec<Right>,
    pub commands: Vec<CommandDef>,
    /// Seconds between two `status` calls; 0 = none.
    pub status_interval: u32,
    /// Seconds between two `refresh` calls; 0 = none (API 2).
    pub refresh_interval: u32,
    /// The servers it may contact, in the order of the manifest (API 2, `[network]`).
    pub network: Vec<HostEntry>,
    /// Its API token (API 2, `[secret]`).
    pub secret: Option<SecretSpec>,
    /// The channels it publishes, in the order of the manifest (API 2, `[[channel]]`).
    pub channels: Vec<ChannelDef>,
    /// The channels of other plugins it reads: `<plugin>.<channel>`, in the order of the
    /// manifest (API 2, `reads`).
    pub reads: Vec<String>,
    /// Its settings fields, in the order of the manifest (API 2, `[[setting]]`).
    pub settings: Vec<SettingDef>,
    /// How its requests are made: `net::Transfer::V2` up to API 2; API 3 with the answer limit
    /// and timeouts of `[network]` (`max_response_mib`, `timeout`, `connect_timeout`).
    pub transfer: net::Transfer,
    /// The shortest interval its timers may have, in seconds (API 3; 1 = the floor).
    pub timer_min_interval: u32,
    /// Its sidebars, in the order of the manifest (API 3, `[[panel]]`, with the right
    /// `panel`): an id and a title each, like a command.
    pub panels: Vec<CommandDef>,
    /// The widths of its sidebars, in the order of `panels` (API 5: `min_width` and
    /// `preferred_width`; the defaults for older plugins). See [`Manifest::panel_width`].
    pub panel_widths: Vec<PanelWidth>,
    /// Its context menu entries, in the order of the manifest (API 4, `[[menu]]`).
    pub menus: Vec<MenuDef>,
}

/// A channel a plugin publishes. Its full name is `<plugin>.<name>`: plugin names have no dots,
/// so no plugin can publish in another one's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelDef {
    pub name: String,
    pub description: String,
    pub description_de: Option<String>,
}

impl ChannelDef {
    pub fn description_in(&self, lang: Lang) -> &str {
        localized(&self.description, self.description_de.as_deref(), lang)
    }
}

/// The token a plugin asks for: what the user is shown, the header Patina puts it in and the
/// servers it goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretSpec {
    pub label: String,
    pub label_de: Option<String>,
    /// The header name as the manifest writes it (compared without case).
    pub header: String,
    /// Put before the token in the header (`Bearer `), visible ASCII and spaces.
    pub prefix: String,
    /// Of the `[network]` servers, the ones the token goes to (all of them unless listed).
    pub hosts: Vec<HostEntry>,
}

impl SecretSpec {
    pub fn label_in(&self, lang: Lang) -> &str {
        localized(&self.label, self.label_de.as_deref(), lang)
    }
}

/// A command for the palette (used with the right `palette`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDef {
    pub id: String,
    pub title: String,
    pub title_de: Option<String>,
    /// Its default shortcut as the config writes it (API 4, with the right `shortcut`; never a
    /// sidebar's). The user can change it in the keyboard settings.
    pub shortcut: Option<String>,
}

/// How wide a sidebar of a plugin may be and starts (API 5, unscaled pixels; the user can
/// drag it wider or narrower between `min` and what the window leaves).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelWidth {
    pub min: u16,
    pub preferred: u16,
}

impl PanelWidth {
    /// The narrowest a plugin may ask for.
    pub const MIN: u16 = 240;
    /// The widest a sidebar gets.
    pub const MAX: u16 = 1600;
}

impl Default for PanelWidth {
    /// Older plugins and sidebars without the keys: 340 wide (the width of every sidebar
    /// before API 5), at least 280.
    fn default() -> Self {
        PanelWidth {
            min: 280,
            preferred: 340,
        }
    }
}

impl CommandDef {
    pub fn title_in(&self, lang: Lang) -> &str {
        localized(&self.title, self.title_de.as_deref(), lang)
    }
}

impl Manifest {
    pub fn title_in(&self, lang: Lang) -> &str {
        localized(&self.title, self.title_de.as_deref(), lang)
    }

    pub fn description_in(&self, lang: Lang) -> &str {
        localized(&self.description, self.description_de.as_deref(), lang)
    }

    /// The widths of sidebar `id` (the defaults for an unknown one).
    pub fn panel_width(&self, id: &str) -> PanelWidth {
        self.panels
            .iter()
            .position(|def| def.id == id)
            .and_then(|at| self.panel_widths.get(at).copied())
            .unwrap_or_default()
    }

    pub fn requests(&self, right: Right) -> bool {
        self.rights.contains(&right)
    }

    /// Whether the user can grant `right`: the manifest asks for it, this version can grant it,
    /// and what it needs is there (the network right: servers in `[network]`; the channel
    /// rights: channels to publish or to read).
    pub fn grantable(&self, right: Right) -> bool {
        right.available()
            && self.requests(right)
            && match right {
                Right::Network => !self.network.is_empty(),
                Right::ChannelPublish => !self.channels.is_empty(),
                Right::ChannelRead => !self.reads.is_empty(),
                _ => true,
            }
    }

    /// The full name of one of its channels: `<plugin>.<channel>`.
    pub fn channel_id(&self, def: &ChannelDef) -> String {
        format!("{}.{}", self.name, def.name)
    }

    /// The full names of the channels it publishes.
    pub fn published(&self) -> Vec<String> {
        self.channels
            .iter()
            .map(|def| self.channel_id(def))
            .collect()
    }

    /// Its secret settings fields: key and where the token goes.
    pub fn secret_settings(&self) -> impl Iterator<Item = (&str, &SecretSpec)> {
        self.settings.iter().filter_map(|def| match &def.kind {
            Kind::Secret(spec) => Some((def.key.as_str(), spec)),
            _ => None,
        })
    }

    /// Whether it has settings fields that are not secrets (its requests carry their values).
    pub fn has_plain_settings(&self) -> bool {
        self.settings.iter().any(|def| !def.is_secret())
    }

    /// Every token it keeps: the `[secret]` one first, then those of its secret fields.
    pub fn tokens(&self) -> Vec<(net::SecretRef, &SecretSpec)> {
        let main = self
            .secret
            .as_ref()
            .map(|spec| (net::SecretRef::Main, spec));
        main.into_iter()
            .chain(
                self.secret_settings()
                    .map(|(key, spec)| (net::SecretRef::Setting(key.to_owned()), spec)),
            )
            .collect()
    }

    /// The keyring slots of every token it keeps (`secret::slot`).
    pub fn token_slots(&self) -> Vec<String> {
        self.tokens()
            .iter()
            .map(|(which, _)| super::secret::slot(&self.name, which.setting()))
            .collect()
    }
}

/// The German text when the language is German and there is one, else the English text.
pub(super) fn localized<'a>(en: &'a str, de: Option<&'a str>, lang: Lang) -> &'a str {
    match (lang, de) {
        (Lang::De, Some(de)) => de,
        _ => en,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    /// A line (1-based) that is not valid TOML of the subset.
    Syntax(usize),
    /// A key or table this version does not know.
    Unknown(usize, String),
    Duplicate(usize, String),
    Missing(&'static str),
    /// A key with a value of the wrong type or out of its limits.
    Invalid(&'static str),
    /// The manifest is for a newer plugin API.
    NewerApi(i64),
    /// A right this version does not know (the plugin needs a newer Patina).
    UnknownRight(String),
}

impl ManifestError {
    pub fn message(&self) -> String {
        match self {
            ManifestError::Syntax(line) => fill(
                tr("manifest.toml, line {line}: not understood"),
                &[("line", &line.to_string())],
            ),
            ManifestError::Unknown(line, key) => fill(
                tr("manifest.toml, line {line}: unknown entry “{key}”"),
                &[("line", &line.to_string()), ("key", &super::shown(key, 40))],
            ),
            ManifestError::Duplicate(line, key) => fill(
                tr("manifest.toml, line {line}: “{key}” appears twice"),
                &[("line", &line.to_string()), ("key", &super::shown(key, 40))],
            ),
            ManifestError::Missing(key) => {
                fill(tr("manifest.toml: “{key}” is missing"), &[("key", key)])
            }
            ManifestError::Invalid(key) => {
                fill(tr("manifest.toml: “{key}” is not valid"), &[("key", key)])
            }
            ManifestError::NewerApi(_) | ManifestError::UnknownRight(_) => {
                tr("This plugin needs a newer version of Patina.").to_owned()
            }
        }
    }
}

/// The keys of a `[[command]]` while it is read.
#[derive(Default)]
struct CommandDraft {
    id: Option<String>,
    title: Option<String>,
    title_de: Option<String>,
    shortcut: Option<String>,
    /// `[[panel]]` (API 5): the width keys (an older manifest does not know them, as before).
    min_width: Option<Value>,
    preferred_width: Option<Value>,
    seen: BTreeSet<String>,
}

/// The keys of a table such as `[network]` while it is read.
#[derive(Default)]
struct TableDraft {
    values: Vec<(String, Value)>,
}

/// The keys of a `[[setting]]` while it is read, with their line numbers.
#[derive(Default)]
struct SettingDraft {
    values: Vec<(String, Value, usize)>,
}

/// Where the keys being read belong.
enum Section {
    Top,
    Command,
    Network,
    Secret,
    Channel,
    Setting,
    Panel,
    Menu,
}

/// The keys of the top level.
const TOP_KEYS: &[&str] = &[
    "api",
    "name",
    "version",
    "title",
    "title_de",
    "author",
    "description",
    "description_de",
    "rights",
    "status_interval",
    "refresh_interval",
    "reads",
    "timer_min_interval",
];
/// The keys of `[network]`.
const NETWORK_KEYS: &[&str] = &["hosts", "max_response_mib", "timeout", "connect_timeout"];
/// The keys of `[secret]`.
const SECRET_KEYS: &[&str] = &["label", "label_de", "header", "prefix", "hosts"];
/// The keys of a `[[menu]]`.
const MENU_KEYS: &[&str] = &["id", "title", "title_de", "on"];
/// The keys of a `[[channel]]`.
const CHANNEL_KEYS: &[&str] = &["name", "description", "description_de"];
/// The keys every `[[setting]]` may have.
const SETTING_COMMON: &[&str] = &[
    "key",
    "type",
    "label",
    "label_de",
    "description",
    "description_de",
    "section",
    "section_de",
];
/// The keys of a `[[setting]]` that API 4 adds.
const SETTING_V4: &[&str] = &["section", "section_de", "unit", "unit_de"];
/// The keys of a `[[setting]]` that API 5 adds.
const SETTING_V5: &[&str] = &["option_colors"];
/// Every other key a `[[setting]]` may have (which of them its type allows: `setting_keys`).
const SETTING_KEYS: &[&str] = &[
    "default",
    "required",
    "max_length",
    "pattern",
    "min",
    "max",
    "options",
    "option_labels",
    "option_labels_de",
    "option_colors",
    "max_items",
    "header",
    "prefix",
    "hosts",
    "unit",
    "unit_de",
];

/// The keys a `[[setting]]` of type `kind` may have besides [`SETTING_COMMON`] (`None`: an
/// unknown type).
fn setting_keys(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "text" => &["default", "required", "max_length", "pattern"],
        "number" => &["default", "min", "max", "unit", "unit_de"],
        "switch" => &["default"],
        "choice" => &[
            "options",
            "option_labels",
            "option_labels_de",
            "option_colors",
            "default",
        ],
        "multi" => &[
            "options",
            "option_labels",
            "option_labels_de",
            "option_colors",
            "default",
        ],
        "list" => &["default", "required", "max_items", "max_length", "pattern"],
        "secret" => &["header", "prefix", "hosts"],
        _ => return None,
    })
}

/// Adds `key` to a table that knows `allowed`.
fn table_key(
    values: &mut Vec<(String, Value)>,
    allowed: &[&str],
    number: usize,
    key: String,
    value: Value,
) -> Result<(), ManifestError> {
    if values.iter().any(|(known, _)| *known == key) {
        return Err(ManifestError::Duplicate(number, key));
    }
    if !allowed.contains(&key.as_str()) {
        return Err(ManifestError::Unknown(number, key));
    }
    values.push((key, value));
    Ok(())
}

/// Parses a manifest; any problem refuses it.
pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut top: Vec<(String, Value)> = Vec::new();
    let mut commands: Vec<CommandDraft> = Vec::new();
    let mut panels: Vec<CommandDraft> = Vec::new();
    let mut network: Option<TableDraft> = None;
    let mut secret: Option<TableDraft> = None;
    let mut channels: Vec<TableDraft> = Vec::new();
    let mut menus: Vec<TableDraft> = Vec::new();
    let mut setting_drafts: Vec<SettingDraft> = Vec::new();
    let mut section = Section::Top;
    let mut index = 0;
    while index < lines.len() {
        let number = index + 1;
        let line = parse_line(lines[index]).ok_or(ManifestError::Syntax(number))?;
        index += 1;
        let (key, value) = match line {
            Line::Blank => continue,
            Line::TableArray(name) if name == "command" => {
                if commands.len() == MAX_COMMANDS {
                    return Err(ManifestError::Invalid("command"));
                }
                commands.push(CommandDraft::default());
                section = Section::Command;
                continue;
            }
            Line::TableArray(name) if name == "panel" => {
                if panels.len() == super::ui::MAX_PANELS {
                    return Err(ManifestError::Invalid("panel"));
                }
                panels.push(CommandDraft::default());
                section = Section::Panel;
                continue;
            }
            Line::TableArray(name) if name == "menu" => {
                if menus.len() == extend::MAX_MENUS {
                    return Err(ManifestError::Invalid("menu"));
                }
                menus.push(TableDraft::default());
                section = Section::Menu;
                continue;
            }
            Line::TableArray(name) if name == "channel" => {
                if channels.len() == MAX_CHANNELS {
                    return Err(ManifestError::Invalid("channel"));
                }
                channels.push(TableDraft::default());
                section = Section::Channel;
                continue;
            }
            Line::TableArray(name) if name == "setting" => {
                // The limit of the manifest's API is checked once the API is known.
                if setting_drafts.len() == settings::MAX_SETTINGS_V4 {
                    return Err(ManifestError::Invalid("setting"));
                }
                setting_drafts.push(SettingDraft::default());
                section = Section::Setting;
                continue;
            }
            Line::Table(name) if name == "network" => {
                if network.is_some() {
                    return Err(ManifestError::Duplicate(number, name));
                }
                network = Some(TableDraft::default());
                section = Section::Network;
                continue;
            }
            Line::Table(name) if name == "secret" => {
                if secret.is_some() {
                    return Err(ManifestError::Duplicate(number, name));
                }
                secret = Some(TableDraft::default());
                section = Section::Secret;
                continue;
            }
            Line::Table(name) | Line::TableArray(name) => {
                return Err(ManifestError::Unknown(number, name));
            }
            Line::Pair(key, value) => (key, value),
            Line::ArrayStart(key, first) => {
                let (items, used) = scan_array(first, &lines[index..])
                    .map_err(|_| ManifestError::Syntax(number))?;
                index += used;
                (key, Value::Array(items))
            }
        };
        match section {
            Section::Command | Section::Panel => {
                let list = if matches!(section, Section::Panel) {
                    &mut panels
                } else {
                    &mut commands
                };
                let Some(command) = list.last_mut() else {
                    return Err(ManifestError::Syntax(number));
                };
                if !command.seen.insert(key.clone()) {
                    return Err(ManifestError::Duplicate(number, key));
                }
                // API 5 (the top level is read by now): before, the keys are unknown.
                let api5 = top.iter().any(|(name, value)| {
                    name == "api" && matches!(value, Value::Int(n) if *n >= 5)
                });
                if matches!(section, Section::Panel) && api5 {
                    match key.as_str() {
                        "min_width" => {
                            command.min_width = Some(value);
                            continue;
                        }
                        "preferred_width" => {
                            command.preferred_width = Some(value);
                            continue;
                        }
                        _ => {}
                    }
                }
                let slot = match key.as_str() {
                    "id" => &mut command.id,
                    "title" => &mut command.title,
                    "title_de" => &mut command.title_de,
                    "shortcut" if matches!(section, Section::Command) => &mut command.shortcut,
                    _ => return Err(ManifestError::Unknown(number, key)),
                };
                let Value::Str(text) = value else {
                    return Err(ManifestError::Invalid(
                        if matches!(section, Section::Panel) {
                            "panel"
                        } else {
                            "command"
                        },
                    ));
                };
                *slot = Some(text);
            }
            Section::Network => {
                let Some(table) = network.as_mut() else {
                    return Err(ManifestError::Syntax(number));
                };
                table_key(&mut table.values, NETWORK_KEYS, number, key, value)?;
            }
            Section::Secret => {
                let Some(table) = secret.as_mut() else {
                    return Err(ManifestError::Syntax(number));
                };
                table_key(&mut table.values, SECRET_KEYS, number, key, value)?;
            }
            Section::Menu => {
                let Some(table) = menus.last_mut() else {
                    return Err(ManifestError::Syntax(number));
                };
                table_key(&mut table.values, MENU_KEYS, number, key, value)?;
            }
            Section::Channel => {
                let Some(table) = channels.last_mut() else {
                    return Err(ManifestError::Syntax(number));
                };
                table_key(&mut table.values, CHANNEL_KEYS, number, key, value)?;
            }
            Section::Setting => {
                let Some(draft) = setting_drafts.last_mut() else {
                    return Err(ManifestError::Syntax(number));
                };
                if draft.values.iter().any(|(known, ..)| *known == key) {
                    return Err(ManifestError::Duplicate(number, key));
                }
                if !SETTING_COMMON.contains(&key.as_str()) && !SETTING_KEYS.contains(&key.as_str())
                {
                    return Err(ManifestError::Unknown(number, key));
                }
                draft.values.push((key, value, number));
            }
            Section::Top => table_key(&mut top, TOP_KEYS, number, key, value)?,
        }
    }
    let mut manifest = build(top, commands, network, secret, channels, setting_drafts)?;
    (manifest.panels, manifest.panel_widths) = panel_defs(&manifest, panels)?;
    manifest.menus = menu_defs(&manifest, menus)?;
    Ok(manifest)
}

/// The rights of API 4: an older manifest does not know them (as before).
const API4_RIGHTS: [Right; 8] = [
    Right::MenuPane,
    Right::MenuSelection,
    Right::MenuHost,
    Right::HoverHost,
    Right::PaneBadge,
    Right::Shortcut,
    Right::Clipboard,
    Right::StatusBar,
];

/// The `[[menu]]` tables (API 4): an id (a command name's rules, each once), a title and what
/// the entry is for. Each kind comes with its right, and a right with entries of its kind.
fn menu_defs(manifest: &Manifest, drafts: Vec<TableDraft>) -> Result<Vec<MenuDef>, ManifestError> {
    if manifest.api < 4 && !drafts.is_empty() {
        return Err(ManifestError::Invalid("api"));
    }
    let mut menus: Vec<MenuDef> = Vec::with_capacity(drafts.len());
    for mut draft in drafts {
        let id = match take(&mut draft.values, "id") {
            None => return Err(ManifestError::Missing("menu.id")),
            Some(Value::Str(id))
                if valid_name(&id) && !menus.iter().any(|known| known.id == id) =>
            {
                id
            }
            Some(_) => return Err(ManifestError::Invalid("menu.id")),
        };
        let title = required_line(take(&mut draft.values, "title"), "menu.title", MAX_TITLE)?;
        let title_de = one_line_text(
            take(&mut draft.values, "title_de"),
            "menu.title_de",
            MAX_TITLE,
        )?;
        let on = match take(&mut draft.values, "on") {
            None => return Err(ManifestError::Missing("menu.on")),
            Some(Value::Str(on)) => On::from_id(&on).ok_or(ManifestError::Invalid("menu.on"))?,
            Some(_) => return Err(ManifestError::Invalid("menu.on")),
        };
        menus.push(MenuDef {
            id,
            title,
            title_de,
            on,
        });
    }
    for on in On::ALL {
        if manifest.api >= 4
            && manifest.rights.contains(&on.right()) != menus.iter().any(|menu| menu.on == on)
        {
            return Err(ManifestError::Invalid("menu"));
        }
    }
    Ok(menus)
}

/// The `[[panel]]` tables: API 3 only, and they come with the right `panel`. API 5: their
/// widths.
fn panel_defs(
    manifest: &Manifest,
    drafts: Vec<CommandDraft>,
) -> Result<(Vec<CommandDef>, Vec<PanelWidth>), ManifestError> {
    let asks = manifest.rights.contains(&Right::Panel);
    if manifest.api < 3 && (asks || !drafts.is_empty()) {
        return Err(ManifestError::Invalid("api"));
    }
    if manifest.api >= 3 && asks == drafts.is_empty() {
        return Err(ManifestError::Invalid("panel"));
    }
    let mut panels: Vec<CommandDef> = Vec::with_capacity(drafts.len());
    let mut widths: Vec<PanelWidth> = Vec::with_capacity(drafts.len());
    for draft in drafts {
        widths.push(panel_width(draft.min_width, draft.preferred_width)?);
        let id = draft.id.ok_or(ManifestError::Missing("panel.id"))?;
        if !valid_name(&id) || panels.iter().any(|known| known.id == id) {
            return Err(ManifestError::Invalid("panel.id"));
        }
        let title = required_line(draft.title.map(Value::Str), "panel.title", MAX_TITLE)?;
        let title_de = one_line_text(draft.title_de.map(Value::Str), "panel.title_de", MAX_TITLE)?;
        panels.push(CommandDef {
            id,
            title,
            title_de,
            shortcut: None,
        });
    }
    Ok((panels, widths))
}

/// The widths of a `[[panel]]` (API 5, read only then): `min_width` 240-1600 (280 without
/// it), `preferred_width` from `min_width` to 1600 (340 without it, but at least `min_width`).
fn panel_width(min: Option<Value>, preferred: Option<Value>) -> Result<PanelWidth, ManifestError> {
    let range = i64::from(PanelWidth::MIN)..=i64::from(PanelWidth::MAX);
    let min =
        int_in(min, "panel.min_width", range)?.map_or(PanelWidth::default().min, |n| n as u16);
    let range = i64::from(min)..=i64::from(PanelWidth::MAX);
    let preferred = int_in(preferred, "panel.preferred_width", range)?
        .map_or(PanelWidth::default().preferred.max(min), |n| n as u16);
    Ok(PanelWidth { min, preferred })
}

fn take(top: &mut Vec<(String, Value)>, key: &str) -> Option<Value> {
    let at = top.iter().position(|(name, _)| name == key)?;
    Some(top.remove(at).1)
}

/// A one-line text of at most `max` characters, nothing hidden, no white space at either end.
fn one_line_text(
    value: Option<Value>,
    key: &'static str,
    max: usize,
) -> Result<Option<String>, ManifestError> {
    match value {
        None => Ok(None),
        Some(Value::Str(text)) if super::repo::one_line(&text, max) => Ok(Some(text)),
        Some(_) => Err(ManifestError::Invalid(key)),
    }
}

/// [`one_line_text`] that must be there.
fn required_line(
    value: Option<Value>,
    key: &'static str,
    max: usize,
) -> Result<String, ManifestError> {
    one_line_text(value, key, max)?.ok_or(ManifestError::Missing(key))
}

/// The servers of `[network]`: 1 to `net::MAX_HOSTS` DNS names (with a port other than 443 if
/// needed), each once (`x` and `x:443` are the same).
fn network_hosts(mut table: TableDraft) -> Result<Vec<HostEntry>, ManifestError> {
    let Some(Value::Array(ids)) = take(&mut table.values, "hosts") else {
        return Err(ManifestError::Invalid("network.hosts"));
    };
    host_list(ids, "network.hosts", None)
}

/// `[network]`: its servers, and from API 3 on the answer limit in MiB (`max_response_mib`,
/// `net::RESPONSE_MIB`) and the default timeouts in seconds (`timeout`, `connect_timeout`,
/// `net::TIMEOUT_SECS`). Before API 3 these keys refuse the manifest.
fn network_section(
    mut table: TableDraft,
    api: u32,
) -> Result<(Vec<HostEntry>, net::Transfer), ManifestError> {
    let mut number =
        |key: &str, shown: &'static str, range: std::ops::RangeInclusive<u64>| match take(
            &mut table.values,
            key,
        ) {
            None => Ok(None),
            Some(Value::Int(n))
                if api >= 3 && u64::try_from(n).is_ok_and(|n| range.contains(&n)) =>
            {
                Ok(Some(n as u64))
            }
            Some(_) => Err(ManifestError::Invalid(shown)),
        };
    let mib_range = u64::from(*net::RESPONSE_MIB.start())..=u64::from(*net::RESPONSE_MIB.end());
    let mib = number("max_response_mib", "network.max_response_mib", mib_range)?;
    let total = number("timeout", "network.timeout", net::TIMEOUT_SECS)?;
    let connect = number(
        "connect_timeout",
        "network.connect_timeout",
        net::TIMEOUT_SECS,
    )?;
    let transfer = if api >= 3 {
        let mib = mib.map_or(net::DEFAULT_RESPONSE_MIB, |mib| mib as u32);
        net::Transfer::v3(mib, connect, total)
    } else {
        net::Transfer::V2
    };
    Ok((network_hosts(table)?, transfer))
}

/// A list of 1 to `net::MAX_HOSTS` servers, each once, all of them `within` these if given (or
/// `ManifestError::Invalid(key)`).
fn host_list(
    ids: Vec<String>,
    key: &'static str,
    within: Option<&[HostEntry]>,
) -> Result<Vec<HostEntry>, ManifestError> {
    if ids.is_empty() || ids.len() > net::MAX_HOSTS {
        return Err(ManifestError::Invalid(key));
    }
    let mut hosts: Vec<HostEntry> = Vec::with_capacity(ids.len());
    for id in ids {
        match net::parse_host_entry(&id) {
            Some(host)
                if within.is_none_or(|within| within.contains(&host)) && !hosts.contains(&host) =>
            {
                hosts.push(host);
            }
            _ => return Err(ManifestError::Invalid(key)),
        }
    }
    Ok(hosts)
}

/// A header name a token may go in: letters, digits and `-`, not one of the headers that frame
/// the request.
fn secret_header_ok(name: &str) -> bool {
    net::header_name_ok(name)
        && !FORBIDDEN_SECRET_HEADERS.contains(&name.to_ascii_lowercase().as_str())
}

/// `[secret]`, checked against the servers of `[network]`.
fn secret_spec(mut table: TableDraft, network: &[HostEntry]) -> Result<SecretSpec, ManifestError> {
    let label = required_line(
        take(&mut table.values, "label"),
        "secret.label",
        MAX_SECRET_LABEL,
    )?;
    let label_de = one_line_text(
        take(&mut table.values, "label_de"),
        "secret.label_de",
        MAX_SECRET_LABEL,
    )?;
    let (header, prefix, hosts) = token_route(
        &mut table.values,
        network,
        ["secret.header", "secret.prefix", "secret.hosts"],
    )?;
    Ok(SecretSpec {
        label,
        label_de,
        header,
        prefix,
        hosts,
    })
}

/// The header, prefix and servers of a token (`[secret]` or a secret field), checked against
/// the servers of `[network]`; `keys` name them in errors.
fn token_route(
    values: &mut Vec<(String, Value)>,
    network: &[HostEntry],
    keys: [&'static str; 3],
) -> Result<(String, String, Vec<HostEntry>), ManifestError> {
    let [header_key, prefix_key, hosts_key] = keys;
    let header = match take(values, "header") {
        None => return Err(ManifestError::Missing(header_key)),
        Some(Value::Str(name)) if secret_header_ok(&name) => name,
        Some(_) => return Err(ManifestError::Invalid(header_key)),
    };
    // Not `one_line_text`: a prefix such as "Bearer " ends with a space.
    let prefix = match take(values, "prefix") {
        None => String::new(),
        Some(Value::Str(prefix))
            if prefix.len() <= MAX_SECRET_PREFIX && net::header_text_ok(&prefix) =>
        {
            prefix
        }
        Some(_) => return Err(ManifestError::Invalid(prefix_key)),
    };
    let hosts = match take(values, "hosts") {
        None => network.to_vec(),
        Some(Value::Array(ids)) => host_list(ids, hosts_key, Some(network))?,
        Some(_) => return Err(ManifestError::Invalid(hosts_key)),
    };
    Ok((header, prefix, hosts))
}

/// A whole number in `range` (`None` if missing).
fn int_in(
    value: Option<Value>,
    key: &'static str,
    range: std::ops::RangeInclusive<i64>,
) -> Result<Option<i64>, ManifestError> {
    match value {
        None => Ok(None),
        Some(Value::Int(n)) if range.contains(&n) => Ok(Some(n)),
        Some(_) => Err(ManifestError::Invalid(key)),
    }
}

/// A switch (`None` if missing).
fn flag(value: Option<Value>, key: &'static str) -> Result<Option<bool>, ManifestError> {
    match value {
        None => Ok(None),
        Some(Value::Bool(on)) => Ok(Some(on)),
        Some(_) => Err(ManifestError::Invalid(key)),
    }
}

/// A pattern for texts or list items (`None` if missing).
fn pattern_of(value: Option<Value>) -> Result<Option<Pattern>, ManifestError> {
    match value {
        None => Ok(None),
        Some(Value::Str(source)) => Pattern::new(&source)
            .map(Some)
            .ok_or(ManifestError::Invalid("setting.pattern")),
        Some(_) => Err(ManifestError::Invalid("setting.pattern")),
    }
}

/// Labels of the options of a choice: as many as there are options, each one line of at most
/// `settings::MAX_LABEL` characters (`None` if missing).
fn option_labels(
    value: Option<Value>,
    count: usize,
    key: &'static str,
) -> Result<Option<Vec<String>>, ManifestError> {
    match value {
        None => Ok(None),
        Some(Value::Array(labels)) if labels.len() == count => labels
            .into_iter()
            .map(|label| required_line(Some(Value::Str(label)), key, settings::MAX_LABEL))
            .collect::<Result<Vec<String>, ManifestError>>()
            .map(Some),
        Some(_) => Err(ManifestError::Invalid(key)),
    }
}

/// The options of a choice or multi-select: 2 to `settings::MAX_OPTIONS` values (a plugin
/// name's rules, each once), their labels and (API 5) their colours.
fn choice_options(values: &mut Vec<(String, Value)>) -> Result<Vec<ChoiceOption>, ManifestError> {
    let values_of = match take(values, "options") {
        None => return Err(ManifestError::Missing("setting.options")),
        Some(Value::Array(options)) => options,
        Some(_) => return Err(ManifestError::Invalid("setting.options")),
    };
    let unique: BTreeSet<&String> = values_of.iter().collect();
    if !(2..=settings::MAX_OPTIONS).contains(&values_of.len())
        || unique.len() != values_of.len()
        || !values_of.iter().all(|value| valid_name(value))
    {
        return Err(ManifestError::Invalid("setting.options"));
    }
    let count = values_of.len();
    let labels = option_labels(
        take(values, "option_labels"),
        count,
        "setting.option_labels",
    )?;
    let labels_de = option_labels(
        take(values, "option_labels_de"),
        count,
        "setting.option_labels_de",
    )?;
    // Colour names as everywhere in API 5; `default` for no dot.
    let colors = match take(values, "option_colors") {
        None => None,
        Some(Value::Array(names)) if names.len() == count => Some(
            names
                .iter()
                .map(|name| {
                    super::ui::Color::from_name(name, true)
                        .ok_or(ManifestError::Invalid("setting.option_colors"))
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(_) => return Err(ManifestError::Invalid("setting.option_colors")),
    };
    Ok(values_of
        .into_iter()
        .enumerate()
        .map(|(i, value)| ChoiceOption {
            label: labels
                .as_ref()
                .map_or_else(|| value.clone(), |labels| labels[i].clone()),
            label_de: labels_de.as_ref().map(|labels| labels[i].clone()),
            color: colors
                .as_ref()
                .map(|colors| colors[i])
                .filter(|color| *color != super::ui::Color::Default),
            value,
        })
        .collect())
}

/// The type of a `[[setting]]` with its rules and default.
fn setting_kind(
    kind: &str,
    values: &mut Vec<(String, Value)>,
    network: &[HostEntry],
    label: &str,
    label_de: Option<&str>,
) -> Result<Kind, ManifestError> {
    let default = take(values, "default");
    Ok(match kind {
        "text" => Kind::Text {
            default: match default {
                None => String::new(),
                Some(Value::Str(text)) => text,
                Some(_) => return Err(ManifestError::Invalid("setting.default")),
            },
            required: flag(take(values, "required"), "setting.required")?.unwrap_or(false),
            max_length: int_in(
                take(values, "max_length"),
                "setting.max_length",
                1..=settings::MAX_TEXT as i64,
            )?
            .map_or(settings::DEFAULT_MAX_TEXT, |n| n as usize),
            pattern: pattern_of(take(values, "pattern"))?,
        },
        "number" => {
            let min = int_in(take(values, "min"), "setting.min", i64::MIN..=i64::MAX)?
                .ok_or(ManifestError::Missing("setting.min"))?;
            let max = int_in(take(values, "max"), "setting.max", min..=i64::MAX)?
                .ok_or(ManifestError::Missing("setting.max"))?;
            let default = int_in(default, "setting.default", min..=max)?
                .ok_or(ManifestError::Missing("setting.default"))?;
            Kind::Number { default, min, max }
        }
        "switch" => Kind::Switch {
            default: flag(default, "setting.default")?.unwrap_or(false),
        },
        "choice" => {
            let options = choice_options(values)?;
            let default = match default {
                None => return Err(ManifestError::Missing("setting.default")),
                Some(Value::Str(value)) if options.iter().any(|option| option.value == value) => {
                    value
                }
                Some(_) => return Err(ManifestError::Invalid("setting.default")),
            };
            Kind::Choice { default, options }
        }
        // API 5 (`setting_defs` refuses it for an older manifest).
        "multi" => {
            let options = choice_options(values)?;
            let default = match default {
                None => Vec::new(),
                Some(Value::Array(items)) => items,
                Some(_) => return Err(ManifestError::Invalid("setting.default")),
            };
            // Checked against the options with the rest of the default (`setting_defs`).
            Kind::Multi { default, options }
        }
        "list" => Kind::List {
            default: match default {
                None => Vec::new(),
                Some(Value::Array(items)) => items,
                Some(_) => return Err(ManifestError::Invalid("setting.default")),
            },
            required: flag(take(values, "required"), "setting.required")?.unwrap_or(false),
            max_items: int_in(
                take(values, "max_items"),
                "setting.max_items",
                1..=settings::MAX_ITEMS as i64,
            )?
            .map_or(settings::DEFAULT_MAX_ITEMS, |n| n as usize),
            max_length: int_in(
                take(values, "max_length"),
                "setting.max_length",
                1..=settings::MAX_ITEM as i64,
            )?
            .map_or(settings::DEFAULT_MAX_ITEM, |n| n as usize),
            pattern: pattern_of(take(values, "pattern"))?,
        },
        "secret" => {
            // A token goes only to servers of `[network]`.
            if network.is_empty() {
                return Err(ManifestError::Invalid("setting"));
            }
            let (header, prefix, hosts) = token_route(
                values,
                network,
                ["setting.header", "setting.prefix", "setting.hosts"],
            )?;
            Kind::Secret(SecretSpec {
                label: label.to_owned(),
                label_de: label_de.map(str::to_owned),
                header,
                prefix,
                hosts,
            })
        }
        _ => return Err(ManifestError::Invalid("setting.type")),
    })
}

/// The `[[setting]]` tables: each with a key (a plugin name's rules, each once), a type, a label
/// and the keys of its type; every default must itself be valid.
fn setting_defs(
    drafts: Vec<SettingDraft>,
    network: &[HostEntry],
    api: u32,
) -> Result<Vec<SettingDef>, ManifestError> {
    if drafts.len() > settings::max_settings(api) {
        return Err(ManifestError::Invalid("setting"));
    }
    let mut defs: Vec<SettingDef> = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let kind = match draft.values.iter().find(|(key, ..)| key == "type") {
            None => return Err(ManifestError::Missing("setting.type")),
            Some((_, Value::Str(kind), _)) => kind.clone(),
            Some(_) => return Err(ManifestError::Invalid("setting.type")),
        };
        // A multi-select is a type of API 5 (an older manifest's is unknown, as before).
        let allowed = setting_keys(&kind)
            .filter(|_| api >= 5 || kind != "multi")
            .ok_or(ManifestError::Invalid("setting.type"))?;
        if let Some((key, _, line)) = draft.values.iter().find(|(key, ..)| {
            !SETTING_COMMON.contains(&key.as_str()) && !allowed.contains(&key.as_str())
                || api < 4 && SETTING_V4.contains(&key.as_str())
                || api < 5 && SETTING_V5.contains(&key.as_str())
        }) {
            return Err(ManifestError::Unknown(*line, key.clone()));
        }
        let mut values: Vec<(String, Value)> = draft
            .values
            .into_iter()
            .map(|(key, value, _)| (key, value))
            .collect();
        let key = match take(&mut values, "key") {
            None => return Err(ManifestError::Missing("setting.key")),
            Some(Value::Str(key))
                if valid_name(&key) && !defs.iter().any(|known| known.key == key) =>
            {
                key
            }
            Some(_) => return Err(ManifestError::Invalid("setting.key")),
        };
        let label = required_line(
            take(&mut values, "label"),
            "setting.label",
            settings::MAX_LABEL,
        )?;
        let label_de = one_line_text(
            take(&mut values, "label_de"),
            "setting.label_de",
            settings::MAX_LABEL,
        )?;
        let description = one_line_text(
            take(&mut values, "description"),
            "setting.description",
            settings::MAX_DESCRIPTION,
        )?;
        let description_de = one_line_text(
            take(&mut values, "description_de"),
            "setting.description_de",
            settings::MAX_DESCRIPTION,
        )?;
        let mut text = |key: &str, error: &'static str, max: usize| {
            one_line_text(take(&mut values, key), error, max)
        };
        let section = text("section", "setting.section", settings::MAX_SECTION)?;
        let section_de = text("section_de", "setting.section_de", settings::MAX_SECTION)?;
        let unit = text("unit", "setting.unit", settings::MAX_UNIT)?;
        let unit_de = text("unit_de", "setting.unit_de", settings::MAX_UNIT)?;
        let kind = setting_kind(&kind, &mut values, network, &label, label_de.as_deref())?;
        let def = SettingDef {
            key,
            label,
            label_de,
            description,
            description_de,
            section,
            section_de,
            unit,
            unit_de,
            kind,
        };
        if let Some(default) = def.default_value() {
            if settings::validate(&def, &default).is_err() {
                return Err(ManifestError::Invalid("setting.default"));
            }
        }
        defs.push(def);
    }
    if defs.iter().filter(|def| def.is_secret()).count() > settings::MAX_SECRET_SETTINGS {
        return Err(ManifestError::Invalid("setting"));
    }
    if settings::check_total(&settings::defaults(&defs)).is_err() {
        return Err(ManifestError::Invalid("setting.default"));
    }
    Ok(defs)
}

/// The `[[channel]]` tables: each with a name (a plugin name's rules, each once) and a
/// description.
fn channel_defs(drafts: Vec<TableDraft>) -> Result<Vec<ChannelDef>, ManifestError> {
    let mut channels: Vec<ChannelDef> = Vec::with_capacity(drafts.len());
    for mut draft in drafts {
        let name = match take(&mut draft.values, "name") {
            None => return Err(ManifestError::Missing("channel.name")),
            Some(Value::Str(name))
                if valid_name(&name) && !channels.iter().any(|known| known.name == name) =>
            {
                name
            }
            Some(_) => return Err(ManifestError::Invalid("channel.name")),
        };
        let description = required_line(
            take(&mut draft.values, "description"),
            "channel.description",
            MAX_CHANNEL_DESCRIPTION,
        )?;
        let description_de = one_line_text(
            take(&mut draft.values, "description_de"),
            "channel.description_de",
            MAX_CHANNEL_DESCRIPTION,
        )?;
        channels.push(ChannelDef {
            name,
            description,
            description_de,
        });
    }
    Ok(channels)
}

/// `reads`: 1 to `MAX_READS` channels of other plugins, `<plugin>.<channel>`, each once.
fn channel_reads(ids: Vec<String>, own: &str) -> Result<Vec<String>, ManifestError> {
    if ids.is_empty() || ids.len() > MAX_READS {
        return Err(ManifestError::Invalid("reads"));
    }
    let mut reads: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        let fine = id.split_once('.').is_some_and(|(plugin, channel)| {
            valid_name(plugin) && valid_name(channel) && plugin != own
        });
        if !fine || reads.contains(&id) {
            return Err(ManifestError::Invalid("reads"));
        }
        reads.push(id);
    }
    Ok(reads)
}

fn build(
    mut top: Vec<(String, Value)>,
    drafts: Vec<CommandDraft>,
    network: Option<TableDraft>,
    secret: Option<TableDraft>,
    channel_drafts: Vec<TableDraft>,
    setting_drafts: Vec<SettingDraft>,
) -> Result<Manifest, ManifestError> {
    let api = match take(&mut top, "api") {
        None => return Err(ManifestError::Missing("api")),
        Some(Value::Int(n)) if (1..=i64::from(API)).contains(&n) => n as u32,
        Some(Value::Int(n)) if n > i64::from(API) => return Err(ManifestError::NewerApi(n)),
        Some(_) => return Err(ManifestError::Invalid("api")),
    };
    let name = required_line(take(&mut top, "name"), "name", super::MAX_NAME)?;
    if !valid_name(&name) {
        return Err(ManifestError::Invalid("name"));
    }
    let version = required_line(take(&mut top, "version"), "version", MAX_VERSION)?;
    if !version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
    {
        return Err(ManifestError::Invalid("version"));
    }
    let title =
        one_line_text(take(&mut top, "title"), "title", MAX_TITLE)?.unwrap_or_else(|| name.clone());
    let title_de = one_line_text(take(&mut top, "title_de"), "title_de", MAX_TITLE)?;
    let author = required_line(take(&mut top, "author"), "author", MAX_AUTHOR)?;
    let description = required_line(
        take(&mut top, "description"),
        "description",
        MAX_DESCRIPTION,
    )?;
    let description_de = one_line_text(
        take(&mut top, "description_de"),
        "description_de",
        MAX_DESCRIPTION,
    )?;
    let rights = match take(&mut top, "rights") {
        None => Vec::new(),
        Some(Value::Array(ids)) => {
            if ids.len() > Right::ALL.len() {
                return Err(ManifestError::Invalid("rights"));
            }
            let mut rights = Vec::new();
            for id in ids {
                let right = Right::from_id(&id).ok_or(ManifestError::UnknownRight(id))?;
                if rights.contains(&right) {
                    return Err(ManifestError::Invalid("rights"));
                }
                rights.push(right);
            }
            rights
        }
        Some(_) => return Err(ManifestError::Invalid("rights")),
    };
    let status_interval = match take(&mut top, "status_interval") {
        None | Some(Value::Int(0)) => 0,
        Some(Value::Int(n)) if u32::try_from(n).is_ok_and(|n| STATUS_INTERVAL.contains(&n)) => {
            n as u32
        }
        Some(_) => return Err(ManifestError::Invalid("status_interval")),
    };
    let refresh_interval = match take(&mut top, "refresh_interval") {
        None | Some(Value::Int(0)) => 0,
        Some(Value::Int(n)) if u32::try_from(n).is_ok_and(|n| REFRESH_INTERVAL.contains(&n)) => {
            n as u32
        }
        Some(_) => return Err(ManifestError::Invalid("refresh_interval")),
    };
    let timer_min_interval = match take(&mut top, "timer_min_interval") {
        None => *TIMER_MIN_INTERVAL.start(),
        Some(Value::Int(n))
            if api >= 3 && u32::try_from(n).is_ok_and(|n| TIMER_MIN_INTERVAL.contains(&n)) =>
        {
            n as u32
        }
        Some(_) => return Err(ManifestError::Invalid("timer_min_interval")),
    };
    let reads = match take(&mut top, "reads") {
        None => None,
        Some(Value::Array(ids)) => Some(channel_reads(ids, &name)?),
        Some(_) => return Err(ManifestError::Invalid("reads")),
    };
    let stage_two = network.is_some()
        || secret.is_some()
        || refresh_interval > 0
        || !channel_drafts.is_empty()
        || reads.is_some()
        || !setting_drafts.is_empty()
        || rights.contains(&Right::ChannelPublish)
        || rights.contains(&Right::ChannelRead)
        || rights.contains(&Right::RuleEvents)
        || rights.contains(&Right::RuleSuggest)
        || rights.contains(&Right::PaneGit);
    if api == 1 && stage_two {
        return Err(ManifestError::Invalid("api"));
    }
    // API 3: desktop notifications. An older manifest does not know the right (as before).
    if api < 3 && rights.contains(&Right::Notify) {
        return Err(ManifestError::UnknownRight(Right::Notify.id().to_owned()));
    }
    if let Some(right) = API4_RIGHTS
        .iter()
        .find(|right| api < 4 && rights.contains(right))
    {
        return Err(ManifestError::UnknownRight(right.id().to_owned()));
    }
    // API 6: IOC enrichment. An older manifest does not know the right (as before).
    if api < 6 && rights.contains(&Right::IocEnrich) {
        return Err(ManifestError::UnknownRight(
            Right::IocEnrich.id().to_owned(),
        ));
    }
    let reads = reads.unwrap_or_default();
    let channels = channel_defs(channel_drafts)?;
    // API 2: a right to publish comes with channels, a right to read with channels to read.
    if api >= 2 && rights.contains(&Right::ChannelPublish) == channels.is_empty() {
        return Err(ManifestError::Invalid("channel"));
    }
    if api >= 2 && rights.contains(&Right::ChannelRead) == reads.is_empty() {
        return Err(ManifestError::Invalid("reads"));
    }
    let (network, transfer) = match network {
        Some(table) => network_section(table, api)?,
        None if api >= 3 => (
            Vec::new(),
            net::Transfer::v3(net::DEFAULT_RESPONSE_MIB, None, None),
        ),
        None => (Vec::new(), net::Transfer::V2),
    };
    // API 2: the right and the servers come together. (API 1 may ask for `network`; it is
    // known and never granted there.)
    if api >= 2 && rights.contains(&Right::Network) == network.is_empty() {
        return Err(ManifestError::Invalid("network"));
    }
    // A token goes only to servers of `[network]`.
    let secret = match secret {
        Some(_) if network.is_empty() => return Err(ManifestError::Invalid("secret")),
        Some(table) => Some(secret_spec(table, &network)?),
        None => None,
    };
    let settings = setting_defs(setting_drafts, &network, api)?;
    let mut commands: Vec<CommandDef> = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let id = draft.id.ok_or(ManifestError::Missing("command.id"))?;
        if !valid_name(&id) || commands.iter().any(|known| known.id == id) {
            return Err(ManifestError::Invalid("command.id"));
        }
        let title = required_line(draft.title.map(Value::Str), "command.title", MAX_TITLE)?;
        let title_de = one_line_text(
            draft.title_de.map(Value::Str),
            "command.title_de",
            MAX_TITLE,
        )?;
        let shortcut = match draft.shortcut {
            None => None,
            Some(text) if api >= 4 => Some(shortcut(&text)?),
            Some(_) => return Err(ManifestError::Invalid("api")),
        };
        commands.push(CommandDef {
            id,
            title,
            title_de,
            shortcut,
        });
    }
    // API 4: the right `shortcut` comes with commands that have one.
    if api >= 4
        && rights.contains(&Right::Shortcut) != commands.iter().any(|c| c.shortcut.is_some())
    {
        return Err(ManifestError::Invalid("command.shortcut"));
    }
    Ok(Manifest {
        api,
        name,
        version,
        title,
        title_de,
        author,
        description,
        description_de,
        rights,
        commands,
        status_interval,
        refresh_interval,
        network,
        secret,
        channels,
        reads,
        settings,
        transfer,
        timer_min_interval,
        panels: Vec::new(),
        panel_widths: Vec::new(),
        menus: Vec::new(),
    })
}

/// A command's default shortcut: a chord the user could set (`keymap::Chord`), in the form the
/// config writes it. It needs Ctrl with Shift or Alt: Alt+letter, F-keys and Ctrl+arrows belong
/// to terminal programs, and a plugin may not take them unasked (the user may, in the settings).
fn shortcut(text: &str) -> Result<String, ManifestError> {
    crate::keymap::Chord::parse(text)
        .ok()
        .filter(|chord| chord.ctrl && (chord.shift || chord.alt))
        .filter(|chord| chord.check_assignable().is_ok())
        .map(|chord| chord.to_config_string())
        .ok_or(ManifestError::Invalid("command.shortcut"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"api = 1
name = "send-selection"
version = "0.1.0"
title = "Send selection"
title_de = "Auswahl senden"
author = "Jane Doe"
description = "Sends the selected text to the next pane."
rights = ["palette", "screen.read", "pane.send"]
status_interval = 0

[[command]]
id = "send-selection"
title = "Send selection to the next pane"
title_de = "Auswahl an das nächste Pane senden"
"#;

    #[test]
    fn a_full_manifest_is_read() {
        let manifest = parse(GOOD).unwrap();
        assert_eq!(manifest.name, "send-selection");
        assert_eq!(manifest.version, "0.1.0");
        assert_eq!(
            manifest.rights,
            vec![Right::Palette, Right::ScreenRead, Right::PaneSend]
        );
        assert_eq!(manifest.commands.len(), 1);
        assert_eq!(manifest.title_in(Lang::De), "Auswahl senden");
        assert_eq!(manifest.description_in(Lang::De), manifest.description);
        assert_eq!(
            manifest.commands[0].title_in(Lang::De),
            "Auswahl an das nächste Pane senden"
        );
    }

    #[test]
    fn the_minimum_is_name_version_author_description_and_api() {
        let manifest =
            parse("api = 1\nname = \"x\"\nversion = \"1\"\nauthor = \"a\"\ndescription = \"d\"\n")
                .unwrap();
        assert_eq!(manifest.title, "x", "the title defaults to the name");
        assert!(manifest.rights.is_empty() && manifest.commands.is_empty());
    }

    #[test]
    fn rights_may_span_lines_and_known_but_refused_rights_are_accepted() {
        let text = GOOD.replace(
            r#"rights = ["palette", "screen.read", "pane.send"]"#,
            "rights = [\n  \"network\",\n  \"files\", # later\n  \"programs\",\n]",
        );
        let manifest = parse(&text).unwrap();
        assert_eq!(
            manifest.rights,
            vec![Right::Network, Right::Files, Right::Programs]
        );
    }

    #[test]
    fn anything_wrong_refuses_the_manifest() {
        let cases: &[(&str, &str)] = &[
            ("api = 1", "api = 7"),
            ("api = 1", "api = 0"),
            ("api = 1", "api = \"1\""),
            ("api = 1\n", ""),
            ("name = \"send-selection\"", "name = \"Send\""),
            ("name = \"send-selection\"", "name = \"../x\""),
            ("version = \"0.1.0\"", "version = \"0.1 beta\""),
            ("version = \"0.1.0\"", "version = \"123456789012345678901\""),
            ("author = \"Jane Doe\"", "author = \"Jane\\u202EDoe\""),
            ("author = \"Jane Doe\"", "author = \"Jane\\nDoe\""),
            ("author = \"Jane Doe\"", "author = \" Jane\""),
            ("author = \"Jane Doe\"", "author = \"\""),
            ("author = \"Jane Doe\"\n", ""),
            ("\"palette\", \"screen.read\"", "\"palette\", \"palette\""),
            ("\"palette\", \"screen.read\"", "\"palette\", \"clipboard\""),
            ("status_interval = 0", "status_interval = 4"),
            ("status_interval = 0", "status_interval = 3601"),
            (
                "status_interval = 0",
                "status_interval = 0\nstatus_interval = 0",
            ),
            ("status_interval = 0", "colour = \"red\""),
            ("status_interval = 0", "[extra]"),
            ("status_interval = 0", "rights = [\"palette\""),
            ("id = \"send-selection\"", "id = \"Send\""),
            ("id = \"send-selection\"", "id = \"x\"\nid = \"y\""),
            ("id = \"send-selection\"", "name = \"x\""),
            ("id = \"send-selection\"\n", ""),
            ("title = \"Send selection to the next pane\"\n", ""),
            ("title = \"Send selection\"", "title = 5"),
            ("api = 1", "api = 1 x"),
        ];
        for (from, to) in cases {
            assert!(GOOD.contains(from), "{from}");
            let text = GOOD.replacen(from, to, 1);
            assert!(parse(&text).is_err(), "accepted after {from:?} -> {to:?}");
        }
        // The same command id twice.
        let twice = format!("{GOOD}\n[[command]]\nid = \"send-selection\"\ntitle = \"x\"\n");
        assert!(parse(&twice).is_err());
        // Too many commands.
        let mut many = GOOD.to_owned();
        for i in 0..MAX_COMMANDS {
            many.push_str(&format!("[[command]]\nid = \"c{i}\"\ntitle = \"t\"\n"));
        }
        assert_eq!(parse(&many), Err(ManifestError::Invalid("command")));
        let title = GOOD.replace("Send selection\"", &format!("{}\"", "x".repeat(61)));
        assert!(parse(&title).is_err());
    }

    #[test]
    fn api_five_reads_the_widths_of_sidebars() {
        let sidebars = |api: u32, keys: &str| {
            let head = GOOD
                .replace("api = 1", &format!("api = {api}"))
                .replace("\"pane.send\"]", "\"pane.send\", \"panel\"]");
            format!(
                "{head}\n[[panel]]\nid = \"alarms\"\ntitle = \"Alarms\"\n{keys}\n[[panel]]\nid = \"filters\"\ntitle = \"Filters\"\n"
            )
        };
        let five = parse(&sidebars(5, "min_width = 400\npreferred_width = 560\n")).unwrap();
        assert_eq!(
            five.panel_width("alarms"),
            PanelWidth {
                min: 400,
                preferred: 560
            }
        );
        // Without the keys, and for an id it does not have: the defaults.
        assert_eq!(five.panel_width("filters"), PanelWidth::default());
        assert_eq!(five.panel_width("nothing"), PanelWidth::default());
        assert_eq!(five.panel_widths.len(), five.panels.len());
        // A minimum above 340 alone is also where it starts.
        let only_min = parse(&sidebars(5, "min_width = 500\n")).unwrap();
        assert_eq!(only_min.panel_width("alarms").preferred, 500);
        // Below the default minimum of 280 it needs its own minimum.
        let narrow = parse(&sidebars(5, "min_width = 240\npreferred_width = 260\n")).unwrap();
        assert_eq!(narrow.panel_width("alarms").preferred, 260);
        // The limits: min 240-1600, preferred min-1600, whole numbers.
        for (keys, key) in [
            ("min_width = 239\n", "panel.min_width"),
            ("min_width = 1601\n", "panel.min_width"),
            ("min_width = \"wide\"\n", "panel.min_width"),
            ("preferred_width = 1601\n", "panel.preferred_width"),
            ("preferred_width = 260\n", "panel.preferred_width"),
            (
                "min_width = 600\npreferred_width = 500\n",
                "panel.preferred_width",
            ),
        ] {
            assert_eq!(
                parse(&sidebars(5, keys)),
                Err(ManifestError::Invalid(key)),
                "{keys}"
            );
        }
        assert!(parse(&sidebars(5, "min_width = 240\npreferred_width = 1600\n")).is_ok());
        let twice = sidebars(5, "min_width = 300\nmin_width = 300\n");
        assert!(matches!(parse(&twice), Err(ManifestError::Duplicate(_, _))));
        // API 3 and 4 do not know the keys: an unknown entry, exactly as before.
        for api in [3, 4] {
            let older = sidebars(api, "min_width = 400\n");
            assert_eq!(
                parse(&older),
                Err(ManifestError::Unknown(19, "min_width".to_owned())),
                "api {api}"
            );
            let older = sidebars(api, "preferred_width = 400\n");
            assert!(
                matches!(parse(&older), Err(ManifestError::Unknown(_, key)) if key == "preferred_width")
            );
            let plain = parse(&sidebars(api, "")).unwrap();
            assert_eq!(plain.panel_width("alarms"), PanelWidth::default());
        }
    }

    #[test]
    fn api_three_declares_sidebars_with_the_right_panel() {
        let three = GOOD
            .replace("api = 1", "api = 3")
            .replace("\"pane.send\"]", "\"pane.send\", \"panel\"]");
        let with = format!(
            "{three}\n[[panel]]\nid = \"alarms\"\ntitle = \"Alarms\"\ntitle_de = \"Alarme\"\n\n[[panel]]\nid = \"filters\"\ntitle = \"Filters\"\n"
        );
        let manifest = parse(&with).unwrap();
        assert_eq!(manifest.api, 3);
        assert_eq!(manifest.panels.len(), 2);
        assert_eq!(manifest.panels[0].title_in(Lang::De), "Alarme");
        assert!(manifest.grantable(Right::Panel));
        // The right needs sidebars and sidebars need the right.
        assert_eq!(parse(&three), Err(ManifestError::Invalid("panel")));
        let without_right = with.replace(", \"panel\"]", "]");
        assert_eq!(parse(&without_right), Err(ManifestError::Invalid("panel")));
        // API 1 and 2 know neither.
        for api in ["api = 1", "api = 2"] {
            assert_eq!(
                parse(&with.replace("api = 3", api)),
                Err(ManifestError::Invalid("api"))
            );
        }
        // Ids are names, once each; a title is needed.
        let twice = with.replace("id = \"filters\"", "id = \"alarms\"");
        assert_eq!(parse(&twice), Err(ManifestError::Invalid("panel.id")));
        let untitled = with.replace("title = \"Filters\"\n", "");
        assert_eq!(parse(&untitled), Err(ManifestError::Missing("panel.title")));
        let unknown = with.replace("title = \"Filters\"", "icon = \"x\"");
        assert!(matches!(parse(&unknown), Err(ManifestError::Unknown(_, _))));
        let many: String = (0..=super::super::ui::MAX_PANELS)
            .map(|n| format!("\n[[panel]]\nid = \"p{n}\"\ntitle = \"P\"\n"))
            .collect();
        assert_eq!(
            parse(&format!("{three}{many}")),
            Err(ManifestError::Invalid("panel"))
        );
    }

    /// An API 4 manifest with every extension of the interface.
    const FOUR: &str = r#"api = 4
name = "alarms"
version = "1.0.0"
author = "Example"
description = "Alarms of the monitoring."
rights = ["palette", "menu.pane", "menu.selection", "menu.host", "hover.host", "pane.badge", "shortcut", "status.bar"]

[[command]]
id = "refresh"
title = "Refresh alarms"
shortcut = "Ctrl+Alt+J"

[[command]]
id = "plain"
title = "Without a shortcut"

[[menu]]
id = "pane-alarms"
title = "Alarms of this pane"
title_de = "Alarme dieses Panes"
on = "pane"

[[menu]]
id = "look-up"
title = "Look up the selection"
on = "selection"

[[menu]]
id = "host-alarms"
title = "Alarms of this host"
on = "host"
"#;

    #[test]
    fn api_four_declares_menu_entries_cards_badges_and_shortcuts() {
        let manifest = parse(FOUR).unwrap();
        assert_eq!(manifest.api, 4);
        let ons: Vec<On> = manifest.menus.iter().map(|menu| menu.on).collect();
        assert_eq!(ons, [On::Pane, On::Selection, On::Host]);
        assert_eq!(manifest.menus[0].title_in(Lang::De), "Alarme dieses Panes");
        assert_eq!(
            manifest.commands[0].shortcut.as_deref(),
            Some("ctrl+alt+j"),
            "kept the way the config writes it"
        );
        assert_eq!(manifest.commands[1].shortcut, None);
        // The clipboard is not asked for here (its test is in `plugin_panel_app`).
        for right in API4_RIGHTS
            .into_iter()
            .filter(|right| *right != Right::Clipboard)
        {
            assert!(manifest.grantable(right), "{right:?}");
        }
        assert!(Right::MenuSelection.sensitive() && Right::HoverHost.sensitive());
        assert!(!Right::MenuPane.sensitive() && !Right::PaneBadge.sensitive());
        // Each menu right comes with entries of its kind, and entries with their right.
        let no_host_right = FOUR.replace(", \"menu.host\"", "");
        assert_eq!(parse(&no_host_right), Err(ManifestError::Invalid("menu")));
        let host_entry_gone = FOUR.replace("on = \"host\"", "on = \"pane\"");
        assert_eq!(parse(&host_entry_gone), Err(ManifestError::Invalid("menu")));
        // The same for shortcuts.
        let no_shortcut_right = FOUR.replace(", \"shortcut\"", "");
        assert_eq!(
            parse(&no_shortcut_right),
            Err(ManifestError::Invalid("command.shortcut"))
        );
        // Strict: unknown kinds, keys, reserved chords, ids twice, too many entries.
        for (broken, error) in [
            (
                FOUR.replace("on = \"selection\"", "on = \"tab\""),
                ManifestError::Invalid("menu.on"),
            ),
            (
                FOUR.replace("\"Ctrl+Alt+J\"", "\"ctrl+c\""),
                ManifestError::Invalid("command.shortcut"),
            ),
            (
                FOUR.replace("\"Ctrl+Alt+J\"", "\"j\""),
                ManifestError::Invalid("command.shortcut"),
            ),
            // Keys terminal programs use: a default needs Ctrl with Shift or Alt.
            (
                FOUR.replace("\"Ctrl+Alt+J\"", "\"alt+b\""),
                ManifestError::Invalid("command.shortcut"),
            ),
            (
                FOUR.replace("\"Ctrl+Alt+J\"", "\"f5\""),
                ManifestError::Invalid("command.shortcut"),
            ),
            (
                FOUR.replace("\"Ctrl+Alt+J\"", "\"shift+f5\""),
                ManifestError::Invalid("command.shortcut"),
            ),
            (
                FOUR.replace("\"Ctrl+Alt+J\"", "\"ctrl+left\""),
                ManifestError::Invalid("command.shortcut"),
            ),
            (
                FOUR.replace("id = \"look-up\"", "id = \"pane-alarms\""),
                ManifestError::Invalid("menu.id"),
            ),
            (
                FOUR.replace("title = \"Look up the selection\"\n", ""),
                ManifestError::Missing("menu.title"),
            ),
            (
                FOUR.replace("title = \"Alarms of this host\"", "title = \"a\u{202e}b\""),
                ManifestError::Invalid("menu.title"),
            ),
        ] {
            assert_eq!(parse(&broken), Err(error), "{broken}");
        }
        let shifted = FOUR.replace("\"Ctrl+Alt+J\"", "\"ctrl+shift+f5\"");
        assert_eq!(
            parse(&shifted).unwrap().commands[0].shortcut.as_deref(),
            Some("ctrl+shift+f5")
        );
        let unknown = FOUR.replace("on = \"pane\"", "on = \"pane\"\nicon = \"x\"");
        assert!(matches!(parse(&unknown), Err(ManifestError::Unknown(_, _))));
        let many: String = (0..extend::MAX_MENUS)
            .map(|n| format!("\n[[menu]]\nid = \"m{n}\"\ntitle = \"M\"\non = \"pane\"\n"))
            .collect();
        assert_eq!(
            parse(&format!("{FOUR}{many}")),
            Err(ManifestError::Invalid("menu"))
        );
        // A sidebar has no shortcut of its own.
        let panel = FOUR.replace("\"shortcut\"]", "\"shortcut\", \"panel\"]")
            + "\n[[panel]]\nid = \"p\"\ntitle = \"P\"\nshortcut = \"ctrl+alt+k\"\n";
        assert!(matches!(parse(&panel), Err(ManifestError::Unknown(_, _))));
    }

    /// Mandatory: an API 3 manifest is read exactly as before, and the keys and rights of API 4
    /// are unknown to it.
    #[test]
    fn api_three_manifests_run_unchanged_and_know_nothing_of_api_four() {
        let three = r#"api = 3
name = "alarms"
version = "1.0.0"
author = "Example"
description = "Alarms of the monitoring."
rights = ["palette", "status", "panel", "notify"]

[[command]]
id = "refresh"
title = "Refresh alarms"

[[panel]]
id = "alarms"
title = "Alarms"
"#;
        let manifest = parse(three).unwrap();
        assert_eq!(manifest.api, 3);
        assert_eq!(
            manifest.rights,
            [Right::Palette, Right::Status, Right::Panel, Right::Notify]
        );
        assert!(manifest.menus.is_empty());
        assert_eq!(manifest.commands[0].shortcut, None);
        for right in API4_RIGHTS {
            let asks = three.replace("\"notify\"]", &format!("\"notify\", \"{}\"]", right.id()));
            assert_eq!(
                parse(&asks),
                Err(ManifestError::UnknownRight(right.id().to_owned())),
                "{right:?}"
            );
        }
        let menu = format!("{three}\n[[menu]]\nid = \"m\"\ntitle = \"M\"\non = \"pane\"\n");
        assert_eq!(parse(&menu), Err(ManifestError::Invalid("api")));
        let shortcut = three.replace(
            "title = \"Refresh alarms\"",
            "title = \"Refresh alarms\"\nshortcut = \"ctrl+alt+j\"",
        );
        assert_eq!(parse(&shortcut), Err(ManifestError::Invalid("api")));
        // The same text as API 4 reads the same, plus nothing.
        let four = parse(&three.replace("api = 3", "api = 4")).unwrap();
        assert_eq!(
            Manifest { api: 3, ..four },
            manifest,
            "API 4 changes nothing an API 3 manifest says"
        );
    }

    #[test]
    fn the_ioc_enrich_right_needs_api_six_and_changes_nothing_else() {
        let rights = "rights = [\"palette\", \"screen.read\", \"pane.send\", \"ioc.enrich\"]";
        let with = GOOD.replace(
            r#"rights = ["palette", "screen.read", "pane.send"]"#,
            rights,
        );
        let six = parse(&with.replace("api = 1", "api = 6")).unwrap();
        assert_eq!(six.api, 6);
        assert!(six.requests(Right::IocEnrich));
        for older in 1..6 {
            assert_eq!(
                parse(&with.replace("api = 1", &format!("api = {older}"))),
                Err(ManifestError::UnknownRight("ioc.enrich".into())),
                "api {older}"
            );
        }
        // An API 5 manifest reads the same as before; as API 6 it reads the same too.
        let five = parse(&GOOD.replace("api = 1", "api = 5")).unwrap();
        let five_as_six = parse(&GOOD.replace("api = 1", "api = 6")).unwrap();
        assert_eq!(
            Manifest {
                api: 5,
                ..five_as_six
            },
            five
        );
        assert!(!five.requests(Right::IocEnrich));
    }

    #[test]
    fn a_newer_api_or_right_says_so() {
        let three = parse(&GOOD.replace("api = 1", "api = 3"));
        assert_eq!(
            three.map(|manifest| manifest.api),
            Ok(3),
            "API 3 is this one"
        );
        assert_eq!(
            parse(&GOOD.replace("api = 1", "api = 7")),
            Err(ManifestError::NewerApi(7))
        );
        let err = parse(&GOOD.replace("\"pane.send\"", "\"pane.read\"")).unwrap_err();
        assert_eq!(err, ManifestError::UnknownRight("pane.read".into()));
        assert!(err.message().contains("newer"));
        assert!(ManifestError::Syntax(3).message().contains('3'));
    }

    #[test]
    fn api_three_reads_and_may_name_the_shortest_timer_interval() {
        let three = parse(&GOOD.replace("api = 1", "api = 3")).unwrap();
        assert_eq!((three.api, three.timer_min_interval), (3, 1));
        let five = parse(&GOOD.replace("api = 1", "api = 3\ntimer_min_interval = 5")).unwrap();
        assert_eq!(five.timer_min_interval, 5);
        for bad in ["0", "31536001", "\"5\"", "-1"] {
            let text = GOOD.replace("api = 1", &format!("api = 3\ntimer_min_interval = {bad}"));
            assert_eq!(
                parse(&text),
                Err(ManifestError::Invalid("timer_min_interval")),
                "{bad}"
            );
        }
        // API 1 and 2 do not know the key.
        for api in ["api = 1", "api = 2"] {
            let text = GOOD.replace("api = 1", &format!("{api}\ntimer_min_interval = 5"));
            assert!(parse(&text).is_err(), "{api}");
        }
    }

    const SOURCE: &str = r#"api = 2
name = "alarm-feed"
version = "0.1.0"
author = "Patina examples"
description = "Fetches the open alarms."
rights = ["network", "status"]
refresh_interval = 60

[network]
hosts = ["alarms.example.com", "x.test:8443"]
"#;

    #[test]
    fn api_two_names_the_servers_it_may_contact() {
        let manifest = parse(SOURCE).unwrap();
        assert_eq!(manifest.api, 2);
        assert_eq!(manifest.refresh_interval, 60);
        let ids: Vec<String> = manifest.network.iter().map(HostEntry::id).collect();
        assert_eq!(ids, ["alarms.example.com", "x.test:8443"]);
        assert!(manifest.grantable(Right::Network));
        assert!(manifest.grantable(Right::Status));
        assert!(!manifest.grantable(Right::Palette), "not asked for");
        // API 2 without anything new is fine; commands may follow the table.
        assert!(parse(&GOOD.replace("api = 1", "api = 2")).is_ok());
        let later = format!(
            "{}\n[[command]]\nid = \"go\"\ntitle = \"Go\"\n",
            SOURCE.replace("[\"network\", \"status\"]", "[\"network\", \"palette\"]")
        );
        assert_eq!(parse(&later).unwrap().commands.len(), 1);
        // API 1 may ask for the right (known, never granted there).
        let old = parse(&GOOD.replace("\"pane.send\"", "\"network\"")).unwrap();
        assert!(old.requests(Right::Network) && !old.grantable(Right::Network));
    }

    #[test]
    fn api_three_may_ask_for_larger_answers_and_its_own_timeouts() {
        let v3 = SOURCE.replace("api = 2", "api = 3");
        assert_eq!(
            parse(&v3).unwrap().transfer,
            net::Transfer::v3(net::DEFAULT_RESPONSE_MIB, None, None)
        );
        assert_eq!(parse(&v3).unwrap().transfer.max_body, 16 << 20);
        assert_eq!(parse(SOURCE).unwrap().transfer, net::Transfer::V2, "API 2");
        assert_eq!(parse(GOOD).unwrap().transfer, net::Transfer::V2, "API 1");
        let with = |keys: &str| parse(&format!("{v3}{keys}\n"));
        let manifest = with("max_response_mib = 64\ntimeout = 300\nconnect_timeout = 1").unwrap();
        assert_eq!(
            manifest.transfer,
            net::Transfer {
                max_body: 64 << 20,
                gzip: true,
                connect: std::time::Duration::from_secs(1),
                total: std::time::Duration::from_secs(300),
            }
        );
        assert_eq!(
            with("max_response_mib = 1").unwrap().transfer.max_body,
            1 << 20
        );
        for (keys, key) in [
            ("max_response_mib = 65", "network.max_response_mib"),
            ("max_response_mib = 0", "network.max_response_mib"),
            ("max_response_mib = \"64\"", "network.max_response_mib"),
            ("timeout = 0", "network.timeout"),
            ("timeout = 301", "network.timeout"),
            ("connect_timeout = -1", "network.connect_timeout"),
        ] {
            assert_eq!(with(keys), Err(ManifestError::Invalid(key)), "{keys}");
        }
        // Before API 3 the keys refuse the manifest.
        for keys in [
            "max_response_mib = 16",
            "timeout = 30",
            "connect_timeout = 5",
        ] {
            assert!(parse(&format!("{SOURCE}{keys}\n")).is_err(), "{keys}");
        }
    }

    #[test]
    fn anything_wrong_in_the_network_parts_refuses_the_manifest() {
        let hosts = "hosts = [\"alarms.example.com\", \"x.test:8443\"]";
        let nine: Vec<String> = (0..9).map(|i| format!("\"h{i}.example\"")).collect();
        let nine = format!("hosts = [{}]", nine.join(", "));
        let cases: Vec<(&str, String)> = vec![
            ("api = 2", "api = 1".into()),
            (hosts, "hosts = [\"https://alarms.example.com\"]".into()),
            (hosts, "hosts = [\"alarms.example.com/x\"]".into()),
            (hosts, "hosts = [\"*.example.com\"]".into()),
            (hosts, "hosts = [\"192.168.1.1\"]".into()),
            (hosts, "hosts = [\"[::1]\"]".into()),
            (hosts, "hosts = [\"Alarms.example.com\"]".into()),
            (hosts, "hosts = [\"alarms.example.com.\"]".into()),
            (hosts, "hosts = [\"a.example\", \"a.example:443\"]".into()),
            (hosts, "hosts = [\"a.example:0\"]".into()),
            (hosts, "hosts = [\"a.example:65536\"]".into()),
            (hosts, "hosts = [\"a.example:01\"]".into()),
            (hosts, "hosts = []".into()),
            (hosts, "hosts = \"alarms.example.com\"".into()),
            (hosts, nine),
            (hosts, format!("{hosts}\nport = 443")),
            (hosts, format!("{hosts}\nhosts = []")),
            ("[network]", "[network]\n[network]".into()),
            ("[network]\n", String::new()),
            (hosts, String::new()),
            ("\"network\", ", String::new()),
            ("refresh_interval = 60", "refresh_interval = 29".into()),
            ("refresh_interval = 60", "refresh_interval = 86401".into()),
            ("refresh_interval = 60", "refresh_interval = \"60\"".into()),
        ];
        for (from, to) in &cases {
            assert!(SOURCE.contains(from), "{from}");
            let text = SOURCE.replacen(from, to, 1);
            assert!(parse(&text).is_err(), "accepted after {from:?} -> {to:?}");
        }
        // API 1 knows none of it.
        assert!(parse(&GOOD.replace("status_interval = 0", "refresh_interval = 60")).is_err());
        let table = format!("{GOOD}\n[network]\nhosts = [\"a.example\"]\n");
        assert_eq!(parse(&table), Err(ManifestError::Invalid("api")));
    }

    const TOKEN: &str = "\n[secret]\nlabel = \"API token\"\nlabel_de = \"API-Token\"\nheader = \"Authorization\"\nprefix = \"Bearer \"\nhosts = [\"alarms.example.com\"]\n";

    #[test]
    fn a_token_goes_in_its_header_to_its_servers() {
        let manifest = parse(&format!("{SOURCE}{TOKEN}")).unwrap();
        let secret = manifest.secret.expect("a [secret]");
        assert_eq!(secret.label_in(Lang::De), "API-Token");
        assert_eq!(
            (secret.header.as_str(), secret.prefix.as_str()),
            ("Authorization", "Bearer ")
        );
        let ids: Vec<String> = secret.hosts.iter().map(HostEntry::id).collect();
        assert_eq!(ids, ["alarms.example.com"]);
        // Without `hosts`: every server of [network]; without `prefix`: none.
        let short = "\n[secret]\nlabel = \"Key\"\nheader = \"X-Api-Key\"\n";
        let secret = parse(&format!("{SOURCE}{short}")).unwrap().secret.unwrap();
        assert_eq!(secret.hosts, parse(SOURCE).unwrap().network);
        assert_eq!(secret.prefix, "");
        assert!(parse(SOURCE).unwrap().secret.is_none());
    }

    #[test]
    fn anything_wrong_in_the_secret_refuses_the_manifest() {
        let full = format!("{SOURCE}{TOKEN}");
        let cases: Vec<(&str, String)> = vec![
            ("header = \"Authorization\"", "header = \"Cookie\"".into()),
            ("header = \"Authorization\"", "header = \"host\"".into()),
            (
                "header = \"Authorization\"",
                "header = \"User-Agent\"".into(),
            ),
            ("header = \"Authorization\"", "header = \"X Token\"".into()),
            ("header = \"Authorization\"", "header = \"X-Token:\"".into()),
            ("header = \"Authorization\"", "header = \"\"".into()),
            (
                "header = \"Authorization\"",
                format!("header = \"X-{}\"", "a".repeat(39)),
            ),
            ("header = \"Authorization\"\n", String::new()),
            ("prefix = \"Bearer \"", "prefix = \"Bearer\\n\"".into()),
            (
                "prefix = \"Bearer \"",
                format!("prefix = \"{}\"", "b".repeat(33)),
            ),
            ("prefix = \"Bearer \"", "prefix = \"Bearer\u{a0}\"".into()),
            (
                "hosts = [\"alarms.example.com\"]",
                "hosts = [\"evil.example\"]".into(),
            ),
            ("hosts = [\"alarms.example.com\"]", "hosts = []".into()),
            (
                "hosts = [\"alarms.example.com\"]",
                "hosts = [\"alarms.example.com\", \"alarms.example.com:443\"]".into(),
            ),
            ("label = \"API token\"\n", String::new()),
            (
                "label = \"API token\"",
                format!("label = \"{}\"", "l".repeat(41)),
            ),
            (
                "label = \"API token\"",
                "label = \"API token\"\nvalue = \"x\"".into(),
            ),
            ("[secret]", "[secret]\n[secret]".into()),
        ];
        for (from, to) in &cases {
            assert!(full.contains(from), "{from}");
            let text = full.replacen(from, to, 1);
            assert!(parse(&text).is_err(), "accepted after {from:?} -> {to:?}");
        }
        // Only with [network], only in API 2.
        let alone = format!("{}{TOKEN}", GOOD.replace("api = 1", "api = 2"));
        assert_eq!(parse(&alone), Err(ManifestError::Invalid("secret")));
        let old = format!("{GOOD}{TOKEN}");
        assert_eq!(parse(&old), Err(ManifestError::Invalid("api")));
    }

    const FEED: &str = r#"api = 2
name = "alarm-feed"
version = "0.1.0"
author = "Patina examples"
description = "Publishes the open alarms."
rights = ["channel.publish", "status"]
status_interval = 30

[[channel]]
name = "alarms"
description = "Open alarms: count and affected hosts"
description_de = "Offene Alarme: Anzahl und betroffene Hosts"
"#;

    const HINT: &str = r#"api = 2
name = "alarm-hint"
version = "0.1.0"
author = "Patina examples"
description = "Shows the open alarms."
rights = ["channel.read", "status"]
reads = ["alarm-feed.alarms"]
"#;

    #[test]
    fn channels_are_published_under_the_plugins_name_and_read_by_their_full_name() {
        let feed = parse(FEED).unwrap();
        assert_eq!(feed.published(), ["alarm-feed.alarms"]);
        assert_eq!(
            feed.channels[0].description_in(Lang::De),
            "Offene Alarme: Anzahl und betroffene Hosts"
        );
        assert!(feed.grantable(Right::ChannelPublish));
        assert!(!feed.grantable(Right::ChannelRead), "not asked for");
        assert!(feed.reads.is_empty());
        let hint = parse(HINT).unwrap();
        assert_eq!(hint.reads, ["alarm-feed.alarms"]);
        assert!(hint.grantable(Right::ChannelRead));
        assert!(hint.channels.is_empty() && hint.published().is_empty());
        // A plugin may publish and read; up to four channels of each.
        let both = FEED.replace(
            "[\"channel.publish\", \"status\"]",
            "[\"channel.publish\", \"channel.read\"]\nreads = [\"a.b\", \"a.c\", \"b.c\", \"c.d\"]",
        );
        assert_eq!(parse(&both).unwrap().reads.len(), MAX_READS);
        let mut many = FEED.to_owned();
        for i in 1..MAX_CHANNELS {
            many.push_str(&format!(
                "\n[[channel]]\nname = \"c{i}\"\ndescription = \"d\"\n"
            ));
        }
        assert_eq!(parse(&many).unwrap().channels.len(), MAX_CHANNELS);
        many.push_str("\n[[channel]]\nname = \"more\"\ndescription = \"d\"\n");
        assert_eq!(parse(&many), Err(ManifestError::Invalid("channel")));
    }

    #[test]
    fn anything_wrong_in_the_channels_refuses_the_manifest() {
        let description = "description = \"Open alarms: count and affected hosts\"";
        let feed: Vec<(&str, String)> = vec![
            ("api = 2", "api = 1".into()),
            ("name = \"alarms\"", "name = \"Alarms\"".into()),
            ("name = \"alarms\"", "name = \"a.b\"".into()),
            ("name = \"alarms\"", "name = 5".into()),
            ("name = \"alarms\"\n", String::new()),
            (description, String::new()),
            (description, format!("description = \"{}\"", "d".repeat(121))),
            (description, "description = \"a\\u202Eb\"".into()),
            ("description_de = ", "colour = \"red\"\ndescription_de = ".into()),
            (
                "[[channel]]\nname = \"alarms\"",
                "[[channel]]\nname = \"alarms\"\ndescription = \"x\"\n[[channel]]\nname = \"alarms\""
                    .into(),
            ),
            ("\"channel.publish\", ", String::new()),
        ];
        for (from, to) in &feed {
            assert!(FEED.contains(from), "{from}");
            let text = FEED.replacen(from, to, 1);
            assert!(parse(&text).is_err(), "accepted after {from:?} -> {to:?}");
        }
        // The right to publish without a channel.
        let bare = FEED.split("\n[[channel]]").next().unwrap();
        assert_eq!(parse(bare), Err(ManifestError::Invalid("channel")));
        let reads = "reads = [\"alarm-feed.alarms\"]";
        let hint: Vec<(&str, String)> = vec![
            ("api = 2", "api = 1".into()),
            (reads, "reads = [\"alarm-hint.mine\"]".into()),
            (reads, "reads = [\"alarm-feed\"]".into()),
            (reads, "reads = [\"alarm-feed.alarms.x\"]".into()),
            (reads, "reads = [\"Alarm-feed.alarms\"]".into()),
            (reads, "reads = [\".alarms\"]".into()),
            (reads, "reads = []".into()),
            (reads, "reads = [\"a.b\", \"a.b\"]".into()),
            (
                reads,
                "reads = [\"a.b\", \"a.c\", \"a.d\", \"a.e\", \"a.f\"]".into(),
            ),
            (reads, "reads = \"alarm-feed.alarms\"".into()),
            (reads, String::new()),
            ("\"channel.read\", ", String::new()),
        ];
        for (from, to) in &hint {
            assert!(HINT.contains(from), "{from}");
            let text = HINT.replacen(from, to, 1);
            assert!(parse(&text).is_err(), "accepted after {from:?} -> {to:?}");
        }
        // API 1 knows none of it.
        let old = GOOD.replace("\"pane.send\"", "\"channel.publish\"");
        assert_eq!(parse(&old), Err(ManifestError::Invalid("api")));
        let old = GOOD.replace("status_interval = 0", "reads = [\"a.b\"]");
        assert_eq!(parse(&old), Err(ManifestError::Invalid("api")));
        let old = GOOD.replace("\"pane.send\"", "\"rule.events\"");
        assert_eq!(parse(&old), Err(ManifestError::Invalid("api")));
        let old = GOOD.replace("\"pane.send\"", "\"rule.suggest\"");
        assert_eq!(parse(&old), Err(ManifestError::Invalid("api")));
    }

    /// API 2 with a server and one field of each type.
    const FIELDS: &str = r#"api = 2
name = "alarm-feed"
version = "0.2.0"
author = "Patina examples"
description = "Fetches the open alarms."
rights = ["network", "status"]

[network]
hosts = ["alarms.example.com", "tickets.example.com"]

[[setting]]
key = "path"
type = "text"
label = "API path"
label_de = "API-Pfad"
description = "Path of the alarm list."
description_de = "Pfad der Alarmliste."
default = "/api/v1/alarms"
required = true
max_length = 100
pattern = "/[A-Za-z0-9/_.-]*"

[[setting]]
key = "min-count"
type = "number"
label = "Show from"
default = 1
min = 0
max = 1000

[[setting]]
key = "show-zero"
type = "switch"
label = "Show when no alarm is open"

[[setting]]
key = "severity"
type = "choice"
label = "Minimum severity"
options = ["minor", "major", "critical"]
option_labels = ["Minor", "Major", "Critical"]
option_labels_de = ["Gering", "Hoch", "Kritisch"]
default = "major"

[[setting]]
key = "hosts"
type = "list"
label = "Only these hosts"
default = ["db-1.example.org"]
max_items = 20
max_length = 100
pattern = "[a-z0-9.-]+"

[[setting]]
key = "ticket-token"
type = "secret"
label = "Ticket system token"
label_de = "Token des Ticketsystems"
header = "X-Api-Key"
hosts = ["tickets.example.com"]
"#;

    /// API 5: colour dots on the options of a choice and the type `multi`.
    const MULTI: &str = r#"
[[setting]]
key = "level"
type = "choice"
label = "From level"
options = ["4", "5", "6"]
option_colors = ["info", "yellow", "default"]
default = "5"

[[setting]]
key = "teams"
type = "multi"
label = "Teams"
options = ["ops-day", "ops-night", "db"]
option_labels = ["Day", "Night", "DB"]
option_colors = ["success", "purple", "orange"]
default = ["ops-day", "db"]
"#;

    #[test]
    fn api5_settings_have_option_colours_and_multi_selects() {
        use crate::plugin::ui::Color;
        let five = FIELDS.replace("api = 2", "api = 5") + MULTI;
        let manifest = parse(&five).unwrap();
        let level = manifest.settings.iter().find(|d| d.key == "level").unwrap();
        match &level.kind {
            Kind::Choice { options, .. } => {
                let colors: Vec<_> = options.iter().map(|o| o.color).collect();
                assert_eq!(colors, [Some(Color::Info), Some(Color::Yellow), None]);
            }
            other => panic!("{other:?}"),
        }
        let teams = manifest.settings.iter().find(|d| d.key == "teams").unwrap();
        match &teams.kind {
            Kind::Multi { default, options } => {
                assert_eq!(default, &["ops-day".to_owned(), "db".to_owned()]);
                assert_eq!(options[1].label_in(Lang::En), "Night");
                assert_eq!(options[2].color, Some(Color::Orange));
            }
            other => panic!("{other:?}"),
        }
        let base = FIELDS.replace("api = 2", "api = 5");
        for broken in [
            MULTI.replace("default = [\"ops-day\", \"db\"]", "default = [\"web\"]"),
            MULTI.replace(
                "default = [\"ops-day\", \"db\"]",
                "default = [\"db\", \"db\"]",
            ),
            MULTI.replace("default = [\"ops-day\", \"db\"]", "default = \"db\""),
            MULTI.replace("[\"success\", \"purple\", \"orange\"]", "[\"success\"]"),
            MULTI.replace("\"purple\"", "\"pink\""),
            MULTI.replace("[\"ops-day\", \"ops-night\", \"db\"]", "[\"ops-day\"]"),
        ] {
            assert!(parse(&(base.clone() + &broken)).is_err(), "{broken}");
        }
        // An older manifest knows neither (refused as before: an unknown type, an unknown key).
        for api in ["api = 4", "api = 2"] {
            let older = FIELDS.replace("api = 2", api);
            let multi = MULTI
                .split("\n[[setting]]\nkey = \"teams\"")
                .nth(1)
                .unwrap();
            let multi = format!("\n[[setting]]\nkey = \"teams\"{multi}");
            assert_eq!(
                parse(&(older.clone() + &multi)).unwrap_err(),
                ManifestError::Invalid("setting.type"),
                "{api}"
            );
            let dots = MULTI
                .split("\n[[setting]]\nkey = \"teams\"")
                .next()
                .unwrap();
            assert!(
                matches!(
                    parse(&(older + dots)).unwrap_err(),
                    ManifestError::Unknown(_, key) if key == "option_colors"
                ),
                "{api}"
            );
        }
    }

    #[test]
    fn settings_fields_of_every_type_are_read() {
        let manifest = parse(FIELDS).unwrap();
        let keys: Vec<&str> = manifest.settings.iter().map(|d| d.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "path",
                "min-count",
                "show-zero",
                "severity",
                "hosts",
                "ticket-token"
            ]
        );
        let path = &manifest.settings[0];
        assert_eq!(path.label_in(Lang::De), "API-Pfad");
        assert_eq!(
            path.description_in(Lang::En),
            Some("Path of the alarm list.")
        );
        match &path.kind {
            Kind::Text {
                default,
                required,
                max_length,
                pattern,
            } => {
                assert_eq!(default, "/api/v1/alarms");
                assert!(*required);
                assert_eq!(*max_length, 100);
                assert_eq!(pattern.as_ref().unwrap().source(), "/[A-Za-z0-9/_.-]*");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            manifest.settings[1].kind,
            Kind::Number {
                default: 1,
                min: 0,
                max: 1000
            }
        );
        assert_eq!(manifest.settings[2].kind, Kind::Switch { default: false });
        match &manifest.settings[3].kind {
            Kind::Choice { default, options } => {
                assert_eq!(default, "major");
                assert_eq!(options[2].label_in(Lang::De), "Kritisch");
                assert_eq!(options[0].label_in(Lang::En), "Minor");
            }
            other => panic!("{other:?}"),
        }
        match &manifest.settings[4].kind {
            Kind::List {
                default, max_items, ..
            } => assert_eq!((default.len(), *max_items), (1, 20)),
            other => panic!("{other:?}"),
        }
        let secrets: Vec<(&str, &SecretSpec)> = manifest.secret_settings().collect();
        assert_eq!(secrets.len(), 1);
        assert_eq!(secrets[0].0, "ticket-token");
        assert_eq!(secrets[0].1.header, "X-Api-Key");
        assert_eq!(secrets[0].1.label_in(Lang::De), "Token des Ticketsystems");
        let hosts: Vec<String> = secrets[0].1.hosts.iter().map(HostEntry::id).collect();
        assert_eq!(hosts, ["tickets.example.com"]);
        assert!(manifest.has_plain_settings());
        assert_eq!(manifest.token_slots(), ["alarm-feed/ticket-token"]);
        // Defaults where the manifest has none; no settings at all is fine.
        let short = "api = 2\nname = \"x\"\nversion = \"1\"\nauthor = \"a\"\ndescription = \"d\"\n\n[[setting]]\nkey = \"t\"\ntype = \"text\"\nlabel = \"T\"\n\n[[setting]]\nkey = \"l\"\ntype = \"list\"\nlabel = \"L\"\n";
        let manifest = parse(short).unwrap();
        assert_eq!(
            manifest.settings[0].kind,
            Kind::Text {
                default: String::new(),
                required: false,
                max_length: settings::DEFAULT_MAX_TEXT,
                pattern: None
            }
        );
        assert_eq!(
            manifest.settings[1].kind,
            Kind::List {
                default: Vec::new(),
                required: false,
                max_items: settings::DEFAULT_MAX_ITEMS,
                max_length: settings::DEFAULT_MAX_ITEM,
                pattern: None
            }
        );
        assert!(manifest.tokens().is_empty());
        assert!(parse(SOURCE).unwrap().settings.is_empty());
    }

    #[test]
    fn anything_wrong_in_the_settings_refuses_the_manifest() {
        let cases: Vec<(&str, String)> = vec![
            ("api = 2", "api = 1".into()),
            ("key = \"path\"", "key = \"Path\"".into()),
            ("key = \"path\"", "key = \"a.b\"".into()),
            ("key = \"path\"", "key = 5".into()),
            ("key = \"path\"\n", String::new()),
            ("key = \"min-count\"", "key = \"path\"".into()),
            ("type = \"text\"", "type = \"color\"".into()),
            ("type = \"text\"", "type = 1".into()),
            ("type = \"text\"\n", String::new()),
            ("type = \"text\"", "type = \"number\"".into()),
            ("label = \"API path\"\n", String::new()),
            (
                "label = \"API path\"",
                format!("label = \"{}\"", "l".repeat(61)),
            ),
            ("label = \"API path\"", "label = \"a\\u202eb\"".into()),
            ("label = \"API path\"", "label = \" API\"".into()),
            (
                "description = \"Path of the alarm list.\"",
                format!("description = \"{}\"", "d".repeat(201)),
            ),
            (
                "description = \"Path of the alarm list.\"",
                "description = \"a\\nb\"".into(),
            ),
            ("default = \"/api/v1/alarms\"", "default = \"api\"".into()),
            ("default = \"/api/v1/alarms\"", "default = 5".into()),
            ("default = \"/api/v1/alarms\"\n", String::new()),
            (
                "default = \"/api/v1/alarms\"",
                "default = \"/a\\tb\"".into(),
            ),
            ("required = true", "required = \"yes\"".into()),
            ("max_length = 100", "max_length = 0".into()),
            ("max_length = 100", "max_length = 513".into()),
            ("max_length = 100", "max_length = 5".into()),
            ("pattern = \"/[A-Za-z0-9/_.-]*\"", "pattern = \"(\"".into()),
            (
                "pattern = \"/[A-Za-z0-9/_.-]*\"",
                "pattern = \"/[a-z]+)|(.*\"".into(),
            ),
            (
                "pattern = \"/[A-Za-z0-9/_.-]*\"",
                "pattern = \"/a)|(b\"".into(),
            ),
            ("pattern = \"/[A-Za-z0-9/_.-]*\"", "pattern = \"\"".into()),
            (
                "pattern = \"/[A-Za-z0-9/_.-]*\"",
                format!("pattern = \"{}\"", "a".repeat(201)),
            ),
            ("pattern = \"/[A-Za-z0-9/_.-]*\"", "pattern = 3".into()),
            (
                "pattern = \"/[A-Za-z0-9/_.-]*\"",
                "pattern = \"/x\"\nmin = 0".into(),
            ),
            ("default = 1\n", String::new()),
            ("min = 0\n", String::new()),
            ("max = 1000\n", String::new()),
            ("default = 1", "default = 1001".into()),
            ("default = 1", "default = \"1\"".into()),
            ("default = 1", "default = 1.5".into()),
            ("max = 1000", "max = -1".into()),
            ("min = 0", "min = 0\nmax_length = 3".into()),
            (
                "label = \"Show when no alarm is open\"",
                "label = \"Show\"\ndefault = \"no\"".into(),
            ),
            (
                "label = \"Show when no alarm is open\"",
                "label = \"Show\"\nmin = 1".into(),
            ),
            (
                "options = [\"minor\", \"major\", \"critical\"]",
                "options = [\"major\"]".into(),
            ),
            (
                "options = [\"minor\", \"major\", \"critical\"]",
                "options = [\"major\", \"major\"]".into(),
            ),
            (
                "options = [\"minor\", \"major\", \"critical\"]",
                "options = [\"Major\", \"minor\"]".into(),
            ),
            (
                "options = [\"minor\", \"major\", \"critical\"]",
                "options = \"major\"".into(),
            ),
            (
                "options = [\"minor\", \"major\", \"critical\"]\n",
                String::new(),
            ),
            (
                "option_labels = [\"Minor\", \"Major\", \"Critical\"]",
                "option_labels = [\"Minor\"]".into(),
            ),
            (
                "option_labels = [\"Minor\", \"Major\", \"Critical\"]",
                format!("option_labels = [\"a\", \"b\", \"{}\"]", "c".repeat(61)),
            ),
            (
                "option_labels_de = [\"Gering\", \"Hoch\", \"Kritisch\"]",
                "option_labels_de = [\"a\", \"\", \"c\"]".into(),
            ),
            ("default = \"major\"", "default = \"none\"".into()),
            ("default = \"major\"\n", String::new()),
            (
                "default = [\"db-1.example.org\"]",
                "default = [\"DB\"]".into(),
            ),
            (
                "default = [\"db-1.example.org\"]",
                "default = \"db-1\"".into(),
            ),
            ("max_items = 20", "max_items = 0".into()),
            ("max_items = 20", "max_items = 65".into()),
            ("max_items = 20", "max_items = 20\nmax_items = 2".into()),
            (
                "max_length = 100\npattern = \"[a-z0-9.-]+\"",
                "max_length = 257\npattern = \"[a-z0-9.-]+\"".into(),
            ),
            ("header = \"X-Api-Key\"", "header = \"Cookie\"".into()),
            ("header = \"X-Api-Key\"", "header = \"X Key\"".into()),
            ("header = \"X-Api-Key\"\n", String::new()),
            (
                "hosts = [\"tickets.example.com\"]",
                "hosts = [\"evil.example\"]".into(),
            ),
            (
                "label_de = \"Token des Ticketsystems\"",
                "label_de = \"T\"\ndefault = \"x\"".into(),
            ),
            (
                "[[setting]]\nkey = \"path\"",
                "[[setting]]\nkey = \"path\"\ncolour = \"red\"".into(),
            ),
        ];
        let mut checked = 0;
        for (from, to) in &cases {
            assert!(FIELDS.contains(from), "{from}");
            let text = FIELDS.replacen(from, to, 1);
            assert!(parse(&text).is_err(), "accepted after {from:?} -> {to:?}");
            checked += 1;
        }
        assert!(checked >= 40);
        // Unknown keys are named with their line; a key of another type is unknown too.
        let other = FIELDS.replacen("min = 0", "min = 0\npattern = \"x\"", 1);
        assert!(matches!(parse(&other), Err(ManifestError::Unknown(_, key)) if key == "pattern"));
        // A secret field needs [network].
        let bare = format!(
            "{}\n[[setting]]\nkey = \"t\"\ntype = \"secret\"\nlabel = \"T\"\nheader = \"X-Key\"\n",
            GOOD.replace("api = 1", "api = 2")
        );
        assert_eq!(parse(&bare), Err(ManifestError::Invalid("setting")));
        // At most 16 fields, at most 3 of them secrets.
        let field =
            |i: usize| format!("\n[[setting]]\nkey = \"f{i}\"\ntype = \"switch\"\nlabel = \"F\"\n");
        let base = GOOD.replace("api = 1", "api = 2");
        let many: String = (0..settings::MAX_SETTINGS).map(field).collect();
        assert_eq!(parse(&format!("{base}{many}")).unwrap().settings.len(), 16);
        let too_many: String = (0..=settings::MAX_SETTINGS).map(field).collect();
        assert_eq!(
            parse(&format!("{base}{too_many}")),
            Err(ManifestError::Invalid("setting"))
        );
        let secret = |i: usize| {
            format!("\n[[setting]]\nkey = \"s{i}\"\ntype = \"secret\"\nlabel = \"S\"\nheader = \"X-K{i}\"\n")
        };
        let three: String = (0..2).map(secret).collect();
        assert!(parse(&format!("{FIELDS}{three}")).is_ok());
        let four: String = (0..3).map(secret).collect();
        assert_eq!(
            parse(&format!("{FIELDS}{four}")),
            Err(ManifestError::Invalid("setting"))
        );
        // API 1 knows none of it.
        let old = format!("{GOOD}{}", field(0));
        assert_eq!(parse(&old), Err(ManifestError::Invalid("api")));
    }

    #[test]
    fn api_4_settings_have_sections_units_and_up_to_64_fields() {
        let field =
            |i: usize| format!("\n[[setting]]\nkey = \"f{i}\"\ntype = \"switch\"\nlabel = \"F\"\n");
        let base = GOOD.replace("api = 1", "api = 4");
        let many: String = (0..settings::MAX_SETTINGS_V4).map(field).collect();
        assert_eq!(parse(&format!("{base}{many}")).unwrap().settings.len(), 64);
        let too_many: String = (0..=settings::MAX_SETTINGS_V4).map(field).collect();
        assert_eq!(
            parse(&format!("{base}{too_many}")),
            Err(ManifestError::Invalid("setting"))
        );
        // API 3 keeps its 16.
        let three = GOOD.replace("api = 1", "api = 3");
        let seventeen: String = (0..=settings::MAX_SETTINGS).map(field).collect();
        assert_eq!(
            parse(&format!("{three}{seventeen}")),
            Err(ManifestError::Invalid("setting"))
        );
        let number = "\n[[setting]]\nkey = \"wait\"\ntype = \"number\"\nlabel = \"Wait\"\n\
            min = 0\nmax = 60\ndefault = 5\nunit = \"s\"\nunit_de = \"Sek.\"\n\
            section = \"Timing\"\nsection_de = \"Zeiten\"\n";
        let manifest = parse(&format!("{base}{number}{}", field(1))).unwrap();
        let def = &manifest.settings[0];
        assert_eq!(def.unit_in(Lang::En), Some("s"));
        assert_eq!(def.unit_in(Lang::De), Some("Sek."));
        assert_eq!(def.section_in(Lang::De), Some("Zeiten"));
        assert_eq!(manifest.settings[1].section_in(Lang::En), None);
        // Before API 4 the keys are unknown; a unit only fits a number; both have limits.
        assert!(matches!(
            parse(&format!("{three}{number}")),
            Err(ManifestError::Unknown(_, key)) if key == "unit"
        ));
        let switch = format!("{}section = \"S\"\n", field(2));
        assert!(matches!(
            parse(&format!("{three}{switch}")),
            Err(ManifestError::Unknown(_, key)) if key == "section"
        ));
        assert!(parse(&format!("{base}{switch}")).is_ok());
        let unit = format!("{}unit = \"s\"\n", field(3));
        assert!(matches!(
            parse(&format!("{base}{unit}")),
            Err(ManifestError::Unknown(_, key)) if key == "unit"
        ));
        let long = number.replace("unit = \"s\"", &format!("unit = \"{}\"", "s".repeat(13)));
        assert_eq!(
            parse(&format!("{base}{long}")),
            Err(ManifestError::Invalid("setting.unit"))
        );
    }

    #[test]
    fn a_byte_order_mark_and_comments_are_fine() {
        let text = format!("\u{feff}# a plugin\n{GOOD}");
        assert!(parse(&text).is_ok());
    }

    #[test]
    fn the_right_notify_needs_api_3() {
        let text = |api: u32| {
            format!("api = {api}\nname = \"n\"\nversion = \"1\"\nauthor = \"a\"\ndescription = \"d\"\nrights = [\"notify\"]\n")
        };
        let manifest = parse(&text(3)).unwrap();
        assert!(manifest.grantable(Right::Notify));
        assert!(
            !Right::Notify.sensitive(),
            "on at install like the other plain rights"
        );
        for api in [1, 2] {
            assert_eq!(
                parse(&text(api)),
                Err(ManifestError::UnknownRight("notify".into())),
                "as before for API {api}"
            );
        }
    }
}
