// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: a fresh, private temporary directory.
//!
//! The name is not predictable and the directory is created by the test itself (mode
//! 0700, never an existing one), so another user of a shared machine cannot place a
//! directory, a link or files there beforehand. It is removed on drop.
//!
//! See also `test_env.rs` for the environment of the programs the tests start.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A temporary directory that is removed on drop. `.0` is the path a test works with: the
/// directory itself, or a path inside it (see [`TempDir::sub`], [`TempDir::missing`]).
pub struct TempDir(pub PathBuf, PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let root = fresh();
        Self(root.clone(), root)
    }

    /// A directory `name` inside a fresh one (`name` only makes failures easier to read).
    pub fn sub(name: &str) -> Self {
        let dir = Self::missing(name);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir.0)
            .unwrap();
        dir
    }

    /// A path `name` inside a fresh directory that does not exist yet, for code that is
    /// to create it.
    pub fn missing(name: &str) -> Self {
        let root = fresh();
        Self(root.join(name), root)
    }

    /// Like [`TempDir::new`], for programs the test writes and runs: where files may be
    /// executed. The temporary folder is mounted `noexec` on some systems; then the folder of
    /// the test binary is used (it runs from there, so programs may run there too).
    pub fn for_programs() -> Self {
        let base = std::env::temp_dir();
        let root = if mounted_noexec(&base) {
            let exe = std::env::current_exe().expect("the path of the test binary");
            // target/<profile>/deps/<binary> → target/<profile>/test-programs
            let dir = exe
                .parent()
                .and_then(Path::parent)
                .expect("the test binary is in a folder")
                .join("test-programs");
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => panic!("no folder for test programs in {}: {err}", dir.display()),
            }
            fresh_in(&dir)
        } else {
            fresh_in(&base)
        };
        Self(root.clone(), root)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Default for TempDir {
    fn default() -> Self {
        Self::new()
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

/// Is the file system of `path` mounted `noexec`? Unknown counts as no.
fn mounted_noexec(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a valid C string and `stat` a plain-old-data struct for the result.
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        libc::statvfs(path.as_ptr(), &mut stat) == 0 && stat.f_flag & libc::ST_NOEXEC != 0
    }
}

/// Creates a new directory (0700) in the temporary folder with a name nobody can guess;
/// never an existing one.
fn fresh() -> PathBuf {
    fresh_in(&std::env::temp_dir())
}

/// Like [`fresh`], in `base`.
fn fresh_in(base: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        // `RandomState` is seeded from the system's random source.
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        hasher.write_u128(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        let path = base.join(format!(
            "patina-test-{}-{:016x}",
            std::process::id(),
            hasher.finish()
        ));
        match std::fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return path,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("no temporary directory in {}: {err}", base.display()),
        }
    }
    panic!("no free name for a temporary directory");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn each_directory_is_new_private_and_removed_on_drop() {
        let a = TempDir::new();
        let b = TempDir::new();
        assert_ne!(a.path(), b.path());
        let meta = std::fs::symlink_metadata(a.path()).unwrap();
        assert!(meta.is_dir());
        assert_eq!(meta.permissions().mode() & 0o777, 0o700);
        let path = a.path().to_owned();
        drop(a);
        assert!(!path.exists());
        // Inside a fresh directory: created or not; the whole fresh directory goes on drop.
        let sub = TempDir::sub("x");
        assert!(sub.is_dir() && sub.ends_with("x"));
        let missing = TempDir::missing("y");
        assert!(!missing.exists() && missing.parent().unwrap().is_dir());
        let root = missing.parent().unwrap().to_owned();
        drop(missing);
        assert!(!root.exists());
    }

    #[test]
    fn programs_can_run_from_their_directory() {
        let dir = TempDir::for_programs();
        assert!(!mounted_noexec(dir.path()));
        let meta = std::fs::symlink_metadata(dir.path()).unwrap();
        assert!(meta.is_dir());
        assert_eq!(meta.permissions().mode() & 0o777, 0o700);
        let program = dir.join("hello");
        std::fs::write(&program, "#!/bin/sh\necho hello\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        // Another test thread may fork while the file is still open for writing ("Text file
        // busy" until that child's exec).
        let output =
            crate::subprocess::retry_busy(|| std::process::Command::new(&program).output())
                .unwrap();
        assert_eq!(output.stdout, b"hello\n");
        let path = dir.path().to_owned();
        drop(dir);
        assert!(!path.exists());
    }
}
