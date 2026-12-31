// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading the bytes of a preview, read only and bounded.
//!
//! * **This computer**: the path the user named. With `follow_links` (a path the user typed or
//!   picked) links are resolved first; without it (a path some file names, like an image in a
//!   Markdown file) a link is refused. Then the file is opened without waiting and without
//!   becoming a terminal, and only a regular file that is not on `/proc` is read: never a
//!   device, a FIFO, a socket or a folder.
//! * **An ssh host**: over the file browser's SFTP connection ([`crate::modules::files::browser::Shared`]). The
//!   path goes into the protocol as a string, never through a shell, and nothing runs on the
//!   host but the SFTP server. The size comes first (`stat`); only a regular file is opened.
//!
//! At most [`MAX_BYTES`] are read: the start of a file, or the end of a log (`tail`), so the
//! newest lines show. Nothing is written anywhere.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::{MAX_BYTES, MIN_BYTES};
use crate::i18n::tr;
use crate::modules::files::browser::{self as files, Fs};
use crate::sftp::Kind;

/// Longest path accepted.
const MAX_PATH: usize = 4096;

/// What tells that a file is another one than it was: the follow timer reloads when any part
/// differs. Size alone misses a log that was rotated or rewritten to the same length; the
/// inode is known for a file of this computer only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    pub size: Option<u64>,
    /// The time of the last change, in whole seconds (nanoseconds as well on this computer).
    pub mtime: Option<i128>,
    pub inode: Option<u64>,
}

impl Stamp {
    fn of_file(meta: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            size: Some(meta.len()),
            mtime: Some(i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec())),
            inode: Some(meta.ino()),
        }
    }

    fn of_attrs(attrs: &crate::sftp::Attrs) -> Self {
        Self {
            size: attrs.size,
            mtime: attrs
                .times
                .map(|(_, modified)| i128::from(modified) * 1_000_000_000),
            inode: None,
        }
    }
}

#[derive(Debug)]
pub struct Loaded {
    pub bytes: Vec<u8>,
    /// The size of the file when it was opened.
    pub size: Option<u64>,
    /// Size, time and inode of the file when it was opened.
    pub stamp: Stamp,
    /// The file is longer than what was read.
    pub truncated: bool,
    /// The bytes are the end of the file (the first partial line is dropped).
    pub tail: bool,
}

fn no_preview() -> String {
    tr("No preview for this kind of file.").to_owned()
}

fn check_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > MAX_PATH || path.contains('\0') {
        return Err(tr("This is not a usable path.").to_owned());
    }
    Ok(())
}

/// A path of a host as SFTP wants it: `~/x` is `x` (an SFTP session starts in the home folder and
/// no server expands `~`).
fn on_host(path: &str) -> &str {
    match path
        .strip_prefix("~/")
        .map(|rest| rest.trim_start_matches('/'))
    {
        Some(rest) if !rest.is_empty() => rest,
        _ => path,
    }
}

/// The [`Stamp`] of the file `path` if it is one fit to preview (a regular file).
pub fn stamp_of(fs: &Fs, path: &str, follow_links: bool) -> Result<Stamp, String> {
    check_path(path)?;
    match fs {
        Fs::Remote(session) => {
            let attrs = session.run(|client| client.stat(on_host(path), follow_links))?;
            if attrs.kind() != Kind::File {
                return Err(no_preview());
            }
            Ok(Stamp::of_attrs(&attrs))
        }
        Fs::Local => {
            let file = open(path, follow_links)?;
            let meta = file.metadata().map_err(|err| files::io_text(&err))?;
            Ok(Stamp::of_file(&meta))
        }
    }
}

/// Opens a local file for reading if it is a regular file off `/proc`.
fn open(path: &str, follow_links: bool) -> Result<std::fs::File, String> {
    let resolved;
    let mut path = Path::new(path);
    if follow_links {
        resolved = std::fs::canonicalize(path).map_err(|err| files::io_text(&err))?;
        path = &resolved;
    }
    if files::special(path) {
        return Err(no_preview());
    }
    let file = files::open_local(path).map_err(|err| files::io_text(&err))?;
    let meta = file.metadata().map_err(|err| files::io_text(&err))?;
    if !meta.is_file() || on_procfs(&file) {
        return Err(no_preview());
    }
    Ok(file)
}

