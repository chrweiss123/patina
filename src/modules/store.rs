// SPDX-License-Identifier: GPL-3.0-or-later
//! Which modules the user switched on or off, kept in `modules.toml` beside `config.toml`.
//!
//! The file lists only the modules whose state differs from what the module brings (a built-in
//! module is on by default, a plugin is off), so a module that is new in a later version starts
//! as it should. It is not trusted: size-limited, read as the TOML subset of `config.rs`, one
//! table `[modules]` of `"<id>" = true|false`. A line that is no TOML, a file of another version
//! or a file with more than [`MAX_ENTRIES`] entries is unusable as a whole: it is renamed to
//! `modules.toml.broken` (a later save does not destroy it) and Patina starts with the defaults.
//! A single entry with a bad id or a value that is no yes/no is dropped and counted; a module
//! named twice with different answers is off (the stricter side).
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use patina_ids::valid_id;

use crate::config::{self, parse_line, Line, Value};

/// The most the file may hold.
pub const MAX_FILE: u64 = 64 << 10;
/// The most entries; a file with more is unusable.
pub const MAX_ENTRIES: usize = 512;
const VERSION: i64 = 1;
/// The name of the file beside the config file.
pub const FILE: &str = "modules.toml";

/// The user's choices: module id -> on or off.
pub type Choices = BTreeMap<String, bool>;

/// What was read.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Read {
    pub choices: Choices,
    /// Entries that were not taken (a bad id, a value that is no yes/no, another table).
    pub dropped: usize,
    /// The file as a whole cannot be used.
    pub unusable: bool,
}

/// Reads the text of a `modules.toml`. Never fails: what cannot be taken is dropped and counted.
pub fn parse(text: &str) -> Read {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut read = Read::default();
    let mut table = false;
    let mut other_table = false;
    let mut version_seen = false;
    let unusable = |mut read: Read| {
        read.choices.clear();
        read.unusable = true;
        read
    };
    for line in text.lines() {
        let Some(line) = parse_line(line) else {
            return unusable(read);
        };
        match line {
            Line::Blank => {}
            Line::Table(name) if name == "modules" && !table => {
                table = true;
                other_table = false;
            }
            Line::Table(_) | Line::TableArray(_) => {
                other_table = true;
                table = false;
                read.dropped += 1;
            }
            Line::Pair(key, value) if table => match (valid_key(&key), value) {
                (true, Value::Bool(on)) => {
                    if read.choices.len() >= MAX_ENTRIES && !read.choices.contains_key(&key) {
                        return unusable(read);
                    }
                    // Named twice: the stricter answer.
                    let entry = read.choices.entry(key).or_insert(on);
                    *entry &= on;
                }
                _ => read.dropped += 1,
            },
            Line::Pair(..) if other_table => {}
            Line::Pair(key, value) if key == "version" && !version_seen => {
                version_seen = true;
                // A file of another version is not read: it may mean more than we know.
                if !matches!(value, Value::Int(VERSION)) {
                    return unusable(read);
                }
            }
            Line::Pair(..) | Line::ArrayStart(..) => return unusable(read),
        }
    }
    read
}

/// A module id as it may stand in the file: a built-in id or `plugin.<id>`, ASCII, short.
fn valid_key(key: &str) -> bool {
    key.len() <= 96 && valid_id(key)
}

/// The text of a `modules.toml` for these choices.
pub fn serialize(choices: &Choices) -> String {
    let mut out = String::from(
        "# Patina modules: the modules you switched on or off. Change them in Settings → Modules.\n\
         # Patina rewrites this file; invalid entries are dropped when it reads.\n",
    );
    out.push_str(&format!("version = {VERSION}\n\n[modules]\n"));
    for (id, on) in choices {
        out.push_str(&format!("{} = {on}\n", config::quote(id)));
    }
    out
}

/// Reads the file at `path`. A missing file is no choices. A file that cannot be used is renamed
/// to `modules.toml.broken` and `unusable` is set.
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

