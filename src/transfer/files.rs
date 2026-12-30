// SPDX-License-Identifier: GPL-3.0-or-later
//! The files of an export: gathering the chosen areas on this device and writing the export file.
//!
//! The export file is the user's own file, in a folder of their choice: it is never written over
//! an existing file or through a link, it gets mode 600 (it holds host names and settings), and
//! the folder is neither created nor changed. Everything runs on a background thread.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use super::bundle::{self, Bundle, BundleError, Meta, PluginEntry};
use super::imported::{plugin_hash, Imported, PluginImport};
use super::merge::{self, Current, LocalPlugin, LocalTheme};
use super::{Area, Mode};
use crate::config::Settings;
use crate::hosts::lists::{self, HostsFile};
use crate::i18n::{fill, tr};
use crate::modules::broadcast::saved::{self as broadcast_saved, Selection};
use crate::plugin::{archive, install};

/// Where the areas of this device are.
#[derive(Clone, Debug)]
pub struct Sources {
    /// The settings as the application uses them (snippets and layouts included).
    pub settings: Settings,
    /// `hosts.toml` (`None`: no host lists).
    pub hosts: Option<PathBuf>,
    /// `broadcast-selections.json` (`None`: no saved broadcast selections).
    pub selections: Option<PathBuf>,
    /// The folder of the own color schemes (`None`: none).
    pub themes: Option<PathBuf>,
    /// Patina's data folder with the installed plugins (`None`: none).
    pub data: Option<PathBuf>,
    /// `vpn.toml` (`None`: no VPN profiles).
    pub vpn: Option<PathBuf>,
}

/// An export, ready to be written.
#[derive(Clone, Debug)]
pub struct Collected {
    pub bundle: Bundle,
    /// What was left out (translated).
    pub notices: Vec<String>,
    /// The color scheme files the bundle holds, by their names in the folder.
    pub held_themes: Vec<String>,
}

/// What the areas are gathered for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    /// An export, for another computer: nothing that belongs to this one.
    Export,
    /// The backup before an import, kept on this computer: what the import can change.
    Backup,
}

/// A path for a message: printable, not too long.
pub fn shown(path: &Path) -> String {
    crate::hosts::printable_max(&path.display().to_string(), 200)
}

/// Gathers the chosen areas for an export. A host list file that cannot be read stops the
/// export (no export that silently lacks an area, or lets a host of a list marked "Only on this
/// device" through a layout or a snippet); color scheme files and plugins that cannot be used
/// are left out with a notice.
pub fn collect(
    areas: &BTreeSet<Area>,
    sources: &Sources,
    created: u64,
) -> Result<Collected, String> {
    gather(areas, sources, created, Purpose::Export)
}

fn gather(
    areas: &BTreeSet<Area>,
    sources: &Sources,
    created: u64,
    purpose: Purpose,
) -> Result<Collected, String> {
    let settings = &sources.settings;
    let export = purpose == Purpose::Export;
    // An export without tunnels leaves their area out: it stays in the format older versions
    // read (see `bundle::format_for`).
    let mut areas = areas.clone();
    if export && settings.tunnels.list.is_empty() {
        areas.remove(&Area::Tunnels);
    }
    // The same for the workspaces (format 4).
    if export && settings.workspaces.list.is_empty() {
        areas.remove(&Area::Workspaces);
    }
    let vpn = match &sources.vpn {
        Some(path) if areas.contains(&Area::Vpn) => vpn_profiles(path)?,
        _ => Vec::new(),
    };
    // And for the VPN profiles (format 5).
    if export && vpn.is_empty() {
        areas.remove(&Area::Vpn);
    }
    let areas = &areas;
    let mut bundle = Bundle {
        meta: Meta {
            format: bundle::format_for(areas),
            patina: env!("CARGO_PKG_VERSION").to_owned(),
            created,
            areas: areas.clone(),
        },
        texts: Default::default(),
        themes: Vec::new(),
        plugins: Vec::new(),
    };
    let mut notices = Vec::new();
    let mut held_themes = Vec::new();
    let mut tunnels_empty = false;
    let mut workspaces_empty = false;
    // The host lists; for an export also what keeps the private hosts out of layouts,
    // snippets, rules, saved broadcast selections and tunnels.
    let wanted = areas.contains(&Area::Hosts)
        || (export
            && [
                Area::Layouts,
                Area::Snippets,
                Area::Rules,
                Area::Selections,
                Area::Tunnels,
                Area::Workspaces,
            ]
            .iter()
            .any(|area| areas.contains(area)));
    let hosts = match &sources.hosts {
        Some(path) if wanted => crate::inventory_lists::load_file(path)?,
        _ => HostsFile::default(),
    };
    // "{count} …" when something was left out.
    let counted =
        |one: &'static str, many: &'static str, count: usize, notices: &mut Vec<String>| {
            notices.extend(merge::count_notice(one, many, count));
        };
    for area in areas {
        match area {
            Area::Settings => {
                bundle
                    .texts
                    .insert(*area, crate::config::serialize_portable(settings));
            }
            Area::Snippets => {
                let mut snippets = settings.snippets.clone();
                if export {
                    let (list, changed, private) = merge::exported_snippets(&snippets.list, &hosts);
                    snippets.list = list;
                    counted(
                        "1 snippet is offered only for host lists marked “Only on this device” or their hosts and is left out.",
                        "{count} snippets are offered only for host lists marked “Only on this device” or their hosts and are left out.",
                        private,
                        &mut notices,
                    );
                    counted(
                        "1 snippet names host lists marked “Only on this device” or their hosts; the export leaves those names out.",
                        "{count} snippets name host lists marked “Only on this device” or their hosts; the export leaves those names out.",
                        changed,
                        &mut notices,
                    );
                }
                let (text, left_out) = crate::snippets::serialize_capped(&snippets);
                bundle.texts.insert(*area, text);
                counted(
                    "1 snippet does not fit and is left out.",
                    "{count} snippets do not fit and are left out.",
                    left_out,
                    &mut notices,
                );
            }
            Area::Rules => {
                let mut rules = settings.rules.clone();
                if export {
                    let (list, private) = merge::exported_rules(&rules.list, &hosts);
                    rules.list = list;
                    counted(
                        "1 rule names hosts or groups of lists marked “Only on this device” and is left out.",
                        "{count} rules name hosts or groups of lists marked “Only on this device” and are left out.",
                        private,
                        &mut notices,
                    );
                }
                let (text, left_out) = crate::rules::file::serialize_portable(&rules);
                bundle.texts.insert(*area, text);
                counted(
                    "1 rule does not fit and is left out.",
                    "{count} rules do not fit and are left out.",
                    left_out,
                    &mut notices,
                );
            }
            Area::Layouts => {
                let mut layouts = settings.layouts.clone();
                if export {
                    let (list, private) = merge::exported_layouts(&layouts.list, &hosts);
                    layouts.list = list;
                    counted(
                        "1 layout holds hosts of lists marked “Only on this device” and is left out.",
                        "{count} layouts hold hosts of lists marked “Only on this device” and are left out.",
                        private,
                        &mut notices,
                    );
                }
                let (text, left_out) = crate::layouts::serialize_capped(&layouts);
                bundle.texts.insert(*area, text);
                counted(
                    "1 layout does not fit and is left out.",
                    "{count} layouts do not fit and are left out.",
                    left_out,
                    &mut notices,
                );
            }
            Area::Hosts => {
                let file = match purpose {
                    Purpose::Export => merge::exported_hosts(&hosts),
                    Purpose::Backup => merge::backed_up_hosts(&hosts),
                };
                bundle.texts.insert(*area, lists::serialize(&file));
            }
            Area::Selections => {
                let mut list = match &sources.selections {
                    Some(path) => broadcast_saved::load_file(path)?,
                    None => Vec::new(),
                };
                if export {
                    let (shared, changed, private) = merge::exported_selections(&list, &hosts);
                    list = shared;
                    counted(
                        "1 saved broadcast selection holds only hosts of lists marked “Only on this device” and is left out.",
                        "{count} saved broadcast selections hold only hosts of lists marked “Only on this device” and are left out.",
                        private,
                        &mut notices,
                    );
                    counted(
                        "1 saved broadcast selection names hosts of lists marked “Only on this device”; the export leaves those hosts out.",
                        "{count} saved broadcast selections name hosts of lists marked “Only on this device”; the export leaves those hosts out.",
                        changed,
                        &mut notices,
                    );
                }
                bundle
                    .texts
                    .insert(*area, broadcast_saved::serialize(&list));
            }
            Area::Themes => {
                if let Some(dir) = &sources.themes {
                    for theme in themes(dir, &mut notices) {
                        held_themes.push(theme.file);
                        bundle.themes.push((theme.stem, theme.text));
                    }
                }
            }
            Area::Plugins => {
                if let Some(dir) = &sources.data {
                    bundle.plugins = plugins(dir, &mut notices);
                }
            }
            Area::Tunnels => {
                let mut tunnels = settings.tunnels.clone();
                if export {
                    let (list, private) = merge::exported_tunnels(&tunnels.list, &hosts);
                    tunnels.list = list;
                    counted(
                        "1 tunnel uses hosts of lists marked “Only on this device” and is left out.",
                        "{count} tunnels use hosts of lists marked “Only on this device” and are left out.",
                        private,
                        &mut notices,
                    );
                }
                // Every tunnel left out: the area goes as if there were none (see above).
                if export && tunnels.list.is_empty() {
                    tunnels_empty = true;
                    continue;
                }
                let (text, left_out) = crate::tunnels::file::serialize_capped(&tunnels);
                bundle.texts.insert(*area, text);
                counted(
                    "1 tunnel does not fit and is left out.",
                    "{count} tunnels do not fit and are left out.",
                    left_out,
                    &mut notices,
                );
            }
            Area::Workspaces => {
                let mut workspaces = settings.workspaces.clone();
                if export {
                    let (list, private) = merge::exported_workspaces(&workspaces.list, &hosts);
                    workspaces.list = list;
                    counted(
                        "1 workspace names host lists marked “Only on this device” or their hosts and is left out.",
                        "{count} workspaces name host lists marked “Only on this device” or their hosts and are left out.",
                        private,
                        &mut notices,
                    );
                }
                // Every workspace left out: the area goes as if there were none (see above).
                if export && workspaces.list.is_empty() {
                    workspaces_empty = true;
                    continue;
                }
                let (text, left_out) = crate::workspaces::serialize_capped(&workspaces);
                bundle.texts.insert(*area, text);
                counted(
                    "1 workspace does not fit and is left out.",
                    "{count} workspaces do not fit and are left out.",
                    left_out,
                    &mut notices,
                );
            }
            // Never the keys: they are in the keyring, not in the profiles.
            Area::Vpn => {
                bundle
                    .texts
                    .insert(*area, crate::vpn::file::serialize(&vpn));
            }
        }
    }
    for (empty, area) in [
        (tunnels_empty, Area::Tunnels),
        (workspaces_empty, Area::Workspaces),
    ] {
        if empty {
            bundle.texts.remove(&area);
            bundle.meta.areas.remove(&area);
        }
    }
    bundle.meta.format = bundle::format_for(&bundle.meta.areas);
    Ok(Collected {
        bundle,
        notices,
        held_themes,
    })
}

