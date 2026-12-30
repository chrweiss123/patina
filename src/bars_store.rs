// SPDX-License-Identifier: GPL-3.0-or-later
//! The order of the bar items and the side of the sidebar views, kept in `bars.toml` beside
//! `config.toml` (customise mode, `docs/customize.md`).
//!
//! The file is not trusted: at most [`MAX_FILE`] bytes, the TOML subset of `config.rs`, one line
//! `version = 1`, one array per bar (`top`, `pane_header`, `pane_footer`, `status`, `removed`)
//! of `"<owner>:<item>"` strings and a table `[docks]` of `"<view id>" = "left"|"right"`. An
//! entry with a bad id, a bad side or a repeat is dropped and counted; a file with bad syntax, of
//! another version, with a key twice or with too many entries is unusable as a whole: it is
//! renamed to `bars.toml.broken` and Patina starts with the defaults.
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use patina_docks::{BarLayout, ItemRef};
use patina_ids::{valid_id, ModuleId};

use crate::config::{self, parse_line, scan_array, Line, Value};

/// The most the file may hold.
pub const MAX_FILE: u64 = 64 << 10;
/// The most views with a side of their own.
pub const MAX_DOCKS: usize = 128;
const VERSION: i64 = 1;
/// The name of the file beside the config file.
pub const FILE: &str = "bars.toml";

/// The edge of the window a sidebar view stands at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

/// What the user set in customise mode.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub layout: BarLayout,
    /// View id (`files.tree`, `plugin.alarm.panel`) -> side; a view not in it stands where it asks.
    pub docks: BTreeMap<String, Side>,
}

/// What was read.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Read {
    pub stored: Stored,
    /// Entries that were not taken (a bad id, a bad side, a repeat, an unknown key).
    pub dropped: usize,
    /// The file as a whole cannot be used.
    pub unusable: bool,
}

fn item_text(r: &ItemRef) -> String {
    format!("{}:{}", r.owner, r.item)
}

fn item_of(text: &str) -> Option<ItemRef> {
    let (owner, item) = text.split_once(':')?;
    (valid_id(owner) && valid_id(item)).then(|| ItemRef {
        owner: ModuleId(owner.to_owned()),
        item: item.to_owned(),
    })
}

/// Reads the text of a `bars.toml`. Never fails: what cannot be taken is dropped and counted.
pub fn parse(text: &str) -> Read {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut read = Read::default();
    let unusable = |mut read: Read| {
        read.stored = Stored::default();
        read.unusable = true;
        read
    };
    let (mut docks, mut other, mut version_seen) = (false, false, false);
    let mut keys: HashSet<String> = HashSet::new();
    let mut placed: HashSet<ItemRef> = HashSet::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut at = 0;
    while at < lines.len() {
        let Some(line) = parse_line(lines[at]) else {
            return unusable(read);
        };
        at += 1;
        match line {
            Line::Blank => {}
            Line::Table(name) if name == "docks" && !docks && !other => docks = true,
            Line::Table(_) | Line::TableArray(_) => {
                other = true;
                docks = false;
                read.dropped += 1;
            }
            Line::Pair(key, value) if docks => {
                let side = match value {
                    Value::Str(s) if s == "left" => Some(Side::Left),
                    Value::Str(s) if s == "right" => Some(Side::Right),
                    _ => None,
                };
                match side {
                    Some(side) if valid_id(&key) => {
                        if read.stored.docks.len() >= MAX_DOCKS
                            && !read.stored.docks.contains_key(&key)
                        {
                            return unusable(read);
                        }
                        read.stored.docks.insert(key, side);
                    }
                    _ => read.dropped += 1,
                }
            }
            Line::Pair(..) | Line::ArrayStart(..) if other => {}
            Line::Pair(key, value) if key == "version" => {
                if version_seen || !matches!(value, Value::Int(VERSION)) {
                    return unusable(read);
                }
                version_seen = true;
            }
            Line::ArrayStart(key, rest) => {
                if !keys.insert(key.clone()) {
                    return unusable(read);
                }
                let Ok((items, used)) = scan_array(rest, &lines[at..]) else {
                    return unusable(read);
                };
                at += used;
                let (list, limit) = match key.as_str() {
                    "top" => (&mut read.stored.layout.top, patina_docks::MAX_PER_BAR),
                    "pane_header" => (
                        &mut read.stored.layout.pane_header,
                        patina_docks::MAX_PER_BAR,
                    ),
                    "pane_footer" => (
                        &mut read.stored.layout.pane_footer,
                        patina_docks::MAX_PER_BAR,
                    ),
                    "status" => (&mut read.stored.layout.status, patina_docks::MAX_PER_BAR),
                    "removed" => (&mut read.stored.layout.removed, patina_docks::MAX_REMOVED),
                    _ => {
                        read.dropped += 1;
                        continue;
                    }
                };
                if items.len() > limit {
                    return unusable(read);
                }
                for text in items {
                    match item_of(&text) {
                        Some(r) if key == "removed" => list.push(r),
                        // An item stands once over all bars.
                        Some(r) if placed.insert(r.clone()) => list.push(r),
                        _ => read.dropped += 1,
                    }
                }
            }
            Line::Pair(..) => return unusable(read),
        }
    }
    // Both placed and removed: placed wins (the user put it back).
    let layout = &mut read.stored.layout;
    layout.removed.retain(|r| !placed.contains(r));
    let mut seen = HashSet::new();
    layout.removed.retain(|r| seen.insert(r.clone()));
    if layout.validate().is_err() {
        return unusable(read);
    }
    read
}