/// Whether the user switched the built-in module `id` off in the file at `path`. For the session
/// service, which has no app: it only reads (it never moves a bad file aside; one that cannot be
/// used counts as no choice, as at the start of the app).
pub fn switched_off(path: &Path, id: &str) -> bool {
    config::read_bounded(path, MAX_FILE)
        .ok()
        .flatten()
        .map(|text| parse(&text))
        .is_some_and(|read| !read.unusable && read.choices.get(id) == Some(&false))
}

/// Moves a file Patina cannot read out of the way, so that a later save does not destroy it.
fn set_aside(path: &Path) {
    let mut name = path.as_os_str().to_owned();
    name.push(".broken");
    let _ = std::fs::rename(path, PathBuf::from(name));
}

/// Writes the choices atomically (mode 600).
pub fn save(path: &Path, choices: &Choices) -> std::io::Result<()> {
    let text = serialize(choices);
    config::write_atomic(path, |file| file.write_all(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn choices(list: &[(&str, bool)]) -> Choices {
        list.iter()
            .map(|(id, on)| ((*id).to_owned(), *on))
            .collect()
    }

    #[test]
    fn what_is_written_is_read_back() {
        let all = choices(&[
            ("clipboard", false),
            ("plugin.alarm-list", true),
            ("ai", true),
        ]);
        let read = parse(&serialize(&all));
        assert_eq!(
            read,
            Read {
                choices: all,
                dropped: 0,
                unusable: false
            }
        );
    }

    #[test]
    fn a_bad_entry_is_dropped_and_the_rest_stays() {
        let read = parse(
            "version = 1\n[modules]\n\"clipboard\" = false\n\"Bad Id\" = true\n\"ai\" = \"yes\"\n\"files\" = 1\n\"../x\" = true\n",
        );
        assert_eq!(read.choices, choices(&[("clipboard", false)]));
        assert_eq!(read.dropped, 4);
        assert!(!read.unusable);
        // Another table and its keys are counted and ignored.
        let read = parse("[modules]\n\"ai\" = false\n[other]\nx = 1\n[[more]]\ny = 2\n");
        assert_eq!(read.choices, choices(&[("ai", false)]));
        assert_eq!(read.dropped, 2);
        // A second [modules] table is not read as the first (the keys after it are dropped).
        let read = parse("[modules]\n\"ai\" = false\n[modules]\n\"files\" = false\n");
        assert_eq!(read.choices, choices(&[("ai", false)]));
        assert!(read.dropped >= 1);
    }

    #[test]
    fn a_module_named_twice_is_off_when_one_says_off() {
        let read = parse(
            "[modules]\n\"ai\" = true\n\"ai\" = false\n\"files\" = false\n\"files\" = true\n",
        );
        assert_eq!(read.choices, choices(&[("ai", false), ("files", false)]));
    }

    #[test]
    fn a_file_that_cannot_be_understood_is_unusable() {
        for text in [
            "garbage without equals\n",
            "version = 2\n[modules]\n\"ai\" = false\n",
            "version = \"1\"\n",
            "\"ai\" = false\n",
            "version = 1\nversion = 1\n[modules]\n",
            "[modules\n\"ai\" = false\n",
            "[modules]\n\"ai\" = [\n",
            "[modules]\n\"ai\" = true # x\n\"files\" = tru\n",
        ] {
            let read = parse(text);
            assert!(read.unusable, "{text:?}");
            assert!(read.choices.is_empty(), "{text:?}");
        }
        // Comments, blank lines, a byte order mark and a comment after a value are fine.
        let read = parse("\u{feff}# c\n\nversion = 1 # v\n[modules] # t\n\"ai\" = false # no\n");
        assert_eq!(
            read,
            Read {
                choices: choices(&[("ai", false)]),
                dropped: 0,
                unusable: false
            }
        );
    }

    #[test]
    fn too_many_entries_make_the_file_unusable() {
        let mut text = String::from("version = 1\n[modules]\n");
        for n in 0..=MAX_ENTRIES {
            text.push_str(&format!("\"m{n}\" = false\n"));
        }
        assert!(parse(&text).unusable);
        let mut text = String::from("[modules]\n");
        for n in 0..MAX_ENTRIES {
            text.push_str(&format!("\"m{n}\" = false\n"));
        }
        assert_eq!(parse(&text).choices.len(), MAX_ENTRIES);
    }

    #[test]
    fn hostile_text_never_panics() {
        let long = format!("[modules]\n\"{}\" = true\n", "a".repeat(100_000));
        let read = parse(&long);
        assert!(read.choices.is_empty());
        assert_eq!(read.dropped, 1);
        for text in [
            "\0\0\0",
            "[modules]\n\"a\u{202e}b\" = true\n",
            "[modules]\n\"plugin.\" = true\n",
            "[modules]\n\"plugin..x\" = true\n",
            "[modules]\n\"a\nb\" = true\n",
            "[modules]\n= true\n",
            "[[modules]]\n\"ai\" = true\n",
        ] {
            let _ = parse(text);
        }
    }

    #[test]
    fn the_file_is_written_atomically_read_back_and_set_aside_when_broken() {
        let dir = TempDir::new();
        let path = dir.path().join(FILE);
        assert_eq!(load(&path), Read::default(), "no file: no choices");
        let all = choices(&[("blocks", false), ("plugin.x", true)]);
        save(&path, &all).unwrap();
        assert_eq!(load(&path).choices, all);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only the owner reads it");
        }
        // Broken: renamed, defaults, and a later save leaves the broken copy alone.
        std::fs::write(&path, "version = 7\n").unwrap();
        let read = load(&path);
        assert!(read.unusable && read.choices.is_empty());
        assert!(!path.exists());
        let broken = dir.path().join("modules.toml.broken");
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), "version = 7\n");
        save(&path, &all).unwrap();
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), "version = 7\n");
        // Too large and not UTF-8 are broken as well.
        std::fs::write(&path, vec![b'#'; usize::try_from(MAX_FILE).unwrap() + 1]).unwrap();
        assert!(load(&path).unusable);
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(load(&path).unusable);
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
    fn any_choices_that_fit_are_written_and_read_back_exactly() {
        let mut r = Rng(1);
        let words = [
            "ai",
            "files",
            "a-b",
            "x_y",
            "plugin.alarm-list",
            "plugin.a.b",
            "c0",
        ];
        for n in 0..500 {
            let mut c = Choices::new();
            for _ in 0..r.below(12) {
                c.insert(words[r.below(words.len())].to_owned(), r.below(2) == 0);
            }
            let read = parse(&serialize(&c));
            assert_eq!(read.choices, c, "#{n}");
            assert!(!read.unusable && read.dropped == 0, "#{n}");
        }
        // the largest file that still reads
        let full: Choices = (0..MAX_ENTRIES)
            .map(|i| (format!("m{i}"), i % 2 == 0))
            .collect();
        assert_eq!(parse(&serialize(&full)).choices, full);
    }

    #[test]
    fn a_damaged_file_is_unusable_or_keeps_only_valid_ids() {
        let mut r = Rng(2);
        let base = serialize(&choices(&[
            ("ai", false),
            ("plugin.alarm-list", true),
            ("files", true),
        ]));
        let bytes = base.as_bytes();
        for i in 0..bytes.len() {
            for edit in 0..3 {
                let mut v = bytes.to_vec();
                match edit {
                    0 => v[i] = b"\"=[]#\n.0x\xc3"[r.below(10)],
                    1 => {
                        v.remove(i);
                    }
                    _ => v.truncate(i),
                }
                let Ok(s) = String::from_utf8(v) else {
                    continue;
                };
                let read = parse(&s);
                if read.unusable {
                    assert!(read.choices.is_empty());
                }
                for id in read.choices.keys() {
                    assert!(valid_key(id), "{id:?} from {s:?}");
                }
                // what it kept is stable
                assert_eq!(parse(&serialize(&read.choices)).choices, read.choices);
            }
        }
    }
}
