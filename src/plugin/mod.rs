// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin packages of API 7 (Patina 3.0): the format of `plugin.toml`, the package file, its
//! signature, repositories and the install folder.
//!
//! - `manifest`: plugin.toml, read strictly.
//! - `sign`: hybrid Ed25519 + ML-DSA-87 signatures (the composite scheme of `patina-link`), key
//!   files and fingerprints.
//! - `archive`: the package (`.patina-plugin`, a plain ustar archive with a hash list and a
//!   signature), its limits, `open` and `pack`.
//! - `repo`: the signed list of a repository (`index.json`) of API 7 packages.
//! - `install`: the data folder: install, enable, disable, remove, and the consent record that
//!   is kept apart from the package.
//! - `registration`: `check_registration`, what `init` registers against `[docks]`.
//! - `component`: a component imports only what its rights open (without running it).
//! - `tool`: `patina --plugin-tool` for API 7.
//!
//! The app-facing errors are English text for authors and the log; the integrator maps the
//! variants to Fluent messages where the UI shows them.

pub mod archive;
pub mod counter;
pub mod manifest;
pub mod net;
pub mod patina_args;
pub mod repo;
pub mod secret;
pub mod sign;
pub mod sources;
pub mod store;
pub mod tree;
pub mod trust;
pub mod values;

#[cfg(test)]
pub mod fixtures;

#[cfg(not(fuzzing))]
pub mod component;
#[cfg(all(test, not(fuzzing)))]
mod examples_check;
pub mod install;
#[cfg(not(fuzzing))]
pub mod registration;
#[cfg(not(fuzzing))]
pub mod tool;

/// The name of the package file's manifest.
pub const MANIFEST: &str = "plugin.toml";

/// At most this many plugins are installed (and listed).
pub const MAX_INSTALLED: usize = 128;

/// A plugin id is a folder name: nothing but `[a-z0-9-]` gets in (no dots, no slashes).
pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 40
        && bytes[0] != b'-'
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// `$XDG_DATA_HOME/patina` (or `~/.local/share/patina`). Tests never touch the real one.
pub fn data_dir() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::envpath::data_home_from(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
        .map(|base| base.join("patina"))
}

/// The folder with one sub-folder per installed plugin.
pub fn plugins_dir(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("plugins")
}

/// The remembered signing keys (trust on first use).
pub fn keys_path(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("plugin-keys.toml")
}

/// A one-line text from a plugin for the UI: hidden characters removed, at most `max` characters.
pub fn shown(text: &str, max: usize) -> String {
    crate::cleantext::ellipsize(&crate::cleantext::one_line(text), max).0
}

/// A plugin's title for texts to the user: cut to 60 characters, and followed by its id in
/// brackets unless the title says no more than the id does.
pub fn labelled(title: &str, id: &str) -> String {
    let title = shown(title, 60);
    if title.eq_ignore_ascii_case(id) {
        title
    } else {
        format!("{title} ({id})")
    }
}

/// Who is named in a question to the user and in the log of a plugin's action: the folder name
/// and the title the plugin gave itself (a one-line text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sender {
    pub name: String,
    pub title: String,
}

#[cfg(test)]
mod label_tests {
    use super::labelled;

    #[test]
    fn a_title_never_stands_without_the_id_that_cannot_be_chosen_twice() {
        // A plugin that calls itself like Patina or like another plugin is still named by its folder.
        assert_eq!(labelled("Patina", "evil"), "Patina (evil)");
        assert_eq!(
            labelled("Password filler", "evil"),
            "Password filler (evil)"
        );
        assert_eq!(labelled("alarm-list", "alarm-list"), "alarm-list");
        assert_eq!(labelled("Alarm-List", "alarm-list"), "Alarm-List");
        // Hidden characters and line breaks of the title are gone, the length is cut.
        let long = labelled(&format!("A\u{202e}\nB{}", "x".repeat(100)), "p");
        assert!(long.ends_with(" (p)") && !long.contains('\u{202e}') && !long.contains('\n'));
        assert!(long.chars().count() <= 60 + 4);
    }
}