/// The VPN profiles of `path` (none without the file); a file that cannot be read is an error.
fn vpn_profiles(path: &Path) -> Result<Vec<crate::vpn::Profile>, String> {
    crate::vpn::file::load(path)
        .map(|parsed| parsed.map(|parsed| parsed.profiles).unwrap_or_default())
        .map_err(|error| {
            fill(
                tr("Could not read {file}: {error}"),
                &[("file", &shown(path)), ("error", &error.to_string())],
            )
        })
}

/// The color scheme files of `dir` that Patina can use (regular files named `<stem>.toml` in any
/// case of the ending, not links), of the first `themefile::MAX_THEMES` by name, and how many of
/// those cannot be used.
pub fn theme_files(dir: &Path) -> (Vec<LocalTheme>, usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (Vec::new(), 0);
    };
    // Names that are not UTF-8 are skipped (not counted).
    let mut files =
        crate::themefile::candidate_files(entries, |name| name.to_str().map(str::to_owned));
    files.truncate(crate::themefile::MAX_THEMES);
    let mut themes = Vec::new();
    let mut unusable = 0;
    for (file, path, regular) in files {
        let stem = file[..file.len() - ".toml".len()].to_owned();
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

/// The color scheme files an export (and the backup before an import) holds: one per stem
/// (the first by name). Also how many files are left out.
fn usable_themes(dir: &Path) -> (Vec<LocalTheme>, usize) {
    let (files, unusable) = theme_files(dir);
    let mut stems: BTreeSet<String> = BTreeSet::new();
    let mut themes = Vec::new();
    let mut twice = 0;
    for theme in files {
        if stems.insert(theme.stem.clone()) {
            themes.push(theme);
        } else {
            twice += 1;
        }
    }
    (themes, unusable + twice)
}

/// The color scheme files to export, with a notice when some are left out.
fn themes(dir: &Path, notices: &mut Vec<String>) -> Vec<LocalTheme> {
    let (themes, left_out) = usable_themes(dir);
    notices.extend(merge::count_notice(
        "1 color scheme file cannot be used and is left out.",
        "{count} color scheme files cannot be used and are left out.",
        left_out,
    ));
    themes
}

/// The stems whose `<stem>.toml` is in `dir` but is not one of `usable` (see
/// `Current::blocked_themes`).
fn blocked_themes(dir: &Path, usable: &[LocalTheme]) -> BTreeSet<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return BTreeSet::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !usable.iter().any(|theme| &theme.file == name))
        .filter_map(|name| {
            name.strip_suffix(".toml")
                .filter(|stem| !stem.is_empty())
                .map(str::to_owned)
        })
        .collect()
}

