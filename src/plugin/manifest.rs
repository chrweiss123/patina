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
//! not use them.

use std::collections::BTreeSet;

use super::net::{self, HostEntry};
use super::{valid_name, Right};
use crate::config::{parse_line, scan_array, Line, Value};
use crate::i18n::{fill, tr, Lang};

/// The newest plugin API this version speaks (1 and 2 are read).
pub const API: u32 = 2;
pub const MAX_TITLE: usize = 60;
pub const MAX_AUTHOR: usize = 80;
pub const MAX_DESCRIPTION: usize = 200;
pub const MAX_VERSION: usize = 20;
pub const MAX_COMMANDS: usize = 16;
/// `status_interval`: 0 (no periodic call) or this range in seconds.
pub const STATUS_INTERVAL: std::ops::RangeInclusive<u32> = 5..=3600;
/// `refresh_interval` (API 2): 0 (no periodic call) or this range in seconds.
pub const REFRESH_INTERVAL: std::ops::RangeInclusive<u32> = 30..=86400;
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
}

fn localized<'a>(en: &'a str, de: Option<&'a str>, lang: Lang) -> &'a str {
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
    seen: BTreeSet<String>,
}

/// The keys of a table such as `[network]` while it is read.
#[derive(Default)]
struct TableDraft {
    values: Vec<(String, Value)>,
}

/// Where the keys being read belong.
enum Section {
    Top,
    Command,
    Network,
    Secret,
    Channel,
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
];
/// The keys of `[network]`.
const NETWORK_KEYS: &[&str] = &["hosts"];
/// The keys of `[secret]`.
const SECRET_KEYS: &[&str] = &["label", "label_de", "header", "prefix", "hosts"];
/// The keys of a `[[channel]]`.
const CHANNEL_KEYS: &[&str] = &["name", "description", "description_de"];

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
    let mut network: Option<TableDraft> = None;
    let mut secret: Option<TableDraft> = None;
    let mut channels: Vec<TableDraft> = Vec::new();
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
            Line::TableArray(name) if name == "channel" => {
                if channels.len() == MAX_CHANNELS {
                    return Err(ManifestError::Invalid("channel"));
                }
                channels.push(TableDraft::default());
                section = Section::Channel;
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
            Section::Command => {
                let Some(command) = commands.last_mut() else {
                    return Err(ManifestError::Syntax(number));
                };
                if !command.seen.insert(key.clone()) {
                    return Err(ManifestError::Duplicate(number, key));
                }
                let slot = match key.as_str() {
                    "id" => &mut command.id,
                    "title" => &mut command.title,
                    "title_de" => &mut command.title_de,
                    _ => return Err(ManifestError::Unknown(number, key)),
                };
                let Value::Str(text) = value else {
                    return Err(ManifestError::Invalid("command"));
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
            Section::Channel => {
                let Some(table) = channels.last_mut() else {
                    return Err(ManifestError::Syntax(number));
                };
                table_key(&mut table.values, CHANNEL_KEYS, number, key, value)?;
            }
            Section::Top => table_key(&mut top, TOP_KEYS, number, key, value)?,
        }
    }
    build(top, commands, network, secret, channels)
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
        Some(Value::Str(text))
            if !text.is_empty()
                && text.trim() == text
                && text.chars().count() <= max
                && !text.chars().any(crate::cleantext::is_hidden) =>
        {
            Ok(Some(text))
        }
        Some(_) => Err(ManifestError::Invalid(key)),
    }
}

fn required(text: Option<String>, key: &'static str) -> Result<String, ManifestError> {
    text.ok_or(ManifestError::Missing(key))
}

