// SPDX-License-Identifier: GPL-3.0-or-later
//! Crash detection and the restore offer.
//!
//! The Patina that owns the session (see `session_state::claim`) writes a run marker `running`
//! into its state folder at the start and removes it when it ends cleanly. A marker found at
//! the next start means the last run ended some other way (a panic, a kill, a crash of the
//! graphics driver, a power cut); `drawn 0` in it means that run never drew its first picture
//! (see `render_mode`). While "Restore session at startup" is off, the same state as
//! `session.json` is kept in `recovery.json` beside it, so a crash can still offer the tabs and
//! panes of the last session; it is removed on a clean exit too. Neither file ever holds
//! terminal output, commands or credentials.
//!
//! Marker format (at most 256 bytes; unknown lines are ignored, anything else is "no marker"):
//!
//! ```text
//! patina-running 1
//! pid 12345
//! started 1766700000
//! drawn 0
//! ```

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::session_state::Snapshot;

/// The run marker's file name in the state folder.
pub const MARKER: &str = "running";
/// The crash-recovery snapshot beside the session file (the format of `session.json`).
pub const RECOVERY: &str = "recovery.json";
/// The first line of a marker: format name and version.
const HEADER: &str = "patina-running 1";
const MAX_MARKER_BYTES: u64 = 256;

/// What the run marker says about a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marker {
    pub pid: u32,
    /// Seconds since the Unix epoch.
    pub started: u64,
    /// The run drew its first terminal picture (and kept running for a few seconds).
    pub drawn: bool,
}

/// The marker in `text`, if it is one of this format (pure; fuzzed).
pub fn parse_marker(text: &str) -> Option<Marker> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != HEADER {
        return None;
    }
    let (mut pid, mut started, mut drawn) = (None, None, None);
    for line in lines {
        let Some((key, value)) = line.trim_end().split_once(' ') else {
            continue;
        };
        match key {
            "pid" => pid = value.parse::<u32>().ok(),
            "started" => started = value.parse::<u64>().ok(),
            "drawn" => {
                drawn = match value {
                    "0" => Some(false),
                    "1" => Some(true),
                    _ => None,
                }
            }
            _ => {}
        }
    }
    Some(Marker {
        pid: pid?,
        started: started?,
        drawn: drawn?,
    })
}

/// The text of `marker` (pure; `parse_marker` reads it back).
pub fn marker_text(marker: &Marker) -> String {
    format!(
        "{HEADER}\npid {}\nstarted {}\ndrawn {}\n",
        marker.pid,
        marker.started,
        u8::from(marker.drawn)
    )
}

/// The marker in the state folder `dir` (a regular file of at most 256 bytes, never read
/// through a link), if any.
pub fn read_marker(dir: &Path) -> Option<Marker> {
    let bytes = crate::session_state::read_regular(&dir.join(MARKER), MAX_MARKER_BYTES)?;
    parse_marker(&String::from_utf8(bytes).ok()?)
}

fn write_marker(dir: &Path, marker: &Marker) -> std::io::Result<()> {
    use std::io::Write;
    let text = marker_text(marker);
    crate::logging::write_state_file(&dir.join(MARKER), false, |out| {
        out.write_all(text.as_bytes())
    })
}

/// The state folder and the marker of this run, once `begin` wrote it.
static RUN: OnceLock<(PathBuf, Marker)> = OnceLock::new();

/// The session owner at its start: returns the marker an unclean last run left in `dir`, and
/// whether a fresh one for this run (`drawn 0`) was written. `mark_drawn` and `finish_clean` act
/// on it; without it crash recovery stays off (nothing would remove `recovery.json`).
pub fn begin(dir: &Path, now: u64) -> (Option<Marker>, bool) {
    let (previous, written) = start_marker(dir, now);
    let written = match written {
        Ok(marker) => {
            let _ = RUN.set((dir.to_path_buf(), marker));
            true
        }
        Err(err) => {
            log::warn!("the run marker cannot be written ({:?})", err.kind());
            false
        }
    };
    (previous, written)
}

