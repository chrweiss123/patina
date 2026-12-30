// SPDX-License-Identifier: GPL-3.0-or-later
//! The format versions of Patina's files, the migration backup and the list of files that
//! docs/formats.md mirrors.
//!
//! Every structured file Patina keeps has a format version: TOML files a top-level
//! `version = N` (plugin settings `format_version = N`, export files `format = N`) right after
//! Patina's header comment, JSON files `"version": N`. A file without the key is read as the
//! version the file kind had before markers existed (`Spec::unmarked`).
//!
//! Files are migrated lazily: when Patina rewrites a file whose version is older than the one it
//! writes, the file is first copied to `<file>.format-<old>.bak` next to it (never overwritten,
//! never deleted by Patina, never followed when it is a link). Readers read every older version
//! (all formats so far are supersets of the older ones); an incompatible change in the future
//! adds an explicit step here (see docs/formats.md, "How a format changes").

use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::config::{self, Line, SaveError, Value};
use crate::i18n::{fill, tr};

/// Every versioned file kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Config,
    Hosts,
    Snippets,
    Layouts,
    Rules,
    Tunnels,
    BroadcastSelections,
    PluginRepos,
    PluginSettings,
    Theme,
    Policy,
    Session,
    HostHistory,
    BroadcastHistory,
    InputHistory,
    Grants,
    Origin,
    PluginKeys,
    RepoState,
    Export,
    EvidenceLog,
    RunMarker,
    Recovery,
    Workspaces,
    Vpn,
    Relays,
    HostInfo,
}

impl Kind {
    /// Every kind, in the order of [`SPECS`].
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the tests go through every kind")
    )]
    pub const ALL: [Kind; 27] = [
        Kind::Config,
        Kind::Hosts,
        Kind::Snippets,
        Kind::Layouts,
        Kind::Rules,
        Kind::Tunnels,
        Kind::BroadcastSelections,
        Kind::PluginRepos,
        Kind::PluginSettings,
        Kind::Theme,
        Kind::Policy,
        Kind::Session,
        Kind::HostHistory,
        Kind::BroadcastHistory,
        Kind::InputHistory,
        Kind::Grants,
        Kind::Origin,
        Kind::PluginKeys,
        Kind::RepoState,
        Kind::Export,
        Kind::EvidenceLog,
        Kind::RunMarker,
        Kind::Recovery,
        Kind::Workspaces,
        Kind::Vpn,
        Kind::Relays,
        Kind::HostInfo,
    ];
}

/// How a file kind is versioned.
#[derive(Debug, PartialEq, Eq)]
pub struct Spec {
    pub kind: Kind,
    /// Shown in notices and docs ("hosts.toml", "plugin-settings/<plugin>.toml").
    pub file: &'static str,
    /// The key that holds the version: "version", "format_version" (plugin settings), "format"
    /// (export files); for evidence logs the number in their first line.
    pub key: &'static str,
    /// The version this Patina writes.
    pub current: u32,
    /// The version a file without the key is read as (0: written before markers existed).
    pub unmarked: u32,
    /// Stable from 1.0 (see docs/formats.md); internal files may change in any release.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "read by the tests against docs/formats.md")
    )]
    pub stable: bool,
    /// A migration backup is written before an older file is rewritten (false: caches and
    /// files Patina never rewrites).
    pub backup: bool,
}

/// One entry per [`Kind`], in the order of [`Kind::ALL`]. docs/formats.md lists the same files.
pub const SPECS: &[Spec] = &[
    spec_of(Kind::Config, "config.toml", "version", 1, 1, true, true),
    spec_of(Kind::Hosts, "hosts.toml", "version", 1, 0, true, true),
    spec_of(Kind::Snippets, "snippets.toml", "version", 1, 0, true, true),
    spec_of(Kind::Layouts, "layouts.toml", "version", 1, 0, true, true),
    spec_of(Kind::Rules, "rules.toml", "version", 1, 0, true, true),
    spec_of(Kind::Tunnels, "tunnels.toml", "version", 1, 0, true, true),
    spec_of(
        Kind::BroadcastSelections,
        "broadcast-selections.json",
        "version",
        1,
        1,
        true,
        true,
    ),
    spec_of(
        Kind::PluginRepos,
        "plugin-repos.toml",
        "version",
        1,
        0,
        true,
        true,
    ),
    spec_of(
        Kind::PluginSettings,
        "plugin-settings/<plugin>.toml",
        "format_version",
        1,
        0,
        true,
        true,
    ),
    spec_of(
        Kind::Theme,
        "themes/<name>.toml",
        "version",
        1,
        1,
        true,
        false,
    ),
    spec_of(
        Kind::Policy,
        "/etc/patina/policy.toml",
        "version",
        1,
        1,
        true,
        false,
    ),
    spec_of(Kind::Session, "session.json", "version", 1, 1, false, false),
    spec_of(
        Kind::HostHistory,
        "host-history.json",
        "version",
        1,
        1,
        false,
        false,
    ),
    spec_of(
        Kind::BroadcastHistory,
        "broadcast-history.json",
        "version",
        1,
        1,
        false,
        false,
    ),
    spec_of(
        Kind::InputHistory,
        "input-history.json",
        "version",
        1,
        1,
        false,
        false,
    ),
    spec_of(
        Kind::Grants,
        "plugins/<plugin>/grants.toml",
        "version",
        1,
        0,
        false,
        true,
    ),
    spec_of(
        Kind::Origin,
        "plugins/<plugin>/origin.toml",
        "version",
        1,
        0,
        false,
        true,
    ),
    spec_of(
        Kind::PluginKeys,
        "plugin-keys.toml",
        "version",
        1,
        0,
        false,
        true,
    ),
    spec_of(
        Kind::RepoState,
        "repos/<id>/state.toml",
        "version",
        1,
        0,
        false,
        false,
    ),
    spec_of(
        Kind::Export,
        "<name>.patina-export",
        "format",
        5,
        3,
        true,
        false,
    ),
    spec_of(
        Kind::EvidenceLog,
        "<label>-<time>.log",
        "# Patina evidence log",
        1,
        1,
        true,
        false,
    ),
    // The run marker of the session owner (first line `patina-running 1`, see recovery.rs).
    spec_of(
        Kind::RunMarker,
        "running",
        "patina-running",
        1,
        1,
        false,
        false,
    ),
    // The crash recovery snapshot: the session format, written while restoring is off.
    spec_of(
        Kind::Recovery,
        "recovery.json",
        "version",
        1,
        1,
        false,
        false,
    ), // Workspaces (2.0.0): new with a version line, so a file without one is version 1.
    spec_of(
        Kind::Workspaces,
        "workspaces.toml",
        "version",
        1,
        1,
        true,
        true,
    ),
    // The WireGuard profiles of the pane VPN (2.0.0), new with a version line.
    spec_of(Kind::Vpn, "vpn.toml", "version", 1, 1, true, true),
    // The relays and paths of remote access (2.0.0), new with a version line.
    spec_of(Kind::Relays, "relays.toml", "version", 1, 1, true, true),
    // Host notes and documentation links (2.1.0), new with a version line.
    spec_of(
        Kind::HostInfo,
        "host-info.toml",
        "version",
        1,
        1,
        true,
        true,
    ),
];

