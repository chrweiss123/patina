// SPDX-License-Identifier: GPL-3.0-or-later
//! The files of an export: gathering the chosen areas on this device and writing the export file.
//!
//! The export file is the user's own file, in a folder of their choice: it is never written over
//! an existing file or through a link, it gets mode 600 (it holds host names and settings), and
//! the folder is neither created nor changed. Everything runs on a background thread.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use super::bundle::{self, Bundle, BundleError, Meta, PluginEntry};
use super::imported::{plugin_hash, Imported, PluginImport};
use super::merge::{self, Current, LocalPlugin, LocalTheme};
use super::{Area, Mode};
use crate::config::Settings;
use crate::hosts::lists::{self, HostsFile};
use crate::i18n::{fill, tr};
use crate::plugin::{archive, install};

/// Where the areas of this device are.
#[derive(Clone, Debug)]
pub struct Sources {
    /// The settings as the application uses them (snippets and layouts included).
    pub settings: Settings,
    /// `hosts.toml` (`None`: no host lists).
    pub hosts: Option<PathBuf>,
    /// The folder of the own color schemes (`None`: none).
    pub themes: Option<PathBuf>,
    /// Patina's data folder with the installed plugins (`None`: none).
    pub data: Option<PathBuf>,
}

/// An export, ready to be written.
#[derive(Clone, Debug)]
pub struct Collected {
    pub bundle: Bundle,
    /// What was left out (translated).
    pub notices: Vec<String>,
}

/// A path for a message: printable, not too long.
pub fn shown(path: &Path) -> String {
    crate::hosts::printable_max(&path.display().to_string(), 200)
}

/// Gathers the chosen areas. A host list file that cannot be read stops the export (no export
/// that silently lacks an area); color scheme files and plugins that cannot be used are left out
/// with a notice.
pub fn collect(
    areas: &BTreeSet<Area>,
    sources: &Sources,
    created: u64,
) -> Result<Collected, String> {
    let mut bundle = Bundle {
        meta: Meta {
            format: bundle::FORMAT,
            patina: env!("CARGO_PKG_VERSION").to_owned(),
            created,
            areas: areas.clone(),
        },
        texts: Default::default(),
        themes: Vec::new(),
        plugins: Vec::new(),
    };
    let mut notices = Vec::new();
    let settings = &sources.settings;
    for area in areas {
        match area {
            Area::Settings => {
                bundle
                    .texts
                    .insert(*area, crate::config::serialize_portable(settings));
            }
            Area::Snippets => {
                let (text, left_out) = crate::snippets::serialize_capped(&settings.snippets);
                bundle.texts.insert(*area, text);
                if left_out > 0 {
                    notices.push(fill(
                        tr("{count} snippets do not fit and are left out."),
                        &[("count", &left_out.to_string())],
                    ));
                }
            }
            Area::Layouts => {
                let (text, left_out) = crate::layouts::serialize_capped(&settings.layouts);
                bundle.texts.insert(*area, text);
                if left_out > 0 {
                    notices.push(fill(
                        tr("{count} layouts do not fit and are left out."),
                        &[("count", &left_out.to_string())],
                    ));
                }
            }
            Area::Hosts => {
                let file = match &sources.hosts {
                    Some(path) => lists::load_file(path)?,
                    None => HostsFile::default(),
                };
                bundle
                    .texts
                    .insert(*area, lists::serialize(&merge::exported_hosts(&file)));
            }
            Area::Themes => {
                if let Some(dir) = &sources.themes {
                    bundle.themes = themes(dir, &mut notices);
                }
            }
            Area::Plugins => {
                if let Some(dir) = &sources.data {
                    bundle.plugins = plugins(dir, &mut notices);
                }
            }
        }
    }
    Ok(Collected { bundle, notices })
}

