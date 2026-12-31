// SPDX-License-Identifier: GPL-3.0-or-later
//! The folder the AI agent may read: Patina lists and reads its files itself, bounded, and
//! never anything outside it.
//!
//! The folder is canonicalized and opened once ([`Folder::open`]); everything after that is
//! resolved relative to that open folder, one part at a time, with `openat` and `O_NOFOLLOW`:
//! a link anywhere in a path is refused (also one swapped in while the agent reads), and
//! nothing is ever looked up by its full path again, so no check can be outrun between
//! checking and reading. A path the model asks for must be relative, without `..`, without
//! hidden parts (a name starting with a dot: `.ssh`, `.env`, `.git` stay closed). The last part
//! is first looked at without opening it (`fstatat` without following): only a regular file is
//! opened at all, so a device is never opened. It is then opened with `O_NOFOLLOW`, `O_NONBLOCK`
//! and `O_NOCTTY`, and what was opened must again be a regular file (`fstat` on the open file),
//! so whatever is swapped in between is refused before a byte is read. Large files are sent as
//! their start and end ([`EXCERPT`]); a file whose excerpt holds a NUL byte counts as binary and
//! is not sent.
//!
//! The listing walks at most [`MAX_DEPTH`] levels and [`MAX_ENTRIES`] entries (reading at most
//! [`MAX_NAMES`] names of each folder), the same way
//! relative to the open folder, and never follows a link. Limits per run (count and bytes of
//! what is sent) are the agent's (`agent::MAX_FILES`, `agent::MAX_FILE_BYTES`). Opening,
//! listing and reading are blocking work: the application runs them on a thread
//! (`app.rs`), never in the window's update.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::modules::ai::classify::{credential, Guard};

/// The most entries a listing holds.
pub const MAX_ENTRIES: usize = 400;
/// The most names read of one folder in a listing (a huge folder costs bounded time and memory).
pub const MAX_NAMES: usize = 10 * MAX_ENTRIES;
/// The deepest level a listing walks (the folder itself is level 0).
pub const MAX_DEPTH: usize = 3;
/// Files up to this size are sent whole; larger ones as their first and last half of it.
pub const EXCERPT: usize = 16 << 10;
/// Longest path the model may ask for.
const MAX_PATH: usize = 512;

/// The folder: its canonical path (shown, sent with the listing) and the folder itself, open,
/// which every listing and read starts from.
#[derive(Clone, Debug)]
pub struct Folder {
    root: PathBuf,
    dir: Arc<OwnedFd>,
    /// What counts as a credential besides the built-in names (Patina's own folders).
    guard: Guard,
}

/// Two handles on the folder are the same folder when they name the same path.
impl PartialEq for Folder {
    fn eq(&self, other: &Folder) -> bool {
        self.root == other.root
    }
}

impl Eq for Folder {}

/// One file of a listing: its path relative to the folder, and its size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
}

/// What was listed; `cut`: there was more than [`MAX_ENTRIES`] or [`MAX_DEPTH`] allowed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub files: Vec<Entry>,
    pub cut: bool,
}

/// What was read of one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Excerpt {
    pub text: String,
    /// The file's size.
    pub size: u64,
    /// Only its start and end are in `text`.
    pub partial: bool,
}

/// Why a folder or file is not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The folder does not exist or is no folder.
    NoFolder,
    /// `/` itself: everything would be readable.
    Root,
    /// Absolute, `..`, hidden parts, too long, or not a valid name.
    BadPath,
    /// A part of the path is a link (links are never followed: one could lead out).
    Link,
    NotFound,
    /// A device, a socket, a pipe or a folder.
    NotRegular,
    /// The folder or the file is a credential by the rules of the commands (`classify.rs`).
    Credential,
    Binary,
    Io(String),
}

impl Refused {
    pub fn message(&self) -> String {
        match self {
            Refused::NoFolder => crate::modules::ai::t("this-folder-does-not-exist").to_owned(),
            Refused::Root => {
                crate::modules::ai::t("the-whole-file-system-cannot-be-the-agent-s").to_owned()
            }
            Refused::BadPath => {
                crate::modules::ai::t("only-paths-inside-the-folder-without-and").to_owned()
            }
            Refused::Link => {
                crate::modules::ai::t("links-are-not-followed-in-the-agent-s-folder").to_owned()
            }
            Refused::NotFound => {
                crate::modules::ai::t("there-is-no-such-file-in-the-folder").to_owned()
            }
            Refused::NotRegular => crate::modules::ai::t("not-a-regular-file").to_owned(),
            Refused::Credential => crate::modules::ai::t("classify-credential").to_owned(),
            Refused::Binary => crate::modules::ai::t("a-binary-file-is-not-sent").to_owned(),
            Refused::Io(error) => {
                crate::modules::ai::ta("could-not-be-read-error", &[("error", error)])
            }
        }
    }

