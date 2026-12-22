// SPDX-License-Identifier: GPL-3.0-or-later
//! File helpers for the host lists and the history: where the files are, bounded reading and
//! atomic, private writing (the helpers of `config.rs`, so the guarantees are the same).

use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// `$XDG_CONFIG_HOME/patina/<name>` (default `~/.config/patina/<name>`).
/// Tests never touch the user's real files: they get `None`.
pub fn config_file(name: &str) -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(crate::config::config_path()?.with_file_name(name))
}

/// `$XDG_STATE_HOME/patina/<name>` (default `~/.local/state/patina/<name>`).
/// Tests never touch the user's real files: they get `None`.
pub fn state_file(name: &str) -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let dir = crate::session_state::state_dir_from(
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
    )?;
    Some(dir.join(name))
}

pub use crate::config::read_bounded;

/// Atomic, private write of `bytes` (see `config::write_atomic`).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::config::write_atomic(path, |file| file.write_all(bytes))
}

#[cfg(test)]
pub mod test_support {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A temporary directory that is removed on drop.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "patina-hosts-test-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn mode(path: &std::path::Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{mode, TempDir};
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn real_paths_are_off_in_tests() {
        assert_eq!(config_file("hosts.toml"), None);
        assert_eq!(state_file("host-history.json"), None);
    }

    #[test]
    fn writes_privately_and_atomically() {
        let temp = TempDir::new();
        let path = temp.0.join("a").join("patina").join("f.txt");
        write_atomic(&path, b"one").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one");
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);

        // An existing, too open directory and file are tightened.
        fs::set_permissions(path.parent().unwrap(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        // No temp files are left behind.
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn a_symbolic_link_is_replaced_not_followed() {
        let temp = TempDir::new();
        let target = temp.0.join("target");
        fs::write(&target, "keep").unwrap();
        let path = temp.0.join("dir").join("f");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        assert!(!fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn bounded_reading() {
        let temp = TempDir::new();
        let path = temp.0.join("f");
        assert!(read_bounded(&path, 10).unwrap().is_none());
        fs::write(&path, "0123456789").unwrap();
        assert_eq!(
            read_bounded(&path, 10).unwrap().as_deref(),
            Some("0123456789")
        );
        assert!(read_bounded(&path, 9).is_err());
        fs::write(&path, b"\xff\xfe").unwrap();
        assert!(read_bounded(&path, 10).is_err());
        assert!(read_bounded(&temp.0, 10).is_err());
        assert!(read_bounded(Path::new("/dev/zero"), 10).is_err());
        // A FIFO is refused at once (opening it the usual way waits for a writer).
        let fifo = temp.0.join("fifo");
        crate::config::make_fifo(&fifo);
        assert!(read_bounded(&fifo, 10).is_err());
    }
}
