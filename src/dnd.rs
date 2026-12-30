// SPDX-License-Identifier: GPL-3.0-or-later
//! Files dropped on the window (the app side is `dnd_app.rs`, see `docs/drag-and-drop.md`):
//! the text a drop types into a local pane, the files a drop uploads to a host, and the folder
//! typed for that upload.
//!
//! A path is typed only as one shell word in single quotes (`files::quote`: POSIX shells and
//! fish), and never when it holds a control or invisible character: a line break in it would
//! run the command, a direction mark would make it read as another one. Nothing here presses
//! Enter.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cleantext;
use crate::i18n::tr;
use crate::modules::files::browser as files;

/// `path` as one shell word, or `None` when it cannot be typed: not valid UTF-8, empty, or
/// with a control or invisible character.
pub fn shell_word(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    if text.is_empty() || text.chars().any(cleantext::is_hidden) {
        return None;
    }
    Some(files::quote(text))
}

/// What a drop on a local pane types: each usable path as one word with a space after it (so
/// the next word can follow at once), and how many paths were refused.
pub fn typed_text(paths: &[PathBuf]) -> (String, usize) {
    let mut text = String::new();
    let mut refused = 0;
    for path in paths {
        match shell_word(path) {
            Some(word) => {
                text.push_str(&word);
                text.push(' ');
            }
            None => refused += 1,
        }
    }
    (text, refused)
}

/// A file a drop uploads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    /// The file itself: a dropped link is followed here, once (the user dropped it).
    pub path: PathBuf,
    /// The name on the host: that of what was dropped.
    pub name: String,
    pub size: u64,
}

/// Why a dropped path is not uploaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not valid text, or a control or invisible character in the path or name.
    Unprintable,
    /// A folder or a special file: only files are uploaded.
    NotAFile,
    /// It cannot be read (gone, no permission, a broken link).
    Unreadable,
}

/// The dropped `path` as a file to upload.
pub fn upload_item(path: &Path) -> Result<Upload, Refused> {
    let text = path.to_str().ok_or(Refused::Unprintable)?;
    if text.chars().any(cleantext::is_hidden) {
        return Err(Refused::Unprintable);
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(Refused::Unprintable)?;
    if files::new_name_problem(name).is_some() {
        return Err(Refused::Unprintable);
    }
    let real = fs::canonicalize(path).map_err(|_| Refused::Unreadable)?;
    let meta = fs::metadata(&real).map_err(|_| Refused::Unreadable)?;
    if !meta.is_file() {
        return Err(Refused::NotAFile);
    }
    Ok(Upload {
        path: real,
        name: name.to_owned(),
        size: meta.len(),
    })
}

/// The folder typed in the card as an SFTP path: `~` and `~/…` stand for the login folder
/// `home` (SFTP knows no `~`), anything else is used as typed (relative to the login folder,
/// as SFTP does). The error says why it cannot be one.
pub fn folder(typed: &str, home: &str) -> Result<String, &'static str> {
    if typed.trim().is_empty() {
        return Err(tr("Type a folder."));
    }
    if typed.chars().any(cleantext::is_hidden) {
        return Err(tr("A folder cannot contain control characters."));
    }
    if typed == "~" {
        return Ok(home.to_owned());
    }
    Ok(match typed.strip_prefix("~/") {
        Some(rest) => files::join(home, rest),
        None => typed.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStrExt;

    use super::*;
    use crate::test_dir::TempDir;

    #[test]
    fn paths_become_single_quoted_words_without_enter() {
        let paths = [
            PathBuf::from("/tmp/plain.txt"),
            PathBuf::from("/tmp/with space/it's \"x\".txt"),
            PathBuf::from("/tmp/Grüße/日本.txt"),
            PathBuf::from("/tmp/$(rm -rf ~)`x`;&|"),
        ];
        let (text, refused) = typed_text(&paths);
        assert_eq!(refused, 0);
        assert_eq!(
            text,
            "'/tmp/plain.txt' '/tmp/with space/it'\\''s \"x\".txt' '/tmp/Grüße/日本.txt' \
             '/tmp/$(rm -rf ~)`x`;&|' "
        );
        assert!(!text.contains('\r') && !text.contains('\n'));
    }

    #[test]
    fn paths_with_control_or_invisible_characters_are_refused() {
        let bad = [
            PathBuf::from("/tmp/a\nrm -rf ~"),
            PathBuf::from("/tmp/a\rb"),
            PathBuf::from("/tmp/a\u{1b}[31mb"),
            PathBuf::from("/tmp/evil\u{202e}txt.sh"),
            PathBuf::from("/tmp/zero\u{200b}width"),
            PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/\xff\xfe")),
            PathBuf::new(),
        ];
        for path in &bad {
            assert_eq!(shell_word(path), None, "{path:?}");
        }
        let mut paths = bad.to_vec();
        paths.push(PathBuf::from("/tmp/ok"));
        assert_eq!(typed_text(&paths), ("'/tmp/ok' ".to_owned(), bad.len()));
    }

    #[test]
    fn only_readable_files_are_uploaded_and_links_are_followed_once() {
        let dir = TempDir::sub("dnd-items");
        std::fs::write(dir.join("a.txt"), b"hello").unwrap();
        std::fs::create_dir(dir.join("folder")).unwrap();
        std::os::unix::fs::symlink(dir.join("a.txt"), dir.join("link.txt")).unwrap();
        std::os::unix::fs::symlink(dir.join("gone"), dir.join("broken")).unwrap();
        let item = upload_item(&dir.join("a.txt")).unwrap();
        assert_eq!((item.name.as_str(), item.size), ("a.txt", 5));
        let link = upload_item(&dir.join("link.txt")).unwrap();
        assert_eq!(link.name, "link.txt", "the name of what was dropped");
        assert_eq!(link.path, item.path, "the file it points to");
        assert_eq!(upload_item(&dir.join("folder")), Err(Refused::NotAFile));
        assert_eq!(upload_item(&dir.join("broken")), Err(Refused::Unreadable));
        assert_eq!(upload_item(&dir.join("missing")), Err(Refused::Unreadable));
        assert_eq!(
            upload_item(&dir.join("bad\nname")),
            Err(Refused::Unprintable)
        );
    }

    #[test]
    fn the_folder_knows_the_home_folder_and_refuses_control_characters() {
        assert_eq!(folder("~", "/home/admin"), Ok("/home/admin".to_owned()));
        assert_eq!(
            folder("~/up load", "/home/admin"),
            Ok("/home/admin/up load".to_owned())
        );
        assert_eq!(folder("/srv/www", "/home/admin"), Ok("/srv/www".to_owned()));
        assert_eq!(folder("logs", "/home/admin"), Ok("logs".to_owned()));
        assert!(folder("  ", "/home/admin").is_err());
        assert!(folder("/tmp/a\nb", "/home/admin").is_err());
        assert!(folder("/tmp/\u{202e}x", "/home/admin").is_err());
    }
}