/// The marker in `dir` before, and the fresh one written for this run (`drawn 0`).
fn start_marker(dir: &Path, now: u64) -> (Option<Marker>, std::io::Result<Marker>) {
    let previous = read_marker(dir);
    let marker = Marker {
        pid: std::process::id(),
        started: now,
        drawn: false,
    };
    (previous, write_marker(dir, &marker).map(|()| marker))
}

/// This run drew its first picture: the marker says so (once; nothing without `begin`).
pub fn mark_drawn() {
    if let Some((dir, marker)) = RUN.get() {
        let drawn = Marker {
            drawn: true,
            ..*marker
        };
        if let Err(err) = write_marker(dir, &drawn) {
            log::warn!("the run marker cannot be updated ({:?})", err.kind());
        }
    }
}

/// The app ended cleanly (`main` after the event loop returned, while it still holds the
/// session lock): the marker and the recovery snapshot go (nothing without `begin`).
pub fn finish_clean() {
    if let Some((dir, own)) = RUN.get() {
        finish_clean_in(dir, own);
    }
}

/// `finish_clean` for the run that wrote `own` into `dir`: removes the run files only while the
/// marker there is still this run's (or gone), never the files of another Patina.
fn finish_clean_in(dir: &Path, own: &Marker) {
    match read_marker(dir) {
        Some(found) if (found.pid, found.started) != (own.pid, own.started) => {
            log::warn!("the run marker belongs to another Patina; its files stay");
        }
        _ => remove_run_files(dir),
    }
}

/// Removes the marker and `recovery.json` from `dir`; only regular files, a link in their
/// place is left alone (and never followed).
pub fn remove_run_files(dir: &Path) {
    for name in [MARKER, RECOVERY] {
        let path = dir.join(name);
        let regular = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_file());
        if regular {
            if let Err(err) = std::fs::remove_file(&path) {
                log::warn!("{name} cannot be removed ({:?})", err.kind());
            }
        }
    }
}

/// The recovery snapshot beside the session file `session_file`.
pub fn recovery_file(session_file: &Path) -> PathBuf {
    session_file.with_file_name(RECOVERY)
}

/// The session the restore offer brings back, and the file it was read from.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub snapshot: Snapshot,
    pub source: PathBuf,
}