/// The servers of `[network]`: 1 to `net::MAX_HOSTS` DNS names (with a port other than 443 if
/// needed), each once (`x` and `x:443` are the same).
fn network_hosts(mut table: TableDraft) -> Result<Vec<HostEntry>, ManifestError> {
    let Some(Value::Array(ids)) = take(&mut table.values, "hosts") else {
        return Err(ManifestError::Invalid("network.hosts"));
    };
    host_list(ids, "network.hosts", None)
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
    let label = required(
        one_line_text(
            take(&mut table.values, "label"),
            "secret.label",
            MAX_SECRET_LABEL,
        )?,
        "secret.label",
    )?;
    let label_de = one_line_text(
        take(&mut table.values, "label_de"),
        "secret.label_de",
        MAX_SECRET_LABEL,
    )?;
    let header = match take(&mut table.values, "header") {
        None => return Err(ManifestError::Missing("secret.header")),
        Some(Value::Str(name)) if secret_header_ok(&name) => name,
        Some(_) => return Err(ManifestError::Invalid("secret.header")),
    };
    // Not `one_line_text`: a prefix such as "Bearer " ends with a space.
    let prefix = match take(&mut table.values, "prefix") {
        None => String::new(),
        Some(Value::Str(prefix))
            if prefix.len() <= MAX_SECRET_PREFIX && net::header_text_ok(&prefix) =>
        {
            prefix
        }
        Some(_) => return Err(ManifestError::Invalid("secret.prefix")),
    };
    let hosts = match take(&mut table.values, "hosts") {
        None => network.to_vec(),
        Some(Value::Array(ids)) => host_list(ids, "secret.hosts", Some(network))?,
        Some(_) => return Err(ManifestError::Invalid("secret.hosts")),
    };
    Ok(SecretSpec {
        label,
        label_de,
        header,
        prefix,
        hosts,
    })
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
        let description = required(
            one_line_text(
                take(&mut draft.values, "description"),
                "channel.description",
                MAX_CHANNEL_DESCRIPTION,
            )?,
            "channel.description",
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
) -> Result<Manifest, ManifestError> {
    let api = match take(&mut top, "api") {
        None => return Err(ManifestError::Missing("api")),
        Some(Value::Int(n)) if n == 1 || n == 2 => n as u32,
        Some(Value::Int(n)) if n > i64::from(API) => return Err(ManifestError::NewerApi(n)),
        Some(_) => return Err(ManifestError::Invalid("api")),
    };
    let name = required(
        one_line_text(take(&mut top, "name"), "name", super::MAX_NAME)?,
        "name",
    )?;
    if !valid_name(&name) {
        return Err(ManifestError::Invalid("name"));
    }
    let version = required(
        one_line_text(take(&mut top, "version"), "version", MAX_VERSION)?,
        "version",
    )?;
    if !version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
    {
        return Err(ManifestError::Invalid("version"));
    }
    let title =
        one_line_text(take(&mut top, "title"), "title", MAX_TITLE)?.unwrap_or_else(|| name.clone());
    let title_de = one_line_text(take(&mut top, "title_de"), "title_de", MAX_TITLE)?;
    let author = required(
        one_line_text(take(&mut top, "author"), "author", MAX_AUTHOR)?,
        "author",
    )?;
    let description = required(
        one_line_text(
            take(&mut top, "description"),
            "description",
            MAX_DESCRIPTION,
        )?,
        "description",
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
        || rights.contains(&Right::ChannelPublish)
        || rights.contains(&Right::ChannelRead)
        || rights.contains(&Right::RuleEvents)
        || rights.contains(&Right::RuleSuggest);
    if api == 1 && stage_two {
        return Err(ManifestError::Invalid("api"));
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
    let network = match network {
        Some(table) => network_hosts(table)?,
        None => Vec::new(),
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
    let mut commands: Vec<CommandDef> = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let id = draft.id.ok_or(ManifestError::Missing("command.id"))?;
        if !valid_name(&id) || commands.iter().any(|known| known.id == id) {
            return Err(ManifestError::Invalid("command.id"));
        }
        let title = required(
            one_line_text(draft.title.map(Value::Str), "command.title", MAX_TITLE)?,
            "command.title",
        )?;
        let title_de = one_line_text(
            draft.title_de.map(Value::Str),
            "command.title_de",
            MAX_TITLE,
        )?;
        commands.push(CommandDef {
            id,
            title,
            title_de,
        });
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
    })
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
            ("api = 1", "api = 3"),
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
    fn a_newer_api_or_right_says_so() {
        assert_eq!(
            parse(&GOOD.replace("api = 1", "api = 3")),
            Err(ManifestError::NewerApi(3))
        );
        let err = parse(&GOOD.replace("\"pane.send\"", "\"pane.read\"")).unwrap_err();
        assert_eq!(err, ManifestError::UnknownRight("pane.read".into()));
        assert!(err.message().contains("newer"));
        assert!(ManifestError::Syntax(3).message().contains('3'));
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

    #[test]
    fn a_byte_order_mark_and_comments_are_fine() {
        let text = format!("\u{feff}# a plugin\n{GOOD}");
        assert!(parse(&text).is_ok());
    }
}
