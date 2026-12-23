// SPDX-License-Identifier: GPL-3.0-or-later
//! Directories taken from the environment, in one place.
//!
//! A path from an environment variable is only used when it is absolute: a relative
//! `HOME` or `XDG_*` value would point into whatever the current directory is (the XDG
//! specification says to ignore a relative `XDG_*` value). Values are read as `OsString`,
//! so a name that is not UTF-8 is a path like any other.

use std::ffi::OsString;
use std::path::PathBuf;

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

#[cfg(test)]
mod tests {
    use super::*;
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
