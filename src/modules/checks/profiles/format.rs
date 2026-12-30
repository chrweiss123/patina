// SPDX-License-Identifier: GPL-3.0-or-later
//! The file format of a check profile: one profile per file, in the TOML subset of
//! `config.toml` (read with `config::each_line`): keys of the profile at the top, then one
//! `[[check]]` table per check. See docs/check-profiles.md for the keys.
//!
//! A user file is not trusted: its size is bounded before it is read (`Profiles::load`), every
//! value is checked here, every command with `validate_command` and every pattern is compiled
//! once with its limits. A profile without a usable id, vendor, probe or detection pattern, or
//! with a version bound that cannot be read, is not loaded; a check that cannot be used is left
//! out. Both give a warning.

use std::collections::HashSet;

use crate::config::{each_line, Line, Value};
use crate::i18n::{fill, tr};

use super::command::validate_command;
use super::matcher::{compile, Pattern};

/// Most checks of one profile; later ones are left out.
pub const MAX_CHECKS: usize = 32;
/// Longest id of a profile or key of a check, in characters.
pub const MAX_ID_CHARS: usize = 32;
/// Longest vendor name or label, in characters.
pub const MAX_NAME_CHARS: usize = 48;
/// Longest detail template, in characters.
pub const MAX_DETAIL_CHARS: usize = 80;
/// Most warnings about one file (more are summed up in one).
const MAX_WARNINGS: usize = 12;
/// Most entries of the `versions` list and of `exit`.
const MAX_LIST: usize = 32;
/// Most numbers of a version that are compared.
const MAX_VERSION_PARTS: usize = 8;

/// How the output of a check is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// Counts the lines that match; the count is compared with the thresholds (default: one
    /// is bad) and the matches are listed.
    Count,
    /// A number from the first line that matches, compared with the thresholds.
    Value,
    /// A number per name (a line, or a block of lines that starts with a `block` line), each
    /// compared with the thresholds; the worst counts.
    Each,
    /// A text from the first line that matches, shown; `warn_match` and `bad_match` grade it.
    Info,
}

/// One check of a profile.
#[derive(Clone, Debug)]
pub struct Check {
    pub key: String,
    pub label: String,
    pub command: String,
    pub rule: Rule,
    pub pattern: String,
    /// The output is only understood when a line matches this.
    pub expect: Option<String>,
    /// A line that starts a block and names it (`Each`).
    pub block: Option<String>,
    /// The value is divided by the number of lines that match this (`Value`).
    pub per: Option<String>,
    /// The value is divided by this number (`Value`, `Each`).
    pub scale: Option<f64>,
    pub warn: Option<f64>,
    pub bad: Option<f64>,
    /// Lower values are worse (thresholds are upper bounds then).
    pub lower: bool,
    /// The text shown for a value: `{value}` and `{name}` are filled in.
    pub detail: Option<String>,
    pub warn_match: Option<String>,
    pub bad_match: Option<String>,
    /// The exit codes that mean the command worked (an unknown exit code is accepted).
    pub exit: Vec<i32>,
}

/// A parsed profile.
#[derive(Clone, Debug)]
pub struct Profile {
    pub id: String,
    pub vendor: String,
    pub probe: String,
    pub detect: String,
    /// The pattern whose group `version` (or first group) is the version; default: the group
    /// `version` of `detect`, if it has one.
    pub version: Option<String>,
    pub min_version: Option<Vec<u64>>,
    pub max_version: Option<Vec<u64>>,
    /// Version prefixes that are supported (empty: any within the bounds).
    pub versions: Vec<Vec<u64>>,
    /// The bounds as written, for messages.
    pub range_text: String,
    pub checks: Vec<Check>,
}

impl Profile {
    /// Whether `version` is supported (always when the profile names no versions).
    pub fn supports(&self, version: &[u64]) -> bool {
        let at_least = self
            .min_version
            .as_ref()
            .is_none_or(|min| compare(version, min) != std::cmp::Ordering::Less);
        let at_most = self.max_version.as_ref().is_none_or(|max| {
            compare(&version[..version.len().min(max.len())], max) != std::cmp::Ordering::Greater
        });
        let listed = self.versions.is_empty()
            || self.versions.iter().any(|prefix| {
                version.len() >= prefix.len() && version[..prefix.len()] == prefix[..]
            });
        at_least && at_most && listed
    }

    /// Whether the profile limits the versions it supports.
    pub fn has_range(&self) -> bool {
        self.min_version.is_some() || self.max_version.is_some() || !self.versions.is_empty()
    }
}

