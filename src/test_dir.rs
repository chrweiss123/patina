// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: a fresh, private temporary directory.
//!
//! The name is not predictable and the directory is created by the test itself (mode
//! 0700, never an existing one), so another user of a shared machine cannot place a
//! directory, a link or files there beforehand. It is removed on drop.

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

/// Creates a new directory (0700) with a name nobody can guess; never an existing one.
fn fresh() -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let base = std::env::temp_dir();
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
}
