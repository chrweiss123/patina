// SPDX-License-Identifier: GPL-3.0-or-later
//! The case files on disk: the folder `cases` in the recording folder (created with mode 0700
//! by the evidence log's `recorder::prepare_folder`), one file per case (`<id>-case-<UTC
//! time>.jsonl`, mode 0600, by `recorder::create_file`). A file is only ever appended to: each
//! append reads the file through the same descriptor it writes with, checks the whole chain
//! first and refuses to add to a broken one.
//!
//! Several Patina processes (a second instance, `patina --toggle` aside) may add to the same
//! case: an append holds an exclusive advisory lock (`flock`) on the case file, a check a shared
//! one, so a check never sees half an append and two appends never chain onto the same entry.
//! A lock held longer than [`LOCK_WAIT`] gives up with [`InUse`] ("in use by another Patina").

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{next_entry, read, Broken, Case, Draft, Problem, MAX_ENTRIES, MAX_FILE, MAX_LINE};
use crate::modules::case::evidence::format::Millis;
use crate::recorder;

/// The name of the folder in the recording folder.
pub const FOLDER: &str = "cases";

/// The extension of a case file.
pub const EXTENSION: &str = "jsonl";

/// The most case files listed.
pub const MAX_LISTED: usize = 500;

/// One append at a time (windows add from their own background threads).
static APPEND: Mutex<()> = Mutex::new(());

/// How long an append or a check waits for another process that holds the case file.
pub const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_RETRY: Duration = Duration::from_millis(20);

/// Why nothing was read or added: another process held the case file longer than
/// [`LOCK_WAIT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InUse;

impl std::fmt::Display for InUse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the case file is in use by another Patina")
    }
}

impl std::error::Error for InUse {}

/// Whether an error of [`append`] or [`load`] is [`InUse`].
pub fn in_use(err: &io::Error) -> bool {
    err.get_ref().is_some_and(|inner| inner.is::<InUse>())
}

/// Takes the advisory lock of an open case file (released when `file` is closed), waiting up
/// to [`LOCK_WAIT`] for another holder.
fn lock(file: &File, exclusive: bool) -> io::Result<()> {
    let until = Instant::now() + LOCK_WAIT;
    loop {
        let taken = if exclusive {
            file.try_lock()
        } else {
            file.try_lock_shared()
        };
        match taken {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(LOCK_RETRY);
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err(io::Error::other(InUse)),
            Err(std::fs::TryLockError::Error(err)) => return Err(err),
        }
    }
}

/// Where the case files of the recording folder `recordings` are.
pub fn folder(recordings: &Path) -> PathBuf {
    recordings.join(FOLDER)
}

/// Why nothing was added: the case file is not what Patina wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused(pub Broken);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "entry {}: {}", self.0.entry, self.0.problem.reason())
    }
}

impl std::error::Error for Refused {}

/// The chain problem behind an error of [`append`], if it is one.
pub fn refused(err: &io::Error) -> Option<Broken> {
    err.get_ref()?.downcast_ref::<Refused>().map(|r| r.0)
}

/// Reads the text of an open case file, at most [`MAX_FILE`] bytes; `true` when it was larger.
fn read_text(file: &mut File) -> io::Result<(String, bool)> {
    let mut bytes = Vec::new();
    Read::take(&mut *file, MAX_FILE + 1).read_to_end(&mut bytes)?;
    let large = bytes.len() as u64 > MAX_FILE;
    bytes.truncate(MAX_FILE as usize);
    // Bytes that are no UTF-8 can only come from a change: the hash then shows it.
    Ok((String::from_utf8_lossy(&bytes).into_owned(), large))
}

/// The text checked; a file larger than is read ends in [`Problem::TooLarge`].
fn checked(text: &str, large: bool) -> Case {
    let mut case = read(text);
    if large && case.broken.is_none_or(|b| b.problem == Problem::Incomplete) {
        case.broken = Some(Broken {
            entry: case.entries.len() + 1,
            problem: Problem::TooLarge,
        });
    }
    case
}

