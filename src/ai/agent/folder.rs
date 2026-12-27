// SPDX-License-Identifier: GPL-3.0-or-later
//! The folder the AI agent may read: Patina lists and reads its files itself, bounded, and
//! never anything outside it.
//!
//! The folder is canonicalized once ([`Folder::open`]). A path the model asks for must be
//! relative, without `..`, without hidden parts (a name starting with a dot: `.ssh`, `.env`,
//! `.git` stay closed); it is canonicalized again (which resolves every link) and must still
//! lie inside the folder, so a link pointing out of it is refused. The file is then opened
//! with `O_NOFOLLOW` and `O_NONBLOCK` (no link as last part, no waiting for a FIFO) and must be
//! a regular file: no devices, sockets or pipes. Large files are sent as their start and end
//! ([`EXCERPT`]); a file whose excerpt holds a NUL byte counts as binary and is not sent.
//!
//! The listing walks at most [`MAX_DEPTH`] levels and [`MAX_ENTRIES`] entries and never
//! follows a link. Limits per run (count and bytes of what is sent) are the agent's
//! (`agent::MAX_FILES`, `agent::MAX_FILE_BYTES`).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use crate::i18n::{fill, tr};

/// The most entries a listing holds.
pub const MAX_ENTRIES: usize = 400;
/// The deepest level a listing walks (the folder itself is level 0).
pub const MAX_DEPTH: usize = 3;
/// Files up to this size are sent whole; larger ones as their first and last half of it.
pub const EXCERPT: usize = 16 << 10;
/// Longest path the model may ask for.
const MAX_PATH: usize = 512;

/// The folder, canonical.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    root: PathBuf,
}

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
    /// It leads out of the folder (through a link).
    Outside,
    NotFound,
    /// A link as the last part, a device, a socket, a pipe or a folder.
    NotRegular,
    Binary,
    Io(String),
}

impl Refused {
    pub fn message(&self) -> String {
        match self {
            Refused::NoFolder => tr("This folder does not exist.").to_owned(),
            Refused::Root => tr("The whole file system cannot be the agent's folder.").to_owned(),
            Refused::BadPath => {
                tr("Only paths inside the folder, without “..” and hidden names, can be read.")
                    .to_owned()
            }
            Refused::Outside => tr("The path leads out of the folder.").to_owned(),
            Refused::NotFound => tr("There is no such file in the folder.").to_owned(),
            Refused::NotRegular => tr("Not a regular file.").to_owned(),
            Refused::Binary => tr("A binary file is not sent.").to_owned(),
            Refused::Io(error) => fill(tr("Could not be read: {error}"), &[("error", error)]),
        }
    }
}

impl Folder {
    /// The folder at `path` (`~/` is the home folder).
    pub fn open(path: &str) -> Result<Folder, Refused> {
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
        if !root.is_dir() {
            return Err(Refused::NoFolder);
        }
        if root.parent().is_none() {
            return Err(Refused::Root);
        }
        Ok(Folder { root })
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// The regular files below the folder (no hidden ones, no links followed), sorted.
    pub fn list(&self) -> Listing {
        let mut listing = Listing::default();
        let mut stack = vec![(self.root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with('.') {
                    continue;
                }
                // `file_type` never follows a link.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if kind.is_dir() {
                    if depth + 1 > MAX_DEPTH {
                        listing.cut = true;
                    } else {
                        stack.push((path, depth + 1));
                    }
                } else if kind.is_file() {
                    if listing.files.len() >= MAX_ENTRIES {
                        listing.cut = true;
                        break;
                    }
                    let Ok(relative) = path.strip_prefix(&self.root) else {
                        continue;
                    };
                    listing.files.push(Entry {
                        path: relative.to_string_lossy().into_owned(),
                        size: entry.metadata().map(|meta| meta.len()).unwrap_or(0),
                    });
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
                Component::Normal(name) => !name.to_string_lossy().starts_with('.'),
                Component::CurDir => true,
                _ => false,
            });
        if !plain {
            return Err(Refused::BadPath);
        }
        let joined = self.root.join(path);
        let canonical = match fs::canonicalize(&joined) {
            Ok(canonical) => canonical,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Refused::NotFound)
            }
            Err(error) => return Err(Refused::Io(error.kind().to_string())),
        };
        // Component-wise: `/logs-old` does not lie inside `/logs`.
        if !canonical.starts_with(&self.root) {
            return Err(Refused::Outside);
        }
        // The canonical path holds no hidden part either (a link may lead to one).
        if canonical
            .strip_prefix(&self.root)
            .ok()
            .is_some_and(|inside| {
                inside
                    .components()
                    .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
            })
        {
            return Err(Refused::BadPath);
        }
        let mut file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&canonical)
            .map_err(|error| match error.raw_os_error() {
                Some(libc::ELOOP) => Refused::NotRegular,
                _ => Refused::Io(error.kind().to_string()),
            })?;
        let meta = file
            .metadata()
            .map_err(|error| Refused::Io(error.kind().to_string()))?;
        if !meta.is_file() {
            return Err(Refused::NotRegular);
        }
        let size = meta.len();
        let io = |error: std::io::Error| Refused::Io(error.kind().to_string());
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
        fs::write(dir.join("secret.txt"), "outside\n").unwrap();
        let folder = Folder::open(&root.to_string_lossy()).unwrap();
        (dir, folder)
    }

    #[test]
    fn the_listing_holds_the_visible_regular_files() {
        let (dir, folder) = folder();
        std::os::unix::fs::symlink(dir.join("secret.txt"), dir.join("logs/link.txt")).unwrap();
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
            "../secret.txt",
            "/etc/passwd",
            ".env",
            "sub/../../secret.txt",
            "",
        ] {
            assert_eq!(folder.read(bad), Err(Refused::BadPath), "{bad}");
        }
        assert_eq!(folder.read("missing.log"), Err(Refused::NotFound));
        // A link out of the folder is refused, a link inside it is followed.
        std::os::unix::fs::symlink(dir.join("secret.txt"), dir.join("logs/out.txt")).unwrap();
        assert_eq!(folder.read("out.txt"), Err(Refused::Outside));
        std::os::unix::fs::symlink("app.log", dir.join("logs/in.txt")).unwrap();
        assert!(folder.read("in.txt").is_ok());
        // A link to a hidden file inside is refused like the file.
        std::os::unix::fs::symlink(".env", dir.join("logs/env.txt")).unwrap();
        assert_eq!(folder.read("env.txt"), Err(Refused::BadPath));
        // A sibling folder that starts with the same name is outside.
        fs::create_dir_all(dir.join("logs-old")).unwrap();
        fs::write(dir.join("logs-old/x.log"), "x").unwrap();
        std::os::unix::fs::symlink(dir.join("logs-old/x.log"), dir.join("logs/x.log")).unwrap();
        assert_eq!(folder.read("x.log"), Err(Refused::Outside));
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
    fn the_folder_must_exist_and_not_be_the_root() {
        assert_eq!(Folder::open("/"), Err(Refused::Root));
        assert_eq!(Folder::open("/no/such/folder"), Err(Refused::NoFolder));
        assert_eq!(Folder::open("relative"), Err(Refused::NoFolder));
        let (dir, _) = folder();
        assert_eq!(
            Folder::open(&dir.join("secret.txt").to_string_lossy()),
            Err(Refused::NoFolder)
        );
    }
}