/// The color scheme files of `dir` that Patina can use (regular files named `<stem>.toml` in any
/// case of the ending, not links), of the first `themefile::MAX_THEMES` by name, and how many of
/// those cannot be used.
pub fn theme_files(dir: &Path) -> (Vec<LocalTheme>, usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (Vec::new(), 0);
    };
    let mut files: Vec<(String, String, PathBuf, bool)> = Vec::new();
    for entry in entries.flatten().take(1000) {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(stem) = name
            .len()
            .checked_sub(".toml".len())
            .filter(|&at| at > 0 && name.is_char_boundary(at))
            .filter(|&at| name[at..].eq_ignore_ascii_case(".toml"))
            .map(|at| name[..at].to_owned())
        else {
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            continue;
        }
        files.push((name, stem, entry.path(), kind.is_file()));
    }
    files.sort();
    files.truncate(crate::themefile::MAX_THEMES);
    let mut themes = Vec::new();
    let mut unusable = 0;
    for (file, stem, path, regular) in files {
        let text = (regular && crate::themefile::stem_ok(&stem))
            .then(|| crate::config::read_bounded(&path, crate::themefile::MAX_FILE_BYTES))
            .and_then(|read| read.ok().flatten());
        match text.and_then(|text| {
            let name = crate::themefile::parse(&stem, &text).def?.name;
            Some((text, name))
        }) {
            Some((text, name)) => themes.push(LocalTheme {
                stem,
                file,
                text,
                name,
            }),
            None => unusable += 1,
        }
    }
    (themes, unusable)
}

/// The color scheme files to export: one per stem.
fn themes(dir: &Path, notices: &mut Vec<String>) -> Vec<(String, String)> {
    let (files, unusable) = theme_files(dir);
    let mut stems: BTreeSet<String> = BTreeSet::new();
    let mut themes = Vec::new();
    let mut twice = 0;
    for theme in files {
        if stems.insert(theme.stem.clone()) {
            themes.push((theme.stem, theme.text));
        } else {
            twice += 1;
        }
    }
    if unusable + twice > 0 {
        notices.push(fill(
            tr("{count} color scheme files cannot be used and are left out."),
            &[("count", &(unusable + twice).to_string())],
        ));
    }
    themes
}

/// The installed plugins, each as the plugin archive it was installed from, with its rights.
fn plugins(data: &Path, notices: &mut Vec<String>) -> Vec<PluginEntry> {
    let (installed, _) = install::list(data);
    let mut plugins = Vec::new();
    for plugin in installed {
        match repack(&plugin) {
            Ok(archive) => plugins.push(PluginEntry {
                name: plugin.name().to_owned(),
                archive,
                grants: Some(install::serialize_grants(&plugin.grants)),
            }),
            Err(error) => notices.push(fill(
                tr("The plugin {name} cannot be exported: {error}"),
                &[("name", plugin.name()), ("error", &error)],
            )),
        }
    }
    plugins
}

/// The plugin archive of an installed plugin: its files, packed again in the order of a plugin
/// file, and checked as an install would check it.
pub fn repack(plugin: &install::Installed) -> Result<Vec<u8>, String> {
    let mut files = vec![
        (archive::MANIFEST, archive::MAX_MANIFEST),
        (archive::WASM, archive::MAX_WASM),
    ];
    if plugin.signed() {
        files.extend([
            (archive::PUBLIC_KEY, archive::MAX_SMALL),
            (archive::MANIFEST_SIG, archive::MAX_SMALL),
            (archive::WASM_SIG, archive::MAX_SMALL),
        ]);
    }
    let mut members: Vec<(&str, Vec<u8>)> = Vec::new();
    for (name, max) in files {
        let bytes = crate::config::read_capped_to(&plugin.dir.join(name), max as u64)
            .map_err(|error| format!("{name}: {error}"))?;
        if bytes.len() > max {
            return Err(archive::ArchiveError::TooLarge.message());
        }
        members.push((name, bytes));
    }
    let list: Vec<(&str, &[u8])> = members
        .iter()
        .map(|(name, bytes)| (*name, bytes.as_slice()))
        .collect();
    let bytes =
        crate::ustar::write(&list).map_err(|_| archive::ArchiveError::BadHeader.message())?;
    archive::parse(&bytes).map_err(|error| error.message())?;
    Ok(bytes)
}

/// The export file as bytes, at most `max` of them.
pub fn encode(bundle: &Bundle, max: u64) -> Result<Vec<u8>, String> {
    let too_large = || {
        tr("The export would be larger than 64 MB; leave out the plugins and try again.").to_owned()
    };
    match bundle::write(bundle) {
        Ok(bytes) if bytes.len() as u64 <= max => Ok(bytes),
        Ok(_) | Err(BundleError::TooLarge) => Err(too_large()),
        Err(error) => Err(error.message()),
    }
}

