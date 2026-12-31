// SPDX-License-Identifier: GPL-3.0-or-later
//! The grants the user gave "Always" (and the levels set on the Rights page), kept in
//! `rights.toml` beside `config.toml`.
//!
//! The file is not trusted: it is read with a size limit, as the TOML subset of `config.rs`, and
//! every record is checked on its own. A record with an unknown right, a name that cannot be
//! one, a level that does not exist or a key Patina does not know is dropped and counted; the
//! rest stays. A line that is no TOML at all makes the file unusable: it is renamed to
//! `rights.toml.broken` (never overwritten silently by the next save) and Patina starts with
//! the defaults, which are the stricter side for everything that matters. What the engine
//! refuses on top (a locked right, a kind that cannot have the right) is dropped by
//! `Engine::restore_grants`.
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::io::Write;
use std::path::{Path, PathBuf};

use patina_ids::{PluginId, Right};
use patina_rights::{
    Catalog, Grant, GrantKey, GrantRecord, Level, Scope, Subject, SubjectKind, Who,
};

use crate::cleantext;
use crate::config::{self, parse_line, Line, Value};
use crate::i18n::{fill, tr};

/// The most the file may hold.
pub const MAX_FILE: u64 = 256 << 10;
/// The most records read; more are dropped.
pub const MAX_GRANTS: usize = 2000;
/// The longest name of a script, an agent or a role, and of a resource.
const MAX_NAME: usize = 128;
const MAX_RESOURCE: usize = 256;
const FILE: &str = "rights.toml";
const VERSION: i64 = 1;

/// What was read.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Read {
    pub records: Vec<GrantRecord>,
    /// Records dropped, by what was wrong with them (at most a few are named).
    pub dropped: Dropped,
    /// The file as a whole cannot be used.
    pub unusable: bool,
}

/// The records that were not taken, counted by reason.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dropped {
    /// The ids of the rights Patina does not know (the first few, cleaned for display).
    pub unknown_rights: Vec<String>,
    pub unknown_count: usize,
    /// Records that are malformed (a missing or wrong field, a key that does not belong).
    pub malformed: usize,
    /// Records beyond [`MAX_GRANTS`].
    pub over_limit: usize,
}

impl Dropped {
    pub fn is_empty(&self) -> bool {
        self.unknown_count + self.malformed + self.over_limit == 0
    }

    /// The notice for the user, `None` if nothing was dropped.
    pub fn notice(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let total = self.unknown_count + self.malformed + self.over_limit;
        let mut text = fill(
            tr("{count} saved answers in rights.toml were not taken over (unknown right, malformed or too many)."),
            &[("count", &total.to_string())],
        );
        if !self.unknown_rights.is_empty() {
            text.push(' ');
            text.push_str(&fill(
                tr("Unknown rights: {list}."),
                &[("list", &self.unknown_rights.join(", "))],
            ));
        }
        Some(text)
    }
}

/// `rights.toml` beside the config file.
#[cfg(not(test))]
pub fn path() -> Option<PathBuf> {
    Some(config::config_path()?.with_file_name(FILE))
}

/// The text of a subject or kind in the file: `user`, `plugin:<id>`, `lua:<id>`, `ai:<agent>`,
/// `script:<name>`, `relay:<role>`, `kind:<kind>`.
pub fn who_text(who: &Who) -> String {
    match who {
        Who::Subject(Subject::User) => "user".to_owned(),
        Who::Subject(Subject::Plugin(id)) => format!("plugin:{id}"),
        Who::Subject(Subject::Lua(id)) => format!("lua:{id}"),
        Who::Subject(Subject::Ai { agent }) => format!("ai:{agent}"),
        Who::Subject(Subject::Script { name }) => format!("script:{name}"),
        Who::Subject(Subject::Relay { role }) => format!("relay:{role}"),
        Who::Kind(kind) => format!("kind:{}", kind_id(*kind)),
    }
}

fn kind_id(kind: SubjectKind) -> &'static str {
    match kind {
        SubjectKind::User => "user",
        SubjectKind::Plugin => "plugin",
        SubjectKind::Lua => "lua",
        SubjectKind::Ai => "ai",
        SubjectKind::Script => "script",
        SubjectKind::Relay => "relay",
    }
}

/// A name that may stand in the file: not empty, not long, no control or invisible character.
fn valid_name(name: &str, max: usize) -> bool {
    !name.is_empty()
        && name.chars().count() <= max
        && !name
            .chars()
            .any(|c| c.is_control() || cleantext::is_hidden(c))
}