/// Compares versions number by number; missing numbers count as 0.
fn compare(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    let len = a.len().max(b.len());
    (0..len)
        .map(|i| {
            a.get(i)
                .copied()
                .unwrap_or(0)
                .cmp(&b.get(i).copied().unwrap_or(0))
        })
        .find(|order| order.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// The numbers of a version text (`15.2(7)E8` → 15, 2, 7, 8; `FL.10.13.1000` → 10, 13,
/// 1000), at most [`MAX_VERSION_PARTS`]; `None` when it has no digit.
pub fn parse_version(text: &str) -> Option<Vec<u64>> {
    let parts: Vec<u64> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .take(MAX_VERSION_PARTS)
        .map(|part| {
            let digits = part.trim_start_matches('0');
            if digits.len() > 18 {
                u64::MAX
            } else {
                digits.parse().unwrap_or(0)
            }
        })
        .collect();
    (!parts.is_empty()).then_some(parts)
}

/// Whether `text` is a usable id or key: lower-case letters, digits, `-` and `_`, starting
/// with a letter or digit.
pub fn id_ok(text: &str) -> bool {
    !text.is_empty()
        && text.chars().count() <= MAX_ID_CHARS
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
}

/// Whether `text` is a usable name: one line of at most `max` characters, no control or
/// invisible character, not blank.
fn name_ok(text: &str, max: usize) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= max
        && !text.chars().any(crate::cleantext::is_hidden)
}

/// Collects warnings, at most [`MAX_WARNINGS`].
#[derive(Default)]
struct Warnings {
    list: Vec<String>,
    more: usize,
}

impl Warnings {
    fn push(&mut self, text: String) {
        if self.list.len() < MAX_WARNINGS {
            self.list.push(text);
        } else {
            self.more += 1;
        }
    }

    fn at(&mut self, line: usize, text: &str) {
        self.push(fill(
            tr("line {line}: {problem}"),
            &[("line", &line.to_string()), ("problem", text)],
        ));
    }

    fn done(mut self) -> Vec<String> {
        if self.more > 0 {
            self.list.push(fill(
                tr("… and {count} more problems."),
                &[("count", &self.more.to_string())],
            ));
        }
        self.list
    }
}

/// The keys of one table, with the line each was on; a repeated key is dropped with a warning.
#[derive(Default)]
struct Table {
    line: usize,
    pairs: Vec<(String, Value, usize)>,
}

impl Table {
    fn take(&mut self, key: &str) -> Option<(Value, usize)> {
        let index = self.pairs.iter().position(|(k, _, _)| k == key)?;
        let (_, value, line) = self.pairs.remove(index);
        Some((value, line))
    }
}

/// Parses one profile file. `Err` is the reason the profile cannot be used; the warnings are
/// about parts that were left out.
pub fn parse(text: &str) -> Result<(Profile, Vec<String>), String> {
    let mut warnings = Warnings::default();
    let mut top = Table::default();
    let mut checks: Vec<Table> = Vec::new();
    // None: an unknown table, whose keys are skipped.
    let mut current: Option<usize> = Some(usize::MAX);
    let mut too_many = false;
    each_line(text, |number, line, _| match line {
        None => warnings.at(number, tr("This line is not understood.")),
        Some(Line::Blank) => {}
        Some(Line::TableArray(name)) if name == "check" => {
            if checks.len() == MAX_CHECKS {
                too_many = true;
                current = None;
            } else {
                checks.push(Table {
                    line: number,
                    pairs: Vec::new(),
                });
                current = Some(checks.len() - 1);
            }
        }
        Some(Line::Table(_) | Line::TableArray(_)) => {
            warnings.at(number, tr("Unknown section; its keys are ignored."));
            current = None;
        }
        Some(Line::Pair(key, value)) => {
            let table = match current {
                Some(usize::MAX) => &mut top,
                Some(index) => &mut checks[index],
                None => return,
            };
            if table.pairs.iter().any(|(k, _, _)| *k == key) {
                warnings.at(
                    number,
                    &fill(
                        tr("“{key}” appears more than once; the later one is ignored."),
                        &[("key", &crate::cleantext::one_line_max(&key, 40))],
                    ),
                );
            } else {
                table.pairs.push((key, value, number));
            }
        }
        Some(Line::ArrayStart(..)) => {}
    });
    if too_many {
        warnings.push(fill(
            tr("More than {count} checks; the later ones are left out."),
            &[("count", &MAX_CHECKS.to_string())],
        ));
    }
    let profile = profile(&mut top, checks, &mut warnings)?;
    Ok((profile, warnings.done()))
}

fn text(value: Value) -> Option<String> {
    match value {
        Value::Str(text) => Some(text),
        _ => None,
    }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Int(n) => Some(*n as f64),
        Value::Float(f) => Some(f64::from(*f)),
        _ => None,
    }
    .filter(|n| n.is_finite())
}