/// The text of a `bars.toml` for this state.
pub fn serialize(stored: &Stored) -> String {
    let mut out = String::from(
        "# Patina bars: the order of the items of the head bar, the pane header and footer and the\n\
         # status bar, and the side of the sidebar views. Change it in customise mode.\n\
         # Patina rewrites this file; invalid entries are dropped when it reads.\n",
    );
    out.push_str(&format!("version = {VERSION}\n\n"));
    let l = &stored.layout;
    for (key, list) in [
        ("top", &l.top),
        ("pane_header", &l.pane_header),
        ("pane_footer", &l.pane_footer),
        ("status", &l.status),
        ("removed", &l.removed),
    ] {
        let items: Vec<String> = list.iter().map(|r| config::quote(&item_text(r))).collect();
        out.push_str(&format!("{key} = [{}]\n", items.join(", ")));
    }
    if !stored.docks.is_empty() {
        out.push_str("\n[docks]\n");
        for (view, side) in &stored.docks {
            out.push_str(&format!(
                "{} = {}\n",
                config::quote(view),
                config::quote(side.name())
            ));
        }
    }
    out
}

/// Reads the file at `path`. A missing file is the defaults. A file that cannot be used is renamed
/// to `bars.toml.broken` and `unusable` is set.
pub fn load(path: &Path) -> Read {
    match config::read_bounded(path, MAX_FILE) {
        Ok(None) => Read::default(),
        Ok(Some(text)) => {
            let read = parse(&text);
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

/// Writes the state atomically (mode 600).
pub fn save(path: &Path, stored: &Stored) -> std::io::Result<()> {
    let text = serialize(stored);
    config::write_atomic(path, |file| file.write_all(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn r(owner: &str, item: &str) -> ItemRef {
        ItemRef {
            owner: ModuleId(owner.to_owned()),
            item: item.to_owned(),
        }
    }

    fn sample() -> Stored {
        let mut s = Stored::default();
        s.layout.top = vec![r("tunnels", "pill"), r("core", "search")];
        s.layout.pane_header = vec![r("core", "git")];
        s.layout.status = vec![r("plugin.alarm", "count")];
        s.layout.removed = vec![r("broadcast", "button")];
        s.docks.insert("plugin.alarm.panel".into(), Side::Left);
        s.docks.insert("plugin.other.panel".into(), Side::Right);
        s
    }

    #[test]
    fn what_is_written_is_read_back() {
        let read = parse(&serialize(&sample()));
        assert_eq!(
            read,
            Read {
                stored: sample(),
                dropped: 0,
                unusable: false
            }
        );
        assert_eq!(
            parse(&serialize(&Stored::default())).stored,
            Stored::default()
        );
    }

    #[test]
    fn a_bad_entry_is_dropped_and_the_rest_stays() {
        let read = parse(
            "version = 1\ntop = [\"Bad Id:x\", \"core:search\", \"core:search\", \"nocolon\", \"a:b:c\"]\n\
             status = [\"core:search\"]\nextra = [\"a:b\"]\n[docks]\n\"x.y\" = \"left\"\n\"x.z\" = \"up\"\n\"Bad\" = \"left\"\n\"x.w\" = 3\n",
        );
        assert_eq!(read.stored.layout.top, [r("core", "search")]);
        assert!(
            read.stored.layout.status.is_empty(),
            "an item stands once over all bars"
        );
        assert_eq!(read.stored.docks.len(), 1);
        // 4 bad top entries (the repeat counts), the repeat in status, the key, 3 bad docks
        assert_eq!(read.dropped, 4 + 1 + 1 + 3);
        assert!(!read.unusable);
    }

    #[test]
    fn placed_beats_removed_and_a_repeat_in_removed_is_one() {
        let read = parse("top = [\"core:search\"]\nremoved = [\"core:search\", \"core:meter\", \"core:meter\"]\n");
        assert_eq!(read.stored.layout.removed, [r("core", "meter")]);
        assert!(read.stored.layout.validate().is_ok());
    }

    #[test]
    fn a_file_that_cannot_be_understood_is_unusable() {
        for text in [
            "garbage without equals\n",
            "version = 2\ntop = []\n",
            "version = \"1\"\n",
            "version = 1\nversion = 1\n",
            "top = [\"core:search\"]\ntop = []\n",
            "top = [\"core:search\"\n",
            "top = [\"a:b\",]x\n",
            "top = core\n",
            "[docks\n\"a\" = \"left\"\n",
            "removed = [\"a:b\"]\nstatus = \"x\"\n",
        ] {
            let read = parse(text);
            assert!(read.unusable, "{text:?}");
            assert!(read.stored == Stored::default(), "{text:?}");
        }
        // Comments, blank lines, a byte order mark and a comment after a value are fine.
        let read = parse("\u{feff}# c\n\nversion = 1 # v\ntop = [\"core:search\"] # t\n");
        assert_eq!(read.stored.layout.top, [r("core", "search")]);
        assert!(!read.unusable && read.dropped == 0);
    }

    #[test]
    fn too_many_entries_make_the_file_unusable() {
        let list = |n: usize| {
            (0..n)
                .map(|i| format!("\"m:i{i}\""))
                .collect::<Vec<_>>()
                .join(", ")
        };
        assert!(!parse(&format!("top = [{}]\n", list(patina_docks::MAX_PER_BAR))).unusable);
        assert!(
            parse(&format!(
                "top = [{}]\n",
                list(patina_docks::MAX_PER_BAR + 1)
            ))
            .unusable
        );
        assert!(
            !parse(&format!(
                "removed = [{}]\n",
                list(patina_docks::MAX_REMOVED)
            ))
            .unusable
        );
        assert!(
            parse(&format!(
                "removed = [{}]\n",
                list(patina_docks::MAX_REMOVED + 1)
            ))
            .unusable
        );
        let mut docks = String::from("[docks]\n");
        for n in 0..=MAX_DOCKS {
            docks.push_str(&format!("\"v{n}\" = \"left\"\n"));
        }
        assert!(parse(&docks).unusable);
    }

    #[test]
    fn hostile_text_never_panics() {
        let long = format!("top = [\"{}:x\"]\n", "a".repeat(100_000));
        let read = parse(&long);
        assert!(read.stored.layout.top.is_empty());
        assert_eq!(read.dropped, 1);
        for text in [
            "\0\0\0",
            "top = [\"a\u{202e}b:c\"]\n",
            "top = [\"plugin.:x\", \"plugin..x:y\", \":\", \"::\"]\n",
            "top = [\"a\nb:c\"]\n",
            "= true\n",
            "[[top]]\nx = 1\n",
            "[docks]\n[docks]\n\"a\" = \"left\"\n",
        ] {
            let _ = parse(text);
        }
    }

    #[test]
    fn the_file_is_written_atomically_read_back_and_set_aside_when_broken() {
        let dir = TempDir::new();
        let path = dir.path().join(FILE);
        assert_eq!(load(&path), Read::default(), "no file: the defaults");
        save(&path, &sample()).unwrap();
        assert_eq!(load(&path).stored, sample());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only the owner reads it");
        }
        std::fs::write(&path, "version = 7\n").unwrap();
        let read = load(&path);
        assert!(read.unusable && read.stored == Stored::default());
        assert!(!path.exists());
        let broken = dir.path().join("bars.toml.broken");
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), "version = 7\n");
        save(&path, &sample()).unwrap();
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), "version = 7\n");
        // Too large and not UTF-8 are broken as well.
        std::fs::write(&path, vec![b'#'; usize::try_from(MAX_FILE).unwrap() + 1]).unwrap();
        assert!(load(&path).unusable);
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(load(&path).unusable);
    }
}