const fn spec_of(
    kind: Kind,
    file: &'static str,
    key: &'static str,
    current: u32,
    unmarked: u32,
    stable: bool,
    backup: bool,
) -> Spec {
    Spec {
        kind,
        file,
        key,
        current,
        unmarked,
        stable,
        backup,
    }
}

/// The spec of `kind`.
pub fn spec(kind: Kind) -> &'static Spec {
    SPECS
        .iter()
        .find(|spec| spec.kind == kind)
        .unwrap_or(&SPECS[0])
}

/// What a version value read from a file means.
#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    /// A version this Patina reads (1 to the current one).
    Ok(
        #[cfg_attr(
            not(test),
            allow(dead_code, reason = "the readers need no more than Ok")
        )]
        u32,
    ),
    /// Written by a newer Patina: what this version does not know is ignored.
    Newer(i64),
    /// Not a version (0, negative): counted like an unknown key.
    Invalid,
}

/// `value` of the version key of a `kind` file, checked.
pub fn check(kind: Kind, value: i64) -> Check {
    let current = i64::from(spec(kind).current);
    match value {
        value if value > current => Check::Newer(value),
        value if value >= 1 => Check::Ok(u32::try_from(value).unwrap_or(0)),
        _ => Check::Invalid,
    }
}

/// The version of a TOML text of `kind`: the first top-level `<key> = <int>` before any table;
/// `spec.unmarked` when there is none; `None` when the key holds something that is no integer.
/// A key inside a table or after the first table is not the version.
pub fn toml_version(kind: Kind, text: &str) -> Option<i64> {
    let spec = spec(kind);
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for line in text.lines() {
        match config::parse_line(line) {
            Some(Line::Table(_) | Line::TableArray(_)) => break,
            None if config::is_header_line(line) => break,
            Some(Line::Pair(key, value)) if key == spec.key => {
                return match value {
                    Value::Int(number) => Some(number),
                    _ => None,
                };
            }
            Some(Line::ArrayStart(key, _)) if key == spec.key => return None,
            _ => {}
        }
    }
    Some(i64::from(spec.unmarked))
}

/// The version of a JSON text of `kind`: its top-level `"version"`; `spec.unmarked` when the
/// object has none; `None` when the text is no JSON object or the version is no integer.
pub fn json_version(kind: Kind, text: &str) -> Option<i64> {
    let spec = spec(kind);
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    match value.as_object()?.get(spec.key) {
        None => Some(i64::from(spec.unmarked)),
        Some(version) => version.as_i64(),
    }
}

/// The version of the file text of `kind` (TOML or JSON by the file name of the kind).
pub fn version_of(kind: Kind, text: &str) -> Option<i64> {
    if spec(kind).file.ends_with(".json") {
        json_version(kind, text)
    } else {
        toml_version(kind, text)
    }
}

/// The version to migrate from when Patina rewrites a `kind` file holding `text`: `Some(old)`
/// when the file has an older format of its kind (from the unmarked one up) and its kind is
/// backed up before a format change; `None` for a current, newer or unusable version (the
/// readers count those).
pub fn needs_migration(kind: Kind, text: &str) -> Option<u32> {
    let spec = spec(kind);
    if !spec.backup {
        return None;
    }
    let version = version_of(kind, text)?;
    let old = u32::try_from(version).ok()?;
    (spec.unmarked..spec.current).contains(&old).then_some(old)
}

/// The most migration backups of one file and format (`.format-<old>.bak`, `-2` … `-9`).
pub const MAX_MIGRATION_BACKUPS: u32 = 9;

/// `<dir>/<name>.format-<old>.bak` for `n` = 1, `<dir>/<name>.format-<old>-<n>.bak` after it.
pub fn migration_backup_path(path: &Path, old: u32, n: u32) -> PathBuf {
    let mut name = path
        .file_name()
        .map_or_else(|| "patina".into(), std::ffi::OsStr::to_os_string);
    if n <= 1 {
        name.push(format!(".format-{old}.bak"));
    } else {
        name.push(format!(".format-{old}-{n}.bak"));
    }
    path.with_file_name(name)
}