/// The export file the user typed: `~/` is the home folder, other relative paths are refused
/// (the working folder of a terminal emulator means nothing to the user); `.patina-export` is
/// added when the name does not end in it.
pub fn export_path(typed: &str, home: Option<&Path>) -> Result<PathBuf, String> {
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
    let path = crate::profiles::expand_home(typed, home).ok_or_else(full)?;
    if path.extension().is_some_and(|ext| ext == bundle::EXTENSION) {
        return Ok(path);
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(bundle::EXTENSION);
    Ok(path.with_file_name(name))
}

/// Whether a dropped file is an export file (by its name).
pub fn is_export_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == bundle::EXTENSION)
}

/// The suggestion for the export file: `~/patina-export-<local date>.patina-export`.
pub fn suggested_path(now: u64) -> String {
    let local = (now as i64)
        .saturating_add(i64::from(crate::clock::local_offset(now)))
        .max(0) as u64;
    let (year, month, day, ..) = crate::clock::civil(local);
    format!(
        "~/patina-export-{year:04}-{month:02}-{day:02}.{}",
        bundle::EXTENSION
    )
}

/// Makes the names of the temporary files unique within the process.
static TEMP_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Writes the export file at `path` (absolute): never over an existing file or a link, mode
/// 600, the folder must exist and is not changed. Written to a temporary file in the same folder
/// first and linked into place, so `path` appears complete or not at all; where the file system
/// has no links (FAT on a USB stick) it is written in place, still never over another file.
pub fn write_export(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let file = shown(path);
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .ok_or_else(|| tr("Enter a full path (or one starting with ~/).").to_owned())?;
    // A link to a folder is the user's own choice.
    if !fs::metadata(folder).is_ok_and(|meta| meta.is_dir()) {
        return Err(fill(
            tr("The folder {folder} does not exist."),
            &[("folder", &shown(folder))],
        ));
    }
    let exists = || {
        fill(
            tr("{file} already exists; choose another name."),
            &[("file", &file)],
        )
    };
    let failed = |error: io::Error| {
        fill(
            tr("Could not write {file}: {error}"),
            &[("file", &file), ("error", &error.to_string())],
        )
    };
    match fs::symlink_metadata(path) {
        Ok(_) => return Err(exists()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(failed(error)),
    }
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let temp = folder.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    if write_new(&temp, bytes).is_ok() {
        let linked = fs::hard_link(&temp, path);
        let _ = fs::remove_file(&temp);
        match linked {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Err(exists()),
            // No links on this file system: written in place below.
            Err(_) => {}
        }
    }
    match write_new(path, bytes) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(exists()),
        Err(error) => Err(failed(error)),
    }
}

/// A new file with `bytes`: never an existing file or a link, mode 600, flushed to the disk.
/// Removed again when writing fails.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(crate::logging::no_follow())
        .open(path)?;
    let written = (|| {
        // Exactly 600 whatever the umask; a file system without modes (FAT) refuses, which is fine.
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}

/// Gathers the chosen areas and writes them to `path`; what was left out (translated).
pub fn export(
    areas: &BTreeSet<Area>,
    sources: &Sources,
    path: &Path,
    created: u64,
) -> Result<Vec<String>, String> {
    let collected = collect(areas, sources, created)?;
    let bytes = encode(&collected.bundle, bundle::MAX_EXPORT_BYTES)?;
    write_export(path, &bytes)?;
    Ok(collected.notices)
}

// ---------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------

/// The start of the names of the backups written before an import.
pub const BACKUP_PREFIX: &str = "before-import-";
/// Backups kept (the newest).
const KEEP_BACKUPS: usize = 5;

/// An export file read for the import, with the state of this device it is compared with.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub imported: Imported,
    pub current: Current,
    /// The file (shown).
    pub source: String,
    /// The file as it was opened (the source of its plugins in the install review).
    pub path: PathBuf,
}

