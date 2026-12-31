// SPDX-License-Identifier: GPL-3.0-or-later
//! Directories taken from the environment, in one place.
//!
//! A path from an environment variable is only used when it is absolute: a relative
//! `HOME` or `XDG_*` value would point into whatever the current directory is (the XDG
//! specification says to ignore a relative `XDG_*` value). Values are read as `OsString`,
//! so a name that is not UTF-8 is a path like any other.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The value as a path, if it is set, not empty and absolute.
pub fn absolute(value: Option<OsString>) -> Option<PathBuf> {
    value
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The absolute path in the environment variable `name`.
pub fn var(name: &str) -> Option<PathBuf> {
    absolute(std::env::var_os(name))
}

/// The home directory (`$HOME`, absolute only).
pub fn home() -> Option<PathBuf> {
    var("HOME")
}

/// `$XDG_CONFIG_HOME` (absolute), otherwise `~/.config`.
pub fn config_home_from(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    absolute(xdg).or_else(|| absolute(home).map(|home| home.join(".config")))
}

/// `$XDG_CACHE_HOME` (absolute), otherwise `~/.cache`.
pub fn cache_home_from(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    absolute(xdg).or_else(|| absolute(home).map(|home| home.join(".cache")))
}

/// `$XDG_DATA_HOME` (absolute), otherwise `~/.local/share`.
pub fn data_home_from(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    absolute(xdg).or_else(|| absolute(home).map(|home| home.join(".local/share")))
}

/// `$XDG_STATE_HOME` (absolute), otherwise `~/.local/state`.
pub fn state_home_from(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    absolute(xdg).or_else(|| absolute(home).map(|home| home.join(".local/state")))
}

/// Whether `path` is a regular file with an execute bit set.
pub fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// The first executable regular file `name` in the directories of `path` (a `PATH` value).
/// Relative and empty entries (which would mean the current directory) are skipped.
pub fn find_in_path(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| is_executable(file))
}

/// The folders only an administrator writes to: where the tools of the vault (security key, TPM)
/// are looked for, never in the user's own `PATH` (a program planted there would see the
/// salts and secrets those tools handle).
pub const SYSTEM_BIN: &str = "/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin:/run/wrappers/bin:/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin";

/// [`find_in_path`] in [`SYSTEM_BIN`] only.
pub fn find_system(name: &str) -> Option<PathBuf> {
    find_in_path(name, Some(OsStr::new(SYSTEM_BIN)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::ffi::OsStringExt;

    fn os(text: &str) -> Option<OsString> {
        Some(OsString::from(text))
    }

    #[test]
    fn only_absolute_values_count() {
        assert_eq!(absolute(os("/a/b")), Some(PathBuf::from("/a/b")));
        for bad in [None, os(""), os("rel/dir"), os("."), os("~/x")] {
            assert_eq!(absolute(bad.clone()), None, "{bad:?}");
        }
    }

    #[test]
    fn the_xdg_value_wins_when_absolute_otherwise_home_is_used() {
        assert_eq!(
            config_home_from(os("/x/cfg"), os("/home/u")),
            Some(PathBuf::from("/x/cfg"))
        );
        assert_eq!(
            config_home_from(os("cfg"), os("/home/u")),
            Some(PathBuf::from("/home/u/.config")),
            "a relative value is ignored"
        );
        assert_eq!(
            config_home_from(None, os("/home/u")),
            Some(PathBuf::from("/home/u/.config"))
        );
        assert_eq!(
            config_home_from(None, os("home/u")),
            None,
            "a relative HOME is no home"
        );
        assert_eq!(config_home_from(None, None), None);
        assert_eq!(
            data_home_from(os("/x/data"), os("/home/u")),
            Some(PathBuf::from("/x/data"))
        );
        assert_eq!(
            data_home_from(os("data"), os("/home/u")),
            Some(PathBuf::from("/home/u/.local/share"))
        );
        assert_eq!(data_home_from(None, os("u")), None);
        assert_eq!(
            cache_home_from(os("../c"), os("/home/u")),
            Some(PathBuf::from("/home/u/.cache"))
        );
        assert_eq!(cache_home_from(os("/c"), None), Some(PathBuf::from("/c")));
        assert_eq!(cache_home_from(None, os("")), None);
        assert_eq!(
            state_home_from(os("/s"), os("/home/u")),
            Some(PathBuf::from("/s"))
        );
        assert_eq!(
            state_home_from(os("s"), os("/home/u")),
            Some(PathBuf::from("/home/u/.local/state"))
        );
        assert_eq!(state_home_from(None, None), None);
    }

    #[test]
    fn the_tools_of_the_vault_come_from_administrator_folders_only() {
        let dirs: Vec<_> = std::env::split_paths(SYSTEM_BIN).collect();
        assert!(dirs.iter().all(|dir| dir.is_absolute()));
        assert!(dirs
            .iter()
            .all(|dir| !dir.starts_with("/home") && !dir.starts_with("/tmp")));
        // A tool of the user's own PATH is no tool of the vault, however it is named.
        let temp = TempDir::new();
        let tool = temp.0.join("fido2-assert");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(find_in_path("fido2-assert", Some(temp.0.as_os_str())).is_some());
        assert!(find_system("fido2-assert").is_none_or(|found| found.parent() != Some(&temp.0)));
        assert!(find_system("sh").is_some_and(|sh| dirs.iter().any(|dir| sh.starts_with(dir))));
    }

    #[test]
    fn path_search_skips_relative_entries() {
        let temp = TempDir::new();
        let bin = temp.0.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let tool = bin.join("tool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        assert_eq!(
            find_in_path("tool", Some(bin.as_os_str())),
            None,
            "not executable"
        );
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_executable(&tool));
        let path = std::env::join_paths([PathBuf::from("/nonexistent"), bin.clone()]).unwrap();
        assert_eq!(find_in_path("tool", Some(&path)), Some(tool));
        assert_eq!(find_in_path("tool", Some(OsStr::new("bin:.:"))), None);
        assert_eq!(find_in_path("tool", None), None);
        std::fs::create_dir_all(bin.join("dir")).unwrap();
        assert!(!is_executable(&bin.join("dir")));
        assert_eq!(find_in_path("dir", Some(bin.as_os_str())), None);
    }

    #[test]
    fn values_that_are_not_utf8_are_paths_too() {
        let raw = OsString::from_vec(b"/home/caf\xe9".to_vec());
        assert_eq!(
            config_home_from(None, Some(raw.clone())),
            Some(PathBuf::from(raw).join(".config"))
        );
    }
}
