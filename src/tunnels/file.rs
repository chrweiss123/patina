// SPDX-License-Identifier: GPL-3.0-or-later
//! The file `tunnels.toml` next to the config file: the same small TOML subset as
//! `config.toml`, an array of tables `[[tunnel]]`.
//!
//! Reading never fails and never panics. A tunnel with a problem is kept with every key as it
//! was read (unknown keys and values of the wrong kind too) but cannot start; only tunnels over
//! the limit are dropped (the file is then backed up before it is rewritten). Written with mode
//! 600 into a folder with mode 700, atomically; a link at the path is replaced, never followed.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::config::{self, Line, Value};
use crate::formats::{self, Kind as Format};
use crate::i18n::{fill, tr};

use super::{
    check_set, Kind, Tunnel, TunnelSet, BROKEN_LINE, DEFAULT_BIND, MAX_FILE_BYTES, MAX_TUNNELS,
};
use crate::hosts::printable_max;

/// The most characters of a broken line kept in the file.
const MAX_BROKEN_CHARS: usize = 200;

/// The comment lines at the top of the file as Patina writes it.
const HEADER: &str =
    "# Patina SSH tunnels (Settings → Tunnels). Plain text: do not store secrets here.\n\
# A tunnel starts only when you click Start. ssh reads ~/.ssh/config as usual.\n";

/// `tunnels.toml` next to the config file (`$XDG_CONFIG_HOME/patina/`).
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name("tunnels.toml")
}

/// The result of reading the file text.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub set: TunnelSet,
    /// What could not be used (`entries`: `[[tunnel]]` entries seen; no faults: tunnels with a
    /// problem are kept).
    report: config::FileReport<()>,
}

impl Parsed {
    /// Whether rewriting the file would drop anything it holds.
    pub fn lossy(&self) -> bool {
        self.report.lossy()
    }

    /// The hints for the user (already translated); empty for a clean file.
    pub fn notices(&self) -> Vec<String> {
        let texts = config::ReportTexts {
            syntax: tr(
                "The tunnels file has lines that were not understood; they are ignored ({count}).",
            ),
            unknown: tr(
                "The tunnels file has unknown sections or settings; they are ignored ({count}).",
            ),
            faults: tr(
                "Tunnels ignored because of problems in the tunnels file: {count} ({reasons}).",
            ),
            over_limit: tr("There are more than {count} tunnels; the rest is ignored."),
            max: MAX_TUNNELS,
            kind: Format::Tunnels,
        };
        let mut notices = self.report.notices(&texts, |()| "");
        let blocked = self.blocked();
        if blocked > 0 {
            notices.push(fill(
                tr("Tunnels that cannot start because of problems: {count}. See Settings → Tunnels."),
                &[("count", &blocked.to_string())],
            ));
        }
        notices
    }

    /// A line for the log: counts only, never a name or a host.
    pub fn log_line(&self) -> String {
        format!(
            "{}, {} tunnels with problems",
            self.report.log_line("tunnels"),
            self.blocked()
        )
    }

    /// How many tunnels cannot start because of a problem.
    fn blocked(&self) -> usize {
        self.set
            .list
            .iter()
            .filter(|tunnel| tunnel.problem.is_some())
            .count()
    }
}

/// Where the reader is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    /// Before any header.
    Top,
    Tunnel,
    /// A section Patina does not know: its keys are skipped.
    Skip,
}

/// A tunnel being read and the keys it had so far.
struct Reading {
    tunnel: Tunnel,
    seen: HashSet<String>,
}