/// The installed plugins, each as the plugin archive it was installed from, with its rights.
fn plugins(data: &Path, notices: &mut Vec<String>) -> Vec<PluginEntry> {
    let (installed, problems) = install::list(data);
    // A plugin folder that cannot be read is not in the file: say so here, not on the other
    // device.
    notices.extend(problems.iter().map(|problem| {
        fill(
            tr("A plugin cannot be exported: {problem}"),
            &[("problem", problem)],
        )
    }));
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
    let (year, month, day, ..) = crate::clock::civil_at(now, crate::clock::local_offset(now));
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
    if crate::config::write_new(&temp, bytes).is_ok() {
        let linked = fs::hard_link(&temp, path);
        let _ = fs::remove_file(&temp);
        match linked {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Err(exists()),
            // No links on this file system: written in place below.
            Err(_) => {}
        }
    }
    match crate::config::write_new(path, bytes) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(exists()),
        Err(error) => Err(failed(error)),
    }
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
/// The ending of the full copy of `config.toml` next to a backup (`before-import-….config.toml`).
const CONFIG_COPY: &str = "config.toml";
/// Backups kept (the newest), and as many copies of `config.toml`.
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
    /// The saved broadcast selections as written.
    pub selections: Option<Vec<Selection>>,
    /// The VPN profiles as written.
    pub vpn: Option<Vec<crate::vpn::Profile>>,
    /// Color scheme files were written or removed.
    pub themes: bool,
    /// Plugins for the install review.
    pub plugins: Vec<PluginImport>,
    /// The areas imported.
    pub areas: Vec<Area>,
    /// The backup of what the import changed; `None` when it changed nothing a backup holds
    /// (only plugins, which go to the install review).
    pub backup: Option<PathBuf>,
    /// The full copy of `config.toml` next to it (with the settings of this device and the
    /// environment variables of the profiles), when the settings were imported.
    pub config_copy: Option<PathBuf>,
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
        Some(path) => crate::inventory_lists::load_file(path).unwrap_or_else(|error| {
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
    let selections = match &sources.selections {
        Some(path) => broadcast_saved::load_file(path).unwrap_or_else(|error| {
            problems.insert(Area::Selections, error);
            Vec::new()
        }),
        None => {
            problems.insert(
                Area::Selections,
                tr("There is no file for saved broadcast selections here.").to_owned(),
            );
            Vec::new()
        }
    };
    let (themes, blocked_themes) = match &sources.themes {
        Some(dir) => {
            let themes = usable_themes(dir).0;
            let blocked = blocked_themes(dir, &themes);
            (themes, blocked)
        }
        None => {
            problems.insert(
                Area::Themes,
                tr("There is no folder for color schemes here.").to_owned(),
            );
            (Vec::new(), BTreeSet::new())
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
    let vpn = match &sources.vpn {
        Some(path) => vpn_profiles(path).unwrap_or_else(|error| {
            problems.insert(Area::Vpn, error);
            Vec::new()
        }),
        None => {
            problems.insert(
                Area::Vpn,
                tr("There is no file for VPN profiles here.").to_owned(),
            );
            Vec::new()
        }
    };
    let current = Current {
        vpn,
        settings: sources.settings.clone(),
        hosts,
        selections,
        themes,
        blocked_themes,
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

/// Most backups named for one second (`before-import-<time>-2` … `-<this>`).
const MAX_SAME_SECOND: u32 = 100;

/// Writes a backup into `dir` (Patina's own folder: mode 700, the file 600) and keeps the newest
/// `KEEP_BACKUPS` of them, never the one just written. A backup never replaces another one: a
/// second one in the same second gets `-2` (and so on) after the time.
pub fn write_backup(dir: &Path, bytes: &[u8], now: u64) -> io::Result<PathBuf> {
    let time = crate::logging::file_stamp(now);
    let taken = |path: &Path| fs::symlink_metadata(path).is_ok();
    let path = (1..=MAX_SAME_SECOND)
        .map(|n| match n {
            1 => dir.join(format!("{BACKUP_PREFIX}{time}.{}", bundle::EXTENSION)),
            n => dir.join(format!("{BACKUP_PREFIX}{time}-{n}.{}", bundle::EXTENSION)),
        })
        // Its copy of `config.toml` must not replace an older one either.
        .find(|path| !taken(path) && !taken(&path.with_extension(CONFIG_COPY)))
        .ok_or_else(|| io::Error::other("too many backups in one second"))?;
    crate::logging::write_state_file(&path, true, |file| file.write_all(bytes))?;
    prune(dir, bundle::EXTENSION, &path);
    Ok(path)
}

/// Writes the full `config.toml` (`text`: with the settings of this device and the profiles'
/// environment variables, which an export file never holds) next to `backup`, as
/// `before-import-….config.toml`, and keeps the newest `KEEP_BACKUPS` of these copies.
pub fn write_config_copy(backup: &Path, text: &str) -> io::Result<PathBuf> {
    let path = backup.with_extension(CONFIG_COPY);
    crate::logging::write_state_file(&path, true, |file| file.write_all(text.as_bytes()))?;
    if let Some(dir) = path.parent() {
        prune(dir, CONFIG_COPY, &path);
    }
    Ok(path)
}

/// The order of backup names: by their time, then by the number a later backup of the same
/// second gets (`…-120000` before `…-120000-2` before `…-120000-10`).
fn backup_order(name: &str) -> (String, u32) {
    let stem = name.strip_prefix(BACKUP_PREFIX).unwrap_or(name);
    let stem = stem.split('.').next().unwrap_or(stem);
    let time = "YYYYMMDD-HHMMSS".len();
    match stem
        .get(time..)
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|number| number.parse().ok())
    {
        Some(number) => (stem[..time].to_owned(), number),
        None => (stem.to_owned(), 1),
    }
}

/// Removes all but the newest `KEEP_BACKUPS` regular files named `before-import-….<ending>`
/// in `dir`, never `written` (the file just written: the clock may have been ahead when the
/// others were named). Removing never follows a link; other files stay.
fn prune(dir: &Path, ending: &str, written: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let suffix = format!(".{ending}");
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(BACKUP_PREFIX) && name.ends_with(&suffix))
        .collect();
    names.sort_by_key(|name| backup_order(name));
    let extra = names.len().saturating_sub(KEEP_BACKUPS);
    let written = written.file_name().and_then(|name| name.to_str());
    for name in names
        .iter()
        .filter(|name| Some(name.as_str()) != written)
        .take(extra)
    {
        let _ = fs::remove_file(dir.join(name));
    }
}

/// Imports the chosen areas: first a backup of what they change (into `backups`; without it
/// nothing is changed; none when only plugins are chosen), with a full copy of `config.toml` when the settings are imported (the
/// backup, an export file, never holds the settings of this device and the profiles'
/// environment variables). Then the merge against the state as it is now, then the color
/// scheme files and the host lists are written: only over files the backup holds. The settings
/// are returned for the application to take over; the plugins go to the install review.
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
    // Plugins only go to the install review: an import of nothing else changes nothing a backup
    // could bring back, so it writes none (an empty one would also push a real one out).
    let (backup, held_themes) = if saved.is_empty() {
        (None, Vec::new())
    } else {
        let backups = backups.ok_or_else(|| stopped(tr("there is no folder for it")))?;
        let collected =
            gather(&saved, sources, now, Purpose::Backup).map_err(|error| stopped(&error))?;
        let bytes =
            encode(&collected.bundle, bundle::MAX_EXPORT_BYTES).map_err(|error| stopped(&error))?;
        let backup =
            write_backup(backups, &bytes, now).map_err(|error| stopped(&error.to_string()))?;
        (Some(backup), collected.held_themes)
    };
    let config_copy = match &backup {
        Some(backup) if saved.contains(&Area::Settings) => {
            let text = crate::config::serialize(&sources.settings);
            let copy =
                write_config_copy(backup, &text).map_err(|error| stopped(&error.to_string()))?;
            Some(copy)
        }
        _ => None,
    };
    // The state as it is now: the files may have changed while the preview was shown.
    let (current, problems) = current(sources);
    let choices: BTreeMap<Area, Mode> = choices
        .into_iter()
        .filter(|(area, _)| !problems.contains_key(area))
        .collect();
    let merged = merge::merge(imported, &current, &choices);
    // The files of the import that are not written, as the preview named them.
    let mut notices = merged
        .notices
        .get(&Area::Themes)
        .cloned()
        .unwrap_or_default();
    let themes = match (&merged.themes, &sources.themes) {
        (Some(changes), Some(dir)) => write_themes(changes, dir, &held_themes, &mut notices),
        _ => false,
    };
    let mut hosts = None;
    if let (Some(file), Some(path)) = (merged.hosts, &sources.hosts) {
        if lists::serialize(&file).len() as u64 > lists::MAX_FILE_BYTES {
            notices.push(fill(
                tr("{file} would be larger than allowed; it was not changed."),
                &[("file", &shown(path))],
            ));
        } else {
            match crate::inventory_lists::save(path, &file) {
                Ok(saved) => {
                    notices.extend(saved);
                    hosts = Some(file);
                }
                Err(error) => notices.push(error),
            }
        }
    }
    let mut selections = None;
    if let (Some(list), Some(path)) = (merged.selections, &sources.selections) {
        match broadcast_saved::write_file(path, &list) {
            Ok(()) => selections = Some(list),
            Err(error) => notices.push(error),
        }
    }
    let mut vpn = None;
    if let (Some(list), Some(path)) = (merged.vpn, &sources.vpn) {
        match crate::vpn::file::save(path, &list) {
            Ok(_) => vpn = Some(list),
            Err(error) => notices.push(fill(
                tr("The VPN profiles could not be saved: {error}"),
                &[("error", &error.log_reason())],
            )),
        }
    }
    Ok(Applied {
        vpn,
        settings: merged.settings,
        hosts,
        selections,
        themes,
        plugins: merged.plugins,
        areas: choices.keys().copied().collect(),
        backup,
        config_copy,
        notices,
    })
}

/// What an import of a loaded file did.
#[derive(Clone, Debug)]
pub enum Outcome {
    /// The file was imported.
    Applied(Box<Applied>),
    /// The state of this device changed since the file was loaded: "Import" would do something
    /// the preview did not show, so nothing was changed. The state as it is now, for a new
    /// preview.
    Changed(Box<Current>),
}

/// Imports the chosen areas of `loaded` as `apply` does, but only when that does exactly what
/// the preview showed: merged with the state as it is now, the result must be the one merged
/// with `loaded.current` (the state the preview was made from), and so must the preview of
/// each chosen area ("Replace" gives the file's list whatever this device holds, so only the
/// preview sees an entry added or removed here since).
pub fn apply_loaded(
    loaded: &Loaded,
    choices: &BTreeMap<Area, Mode>,
    sources: &Sources,
    backups: Option<&Path>,
    now: u64,
) -> Result<Outcome, String> {
    let (state, _) = current(sources);
    let shown = merge::merge(&loaded.imported, &loaded.current, choices);
    let same_preview = choices.iter().all(|(&area, &mode)| {
        super::preview::area_preview(&loaded.imported, &state, area, mode)
            == super::preview::area_preview(&loaded.imported, &loaded.current, area, mode)
    });
    if !same_preview || merge::merge(&loaded.imported, &state, choices) != shown {
        return Ok(Outcome::Changed(Box::new(state)));
    }
    apply(&loaded.imported, choices, sources, backups, now)
        .map(|applied| Outcome::Applied(Box::new(applied)))
}

/// Writes and removes the color scheme files of an import in `dir`; `true` if a file changed.
/// Problems go to `notices`.
fn write_themes(
    changes: &merge::ThemeChanges,
    dir: &Path,
    held: &[String],
    notices: &mut Vec<String>,
) -> bool {
    let mut changed = false;
    // Only files the backup holds are written over or removed. A file of the folder that
    // Patina cannot use as a color scheme (a typo in a hand edit, a link, past the first
    // 32, a second file of a stem) stays as it is: the merge leaves those out already;
    // this is the last guard (the folder may have changed since).
    let held: HashSet<&str> = held.iter().map(String::as_str).collect();
    let not_held = |file: &str| {
        fill(
            tr("{file} was not changed: the backup before the import does not hold it."),
            &[("file", &shown(&dir.join(file)))],
        )
    };
    let mut kept_stems: HashSet<&str> = HashSet::new();
    for (stem, text) in &changes.write {
        let file = format!("{stem}.toml");
        let path = dir.join(&file);
        if fs::symlink_metadata(&path).is_ok() && !held.contains(file.as_str()) {
            notices.push(not_held(file.as_str()));
            kept_stems.insert(stem.as_str());
            continue;
        }
        match crate::config::write_atomic(&path, |out| out.write_all(text.as_bytes())) {
            Ok(()) => changed = true,
            Err(error) => notices.push(fill(
                tr("Could not write {file}: {error}"),
                &[("file", &shown(&path)), ("error", &error.to_string())],
            )),
        }
    }
    for file in &changes.remove {
        if !held.contains(file.as_str()) {
            notices.push(not_held(file.as_str()));
            continue;
        }
        // The other ending of a stem whose file was not written stays too.
        let stem = file.get(..file.len().saturating_sub(".toml".len()));
        if stem.is_some_and(|stem| kept_stems.contains(stem)) {
            continue;
        }
        // A file of the folder as it was just read; a link is removed, never followed.
        let path = dir.join(file);
        match fs::remove_file(&path) {
            Ok(()) => changed = true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => notices.push(fill(
                tr("Could not remove {file}: {error}"),
                &[("file", &shown(&path)), ("error", &error.to_string())],
            )),
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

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
        settings
            .tunnels
            .list
            .push(crate::tunnels::tests::local("Postgres"));
        settings.workspaces.list.push(crate::workspaces::Workspace {
            name: "Lab".into(),
            hosts: vec!["web1".into()],
            ..crate::workspaces::Workspace::default()
        });
        Sources {
            settings,
            hosts: None,
            selections: None,
            themes: None,
            data: None,
            vpn: None,
        }
    }

    fn all() -> BTreeSet<Area> {
        Area::ALL.into_iter().collect()
    }

    fn without_vpn() -> BTreeSet<Area> {
        all()
            .into_iter()
            .filter(|area| *area != Area::Vpn)
            .collect()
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
            connections: Vec::new(),
            lists: vec![
                // The user mode and hosts with their own user travel with the list.
                HostList {
                    name: "web".into(),
                    user: crate::hosts::lists::ListUser::Own,
                    hosts: vec!["web1".into(), "admin@web2".into()],
                    device_only: false,
                },
                HostList {
                    name: "home".into(),
                    user: Default::default(),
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
        crate::inventory_lists::save(&hosts, &file).unwrap();
        let mut sources = sources();
        sources.hosts = Some(hosts.clone());
        let collected = collect(&[Area::Hosts].into_iter().collect(), &sources, 1).unwrap();
        let text = &collected.bundle.texts[&Area::Hosts];
        assert!(!text.contains("home") && !text.contains("nas") && !text.contains("my storage"));
        let read = lists::parse_file(text).unwrap();
        assert_eq!(read.lists, file.lists[..1].to_vec());
        assert_eq!(read.notes, file.notes[..1].to_vec());
        // A host list file that cannot be read stops the export.
        crate::inventory_lists::write_text(&hosts, "[[list]]\nname = \"open\n").unwrap();
        assert!(collect(&[Area::Hosts].into_iter().collect(), &sources, 1).is_err());
    }

    #[test]
    fn rules_travel_with_automatic_off_and_without_private_hosts() {
        let dir = TempDir::new();
        let hosts = dir.0.join("hosts.toml");
        crate::inventory_lists::write_text(
            &hosts,
            "[[list]]\nname = \"home\"\ndevice_only = true\nhosts = [\"nas\"]\n",
        )
        .unwrap();
        let mut sources = sources();
        sources.hosts = Some(hosts);
        let rule = |name: &str, hosts: &[&str], groups: &[&str]| crate::rules::Spec {
            name: name.into(),
            pattern: "full".into(),
            message: "Disk full".into(),
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            groups: groups.iter().map(|group| (*group).to_owned()).collect(),
            ..crate::rules::Spec::default()
        };
        let rules = &mut sources.settings.rules;
        rules.automatic.enabled = true;
        rules.automatic.allow = vec!["uptime".into()];
        rules.list = vec![
            rule("Disk", &["web-*"], &[]),
            rule("Nas", &["NAS."], &[]),
            rule("Home", &[], &["Home"]),
        ];
        let areas: BTreeSet<Area> = [Area::Rules].into_iter().collect();
        let collected = collect(&areas, &sources, 1).unwrap();
        assert_eq!(collected.bundle.meta.format, 2);
        let with_tunnels: BTreeSet<Area> = [Area::Rules, Area::Tunnels].into_iter().collect();
        let collected_both = collect(&with_tunnels, &sources, 1).unwrap();
        assert_eq!(collected_both.bundle.meta.format, 3);
        let read = crate::rules::file::parse(&collected.bundle.texts[&Area::Rules]).rules;
        assert!(!read.automatic.enabled);
        assert_eq!(read.automatic.allow, ["uptime"]);
        let names: Vec<&str> = read.list.iter().map(|spec| spec.name.as_str()).collect();
        assert_eq!(names, ["Disk"]);
        assert_eq!(collected.notices.len(), 1, "{:?}", collected.notices);
        // Without the rules an export stays readable by 0.10.
        let plain = collect(&[Area::Snippets].into_iter().collect(), &sources, 1).unwrap();
        assert_eq!(plain.bundle.meta.format, 1);
    }

    #[test]
    fn tunnels_travel_without_private_hosts_in_format_3() {
        use crate::tunnels::tests::local;
        let dir = TempDir::new();
        let hosts = dir.0.join("hosts.toml");
        crate::inventory_lists::write_text(
            &hosts,
            "[[list]]\nname = \"home\"\ndevice_only = true\nhosts = [\"nas\"]\n",
        )
        .unwrap();
        let mut sources = sources();
        sources.hosts = Some(hosts);
        let mut private = local("Nas");
        private.host = "nas".into();
        sources.settings.tunnels.list = vec![local("Postgres"), private];
        let areas: BTreeSet<Area> = [Area::Tunnels].into_iter().collect();
        let collected = collect(&areas, &sources, 1).unwrap();
        assert_eq!(collected.bundle.meta.format, 3);
        let read = crate::tunnels::file::parse(&collected.bundle.texts[&Area::Tunnels]).set;
        let names: Vec<&str> = read.list.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Postgres"]);
        assert_eq!(read.list[0], sources.settings.tunnels.list[0]);
        assert_eq!(
            collected.notices,
            ["1 tunnel uses hosts of lists marked “Only on this device” and is left out."]
        );
        // An import with "Replace" hands the file's tunnels to the application; the backup
        // before it keeps both of this device's tunnels.
        let imported = Imported::from_bundle(collected.bundle);
        let choices = [(Area::Tunnels, Mode::Replace)].into_iter().collect();
        let backups = dir.0.join("backups");
        let applied = apply(&imported, &choices, &sources, Some(&backups), 1_766_500_000);
        let applied = applied.unwrap();
        let settings = applied.settings.clone().expect("the tunnels");
        assert_eq!(settings.tunnels.list.len(), 1);
        assert_eq!(applied.areas, [Area::Tunnels]);
        assert!(applied.config_copy.is_none());
        let backup = bundle::read(&fs::read(applied.backup.as_ref().unwrap()).unwrap()).unwrap();
        assert_eq!(backup.meta.format, 3);
        let held = Imported::from_bundle(backup).tunnels.expect("the tunnels");
        assert_eq!(held.list.len(), 2);
        // Every tunnel left out: no tunnels area, the format older versions read, the notice.
        let mut nas = local("Nas");
        nas.host = "admin@nas".into();
        sources.settings.tunnels.list = vec![nas];
        let areas: BTreeSet<Area> = [Area::Tunnels, Area::Snippets].into_iter().collect();
        let collected = collect(&areas, &sources, 1).unwrap();
        assert!(!collected.bundle.meta.areas.contains(&Area::Tunnels));
        assert!(!collected.bundle.texts.contains_key(&Area::Tunnels));
        assert_eq!(collected.bundle.meta.format, 1);
        assert_eq!(collected.notices.len(), 1, "{:?}", collected.notices);
    }

    #[test]
    fn workspaces_travel_without_environment_and_private_hosts_in_format_4() {
        use crate::workspaces::Workspace;
        let dir = TempDir::new();
        let hosts = dir.0.join("hosts.toml");
        crate::inventory_lists::write_text(
            &hosts,
            "[[list]]\nname = \"home\"\ndevice_only = true\nhosts = [\"nas\"]\n",
        )
        .unwrap();
        let mut sources = sources();
        sources.hosts = Some(hosts);
        let lab = Workspace {
            name: "Lab".into(),
            layout: "Ops".into(),
            hosts: vec!["root@web1".into()],
            snippets: vec!["Disk usage".into()],
            env: vec![("KUBECONFIG".into(), "/home/me/.kube/lab".into())],
            ..Workspace::default()
        };
        let by_host = Workspace {
            name: "Nas".into(),
            hosts: vec!["admin@nas".into()],
            ..Workspace::default()
        };
        let by_list = Workspace {
            name: "Home".into(),
            host_lists: vec!["HOME".into()],
            ..Workspace::default()
        };
        sources.settings.workspaces.list = vec![lab.clone(), by_host, by_list];
        let areas: BTreeSet<Area> = [Area::Workspaces].into_iter().collect();
        let collected = collect(&areas, &sources, 1).unwrap();
        assert_eq!(collected.bundle.meta.format, 4);
        let read = crate::workspaces::parse(&collected.bundle.texts[&Area::Workspaces]);
        // The environment stays on this computer, like that of profiles.
        assert_eq!(
            read.workspaces.list,
            [Workspace {
                env: Vec::new(),
                ..lab.clone()
            }]
        );
        assert_eq!(
            collected.notices,
            ["2 workspaces name host lists marked “Only on this device” or their hosts and are left out."]
        );
        // Imported with "Replace", the local workspace of the same name keeps its variables; the
        // backup before it keeps all three with theirs.
        let imported = Imported::from_bundle(collected.bundle);
        let choices = [(Area::Workspaces, Mode::Replace)].into_iter().collect();
        let backups = dir.0.join("backups");
        let applied = apply(&imported, &choices, &sources, Some(&backups), 1_766_500_000);
        let applied = applied.unwrap();
        let settings = applied.settings.clone().expect("the workspaces");
        assert_eq!(settings.workspaces.list, std::slice::from_ref(&lab));
        assert_eq!(applied.areas, [Area::Workspaces]);
        let backup = bundle::read(&fs::read(applied.backup.as_ref().unwrap()).unwrap()).unwrap();
        assert_eq!(backup.meta.format, 4);
        let held = Imported::from_bundle(backup)
            .workspaces
            .expect("the workspaces");
        assert_eq!(held, sources.settings.workspaces);
        // Without workspaces the area is left out: the format older versions read.
        sources.settings.workspaces.list.clear();
        let collected = collect(&all(), &sources, 1).unwrap();
        assert!(!collected.bundle.meta.areas.contains(&Area::Workspaces));
        assert!(!collected.bundle.texts.contains_key(&Area::Workspaces));
        assert_eq!(collected.bundle.meta.format, 3);
    }

    #[test]
    fn an_export_without_tunnels_leaves_their_area_out() {
        let mut sources = sources();
        sources.settings.tunnels.list.clear();
        sources.settings.workspaces.list.clear();
        let collected = collect(&all(), &sources, 1).unwrap();
        assert!(!collected.bundle.meta.areas.contains(&Area::Tunnels));
        assert!(!collected.bundle.texts.contains_key(&Area::Tunnels));
        assert_eq!(collected.bundle.meta.format, 2, "readable by 0.11");
        assert!(collected.notices.is_empty(), "{:?}", collected.notices);
        // The backup before an import holds the (empty) tunnels it may change.
        let areas: BTreeSet<Area> = [Area::Tunnels].into_iter().collect();
        let backup = gather(&areas, &sources, 1, Purpose::Backup).unwrap();
        assert_eq!(backup.bundle.meta.areas, areas);
        assert_eq!(backup.bundle.meta.format, 3);
    }

    #[test]
    fn layouts_and_snippets_do_not_carry_private_hosts() {
        use crate::layouts::{SavedLayout, SavedTab};
        use crate::session_state::testing::Layout;
        use crate::session_state::{LaunchSnap, TabOptions};
        use crate::snippet_scope::Scope;
        let dir = TempDir::new();
        let hosts = dir.0.join("hosts.toml");
        crate::inventory_lists::write_text(
            &hosts,
            "[[list]]\nname = \"home\"\ndevice_only = true\nhosts = [\"nas\"]\n",
        )
        .unwrap();
        let mut sources = sources();
        sources.hosts = Some(hosts.clone());
        let pane = Layout::Pane {
            cwd: None,
            name: None,
            launch: LaunchSnap::new("nas", Some("root"), crate::hosts::Connect::Ssh),
            excluded: false,
            profile: None,
            agent: None,
            plugin_view: None,
        };
        sources.settings.layouts.list.push(SavedLayout::new(
            "Morning".into(),
            0,
            vec![SavedTab {
                options: TabOptions::default(),
                page: crate::session_state::testing::page(pane, 0),
            }],
        ));
        sources
            .settings
            .snippets
            .list
            .push(crate::snippets::Snippet {
                name: "Backup".into(),
                text: "rsync -a /srv /backup".into(),
                scope: Scope {
                    host_lists: vec!["home".into()],
                    ..Scope::default()
                },
                ..crate::snippets::Snippet::default()
            });
        // The host lists are not exported, and still keep their hosts out of the other areas.
        let areas: BTreeSet<Area> = [Area::Snippets, Area::Layouts].into_iter().collect();
        let collected = collect(&areas, &sources, 1).unwrap();
        let layouts = crate::layouts::parse(&collected.bundle.texts[&Area::Layouts]);
        assert!(layouts.layouts.list.is_empty());
        let snippets = crate::snippets::parse(&collected.bundle.texts[&Area::Snippets]);
        let names: Vec<&str> = snippets
            .snippets
            .list
            .iter()
            .map(|snippet| snippet.name.as_str())
            .collect();
        assert_eq!(names, ["Disk"]);
        assert_eq!(collected.notices.len(), 2, "{:?}", collected.notices);
        // The backup before an import stays on this device: it keeps them.
        let backup = gather(&areas, &sources, 1, Purpose::Backup).unwrap();
        let layouts = crate::layouts::parse(&backup.bundle.texts[&Area::Layouts]);
        assert_eq!(layouts.layouts.list.len(), 1);
        assert!(backup.bundle.texts[&Area::Snippets].contains("Backup"));
        // A host list file that cannot be read stops such an export, not one without them.
        crate::inventory_lists::write_text(&hosts, "[[list]]\nname = \"open\n").unwrap();
        assert!(collect(&areas, &sources, 1).is_err());
        assert!(collect(&[Area::Settings].into_iter().collect(), &sources, 1).is_ok());
    }

    /// An import of these color schemes (stem, scheme name).
    fn theme_import(themes: &[(&str, &str)]) -> Imported {
        Imported::from_bundle(Bundle {
            meta: Meta {
                format: bundle::FORMAT,
                patina: "0.9.0".into(),
                created: 1,
                areas: [Area::Themes].into_iter().collect(),
            },
            texts: Default::default(),
            themes: themes
                .iter()
                .map(|(stem, name)| ((*stem).to_owned(), format!("name = \"{name}\"\n")))
                .collect(),
            plugins: Vec::new(),
        })
    }

    #[test]
    fn color_schemes_are_written_only_over_files_the_backup_holds() {
        for how in [Mode::Merge, Mode::Replace] {
            let dir = TempDir::new();
            let themes = dir.0.join("themes");
            fs::create_dir(&themes).unwrap();
            fs::write(themes.join("good.toml"), "name = \"Good\"\n").unwrap();
            fs::write(themes.join("other.TOML"), "name = \"Other\"\n").unwrap();
            fs::write(themes.join("broken.toml"), "no scheme\n").unwrap();
            fs::write(themes.join("notes.txt"), "name = \"Text\"\n").unwrap();
            let outside = dir.0.join("outside.toml");
            fs::write(&outside, "name = \"Outside\"\n").unwrap();
            std::os::unix::fs::symlink(&outside, themes.join("link.toml")).unwrap();
            let mut sources = sources();
            sources.themes = Some(themes.clone());
            let imported = theme_import(&[
                ("fresh", "Fresh"),
                ("other", "Other 2"),
                ("broken", "Fixed"),
                ("link", "Link"),
            ]);
            let choices = [(Area::Themes, how)].into_iter().collect();
            let backups = dir.0.join("backups");
            let applied = apply(&imported, &choices, &sources, Some(&backups), 1_766_500_000);
            let applied = applied.unwrap();
            assert!(applied.themes, "{how:?}");
            let read = |name: &str| fs::read_to_string(themes.join(name)).unwrap();
            // New files are written with mode 600; "other.toml" takes the place of "other.TOML".
            assert_eq!(read("fresh.toml"), "name = \"Fresh\"\n");
            assert_eq!(mode(&themes.join("fresh.toml")), 0o600);
            assert_eq!(read("other.toml"), "name = \"Other 2\"\n");
            assert!(!themes.join("other.TOML").exists());
            // What the backup does not hold stays, with a notice each: a file Patina cannot
            // use and a link (never followed); other files are not looked at.
            assert_eq!(read("broken.toml"), "no scheme\n");
            let link = fs::symlink_metadata(themes.join("link.toml")).unwrap();
            assert!(link.file_type().is_symlink());
            assert_eq!(
                fs::read_to_string(&outside).unwrap(),
                "name = \"Outside\"\n"
            );
            assert_eq!(read("notes.txt"), "name = \"Text\"\n");
            assert_eq!(applied.notices.len(), 2, "{how:?}: {:?}", applied.notices);
            // Replace also removes the usable local files the export does not have.
            assert_eq!(themes.join("good.toml").exists(), how == Mode::Merge);
            // The backup holds what was replaced or removed.
            let backup =
                bundle::read(&fs::read(applied.backup.as_ref().unwrap()).unwrap()).unwrap();
            let mut stems: Vec<&str> = backup
                .themes
                .iter()
                .map(|(stem, _)| stem.as_str())
                .collect();
            stems.sort_unstable();
            assert_eq!(stems, ["good", "other"]);
            assert!(applied.config_copy.is_none());
        }
    }

    /// VPN profiles travel without their keys (they stay in the keyring, see `vpn/keys.rs`);
    /// an import merges them by name into `vpn.toml` (600). Without profiles the area is left out.
    #[test]
    fn vpn_profiles_travel_without_keys() {
        let dir = TempDir::new();
        let path = dir.0.join("vpn.toml");
        let mut sources = sources();
        sources.vpn = Some(path.clone());
        let areas: BTreeSet<Area> = [Area::Settings, Area::Vpn].into_iter().collect();
        assert!(!collect(&areas, &sources, 1)
            .unwrap()
            .bundle
            .meta
            .areas
            .contains(&Area::Vpn));
        let office = crate::vpn::file::tests::sample();
        crate::vpn::file::save(&path, std::slice::from_ref(&office)).unwrap();
        let collected = collect(&areas, &sources, 1).unwrap();
        assert_eq!(collected.bundle.meta.format, 5);
        let text = &collected.bundle.texts[&Area::Vpn];
        assert!(
            text.contains("office") && !text.contains("private"),
            "{text}"
        );
        // This device has another profile; the import adds "office" next to it.
        let mut home = office.clone();
        home.name = "home".into();
        crate::vpn::file::save(&path, std::slice::from_ref(&home)).unwrap();
        let imported = Imported::from_bundle(collected.bundle);
        let choices = [(Area::Vpn, Mode::Merge)].into_iter().collect();
        let backups = dir.0.join("backups");
        let applied = apply(&imported, &choices, &sources, Some(&backups), 1_766_500_000).unwrap();
        let written = crate::vpn::file::load(&path).unwrap().unwrap().profiles;
        assert_eq!(applied.vpn.as_ref(), Some(&written));
        let names: Vec<&str> = written.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["home", "office"]);
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn saved_broadcast_selections_travel_without_private_hosts() {
        let dir = TempDir::new();
        let hosts = dir.0.join("hosts.toml");
        crate::inventory_lists::write_text(
            &hosts,
            "[[list]]\nname = \"web\"\nhosts = [\"web1\"]\n\n\
             [[list]]\nname = \"home\"\ndevice_only = true\nhosts = [\"nas\", \"web1\"]\n",
        )
        .unwrap();
        let path = dir.0.join(broadcast_saved::FILE_NAME);
        let saved = vec![
            merge::tests::selection("Web", &["web1", "nas"], &[]),
            merge::tests::selection("Home", &["nas"], &[]),
            merge::tests::selection("Home and web", &["nas"], &["web*"]),
        ];
        broadcast_saved::write_file(&path, &saved).unwrap();
        let mut sources = sources();
        sources.hosts = Some(hosts);
        sources.selections = Some(path.clone());
        let areas: BTreeSet<Area> = [Area::Selections].into_iter().collect();
        let collected = collect(&areas, &sources, 1).unwrap();
        let text = &collected.bundle.texts[&Area::Selections];
        assert!(!text.contains("nas"), "{text}");
        let (read, dropped) = broadcast_saved::parse(text).unwrap();
        assert_eq!(dropped, 0);
        assert_eq!(
            read,
            [
                merge::tests::selection("Web", &["web1"], &[]),
                merge::tests::selection("Home and web", &[], &["web*"]),
            ]
        );
        assert_eq!(collected.notices.len(), 2, "{:?}", collected.notices);
        // The backup keeps them as they are; the import merges by name and writes the file.
        let imported = Imported::from_bundle(collected.bundle);
        broadcast_saved::write_file(
            &path,
            &[
                merge::tests::selection("web", &["web9"], &[]),
                saved[1].clone(),
            ],
        )
        .unwrap();
        let choices = [(Area::Selections, Mode::Merge)].into_iter().collect();
        let backups = dir.0.join("backups");
        let applied = apply(&imported, &choices, &sources, Some(&backups), 1_766_500_000).unwrap();
        let written = broadcast_saved::load_file(&path).unwrap();
        assert_eq!(applied.selections.as_ref(), Some(&written));
        let names: Vec<&str> = written.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Web", "Home", "Home and web"]);
        assert_eq!(written[0].hosts, ["web1"]);
        assert_eq!(mode(&path), 0o600);
        let backup = Imported::from_bundle(
            bundle::read(&fs::read(applied.backup.as_ref().unwrap()).unwrap()).unwrap(),
        );
        assert_eq!(
            backup.selections.unwrap(),
            [
                merge::tests::selection("web", &["web9"], &[]),
                saved[1].clone()
            ]
        );
        // A file that cannot be read is neither exported nor imported over.
        fs::write(&path, "{ not json").unwrap();
        assert!(collect(&areas, &sources, 1).is_err());
        let (_, problems) = current(&sources);
        assert!(problems.contains_key(&Area::Selections));
        let applied = apply(&imported, &choices, &sources, Some(&backups), 1_766_500_001);
        assert!(applied.is_err() || applied.unwrap().selections.is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
    }

    #[test]
    fn the_backup_keeps_what_an_export_leaves_out() {
        let dir = TempDir::new();
        let hosts = dir.0.join("hosts.toml");
        crate::inventory_lists::write_text(
            &hosts,
            "[[list]]\nname = \"home\"\ndevice_only = true\nhosts = [\"nas\"]\n\n\
             [[note]]\nhost = \"nas\"\ntext = \"my storage\"\n",
        )
        .unwrap();
        let mut sources = sources();
        sources.hosts = Some(hosts.clone());
        sources
            .settings
            .profiles
            .list
            .push(crate::profiles::Profile {
                name: "Work".into(),
                env: vec![("TOKEN".into(), "abc".into())],
                ..crate::profiles::Profile::default()
            });
        // Another device's settings without "Work", and a shared list that holds "nas".
        let imported = Imported::from_bundle(Bundle {
            meta: Meta {
                format: bundle::FORMAT,
                patina: "0.9.0".into(),
                created: 1,
                areas: [Area::Settings, Area::Hosts].into_iter().collect(),
            },
            texts: [
                (Area::Settings, "[general]\nlanguage = \"de\"\n".to_owned()),
                (
                    Area::Hosts,
                    "[[list]]\nname = \"share\"\nhosts = [\"nas\"]\n".to_owned(),
                ),
            ]
            .into_iter()
            .collect(),
            themes: Vec::new(),
            plugins: Vec::new(),
        });
        let choices = [(Area::Settings, Mode::Replace), (Area::Hosts, Mode::Merge)]
            .into_iter()
            .collect();
        let backups = dir.0.join("backups");
        let applied = apply(&imported, &choices, &sources, Some(&backups), 1_766_500_000);
        let applied = applied.unwrap();
        // Replace removed "Work"; the full copy of config.toml keeps it, with its variables.
        let settings = applied.settings.clone().unwrap();
        assert!(settings.profiles.get("Work").is_none());
        let copy = applied.config_copy.clone().expect("a copy of config.toml");
        assert!(copy.starts_with(&backups));
        assert_eq!(mode(&copy), 0o600);
        let text = fs::read_to_string(&copy).unwrap();
        let read = crate::config::parse(&text).settings;
        let work = read.profiles.get("Work").expect("Work in the copy");
        assert_eq!(work.env, [("TOKEN".to_owned(), "abc".to_owned())]);
        assert_eq!(read.appearance.font_size, 21.0);
        // "nas" is in a shared list now; the backup still has its note, so "Replace" with it
        // brings the note back.
        let backup = bundle::read(&fs::read(applied.backup.as_ref().unwrap()).unwrap()).unwrap();
        let backup = Imported::from_bundle(backup);
        let held = backup.hosts.expect("the host lists");
        assert!(held.lists.is_empty());
        assert!(held.notes.iter().any(|note| note.text == "my storage"));
        // Only the newest copies are kept, like the backups.
        for n in 1..=7 {
            let backup = write_backup(&backups, b"x", 1_766_500_000 + n).unwrap();
            write_config_copy(&backup, "x").unwrap();
        }
        let copies = fs::read_dir(&backups)
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".config.toml")
            })
            .count();
        assert_eq!(copies, KEEP_BACKUPS);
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
        // There are no VPN profiles here: their area is left out.
        assert_eq!(collected.bundle.meta.areas, without_vpn());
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
        assert!(collected.notices.is_empty(), "{:?}", collected.notices);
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
    fn an_import_of_plugins_only_writes_no_backup() {
        let data = TempDir::missing("data");
        let bytes = fixtures::signed(&fixtures::signature_a());
        let review = install::inspect_bytes(&bytes, Path::new("/x.patina-plugin"), &data).unwrap();
        install::commit(&review, &[Right::Hosts].into_iter().collect(), &data, 100).unwrap();
        let mut sources = sources();
        sources.data = Some(data.0.clone());
        let plugins: BTreeSet<Area> = [Area::Plugins].into_iter().collect();
        let collected = collect(&plugins, &sources, 1).unwrap();
        let encoded = encode(&collected.bundle, bundle::MAX_EXPORT_BYTES).unwrap();
        let imported = Imported::from_bundle(bundle::read(&encoded).unwrap());
        // Another device, without the plugin, with as many backups as are kept.
        let other = TempDir::missing("other");
        sources.data = Some(other.0.clone());
        let dir = TempDir::new();
        let backups = dir.0.join("backups");
        let kept: Vec<PathBuf> = (0..KEEP_BACKUPS as u64)
            .map(|n| write_backup(&backups, b"real", 1_766_400_000 + n).unwrap())
            .collect();
        let choices = [(Area::Plugins, Mode::Merge)].into_iter().collect();
        let applied = apply(&imported, &choices, &sources, Some(&backups), 1_766_500_000).unwrap();
        assert_eq!(applied.backup, None);
        assert_eq!(applied.config_copy, None);
        assert_eq!(applied.areas, [Area::Plugins]);
        assert_eq!(applied.plugins.len(), 1);
        assert_eq!(applied.plugins[0].name, "demo");
        // The backups there are stay, and no other file was added.
        let mut names: Vec<PathBuf> = fs::read_dir(&backups)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        names.sort();
        assert_eq!(names, kept);
        assert!(kept.iter().all(|path| fs::read(path).unwrap() == b"real"));
        // Nor does it need the folder: it holds nothing of this device.
        let applied = apply(&imported, &choices, &sources, None, 1_766_500_001).unwrap();
        assert_eq!(applied.backup, None);
        assert_eq!(applied.plugins.len(), 1);
    }

    #[test]
    fn a_plugin_that_cannot_be_read_is_left_out_with_a_notice() {
        let data = TempDir::missing("data");
        let bytes = fixtures::signed(&fixtures::signature_a());
        let review = install::inspect_bytes(&bytes, Path::new("/x.patina-plugin"), &data).unwrap();
        install::commit(&review, &[Right::Hosts].into_iter().collect(), &data, 100).unwrap();
        // A plugin folder without its manifest.
        fs::create_dir(crate::plugin::plugins_dir(&data.0).join("broken")).unwrap();
        let mut sources = sources();
        sources.data = Some(data.0.clone());
        let collected = collect(&[Area::Plugins].into_iter().collect(), &sources, 1).unwrap();
        let names: Vec<&str> = collected
            .bundle
            .plugins
            .iter()
            .map(|plugin| plugin.name.as_str())
            .collect();
        assert_eq!(names, ["demo"]);
        assert_eq!(collected.notices.len(), 1, "{:?}", collected.notices);
        assert!(
            collected.notices[0].contains("broken"),
            "{:?}",
            collected.notices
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
        assert_eq!(read.meta.areas, without_vpn());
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

    #[test]
    fn a_backup_just_written_is_never_lost() {
        let dir = TempDir::new();
        let backups = dir.0.join("backups");
        // The clock was ahead when these were written: they are named after today's.
        let ahead: Vec<PathBuf> = (0..KEEP_BACKUPS as u64)
            .map(|n| write_backup(&backups, b"ahead", 1_800_000_000 + n).unwrap())
            .collect();
        let today = write_backup(&backups, b"today", 1_766_500_000).unwrap();
        assert_eq!(fs::read(&today).unwrap(), b"today");
        assert!(!ahead[0].exists() && ahead[1].exists());
        // Two backups in the same second: the second one does not replace the first.
        let backups = dir.0.join("same-second");
        let first = write_backup(&backups, b"first", 1_766_500_000).unwrap();
        let again = write_backup(&backups, b"again", 1_766_500_000).unwrap();
        assert_ne!(again, first);
        assert!(
            again.to_string_lossy().ends_with("-2.patina-export"),
            "{again:?}"
        );
        assert_eq!(fs::read(&first).unwrap(), b"first");
        assert_eq!(fs::read(&again).unwrap(), b"again");
        // A copy of `config.toml` left from an earlier backup is not replaced either.
        let copy = write_config_copy(&again, "copy").unwrap();
        fs::remove_file(&again).unwrap();
        let third = write_backup(&backups, b"third", 1_766_500_000).unwrap();
        assert!(
            third.to_string_lossy().ends_with("-3.patina-export"),
            "{third:?}"
        );
        assert_eq!(fs::read_to_string(&copy).unwrap(), "copy");
    }

    #[test]
    fn backups_of_one_second_are_ordered_by_their_number() {
        let mut names = vec![
            "before-import-20261224-120000-10.patina-export",
            "before-import-20261224-120001.patina-export",
            "before-import-20261224-120000-2.patina-export",
            "before-import-20261224-120000.patina-export",
        ];
        names.sort_by_key(|name| backup_order(name));
        assert_eq!(
            names,
            [
                "before-import-20261224-120000.patina-export",
                "before-import-20261224-120000-2.patina-export",
                "before-import-20261224-120000-10.patina-export",
                "before-import-20261224-120001.patina-export",
            ]
        );
        assert_eq!(
            backup_order("before-import-20261224-120000-2.config.toml"),
            ("20261224-120000".to_owned(), 2)
        );
    }

    #[test]
    fn an_import_never_does_what_its_preview_did_not_show() {
        let dir = TempDir::new();
        let snippet = |name: &str, text: &str| crate::snippets::Snippet {
            name: name.into(),
            text: text.into(),
            ..crate::snippets::Snippet::default()
        };
        // An export file of another device with one snippet.
        let mut other = sources();
        other.settings.snippets.list = vec![snippet("Uptime", "uptime")];
        let file = dir.0.join("other.patina-export");
        let areas: BTreeSet<Area> = [Area::Snippets].into_iter().collect();
        export(&areas, &other, &file, 1).unwrap();
        let mut sources = sources();
        let loaded = load(&file, &sources).unwrap();
        let choices: BTreeMap<Area, Mode> = [(Area::Snippets, Mode::Merge)].into_iter().collect();
        // A snippet is added while the preview is shown: nothing is imported, the state as it
        // is now comes back.
        sources
            .settings
            .snippets
            .list
            .push(snippet("Load", "cat /proc/loadavg"));
        let backups = dir.0.join("backups");
        let outcome = apply_loaded(&loaded, &choices, &sources, Some(&backups), 1_766_500_000);
        let Ok(Outcome::Changed(state)) = outcome else {
            panic!("the import was not stopped");
        };
        assert_eq!(state.settings, sources.settings);
        assert!(!backups.exists());
        // The preview made from that state is what "Import" does now.
        let loaded = Loaded {
            current: *state,
            ..loaded
        };
        let shown = merge::merge(&loaded.imported, &loaded.current, &choices);
        let outcome = apply_loaded(&loaded, &choices, &sources, Some(&backups), 1_766_500_000);
        let Ok(Outcome::Applied(applied)) = outcome else {
            panic!("the import was stopped again");
        };
        assert_eq!(applied.settings, shown.settings);
        let settings = applied.settings.expect("the snippets");
        let names: Vec<&str> = settings
            .snippets
            .list
            .iter()
            .map(|snippet| snippet.name.as_str())
            .collect();
        assert_eq!(names, ["Disk", "Load", "Uptime"]);
        assert!(applied.backup.is_some());
    }

    /// An export file of another device with the snippet "Uptime", written to `dir`.
    fn uptime_export(dir: &TempDir) -> PathBuf {
        let mut other = sources();
        other.settings.snippets.list = vec![crate::snippets::Snippet {
            name: "Uptime".into(),
            text: "uptime".into(),
            ..crate::snippets::Snippet::default()
        }];
        let file = dir.0.join("other.patina-export");
        let areas: BTreeSet<Area> = [Area::Snippets].into_iter().collect();
        export(&areas, &other, &file, 1).unwrap();
        file
    }

    #[test]
    fn an_import_in_replace_mode_stops_when_an_entry_was_added_meanwhile() {
        let dir = TempDir::new();
        let file = uptime_export(&dir);
        let mut sources = sources();
        let loaded = load(&file, &sources).unwrap();
        let choices: BTreeMap<Area, Mode> = [(Area::Snippets, Mode::Replace)].into_iter().collect();
        // "Replace" gives the file's list either way: only the preview would name "Load".
        sources
            .settings
            .snippets
            .list
            .push(crate::snippets::Snippet {
                name: "Load".into(),
                text: "cat /proc/loadavg".into(),
                ..crate::snippets::Snippet::default()
            });
        let backups = dir.0.join("backups");
        let outcome = apply_loaded(&loaded, &choices, &sources, Some(&backups), 1_766_500_000);
        assert!(matches!(outcome, Ok(Outcome::Changed(_))), "{outcome:?}");
        assert!(!backups.exists());
    }

    #[test]
    fn an_import_stops_when_an_entry_the_file_holds_was_deleted_meanwhile() {
        let dir = TempDir::new();
        let file = uptime_export(&dir);
        let mut sources = sources();
        // This device holds the file's "Uptime" as it is, last in the list.
        sources
            .settings
            .snippets
            .list
            .push(crate::snippets::Snippet {
                name: "Uptime".into(),
                text: "uptime".into(),
                ..crate::snippets::Snippet::default()
            });
        let loaded = load(&file, &sources).unwrap();
        let choices: BTreeMap<Area, Mode> = [(Area::Snippets, Mode::Merge)].into_iter().collect();
        // Deleted while the preview said "unchanged": the merge alone would bring it back.
        sources.settings.snippets.list.pop();
        let backups = dir.0.join("backups");
        let outcome = apply_loaded(&loaded, &choices, &sources, Some(&backups), 1_766_500_000);
        assert!(matches!(outcome, Ok(Outcome::Changed(_))), "{outcome:?}");
        assert!(!backups.exists());
    }
}