/// A required text key; the error names it.
fn required(table: &mut Table, key: &str) -> Result<(String, usize), String> {
    match table.take(key) {
        Some((value, line)) => text(value)
            .map(|t| (t, line))
            .ok_or_else(|| fill(tr("“{key}” must be a text in quotes."), &[("key", key)])),
        None => Err(fill(tr("“{key}” is missing."), &[("key", key)])),
    }
}

/// An optional pattern key: compiled once to check it; a broken one is an error.
fn pattern_key(table: &mut Table, key: &str) -> Result<Option<(String, Pattern)>, String> {
    let Some((value, line)) = table.take(key) else {
        return Ok(None);
    };
    let source = text(value).ok_or_else(|| {
        fill(
            tr("line {line}: “{key}” must be a text in quotes."),
            &[("line", &line.to_string()), ("key", key)],
        )
    })?;
    let compiled = compile(&source).map_err(|err| {
        fill(
            tr("line {line}: {problem}"),
            &[("line", &line.to_string()), ("problem", &err)],
        )
    })?;
    Ok(Some((source, compiled)))
}

fn version_key(table: &mut Table, key: &str) -> Result<Option<(Vec<u64>, String)>, String> {
    let Some((value, line)) = table.take(key) else {
        return Ok(None);
    };
    let raw = text(value).unwrap_or_default();
    match parse_version(&raw) {
        Some(parts) if raw.chars().count() <= 40 => Ok(Some((parts, raw))),
        _ => Err(fill(
            tr("line {line}: “{key}” is not a version."),
            &[("line", &line.to_string()), ("key", key)],
        )),
    }
}

fn profile(
    top: &mut Table,
    check_tables: Vec<Table>,
    warnings: &mut Warnings,
) -> Result<Profile, String> {
    let (id, line) = required(top, "id")?;
    if !id_ok(&id) {
        return Err(fill(
            tr("line {line}: the id must be 1 to 32 lower-case letters, digits, - or _."),
            &[("line", &line.to_string())],
        ));
    }
    let (vendor, line) = required(top, "vendor")?;
    if !name_ok(&vendor, MAX_NAME_CHARS) {
        return Err(fill(
            tr("line {line}: the vendor must be one line of at most 48 characters."),
            &[("line", &line.to_string())],
        ));
    }
    let (probe, line) = required(top, "probe")?;
    validate_command(&probe).map_err(|err| {
        fill(
            tr("line {line}: {problem}"),
            &[("line", &line.to_string()), ("problem", &err)],
        )
    })?;
    let (detect, detect_pattern) = pattern_key(top, "detect")?
        .ok_or_else(|| fill(tr("“{key}” is missing."), &[("key", "detect")]))?;
    let version = pattern_key(top, "version")?.map(|(source, _)| source);
    let version = version.or_else(|| detect_pattern.has_group("version").then(|| detect.clone()));
    let min = version_key(top, "min_version")?;
    let max = version_key(top, "max_version")?;
    let mut versions = Vec::new();
    let mut listed = Vec::new();
    if let Some((value, line)) = top.take("versions") {
        let Value::Array(items) = value else {
            return Err(fill(
                tr("line {line}: “{key}” must be a list of texts."),
                &[("line", &line.to_string()), ("key", "versions")],
            ));
        };
        for item in items.into_iter().take(MAX_LIST) {
            match parse_version(&item) {
                Some(parts) if item.chars().count() <= 40 => {
                    versions.push(parts);
                    listed.push(item);
                }
                _ => {
                    return Err(fill(
                        tr("line {line}: “{key}” is not a version."),
                        &[("line", &line.to_string()), ("key", "versions")],
                    ))
                }
            }
        }
    }
    let range_text = match (&min, &max) {
        (Some((_, a)), Some((_, b))) => format!("{a} – {b}"),
        (Some((_, a)), None) => format!("≥ {a}"),
        (None, Some((_, b))) => format!("≤ {b}"),
        (None, None) => String::new(),
    };
    let range_text = match (range_text.is_empty(), listed.is_empty()) {
        (_, true) => range_text,
        (true, false) => listed.join(", "),
        (false, false) => format!("{range_text}; {}", listed.join(", ")),
    };
    for (key, _, line) in top.pairs.drain(..) {
        warnings.at(line, &unknown_key(&key));
    }
    let mut checks: Vec<Check> = Vec::new();
    let mut keys = HashSet::new();
    for mut table in check_tables {
        let at = table.line;
        match check(&mut table, warnings) {
            Ok(check) if keys.contains(&check.key) => warnings.at(
                at,
                &fill(
                    tr("The check “{key}” appears more than once; the later one is left out."),
                    &[("key", &check.key)],
                ),
            ),
            Ok(check) => {
                keys.insert(check.key.clone());
                checks.push(check);
            }
            Err(err) => warnings.at(
                at,
                &fill(
                    tr("This check cannot be used: {problem}"),
                    &[("problem", &err)],
                ),
            ),
        }
    }
    Ok(Profile {
        id,
        vendor,
        probe,
        detect,
        version,
        min_version: min.map(|(parts, _)| parts),
        max_version: max.map(|(parts, _)| parts),
        versions,
        range_text,
        checks,
    })
}