/// Reads and checks a case file (no link followed, a regular file only), under a shared lock.
pub fn load(path: &Path) -> io::Result<Case> {
    let mut file = crate::modules::case::evidence::store::open_log(path)?;
    lock(&file, false)?;
    let (text, large) = read_text(&mut file)?;
    Ok(checked(&text, large))
}

/// Creates the case file of a new case (`id` and `title` cleaned already) with its `open`
/// entry; the folder is created (0700) where it is missing.
pub fn create(folder: &Path, id: &str, title: &str, now: Millis) -> io::Result<(PathBuf, Case)> {
    let draft = Draft {
        title: title.to_owned(),
        ..Draft::default()
    };
    let entry = next_entry(id, None, &draft, now);
    let name = recorder::stamped_name(id, Some("case"), EXTENSION, now / 1000);
    let path = recorder::write_new_file(folder, &name, &entry.to_line(), true)?;
    Ok((
        path,
        Case {
            entries: vec![entry],
            broken: None,
        },
    ))
}

/// Adds `draft` to the case file at `path` and returns the case with it. The file is read and
/// checked first through the descriptor that writes: a broken chain, a cut last line or a full
/// case is refused ([`refused`] tells which entry), so nothing is ever appended to a file that
/// was changed.
pub fn append(path: &Path, draft: &Draft, now: Millis) -> io::Result<Case> {
    let _one = APPEND
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _running = recorder::Running::new();
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .custom_flags(libc::O_NONBLOCK | crate::logging::NO_FOLLOW)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    lock(&file, true)?;
    let (text, large) = read_text(&mut file)?;
    let mut case = checked(&text, large);
    if let Some(broken) = case.broken {
        return Err(io::Error::other(Refused(broken)));
    }
    if case.entries.len() >= MAX_ENTRIES {
        return Err(io::Error::other(Refused(Broken {
            entry: case.entries.len() + 1,
            problem: Problem::TooLarge,
        })));
    }
    let entry = next_entry(case.id(), case.entries.last(), draft, now);
    let mut line = entry.to_line();
    debug_assert!(line.len() <= MAX_LINE);
    line.push('\n');
    // One write: a crash leaves at most a cut last line, which the check reports.
    file.write_all(line.as_bytes())?;
    file.sync_data()?;
    case.entries.push(entry);
    Ok(case)
}

/// A case file in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub path: PathBuf,
    pub id: String,
    pub title: String,
    /// When the case was opened (its first entry).
    pub opened: Millis,
}

/// The first line of a case file, if it is a valid `open` entry.
fn summarize(path: &Path) -> Option<Summary> {
    let file = crate::modules::case::evidence::store::open_log(path).ok()?;
    let mut head = Vec::new();
    file.take(MAX_LINE as u64 + 1).read_to_end(&mut head).ok()?;
    let end = head.iter().position(|b| *b == b'\n')?;
    head.truncate(end + 1);
    let case = read(std::str::from_utf8(&head).ok()?);
    let first = case.entries.first()?;
    Some(Summary {
        path: path.to_owned(),
        id: first.case.clone(),
        title: first.title.clone(),
        opened: first.at,
    })
}

