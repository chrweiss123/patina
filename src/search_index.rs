// SPDX-License-Identifier: GPL-3.0-or-later
//! The index of the semantic search (see `semsearch.rs`): one embedding vector per piece of the
//! input history, an evidence log or a case file, with a pointer to where the piece is. The
//! index never holds the text itself: the results read it from the source again (and leave out
//! a piece that changed since).
//!
//! Two files in `$XDG_STATE_HOME/patina/search/` (folder 0700, files 0600, written atomically,
//! read without following a link and with size limits):
//!
//! * `vectors.f32`: the vectors one after the other, `dims` numbers each, f32 little-endian,
//!   normalised to length 1 (or all zero), so the cosine similarity is their dot product.
//! * `index.jsonl`: JSON lines. The first is the head, then the sources as they were when they
//!   were read (for the next, incremental run), then one entry per vector, in the order of
//!   the vectors:
//!
//! ```json
//! {"t":"head","v":1,"model":"nomic-embed-text","dims":768,"count":2,"sha256":"<hex of vectors.f32>"}
//! {"t":"source","kind":"evidence","name":"web-1-20261225-095958.log","size":5120,"modified":1798192860000}
//! {"t":"entry","kind":"history","source":"web01.example.org","loc":1766519340,"at":1766519340000,"fp":123}
//! {"t":"entry","kind":"evidence","source":"web-1-20261225-095958.log","loc":4,"at":1798192801123,"fp":456}
//! ```
//!
//! `source` is the host of the input history (`""`: this computer) or the file's name in its
//! folder; `loc` is the time of the history entry (seconds), the record of the log, or the
//! entry of the case (its `seq`); `at` the piece's time (milliseconds, UTC); `fp` a
//! fingerprint of the piece's text (64 bits of its SHA-256). The checksum in the head ties the
//! two files together: a pair that does not belong together is not read.
//!
//! Plain Rust without iced; [`parse`] is a fuzz target (`search_index`).

use std::collections::HashSet;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The value of `v` in the head.
pub const VERSION: u32 = 1;
/// The most entries (the oldest go first).
pub const MAX_ENTRIES: usize = 20_000;
/// The most numbers per vector.
pub const MAX_DIMS: usize = 8192;
/// The most sources remembered.
pub const MAX_SOURCES: usize = 10_000;
/// The largest `index.jsonl` read.
pub const MAX_META_BYTES: u64 = 16 << 20;
/// The largest `vectors.f32` read (and kept: the oldest entries go first).
pub const MAX_VECTOR_BYTES: u64 = 64 << 20;
/// Longest `source` and `model`, in bytes.
pub const MAX_NAME: usize = 512;

/// The folder in the state folder.
pub const FOLDER: &str = "search";
const META_FILE: &str = "index.jsonl";
const VECTOR_FILE: &str = "vectors.f32";

/// What a piece comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// The input history (a command).
    History,
    /// An evidence log (a command with its output, or output).
    Evidence,
    /// A case file (an entry).
    Case,
}

/// One vector's pointer.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub kind: Kind,
    pub source: String,
    pub loc: u64,
    pub at: u64,
    pub fp: u64,
}

/// A source file as it was read (an unchanged one is not read again).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub kind: Kind,
    pub name: String,
    pub size: u64,
    pub modified: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
enum Line {
    Head {
        v: u32,
        model: String,
        dims: usize,
        count: usize,
        sha256: String,
    },
    Source(Source),
    Entry(Entry),
}

/// The index in memory.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    /// The embedding model the vectors come from (another model's vectors do not compare).
    pub model: String,
    /// The length of every vector (0 while there is none).
    pub dims: usize,
    pub entries: Vec<Entry>,
    /// `entries.len() * dims` numbers.
    pub vectors: Vec<f32>,
    pub sources: Vec<Source>,
}

/// Why an index could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken(pub &'static str);

impl std::error::Error for Broken {}

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

fn name_ok(name: &str) -> bool {
    name.len() <= MAX_NAME && !name.chars().any(char::is_control)
}

/// `vector` scaled to length 1 (a zero vector stays zero).
fn normalised(vector: &[f32]) -> Vec<f32> {
    let norm = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 && norm.is_finite() {
        vector.iter().map(|x| x / norm).collect()
    } else {
        vec![0.0; vector.len()]
    }
}

