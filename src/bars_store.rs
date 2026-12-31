// SPDX-License-Identifier: GPL-3.0-or-later
//! The order of the bar items and the side of the sidebar views, kept in `bars.toml` beside
//! `config.toml` (customise mode, `docs/customize.md`).
//!
//! The file is not trusted: at most [`MAX_FILE`] bytes, the TOML subset of `config.rs`, one line
//! `version = 1`, one array per bar (`top`, `pane_header`, `pane_footer`, `status`, `removed`)
//! of `"<owner>:<item>"` strings, a table `[docks]` of `"<view id>" = "left"|"right"|"pane"|"tab"`
//! and a table `[dock_width]` with `left` and `right` in pixels (clamped to
//! [`MIN_WIDTH`]..=[`MAX_WIDTH`]). An entry with a bad id, a bad place or a repeat is dropped
//! and counted; a file with bad syntax, of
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
/// The most views with a place of their own.
pub const MAX_DOCKS: usize = 128;
/// The narrowest and the widest a dock may be (unscaled pixels); what is read is clamped to it.
pub const MIN_WIDTH: u32 = 240;
pub const MAX_WIDTH: u32 = 1200;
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
    /// The index in [`Stored::width`].
    pub fn index(self) -> usize {
        match self {
            Side::Left => 0,
            Side::Right => 1,
        }
    }
}

/// Where a view of a plugin or a built-in panel lives: in the left or the right dock, as a pane
/// of the layout or as a tab of its own. Built-in panels only use the docks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Left,
    Right,
    Pane,
    Tab,
}

impl Place {
    pub const ALL: [Place; 4] = [Place::Left, Place::Right, Place::Pane, Place::Tab];

    fn name(self) -> &'static str {
        match self {
            Place::Left => "left",
            Place::Right => "right",
            Place::Pane => "pane",
            Place::Tab => "tab",
        }
    }

    /// The edge, for the docks.
    pub fn side(self) -> Option<Side> {
        match self {
            Place::Left => Some(Side::Left),
            Place::Right => Some(Side::Right),
            Place::Pane | Place::Tab => None,
        }
    }
}

impl From<Side> for Place {
    fn from(side: Side) -> Place {
        match side {
            Side::Left => Place::Left,
            Side::Right => Place::Right,
        }
    }
}

/// `width` clamped to the limits of a dock.
pub fn clamp_width(width: f32) -> u32 {
    if width.is_finite() {
        (width.round().max(0.0) as u32).clamp(MIN_WIDTH, MAX_WIDTH)
    } else {
        MIN_WIDTH
    }
}

/// What the user set in customise mode.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub layout: BarLayout,
    /// View id (`files.tree`, `plugin.alarm.panel`) -> place; a view not in it stands where it asks.
    pub docks: BTreeMap<String, Place>,
    /// The width the user dragged the left and the right dock to (unscaled pixels).
    pub width: [Option<u32>; 2],
}