/// Copies the file at `path` (its bytes `old_text`, already read bounded) to its migration
/// backup: the first free name of `migration_backup_path(path, old, 1..=9)`, as a new file (mode
/// 600, never an existing file or a link). A name that already holds the same bytes as a regular
/// file is reused (a second save after a failed one). All nine names taken by something else:
/// `Err(SaveError::MigrationBackupsFull)`, and nothing is written.
pub fn migration_backup(path: &Path, old: u32, old_text: &[u8]) -> Result<PathBuf, SaveError> {
    for n in 1..=MAX_MIGRATION_BACKUPS {
        let backup = migration_backup_path(path, old, n);
        match config::write_new(&backup, old_text) {
            Ok(()) => return Ok(backup),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                if holds(&backup, old_text) {
                    return Ok(backup);
                }
            }
            Err(err) => return Err(SaveError::Io(err)),
        }
    }
    Err(SaveError::MigrationBackupsFull)
}

/// Copies `bytes` (the content of `path` a rewrite would drop) to a new backup: the first free
/// name of `<file>.bak`, `<file>.bak.2` … `<file>.bak.9`, as a new file (mode 600, never an
/// existing file or a link), so no older backup is ever overwritten. A name that already holds
/// the same bytes is reused. All names taken: the error with the last name, nothing written.
pub fn lossy_backup(path: &Path, bytes: &[u8]) -> Result<PathBuf, (PathBuf, io::Error)> {
    let mut name = path
        .file_name()
        .map_or_else(|| "patina".into(), std::ffi::OsStr::to_os_string);
    name.push(".bak");
    let first = path.with_file_name(&name);
    for n in 1..=MAX_MIGRATION_BACKUPS {
        let backup = if n == 1 {
            first.clone()
        } else {
            let mut numbered = name.clone();
            numbered.push(format!(".{n}"));
            path.with_file_name(numbered)
        };
        match config::write_new(&backup, bytes) {
            Ok(()) => return Ok(backup),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                if holds(&backup, bytes) {
                    return Ok(backup);
                }
                if n == MAX_MIGRATION_BACKUPS {
                    return Err((backup, err));
                }
            }
            Err(err) => return Err((backup, err)),
        }
    }
    unreachable!("the loop returns at its last name")
}

/// Whether `path` is a regular file (not a link, never followed) with exactly `bytes`.
fn holds(path: &Path, bytes: &[u8]) -> bool {
    read_regular(path, bytes.len() as u64).is_some_and(|found| found == bytes)
}

/// The bytes of the regular file at `path` (never through a link, never waiting for a FIFO) if
/// it has at most `limit` of them.
fn read_regular(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | crate::logging::NO_FOLLOW)
        .open(path)
        .ok()?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

/// Before Patina rewrites a `kind` file at `path` with a plain atomic write (the plugin files,
/// which have no notices): a file of an older format is copied to its migration backup first,
/// a file whose format this version does not know (newer, unreadable or no UTF-8 text) to
/// `<file>.bak` (see `keep_unknown_format`), each with a line in the log. A missing file, a
/// link, anything over `limit` bytes and a kind without backups need none (the rewrite replaces
/// it as before). When the backup cannot be written, the rewrite must not happen.
pub fn backup_before_rewrite(path: &Path, kind: Kind, limit: u64) -> io::Result<()> {
    if !spec(kind).backup {
        return Ok(());
    }
    let Some(bytes) = read_regular(path, limit) else {
        return Ok(());
    };
    let text = std::str::from_utf8(&bytes).ok();
    if !text.is_some_and(|text| known_version(kind, text)) {
        return keep_unknown_format(path, kind, &bytes);
    }
    let Some(old) = text.and_then(|text| needs_migration(kind, text)) else {
        return Ok(());
    };
    match migration_backup(path, old, &bytes) {
        Ok(_) => {
            log::info!("{}", migrated_log(kind, old));
            Ok(())
        }
        Err(SaveError::Io(err)) => Err(err),
        Err(SaveError::BackupInUse(_) | SaveError::MigrationBackupsFull) => {
            Err(io::Error::other(backups_full_reason()))
        }
    }
}

/// Why a file was not saved when all its migration backup names are taken (translated).
pub fn backups_full_reason() -> &'static str {
    tr("the backups of the older file format are all taken; delete old .format-*.bak files")
}

/// Whether `text` (a `kind` file) holds a format version this Patina knows: from the unmarked
/// one up to the current one. A newer, negative or non-integer version is not known.
fn known_version(kind: Kind, text: &str) -> bool {
    let spec = spec(kind);
    version_of(kind, text).is_some_and(|version| {
        (i64::from(spec.unmarked)..=i64::from(spec.current)).contains(&version)
    })
}