/// Reads the text of a tunnels file. Never fails: what cannot be used is counted.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut section = Section::Top;
    let mut reading: Option<Reading> = None;
    let lines: Vec<&str> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        // An array may go on in the next lines; a broken one costs only its own lines.
        let parsed_line = match config::parse_line(line) {
            Some(Line::ArrayStart(key, first)) => {
                match config::scan_array(first, &lines[index..]) {
                    Ok((items, used)) => {
                        index += used;
                        Some(Line::Pair(key, Value::Array(items)))
                    }
                    Err(skip) => {
                        index += skip;
                        None
                    }
                }
            }
            other => other,
        };
        match parsed_line {
            None if config::is_header_line(line) => {
                finish(&mut reading, &mut parsed);
                section = Section::Skip;
                parsed.report.syntax_errors += 1;
            }
            None | Some(Line::ArrayStart(..)) => {
                parsed.report.syntax_errors += 1;
                // A broken line inside a tunnel refuses the whole tunnel (a lost `jump` would
                // go around the jump host): it is kept in `extra`, written back by every save.
                if section == Section::Tunnel {
                    if let Some(reading) = reading.as_mut() {
                        reading.tunnel.extra.push((
                            BROKEN_LINE.to_owned(),
                            Value::Str(printable_max(line.trim(), MAX_BROKEN_CHARS)),
                        ));
                    }
                }
            }
            Some(Line::Blank) => {}
            Some(Line::Table(_)) => {
                finish(&mut reading, &mut parsed);
                section = Section::Skip;
                parsed.report.unknown += 1;
            }
            Some(Line::TableArray(name)) => {
                finish(&mut reading, &mut parsed);
                if name == "tunnel" {
                    section = Section::Tunnel;
                    reading = Some(Reading {
                        tunnel: Tunnel::default(),
                        seen: HashSet::new(),
                    });
                } else {
                    section = Section::Skip;
                    parsed.report.unknown += 1;
                }
            }
            Some(Line::Pair(key, value)) => match section {
                Section::Top if key == "version" => {
                    parsed.report.version(Format::Tunnels, &value);
                }
                Section::Top => parsed.report.unknown += 1,
                Section::Skip => {}
                Section::Tunnel => {
                    if let Some(reading) = reading.as_mut() {
                        tunnel_pair(reading, key, value);
                    }
                }
            },
        }
    }
    finish(&mut reading, &mut parsed);
    check_set(&mut parsed.set);
    parsed
}

/// A port from the file: any value that fits (0 is kept and is a problem of the tunnel).
fn port(number: i64) -> Option<u16> {
    u16::try_from(number).ok()
}

/// One key of a tunnel: into its field, or into `extra` when it is unknown, of the wrong kind
/// or there a second time.
fn tunnel_pair(reading: &mut Reading, key: String, value: Value) {
    let tunnel = &mut reading.tunnel;
    if !reading.seen.insert(key.clone()) {
        tunnel.extra.push((key, value));
        return;
    }
    match (key.as_str(), value) {
        ("name", Value::Str(text)) => tunnel.name = text,
        ("kind", Value::Str(text)) if Kind::from_id(&text).is_some() => {
            tunnel.kind = Kind::from_id(&text).unwrap_or(Kind::Local);
        }
        ("host", Value::Str(text)) => tunnel.host = text,
        ("user", Value::Str(text)) => tunnel.user = Some(text).filter(|user| !user.is_empty()),
        ("ssh_port", Value::Int(number)) if port(number).is_some() => {
            tunnel.ssh_port = port(number);
        }
        ("jump", Value::Array(items)) => tunnel.jump = items,
        ("bind", Value::Str(text)) => tunnel.bind = text,
        ("listen", Value::Int(number)) if port(number).is_some() => {
            tunnel.listen = port(number).unwrap_or(0);
        }
        ("target", Value::Str(text)) => {
            tunnel.target = Some(text).filter(|target| !target.is_empty());
        }
        ("target_port", Value::Int(number)) if port(number).is_some() => {
            tunnel.target_port = port(number);
        }
        (_, value) => tunnel.extra.push((key.clone(), value)),
    }
}

/// Keeps the tunnel that was just read (or counts it over the limit).
fn finish(reading: &mut Option<Reading>, parsed: &mut Parsed) {
    let Some(reading) = reading.take() else {
        return;
    };
    parsed.report.entries += 1;
    if parsed.set.list.len() >= MAX_TUNNELS {
        parsed.report.over_limit += 1;
        return;
    }
    parsed.set.list.push(reading.tunnel);
}

/// The notice for `omitted` tunnels left out of a full file (see [`serialize_capped`]).
pub fn file_full_text(omitted: usize) -> String {
    crate::i18n::count_text(
        omitted,
        "The tunnels file is full: 1 tunnel was not saved.",
        "The tunnels file is full: {count} tunnels were not saved.",
    )
}

/// The file content, and how many tunnels did not fit under [`MAX_FILE_BYTES`] (they are left
/// out, so that a file Patina wrote is always one Patina reads back).
pub fn serialize_capped(set: &TunnelSet) -> (String, usize) {
    let mut out = formats::header_with_version(HEADER, Format::Tunnels);
    let mut omitted = 0;
    for tunnel in set.list.iter().take(MAX_TUNNELS) {
        let entry = tunnel_text(tunnel);
        if out.len() as u64 + entry.len() as u64 > MAX_FILE_BYTES {
            omitted += 1;
        } else {
            out += &entry;
        }
    }
    (out, omitted)
}