fn unknown_key(key: &str) -> String {
    fill(
        tr("Unknown key “{key}”; it is ignored."),
        &[("key", &crate::cleantext::one_line_max(key, 40))],
    )
}

fn check(table: &mut Table, warnings: &mut Warnings) -> Result<Check, String> {
    let (key, _) = required(table, "key")?;
    if !id_ok(&key) {
        return Err(tr("the key must be 1 to 32 lower-case letters, digits, - or _.").to_owned());
    }
    let (label, _) = required(table, "label")?;
    if !name_ok(&label, MAX_NAME_CHARS) {
        return Err(tr("the label must be one line of at most 48 characters.").to_owned());
    }
    let (command, _) = required(table, "command")?;
    validate_command(&command)?;
    let (rule, _) = required(table, "rule")?;
    let rule = match rule.as_str() {
        "count" => Rule::Count,
        "value" => Rule::Value,
        "each" => Rule::Each,
        "info" => Rule::Info,
        _ => return Err(tr("the rule must be count, value, each or info.").to_owned()),
    };
    let (pattern, compiled) = pattern_key(table, "pattern")?
        .ok_or_else(|| fill(tr("“{key}” is missing."), &[("key", "pattern")]))?;
    let expect = pattern_key(table, "expect")?.map(|(source, _)| source);
    let block = pattern_key(table, "block")?;
    let per = pattern_key(table, "per")?.map(|(source, _)| source);
    let warn_match = pattern_key(table, "warn_match")?.map(|(source, _)| source);
    let bad_match = pattern_key(table, "bad_match")?.map(|(source, _)| source);
    match rule {
        Rule::Value | Rule::Each if !compiled.has_group("value") => {
            return Err(tr("the pattern needs a group (?P<value>...) for this rule.").to_owned())
        }
        Rule::Each
            if !compiled.has_group("name")
                && !block.as_ref().is_some_and(|(_, b)| b.has_group("name")) =>
        {
            return Err(
                tr("the rule each needs a group (?P<name>...) in the pattern or in block.")
                    .to_owned(),
            )
        }
        _ => {}
    }
    let mut num = |name: &str| -> Result<Option<f64>, String> {
        match table.take(name) {
            None => Ok(None),
            Some((value, _)) => number(&value)
                .map(Some)
                .ok_or_else(|| fill(tr("“{key}” must be a number."), &[("key", name)])),
        }
    };
    let warn = num("warn")?;
    let bad = num("bad")?;
    let scale = num("scale")?;
    if scale.is_some_and(|s| s <= 0.0) {
        return Err(tr("scale must be a number above 0.").to_owned());
    }
    let lower = match table.take("lower") {
        None => false,
        Some((Value::Bool(b), _)) => b,
        Some(_) => {
            return Err(fill(
                tr("“{key}” must be true or false."),
                &[("key", "lower")],
            ))
        }
    };
    let detail = match table.take("detail") {
        None => None,
        Some((value, _)) => {
            let text = text(value).unwrap_or_default();
            if !name_ok(&text, MAX_DETAIL_CHARS) {
                return Err(tr("detail must be one line of at most 80 characters.").to_owned());
            }
            Some(text)
        }
    };
    let exit = match table.take("exit") {
        None => vec![0],
        Some((Value::Int(code), _)) => vec![i32::try_from(code).map_err(|_| exit_error())?],
        Some((Value::Str(list), _)) => {
            let codes: Result<Vec<i32>, _> = list
                .split([',', ' '])
                .filter(|part| !part.is_empty())
                .take(MAX_LIST)
                .map(|part| part.parse::<i32>())
                .collect();
            match codes {
                Ok(codes) if !codes.is_empty() => codes,
                _ => return Err(exit_error()),
            }
        }
        Some(_) => return Err(exit_error()),
    };
    for (key, _, line) in table.pairs.drain(..) {
        warnings.at(line, &unknown_key(&key));
    }
    let (warn, bad) = match (rule, warn, bad) {
        (Rule::Count, None, None) => (None, Some(1.0)),
        other => (other.1, other.2),
    };
    Ok(Check {
        key,
        label,
        command,
        rule,
        pattern,
        expect,
        block: block.map(|(source, _)| source),
        per,
        scale,
        warn,
        bad,
        lower,
        detail,
        warn_match,
        bad_match,
        exit,
    })
}

fn exit_error() -> String {
    tr("exit must be a number or a list of numbers such as \"0, 100\".").to_owned()
}