/// Copies a `kind` file whose format this Patina does not know (`bytes`, from a newer Patina or
/// unreadable) to `<file>.bak` before a plain rewrite drops what this version does not read: a
/// new file (mode 600, never through a link). A `.bak` that already holds the same bytes is
/// reused; one with other bytes is never overwritten: the rewrite is refused until it is moved
/// away.
fn keep_unknown_format(path: &Path, kind: Kind, bytes: &[u8]) -> io::Result<()> {
    let backup = config::backup_path(path);
    let file = spec(kind).file;
    match config::write_new(&backup, bytes) {
        Ok(()) => {
            log::info!("{file}: format unknown to this version, backup written");
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists && holds(&backup, bytes) => {
            log::info!("{file}: format unknown to this version, backup already there");
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            log::warn!("{file}: format unknown to this version, an earlier backup is in the way");
            Err(io::Error::other(fill(
                tr("the file has a format this Patina version does not know, and {path} already holds an earlier backup; move the backup away"),
                &[("path", &backup.display().to_string())],
            )))
        }
        Err(err) => Err(err),
    }
}

/// `header` (Patina's comment lines, each ending with a line break) followed by the version line
/// of `kind`: the start of every TOML file Patina writes.
pub fn header_with_version(header: &str, kind: Kind) -> String {
    let spec = spec(kind);
    format!("{header}{} = {}\n", spec.key, spec.current)
}

/// The notice for a `kind` file written by a newer Patina (translated).
pub fn newer_notice(kind: Kind, version: i64) -> String {
    fill(
        tr("{file} is from a newer Patina (format {version}); what this version does not know is ignored."),
        &[("file", spec(kind).file), ("version", &version.to_string())],
    )
}

/// The notice after a `kind` file was migrated and its old form kept at `backup` (translated).
pub fn migrated_notice(kind: Kind, backup: &Path) -> String {
    fill(
        tr("{file} now uses the file format of this Patina version; the previous file was kept as {path}."),
        &[
            ("file", spec(kind).file),
            ("path", &backup.display().to_string()),
        ],
    )
}

/// The log line after a migration: the generic file name and the versions, never a path or a
/// plugin name.
pub fn migrated_log(kind: Kind, old: u32) -> String {
    let spec = spec(kind);
    format!(
        "{}: format {old} → {}, backup written",
        spec.file, spec.current
    )
}

#[cfg(test)]
#[path = "formats_fixtures.rs"]
mod fixtures;

#[cfg(test)]
#[path = "upgrade_fixtures.rs"]
mod upgrade;

#[cfg(test)]
#[path = "upgrade_fixtures_230.rs"]
mod upgrade_230;

#[cfg(test)]
#[path = "upgrade_fixtures_240.rs"]
mod upgrade_240;

#[cfg(test)]
#[path = "upgrade_fixtures_250.rs"]
mod upgrade_250;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn every_kind_has_one_spec_in_order() {
        assert_eq!(SPECS.len(), Kind::ALL.len());
        for (index, kind) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(SPECS[index].kind, kind);
            assert_eq!(spec(kind).kind, kind);
            assert!(spec(kind).unmarked <= spec(kind).current, "{kind:?}");
            assert!(spec(kind).current >= 1, "{kind:?}");
        }
        let mut files: Vec<&str> = SPECS.iter().map(|spec| spec.file).collect();
        files.sort_unstable();
        files.dedup();
        assert_eq!(files.len(), SPECS.len(), "a file name twice");
        // Only files that existed before markers were introduced have an unmarked form 0.
        for kind in [
            Kind::Hosts,
            Kind::Snippets,
            Kind::Layouts,
            Kind::Rules,
            Kind::Tunnels,
            Kind::PluginRepos,
            Kind::PluginSettings,
            Kind::Grants,
            Kind::Origin,
            Kind::PluginKeys,
            Kind::RepoState,
        ] {
            assert_eq!(spec(kind).unmarked, 0, "{kind:?}");
        }
        assert_eq!(spec(Kind::Export).current, 5);
        assert_eq!(spec(Kind::PluginSettings).key, "format_version");
        assert!(!spec(Kind::RepoState).backup);
        assert!(!spec(Kind::Session).stable);
        assert!(!spec(Kind::RunMarker).stable && !spec(Kind::RunMarker).backup);
        assert!(!spec(Kind::Recovery).stable && !spec(Kind::Recovery).backup);
    }

    #[test]
    fn versions_are_checked() {
        assert_eq!(check(Kind::Hosts, 1), Check::Ok(1));
        assert_eq!(check(Kind::Hosts, 2), Check::Newer(2));
        assert_eq!(check(Kind::Hosts, i64::MAX), Check::Newer(i64::MAX));
        assert_eq!(check(Kind::Hosts, 0), Check::Invalid);
        assert_eq!(check(Kind::Hosts, -1), Check::Invalid);
        assert_eq!(check(Kind::Hosts, i64::MIN), Check::Invalid);
        assert_eq!(check(Kind::Export, 5), Check::Ok(5));
        assert_eq!(check(Kind::Export, 6), Check::Newer(6));
    }

    #[test]
    fn the_toml_version_is_the_first_top_level_key() {
        let hosts = Kind::Hosts;
        assert_eq!(toml_version(hosts, ""), Some(0));
        assert_eq!(
            toml_version(hosts, "# Patina\nversion = 1\n[[list]]\n"),
            Some(1)
        );
        assert_eq!(toml_version(hosts, "\u{feff}version = 7 # x\n"), Some(7));
        assert_eq!(toml_version(hosts, "version = -2\n"), Some(-2));
        // Not an integer: no usable version.
        assert_eq!(toml_version(hosts, "version = \"1\"\n"), None);
        assert_eq!(toml_version(hosts, "version = 1.5\n"), None);
        assert_eq!(toml_version(hosts, "version = [\"1\"]\n"), None);
        // A version inside a table or after one is not the file's.
        assert_eq!(toml_version(hosts, "[[list]]\nversion = 2\n"), Some(0));
        assert_eq!(toml_version(hosts, "[odd\nversion = 2\n"), Some(0));
        assert_eq!(toml_version(hosts, "[notes]\nversion = 2\n"), Some(0));
        // Broken lines before it are skipped; other keys too.
        assert_eq!(
            toml_version(hosts, "what\nother = 1\nversion = 1\n"),
            Some(1)
        );
        // The key of the kind.
        assert_eq!(toml_version(Kind::PluginSettings, "version = 1\n"), Some(0));
        assert_eq!(
            toml_version(Kind::PluginSettings, "format_version = 1\nversion = 5\n"),
            Some(1)
        );
        assert_eq!(toml_version(Kind::Config, "[general]\n"), Some(1));
    }

    #[test]
    fn the_json_version_is_the_top_level_field() {
        let kind = Kind::BroadcastSelections;
        assert_eq!(json_version(kind, "{\"version\": 1, \"x\": []}"), Some(1));
        assert_eq!(json_version(kind, "{\"version\": 9}"), Some(9));
        assert_eq!(json_version(kind, "{}"), Some(1));
        assert_eq!(json_version(kind, "{\"version\": \"1\"}"), None);
        assert_eq!(json_version(kind, "[1]"), None);
        assert_eq!(json_version(kind, "{"), None);
        assert_eq!(version_of(kind, "{\"version\": 1}"), Some(1));
        assert_eq!(version_of(Kind::Rules, "version = 1\n"), Some(1));
    }

    #[test]
    fn only_older_files_of_backed_up_kinds_migrate() {
        assert_eq!(needs_migration(Kind::Hosts, "[[list]]\n"), Some(0));
        assert_eq!(needs_migration(Kind::Hosts, "version = 1\n"), None);
        assert_eq!(needs_migration(Kind::Hosts, "version = 2\n"), None);
        assert_eq!(needs_migration(Kind::Hosts, "version = 0\n"), Some(0));
        assert_eq!(needs_migration(Kind::Hosts, "version = -1\n"), None);
        assert_eq!(needs_migration(Kind::Hosts, "version = \"x\"\n"), None);
        // config.toml without the line is format 1; caches are never backed up.
        assert_eq!(needs_migration(Kind::Config, "[general]\n"), None);
        assert_eq!(needs_migration(Kind::Config, "version = 0\n"), None);
        assert_eq!(needs_migration(Kind::RepoState, "blocked = 1\n"), None);
        assert_eq!(needs_migration(Kind::BroadcastSelections, "{}"), None);
    }

    #[test]
    fn the_header_ends_with_the_version_line() {
        assert_eq!(
            header_with_version("# a\n# b\n", Kind::Tunnels),
            "# a\n# b\nversion = 1\n"
        );
        assert_eq!(
            header_with_version("", Kind::PluginSettings),
            "format_version = 1\n"
        );
    }

    pub(super) fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn migration_backup_names() {
        let temp = TempDir::new();
        let file = temp.0.join("hosts.toml");
        fs::write(&file, "old").unwrap();
        assert_eq!(
            migration_backup_path(&file, 0, 1),
            temp.0.join("hosts.toml.format-0.bak")
        );
        assert_eq!(
            migration_backup_path(&file, 3, 2),
            temp.0.join("hosts.toml.format-3-2.bak")
        );
        // The first backup, private.
        let first = migration_backup(&file, 0, b"old").unwrap();
        assert_eq!(first, temp.0.join("hosts.toml.format-0.bak"));
        assert_eq!(fs::read(&first).unwrap(), b"old");
        assert_eq!(mode(&first), 0o600);
        // The same bytes again: the name is reused, nothing new.
        assert_eq!(migration_backup(&file, 0, b"old").unwrap(), first);
        assert!(!migration_backup_path(&file, 0, 2).exists());
        // Other bytes: the next name; the first backup stays.
        let second = migration_backup(&file, 0, b"other").unwrap();
        assert_eq!(second, migration_backup_path(&file, 0, 2));
        assert_eq!(fs::read(&first).unwrap(), b"old");
        // A link at a name counts as taken and is never followed or written through.
        let target = temp.0.join("target");
        fs::write(&target, "third").unwrap();
        std::os::unix::fs::symlink(&target, migration_backup_path(&file, 0, 3)).unwrap();
        let fourth = migration_backup(&file, 0, b"third").unwrap();
        assert_eq!(fourth, migration_backup_path(&file, 0, 4));
        assert_eq!(fs::read(&target).unwrap(), b"third");
        // A dangling link and a folder count as taken too.
        std::os::unix::fs::symlink(temp.0.join("nowhere"), migration_backup_path(&file, 0, 5))
            .unwrap();
        fs::create_dir(migration_backup_path(&file, 0, 6)).unwrap();
        assert_eq!(
            migration_backup(&file, 0, b"fifth").unwrap(),
            migration_backup_path(&file, 0, 7)
        );
        assert!(!temp.0.join("nowhere").exists());
        // All nine taken by other content: refused, nothing written.
        migration_backup(&file, 0, b"8").unwrap();
        migration_backup(&file, 0, b"9").unwrap();
        match migration_backup(&file, 0, b"ten") {
            Err(SaveError::MigrationBackupsFull) => {}
            other => panic!("{other:?}"),
        }
        assert!(!migration_backup_path(&file, 0, 10).exists());
        // Earlier content is still found and reused.
        assert_eq!(migration_backup(&file, 0, b"other").unwrap(), second);
    }

    #[test]
    fn notices_name_the_file() {
        let newer = newer_notice(Kind::Tunnels, 4);
        assert!(newer.contains("tunnels.toml"), "{newer}");
        assert!(newer.contains('4'), "{newer}");
        let migrated = migrated_notice(Kind::Rules, Path::new("/x/rules.toml.format-0.bak"));
        assert!(migrated.contains("rules.toml now uses"), "{migrated}");
        assert!(
            migrated.contains("/x/rules.toml.format-0.bak"),
            "{migrated}"
        );
        let log = migrated_log(Kind::PluginSettings, 0);
        assert_eq!(
            log,
            "plugin-settings/<plugin>.toml: format 0 → 1, backup written"
        );
    }

    /// Saves `old` (the whole file) through the real `save` of its kind and reads the result.
    pub(super) fn save_side_file(kind: Kind, path: &Path, old: &str) -> (Option<String>, String) {
        let mut backups = config::Backups::default();
        let notice = match kind {
            Kind::Snippets => {
                let parsed = crate::snippets::parse(old);
                let saved = crate::snippets::save(path, &parsed.snippets, &mut backups).unwrap();
                saved.notice(config::SavedFile::Snippets)
            }
            Kind::Layouts => {
                let parsed = crate::layouts::parse(old);
                let (saved, _) = crate::layouts::save(path, &parsed.layouts, &mut backups).unwrap();
                saved.notice(config::SavedFile::Layouts)
            }
            Kind::Rules => {
                let parsed = crate::rules::file::parse(old);
                let saved = crate::rules::file::save(path, &parsed.rules, &mut backups).unwrap();
                saved.notice(config::SavedFile::Rules)
            }
            Kind::Tunnels => {
                let parsed = crate::tunnels::file::parse(old);
                let saved = crate::tunnels::file::save(path, &parsed.set, &mut backups).unwrap();
                saved.notice(config::SavedFile::Tunnels)
            }
            Kind::Hosts => {
                let file = crate::hosts::lists::parse_file(old).unwrap();
                crate::hosts::lists::save(path, &crate::hosts::lists::kept(file)).unwrap()
            }
            other => panic!("{other:?}"),
        };
        (notice, fs::read_to_string(path).unwrap())
    }

    /// One small file of each side file kind as 0.13 wrote it (no version line).
    const UNMARKED: [(Kind, &str); 5] = [
        (
            Kind::Hosts,
            "# Patina host lists. Written by Patina; comments are not kept.\n\n[[list]]\n\
             name = \"DNS\"\nuser = \"root\"\nhosts = [\n    \"dns1\",\n]\n",
        ),
        (
            Kind::Snippets,
            "[[snippet]]\nname = \"Disk\"\ntext = \"df -h {{dir}}\"\nenter = false\n",
        ),
        (
            Kind::Layouts,
            "[[layout]]\nname = \"Work\"\n[[layout.tab]]\nsplit = \"pane\"\n[[layout.tab.pane]]\n\
             cwd = \"/srv\"\n",
        ),
        (
            Kind::Rules,
            "[automatic]\nenabled = false\nallow = []\n\n[[rule]]\nname = \"Disk\"\nenabled = true\n\
             trigger = \"output\"\npattern = \"full\"\naction = \"notice\"\nmessage = \"m\"\n",
        ),
        (
            Kind::Tunnels,
            "[[tunnel]]\nname = \"db\"\nkind = \"local\"\nhost = \"h\"\nlisten = 5432\n\
             target = \"db\"\ntarget_port = 5432\n",
        ),
    ];

    #[test]
    fn unmarked_side_files_migrate_once_with_a_backup() {
        for (kind, old) in UNMARKED {
            let temp = TempDir::new();
            let path = temp.0.join(spec(kind).file);
            fs::write(&path, old).unwrap();
            assert_eq!(needs_migration(kind, old), Some(0), "{kind:?}");
            let (notice, text) = save_side_file(kind, &path, old);
            let backup = migration_backup_path(&path, 0, 1);
            assert_eq!(fs::read_to_string(&backup).unwrap(), old, "{kind:?}");
            assert_eq!(mode(&backup), 0o600, "{kind:?}");
            assert_eq!(
                notice,
                Some(migrated_notice(kind, &backup)),
                "{kind:?}: one notice"
            );
            // The new file starts with the header and the version line and holds the same.
            assert_eq!(toml_version(kind, &text), Some(1), "{kind:?}: {text}");
            assert!(text.starts_with('#'), "{kind:?}: {text}");
            assert!(text.contains("\nversion = 1\n"), "{kind:?}: {text}");
            assert_eq!(needs_migration(kind, &text), None, "{kind:?}");
            // The second save writes no second backup and says nothing.
            let (notice, again) = save_side_file(kind, &path, &text);
            assert_eq!(notice, None, "{kind:?}");
            assert_eq!(again, text, "{kind:?}");
            assert!(!migration_backup_path(&path, 0, 2).exists(), "{kind:?}");
            assert!(!config::backup_path(&path).exists(), "{kind:?}");
        }
    }

    #[test]
    fn newer_side_files_are_reported_and_backed_up() {
        for (kind, old) in UNMARKED {
            let newer = format!("version = 2\n{old}");
            let notices = match kind {
                Kind::Snippets => crate::snippets::parse(&newer).notices(),
                Kind::Layouts => crate::layouts::parse(&newer).notices(),
                Kind::Rules => crate::rules::file::parse(&newer).notices(),
                Kind::Tunnels => crate::tunnels::file::parse(&newer).notices(),
                // The host lists have no notices when they are read: Settings → Hosts says it.
                Kind::Hosts => crate::hosts::lists::newer_notice(&newer)
                    .into_iter()
                    .collect(),
                other => panic!("{other:?}"),
            };
            assert_eq!(notices, [newer_notice(kind, 2)], "{kind:?}");
            assert_eq!(needs_migration(kind, &newer), None, "{kind:?}");
            let temp = TempDir::new();
            let path = temp.0.join(spec(kind).file);
            fs::write(&path, &newer).unwrap();
            let (notice, text) = save_side_file(kind, &path, &newer);
            let backup = config::backup_path(&path);
            assert_eq!(fs::read_to_string(&backup).unwrap(), newer, "{kind:?}");
            assert!(
                notice.is_some_and(|notice| notice.contains(&backup.display().to_string())),
                "{kind:?}"
            );
            assert_eq!(toml_version(kind, &text), Some(1), "{kind:?}");
            assert!(!migration_backup_path(&path, 0, 1).exists(), "{kind:?}");
        }
        // A version that is none, or a second version line, counts as an unknown key.
        for text in [
            "version = 0\n",
            "version = \"1\"\n",
            "version = 1\nversion = 1\n",
        ] {
            assert!(crate::snippets::parse(text).lossy(), "{text:?}");
            assert!(crate::rules::file::parse(text).lossy(), "{text:?}");
            assert!(crate::tunnels::file::parse(text).lossy(), "{text:?}");
            assert!(crate::layouts::parse(text).lossy(), "{text:?}");
        }
        assert!(!crate::snippets::parse("version = 1\n").lossy());
        // A version line inside an entry is not the file's.
        let inside = "[[snippet]]\nname = \"a\"\ntext = \"b\"\nversion = 1\n";
        assert!(crate::snippets::parse(inside).lossy());
        assert_eq!(needs_migration(Kind::Snippets, inside), Some(0));
    }

    #[test]
    fn colour_schemes_may_have_a_version() {
        let parsed = crate::themefile::parse("v", "name = \"V\"\nversion = 1\n");
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        let parsed = crate::themefile::parse("v", "name = \"V\"\nversion = 3\n");
        assert_eq!(parsed.problems, [crate::themefile::Kind::Newer(3)]);
        assert!(parsed.def.is_some(), "a newer file is still used");
        for bad in ["version = 0", "version = \"1\""] {
            let parsed = crate::themefile::parse("v", &format!("name = \"V\"\n{bad}\n"));
            assert_eq!(
                parsed.problems,
                [crate::themefile::Kind::WrongType("version".into())],
                "{bad}"
            );
        }
    }

    #[test]
    fn config_files_never_migrate() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        for old in ["", "[general]\nlanguage = \"de\"\n", "version = 0\n"] {
            fs::write(&path, old).unwrap();
            let settings = config::parse(old).settings;
            let saved = config::save(&path, &settings, &mut config::Backups::default()).unwrap();
            assert_eq!(saved, config::Saved::Written, "{old:?}");
        }
        assert!(!migration_backup_path(&path, 0, 1).exists());
        assert!(!migration_backup_path(&path, 1, 1).exists());
    }

    #[test]
    fn plugin_files_are_written_with_their_version() {
        use crate::plugin::{install, repo, settings, trust};
        let repos = repo::serialize_repo_file(&repo::RepoFile::default());
        assert_eq!(repo::parse_repo_file(&repos), repo::RepoFile::default());
        let values = settings::serialize_values("demo", &settings::Values::default());
        for (kind, text) in [
            (Kind::PluginRepos, repos),
            (Kind::PluginSettings, values),
            (
                Kind::Grants,
                install::serialize_grants(&install::Grants::default()),
            ),
            (Kind::Origin, install::Origin::Import.serialize()),
            (
                Kind::PluginKeys,
                trust::serialize(&trust::KeyStore::default()),
            ),
        ] {
            assert!(text.starts_with('#'), "{kind:?}: {text}");
            assert_eq!(toml_version(kind, &text), Some(1), "{kind:?}: {text}");
            assert_eq!(needs_migration(kind, &text), None, "{kind:?}");
        }
        assert_eq!(
            install::Origin::parse(&install::Origin::Import.serialize()),
            install::Origin::Import
        );
    }

    #[test]
    fn plugin_files_are_backed_up_before_their_first_rewrite() {
        let temp = TempDir::new();
        let path = temp.0.join("demo.toml");
        let old = "# Settings of the plugin \"demo\" (Patina, Settings → Plugins).\ncount = 3\n";
        fs::write(&path, old).unwrap();
        backup_before_rewrite(&path, Kind::PluginSettings, 1024).unwrap();
        let backup = migration_backup_path(&path, 0, 1);
        assert_eq!(fs::read_to_string(&backup).unwrap(), old);
        assert_eq!(mode(&backup), 0o600);
        // Again (a rewrite that failed after the backup): the same backup, no second one.
        backup_before_rewrite(&path, Kind::PluginSettings, 1024).unwrap();
        assert!(!migration_backup_path(&path, 0, 2).exists());
        // A current file, a file over the limit, a missing file and a link need none.
        fs::write(&path, "format_version = 1\ncount = 4\n").unwrap();
        backup_before_rewrite(&path, Kind::PluginSettings, 1024).unwrap();
        fs::write(&path, "count = 5\n").unwrap();
        backup_before_rewrite(&path, Kind::PluginSettings, 4).unwrap();
        fs::remove_file(&path).unwrap();
        backup_before_rewrite(&path, Kind::PluginSettings, 1024).unwrap();
        let target = temp.0.join("elsewhere.toml");
        fs::write(&target, "count = 6\n").unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        backup_before_rewrite(&path, Kind::PluginSettings, 1024).unwrap();
        assert!(!migration_backup_path(&path, 0, 2).exists());
        assert!(!migration_backup_path(&path, 1, 1).exists());
        // The repository cache is never backed up.
        let state = temp.0.join("state.toml");
        fs::write(&state, "fetched = 1\n").unwrap();
        backup_before_rewrite(&state, Kind::RepoState, 1024).unwrap();
        assert!(!migration_backup_path(&state, 0, 1).exists());
        // All names taken: the rewrite is refused.
        let keys = temp.0.join("plugin-keys.toml");
        fs::write(&keys, "[[key]]\n").unwrap();
        for n in 1..=MAX_MIGRATION_BACKUPS {
            fs::write(migration_backup_path(&keys, 0, n), format!("{n}")).unwrap();
        }
        assert!(backup_before_rewrite(&keys, Kind::PluginKeys, 1024).is_err());
    }

    #[test]
    fn plugin_files_of_an_unknown_format_are_backed_up_before_a_rewrite() {
        let temp = TempDir::new();
        let repos = "# Plugin repositories (Patina).\nversion = 2\n\n[[repo]]\nid = \"team\"\n\
                     name = \"Team\"\nmirror = \"https://mirror.example.org\"\n";
        let values = "# Settings of the plugin \"demo\" (Patina, Settings → Plugins).\n\
                      format_version = 2\ncount = 3\n";
        for (kind, name, text) in [
            (Kind::PluginRepos, "plugin-repos.toml", repos),
            (Kind::PluginSettings, "demo.toml", values),
            (
                Kind::PluginKeys,
                "plugin-keys.toml",
                "version = \"x\"\n[[key]]\n",
            ),
            (
                Kind::Grants,
                "grants.toml",
                "version = -1\nenabled = true\n",
            ),
        ] {
            let path = temp.0.join(name);
            fs::write(&path, text).unwrap();
            backup_before_rewrite(&path, kind, 64 * 1024).unwrap();
            let backup = config::backup_path(&path);
            assert_eq!(fs::read_to_string(&backup).unwrap(), text, "{kind:?}");
            assert_eq!(mode(&backup), 0o600, "{kind:?}");
            for old in 0..=2 {
                assert!(!migration_backup_path(&path, old, 1).exists(), "{kind:?}");
            }
            // Again (a rewrite that failed after the backup): the same backup is reused.
            backup_before_rewrite(&path, kind, 64 * 1024).unwrap();
            assert_eq!(fs::read_to_string(&backup).unwrap(), text, "{kind:?}");
        }
        // Another newer file while the backup holds other bytes: refused, both stay.
        let path = temp.0.join("plugin-repos.toml");
        let other = "version = 3\n";
        fs::write(&path, other).unwrap();
        let err = backup_before_rewrite(&path, Kind::PluginRepos, 64 * 1024).unwrap_err();
        assert!(err.to_string().contains("plugin-repos.toml.bak"), "{err}");
        assert!(err.to_string().contains("move the backup away"), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), other);
        assert_eq!(
            fs::read_to_string(config::backup_path(&path)).unwrap(),
            repos
        );
        // A link at the backup name is never followed or written through.
        let link = temp.0.join("origin.toml");
        fs::write(&link, "version = 9\n").unwrap();
        let target = temp.0.join("target");
        fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, config::backup_path(&link)).unwrap();
        assert!(backup_before_rewrite(&link, Kind::Origin, 1024).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        // Bytes that are no UTF-8 text are kept too.
        let binary = temp.0.join("binary.toml");
        fs::write(&binary, b"version = 1\n\xff\xfe\n").unwrap();
        backup_before_rewrite(&binary, Kind::PluginSettings, 1024).unwrap();
        assert_eq!(
            fs::read(config::backup_path(&binary)).unwrap(),
            b"version = 1\n\xff\xfe\n"
        );
        // A current file gets no backup at all; neither does the repository cache.
        let current = temp.0.join("current.toml");
        fs::write(&current, "# Plugin repositories (Patina).\nversion = 1\n").unwrap();
        backup_before_rewrite(&current, Kind::PluginRepos, 1024).unwrap();
        assert!(!config::backup_path(&current).exists());
        assert!(!migration_backup_path(&current, 1, 1).exists());
        let state = temp.0.join("state.toml");
        fs::write(&state, "version = 5\n").unwrap();
        backup_before_rewrite(&state, Kind::RepoState, 1024).unwrap();
        assert!(!config::backup_path(&state).exists());
    }

    #[test]
    fn a_side_file_whose_migration_backups_are_all_taken_says_so() {
        let temp = TempDir::new();
        let path = temp.0.join("snippets.toml");
        let old = UNMARKED[1].1;
        fs::write(&path, old).unwrap();
        for n in 1..=MAX_MIGRATION_BACKUPS {
            fs::write(migration_backup_path(&path, 0, n), format!("earlier {n}")).unwrap();
        }
        let parsed = crate::snippets::parse(old);
        let err = crate::snippets::save(&path, &parsed.snippets, &mut config::Backups::default())
            .unwrap_err();
        assert!(matches!(err, SaveError::MigrationBackupsFull), "{err:?}");
        let notice = err.notice(config::SavedFile::Snippets);
        assert!(
            notice.starts_with("Snippets could not be saved"),
            "{notice}"
        );
        assert!(notice.contains(".format-*.bak"), "{notice}");
        assert!(!notice.contains("could not keep"), "{notice}");
        assert_eq!(err.log_reason(), "the migration backups are all taken");
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
        assert!(!config::backup_path(&path).exists());
        // The host lists say the same.
        let hosts = temp.0.join("hosts.toml");
        let old = UNMARKED[0].1;
        fs::write(&hosts, old).unwrap();
        for n in 1..=MAX_MIGRATION_BACKUPS {
            fs::write(migration_backup_path(&hosts, 0, n), format!("earlier {n}")).unwrap();
        }
        let file = crate::hosts::lists::kept(crate::hosts::lists::parse_file(old).unwrap());
        let err = crate::hosts::lists::save(&hosts, &file).unwrap_err();
        assert!(err.contains(".format-*.bak"), "{err}");
        assert!(!err.contains("could not keep"), "{err}");
        assert_eq!(fs::read_to_string(&hosts).unwrap(), old);
    }

    #[test]
    fn docs_formats_lists_every_kind() {
        let docs = include_str!("../docs/formats.md");
        for spec in SPECS {
            assert!(docs.contains(spec.file), "docs/formats.md: {}", spec.file);
        }
        for heading in [
            "## Format versions",
            "## Backups",
            "## Stable from 1.0",
            "## How a format changes",
            "## Going back to an older version",
        ] {
            assert!(docs.contains(heading), "docs/formats.md: {heading}");
        }
    }
}