impl Index {
    /// An empty index for `model`.
    pub fn new(model: &str) -> Index {
        Index {
            model: model.to_owned(),
            ..Index::default()
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn vector(&self, index: usize) -> &[f32] {
        &self.vectors[index * self.dims..(index + 1) * self.dims]
    }

    /// Adds `entry` with `vector`; `false` (nothing added) when the vector's length is not the
    /// index's, or the index is full.
    pub fn push(&mut self, entry: Entry, vector: &[f32]) -> bool {
        if self.is_empty() && self.dims == 0 && (1..=MAX_DIMS).contains(&vector.len()) {
            self.dims = vector.len();
        }
        if vector.len() != self.dims
            || vector.is_empty()
            || self.len() >= self.max_entries()
            || !name_ok(&entry.source)
        {
            return false;
        }
        self.vectors.extend(normalised(vector));
        self.entries.push(entry);
        true
    }

    /// The most entries with vectors of this length ([`MAX_ENTRIES`], or fewer for long
    /// vectors so the vector file stays within [`MAX_VECTOR_BYTES`]).
    pub fn max_entries(&self) -> usize {
        let per = (self.dims.max(1) * 4) as u64;
        MAX_ENTRIES.min((MAX_VECTOR_BYTES / per) as usize)
    }

    /// Keeps the entries `keep` says yes to.
    pub fn retain(&mut self, mut keep: impl FnMut(&Entry) -> bool) {
        let dims = self.dims;
        let mut entries = Vec::with_capacity(self.entries.len());
        let mut vectors = Vec::with_capacity(self.vectors.len());
        for (index, entry) in std::mem::take(&mut self.entries).into_iter().enumerate() {
            if keep(&entry) {
                vectors.extend_from_slice(&self.vectors[index * dims..(index + 1) * dims]);
                entries.push(entry);
            }
        }
        self.entries = entries;
        self.vectors = vectors;
        if self.entries.is_empty() {
            self.dims = 0;
        }
    }

    /// The entries as a set, to tell which pieces are indexed already.
    pub fn keys(&self) -> HashSet<Entry> {
        self.entries.iter().cloned().collect()
    }

    /// The `limit` entries most similar to `query` (cosine similarity), best first, with
    /// their similarity; nothing for a query of another length.
    pub fn search(&self, query: &[f32], limit: usize) -> Vec<(usize, f32)> {
        if query.len() != self.dims || self.dims == 0 {
            return Vec::new();
        }
        let query = normalised(query);
        let mut scored: Vec<(usize, f32)> = (0..self.len())
            .map(|index| {
                let score = self
                    .vector(index)
                    .iter()
                    .zip(&query)
                    .map(|(a, b)| a * b)
                    .sum::<f32>();
                (index, score)
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        scored.truncate(limit);
        scored
    }
}

/// The SHA-256 of the vector file's bytes.
fn checksum(bytes: &[u8]) -> String {
    crate::plugin::repo::sha256_hex(bytes)
}

fn vector_bytes(vectors: &[f32]) -> Vec<u8> {
    vectors.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// The two files' contents: `index.jsonl` and `vectors.f32`.
pub fn serialize(index: &Index) -> (String, Vec<u8>) {
    let bytes = vector_bytes(&index.vectors);
    let mut meta = String::new();
    let mut line = |line: &Line| {
        if let Ok(text) = serde_json::to_string(line) {
            meta += &text;
            meta.push('\n');
        }
    };
    line(&Line::Head {
        v: VERSION,
        model: index.model.clone(),
        dims: index.dims,
        count: index.entries.len(),
        sha256: checksum(&bytes),
    });
    for source in index.sources.iter().take(MAX_SOURCES) {
        line(&Line::Source(source.clone()));
    }
    for entry in &index.entries {
        line(&Line::Entry(entry.clone()));
    }
    (meta, bytes)
}

/// Reads an index from the two files' contents (a trust boundary: anything may be in them).
pub fn parse(meta: &[u8], vectors: &[u8]) -> Result<Index, Broken> {
    if meta.len() as u64 > MAX_META_BYTES || vectors.len() as u64 > MAX_VECTOR_BYTES {
        return Err(Broken("too large"));
    }
    let text = std::str::from_utf8(meta).map_err(|_| Broken("not UTF-8"))?;
    let mut lines = text.lines();
    let head: Line = lines
        .next()
        .and_then(|line| serde_json::from_str(line).ok())
        .ok_or(Broken("no head"))?;
    let Line::Head {
        v,
        model,
        dims,
        count,
        sha256,
    } = head
    else {
        return Err(Broken("no head"));
    };
    if v != VERSION {
        return Err(Broken("another version"));
    }
    if !name_ok(&model) || dims > MAX_DIMS || count > MAX_ENTRIES || (dims == 0) != (count == 0) {
        return Err(Broken("bad head"));
    }
    if count.checked_mul(dims).and_then(|n| n.checked_mul(4)) != Some(vectors.len()) {
        return Err(Broken("the vectors do not fit the head"));
    }
    if checksum(vectors) != sha256 {
        return Err(Broken("the vectors do not belong to the index"));
    }
    let mut index = Index {
        model,
        dims,
        ..Index::default()
    };
    for line in lines {
        match serde_json::from_str::<Line>(line).map_err(|_| Broken("a bad line"))? {
            Line::Head { .. } => return Err(Broken("a second head")),
            Line::Source(source) => {
                if !name_ok(&source.name) || index.sources.len() >= MAX_SOURCES {
                    return Err(Broken("a bad source"));
                }
                index.sources.push(source);
            }
            Line::Entry(entry) => {
                if !name_ok(&entry.source) || index.entries.len() >= count {
                    return Err(Broken("a bad entry"));
                }
                index.entries.push(entry);
            }
        }
    }
    if index.entries.len() != count {
        return Err(Broken("entries are missing"));
    }
    index.vectors = vectors
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    if index.vectors.iter().any(|x| !x.is_finite()) {
        return Err(Broken("a number that is not finite"));
    }
    Ok(index)
}

/// The folder of the index in the state folder `state`.
pub fn folder(state: &Path) -> PathBuf {
    state.join(FOLDER)
}

/// A file's bytes (no link followed, a regular file, at most `max`); `None` if it is missing.
fn read_capped(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | crate::logging::NO_FOLLOW)
        .open(path);
    let file = match opened {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(io::Error::other(Broken("too large")));
    }
    Ok(Some(bytes))
}

/// Reads the index in `folder`: `None` when there is none.
pub fn load(folder: &Path) -> io::Result<Option<Index>> {
    let Some(meta) = read_capped(&folder.join(META_FILE), MAX_META_BYTES)? else {
        return Ok(None);
    };
    let vectors = read_capped(&folder.join(VECTOR_FILE), MAX_VECTOR_BYTES)?.unwrap_or_default();
    parse(&meta, &vectors).map(Some).map_err(io::Error::other)
}

/// Writes the index into `folder` (created 0700; files 0600, each written atomically: the
/// vectors first, so a crash in between leaves a pair whose checksum does not match).
pub fn save(folder: &Path, index: &Index) -> io::Result<()> {
    let (meta, vectors) = serialize(index);
    crate::logging::write_state_file(&folder.join(VECTOR_FILE), true, |out| {
        io::Write::write_all(out, &vectors)
    })?;
    crate::logging::write_state_file(&folder.join(META_FILE), true, |out| {
        io::Write::write_all(out, meta.as_bytes())
    })
}

/// Deletes the index (its two files and the folder, if it is empty then).
pub fn delete(folder: &Path) -> io::Result<()> {
    for name in [META_FILE, VECTOR_FILE] {
        match std::fs::remove_file(folder.join(name)) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
    }
    match std::fs::remove_dir(folder) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => {
            log::warn!("the search index folder is not empty: {}", err.kind());
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn entry(kind: Kind, source: &str, loc: u64, at: u64) -> Entry {
        Entry {
            kind,
            source: source.to_owned(),
            loc,
            at,
            fp: loc * 7,
        }
    }

    pub(crate) fn sample() -> Index {
        let mut index = Index::new("nomic-embed-text");
        assert!(index.push(entry(Kind::History, "web01", 1, 1000), &[3.0, 4.0, 0.0]));
        assert!(index.push(entry(Kind::Evidence, "a.log", 4, 2000), &[0.0, 0.0, 2.0]));
        assert!(index.push(entry(Kind::Case, "INC-1.jsonl", 2, 3000), &[1.0, 1.0, 0.0]));
        index.sources.push(Source {
            kind: Kind::Evidence,
            name: "a.log".into(),
            size: 10,
            modified: 20,
        });
        index
    }

    #[test]
    fn vectors_are_normalised_and_searched_by_cosine() {
        let index = sample();
        assert_eq!(index.dims, 3);
        assert_eq!(index.vector(0), &[0.6, 0.8, 0.0]);
        let found = index.search(&[0.0, 0.0, 5.0], 2);
        assert_eq!(found[0].0, 1);
        assert!((found[0].1 - 1.0).abs() < 1e-6);
        assert_eq!(found.len(), 2);
        // Another length: nothing, and nothing is added.
        assert!(index.search(&[1.0], 5).is_empty());
        let mut index = index;
        assert!(!index.push(entry(Kind::History, "x", 9, 9), &[1.0]));
        index.retain(|entry| entry.kind != Kind::Evidence);
        assert_eq!(index.len(), 2);
        assert_eq!(index.vectors.len(), 6);
        assert_eq!(index.entries[1].kind, Kind::Case);
        index.retain(|_| false);
        assert_eq!((index.dims, index.vectors.len()), (0, 0));
    }

    #[test]
    fn the_files_round_trip_and_a_mismatch_is_refused() {
        let index = sample();
        let (meta, vectors) = serialize(&index);
        assert_eq!(parse(meta.as_bytes(), &vectors), Ok(index.clone()));
        assert!(!meta.contains("web01 ") && meta.lines().count() == 5);
        // The vectors of another index, a cut file, a changed number.
        let mut other = vectors.clone();
        other[0] ^= 1;
        assert_eq!(
            parse(meta.as_bytes(), &other),
            Err(Broken("the vectors do not belong to the index"))
        );
        assert!(parse(meta.as_bytes(), &vectors[..8]).is_err());
        let cut = meta.lines().take(4).collect::<Vec<_>>().join("\n");
        assert_eq!(
            parse(cut.as_bytes(), &vectors),
            Err(Broken("entries are missing"))
        );
        assert!(parse(b"", b"").is_err());
        assert!(parse(meta.replace("\"v\":1", "\"v\":2").as_bytes(), &vectors).is_err());
        assert!(parse(
            meta.replace("\"fp\":7", "\"fp\":7,\"text\":\"x\"")
                .as_bytes(),
            &vectors
        )
        .is_err());
        let empty = serialize(&Index::new("m"));
        assert_eq!(parse(empty.0.as_bytes(), &empty.1), Ok(Index::new("m")));
    }

    #[test]
    fn the_index_is_private_and_can_be_deleted() {
        let dir = crate::test_dir::TempDir::new();
        let folder = folder(dir.path());
        assert_eq!(load(&folder).expect("nothing yet"), None);
        save(&folder, &sample()).expect("saved");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&folder.join(META_FILE)), 0o600);
        assert_eq!(mode(&folder.join(VECTOR_FILE)), 0o600);
        assert_eq!(load(&folder).expect("read"), Some(sample()));
        delete(&folder).expect("deleted");
        assert!(!folder.exists());
        delete(&folder).expect("nothing to delete");
    }

    #[test]
    fn the_index_stays_within_its_bounds() {
        let mut index = Index::new("m");
        let long = vec![1.0; MAX_DIMS];
        assert!(index.push(entry(Kind::History, "", 0, 0), &long));
        assert_eq!(
            index.max_entries(),
            (MAX_VECTOR_BYTES / (MAX_DIMS as u64 * 4)) as usize
        );
        let mut small = Index::new("m");
        assert_eq!(small.max_entries(), MAX_ENTRIES);
        assert!(!small.push(entry(Kind::History, "", 0, 0), &[]));
        assert!(!small.push(entry(Kind::History, "a\nb", 0, 0), &[1.0]));
    }
}
