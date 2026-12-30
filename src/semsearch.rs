// SPDX-License-Identifier: GPL-3.0-or-later
//! The semantic search's sources: what of the input history, the evidence logs and the case
//! files goes into the index (see `search_index.rs`), piece by piece, and how a result finds
//! its piece again. The application's side (embedding through the AI gate, the panel) is
//! `semsearch_app.rs`; see `docs/semantic-search.md`.
//!
//! * The input history (`editor/history.rs`): one piece per command, per host.
//! * Evidence logs (`evidence/`): one piece per command with the start of its output, and the
//!   output without a command in pieces of [`OUTPUT_LINES`] lines. Logs of the old "Record
//!   output" format are left out.
//! * Case files (`case/`): one piece per entry (its title and text).
//!
//! Everything here is bounded: a piece is at most [`PIECE_CHARS`] characters, a log or case
//! file is read only up to its own limit (64 MiB), and one run reads at most
//! [`MAX_SCAN_BYTES`] of files that changed (the rest follows in the next run). Files are only
//! read, never changed. Blocking: on a background thread.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::editor::history;
use crate::modules::case::evidence::format::{self, LogKind, Part, Record};
use crate::modules::case::evidence::store;
use crate::modules::case::file as case;
use crate::search_index::{Entry, Kind, Source};

/// The longest piece (characters); the rest is not embedded.
pub const PIECE_CHARS: usize = 1500;
/// Output lines in a piece.
pub const OUTPUT_LINES: usize = 40;
/// The most bytes of changed files one run reads.
pub const MAX_SCAN_BYTES: u64 = 256 << 20;

/// The palette's entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// "Semantic search…": the panel.
    Open,
    /// "Delete search index…": the panel with the question.
    DeleteIndex,
}

/// A piece of a source with its pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub entry: Entry,
    pub text: String,
}

/// Where the evidence logs and the case files are (`None`: no folder).
#[derive(Clone, Debug, Default)]
pub struct Folders {
    pub evidence: Option<PathBuf>,
    pub cases: Option<PathBuf>,
}

/// The input history as the scan gets it: hosts with their commands.
pub type History = Vec<(String, Vec<history::Entry>)>;

/// 64 bits of the SHA-256 of `text`.
pub fn fingerprint(text: &str) -> u64 {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, text.as_bytes());
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&digest.as_ref()[..8]);
    u64::from_le_bytes(bytes)
}

fn piece(kind: Kind, source: &str, loc: u64, at: u64, text: &str) -> Option<Piece> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let text: String = text.chars().take(PIECE_CHARS).collect();
    Some(Piece {
        entry: Entry {
            kind,
            source: source.to_owned(),
            loc,
            at,
            fp: fingerprint(&text),
        },
        text,
    })
}

/// The pieces of the input history.
pub fn history_pieces(history: &History) -> Vec<Piece> {
    history
        .iter()
        .flat_map(|(host, entries)| {
            entries.iter().filter_map(move |entry| {
                piece(
                    Kind::History,
                    host,
                    entry.at,
                    entry.at.saturating_mul(1000),
                    &entry.command,
                )
            })
        })
        .collect()
}

/// The text of output records, one per line.
fn output_text(records: &[Record], out: &mut String) {
    for record in records {
        match record {
            Record::Output { text, .. } => {
                out.push('\n');
                *out += text;
            }
            Record::More { text, .. } => *out += text,
            _ => {}
        }
        if out.len() > PIECE_CHARS * 4 {
            break;
        }
    }
}

/// The pieces of the evidence log `name` (none of the old format).
pub fn evidence_pieces(name: &str, log: &format::Log) -> Vec<Piece> {
    if log.kind != LogKind::Evidence {
        return Vec::new();
    }
    let mut pieces = Vec::new();
    let records = &log.records;
    for part in format::parts(log) {
        match part {
            Part::Block {
                records: range,
                at,
                command,
                ..
            } => {
                let mut text = format!("$ {command}");
                let end = range.end.min(range.start + 1 + OUTPUT_LINES);
                output_text(&records[range.start + 1..end], &mut text);
                pieces.extend(piece(Kind::Evidence, name, range.start as u64, at, &text));
            }
            Part::Loose { records: range, .. } => {
                let mut start = range.start;
                while start < range.end {
                    let end = range.end.min(start + OUTPUT_LINES);
                    let mut text = String::new();
                    output_text(&records[start..end], &mut text);
                    pieces.extend(piece(
                        Kind::Evidence,
                        name,
                        start as u64,
                        records[start].at(),
                        &text,
                    ));
                    start = end;
                }
            }
        }
    }
    pieces
}

