// SPDX-License-Identifier: GPL-3.0-or-later
//! The KeePass files of the Secrets page as the settings remember them (`[secrets]
//! kdbx_files`: paths only, never a password). On its own so that the config and the fuzz
//! crate need nothing else of `secret_sources`.

use std::path::PathBuf;

/// Most KeePass files on the page.
pub const MAX_FILES: usize = 16;

/// A KeePass file as remembered in the settings (never its password).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KdbxFile {
    pub path: PathBuf,
    pub key_file: Option<PathBuf>,
}

impl KdbxFile {
    /// As written in `[secrets] kdbx_files`: the path, then a tab and the key file if any.
    pub fn to_config(&self) -> String {
        match &self.key_file {
            Some(key) => format!("{}\t{}", self.path.display(), key.display()),
            None => self.path.display().to_string(),
        }
    }

    /// One item of `[secrets] kdbx_files`, if it is two absolute paths at most (text, no line
    /// breaks, at most 4096 bytes each).
    pub fn from_config(item: &str) -> Option<KdbxFile> {
        let (path, key) = match item.split_once('\t') {
            Some((path, key)) => (path, Some(key)),
            None => (item, None),
        };
        let checked = |text: &str| {
            let ok = text.starts_with('/')
                && text.len() <= 4096
                && !text.contains(['\t', '\n', '\r', '\0']);
            ok.then(|| PathBuf::from(text))
        };
        Some(KdbxFile {
            path: checked(path)?,
            key_file: match key {
                Some(key) => Some(checked(key)?),
                None => None,
            },
        })
    }
}
