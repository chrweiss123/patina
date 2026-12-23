// SPDX-License-Identifier: GPL-3.0-or-later
//! `manifest.toml` of a plugin: who made it, what it is called and which rights it asks for.
//!
//! The same TOML subset as Patina's own files (`config::parse_line`), read strictly: an unknown
//! key or table, a duplicate or an invalid value refuses the whole manifest (an author sees the
//! mistake at once, and nothing half-understood is installed). Every text is one line without
//! control, bidi or invisible characters, so a manifest cannot dress itself up in the UI.

use std::collections::BTreeSet;

use super::{valid_name, Right};
use crate::config::{parse_line, scan_array, Line, Value};
use crate::i18n::{fill, tr, Lang};

/// The plugin API this version speaks.
pub const API: u32 = 1;
pub const MAX_TITLE: usize = 60;
pub const MAX_AUTHOR: usize = 80;
pub const MAX_DESCRIPTION: usize = 200;
pub const MAX_VERSION: usize = 20;
pub const MAX_COMMANDS: usize = 16;
/// `status_interval`: 0 (no periodic call) or this range in seconds.
pub const STATUS_INTERVAL: std::ops::RangeInclusive<u32> = 5..=3600;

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

    #[allow(
        dead_code,
        reason = "shown by the Plugins settings page, which is not built yet"
    )]
    pub fn description_in(&self, lang: Lang) -> &str {
        localized(&self.description, self.description_de.as_deref(), lang)
    }

    pub fn requests(&self, right: Right) -> bool {
        self.rights.contains(&right)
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

/// Parses a manifest; any problem refuses it.
pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut top_seen = BTreeSet::new();
    let mut top: Vec<(String, Value)> = Vec::new();
    let mut commands: Vec<CommandDraft> = Vec::new();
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
        match commands.last_mut() {
            Some(command) => {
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
            None => {
                if !top_seen.insert(key.clone()) {
                    return Err(ManifestError::Duplicate(number, key));
                }
                if !matches!(
                    key.as_str(),
                    "api"
                        | "name"
                        | "version"
                        | "title"
                        | "title_de"
                        | "author"
                        | "description"
                        | "description_de"
                        | "rights"
                        | "status_interval"
                ) {
                    return Err(ManifestError::Unknown(number, key));
                }
                top.push((key, value));
            }
        }
    }
    build(top, commands)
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

fn build(
    mut top: Vec<(String, Value)>,
    drafts: Vec<CommandDraft>,
) -> Result<Manifest, ManifestError> {
    let api = match take(&mut top, "api") {
        None => return Err(ManifestError::Missing("api")),
        Some(Value::Int(1)) => API,
        Some(Value::Int(n)) if n > 1 => return Err(ManifestError::NewerApi(n)),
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
            ("api = 1", "api = 2"),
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

    #[test]
    fn a_byte_order_mark_and_comments_are_fine() {
        let text = format!("\u{feff}# a plugin\n{GOOD}");
        assert!(parse(&text).is_ok());
    }
}