/// The part of the file a line belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Root,
    Docks,
    Width,
    /// A table Patina does not know: skipped.
    Other,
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
    let (mut section, mut version_seen) = (Section::Root, false);
    let mut tables: HashSet<String> = HashSet::new();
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
            Line::Table(name) if name == "docks" && tables.insert(name.clone()) => {
                section = Section::Docks;
            }
            Line::Table(name) if name == "dock_width" && tables.insert(name.clone()) => {
                section = Section::Width;
            }
            Line::Table(_) | Line::TableArray(_) => {
                section = Section::Other;
                read.dropped += 1;
            }
            Line::Pair(key, value) if section == Section::Width => match (key.as_str(), value) {
                ("left" | "right", Value::Int(n)) if n > 0 => {
                    let side = if key == "left" {
                        Side::Left
                    } else {
                        Side::Right
                    };
                    let n = u32::try_from(n).unwrap_or(MAX_WIDTH);
                    read.stored.width[side.index()] = Some(n.clamp(MIN_WIDTH, MAX_WIDTH));
                }
                _ => read.dropped += 1,
            },
            Line::Pair(key, value) if section == Section::Docks => {
                let place = match value {
                    Value::Str(s) => Place::ALL.into_iter().find(|p| p.name() == s),
                    _ => None,
                };
                match place {
                    Some(place) if valid_id(&key) => {
                        if read.stored.docks.len() >= MAX_DOCKS
                            && !read.stored.docks.contains_key(&key)
                        {
                            return unusable(read);
                        }
                        read.stored.docks.insert(key, place);
                    }
                    _ => read.dropped += 1,
                }
            }
            Line::Pair(..) | Line::ArrayStart(..) if section == Section::Other => {}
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
        for (view, place) in &stored.docks {
            out.push_str(&format!(
                "{} = {}\n",
                config::quote(view),
                config::quote(place.name())
            ));
        }
    }
    if stored.width.iter().any(Option::is_some) {
        out.push_str("\n[dock_width]\n");
        for (key, width) in [("left", stored.width[0]), ("right", stored.width[1])] {
            if let Some(width) = width {
                out.push_str(&format!("{key} = {}\n", clamp_width(width as f32)));
            }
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
        s.docks.insert("plugin.alarm.panel".into(), Place::Left);
        s.docks.insert("plugin.other.panel".into(), Place::Right);
        s.docks.insert("plugin.alarm.board".into(), Place::Pane);
        s.docks.insert("plugin.alarm.tab".into(), Place::Tab);
        s.width = [Some(420), None];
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
    fn the_places_and_widths_are_read_strictly() {
        let read = parse(
            "[docks]\n\"a.b\" = \"pane\"\n\"a.c\" = \"tab\"\n\"a.d\" = \"Left\"\n\"a.e\" = \"top\"\n\
             [dock_width]\nleft = 10\nright = 99999\ncentre = 300\nleft = \"wide\"\nright = -5\nright = 2.5\n",
        );
        assert_eq!(read.stored.docks.get("a.b"), Some(&Place::Pane));
        assert_eq!(read.stored.docks.get("a.c"), Some(&Place::Tab));
        assert_eq!(read.stored.docks.len(), 2);
        assert_eq!(
            read.stored.width,
            [Some(MIN_WIDTH), Some(MAX_WIDTH)],
            "clamped, and what is not a whole positive number is dropped"
        );
        // "Left", "top", centre, "wide", -5, 2.5
        assert_eq!(read.dropped, 6);
        assert!(!read.unusable);
        // a table twice: the second is not read
        let read = parse("[dock_width]\nleft = 300\n[dock_width]\nright = 400\n");
        assert_eq!(read.stored.width, [Some(300), None]);
        assert_eq!(clamp_width(f32::NAN), MIN_WIDTH);
        assert_eq!(clamp_width(1.0e9), MAX_WIDTH);
        assert_eq!(clamp_width(333.4), 333);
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
    fn any_state_that_fits_is_written_and_read_back_exactly() {
        let mut r = Rng(1);
        let owners = ["core", "ai", "plugin.alarm-list", "files"];
        for n in 0..500 {
            let mut s = Stored::default();
            let mut used = HashSet::new();
            for list in 0..4 {
                for _ in 0..r.below(6) {
                    let item = ItemRef {
                        owner: ModuleId(owners[r.below(4)].to_owned()),
                        item: format!("i{}", r.below(20)),
                    };
                    if used.insert(item.clone()) {
                        match list {
                            0 => s.layout.top.push(item),
                            1 => s.layout.pane_header.push(item),
                            2 => s.layout.pane_footer.push(item),
                            _ => s.layout.status.push(item),
                        }
                    }
                }
            }
            for _ in 0..r.below(4) {
                let item = ItemRef {
                    owner: ModuleId(owners[r.below(4)].to_owned()),
                    item: format!("i{}", r.below(20)),
                };
                if used.insert(item.clone()) {
                    s.layout.removed.push(item);
                }
            }
            for _ in 0..r.below(5) {
                s.docks.insert(
                    format!("{}.v{}", owners[r.below(4)], r.below(4)),
                    Place::ALL[r.below(4)],
                );
            }
            for w in &mut s.width {
                if r.below(2) == 0 {
                    *w = Some(MIN_WIDTH + r.below((MAX_WIDTH - MIN_WIDTH) as usize + 1) as u32);
                }
            }
            let read = parse(&serialize(&s));
            assert_eq!(read.stored, s, "#{n}");
            assert!(!read.unusable && read.dropped == 0, "#{n}");
        }
    }

    #[test]
    fn a_damaged_file_gives_a_valid_state_that_writes_back_the_same() {
        let mut r = Rng(2);
        let mut s = sample();
        s.width = [Some(300), Some(500)];
        let base = serialize(&s);
        let bytes = base.as_bytes();
        for i in 0..bytes.len() {
            for edit in 0..3 {
                let mut v = bytes.to_vec();
                match edit {
                    0 => v[i] = b"\"=[]#\n.0x:\xc3"[r.below(11)],
                    1 => {
                        v.remove(i);
                    }
                    _ => v.truncate(i),
                }
                let Ok(text) = String::from_utf8(v) else {
                    continue;
                };
                let read = parse(&text);
                read.stored
                    .layout
                    .validate()
                    .expect("a kept layout is valid");
                for w in read.stored.width.iter().flatten() {
                    assert!((MIN_WIDTH..=MAX_WIDTH).contains(w));
                }
                if read.unusable {
                    assert_eq!(read.stored, Stored::default());
                }
                let again = parse(&serialize(&read.stored));
                assert_eq!(again.stored, read.stored, "from {text:?}");
                assert_eq!(again.dropped, 0);
            }
        }
    }
}