/// Whether to offer the last session after an `unclean` end (pure apart from `load`): with
/// session restore on (`restore_on`) only when the start did not restore it already (a start
/// layout instead) – from `session.json`; with it off, from `recovery.json`. A snapshot
/// without tabs is no offer.
pub fn offer(
    unclean: bool,
    session_file: &Path,
    restore_on: bool,
    restored_at_start: bool,
    load: impl Fn(&Path) -> Option<Snapshot>,
) -> Option<Offer> {
    if !unclean || (restore_on && restored_at_start) {
        return None;
    }
    let source = if restore_on {
        session_file.to_path_buf()
    } else {
        recovery_file(session_file)
    };
    let snapshot = load(&source).filter(|snapshot| !snapshot.tabs.is_empty())?;
    Some(Offer { snapshot, source })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::session_state::testing::Layout;
    use crate::session_state::{TabOptions, TabSnap};
    use crate::test_dir::TempDir;

    #[test]
    fn the_formats_list_names_both_files() {
        use crate::formats::{spec, Kind};
        let run = spec(Kind::RunMarker);
        assert_eq!(run.file, MARKER);
        assert_eq!(HEADER, format!("{} {}", run.key, run.current));
        let recovery = spec(Kind::Recovery);
        assert_eq!(recovery.file, RECOVERY);
        assert_eq!(recovery.current, crate::session_state::VERSION);
    }

    #[test]
    fn the_fixtures_of_both_files_are_read() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/formats/pinned");
        let text = std::fs::read_to_string(dir.join(MARKER)).unwrap();
        assert_eq!(
            parse_marker(&text),
            Some(Marker {
                pid: 4242,
                started: 1_766_700_000,
                drawn: true,
            })
        );
        assert_eq!(marker_text(&parse_marker(&text).unwrap()), text);
        let snapshot = crate::session_state::load(&dir.join(RECOVERY)).expect("recovery.json");
        assert!(!snapshot.tabs.is_empty());
    }

    fn marker(drawn: bool) -> Marker {
        Marker {
            pid: 4242,
            started: 1_766_700_000,
            drawn,
        }
    }

    fn snapshot(tabs: usize) -> Snapshot {
        let tab = TabSnap {
            title: None,
            page: crate::session_state::testing::page(
                Layout::Pane {
                    cwd: Some("/tmp".into()),
                    name: None,
                    launch: None,
                    excluded: false,
                    profile: None,
                    agent: None,
                    plugin_view: None,
                },
                0,
            ),
            group: None,
            options: TabOptions::default(),
        };
        Snapshot::new(0, vec![tab; tabs])
    }

    #[test]
    fn the_marker_reads_back_what_was_written() {
        for drawn in [false, true] {
            let text = marker_text(&marker(drawn));
            assert_eq!(parse_marker(&text), Some(marker(drawn)));
        }
        assert_eq!(
            marker_text(&marker(false)),
            "patina-running 1\npid 4242\nstarted 1766700000\ndrawn 0\n"
        );
        // Unknown lines are ignored, so later versions may add some.
        let text = "patina-running 1\nhost x\npid 1\nstarted 2\ndrawn 1\n";
        assert_eq!(
            parse_marker(text),
            Some(Marker {
                pid: 1,
                started: 2,
                drawn: true
            })
        );
    }

    #[test]
    fn anything_else_is_no_marker() {
        for text in [
            "",
            "patina-running 2\npid 1\nstarted 2\ndrawn 0\n",
            "pid 1\nstarted 2\ndrawn 0\n",
            "patina-running 1\npid x\nstarted 2\ndrawn 0\n",
            "patina-running 1\npid 1\nstarted 2\ndrawn yes\n",
            "patina-running 1\npid 1\nstarted 2\n",
            "\u{0}\u{ffff}garbage",
        ] {
            assert_eq!(parse_marker(text), None, "{text:?}");
        }
    }

    #[test]
    fn an_oversized_or_odd_marker_file_is_no_marker() {
        let dir = TempDir::sub("recovery-odd");
        assert_eq!(read_marker(dir.path()), None);
        let mut text = marker_text(&marker(true));
        text.push_str(&"x".repeat(300));
        std::fs::write(dir.join(MARKER), text).unwrap();
        assert_eq!(read_marker(dir.path()), None);
        std::fs::remove_file(dir.join(MARKER)).unwrap();
        std::fs::create_dir(dir.join(MARKER)).unwrap();
        assert_eq!(read_marker(dir.path()), None);
    }

    #[test]
    fn linked_run_files_are_not_read() {
        let dir = TempDir::sub("recovery-linked");
        // A link at `running` to a marker that would force software rendering: no marker.
        let target = dir.join("target");
        std::fs::write(&target, marker_text(&marker(false))).unwrap();
        std::os::unix::fs::symlink(&target, dir.join(MARKER)).unwrap();
        assert_eq!(read_marker(dir.path()), None);
        // A link at `recovery.json` to a valid session: no offer from it.
        let session = dir.join("session.json");
        let saved = dir.join("saved.json");
        crate::session_state::save(&saved, &snapshot(1)).unwrap();
        assert!(crate::session_state::load(&saved).is_some());
        std::os::unix::fs::symlink(&saved, recovery_file(&session)).unwrap();
        assert!(crate::session_state::load(&recovery_file(&session)).is_none());
        assert!(offer(true, &session, false, false, crate::session_state::load).is_none());
    }

    #[test]
    fn the_start_returns_the_last_marker_and_writes_a_private_one() {
        let dir = TempDir::sub("recovery-begin");
        std::fs::write(dir.join(MARKER), marker_text(&marker(false))).unwrap();
        let (previous, written) = start_marker(dir.path(), 99);
        assert_eq!(previous, Some(marker(false)));
        let now = read_marker(dir.path()).unwrap();
        assert_eq!(written.unwrap(), now);
        assert_eq!(
            (now.pid, now.started, now.drawn),
            (std::process::id(), 99, false)
        );
        let mode = std::fs::metadata(dir.join(MARKER))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_clean_end_removes_the_files_but_never_follows_a_link() {
        let dir = TempDir::sub("recovery-clean");
        std::fs::write(dir.join(MARKER), marker_text(&marker(true))).unwrap();
        std::fs::write(dir.join(RECOVERY), "{}").unwrap();
        remove_run_files(dir.path());
        assert!(!dir.join(MARKER).exists() && !dir.join(RECOVERY).exists());
        // Links planted in their place stay, and so do their targets.
        let target = dir.join("target");
        std::fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, dir.join(MARKER)).unwrap();
        std::os::unix::fs::symlink(&target, dir.join(RECOVERY)).unwrap();
        remove_run_files(dir.path());
        assert!(std::fs::symlink_metadata(dir.join(MARKER)).is_ok());
        assert!(std::fs::symlink_metadata(dir.join(RECOVERY)).is_ok());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    }

    #[test]
    fn a_clean_end_leaves_the_files_of_another_patina_alone() {
        let dir = TempDir::sub("recovery-other");
        let (_, written) = start_marker(dir.path(), 7);
        let own = written.unwrap();
        std::fs::write(dir.join(RECOVERY), "{}").unwrap();
        // Another Patina took over and wrote its own marker.
        let other = Marker {
            pid: own.pid.wrapping_add(1),
            ..own
        };
        std::fs::write(dir.join(MARKER), marker_text(&other)).unwrap();
        finish_clean_in(dir.path(), &own);
        assert_eq!(read_marker(dir.path()), Some(other));
        assert!(dir.join(RECOVERY).exists());
        // Our own marker (drawn or not) goes, with the snapshot.
        let drawn = Marker { drawn: true, ..own };
        std::fs::write(dir.join(MARKER), marker_text(&drawn)).unwrap();
        finish_clean_in(dir.path(), &own);
        assert!(!dir.join(MARKER).exists() && !dir.join(RECOVERY).exists());
    }

    #[test]
    fn a_marker_that_cannot_be_written_is_reported() {
        let dir = TempDir::sub("recovery-unwritable");
        std::fs::create_dir(dir.join(MARKER)).unwrap();
        let (previous, written) = start_marker(dir.path(), 7);
        assert_eq!(previous, None);
        assert!(written.is_err());
    }

    #[test]
    fn the_offer_follows_the_session_settings() {
        let file = Path::new("/state/patina/session.json");
        let recovery = Path::new("/state/patina/recovery.json");
        let load = |path: &Path| Some(snapshot(if path == recovery { 2 } else { 3 }));
        // A clean last run: nothing.
        assert_eq!(offer(false, file, false, false, load), None);
        // Restore on and restored at the start: it is back already.
        assert_eq!(offer(true, file, true, true, load), None);
        // Restore on, a start layout instead: session.json.
        let got = offer(true, file, true, false, load).unwrap();
        assert_eq!((got.source.as_path(), got.snapshot.tabs.len()), (file, 3));
        // Restore off: recovery.json.
        let got = offer(true, file, false, false, load).unwrap();
        assert_eq!(
            (got.source.as_path(), got.snapshot.tabs.len()),
            (recovery, 2)
        );
        // Nothing to load, or no tabs: no offer.
        assert_eq!(offer(true, file, false, false, |_| None), None);
        assert_eq!(offer(true, file, false, false, |_| Some(snapshot(0))), None);
    }
}