/// One `[[tunnel]]`: name, kind, host and listen always, the other keys when they are set,
/// then `extra` as read. A key that is in `extra` too is always written, so the file reads back
/// the same (the first one goes into the field, the second into `extra`).
fn tunnel_text(tunnel: &Tunnel) -> String {
    let mut entry = String::from("\n[[tunnel]]\n");
    let in_extra = |key: &str| tunnel.extra.iter().any(|(extra, _)| extra == key);
    let mut put = |key: &str, value: String, default: bool| {
        if !default || in_extra(key) {
            entry += &format!("{key} = {value}\n");
        }
    };
    let text = |value: Option<&str>| {
        (
            config::quote(value.unwrap_or_default()),
            value.is_none_or(str::is_empty),
        )
    };
    let number = |value: Option<u16>| (value.unwrap_or(0).to_string(), value.is_none());
    for (key, (value, default)) in [
        ("name", (config::quote(&tunnel.name), false)),
        ("kind", (config::quote(tunnel.kind.id()), false)),
        ("host", (config::quote(&tunnel.host), false)),
        ("user", text(tunnel.user.as_deref())),
        ("ssh_port", number(tunnel.ssh_port)),
        (
            "jump",
            (config::array(&tunnel.jump), tunnel.jump.is_empty()),
        ),
        (
            "bind",
            (config::quote(&tunnel.bind), tunnel.bind == DEFAULT_BIND),
        ),
        ("listen", (tunnel.listen.to_string(), false)),
        ("target", text(tunnel.target.as_deref())),
        ("target_port", number(tunnel.target_port)),
    ] {
        put(key, value, default);
    }
    for (key, value) in &tunnel.extra {
        entry += &format!("{} = {}\n", key_text(key), value_text(value));
    }
    entry
}

/// A key as written: bare when it can be, else quoted.
fn key_text(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        key.to_owned()
    } else {
        config::quote(key)
    }
}

/// A value as written (read back as the same value).
fn value_text(value: &Value) -> String {
    match value {
        Value::Str(text) => config::quote(text),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(number) => number.to_string(),
        Value::Float(number) => config::float(*number),
        Value::Array(items) => config::array(items),
    }
}

/// Outcome of reading the file while the program runs.
#[derive(Debug, PartialEq)]
pub enum Reload {
    /// There is no file (any more): keep what is there.
    Missing,
    /// The file cannot be used at all: keep the current tunnels and show the notice.
    Unusable(String),
    Loaded(Loaded),
}

#[derive(Debug, PartialEq)]
pub struct Loaded {
    pub set: TunnelSet,
    /// Hints about problems in the file (translated).
    pub notices: Vec<String>,
    /// For the log (counts only), if something was dropped or has a problem.
    pub log: Option<String>,
}

/// Reads the file at `path`. Never fails and never panics.
pub fn reload_from(path: &Path) -> Reload {
    let bytes = match config::read_capped_to(path, MAX_FILE_BYTES) {
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Reload::Missing
        }
        Err(err) => {
            log::warn!("the tunnels file could not be read: {:?}", err.kind());
            return Reload::Unusable(fill(
                tr("The tunnels file could not be read: {error}"),
                &[("error", &err.to_string())],
            ));
        }
        Ok(bytes) => bytes,
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        log::warn!("the tunnels file is too large");
        return Reload::Unusable(tr("The tunnels file is too large and was ignored.").to_owned());
    }
    let Ok(text) = String::from_utf8(bytes) else {
        log::warn!("the tunnels file is not UTF-8 text");
        return Reload::Unusable(
            tr("The tunnels file is not valid UTF-8 text and was ignored.").to_owned(),
        );
    };
    let parsed = parse(&text);
    if parsed.report.syntax_errors > 0 && parsed.report.entries == 0 {
        log::warn!("{}", parsed.log_line());
        return Reload::Unusable(
            tr("The tunnels file could not be understood; the tunnels stay as they are.")
                .to_owned(),
        );
    }
    let log = (parsed.lossy() || parsed.blocked() > 0).then(|| parsed.log_line());
    Reload::Loaded(Loaded {
        notices: parsed.notices(),
        log,
        set: parsed.set,
    })
}