/// [`who_text`] read back; `None` for anything that is not one.
pub fn parse_who(text: &str) -> Option<Who> {
    if text == "user" {
        return Some(Who::Subject(Subject::User));
    }
    let (kind, name) = text.split_once(':')?;
    if kind == "kind" {
        let kind = SubjectKind::ALL.into_iter().find(|k| kind_id(*k) == name)?;
        return Some(Who::Kind(kind));
    }
    let subject = match kind {
        "plugin" => Subject::Plugin(PluginId::parse(name).ok()?),
        "lua" => Subject::Lua(PluginId::parse(name).ok()?),
        "ai" if valid_name(name, MAX_NAME) => Subject::Ai {
            agent: name.to_owned(),
        },
        "script" if valid_name(name, MAX_NAME) => Subject::Script {
            name: name.to_owned(),
        },
        "relay" if valid_name(name, MAX_NAME) => Subject::Relay {
            role: name.to_owned(),
        },
        _ => return None,
    };
    Some(Who::Subject(subject))
}

/// One record being read.
#[derive(Default)]
struct Draft {
    who: Option<Who>,
    right: Option<String>,
    resource: Option<String>,
    level: Option<Level>,
    until: Option<u64>,
    seen: Vec<String>,
    bad: bool,
}

impl Draft {
    fn set(&mut self, key: &str, value: Value) {
        if self.seen.iter().any(|seen| seen == key) {
            self.bad = true;
            return;
        }
        self.seen.push(key.to_owned());
        match (key, value) {
            ("who", Value::Str(text)) => match parse_who(&text) {
                Some(who) => self.who = Some(who),
                None => self.bad = true,
            },
            ("right", Value::Str(text)) => self.right = Some(text),
            ("resource", Value::Str(text)) if valid_name(&text, MAX_RESOURCE) => {
                self.resource = Some(text);
            }
            ("level", Value::Str(text)) => match Level::from_id(&text) {
                Some(level) => self.level = Some(level),
                None => self.bad = true,
            },
            ("until", Value::Int(seconds)) if seconds >= 0 => self.until = Some(seconds as u64),
            _ => self.bad = true,
        }
    }
}

/// Takes a finished record into `read`, or counts why not.
fn finish(draft: Option<Draft>, read: &mut Read, catalog: &Catalog) {
    let Some(draft) = draft else {
        return;
    };
    let (Some(who), Some(right), Some(level), false) =
        (draft.who, draft.right, draft.level, draft.bad)
    else {
        read.dropped.malformed += 1;
        return;
    };
    let right = Right(right);
    if catalog.get(&right).is_none() {
        read.dropped.unknown_count += 1;
        if read.dropped.unknown_rights.len() < 5 {
            read.dropped
                .unknown_rights
                .push(cleantext::one_line_max(right.as_str(), 40));
        }
        return;
    }
    let key = GrantKey {
        who,
        right,
        resource: draft.resource,
    };
    let grant = Grant {
        level,
        scope: Scope::Always,
        until: draft.until,
    };
    if let Some(have) = read.records.iter_mut().find(|r| r.key == key) {
        // The same grant twice: the stricter level.
        have.grant.level = have.grant.level.max(level);
    } else if read.records.len() >= MAX_GRANTS {
        read.dropped.over_limit += 1;
    } else {
        read.records.push(GrantRecord { key, grant });
    }
}

/// Reads the text of a `rights.toml`. Never fails: what cannot be taken is dropped and counted.
pub fn parse(text: &str, catalog: &Catalog) -> Read {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut read = Read::default();
    let mut draft: Option<Draft> = None;
    let mut in_other_table = false;
    let mut version_seen = false;
    let unusable = |mut read: Read| {
        read.records.clear();
        read.unusable = true;
        read
    };
    for line in text.lines() {
        let Some(line) = parse_line(line) else {
            return unusable(read);
        };
        match line {
            Line::Blank => {}
            Line::TableArray(name) if name == "grant" => {
                finish(draft.take(), &mut read, catalog);
                draft = Some(Draft::default());
                in_other_table = false;
            }
            Line::TableArray(_) | Line::Table(_) => {
                finish(draft.take(), &mut read, catalog);
                in_other_table = true;
                read.dropped.malformed += 1;
            }
            Line::Pair(key, value) => match draft.as_mut() {
                Some(draft) => draft.set(&key, value),
                None if in_other_table => {}
                None if key == "version" && !version_seen => {
                    version_seen = true;
                    // A file of another version is not read: it may mean more than we know.
                    if !matches!(value, Value::Int(VERSION)) {
                        return unusable(read);
                    }
                }
                None => return unusable(read),
            },
            Line::ArrayStart(..) => return unusable(read),
        }
    }
    finish(draft.take(), &mut read, catalog);
    read
}