/// What an import changed.
#[derive(Clone, Debug)]
pub struct Applied {
    /// The new settings (snippets and layouts included), for the application to take over.
    pub settings: Option<Settings>,
    /// The host lists and notes as written.
    pub hosts: Option<HostsFile>,
    /// Color scheme files were written or removed.
    pub themes: bool,
    /// Plugins for the install review.
    pub plugins: Vec<PluginImport>,
    /// The areas imported.
    pub areas: Vec<Area>,
    /// The backup of what the import changed.
    pub backup: PathBuf,
    /// What went wrong on the way, and what the saves said (translated).
    pub notices: Vec<String>,
}

/// The installed plugins as an import compares them.
fn installed_plugins(data: &Path) -> Vec<LocalPlugin> {
    install::list(data)
        .0
        .iter()
        .filter_map(|plugin| {
            let read = |name: &str, max: usize| {
                crate::config::read_capped_to(&plugin.dir.join(name), max as u64).ok()
            };
            let manifest =
                String::from_utf8(read(archive::MANIFEST, archive::MAX_MANIFEST)?).ok()?;
            let wasm = read(archive::WASM, archive::MAX_WASM)?;
            Some(LocalPlugin {
                name: plugin.name().to_owned(),
                version: plugin.manifest.version.clone(),
                hash: plugin_hash(&manifest, &wasm),
            })
        })
        .collect()
}

/// The state of this device an import is merged into. An area that cannot be changed here gets
/// a problem (translated): a host list file that cannot be read, no folder for the files.
pub fn current(sources: &Sources) -> (Current, BTreeMap<Area, String>) {
    let mut problems = BTreeMap::new();
    let hosts = match &sources.hosts {
        Some(path) => lists::load_file(path).unwrap_or_else(|error| {
            problems.insert(Area::Hosts, error);
            HostsFile::default()
        }),
        None => {
            problems.insert(
                Area::Hosts,
                tr("There is no file for host lists here.").to_owned(),
            );
            HostsFile::default()
        }
    };
    let themes = match &sources.themes {
        Some(dir) => theme_files(dir).0,
        None => {
            problems.insert(
                Area::Themes,
                tr("There is no folder for color schemes here.").to_owned(),
            );
            Vec::new()
        }
    };
    let plugins = match &sources.data {
        Some(data) => installed_plugins(data),
        None => {
            problems.insert(
                Area::Plugins,
                tr("Plugins cannot be installed: there is no home folder.").to_owned(),
            );
            Vec::new()
        }
    };
    let current = Current {
        settings: sources.settings.clone(),
        hosts,
        themes,
        plugins,
    };
    (current, problems)
}

/// Reads an export file for the import (a regular file of at most `MAX_EXPORT_BYTES`) and the
/// state of this device to compare it with.
pub fn load(path: &Path, sources: &Sources) -> Result<Loaded, String> {
    let bytes = crate::config::read_capped_to(path, bundle::MAX_EXPORT_BYTES).map_err(|error| {
        fill(
            tr("Could not read {file}: {error}"),
            &[("file", &shown(path)), ("error", &error.to_string())],
        )
    })?;
    if bytes.len() as u64 > bundle::MAX_EXPORT_BYTES {
        return Err(BundleError::TooLarge.message());
    }
    let bundle = bundle::read(&bytes).map_err(|error| error.message())?;
    let mut imported = Imported::from_bundle(bundle);
    let (current, problems) = current(sources);
    for (area, problem) in problems {
        if imported.meta.areas.contains(&area) {
            imported.problems.entry(area).or_insert(problem);
        }
    }
    Ok(Loaded {
        imported,
        current,
        source: shown(path),
        path: path.to_owned(),
    })
}

/// Writes a backup into `dir` (Patina's own folder: mode 700, the file 600) and keeps the newest
/// `KEEP_BACKUPS` of them.
pub fn write_backup(dir: &Path, bytes: &[u8], now: u64) -> io::Result<PathBuf> {
    let (year, month, day, hour, minute, second) = crate::clock::civil(now);
    let path = dir.join(format!(
        "{BACKUP_PREFIX}{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}.{}",
        bundle::EXTENSION
    ));
    crate::logging::write_state_file(&path, true, |file| file.write_all(bytes))?;
    let suffix = format!(".{}", bundle::EXTENSION);
    if let Ok(entries) = fs::read_dir(dir) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with(BACKUP_PREFIX) && name.ends_with(&suffix))
            .collect();
        names.sort();
        let extra = names.len().saturating_sub(KEEP_BACKUPS);
        for name in &names[..extra] {
            let _ = fs::remove_file(dir.join(name));
        }
    }
    Ok(path)
}

