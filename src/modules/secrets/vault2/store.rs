// SPDX-License-Identifier: GPL-3.0-or-later
//! The vault file on disk: reading, writing atomically, and the lock between two Patinas.

use std::io::{self, Read};
use std::path::Path;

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
    file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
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

/// Like [`write_file`] for a file in a folder the user chose (a backup): the folder is made 700
/// when it does not exist, and set to 700 either way.
pub fn write_file_in_folder(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    use std::io::Write;
    crate::config::write_atomic_as(path, true, |out| out.write_all(bytes))?;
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

/// A private copy of `from` at `to` (600): used for the safety copies before a risky change.
pub fn copy_private(from: &Path, to: &Path) -> Result<(), Error> {
    let bytes = read_file(from)?;
    write_file(to, &bytes)
}