/// The text of a `rights.toml` for these records (only `Scope::Always` ones are kept).
pub fn serialize(records: &[GrantRecord]) -> String {
    let mut out = String::from(
        "# Patina rights: the answers kept \"Always\". Change them in Settings → Rights.\n\
         # Patina rewrites this file; unknown or invalid records are dropped when it reads.\n",
    );
    out.push_str(&format!("version = {VERSION}\n"));
    for record in records.iter().filter(|r| r.grant.scope == Scope::Always) {
        out.push_str("\n[[grant]]\n");
        out.push_str(&format!(
            "who = {}\n",
            config::quote(&who_text(&record.key.who))
        ));
        out.push_str(&format!(
            "right = {}\n",
            config::quote(record.key.right.as_str())
        ));
        if let Some(resource) = &record.key.resource {
            out.push_str(&format!("resource = {}\n", config::quote(resource)));
        }
        out.push_str(&format!(
            "level = {}\n",
            config::quote(record.grant.level.id())
        ));
        if let Some(until) = record.grant.until {
            out.push_str(&format!("until = {until}\n"));
        }
    }
    out
}

/// Reads the file at `path`. A missing file is no grants. A file that cannot be used is renamed
/// to `rights.toml.broken` and `unusable` is set.
pub fn load(path: &Path, catalog: &Catalog) -> Read {
    match config::read_bounded(path, MAX_FILE) {
        Ok(None) => Read::default(),
        Ok(Some(text)) => {
            let read = parse(&text, catalog);
            if read.unusable {
                set_aside(path);
            }
            read
        }
        Err(_) => {
            set_aside(path);
            Read {
                unusable: true,
                ..Read::default()
            }
        }
    }
}

/// Moves a file Patina cannot read out of the way, so that a later save does not destroy it.
fn set_aside(path: &Path) {
    let mut name = path.as_os_str().to_owned();
    name.push(".broken");
    let _ = std::fs::rename(path, PathBuf::from(name));
}