/// The pieces of the case file `name`.
pub fn case_pieces(name: &str, case: &case::Case) -> Vec<Piece> {
    case.entries
        .iter()
        .filter_map(|entry| {
            let text = format!("{}\n{}", entry.title, entry.text);
            piece(
                Kind::Case,
                name,
                entry.seq,
                entry.when.unwrap_or(entry.at),
                &text,
            )
        })
        .collect()
}

/// A file's size and last change (milliseconds), without following a link.
fn stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    meta.is_file().then_some((meta.len(), modified))
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name()?.to_str().map(str::to_owned)
}

/// The evidence logs of `folder` (names and paths, newest first).
fn evidence_files(folder: Option<&Path>) -> Vec<(String, PathBuf)> {
    let listed = folder.map(|folder| store::list(folder, &[]));
    listed
        .and_then(Result::ok)
        .unwrap_or_default()
        .into_iter()
        .filter(|summary| summary.kind == LogKind::Evidence)
        .filter_map(|summary| Some((file_name(&summary.path)?, summary.path)))
        .collect()
}

/// The case files of `folder` (names and paths, newest first).
fn case_files(folder: Option<&Path>) -> Vec<(String, PathBuf)> {
    let listed = folder.map(case::store::list);
    listed
        .and_then(Result::ok)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|summary| Some((file_name(&summary.path)?, summary.path)))
        .collect()
}

/// The pieces of one file.
fn file_pieces(kind: Kind, name: &str, path: &Path) -> Option<Vec<Piece>> {
    match kind {
        Kind::Evidence => store::read_log(path)
            .ok()
            .map(|log| evidence_pieces(name, &log)),
        Kind::Case => case::store::load(path)
            .ok()
            .map(|case| case_pieces(name, &case)),
        Kind::History => None,
    }
}

/// What an incremental run has to do.
#[derive(Debug, Default)]
pub struct Plan {
    /// Pieces not in the index yet, newest first.
    pub new: Vec<Piece>,
    /// The index's entries that stay (their source did not change, or the piece is still
    /// there); every other one goes.
    pub keep: HashSet<Entry>,
    /// The files as they were read now.
    pub sources: Vec<Source>,
    /// Changed files left for the next run (the run read [`MAX_SCAN_BYTES`] already).
    pub left: usize,
}

/// Compares the sources with the index (`known`: the files as they were read last time,
/// `indexed`: its entries): what is new, what stays. A file that did not change is not read.
pub fn scan(
    known: &[Source],
    indexed: &HashSet<Entry>,
    history: &History,
    folders: &Folders,
) -> Plan {
    let mut plan = Plan::default();
    let take = |plan: &mut Plan, pieces: Vec<Piece>| {
        for piece in pieces {
            if indexed.contains(&piece.entry) {
                plan.keep.insert(piece.entry);
            } else {
                plan.new.push(piece);
            }
        }
    };
    take(&mut plan, history_pieces(history));
    let known: HashMap<(Kind, &str), &Source> = known
        .iter()
        .map(|source| ((source.kind, source.name.as_str()), source))
        .collect();
    let mut budget = MAX_SCAN_BYTES;
    let files = evidence_files(folders.evidence.as_deref())
        .into_iter()
        .map(|(name, path)| (Kind::Evidence, name, path))
        .chain(
            case_files(folders.cases.as_deref())
                .into_iter()
                .map(|(name, path)| (Kind::Case, name, path)),
        );
    for (kind, name, path) in files {
        let Some((size, modified)) = stamp(&path) else {
            continue;
        };
        let source = Source {
            kind,
            name: name.clone(),
            size,
            modified,
        };
        if known.get(&(kind, name.as_str())) == Some(&&source) {
            plan.keep.extend(
                indexed
                    .iter()
                    .filter(|entry| entry.kind == kind && entry.source == name)
                    .cloned(),
            );
            plan.sources.push(source);
            continue;
        }
        if size > budget {
            plan.left += 1;
            continue;
        }
        budget -= size;
        if let Some(pieces) = file_pieces(kind, &name, &path) {
            take(&mut plan, pieces);
            plan.sources.push(source);
        }
    }
    plan.new.sort_by(|a, b| b.entry.at.cmp(&a.entry.at));
    plan
}

/// What a result opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The command goes into the input (never with Enter).
    History(String),
    /// The evidence log in a viewer, at the line of this record.
    Evidence { path: PathBuf, record: usize },
    /// The case file on the card, at this entry.
    Case { path: PathBuf, seq: u64 },
}

/// A result as the panel lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub kind: Kind,
    /// The host of the history (`""`: this computer), the log's host or pane (else its file
    /// name), or the case's ID and title.
    pub source: String,
    /// Milliseconds, UTC.
    pub at: u64,
    pub score: f32,
    /// The piece's text as it is now.
    pub text: String,
    pub target: Target,
    /// The hosts and users its source names (presentation mode masks them).
    pub hosts: Vec<String>,
    pub users: Vec<String>,
}