/// Imports the chosen areas: first a backup of what they change (into `backups`; without it
/// nothing is changed), then the merge against the state as it is now, then the color scheme
/// files and the host lists are written. The settings are returned for the application to take
/// over; the plugins go to the install review.
pub fn apply(
    imported: &Imported,
    choices: &BTreeMap<Area, Mode>,
    sources: &Sources,
    backups: Option<&Path>,
    now: u64,
) -> Result<Applied, String> {
    let stopped = |error: &str| {
        fill(
            tr("The import was stopped: the current state could not be backed up ({error}). Nothing was changed."),
            &[("error", error)],
        )
    };
    let usable =
        |area: &Area| imported.meta.areas.contains(area) && !imported.problems.contains_key(area);
    let choices: BTreeMap<Area, Mode> = choices
        .iter()
        .filter(|(area, _)| usable(area))
        .map(|(area, mode)| (*area, *mode))
        .collect();
    let saved: BTreeSet<Area> = choices
        .keys()
        .copied()
        .filter(|area| *area != Area::Plugins)
        .collect();
    let backups = backups.ok_or_else(|| stopped(tr("there is no folder for it")))?;
    let collected = collect(&saved, sources, now).map_err(|error| stopped(&error))?;
    let bytes =
        encode(&collected.bundle, bundle::MAX_EXPORT_BYTES).map_err(|error| stopped(&error))?;
    let backup = write_backup(backups, &bytes, now).map_err(|error| stopped(&error.to_string()))?;
    // The state as it is now: the files may have changed while the preview was shown.
    let (current, problems) = current(sources);
    let choices: BTreeMap<Area, Mode> = choices
        .into_iter()
        .filter(|(area, _)| !problems.contains_key(area))
        .collect();
    let merged = merge::merge(imported, &current, &choices);
    let mut notices = Vec::new();
    let mut themes = false;
    if let (Some(changes), Some(dir)) = (&merged.themes, &sources.themes) {
        for (stem, text) in &changes.write {
            let path = dir.join(format!("{stem}.toml"));
            match crate::config::write_atomic(&path, |file| file.write_all(text.as_bytes())) {
                Ok(()) => themes = true,
                Err(error) => notices.push(fill(
                    tr("Could not write {file}: {error}"),
                    &[("file", &shown(&path)), ("error", &error.to_string())],
                )),
            }
        }
        for file in &changes.remove {
            // A file of the folder as it was just read; a link is removed, never followed.
            let path = dir.join(file);
            match fs::remove_file(&path) {
                Ok(()) => themes = true,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => notices.push(fill(
                    tr("Could not remove {file}: {error}"),
                    &[("file", &shown(&path)), ("error", &error.to_string())],
                )),
            }
        }
    }
    let mut hosts = None;
    if let (Some(file), Some(path)) = (merged.hosts, &sources.hosts) {
        if lists::serialize(&file).len() as u64 > lists::MAX_FILE_BYTES {
            notices.push(fill(
                tr("{file} would be larger than allowed; it was not changed."),
                &[("file", &shown(path))],
            ));
        } else {
            match lists::save(path, &file) {
                Ok(saved) => {
                    notices.extend(saved);
                    hosts = Some(file);
                }
                Err(error) => notices.push(error),
            }
        }
    }
    Ok(Applied {
        settings: merged.settings,
        hosts,
        themes,
        plugins: merged.plugins,
        areas: choices.keys().copied().collect(),
        backup,
        notices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::lists::{HostList, HostNote};
    use crate::plugin::{fixtures, Right};
    use crate::test_dir::TempDir;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn sources() -> Sources {
        let mut settings = Settings::default();
        settings.appearance.font_size = 21.0;
        settings.snippets.list.push(crate::snippets::Snippet {
            name: "Disk".into(),
            text: "df -h".into(),
            ..crate::snippets::Snippet::default()
        });
        Sources {
            settings,
            hosts: None,
            themes: None,
            data: None,
        }
    }

    fn all() -> BTreeSet<Area> {
        Area::ALL.into_iter().collect()
    }

    #[test]
    fn typed_paths() {
        let home = Path::new("/home/me");
        assert_eq!(
            export_path("~/backup", Some(home)),
            Ok(PathBuf::from("/home/me/backup.patina-export"))
        );
        assert_eq!(
            export_path(" /tmp/x.patina-export ", Some(home)),
            Ok(PathBuf::from("/tmp/x.patina-export"))
        );
        assert_eq!(
            export_path("/tmp/x.tar", None),
            Ok(PathBuf::from("/tmp/x.tar.patina-export"))
        );
        for relative in ["backup", "./backup", "~/backup"] {
            assert!(export_path(relative, None).is_err(), "{relative}");
        }
        for folder in ["", "~", "~/", "/tmp/", "/tmp/..", "/"] {
            assert!(export_path(folder, Some(home)).is_err(), "{folder:?}");
        }
        let suggested = suggested_path(1_766_500_000);
        assert!(
            suggested.starts_with("~/patina-export-2025-12-2"),
            "{suggested}"
        );
        assert!(export_path(&suggested, Some(home)).is_ok());
    }

    #[test]
    fn the_file_is_private_and_never_replaces_anything() {
        let dir = TempDir::sub("exports");
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o755)).unwrap();
        let path = dir.0.join("a.patina-export");
        write_export(&path, b"one").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"one");
        assert_eq!(mode(&path), 0o600);
        // The folder is not changed, and no temporary file is left.
        assert_eq!(mode(&dir.0), 0o755);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        // An existing file is refused and stays as it is.
        let error = write_export(&path, b"two").unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), b"one");
        // So is a link, even one that points nowhere: nothing is written through it.
        let link = dir.0.join("link.patina-export");
        let target = dir.0.join("target");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(write_export(&link, b"three").is_err());
        assert!(!target.exists());
        // A folder that does not exist is not created.
        let missing = dir.0.join("missing").join("b.patina-export");
        let error = write_export(&missing, b"four").unwrap_err();
        assert!(error.contains("does not exist"), "{error}");
        assert!(!dir.0.join("missing").exists());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn device_only_lists_and_their_notes_are_left_out() {
        let dir = TempDir::new();
        let hosts = dir.0.join("hosts.toml");
        let file = HostsFile {
            lists: vec![
                HostList {
                    name: "web".into(),
                    user: None,
                    hosts: vec!["web1".into()],
                    device_only: false,
                },
                HostList {
                    name: "home".into(),
                    user: None,
                    hosts: vec!["nas".into()],
                    device_only: true,
                },
            ],
            notes: vec![
                HostNote {
                    host: "web1".into(),
                    text: "front".into(),
                },
                HostNote {
                    host: "nas".into(),
                    text: "my storage".into(),
                },
            ],
        };
        lists::save(&hosts, &file).unwrap();
        let mut sources = sources();
        sources.hosts = Some(hosts.clone());
        let collected = collect(&[Area::Hosts].into_iter().collect(), &sources, 1).unwrap();
        let text = &collected.bundle.texts[&Area::Hosts];
        assert!(!text.contains("home") && !text.contains("nas") && !text.contains("my storage"));
        let read = lists::parse_file(text).unwrap();
        assert_eq!(read.lists, file.lists[..1].to_vec());
        assert_eq!(read.notes, file.notes[..1].to_vec());
        // A host list file that cannot be read stops the export.
        fs::write(&hosts, "[[list]]\nname = \"open\n").unwrap();
        assert!(collect(&[Area::Hosts].into_iter().collect(), &sources, 1).is_err());
    }

    #[test]
    fn device_settings_are_not_exported() {
        let collected = collect(&all(), &sources(), 7).unwrap();
        let config = &collected.bundle.texts[&Area::Settings];
        assert!(
            !config
                .lines()
                .any(|line| line.trim_start().starts_with("font_size")),
            "{config}"
        );
        assert!(collected.bundle.texts[&Area::Snippets].contains("df -h"));
        assert_eq!(collected.bundle.meta.created, 7);
        assert_eq!(collected.bundle.meta.areas, all());
        assert!(collected.bundle.themes.is_empty() && collected.bundle.plugins.is_empty());
    }

    #[test]
    fn color_scheme_files_that_cannot_be_used_are_left_out() {
        let dir = TempDir::new();
        fs::write(dir.0.join("good.toml"), "name = \"Good\"\n").unwrap();
        fs::write(dir.0.join("other.TOML"), "name = \"Other\"\n").unwrap();
        fs::write(dir.0.join("broken.toml"), "no scheme\n").unwrap();
        fs::write(dir.0.join("notes.txt"), "name = \"Text\"\n").unwrap();
        std::os::unix::fs::symlink(dir.0.join("good.toml"), dir.0.join("link.toml")).unwrap();
        fs::create_dir(dir.0.join("folder.toml")).unwrap();
        let mut sources = sources();
        sources.themes = Some(dir.0.clone());
        let collected = collect(&[Area::Themes].into_iter().collect(), &sources, 1).unwrap();
        let stems: Vec<&str> = collected
            .bundle
            .themes
            .iter()
            .map(|(stem, _)| stem.as_str())
            .collect();
        assert_eq!(stems, ["good", "other"]);
        assert_eq!(collected.notices.len(), 1);
        assert!(
            collected.notices[0].contains('2'),
            "{:?}",
            collected.notices
        );
    }

    #[test]
    fn plugins_are_packed_again_as_installed() {
        let data = TempDir::missing("data");
        let bytes = fixtures::signed(&fixtures::signature_a());
        let review = install::inspect_bytes(&bytes, Path::new("/x.patina-plugin"), &data).unwrap();
        install::commit(&review, &[Right::Hosts].into_iter().collect(), &data, 100).unwrap();
        let mut sources = sources();
        sources.data = Some(data.0.clone());
        let collected = collect(&[Area::Plugins].into_iter().collect(), &sources, 1).unwrap();
        let plugin = &collected.bundle.plugins[0];
        assert_eq!(plugin.name, "demo");
        assert_eq!(
            archive::parse(&plugin.archive).unwrap(),
            archive::parse(&bytes).unwrap()
        );
        assert!(plugin.grants.as_deref().unwrap().contains("hosts"));
        // The whole export reads back, the plugin with the rights the other device granted.
        let encoded = encode(&collected.bundle, bundle::MAX_EXPORT_BYTES).unwrap();
        let imported = Imported::from_bundle(bundle::read(&encoded).unwrap());
        let plugins = imported.plugins.unwrap();
        assert!(plugins[0].signed);
        assert_eq!(
            plugins[0].granted,
            [Right::Hosts].into_iter().collect::<BTreeSet<_>>()
        );
    }

    #[test]
    fn a_too_large_export_is_refused() {
        let collected = collect(&all(), &sources(), 1).unwrap();
        let bytes = encode(&collected.bundle, bundle::MAX_EXPORT_BYTES).unwrap();
        let error = encode(&collected.bundle, bytes.len() as u64 - 1).unwrap_err();
        assert!(error.contains("64 MB"), "{error}");
    }

    #[test]
    fn an_export_reads_back() {
        let dir = TempDir::new();
        let path = dir.0.join("all.patina-export");
        let notices = export(&all(), &sources(), &path, 5).unwrap();
        assert!(notices.is_empty());
        let read = bundle::read(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(read.meta.areas, all());
        let imported = Imported::from_bundle(read);
        assert_eq!(imported.snippets.unwrap().list[0].name, "Disk");
        assert!(imported.problems.is_empty());
    }

    #[test]
    fn only_the_newest_backups_are_kept() {
        let dir = TempDir::new();
        let backups = dir.0.join("backups");
        let paths: Vec<PathBuf> = (0..7)
            .map(|n| write_backup(&backups, b"x", 1_766_500_000 + n).unwrap())
            .collect();
        assert!(paths[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(BACKUP_PREFIX));
        // Other files of the folder are not touched.
        fs::write(backups.join("notes.txt"), "mine").unwrap();
        let newest = write_backup(&backups, b"x", 1_766_500_100).unwrap();
        let names: Vec<String> = fs::read_dir(&backups)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), KEEP_BACKUPS + 1, "{names:?}");
        assert!(names.contains(&"notes.txt".to_owned()));
        assert!(!paths[2].exists() && paths[3].exists() && newest.exists());
        assert_eq!(mode(&newest), 0o600);
        assert_eq!(mode(&backups), 0o700);
    }
}