/// Writes the grants atomically (mode 600).
pub fn save(path: &Path, records: &[GrantRecord]) -> std::io::Result<()> {
    let text = serialize(records);
    config::write_atomic(path, |file| file.write_all(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn catalog() -> Catalog {
        Catalog::builtin()
    }

    fn record(who: &str, right: &str, resource: Option<&str>, level: Level) -> GrantRecord {
        GrantRecord {
            key: GrantKey {
                who: parse_who(who).unwrap(),
                right: Right(right.to_owned()),
                resource: resource.map(str::to_owned),
            },
            grant: Grant {
                level,
                scope: Scope::Always,
                until: None,
            },
        }
    }

    #[test]
    fn what_is_written_is_read_back() {
        let mut timed = record("ai:agent", "ai.agent.autonomous", None, Level::Allow);
        timed.grant.until = Some(1_800_000_000);
        let records = vec![
            record(
                "plugin:alarm-list",
                "net.fetch",
                Some("api.example.com:443"),
                Level::Allow,
            ),
            record(
                "kind:script",
                "secrets.read",
                Some("db \"quoted\" \\ name"),
                Level::Deny,
            ),
            record("user", "dock.sidebar", None, Level::Allow),
            record("lua:greeter", "pane.read", None, Level::Deny),
            record("script:deploy.sh", "secrets.read", Some("db"), Level::Allow),
            record("relay:guest", "remote.view", None, Level::Allow),
            timed,
        ];
        let read = parse(&serialize(&records), &catalog());
        assert_eq!(read.dropped, Dropped::default());
        assert!(!read.unusable);
        assert_eq!(read.records, records);
    }

    #[test]
    fn who_texts_go_both_ways_and_nothing_else_is_a_who() {
        for who in [
            "user",
            "plugin:alarm-list",
            "lua:alarm-list",
            "ai:agent",
            "script:deploy.sh",
            "relay:guest",
            "kind:plugin",
            "kind:relay",
        ] {
            assert_eq!(who_text(&parse_who(who).unwrap()), who);
        }
        for bad in [
            "",
            "kind:",
            "kind:robot",
            "plugin:",
            "plugin:Not Valid",
            "script:",
            "script:a\nb",
            "script:a\u{202e}b",
            "root",
            "user:x",
            "ai:",
        ] {
            assert_eq!(parse_who(bad), None, "{bad:?}");
        }
        assert_eq!(parse_who(&format!("script:{}", "x".repeat(129))), None);
    }

    #[test]
    fn records_that_cannot_be_taken_are_dropped_and_counted_and_the_rest_stays() {
        let text = "version = 1\n\
             [[grant]]\nwho = \"user\"\nright = \"dock.sidebar\"\nlevel = \"allow\"\n\
             [[grant]]\nwho = \"user\"\nright = \"made.up\"\nlevel = \"allow\"\n\
             [[grant]]\nwho = \"user\"\nright = \"a\\u202Eb\\u0007c\"\nlevel = \"allow\"\n\
             [[grant]]\nwho = \"nobody\"\nright = \"dock.pane\"\nlevel = \"allow\"\n\
             [[grant]]\nwho = \"user\"\nright = \"dock.pane\"\nlevel = \"sometimes\"\n\
             [[grant]]\nwho = \"user\"\nright = \"dock.pane\"\nlevel = \"allow\"\nsurprise = 1\n\
             [[grant]]\nwho = \"user\"\nright = \"dock.pane\"\n\
             [[grant]]\nwho = \"user\"\nwho = \"user\"\nright = \"dock.pane\"\nlevel = \"allow\"\n\
             [[grant]]\nwho = \"user\"\nright = \"dock.pane\"\nlevel = \"allow\"\nuntil = -5\n\
             [other]\nx = 1\n";
        let read = parse(text, &catalog());
        assert!(!read.unusable);
        assert_eq!(read.records.len(), 1);
        assert_eq!(read.dropped.unknown_count, 2);
        assert_eq!(read.dropped.unknown_rights.len(), 2);
        assert_eq!(read.dropped.unknown_rights[0], "made.up");
        // Six malformed records and the unknown table.
        assert_eq!(read.dropped.malformed, 7);
        let notice = read.dropped.notice().unwrap();
        assert!(notice.contains("Unknown rights: made.up"), "{notice}");
        assert!(
            !notice.contains('\u{202e}') && !notice.contains('\u{7}'),
            "{notice:?}"
        );
    }

    #[test]
    fn the_same_grant_twice_keeps_the_stricter_level() {
        let text = "version = 1\n\
            [[grant]]\nwho = \"user\"\nright = \"dock.pane\"\nlevel = \"deny\"\n\
            [[grant]]\nwho = \"user\"\nright = \"dock.pane\"\nlevel = \"allow\"\n";
        let read = parse(text, &catalog());
        assert_eq!(read.records.len(), 1);
        assert_eq!(read.records[0].grant.level, Level::Deny);
    }

    #[test]
    fn a_file_that_is_no_toml_or_of_another_version_is_unusable() {
        for text in [
            "what is this\n",
            "version = 2\n",
            "version = \"1\"\n",
            "surprise = 1\n",
            "[[grant]]\nwho = [\n",
            "version = 1\nversion = 1\n",
            "[[grant]\n",
        ] {
            let read = parse(text, &catalog());
            assert!(read.unusable, "{text:?}");
            assert!(read.records.is_empty(), "{text:?}");
        }
        assert_eq!(parse("", &catalog()), Read::default());
        assert_eq!(parse("# only a comment\n", &catalog()), Read::default());
    }

    #[test]
    fn at_most_the_limit_is_taken() {
        let mut text = String::from("version = 1\n");
        for n in 0..MAX_GRANTS + 5 {
            text.push_str(&format!(
                "[[grant]]\nwho = \"user\"\nright = \"net.fetch\"\nresource = \"h{n}.example:443\"\nlevel = \"allow\"\n"
            ));
        }
        let read = parse(&text, &catalog());
        assert_eq!(read.records.len(), MAX_GRANTS);
        assert_eq!(read.dropped.over_limit, 5);
    }

    #[test]
    fn a_file_is_saved_atomically_and_a_broken_one_is_set_aside_not_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let file = dir.join("patina").join(FILE);
        assert_eq!(load(&file, &catalog()), Read::default());
        let records = vec![record("user", "dock.pane", None, Level::Deny)];
        save(&file, &records).unwrap();
        assert_eq!(load(&file, &catalog()).records, records);
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );

        std::fs::write(&file, "what is this\n").unwrap();
        let read = load(&file, &catalog());
        assert!(read.unusable);
        assert!(!file.exists());
        assert_eq!(
            std::fs::read_to_string(file.with_file_name("rights.toml.broken")).unwrap(),
            "what is this\n"
        );

        // Too large, not UTF-8: the same.
        std::fs::write(&file, vec![b'#'; MAX_FILE as usize + 1]).unwrap();
        assert!(load(&file, &catalog()).unusable);
        std::fs::write(&file, b"\xff\xfe").unwrap();
        assert!(load(&file, &catalog()).unusable);
    }

    #[test]
    fn a_link_is_replaced_never_followed() {
        let dir = TempDir::new();
        let file = dir.join(FILE);
        let target = dir.join("elsewhere.toml");
        std::fs::write(&target, "keep\n").unwrap();
        std::os::unix::fs::symlink(&target, &file).unwrap();
        save(&file, &[]).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep\n");
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("version = 1"));
    }

    /// A small deterministic generator (no extra crate): the same sequence on every run.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
    }

    #[test]
    fn grants_with_names_that_fit_are_written_and_read_back_exactly() {
        let mut r = Rng(1);
        let cat = catalog();
        let rights: Vec<Right> = cat.entries().map(|e| e.right.clone()).collect();
        let names = [
            "a", "my agent", "q\"uote", "b\\s", "ü€", "x#y", "p:q", "a b c", "'s'",
        ];
        let resources = [
            "db",
            "api.example.com:443",
            "a\"b",
            "c:\\d",
            "ä ö",
            "#x",
            "[x]",
            "x = 1",
        ];
        let (mut kept, mut lost) = (0, 0);
        for n in 0..400 {
            let mut records: Vec<GrantRecord> = Vec::new();
            for _ in 0..r.below(10) {
                let name = names[r.below(names.len())];
                let who = match r.below(7) {
                    0 => Who::Subject(Subject::User),
                    1 => Who::Subject(Subject::Plugin(PluginId("alarm-list".into()))),
                    2 => Who::Subject(Subject::Lua(PluginId("x".into()))),
                    3 => Who::Subject(Subject::Ai { agent: name.into() }),
                    4 => Who::Subject(Subject::Script { name: name.into() }),
                    5 => Who::Subject(Subject::Relay { role: name.into() }),
                    _ => Who::Kind(SubjectKind::ALL[r.below(6)]),
                };
                let key = GrantKey {
                    who,
                    right: rights[r.below(rights.len())].clone(),
                    resource: (r.below(2) == 0)
                        .then(|| resources[r.below(resources.len())].to_owned()),
                };
                if records.iter().any(|x| x.key == key) {
                    continue;
                }
                records.push(GrantRecord {
                    key,
                    grant: Grant {
                        level: Level::ALL[r.below(4)],
                        scope: Scope::Always,
                        until: (r.below(3) == 0).then(|| r.next() >> 2),
                    },
                });
            }
            let read = parse(&serialize(&records), &cat);
            assert!(!read.unusable, "#{n}");
            kept += read.records.len();
            lost += records.len() - read.records.len();
            // what is read is exactly what was written, in order, except nothing is invented
            assert_eq!(read.records, records, "#{n}\n{}", serialize(&records));
        }
        assert!(kept > 500 && lost == 0, "{kept} {lost}");
    }

    #[test]
    fn a_grant_the_file_cannot_hold_is_dropped_and_never_misread() {
        // names with control or invisible characters, or too long, are not written as someone else
        let cat = catalog();
        let right = Right("net.fetch".into());
        for name in ["", "a\nb", "a\u{202e}b", "a\u{7}", &"n".repeat(500)] {
            for who in [
                Who::Subject(Subject::Script { name: name.into() }),
                Who::Subject(Subject::Ai { agent: name.into() }),
                Who::Subject(Subject::Relay { role: name.into() }),
            ] {
                let rec = GrantRecord {
                    key: GrantKey {
                        who: who.clone(),
                        right: right.clone(),
                        resource: None,
                    },
                    grant: Grant {
                        level: Level::Allow,
                        scope: Scope::Always,
                        until: None,
                    },
                };
                let read = parse(&serialize(&[rec]), &cat);
                // either it is gone, or it is the same subject: never another one
                for got in &read.records {
                    assert_eq!(got.key.who, who, "{name:?}");
                }
            }
        }
    }
}