/// The case files in `folder`, newest first (at most [`MAX_LISTED`]); files whose first line
/// is no case are left out. A missing folder has none; the folder is not created or changed.
pub fn list(folder: &Path) -> io::Result<Vec<Summary>> {
    if !crate::modules::case::evidence::store::check_folder(folder)? {
        return Ok(Vec::new());
    }
    let mut cases = Vec::new();
    for entry in std::fs::read_dir(folder)?.take(100_000) {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == EXTENSION) {
            if let Some(summary) = summarize(&path) {
                cases.push(summary);
            }
        }
    }
    cases.sort_by(|a, b| b.opened.cmp(&a.opened).then_with(|| b.path.cmp(&a.path)));
    cases.truncate(MAX_LISTED);
    Ok(cases)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::super::tests::{draft, T0};
    use super::super::Kind;
    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path)
            .expect("exists")
            .permissions()
            .mode()
            & 0o777
    }

    #[test]
    fn cases_are_private_append_only_files() {
        let dir = crate::test_dir::TempDir::new();
        let folder = folder(dir.path());
        assert!(list(&folder).expect("no folder yet").is_empty());
        let (path, case) = create(&folder, "INC/42 ../x", "Disk full", T0).expect("created");
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&path), 0o600);
        assert!(path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("INC_42_.._x-case-") && n.ends_with(".jsonl")));
        assert!(case.intact());
        let case = append(&path, &draft(Kind::Note, "", "checked"), T0 + 1000).expect("added");
        assert_eq!(case.entries.len(), 2);
        let loaded = load(&path).expect("read");
        assert!(loaded.intact());
        assert_eq!(loaded, case);
        let listed = list(&folder).expect("listed");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "INC/42 ../x");
        assert_eq!(listed[0].title, "Disk full");
        assert_eq!(listed[0].opened, T0);
    }

    #[test]
    fn another_process_holding_the_lock_is_waited_for_then_reported() {
        let dir = crate::test_dir::TempDir::new();
        let folder = folder(dir.path());
        let (path, _) = create(&folder, "INC-2", "x", T0).expect("created");
        // A descriptor of its own stands for another Patina: flock locks of two open files
        // exclude each other also within one process.
        let other = File::open(&path).expect("opened");
        other.lock().expect("locked");
        let started = Instant::now();
        let err = append(&path, &draft(Kind::Note, "", "late"), T0).expect_err("in use");
        assert!(in_use(&err), "{err}");
        assert!(started.elapsed() >= LOCK_WAIT);
        assert!(in_use(&load(&path).expect_err("in use")));
        assert!(!std::fs::read_to_string(&path)
            .expect("read")
            .contains("late"));
        // Released while the append waits: it goes through.
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(other);
        });
        let case = append(&path, &draft(Kind::Note, "", "after"), T0).expect("added");
        releaser.join().expect("joined");
        assert_eq!(case.entries.len(), 2);
        // A reader's shared lock lets other checks read, never an append write.
        let reader = File::open(&path).expect("opened");
        reader.lock_shared().expect("locked");
        assert_eq!(load(&path).expect("read").entries.len(), 2);
        let err = append(&path, &draft(Kind::Note, "", "x"), T0).expect_err("in use");
        assert!(in_use(&err) && refused(&err).is_none());
    }

    #[test]
    fn nothing_is_added_to_a_changed_file() {
        let dir = crate::test_dir::TempDir::new();
        let folder = folder(dir.path());
        let (path, _) = create(&folder, "INC-1", "x", T0).expect("created");
        append(&path, &draft(Kind::Note, "", "first"), T0).expect("added");
        let text = std::fs::read_to_string(&path).expect("read");
        std::fs::write(&path, text.replace("first", "fir5t")).expect("changed");
        let err = append(&path, &draft(Kind::Note, "", "second"), T0).expect_err("refused");
        assert_eq!(
            refused(&err),
            Some(Broken {
                entry: 2,
                problem: Problem::Hash
            })
        );
        // The file is as the change left it.
        assert!(!std::fs::read_to_string(&path)
            .expect("read")
            .contains("second"));
        // A cut last line is refused too, never extended.
        std::fs::write(&path, &text[..text.len() - 3]).expect("cut");
        let err = append(&path, &draft(Kind::Note, "", "third"), T0).expect_err("refused");
        assert_eq!(refused(&err).map(|b| b.problem), Some(Problem::Incomplete));
        // A link in the file's place is not followed.
        let link = folder.join("link.jsonl");
        std::os::unix::fs::symlink(&path, &link).expect("link");
        assert!(append(&link, &draft(Kind::Note, "", "x"), T0).is_err());
        assert!(load(&link).is_err());
    }
}