/// Atomic, protected save (see `config::save_protected`): a file whose content could not be
/// kept is copied to `tunnels.toml.bak` first. The file gets mode 600, its folder 700.
pub fn save(
    path: &Path,
    set: &TunnelSet,
    backups: &mut config::Backups,
) -> Result<config::Saved, config::SaveError> {
    config::save_protected(
        path,
        Format::Tunnels,
        backups,
        MAX_FILE_BYTES,
        |text| parse(text).lossy(),
        |file| std::io::Write::write_all(file, serialize_capped(set).0.as_bytes()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use crate::tunnels::Problem;
    use std::os::unix::fs::PermissionsExt;

    /// The example of the documentation (also the fuzz seed).
    const EXAMPLE: &str = include_str!("../../fuzz/corpus/tunnels_toml/basic-seed");

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_example_reads_and_round_trips() {
        let parsed = parse(EXAMPLE);
        assert!(!parsed.lossy(), "{:?}", parsed.notices());
        assert!(parsed.notices().is_empty(), "{:?}", parsed.notices());
        let list = &parsed.set.list;
        assert_eq!(list.len(), 3);
        for tunnel in list {
            assert_eq!(tunnel.problem, None, "{}", tunnel.name);
        }
        assert_eq!(list[0].name, "Postgres prod");
        assert_eq!(list[0].kind, Kind::Local);
        assert_eq!(list[0].user.as_deref(), Some("deploy"));
        assert_eq!(list[0].ssh_port, Some(2222));
        assert_eq!(
            list[0].jump,
            ["jump1.example.org", "admin@jump2.example.org:2222"]
        );
        assert_eq!(list[0].target.as_deref(), Some("db.internal"));
        assert_eq!(list[1].kind, Kind::Socks);
        assert_eq!(list[1].bind, DEFAULT_BIND);
        assert_eq!(list[2].kind, Kind::Remote);
        let (text, omitted) = serialize_capped(&parsed.set);
        assert_eq!(omitted, 0);
        assert_eq!(parse(&text).set, parsed.set);
        assert!(text.starts_with("# Patina SSH tunnels"));
    }

    #[test]
    fn odd_values_are_kept_but_the_tunnel_cannot_start() {
        let text = "[[tunnel]]\nname = \"A\"\nkind = \"tcp\"\nhost = \"h\"\nlisten = 70000\n\
                    colour = \"red\"\nname = \"B\"\n\n\
                    [[tunnel]]\nname = \"inject\"\nhost = \"-oProxyCommand=touch /tmp/x\"\nlisten = 1\n\
                    target = \"t\"\ntarget_port = 2\n\n\
                    [[tunnel]]\nname = \"empty\"\nuser = \"\"\ntarget = \"\"\nhost = \"h\"\nlisten = 0\n";
        let parsed = parse(text);
        // Nothing is dropped: no backup needed.
        assert!(!parsed.lossy());
        let list = &parsed.set.list;
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].problem, Some(Problem::BadKind));
        assert_eq!(
            list[1].problem,
            Some(Problem::BadHost("-oProxyCommand=touch /tmp/x".into()))
        );
        assert_eq!(list[2].user, None);
        assert_eq!(list[2].target, None);
        assert_eq!(list[2].problem, Some(Problem::BadPort));
        let notices = parsed.notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains('3'), "{notices:?}");
        let (written, _) = serialize_capped(&parsed.set);
        for kept in [
            "kind = \"tcp\"",
            "listen = 70000",
            "colour = \"red\"",
            "name = \"B\"",
        ] {
            assert!(written.contains(kept), "{kept}: {written}");
        }
        assert_eq!(parse(&written).set, parsed.set);
    }

    #[test]
    fn the_list_has_a_limit_and_strays_are_counted() {
        let mut text = String::from("\u{feff}stray = 1\n[other]\nkey = 2\n[[tunnels]]\nx = 1\n");
        for index in 0..=MAX_TUNNELS {
            text += &format!(
                "[[tunnel]]\nname = \"T{index}\"\nkind = \"socks\"\nhost = \"h\"\nlisten = {}\n",
                1080 + index
            );
        }
        let parsed = parse(&text);
        assert_eq!(parsed.set.list.len(), MAX_TUNNELS);
        assert!(parsed.lossy());
        assert_eq!(parsed.report.unknown, 3);
        assert_eq!(parsed.report.over_limit, 1);
        let notices = parsed.notices().join("\n");
        assert!(notices.contains("64"), "{notices}");
        assert!(
            parsed.log_line().contains("1 entries ignored"),
            "{}",
            parsed.log_line()
        );
    }

    #[test]
    fn broken_lines_cost_only_themselves() {
        let parsed = parse(
            "[[tunnel]]\nname = \"A\"\nkind = \"socks\"\nhost = \"h\"\nlisten = 1080\njump = [\"j\"\n\n\
             [[tunnel\nname = \"lost\"\n\
             [[tunnel]]\nname = \"B\"\nkind = \"socks\"\nhost = \"h\"\nlisten = 1081\n",
        );
        let names: Vec<&str> = parsed.set.list.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["A", "B"]);
        assert!(parsed.lossy());
        assert!(parsed.report.syntax_errors >= 2, "{:?}", parsed.report);
        // A broken line inside a tunnel refuses the whole tunnel (its jump host is lost), also
        // after it is written back and read again.
        assert_eq!(
            parsed.set.list[0].problem,
            Some(super::super::Problem::BrokenLine)
        );
        assert_eq!(parsed.set.list[1].problem, None);
        let again = parse(&serialize_capped(&parsed.set).0);
        assert_eq!(
            again.set.list[0].problem,
            Some(super::super::Problem::BrokenLine)
        );
        assert_eq!(again.set.list[1].problem, None);
        assert!(!again.lossy(), "{:?}", again.report);
        // A broken user or port line too, and two broken lines.
        for broken in [
            "user = \"ops",
            "ssh_port = 22x",
            "user = \"a\nssh_port = 2x2",
        ] {
            let parsed = parse(&format!(
                "[[tunnel]]\nname = \"A\"\nkind = \"socks\"\nhost = \"h\"\nlisten = 1080\n{broken}\n"
            ));
            assert_eq!(
                parsed.set.list[0].problem,
                Some(super::super::Problem::BrokenLine),
                "{broken}"
            );
            let again = parse(&serialize_capped(&parsed.set).0);
            assert_eq!(
                again.set.list[0].problem,
                Some(super::super::Problem::BrokenLine)
            );
        }
    }

    #[test]
    fn saving_writes_a_private_file_and_replaces_links() {
        let temp = TempDir::new();
        let path = temp.0.join("patina").join("tunnels.toml");
        let set = parse(EXAMPLE).set;
        let mut backups = config::Backups::default();
        assert_eq!(
            save(&path, &set, &mut backups).unwrap(),
            config::Saved::Written
        );
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        match reload_from(&path) {
            Reload::Loaded(loaded) => {
                assert_eq!(loaded.set, set);
                assert!(loaded.notices.is_empty() && loaded.log.is_none());
            }
            other => panic!("{other:?}"),
        }
        let target = temp.0.join("target.txt");
        std::fs::write(&target, "keep").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        save(&path, &set, &mut backups).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(mode(&path), 0o600);
        assert!(!std::fs::symlink_metadata(&path).unwrap().is_symlink());
        // A file with content Patina cannot keep is backed up before it is rewritten.
        std::fs::write(&path, "[odd]\nx = 1\n").unwrap();
        let mut backups = config::Backups::default();
        assert!(matches!(
            save(&path, &set, &mut backups).unwrap(),
            config::Saved::BackedUp(_)
        ));
        assert_eq!(
            std::fs::read_to_string(config::backup_path(&path)).unwrap(),
            "[odd]\nx = 1\n"
        );
    }

    #[test]
    fn unusable_files_never_hang_or_crash() {
        let temp = TempDir::new();
        let missing = temp.0.join("tunnels.toml");
        assert_eq!(reload_from(&missing), Reload::Missing);
        std::fs::write(&missing, b"\xff\xfe").unwrap();
        assert!(matches!(reload_from(&missing), Reload::Unusable(_)));
        std::fs::write(&missing, "x".repeat(MAX_FILE_BYTES as usize + 1)).unwrap();
        assert!(matches!(reload_from(&missing), Reload::Unusable(_)));
        std::fs::write(&missing, "this is not toml\n").unwrap();
        assert!(matches!(reload_from(&missing), Reload::Unusable(_)));
        let fifo = temp.0.join("fifo.toml");
        config::make_fifo(&fifo);
        assert!(matches!(reload_from(&fifo), Reload::Unusable(_)));
        assert_eq!(path_beside(&temp.0.join("config.toml")), missing);
    }
}