/// Whether `file` lives on procfs (files of size 0 that mean anything but a file).
fn on_procfs(file: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    const PROC_SUPER_MAGIC: i64 = 0x9fa0;
    let mut st = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `fstatfs` fills the struct it is given; the descriptor is open for the call.
    let ok = unsafe { libc::fstatfs(file.as_raw_fd(), st.as_mut_ptr()) } == 0;
    if !ok {
        return true;
    }
    // SAFETY: initialised by the successful call above.
    let st = unsafe { st.assume_init() };
    i64::from(st.f_type as u32) == PROC_SUPER_MAGIC
}

/// Reads `path`: the first [`MAX_BYTES`], or with `tail` the last ones.
/// `max` is the most bytes read (at most [`MAX_BYTES`]).
pub fn load(
    fs: &Fs,
    path: &str,
    tail: bool,
    follow_links: bool,
    max: usize,
) -> Result<Loaded, String> {
    check_path(path)?;
    let max = max.clamp(MIN_BYTES, MAX_BYTES);
    let limit = max as u64;
    match fs {
        Fs::Local => {
            let mut file = open(path, follow_links)?;
            let meta = file.metadata().map_err(|err| files::io_text(&err))?;
            let (size, stamp) = (meta.len(), Stamp::of_file(&meta));
            let start = if tail { size.saturating_sub(limit) } else { 0 };
            file.seek(SeekFrom::Start(start))
                .map_err(|err| files::io_text(&err))?;
            let mut bytes = Vec::new();
            // One more byte tells whether the file grew past the limit meanwhile.
            read_all(&mut file, limit + 1, &mut bytes)?;
            let more = bytes.len() as u64 > limit;
            bytes.truncate(max);
            Ok(done(bytes, Some(size), stamp, start, more))
        }
        Fs::Remote(session) => {
            let path = on_host(path);
            let attrs = session.run(|client| client.stat(path, follow_links))?;
            if attrs.kind() != Kind::File {
                return Err(no_preview());
            }
            let (size, stamp) = (attrs.size, Stamp::of_attrs(&attrs));
            let start = match (tail, size) {
                (true, Some(size)) => size.saturating_sub(limit),
                _ => 0,
            };
            let mut bytes = Vec::new();
            let (_, more) = session
                .run(|client| client.read_from(path, start, &mut bytes, limit, &mut |_| {}))?;
            Ok(done(bytes, size, stamp, start, more))
        }
    }
}

/// Reads up to `max` bytes; a source that would block ends the read (a file that is not
/// really one).
fn read_all(file: &mut std::fs::File, max: u64, out: &mut Vec<u8>) -> Result<(), String> {
    let mut chunk = [0u8; 64 * 1024];
    while (out.len() as u64) < max {
        let want = chunk.len().min((max - out.len() as u64) as usize);
        match file.read(&mut chunk[..want]) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(err) => return Err(files::io_text(&err)),
        }
    }
    Ok(())
}

