// SPDX-License-Identifier: GPL-3.0-or-later
//! `settings.toml`: the plain values of the core settings, written by `Store::to_toml` (only
//! what differs from the default; keys the schema does not know are kept). It sits beside
//! `config.toml`, which keeps what is not a plain value. The 2.x config file is not read for
//! plain values: they are stripped from its text (`without_plain`).

use super::bridge;
use super::schema::core_schema;
use crate::config::{self, LoadReport, Settings};
use crate::i18n::{fill, tr};
use patina_settings::{Invalid, Issue, IssueKind, Store, MAX_INPUT};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "settings.toml";
/// Most problems of the file shown as notices; the rest is counted.
const MAX_NOTICES: usize = 5;

/// `settings.toml` next to the config file.
pub fn path_beside(config: &Path) -> PathBuf {
    config.with_file_name(FILE_NAME)
}

/// What reading the file gave.
pub enum Read_ {
    Text(String),
    /// Cannot be used at all (a notice says why); the values stay as they are.
    Unusable(String),
}

/// The file's text, `None` when there is no file.
pub fn read(path: &Path) -> Option<Read_> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => return Some(Read_::Unusable(unusable(&e.to_string()))),
    };
    let mut bytes = Vec::new();
    if let Err(e) = file.take(MAX_INPUT as u64 + 1).read_to_end(&mut bytes) {
        return Some(Read_::Unusable(unusable(&e.to_string())));
    }
    if bytes.len() > MAX_INPUT {
        return Some(Read_::Unusable(
            tr("The settings file is too large and was ignored.").to_owned(),
        ));
    }
    Some(match String::from_utf8(bytes) {
        Ok(text) => Read_::Text(text),
        Err(_) => Read_::Unusable(
            tr("The settings file is not valid UTF-8 text and was ignored.").to_owned(),
        ),
    })
}

fn unusable(why: &str) -> String {
    fill(
        tr("The settings file could not be read: {error}"),
        &[("error", why)],
    )
}

/// `report` with the values of the file over it. A value the file has but the schema refuses
/// keeps the value of `current`, so a typo while editing does not reset a setting.
pub fn overlay(mut report: LoadReport, current: &Settings, own: Read_) -> LoadReport {
    let text = match own {
        Read_::Text(text) => text,
        Read_::Unusable(notice) => {
            report.notices.push(notice);
            return report;
        }
    };
    let schema = core_schema();
    let (store, issues) = Store::from_toml(&schema, &text);
    // Nothing but garbage: the settings stay as they are, like a config file nobody can read.
    if !issues.is_empty()
        && issues
            .iter()
            .all(|i| matches!(i.kind, IssueKind::Syntax(_)))
        && store.to_toml().trim().is_empty()
    {
        report.notices.push(
            tr("The settings file could not be understood; the settings stay as they are.")
                .to_owned(),
        );
        return keep_current(report, current);
    }
    let refused: Vec<&str> = issues
        .iter()
        .filter(|i| matches!(i.kind, IssueKind::Invalid(_)))
        .filter_map(|i| i.key.as_deref())
        .collect();
    let kept = bridge::plain_values(current);
    let values: Vec<(&str, &patina_settings::Value)> = schema
        .items()
        .map(|item| {
            let key = item.key.as_str();
            let value = if refused.contains(&key) {
                &kept[key]
            } else {
                store.get(key)
            };
            (key, value)
        })
        .collect();
    report.settings = bridge::apply(&report.settings, values);
    report.notices.extend(notices(&issues));
    report
}

/// `report` with the plain values of `current` (there is no settings file).
pub fn keep_current(mut report: LoadReport, current: &Settings) -> LoadReport {
    let kept = bridge::plain_values(current);
    report.settings = bridge::apply(&report.settings, kept.iter().map(|(k, v)| (k.as_str(), v)));
    report
}

fn notices(issues: &[Issue]) -> Vec<String> {
    // Unknown keys are kept (never lost) but a typo in a table name is worth a notice. The
    // values of plugins (`plugin.<id>.<key>`) belong to the plugin layer.
    let shown: Vec<&Issue> = issues
        .iter()
        .filter(|i| {
            !(matches!(i.kind, IssueKind::UnknownKey)
                && i.key.as_deref().is_some_and(|k| k.starts_with("plugin.")))
        })
        .collect();
    let mut out: Vec<String> = shown
        .iter()
        .take(MAX_NOTICES)
        .map(|i| {
            fill(
                tr("The settings file: {problem}"),
                &[("problem", &i.to_string())],
            )
        })
        .collect();
    if shown.len() > MAX_NOTICES {
        out.push(fill(
            tr("The settings file: {count} more problems."),
            &[("count", &(shown.len() - MAX_NOTICES).to_string())],
        ));
    }
    out
}

/// The text of `settings.toml` for `settings`: the values that differ from the default, and the
/// keys of `previous` (the file as it is) that the schema does not know.
pub fn text_for(settings: &Settings, previous: Option<&str>) -> String {
    let schema = core_schema();
    let mut store =
        previous.map_or_else(|| Store::new(&schema), |t| Store::from_toml(&schema, t).0);
    for (key, value) in bridge::plain_values(settings) {
        // A value the schema refuses cannot come from the settings (the bounds are tested); keep
        // the one in the file then.
        let _ = store.set(&schema, &key, value);
    }
    store.to_toml()
}

/// Whether rewriting the file text `old` drops something of the user's: lines that were not
/// understood, a key twice, a number or choice the schema does not allow (it may come from
/// another version: 3.1 allows less idle time than 3.0) or comments of their own. (Keys the
/// schema does not know are kept; a value of the wrong type needs no backup, as in `config.toml`.)
fn loses(old: &str) -> bool {
    let (store, issues) = Store::from_toml(&core_schema(), old);
    issues.iter().any(|issue| {
        matches!(
            issue.kind,
            IssueKind::Syntax(_)
                | IssueKind::Duplicate
                | IssueKind::TooLarge
                | IssueKind::Invalid(Invalid::OutOfRange { .. } | Invalid::NotAChoice)
        )
    }) || config::has_own_comments(old, &store.to_toml(), &[])
}

/// Writes `settings.toml` beside `config`. A file Patina could not take in (not UTF-8, too large,
/// lines it does not understand, comments of the user's own) is copied to `settings.toml.bak`
/// first, as `config.toml` is (see `config::save_protected`).
pub fn write(
    config: &Path,
    settings: &Settings,
    backups: &mut config::Backups,
) -> Result<config::Saved, config::SaveError> {
    let path = path_beside(config);
    let previous = match read(&path) {
        Some(Read_::Text(t)) => Some(t),
        _ => None,
    };
    let text = text_for(settings, previous.as_deref());
    config::save_protected(
        &path,
        crate::formats::Kind::Config,
        backups,
        MAX_INPUT as u64,
        loses,
        |file| io::Write::write_all(file, text.as_bytes()),
    )
}

/// The config file text without the plain values: they are read from `settings.toml` only. A
/// table that is left without a key is dropped as well.
pub fn without_plain(text: &str) -> String {
    drop_empty_tables(&config::strip_keys(text, bridge::is_plain))
}

fn drop_empty_tables(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut header: Option<&str> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && !t.starts_with("[[") {
            header = Some(line);
        } else if t.is_empty() || t.starts_with('#') {
            if header.is_none() {
                out.push_str(line);
                out.push('\n');
            }
        } else {
            if let Some(h) = header.take() {
                out.push_str(h);
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}