/// The pieces of `found` (best first) as they are now in their sources; a piece that is gone
/// or changed since it was indexed is left out.
pub fn resolve(found: &[(Entry, f32)], history: &History, folders: &Folders) -> Vec<Hit> {
    let mut pieces: HashMap<(Kind, String), Vec<Piece>> = HashMap::new();
    let mut titles: HashMap<String, String> = HashMap::new();
    let mut names: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
    let mut hits = Vec::new();
    for (entry, score) in found {
        let key = (entry.kind, entry.source.clone());
        let folder = match entry.kind {
            Kind::History => None,
            Kind::Evidence => folders.evidence.as_deref(),
            Kind::Case => folders.cases.as_deref(),
        };
        // Only a plain file name in its own folder.
        let path = folder
            .filter(|_| {
                !entry.source.is_empty()
                    && Path::new(&entry.source).file_name() == Some(entry.source.as_ref())
            })
            .map(|folder| folder.join(&entry.source));
        let list = pieces.entry(key).or_insert_with(|| match entry.kind {
            Kind::History => history_pieces(
                &history
                    .iter()
                    .filter(|(host, _)| *host == entry.source)
                    .cloned()
                    .collect(),
            ),
            Kind::Case => {
                let case = path
                    .as_deref()
                    .and_then(|path| case::store::load(path).ok());
                if let Some(case) = &case {
                    titles.insert(
                        entry.source.clone(),
                        format!("{} · {}", case.id(), case.title()),
                    );
                    let (mut hosts, mut users) = (Vec::new(), Vec::new());
                    for entry in &case.entries {
                        for (list, name) in [(&mut hosts, &entry.host), (&mut users, &entry.user)] {
                            if !name.is_empty() && !list.contains(name) {
                                list.push(name.clone());
                            }
                        }
                    }
                    names.insert(entry.source.clone(), (hosts, users));
                }
                case.map(|case| case_pieces(&entry.source, &case))
                    .unwrap_or_default()
            }
            Kind::Evidence => {
                let log = path.as_deref().and_then(|path| store::read_log(path).ok());
                if let Some(log) = &log {
                    // The log's host (else its pane), as the evidence log card names it.
                    let header = &log.header;
                    if let Some(name) = header.host.clone().or(header.pane.clone()) {
                        titles.insert(entry.source.clone(), name);
                    }
                    names.insert(entry.source.clone(), format::hosts_and_users(log));
                }
                log.map(|log| evidence_pieces(&entry.source, &log))
                    .unwrap_or_default()
            }
        });
        let Some(piece) = list.iter().find(|piece| piece.entry == *entry) else {
            continue;
        };
        let target = match (entry.kind, path) {
            (Kind::History, _) => Target::History(piece.text.clone()),
            (Kind::Evidence, Some(path)) => Target::Evidence {
                path,
                record: entry.loc as usize,
            },
            (Kind::Case, Some(path)) => Target::Case {
                path,
                seq: entry.loc,
            },
            _ => continue,
        };
        hits.push(Hit {
            kind: entry.kind,
            source: titles
                .get(&entry.source)
                .filter(|_| entry.kind != Kind::History)
                .cloned()
                .unwrap_or_else(|| entry.source.clone()),
            at: entry.at,
            score: *score,
            text: piece.text.clone(),
            target,
            hosts: match entry.kind {
                Kind::History => vec![entry.source.clone()],
                _ => names
                    .get(&entry.source)
                    .map(|n| n.0.clone())
                    .unwrap_or_default(),
            },
            users: names
                .get(&entry.source)
                .map(|n| n.1.clone())
                .unwrap_or_default(),
        });
    }
    hits
}