/// A tail starts mid-line unless it starts at the first byte: drop that partial line.
fn done(mut bytes: Vec<u8>, size: Option<u64>, stamp: Stamp, start: u64, more: bool) -> Loaded {
    let tail = start > 0;
    if tail {
        let cut = bytes
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |i| i + 1);
        bytes.drain(..cut);
    }
    Loaded {
        bytes,
        size,
        stamp,
        truncated: tail || more,
        tail,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::modules::files::browser::{Session, Shared};
    use crate::test_dir::TempDir;

    fn remote(root: &Path) -> Fs {
        let (reader, writer) = crate::sftp::fake::start(root);
        Fs::Remote(Shared::new(Session::over(reader, writer).expect("hello")))
    }

    #[test]
    fn a_local_file_is_read_and_special_files_are_refused() {
        let dir = TempDir::new();
        let file = dir.join("a.txt");
        std::fs::write(&file, "hello\n").unwrap();
        let path = file.to_str().unwrap();
        let loaded = load(&Fs::Local, path, false, true, MAX_BYTES).unwrap();
        assert_eq!(loaded.bytes, b"hello\n");
        assert_eq!(loaded.size, Some(6));
        assert!(!loaded.truncated);
        assert_eq!(stamp_of(&Fs::Local, path, true).unwrap().size, Some(6));
        assert_eq!(stamp_of(&Fs::Local, path, true).unwrap(), loaded.stamp);
        // a folder, a missing file, a FIFO, a device, procfs
        let fifo = dir.join("fifo");
        let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: `name` is a valid NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        for bad in [
            dir.path().to_str().unwrap(),
            fifo.to_str().unwrap(),
            "/dev/null",
            "/dev/zero",
            "/proc/self/mem",
            "/proc/cpuinfo",
            dir.join("missing").to_str().unwrap(),
            "",
        ] {
            assert!(
                load(&Fs::Local, bad, false, true, MAX_BYTES).is_err(),
                "{bad}"
            );
            assert!(stamp_of(&Fs::Local, bad, true).is_err(), "{bad}");
        }
    }

    #[test]
    fn links_are_followed_only_for_a_path_the_user_named() {
        let dir = TempDir::new();
        let file = dir.join("real.txt");
        std::fs::write(&file, "x").unwrap();
        let link = dir.join("link.txt");
        symlink(&file, &link).unwrap();
        let path = link.to_str().unwrap();
        assert_eq!(
            load(&Fs::Local, path, false, true, MAX_BYTES)
                .unwrap()
                .bytes,
            b"x"
        );
        assert!(load(&Fs::Local, path, false, false, MAX_BYTES).is_err());
        // a link to a device is refused after it was resolved
        let dev = dir.join("dev");
        symlink("/dev/zero", &dev).unwrap();
        assert!(load(&Fs::Local, dev.to_str().unwrap(), false, true, MAX_BYTES).is_err());
    }

    #[test]
    fn a_big_file_is_cut_at_the_limit_and_a_log_shows_its_end() {
        let dir = TempDir::new();
        let file = dir.join("big.log");
        let mut text = String::new();
        let mut i = 0;
        while text.len() < MAX_BYTES + 5000 {
            text.push_str(&format!("line {i:07}\n"));
            i += 1;
        }
        std::fs::write(&file, &text).unwrap();
        let path = file.to_str().unwrap();
        let head = load(&Fs::Local, path, false, true, MAX_BYTES).unwrap();
        assert_eq!(head.bytes.len(), MAX_BYTES);
        assert!(head.truncated && !head.tail);
        assert!(head.bytes.starts_with(b"line 0000000\n"));
        let tail = load(&Fs::Local, path, true, true, MAX_BYTES).unwrap();
        assert!(tail.truncated && tail.tail);
        assert!(tail.bytes.starts_with(b"line "), "starts at a line");
        assert!(tail
            .bytes
            .ends_with(format!("line {:07}\n", i - 1).as_bytes()));
        assert!(tail.bytes.len() <= MAX_BYTES);
    }

    #[test]
    fn a_remote_file_is_read_over_sftp_by_the_same_rules() {
        let dir = TempDir::new();
        std::fs::write(dir.join("a.txt"), "remote text\n").unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();
        let mut big = String::new();
        let mut i = 0;
        while big.len() < MAX_BYTES + 5000 {
            big.push_str(&format!("row {i:07}\n"));
            i += 1;
        }
        std::fs::write(dir.join("big.log"), &big).unwrap();
        let fs = remote(dir.path());
        let loaded = load(&fs, "/a.txt", false, true, MAX_BYTES).unwrap();
        assert_eq!(loaded.bytes, b"remote text\n");
        assert_eq!(loaded.size, Some(12));
        assert!(load(&fs, "/sub", false, true, MAX_BYTES).is_err());
        assert!(load(&fs, "/missing", false, true, MAX_BYTES).is_err());
        // `~/x` is the home folder of the host, where the session starts
        for home in ["~/a.txt", "~//a.txt"] {
            assert_eq!(
                load(&fs, home, false, true, MAX_BYTES).unwrap().bytes,
                b"remote text\n",
                "{home}"
            );
            assert_eq!(stamp_of(&fs, home, true).unwrap().size, Some(12), "{home}");
        }
        assert!(load(&fs, "~/", false, true, MAX_BYTES).is_err());
        // a path with shell characters is only a name
        assert!(load(&fs, "/a.txt; echo hi", false, true, MAX_BYTES).is_err());
        let head = load(&fs, "/big.log", false, true, MAX_BYTES).unwrap();
        assert_eq!(head.bytes.len(), MAX_BYTES);
        assert!(head.truncated);
        let tail = load(&fs, "/big.log", true, true, MAX_BYTES).unwrap();
        assert!(tail.tail && tail.bytes.starts_with(b"row "));
        assert!(tail
            .bytes
            .ends_with(format!("row {:07}\n", i - 1).as_bytes()));
    }

    #[test]
    fn unusable_paths_are_refused_before_anything_is_opened() {
        for bad in ["", "a\0b", &"x".repeat(5000)] {
            assert!(load(&Fs::Local, bad, false, true, MAX_BYTES).is_err());
        }
    }
}
