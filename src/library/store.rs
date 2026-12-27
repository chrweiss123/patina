// SPDX-License-Identifier: GPL-3.0-or-later
//! Where Patina keeps its team libraries: `$XDG_DATA_HOME/patina/library/`, one folder per
//! library (all folders mode 700):
//!
//! ```text
//! library/<id>/library.json   what the user set up and what Patina last synced (mode 600)
//! library/<id>/repo.git/      the bare clone (see git.rs)
//! ```
//!
//! `library.json` holds the name, URL and branch, whether to fetch when Patina starts, the
//! commit of the last fetch or publish, and for each library item Patina holds: its path in
//! the repository, its name here and its canonical text at that commit (the base of the next
//! merge, see `merge.rs`). No password, no token: git asks the user's own helpers.
//!
//! Removing a library removes its folder; the items Patina took from it stay as the user's own.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::layout::{self, MAX_LIBRARIES, MAX_TOTAL_BYTES};
use super::merge::Tree;

/// The folder of all libraries in Patina's data folder.
pub const DIR: &str = "library";
/// The file of a library in its folder.
pub const FILE: &str = "library.json";
/// The clone in the folder of a library.
pub const REPO: &str = "repo.git";
/// The format version of `library.json`.
pub const VERSION: u32 = 1;
/// The largest `library.json` read: every base text of a full library, escaped, and room.
const MAX_FILE: u64 = (MAX_TOTAL_BYTES as u64) * 2 + (1 << 20);

/// An item Patina took from a library.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Synced {
    /// Its name here: a snippet's, host list's or rule's name, a runbook's file name, a plugin
    /// store key.
    pub local: String,
    /// Its canonical text at the last sync (`None`: added here, not yet published).
    pub base: Option<String>,
}

/// One library as `library.json` holds it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    pub version: u32,
    /// The folder name (not in the file: it is the folder).
    #[serde(skip)]
    pub id: String,
    pub name: String,
    pub url: String,
    pub branch: String,
    #[serde(default)]
    pub fetch_at_start: bool,
    /// The commit of the last fetch or publish (`None`: never synced, or an empty library).
    #[serde(default)]
    pub commit: Option<String>,
    /// Path in the repository → the item here.
    #[serde(default)]
    pub items: BTreeMap<String, Synced>,
}

impl Library {
    /// The bases of all items (the base tree of the merge).
    pub fn base(&self) -> Tree {
        self.items
            .iter()
            .filter_map(|(path, item)| Some((path.clone(), item.base.clone()?)))
            .collect()
    }

    /// The path of the item called `local` of `kind`, if Patina took it from this library.
    #[cfg(test)]
    pub fn path_of(&self, kind: layout::Kind, local: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|(path, item)| item.local == local && layout::kind_of(path) == Some(kind))
            .map(|(path, _)| path.as_str())
    }
}

/// The folder of all libraries (`None` in tests and without a data folder).
pub fn default_dir() -> Option<PathBuf> {
    crate::plugin::data_dir().map(|dir| dir.join(DIR))
}

/// The libraries in `dir`, sorted by name. Folders whose file cannot be read are skipped (and
/// counted): they are never removed.
pub fn load_all(dir: &Path) -> (Vec<Library>, usize) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return (Vec::new(), 0);
    };
    let mut libraries = Vec::new();
    let mut bad = 0;
    for entry in read.flatten().take(MAX_LIBRARIES * 4) {
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !id_ok(&id) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        match load(&dir.join(&id)) {
            Some(mut library) => {
                library.id = id;
                libraries.push(library);
            }
            None => bad += 1,
        }
    }
    libraries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    libraries.truncate(MAX_LIBRARIES);
    (libraries, bad)
}

fn load(folder: &Path) -> Option<Library> {
    let text = crate::config::read_bounded(&folder.join(FILE), MAX_FILE).ok()??;
    let library: Library = serde_json::from_str(&text).ok()?;
    let usable = library.version == VERSION
        && layout::check_url(&library.url).is_ok()
        && layout::check_branch(&library.branch).is_ok()
        && library
            .items
            .keys()
            .all(|path| layout::kind_of(path).is_some());
    usable.then_some(library)
}

/// Writes `library.json` of `library` (atomic, mode 600, folders 700).
pub fn save(dir: &Path, library: &Library) -> io::Result<()> {
    if !id_ok(&library.id) {
        return Err(io::Error::other("invalid library folder"));
    }
    let bytes = serde_json::to_vec(library).map_err(io::Error::other)?;
    crate::config::write_atomic(&dir.join(&library.id).join(FILE), |file| {
        io::Write::write_all(file, &bytes)
    })
}

/// Removes the folder of library `id` (its clone with it). A link is removed, not followed.
pub fn remove(dir: &Path, id: &str) -> io::Result<()> {
    if !id_ok(id) {
        return Err(io::Error::other("invalid library folder"));
    }
    let folder = dir.join(id);
    match std::fs::symlink_metadata(&folder) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&folder),
        Ok(_) => std::fs::remove_file(&folder),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// A free folder name for a library called `name`.
pub fn free_id(name: &str, taken: &[String]) -> String {
    let stem = layout::slug(name);
    (1..)
        .map(|n| match n {
            1 => stem.clone(),
            n => format!("{stem}-{n}"),
        })
        .find(|id| !taken.contains(id))
        .expect("a number is free")
}

/// Folder names Patina makes: what [`layout::slug`] gives, with an optional number.
fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 70
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn libraries_are_saved_privately_and_read_back() {
        let dir = crate::test_dir::TempDir::new();
        let root = dir.path().join(DIR);
        let mut library = Library {
            version: VERSION,
            id: free_id("Ops team", &[]),
            name: "Ops team".into(),
            url: "/srv/git/ops.git".into(),
            branch: "main".into(),
            ..Library::default()
        };
        library.items.insert(
            "snippets/disk.toml".into(),
            Synced {
                local: "Disk".into(),
                base: Some("text".into()),
            },
        );
        save(&root, &library).unwrap();
        let file = root.join("ops-team").join(FILE);
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let folder = std::fs::metadata(root.join("ops-team"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(folder & 0o777, 0o700);
        let (loaded, bad) = load_all(&root);
        assert_eq!((loaded, bad), (vec![library.clone()], 0));
        assert_eq!(
            library.path_of(layout::Kind::Snippet, "Disk"),
            Some("snippets/disk.toml")
        );
        assert_eq!(library.path_of(layout::Kind::Rule, "Disk"), None);
        // A file with a URL Patina would refuse is not used (and not removed).
        std::fs::write(
            &file,
            std::fs::read_to_string(&file)
                .unwrap()
                .replace("/srv/git/ops.git", "ext::sh"),
        )
        .unwrap();
        assert_eq!(load_all(&root), (Vec::new(), 1));
        assert!(file.exists());
        assert_eq!(free_id("Ops team", &["ops-team".into()]), "ops-team-2");
        remove(&root, "ops-team").unwrap();
        assert!(!root.join("ops-team").exists());
        assert!(remove(&root, "../x").is_err());
    }
}