/// The evidence log at `path` as the viewer shows it (its lines as written) and the line
/// (from 1) where record `record` starts; `true` when the log was cut (larger than is read).
pub fn evidence_view(path: &Path, record: usize) -> std::io::Result<(String, usize, bool)> {
    let log = store::read_log(path)?;
    let mut text = format::header_text(&log.header);
    let mut line = 1;
    for (index, entry) in log.records.iter().enumerate() {
        if index == record {
            line = text.lines().count() + 1;
        }
        format::write_record(entry, &mut text);
    }
    if let Some(ended) = log.ended {
        text += &format::footer_text(ended);
    }
    Ok((text, line, log.cut))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const LOG: &str = "# Patina evidence log 1\n\
        # Started: 2026-12-25T09:59:58.000Z\n\
        # Host: db-live-1.example.com\n\
        2026-12-25T10:00:01.123Z $ df -h\n\
        2026-12-25T10:00:01.130Z | /dev/sda1 100% full disk\n\
        2026-12-25T10:00:01.300Z = 1 177\n\
        2026-12-25T10:00:09.500Z @ host db-live-2\n\
        2026-12-25T10:00:10.000Z $ systemctl restart nginx\n\
        2026-12-25T10:00:10.200Z = 0 200\n";

    #[test]
    fn logs_are_cut_into_commands_with_their_output() {
        let log = format::parse(LOG);
        let pieces = evidence_pieces("a.log", &log);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].text, "$ df -h\n/dev/sda1 100% full disk");
        assert_eq!(
            (pieces[0].entry.loc, pieces[0].entry.kind),
            (0, Kind::Evidence)
        );
        // The context record is loose output without text: no piece. The next command is.
        assert_eq!(pieces[1].text, "$ systemctl restart nginx");
        assert_eq!(pieces[1].entry.loc, 4);
        let legacy = format::parse("# Patina output log\nhello\n");
        assert!(evidence_pieces("old.log", &legacy).is_empty());
        let (text, line, cut) = {
            let dir = crate::test_dir::TempDir::new();
            let path = dir.join("a.log");
            std::fs::write(&path, LOG).unwrap();
            evidence_view(&path, 4).unwrap()
        };
        assert!(!cut);
        assert_eq!(
            text.lines().nth(line - 1),
            Some("2026-12-25T10:00:10.000Z $ systemctl restart nginx")
        );
    }

    #[test]
    fn pieces_are_bounded_and_fingerprinted() {
        let long = "x".repeat(PIECE_CHARS * 2);
        let history: History = vec![(
            "web01".into(),
            vec![
                history::Entry {
                    at: 5,
                    command: long.clone(),
                },
                history::Entry {
                    at: 6,
                    command: "   ".into(),
                },
            ],
        )];
        let pieces = history_pieces(&history);
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].text.chars().count(), PIECE_CHARS);
        assert_eq!(pieces[0].entry.at, 5000);
        assert_eq!(pieces[0].entry.fp, fingerprint(&pieces[0].text));
        assert_ne!(fingerprint("a"), fingerprint("b"));
    }

    #[test]
    fn a_scan_reads_only_what_changed_and_results_find_their_pieces_again() {
        let dir = crate::test_dir::TempDir::new();
        let logs = dir.join("logs");
        std::fs::create_dir(&logs).unwrap();
        std::fs::set_permissions(&logs, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let name = "web-1-20261225-095958.log";
        std::fs::write(logs.join(name), LOG).unwrap();
        let (cases, case) = {
            let folder = case::store::folder(&logs);
            let (path, case) =
                case::store::create(&folder, "INC-7", "Disk full on db", 1_000).unwrap();
            (folder, (path, case))
        };
        let folders = Folders {
            evidence: Some(logs.clone()),
            cases: Some(cases),
        };
        let history: History = vec![(
            String::new(),
            vec![history::Entry {
                at: 9,
                command: "cargo test".into(),
            }],
        )];
        let plan = scan(&[], &HashSet::new(), &history, &folders);
        assert_eq!(plan.new.len(), 4);
        assert_eq!(plan.sources.len(), 2);
        assert!(plan.keep.is_empty());
        // Indexed now: an unchanged file is kept without being read.
        let indexed: HashSet<Entry> = plan.new.iter().map(|piece| piece.entry.clone()).collect();
        let again = scan(&plan.sources, &indexed, &history, &folders);
        assert!(again.new.is_empty());
        assert_eq!(again.keep, indexed);
        // A forgotten history entry goes.
        let again = scan(&plan.sources, &indexed, &Vec::new(), &folders);
        assert_eq!(again.keep.len(), 3);
        // Results: the pieces as they are now, with what they open.
        let found: Vec<(Entry, f32)> = plan
            .new
            .iter()
            .map(|piece| (piece.entry.clone(), 0.5))
            .collect();
        let hits = resolve(&found, &history, &folders);
        assert_eq!(hits.len(), 4);
        let case_hit = hits.iter().find(|hit| hit.kind == Kind::Case).unwrap();
        assert_eq!(case_hit.source, "INC-7 · Disk full on db");
        assert_eq!(
            case_hit.target,
            Target::Case {
                path: case.0.clone(),
                seq: 1
            }
        );
        let history_hit = hits.iter().find(|hit| hit.kind == Kind::History).unwrap();
        assert_eq!(history_hit.target, Target::History("cargo test".into()));
        // A changed log: its old pieces are not found any more.
        std::fs::write(logs.join(name), LOG.replace("df -h", "du -sh")).unwrap();
        let hits = resolve(&found, &history, &folders);
        assert_eq!(
            hits.iter().filter(|hit| hit.kind == Kind::Evidence).count(),
            1
        );
        // A name that is not a plain file name never leaves the folder.
        let mut outside = found[0].0.clone();
        outside.kind = Kind::Evidence;
        outside.source = "../logs/x.log".into();
        assert!(resolve(&[(outside, 1.0)], &history, &folders).is_empty());
    }
}