    /// The refusal for a failed `openat` of a part of a path.
    fn of(error: &io::Error) -> Refused {
        match error.raw_os_error() {
            Some(libc::ELOOP) => Refused::Link,
            Some(libc::ENOENT | libc::ENOTDIR) => Refused::NotFound,
            Some(libc::ENXIO) => Refused::NotRegular,
            _ => Refused::Io(error.kind().to_string()),
        }
    }
}

impl Folder {
    /// [`Folder::open_with`] without extra folders.
    #[cfg(test)]
    pub fn open(path: &str) -> Result<Folder, Refused> {
        Folder::open_with(path, &Guard::default())
    }

    /// The folder at `path` (`~/` is the home folder). A folder or file that names a
    /// credential (the rules of the commands) is neither listed nor read.
    pub fn open_with(path: &str, guard: &Guard) -> Result<Folder, Refused> {
        let path = path.trim();
        let expanded = match path.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(rest))
                .ok_or(Refused::NoFolder)?,
            None if path == "~" => std::env::var_os("HOME")
                .map(PathBuf::from)
                .ok_or(Refused::NoFolder)?,
            None => PathBuf::from(path),
        };
        if !expanded.is_absolute() {
            return Err(Refused::NoFolder);
        }
        let root = fs::canonicalize(&expanded).map_err(|_| Refused::NoFolder)?;
        if root.parent().is_none() {
            return Err(Refused::Root);
        }
        if credential(&root.to_string_lossy(), guard) {
            return Err(Refused::Credential);
        }
        let name = CString::new(root.as_os_str().as_bytes()).map_err(|_| Refused::NoFolder)?;
        // `O_NOFOLLOW`: a link put in place of the canonical folder since is not followed.
        // SAFETY: `name` is NUL-terminated; a non-negative result is a new descriptor we own.
        let fd = unsafe {
            libc::open(
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(Refused::NoFolder);
        }
        // SAFETY: `fd` was just opened and is owned by nothing else.
        let dir = unsafe { OwnedFd::from_raw_fd(fd) };
        Ok(Folder {
            root,
            dir: Arc::new(dir),
            guard: guard.clone(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// The regular files below the folder (no hidden ones, no links followed), sorted.
    pub fn list(&self) -> Listing {
        let mut listing = Listing::default();
        // A folder still to walk: its parent (open), its name there, its path and level. It
        // is opened only when its turn comes, so a wide folder never holds a descriptor per
        // subfolder (the soft limit of open files is often 1024 for the whole of Patina).
        let mut stack = vec![(
            Arc::clone(&self.dir),
            c".".to_owned(),
            PathBuf::new(),
            0usize,
        )];
        while let Some((parent, c_dir, relative, depth)) = stack.pop() {
            if listing.files.len() >= MAX_ENTRIES {
                // Full: the folders left are not walked at all.
                listing.cut = true;
                break;
            }
            // A link swapped in since it was looked at is refused (`O_NOFOLLOW`).
            let Ok(dir) = open_at(parent.as_fd(), &c_dir, libc::O_DIRECTORY) else {
                continue;
            };
            let dir = Arc::new(dir);
            let (names, more) = names(dir.as_fd());
            listing.cut |= more;
            for name in names {
                if name.as_bytes().starts_with(b".") {
                    continue;
                }
                let Ok(c_name) = CString::new(name.as_bytes()) else {
                    continue;
                };
                // Never follows a link.
                let Ok(stat) = stat_at(dir.as_fd(), &c_name) else {
                    continue;
                };
                let path = relative.join(&name);
                if credential(&path.to_string_lossy(), &self.guard) {
                    continue;
                }
                match stat.st_mode & libc::S_IFMT {
                    libc::S_IFDIR if depth + 1 > MAX_DEPTH => listing.cut = true,
                    libc::S_IFDIR => stack.push((Arc::clone(&dir), c_name, path, depth + 1)),
                    libc::S_IFREG => {
                        if listing.files.len() >= MAX_ENTRIES {
                            listing.cut = true;
                            break;
                        }
                        listing.files.push(Entry {
                            path: path.to_string_lossy().into_owned(),
                            size: u64::try_from(stat.st_size).unwrap_or(0),
                        });
                    }
                    _ => {}
                }
            }
        }
        listing.files.sort_by(|a, b| a.path.cmp(&b.path));
        listing
    }

    /// The file at `relative` (see the module docs).
    pub fn read(&self, relative: &str) -> Result<Excerpt, Refused> {
        let relative = relative.trim();
        let path = Path::new(relative);
        let plain = !relative.is_empty()
            && relative.len() <= MAX_PATH
            && !relative.contains('\0')
            && path.components().all(|part| match part {
                Component::Normal(name) => !name.as_bytes().starts_with(b"."),
                Component::CurDir => true,
                _ => false,
            });
        let mut parts: Vec<&OsStr> = path
            .components()
            .filter_map(|part| match part {
                Component::Normal(name) => Some(name),
                _ => None,
            })
            .collect();
        let Some(last) = parts.pop().filter(|_| plain) else {
            return Err(Refused::BadPath);
        };
        if credential(relative, &self.guard) {
            return Err(Refused::Credential);
        }
        let c_name = |name: &OsStr| CString::new(name.as_bytes()).map_err(|_| Refused::BadPath);
        // Each folder on the way, opened relative to the one before it.
        let mut dir: Option<OwnedFd> = None;
        for part in parts {
            let parent = dir.as_ref().map_or(self.dir.as_fd(), AsFd::as_fd);
            let part = c_name(part)?;
            let next = open_at(parent, &part, libc::O_DIRECTORY).map_err(|error| {
                // With `O_DIRECTORY` a link is refused as "no folder" (`ENOTDIR`): told apart
                // here only for the message.
                match stat_at(parent, &part) {
                    Ok(stat) if stat.st_mode & libc::S_IFMT == libc::S_IFLNK => Refused::Link,
                    _ => Refused::of(&error),
                }
            })?;
            dir = Some(next);
        }
        let parent = dir.as_ref().map_or(self.dir.as_fd(), AsFd::as_fd);
        let last = c_name(last)?;
        // Looked at before it is opened: a device or a pipe is never opened.
        let seen = stat_at(parent, &last).map_err(|error| Refused::of(&error))?;
        match seen.st_mode & libc::S_IFMT {
            libc::S_IFREG => {}
            libc::S_IFLNK => return Err(Refused::Link),
            _ => return Err(Refused::NotRegular),
        }
        let fd = open_at(parent, &last, libc::O_NONBLOCK | libc::O_NOCTTY)
            .map_err(|error| Refused::of(&error))?;
        let mut file = fs::File::from(fd);
        let io = |error: io::Error| Refused::Io(error.kind().to_string());
        // What was opened decides: whatever was swapped in since the look is refused here.
        let meta = file.metadata().map_err(io)?;
        if !meta.is_file() {
            return Err(Refused::NotRegular);
        }
        let size = meta.len();
        let (bytes, partial) = if size as usize <= EXCERPT {
            let mut bytes = Vec::new();
            (&mut file)
                .take(EXCERPT as u64)
                .read_to_end(&mut bytes)
                .map_err(io)?;
            (bytes, false)
        } else {
            let half = EXCERPT / 2;
            let mut bytes = vec![0; half];
            let head = read_up_to(&mut file, &mut bytes).map_err(io)?;
            bytes.truncate(head);
            file.seek(SeekFrom::Start(size - half as u64)).map_err(io)?;
            let mut tail = vec![0; half];
            let got = read_up_to(&mut file, &mut tail).map_err(io)?;
            tail.truncate(got);
            bytes.extend_from_slice(b"\n[...]\n");
            bytes.extend_from_slice(&tail);
            (bytes, true)
        };
        if bytes.contains(&0) {
            return Err(Refused::Binary);
        }
        let text = String::from_utf8_lossy(&bytes)
            .chars()
            .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
            .collect();
        Ok(Excerpt {
            text,
            size,
            partial,
        })
    }
}

/// `name` in `dir`, opened read-only with `flags`, never through a link (`O_NOFOLLOW`).
fn open_at(dir: BorrowedFd<'_>, name: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    let flags = flags | libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `dir` is an open descriptor and `name` NUL-terminated for the call.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` was just opened and is owned by nothing else.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// What `name` in `dir` is, without following a link and without opening it.
fn stat_at(dir: BorrowedFd<'_>, name: &CStr) -> io::Result<libc::stat> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `dir` is open, `name` NUL-terminated, `stat` room for one `struct stat`.
    let result = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstatat` filled it.
    Ok(unsafe { stat.assume_init() })
}

/// The names in the open folder `dir` (without `.` and `..`), at most [`MAX_NAMES`], sorted,
/// and whether there were more; empty when it cannot be read. The folder is opened again
/// (`openat` of `.`), so the stream has a position of its own.
fn names(dir: BorrowedFd<'_>) -> (Vec<OsString>, bool) {
    let Ok(own) = open_at(dir, c".", libc::O_DIRECTORY) else {
        return (Vec::new(), false);
    };
    let fd = std::os::fd::IntoRawFd::into_raw_fd(own);
    // SAFETY: `fd` is an open folder we own; on success the stream owns it from now on.
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        // SAFETY: `fdopendir` failed, so `fd` is still ours to close.
        unsafe { libc::close(fd) };
        return (Vec::new(), false);
    }
    let mut names = Vec::new();
    let mut more = false;
    loop {
        // SAFETY: `stream` is a valid open stream; the entry stays valid until the next call.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            break;
        }
        // SAFETY: `d_name` of a returned entry is NUL-terminated.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if name != b"." && name != b".." {
            if names.len() == MAX_NAMES {
                more = true;
                break;
            }
            names.push(OsString::from_vec(name.to_vec()));
        }
    }
    // SAFETY: closes the stream (and its descriptor) once.
    unsafe { libc::closedir(stream) };
    names.sort();
    (names, more)
}

/// Fills `buffer` as far as the file goes.
fn read_up_to(file: &mut fs::File, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..])? {
            0 => break,
            read => filled += read,
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn folder() -> (TempDir, Folder) {
        let dir = TempDir::new();
        let root = dir.join("logs");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("app.log"), "line 1\nERROR disk full\n").unwrap();
        fs::write(root.join("sub/old.log"), "old\n").unwrap();
        fs::write(root.join(".env"), "TOKEN=hunter2\n").unwrap();
        fs::write(dir.join("outside.txt"), "outside\n").unwrap();
        let folder = Folder::open(&root.to_string_lossy()).unwrap();
        (dir, folder)
    }

    #[test]
    fn a_credential_by_its_name_is_neither_listed_nor_read() {
        let dir = TempDir::new();
        let root = dir.join("proj");
        fs::create_dir_all(root.join("secrets")).unwrap();
        fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
        fs::write(root.join("id_rsa"), "KEY\n").unwrap();
        fs::write(root.join("deploy.pem"), "KEY\n").unwrap();
        fs::write(root.join("credentials.json"), "{}\n").unwrap();
        fs::write(root.join("secrets/a.txt"), "x\n").unwrap();
        let folder = Folder::open(&root.to_string_lossy()).unwrap();
        let listing = folder.list();
        let paths: Vec<&str> = listing.files.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["main.rs"]);
        for path in ["id_rsa", "deploy.pem", "credentials.json", "secrets/a.txt"] {
            assert_eq!(folder.read(path), Err(Refused::Credential), "{path}");
        }
        assert!(folder.read("main.rs").is_ok());
        // The folder itself, and a folder of Patina's own that the guard names.
        let own = dir.join("own");
        fs::create_dir_all(&own).unwrap();
        let guard = Guard {
            deny: vec![own.to_string_lossy().into_owned()],
        };
        assert_eq!(
            Folder::open_with(&own.to_string_lossy(), &guard).err(),
            Some(Refused::Credential)
        );
        let ssh = dir.join(".ssh");
        fs::create_dir_all(&ssh).unwrap();
        assert_eq!(
            Folder::open(&ssh.to_string_lossy()).err(),
            Some(Refused::Credential)
        );
    }

    #[test]
    fn the_listing_holds_the_visible_regular_files() {
        let (dir, folder) = folder();
        std::os::unix::fs::symlink(dir.join("outside.txt"), dir.join("logs/link.txt")).unwrap();
        let listing = folder.list();
        let paths: Vec<&str> = listing.files.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["app.log", "sub/old.log"]);
        assert_eq!(listing.files[0].size, 23);
        assert!(!listing.cut);
    }

    #[test]
    fn only_files_inside_the_folder_are_read() {
        let (dir, folder) = folder();
        let read = folder.read("app.log").unwrap();
        assert_eq!(read.text, "line 1\nERROR disk full\n");
        assert!(!read.partial);
        assert_eq!(folder.read("./sub/old.log").unwrap().text, "old\n");
        for bad in [
            "../outside.txt",
            "/etc/passwd",
            ".env",
            "sub/../../outside.txt",
            "",
        ] {
            assert_eq!(folder.read(bad), Err(Refused::BadPath), "{bad}");
        }
        assert_eq!(folder.read("missing.log"), Err(Refused::NotFound));
        assert_eq!(folder.read("app.log/x"), Err(Refused::NotFound));
        // No link is followed: not out of the folder, not inside it, not to a hidden file,
        // not as a folder on the way.
        std::os::unix::fs::symlink(dir.join("outside.txt"), dir.join("logs/out.txt")).unwrap();
        assert_eq!(folder.read("out.txt"), Err(Refused::Link));
        std::os::unix::fs::symlink("app.log", dir.join("logs/in.txt")).unwrap();
        assert_eq!(folder.read("in.txt"), Err(Refused::Link));
        std::os::unix::fs::symlink(".env", dir.join("logs/env.txt")).unwrap();
        assert_eq!(folder.read("env.txt"), Err(Refused::Link));
        std::os::unix::fs::symlink(&dir, dir.join("logs/up")).unwrap();
        assert_eq!(folder.read("up/outside.txt"), Err(Refused::Link));
        std::os::unix::fs::symlink("sub", dir.join("logs/sub2")).unwrap();
        assert_eq!(folder.read("sub2/old.log"), Err(Refused::Link));
    }

    #[test]
    fn a_link_swapped_in_while_reading_never_leads_out() {
        let (dir, folder) = folder();
        let root = dir.join("logs");
        fs::create_dir_all(dir.join("away")).unwrap();
        fs::write(dir.join("away/x.log"), "outside\n").unwrap();
        fs::write(root.join("sub/x.log"), "inside\n").unwrap();
        fs::write(root.join("x.log"), "inside\n").unwrap();
        // Prepared once, then swapped in and out by renaming (atomic) as fast as possible:
        // the file itself and a folder on the way change between real and a link out.
        std::os::unix::fs::symlink(dir.join("outside.txt"), dir.join("file-link")).unwrap();
        std::os::unix::fs::symlink(dir.join("away"), dir.join("dir-link")).unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let swapper = {
            let (stop, dir, root) = (Arc::clone(&stop), dir.to_path_buf(), root.clone());
            std::thread::spawn(move || {
                let swap = |a: &Path, b: &Path, spare: &Path| {
                    fs::rename(a, spare).unwrap();
                    fs::rename(b, a).unwrap();
                    fs::rename(spare, b).unwrap();
                };
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    swap(
                        &root.join("x.log"),
                        &dir.join("file-link"),
                        &dir.join("spare1"),
                    );
                    swap(
                        &root.join("sub"),
                        &dir.join("dir-link"),
                        &dir.join("spare2"),
                    );
                }
            })
        };
        let mut read = 0;
        for _ in 0..2000 {
            for path in ["x.log", "sub/x.log"] {
                match folder.read(path) {
                    Ok(excerpt) => {
                        assert_eq!(excerpt.text, "inside\n", "{path}");
                        read += 1;
                    }
                    Err(Refused::Link | Refused::NotFound) => {}
                    Err(other) => panic!("{path}: {other:?}"),
                }
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        swapper.join().unwrap();
        assert!(read > 0, "the real files were read at times");
        // The listing never follows the swapped-in links either.
        assert!(folder
            .list()
            .files
            .iter()
            .all(|entry| !entry.path.contains("secret")));
    }

    #[test]
    fn special_and_binary_files_are_not_sent_and_large_ones_in_part() {
        let (dir, folder) = folder();
        let root = dir.join("logs");
        assert_eq!(folder.read("sub"), Err(Refused::NotRegular));
        let fifo = root.join("pipe");
        let name = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert_eq!(folder.read("pipe"), Err(Refused::NotRegular));
        let _socket = std::os::unix::net::UnixListener::bind(root.join("sock")).unwrap();
        assert_eq!(folder.read("sock"), Err(Refused::NotRegular));
        // A device is looked at, never opened.
        let dev = Folder::open("/dev").unwrap();
        assert_eq!(dev.read("null"), Err(Refused::NotRegular));
        fs::write(root.join("data.bin"), b"ab\0cd").unwrap();
        assert_eq!(folder.read("data.bin"), Err(Refused::Binary));
        let big = format!("START{}END", "x".repeat(100_000));
        fs::write(root.join("big.log"), &big).unwrap();
        let read = folder.read("big.log").unwrap();
        assert!(read.partial);
        assert_eq!(read.size, big.len() as u64);
        assert!(read.text.starts_with("START") && read.text.ends_with("END"));
        assert!(read.text.len() <= EXCERPT + 16);
        // Control characters do not reach the model.
        fs::write(root.join("esc.log"), "a\x1b[31mb\n").unwrap();
        assert_eq!(folder.read("esc.log").unwrap().text, "a[31mb\n");
    }

    #[test]
    fn a_wide_folder_is_listed_with_few_open_descriptors() {
        // Alone: the lowered limit of open files holds for the whole process.
        if !crate::test_env::alone(
            "modules::ai::agent::folder::tests::a_wide_folder_is_listed_with_few_open_descriptors",
        ) {
            return;
        }
        let dir = TempDir::new();
        let root = dir.join("wide");
        for index in 0..300 {
            let sub = root.join(format!("d{index:03}"));
            fs::create_dir_all(&sub).unwrap();
            fs::write(sub.join("f.log"), "x\n").unwrap();
        }
        let folder = Folder::open(&root.to_string_lossy()).unwrap();
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `getrlimit`/`setrlimit` only touch the `rlimit` given, which lives for the call.
        unsafe {
            libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
            let lowered = libc::rlimit {
                rlim_cur: 100.min(limit.rlim_max),
                ..limit
            };
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &lowered), 0);
        }
        let listing = folder.list();
        // SAFETY: as above.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
        assert_eq!(listing.files.len(), 300, "every subfolder was opened");
    }

    #[test]
    fn a_huge_folder_is_read_only_up_to_a_limit() {
        let dir = TempDir::new();
        let root = dir.join("huge");
        fs::create_dir_all(&root).unwrap();
        // Hidden names are never listed, but reading them costs all the same.
        for index in 0..=MAX_NAMES {
            fs::write(root.join(format!(".h{index:05}")), "").unwrap();
        }
        let listing = Folder::open(&root.to_string_lossy()).unwrap().list();
        assert!(listing.files.is_empty());
        assert!(listing.cut, "more names than were read");
    }

    #[test]
    fn a_full_listing_walks_no_further() {
        let dir = TempDir::new();
        let root = dir.join("full");
        fs::create_dir_all(root.join("a")).unwrap();
        fs::write(root.join("a/later.log"), "x\n").unwrap();
        for index in 0..=MAX_ENTRIES {
            fs::write(root.join(format!("f{index:03}.log")), "x\n").unwrap();
        }
        let folder = Folder::open(&root.to_string_lossy()).unwrap();
        // Tells whether the subfolder is opened (it comes after the folder's own files).
        // SAFETY: plain calls with a NUL-terminated path; the descriptor is ours to close.
        let watch = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(watch >= 0);
        let sub = CString::new(root.join("a").as_os_str().as_bytes()).unwrap();
        // SAFETY: as above.
        assert!(unsafe { libc::inotify_add_watch(watch, sub.as_ptr(), libc::IN_OPEN) } >= 0);
        let listing = folder.list();
        assert!(listing.cut);
        assert_eq!(listing.files.len(), MAX_ENTRIES);
        let mut buffer = [0u8; 4096];
        // SAFETY: reads into the buffer it is given; then closes our descriptor once.
        let read = unsafe {
            let read = libc::read(watch, buffer.as_mut_ptr().cast(), buffer.len());
            libc::close(watch);
            read
        };
        assert!(
            read < 0,
            "the subfolder was walked although the listing was full"
        );
    }

    #[test]
    fn the_folder_must_exist_and_not_be_the_root() {
        assert_eq!(Folder::open("/"), Err(Refused::Root));
        assert_eq!(Folder::open("/no/such/folder"), Err(Refused::NoFolder));
        assert_eq!(Folder::open("relative"), Err(Refused::NoFolder));
        let (dir, _) = folder();
        assert_eq!(
            Folder::open(&dir.join("outside.txt").to_string_lossy()),
            Err(Refused::NoFolder)
        );
    }
}
