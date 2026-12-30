// SPDX-License-Identifier: GPL-3.0-or-later
//! The file the user typed for an export (the IOC card): where it goes and how it is written.

use std::path::{Component, Path, PathBuf};

use crate::i18n::tr;

/// The file the user typed: absolute or starting with `~/`, naming a file (not a folder).
pub fn chosen_path(typed: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    let typed = typed.trim();
    let full = || tr("Enter a full path (or one starting with ~/).").to_owned();
    if typed.is_empty() {
        return Err(full());
    }
    let names_a_file = typed != "~"
        && !typed.ends_with('/')
        && matches!(
            Path::new(typed).components().next_back(),
            Some(Component::Normal(_))
        );
    if !names_a_file {
        return Err(tr("Enter the path of a file, not of a folder.").to_owned());
    }
    crate::profiles::expand_home(typed, home).ok_or_else(full)
}

/// Writes `content` as the new file `path` (never over an existing file or a link, mode 600);
/// the file's name.
pub fn save(path: &Path, content: &[u8]) -> Result<String, String> {
    crate::transfer::files::write_export(path, content)?;
    Ok(path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_names_a_file() {
        let home = Path::new("/home/a");
        assert_eq!(
            chosen_path("~/x.txt", Some(home)).unwrap(),
            Path::new("/home/a/x.txt")
        );
        assert!(chosen_path("", Some(home)).is_err());
        assert!(chosen_path("/tmp/", Some(home)).is_err());
        assert!(chosen_path("~", Some(home)).is_err());
        assert!(chosen_path("relative", Some(home)).is_err());
    }
}
