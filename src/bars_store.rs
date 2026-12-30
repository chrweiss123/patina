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
