// SPDX-License-Identifier: GPL-3.0-or-later
//! The vault file on disk: reading, writing atomically, and the lock between two Patinas.

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use aws_lc_rs::digest;

use super::format::MAX_FILE;
use super::Error;

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let digest = digest::digest(&digest::SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

/// Reads a vault file: a regular file (never through a link, never waiting on a FIFO) of at most
/// [`MAX_FILE`] bytes (one more is read to tell).
pub fn read_file(path: &Path) -> Result<Vec<u8>, Error> {
    read_file_max(path, MAX_FILE)
}

/// [`read_file`] with another limit (one byte more than `max` means "too large").
pub fn read_file_max(path: &Path, max: usize) -> Result<Vec<u8>, Error> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(Error::NoVault),
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => return Err(Error::Format),
        other => other?,
    };
    if !file.metadata()?.is_file() {
        return Err(Error::Format);
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Whether the file at `path` can be a vault of this format: it reads, and its structure parses
/// (the key derivation settings are not judged here: the unlock says what is wrong with them).
/// A file that is gone counts as fine (somebody else decides what no file means).
pub fn is_readable_vault(path: &Path) -> bool {
    use super::kdf::{KdfParams, Policy};
    const ANY: Policy = Policy {
        floor: KdfParams {
            mem_kib: 8,
            passes: 1,
            lanes: 1,
        },
        ceiling: KdfParams {
            mem_kib: u32::MAX,
            passes: u32::MAX,
            lanes: u32::MAX,
        },
    };
    match read_file(path) {
        Ok(bytes) => super::format::parse(&bytes, &ANY).is_ok(),
        Err(Error::NoVault) => true,
        Err(_) => false,
    }
}

/// Writes the file atomically: temporary file (600) in the same folder, flushed, renamed over the
/// target, then the folder flushed (so the rename survives a power cut). The folder of the
/// vault is made 700; a link in its place is refused.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    use std::io::Write;
    crate::logging::write_state_file(path, true, |out| out.write_all(bytes))?;
    sync_dir(path);
    Ok(())
}

/// Like [`write_file`] for a file that must be new: whatever is at `path` (a file, a damaged
/// vault, a folder, a link, also one that appears while this runs) stays as it is and the call
/// fails with [`Error::Exists`]. The file appears whole or not at all (the name is taken by
/// `renameat2(RENAME_NOREPLACE)`, no look-then-write).
pub fn write_file_new(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    use std::io::Write;
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or(Error::Io(io::ErrorKind::InvalidInput))?;
    crate::logging::make_state_dir(dir)?;
    match crate::config::write_atomic_new(path, true, |out| out.write_all(bytes)) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return Err(Error::Exists),
        Err(err) => return Err(err.into()),
    }
    sync_dir(path);
    Ok(())
}

/// Keeps `bytes` under the first free name of `path`, `path.1`, `path.2` ...: nothing is ever
/// replaced (mode 600, whole or not at all). With `reuse` a file with the same bytes already
/// there counts as the copy. Returns the name used.
pub fn keep_copy(path: &Path, bytes: &[u8], reuse: bool) -> Result<PathBuf, Error> {
    for n in 0..100 {
        let candidate = if n == 0 {
            path.to_owned()
        } else {
            super::vault::suffixed(path, &format!(".{n}"))
        };
        match write_file_new(&candidate, bytes) {
            Ok(()) => return Ok(candidate),
            Err(Error::Exists) => {
                if reuse && read_file(&candidate).is_ok_and(|existing| existing == bytes) {
                    return Ok(candidate);
                }
            }
            Err(err) => return Err(err),
        }
    }
    Err(Error::Exists)
}

/// Like [`write_file`] for a file in a folder the user chose (a backup): a missing folder is made
/// 700 (and its missing parents); an existing folder is left as it is, whoever owns it. The file
/// is 600, written to a temporary name first and renamed, never over an existing file or a link.
pub fn write_file_in_folder(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or(Error::Io(io::ErrorKind::InvalidInput))?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let name = path
        .file_name()
        .ok_or(Error::Io(io::ErrorKind::InvalidInput))?;
    let mut temp_name = std::ffi::OsString::from(".");
    temp_name.push(name);
    temp_name.push(".tmp");
    let temp = dir.join(temp_name);
    // A temporary file that is there already is another writer's (a second Patina backing up
    // into this folder in the same second): it stays, and this name counts as taken.
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)
    {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return Err(Error::Exists),
        Err(err) => return Err(err.into()),
    };
    let result = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        // Never over another file (a backup is not replaced), also not one that appears now.
        crate::first_start::rename_noreplace(&temp, path)
    })();
    let _ = std::fs::remove_file(&temp);
    match result {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return Err(Error::Exists),
        Err(err) => return Err(err.into()),
    }
    sync_dir(path);
    Ok(())
}

fn sync_dir(path: &Path) {
    if let Some(dir) = path.parent() {
        if let Ok(dir) = std::fs::File::open(dir) {
            let _ = dir.sync_all();
        }
    }
}

/// The lock of the vault's writers: `<vault>.lock` next to the file, held while a write checks
/// and replaces the file.
pub fn writer_lock(path: &Path) -> Result<std::fs::File, Error> {
    let (Some(dir), Some(file)) = (
        path.parent().filter(|dir| !dir.as_os_str().is_empty()),
        path.file_name(),
    ) else {
        return Err(Error::Io(io::ErrorKind::InvalidInput));
    };
    crate::logging::make_state_dir(dir)?;
    let mut name = file.to_owned();
    name.push(".lock");
    crate::instance::lock(&dir.join(name)).map_err(|_| Error::Io(io::ErrorKind::WouldBlock))
}
