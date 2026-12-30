// SPDX-License-Identifier: GPL-3.0-or-later
//! Installed plugins on disk: `$XDG_DATA_HOME/patina/plugins/<name>/` (mode 700) with
//! `manifest.toml`, `plugin.wasm`, the signature files of a signed plugin and `grants.toml`
//! (the user's choices), all mode 600.
//!
//! An install is written into a fresh hidden folder first (every file created new, never through
//! a link, flushed to the disk) and then swapped in with two renames, so a plugin is either the
//! old version or the new one. `<name>` is checked to be a plain folder name before it is joined.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use super::archive::{self, Archive, SignatureFiles};
use super::manifest::{self, Manifest};
use super::trust::{self, KeyStore, Trust};
use super::{keys_path, plugins_dir, valid_name, Right, MAX_INSTALLED};
use crate::config::{parse_line, scan_array, write_new, Line, Value};
use crate::i18n::{fill, tr};

pub const GRANTS: &str = "grants.toml";
const MAX_GRANTS_FILE: u64 = 16 << 10;
/// Where an installed plugin came from (written at install, never by the plugin).
pub const ORIGIN: &str = "origin.toml";
const MAX_ORIGIN_FILE: u64 = 4 << 10;

/// Where a plugin came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    /// A plugin file the user picked (also every plugin installed before Patina 0.12).
    #[default]
    File,
    /// An export file of another device.
    Import,
    /// A plugin repository (its id, `repo::RepoDef::id`).
    Repo { id: String },
}

impl Origin {
    /// The text of `origin.toml`.
    pub fn serialize(&self) -> String {
        let mut text = crate::formats::header_with_version(
            "# Where this plugin came from (Patina).\n",
            crate::formats::Kind::Origin,
        );
        match self {
            Origin::File => text += "source = \"file\"\n",
            Origin::Import => text += "source = \"import\"\n",
            Origin::Repo { id } => {
                text += "source = \"repo\"\n";
                text += &format!("repo = {}\n", crate::config::quote(id));
            }
        }
        text
    }

    /// Reads `origin.toml`; anything broken or unknown is a plugin file.
    pub fn parse(text: &str) -> Origin {
        let mut source = None;
        let mut repo = None;
        for line in text.lines() {
            match parse_line(line) {
                Some(Line::Table(_) | Line::TableArray(_)) => break,
                Some(Line::Pair(key, Value::Str(value))) if key == "source" => {
                    source.get_or_insert(value);
                }
                Some(Line::Pair(key, Value::Str(value))) if key == "repo" => {
                    repo.get_or_insert(value);
                }
                _ => {}
            }
        }
        match (source.as_deref(), repo) {
            (Some("import"), _) => Origin::Import,
            (Some("repo"), Some(id)) if valid_name(&id) => Origin::Repo { id },
            _ => Origin::File,
        }
    }
}

/// What the user allowed a plugin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grants {
    pub enabled: bool,
    /// Only rights the manifest asks for and this version can grant; `network` exactly when
    /// `hosts` is not empty, `channel.read` exactly when `reads` is not empty.
    pub rights: BTreeSet<Right>,
    /// The servers of the manifest the user approved (`HostEntry::id`).
    pub hosts: BTreeSet<String>,
    /// The channels of other plugins the user approved (`<plugin>.<channel>`).
    pub reads: BTreeSet<String>,
    /// Unix seconds of the install.
    pub installed: u64,
}

impl Grants {
    /// Keeps only what `manifest` asks for and this version can grant: its rights, the servers
    /// of its `[network]` and the channels of its `reads`. The network right follows the servers
    /// and the right to read channels follows the channels: each is granted exactly when at least
    /// one of them is approved (whatever `rights` said).
    pub fn limit_to(&mut self, manifest: &Manifest) {
        self.hosts = if manifest.grantable(Right::Network) {
            manifest
                .network
                .iter()
                .map(super::net::HostEntry::id)
                .filter(|id| self.hosts.contains(id))
                .collect()
        } else {
            BTreeSet::new()
        };
        self.reads = if manifest.grantable(Right::ChannelRead) {
            manifest
                .reads
                .iter()
                .filter(|id| self.reads.contains(*id))
                .cloned()
                .collect()
        } else {
            BTreeSet::new()
        };
        self.rights.retain(|right| {
            !matches!(right, Right::Network | Right::ChannelRead) && manifest.grantable(*right)
        });
        if !self.hosts.is_empty() {
            self.rights.insert(Right::Network);
        }
        if !self.reads.is_empty() {
            self.rights.insert(Right::ChannelRead);
        }
    }
}

/// Reads `grants.toml`; rights the manifest does not ask for are dropped. Broken lines are skipped
/// (a broken file grants nothing it does not say clearly).
pub fn parse_grants(text: &str, manifest: &Manifest) -> Grants {
    let mut grants = Grants::default();
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = parse_line(lines[index]);
        index += 1;
        let pair = match line {
            Some(Line::Table(_) | Line::TableArray(_)) => break,
            Some(Line::Pair(key, value)) => (key, value),
            Some(Line::ArrayStart(key, first)) => match scan_array(first, &lines[index..]) {
                Ok((items, used)) => {
                    index += used;
                    (key, Value::Array(items))
                }
                Err(skip) => {
                    index += skip;
                    continue;
                }
            },
            _ => continue,
        };
        match pair {
            (key, Value::Bool(on)) if key == "enabled" => grants.enabled = on,
            (key, Value::Int(secs)) if key == "installed" => {
                grants.installed = u64::try_from(secs).unwrap_or(0);
            }
            (key, Value::Array(ids)) if key == "rights" => {
                grants.rights = ids.iter().filter_map(|id| Right::from_id(id)).collect();
            }
            (key, Value::Array(ids)) if key == "hosts" => grants.hosts = ids.into_iter().collect(),
            (key, Value::Array(ids)) if key == "reads" => grants.reads = ids.into_iter().collect(),
            _ => {}
        }
    }
    grants.limit_to(manifest);
    grants
}

pub fn serialize_grants(grants: &Grants) -> String {
    let ids: Vec<String> = grants
        .rights
        .iter()
        .map(|right| right.id().to_owned())
        .collect();
    let mut text = crate::formats::header_with_version(
        "# What this plugin may do (Patina, Settings → Plugins).\n",
        crate::formats::Kind::Grants,
    );
    text += &format!(
        "enabled = {}\nrights = {}\n",
        grants.enabled,
        crate::config::array(&ids),
    );
    if !grants.hosts.is_empty() {
        let hosts: Vec<String> = grants.hosts.iter().cloned().collect();
        text.push_str(&format!("hosts = {}\n", crate::config::array(&hosts)));
    }
    if !grants.reads.is_empty() {
        let reads: Vec<String> = grants.reads.iter().cloned().collect();
        text.push_str(&format!("reads = {}\n", crate::config::array(&reads)));
    }
    text.push_str(&format!("installed = {}\n", grants.installed));
    text
}

/// An installed plugin as found on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub grants: Grants,
    /// The key line of `minisign.pub` if the plugin is signed (verified when it is loaded).
    pub key: Option<String>,
    /// Where it came from (`origin.toml`).
    pub origin: Origin,
}

impl Installed {
    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    pub fn signed(&self) -> bool {
        self.key.is_some()
    }

    /// Whether the user granted `right` (enabled or not).
    pub fn has(&self, right: Right) -> bool {
        self.grants.rights.contains(&right)
    }
}

/// A plugin file read and checked, waiting for the user's decision.
#[derive(Clone, Debug)]
pub struct Review {
    pub source: PathBuf,
    pub archive: Archive,
    pub manifest: Manifest,
    pub trust: Trust,
    /// The version installed now, if any.
    pub installed_version: Option<String>,
    /// Where the file came from (a plugin file unless the caller says otherwise).
    pub origin: Origin,
}

impl Review {
    /// The rights switched on before the user changes anything: the requested low-risk ones.
    pub fn default_grants(&self) -> BTreeSet<Right> {
        self.manifest
            .rights
            .iter()
            .copied()
            .filter(|right| right.granted_by_default())
            .collect()
    }
}

/// Reads the remembered keys; a missing file is an empty store.
pub fn read_keys(data_dir: &Path) -> io::Result<KeyStore> {
    Ok(
        crate::config::read_bounded(&keys_path(data_dir), trust::MAX_KEYS_FILE)?
            .map(|text| trust::parse(&text))
            .unwrap_or_default(),
    )
}

/// [`read_keys`] with the rule for a key (see `trust::parse_with`).
pub fn read_keys_with(data_dir: &Path, key_ok: fn(&str) -> bool) -> io::Result<KeyStore> {
    Ok(
        crate::config::read_bounded(&keys_path(data_dir), trust::MAX_KEYS_FILE)?
            .map(|text| trust::parse_with(&text, key_ok))
            .unwrap_or_default(),
    )
}

pub(crate) fn write_keys(data_dir: &Path, keys: &KeyStore) -> io::Result<()> {
    let path = keys_path(data_dir);
    crate::formats::backup_before_rewrite(
        &path,
        crate::formats::Kind::PluginKeys,
        trust::MAX_KEYS_FILE,
    )?;
    crate::config::write_atomic(&path, |file| {
        file.write_all(trust::serialize(keys).as_bytes())
    })
}

/// Reads and checks a plugin file for the install review (blocking: files only).
pub fn inspect(file: &Path, data_dir: &Path) -> Result<Review, String> {
    let bytes = crate::config::read_capped_to(file, archive::MAX_ARCHIVE).map_err(|error| {
        fill(
            tr("Could not read {file}: {error}"),
            &[
                ("file", &file.display().to_string()),
                ("error", &error.to_string()),
            ],
        )
    })?;
    inspect_bytes(&bytes, file, data_dir)
}

/// [`inspect`] of bytes already read.
pub fn inspect_bytes(bytes: &[u8], source: &Path, data_dir: &Path) -> Result<Review, String> {
    let archive = archive::parse(bytes).map_err(|error| error.message())?;
    let manifest = manifest::parse(&archive.manifest).map_err(|error| error.message())?;
    // A signature that does not verify refuses the file (it is not "unsigned").
    let signed = match &archive.signature {
        Some(sig) => Some(trust::verify(
            sig,
            archive.manifest.as_bytes(),
            &archive.wasm,
        )?),
        None => None,
    };
    let mut keys = read_keys(data_dir).map_err(|error| error.to_string())?;
    let existing = read_installed(&plugins_dir(data_dir).join(&manifest.name), &manifest.name).ok();
    // Without a remembered key, the installed version's key is the one a new file must match.
    if let Some(key) = existing
        .as_ref()
        .and_then(|installed| installed.key.as_deref())
    {
        if keys.get(&manifest.name).is_none() {
            keys.set(&manifest.name, key, 0);
        }
    }
    let trust = trust::assess(
        &keys,
        &manifest.name,
        signed.as_deref(),
        existing.as_ref().is_some_and(Installed::signed),
    );
    // The system policy may refuse the plugin: the review never opens for it.
    crate::policy::current().check_plugin(&manifest.name, trust.key())?;
    Ok(Review {
        source: source.to_owned(),
        installed_version: existing.map(|installed| installed.manifest.version),
        archive,
        manifest,
        trust,
        origin: Origin::File,
    })
}

pub(crate) fn sync_dir(dir: &Path) {
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
}

/// Removes a leftover entry: a link or file is unlinked, a folder removed with its content.
pub(crate) fn remove_entry(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// [`commit_with`] without network servers or channels to read, and nothing to do before the
/// swap.
#[cfg(test)]
pub fn commit(
    review: &Review,
    granted: &BTreeSet<Right>,
    data_dir: &Path,
    now: u64,
) -> Result<Installed, String> {
    commit_with(
        review,
        granted,
        &BTreeSet::new(),
        &BTreeSet::new(),
        data_dir,
        now,
        || Ok(()),
    )
}

/// Installs the reviewed plugin with the `granted` rights, the approved servers `hosts` and the
/// approved channels `reads`, replacing an installed version, and remembers its key. A fresh
/// install is switched on; an update or a replacement keeps the installed version's switch (a
/// plugin the user switched off stays off). `before_swap` runs once everything else succeeded,
/// right before the new files go in place: when it fails, nothing is installed (it removes
/// what the old version must not hand on, so a failed install never loses it).
/// The caller has asked the user about a changed key or a missing signature before.
pub fn commit_with(
    review: &Review,
    granted: &BTreeSet<Right>,
    hosts: &BTreeSet<String>,
    reads: &BTreeSet<String>,
    data_dir: &Path,
    now: u64,
    before_swap: impl FnOnce() -> Result<(), String>,
) -> Result<Installed, String> {
    let io_error = |error: io::Error| error.to_string();
    let name = review.manifest.name.as_str();
    debug_assert!(valid_name(name));
    // The final gate before anything is written (the policy holds since the review was made).
    crate::policy::current().check_plugin(name, review.trust.key())?;
    let plugins = plugins_dir(data_dir);
    crate::logging::make_state_dir(data_dir).map_err(io_error)?;
    crate::logging::make_state_dir(&plugins).map_err(io_error)?;
    let target = plugins.join(name);
    if review.installed_version.is_none() && fs::symlink_metadata(&target).is_err() {
        // Every plugin folder counts, also one that cannot be read now.
        if folder_names(&plugins).len() >= MAX_INSTALLED {
            return Err(fill(
                tr("At most {count} plugins can be installed."),
                &[("count", &MAX_INSTALLED.to_string())],
            ));
        }
    }
    // The switch of the version installed now (`None`: none, or it cannot be read).
    let enabled = read_installed(&target, name)
        .ok()
        .is_none_or(|installed| installed.grants.enabled);
    let mut grants = Grants {
        enabled,
        rights: granted.clone(),
        hosts: hosts.clone(),
        reads: reads.clone(),
        installed: now,
    };
    grants.limit_to(&review.manifest);
    let pid = std::process::id();
    let tmp = plugins.join(format!(".tmp-{name}-{pid}"));
    remove_entry(&tmp).map_err(io_error)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&tmp)
        .map_err(io_error)?;
    // The key store as it was before this install remembered a new key (put back if the swap
    // fails; `None`: unchanged, or it could not be read).
    let mut keys_before: Option<KeyStore> = None;
    let written = (|| {
        write_new(
            &tmp.join(archive::MANIFEST),
            review.archive.manifest.as_bytes(),
        )?;
        write_new(&tmp.join(archive::WASM), &review.archive.wasm)?;
        if let Some(sig) = &review.archive.signature {
            write_new(&tmp.join(archive::PUBLIC_KEY), sig.public_key.as_bytes())?;
            write_new(
                &tmp.join(archive::MANIFEST_SIG),
                sig.manifest_sig.as_bytes(),
            )?;
            write_new(&tmp.join(archive::WASM_SIG), sig.wasm_sig.as_bytes())?;
        }
        write_new(&tmp.join(GRANTS), serialize_grants(&grants).as_bytes())?;
        write_new(&tmp.join(ORIGIN), review.origin.serialize().as_bytes())?;
        sync_dir(&tmp);
        // The key is remembered before the new files go in place: a plugin in place whose key
        // was never remembered would be refused at every load.
        if let Some(key) = review.trust.key() {
            let read = read_keys(data_dir);
            let mut keys = read.as_ref().cloned().unwrap_or_default();
            if keys.get(name) != Some(key) {
                keys.set(name, key, now);
                write_keys(data_dir, &keys)?;
                keys_before = read.ok();
            }
        }
        before_swap().map_err(io::Error::other)?;
        swap(&plugins, name, &tmp)
    })();
    if let Err(error) = written {
        let _ = remove_entry(&tmp);
        // A key remembered for files that did not go in place is forgotten again.
        if let Some(keys) = keys_before {
            let _ = write_keys(data_dir, &keys);
        }
        return Err(error.to_string());
    }
    Ok(Installed {
        dir: target,
        manifest: review.manifest.clone(),
        grants,
        key: review.trust.key().map(str::to_owned),
        origin: review.origin.clone(),
    })
}

/// Puts the folder `tmp` in place of `plugins/<name>`; an old version is moved away first and
/// removed afterwards (back in place if the second rename fails).
pub(crate) fn swap(plugins: &Path, name: &str, tmp: &Path) -> io::Result<()> {
    let target = plugins.join(name);
    let old = plugins.join(format!(".old-{name}-{}", std::process::id()));
    let had_old = match fs::symlink_metadata(&target) {
        Ok(meta) if meta.is_dir() => {
            remove_entry(&old)?;
            fs::rename(&target, &old)?;
            true
        }
        // A link or file in place of the folder is not ours to keep.
        Ok(_) => {
            fs::remove_file(&target)?;
            false
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => return Err(err),
    };
    if let Err(err) = fs::rename(tmp, &target) {
        if had_old {
            let _ = fs::rename(&old, &target);
        }
        return Err(err);
    }
    if had_old {
        let _ = fs::remove_dir_all(&old);
    }
    sync_dir(plugins);
    Ok(())
}

fn read_text(path: &Path, max: usize) -> Result<String, String> {
    match crate::config::read_bounded(path, max as u64) {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err(fill(
            tr("{file} is missing"),
            &[("file", &path.display().to_string())],
        )),
        Err(error) => Err(fill(
            tr("Could not read {file}: {error}"),
            &[
                ("file", &path.display().to_string()),
                ("error", &error.to_string()),
            ],
        )),
    }
}

/// Reads the plugin folder `dir` (named `name`).
fn read_installed(dir: &Path, name: &str) -> Result<Installed, String> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(tr("not a folder").to_owned()),
        Err(error) => return Err(error.to_string()),
    }
    let text = read_text(&dir.join(archive::MANIFEST), archive::MAX_MANIFEST)?;
    let manifest = manifest::parse(&text).map_err(|error| {
        fill(
            tr("This Patina version cannot use the plugin, so it stays off ({error}). Install an update of the plugin or remove it."),
            &[("error", &error.message())],
        )
    })?;
    if manifest.name != name {
        return Err(tr("The folder name does not match the plugin's name.").to_owned());
    }
    let grants = match crate::config::read_bounded(&dir.join(GRANTS), MAX_GRANTS_FILE) {
        Ok(Some(text)) => parse_grants(&text, &manifest),
        // Without the user's choices nothing is granted and the plugin stays off.
        _ => Grants::default(),
    };
    let key = match fs::symlink_metadata(dir.join(archive::PUBLIC_KEY)) {
        Ok(_) => Some(trust::key_line(&read_text(
            &dir.join(archive::PUBLIC_KEY),
            archive::MAX_SMALL,
        )?)?),
        Err(_) => None,
    };
    // Never through a link (`read_bounded` refuses what is not a regular file).
    let origin = match fs::symlink_metadata(dir.join(ORIGIN)) {
        Ok(meta) if meta.file_type().is_file() => {
            match crate::config::read_bounded(&dir.join(ORIGIN), MAX_ORIGIN_FILE) {
                Ok(Some(text)) => Origin::parse(&text),
                _ => Origin::File,
            }
        }
        _ => Origin::File,
    };
    Ok(Installed {
        dir: dir.to_owned(),
        manifest,
        grants,
        key,
        origin,
    })
}

/// The installed plugins (at most `MAX_INSTALLED`, by name) and a short problem text for each
/// folder that could not be read. Leftovers of an interrupted install are removed.
pub fn list(data_dir: &Path) -> (Vec<Installed>, Vec<String>) {
    let plugins = plugins_dir(data_dir);
    let mut problems = Vec::new();
    match fs::symlink_metadata(&plugins) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            problems.push(
                tr("The plugins folder is not a folder (a link?); no plugins are loaded.")
                    .to_owned(),
            );
            return (Vec::new(), problems);
        }
        Err(_) => return (Vec::new(), problems),
    }
    let Ok(entries) = fs::read_dir(&plugins) else {
        return (Vec::new(), problems);
    };
    let mut names: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let raw = entry.file_name();
        let name = raw.to_string_lossy().into_owned();
        if name.starts_with(".tmp-") || name.starts_with(".old-") {
            if !staging_owner_alive(&name) {
                let _ = remove_entry(&entry.path());
            }
            continue;
        }
        if name.starts_with('.') {
            continue;
        }
        if !valid_name(&name) || raw.to_str().is_none() {
            problems.push(fill(
                tr("{name}: not a plugin folder"),
                &[("name", &crate::hosts::printable(&name))],
            ));
            continue;
        }
        names.push(name);
    }
    names.sort();
    if names.len() > MAX_INSTALLED {
        // Each plugin left out is named.
        let limit = fill(
            tr("At most {count} plugins can be installed."),
            &[("count", &MAX_INSTALLED.to_string())],
        );
        problems.extend(
            names
                .drain(MAX_INSTALLED..)
                .map(|name| format!("{name}: {limit}")),
        );
    }
    let mut installed = Vec::new();
    for name in names {
        match read_installed(&plugins.join(&name), &name) {
            Ok(plugin) => installed.push(plugin),
            Err(error) => problems.push(format!("{name}: {error}")),
        }
    }
    (installed, problems)
}

/// The names of the plugin folders in `plugins` (readable or not), without staging folders.
pub(crate) fn folder_names(plugins: &Path) -> Vec<String> {
    fs::read_dir(plugins)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| !name.starts_with('.') && valid_name(name))
                .collect()
        })
        .unwrap_or_default()
}

/// True if the process whose pid ends the staging folder `name` (`.tmp-<plugin>-<pid>`,
/// `.old-<plugin>-<pid>`) still runs: an install or removal of this or another Patina process on
/// the same plugins folder (`--new-instance`) may still be going on, so the folder is left alone.
/// A pid taken over by another program only keeps the folder until that program ends.
pub(crate) fn staging_owner_alive(name: &str) -> bool {
    let Some(pid) = name
        .rsplit_once('-')
        .and_then(|(_, pid)| pid.parse::<libc::pid_t>().ok())
        .filter(|pid| *pid > 0)
    else {
        return false;
    };
    // SAFETY: signal 0 sends nothing; it only checks whether the process exists.
    let found = unsafe { libc::kill(pid, 0) } == 0;
    // EPERM: it exists, but belongs to another user.
    found || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Removes an installed plugin. Its remembered key stays (a later install with another key is
/// still called out).
pub fn remove(data_dir: &Path, name: &str) -> io::Result<()> {
    if !valid_name(name) {
        return Err(io::Error::other("invalid plugin name"));
    }
    let plugins = plugins_dir(data_dir);
    let target = plugins.join(name);
    match fs::symlink_metadata(&target) {
        Ok(meta) if meta.is_dir() => {
            // Gone at once (one rename), cleaned up after.
            let old = plugins.join(format!(".old-{name}-{}", std::process::id()));
            remove_entry(&old)?;
            fs::rename(&target, &old)?;
            fs::remove_dir_all(&old)
        }
        Ok(_) => fs::remove_file(&target),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Writes the user's choices for an installed plugin. A plugin whose folder is gone (removed
/// meanwhile) gets none: its folder is never made again holding only the choices.
pub fn save_grants(installed: &Installed) -> io::Result<()> {
    fs::symlink_metadata(installed.dir.join(archive::MANIFEST))?;
    let path = installed.dir.join(GRANTS);
    crate::formats::backup_before_rewrite(&path, crate::formats::Kind::Grants, MAX_GRANTS_FILE)?;
    crate::config::write_atomic(&path, |file| {
        file.write_all(serialize_grants(&installed.grants).as_bytes())
    })
}

/// The module of an installed plugin, for loading. A signed plugin is verified again, and its key
/// must still be the remembered one.
pub fn load_wasm(installed: &Installed, keys: &KeyStore) -> Result<Vec<u8>, String> {
    let dir = &installed.dir;
    let path = dir.join(archive::WASM);
    let wasm = crate::config::read_capped_to(&path, archive::MAX_WASM as u64).map_err(|error| {
        fill(
            tr("Could not read {file}: {error}"),
            &[("file", archive::WASM), ("error", &error.to_string())],
        )
    })?;
    if wasm.len() > archive::MAX_WASM {
        return Err(archive::ArchiveError::TooLarge.message());
    }
    if !wasm.starts_with(archive::WASM_MAGIC) {
        return Err(archive::ArchiveError::NotWasm.message());
    }
    if let Some(key) = &installed.key {
        let sig = SignatureFiles {
            public_key: read_text(&dir.join(archive::PUBLIC_KEY), archive::MAX_SMALL)?,
            manifest_sig: read_text(&dir.join(archive::MANIFEST_SIG), archive::MAX_SMALL)?,
            wasm_sig: read_text(&dir.join(archive::WASM_SIG), archive::MAX_SMALL)?,
        };
        let manifest = read_text(&dir.join(archive::MANIFEST), archive::MAX_MANIFEST)?;
        let verified = trust::verify(&sig, manifest.as_bytes(), &wasm)?;
        if &verified != key || keys.get(installed.name()) != Some(verified.as_str()) {
            return Err(tr("The plugin's signing key is not the remembered one.").to_owned());
        }
    }
    Ok(wasm)
}

#[cfg(test)]
mod tests {
    use super::super::fixtures;
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn install(data: &Path, bytes: &[u8], rights: &[Right]) -> Result<Installed, String> {
        let review = inspect_bytes(bytes, Path::new("/x.patina-plugin"), data)?;
        commit(&review, &rights.iter().copied().collect(), data, 100)
    }

    #[test]
    fn an_install_is_private_and_reads_back() {
        let data = TempDir::missing("patina");
        let installed = install(
            &data,
            &fixtures::signed(&fixtures::signature_a()),
            &[Right::Hosts],
        )
        .unwrap();
        assert!(installed.signed());
        assert_eq!(installed.grants.rights, BTreeSet::from([Right::Hosts]));
        let plugins = plugins_dir(&data);
        assert_eq!(mode(&plugins), 0o700);
        assert_eq!(mode(&installed.dir), 0o700);
        for file in [
            archive::MANIFEST,
            archive::WASM,
            archive::PUBLIC_KEY,
            archive::MANIFEST_SIG,
            archive::WASM_SIG,
            GRANTS,
            ORIGIN,
        ] {
            assert_eq!(mode(&installed.dir.join(file)), 0o600, "{file}");
        }
        assert_eq!(mode(&keys_path(&data)), 0o600);
        let (listed, problems) = list(&data);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(listed, vec![installed.clone()]);
        let keys = read_keys(&data).unwrap();
        assert_eq!(keys.get("demo"), Some(fixtures::KEY_A));
        assert_eq!(load_wasm(&installed, &keys).unwrap(), fixtures::WASM);
    }

    #[test]
    fn rights_not_asked_for_or_not_available_are_never_granted() {
        let data = TempDir::missing("patina");
        let installed = install(
            &data,
            &fixtures::signed(&fixtures::signature_a()),
            &[Right::Hosts, Right::PaneSend, Right::Network],
        )
        .unwrap();
        assert_eq!(installed.grants.rights, BTreeSet::from([Right::Hosts]));
        let manifest = fixtures::manifest("net", &["network", "palette"], &[]);
        let review = inspect_bytes(
            &fixtures::unsigned(&manifest, fixtures::WASM),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert_eq!(review.default_grants(), BTreeSet::from([Right::Palette]));
        let installed = commit(
            &review,
            &BTreeSet::from([Right::Network, Right::Palette]),
            &data,
            1,
        )
        .unwrap();
        assert_eq!(installed.grants.rights, BTreeSet::from([Right::Palette]));
        // A grants file that names more than the manifest asks for grants only what it asks for.
        let text = "enabled = true\nrights = [\"palette\", \"pane.send\", \"network\"]\n";
        assert_eq!(
            parse_grants(text, &installed.manifest).rights,
            BTreeSet::from([Right::Palette])
        );
    }

    #[test]
    fn grants_read_back() {
        let manifest =
            manifest::parse(&fixtures::manifest("x", &["palette", "status"], &[])).unwrap();
        let grants = Grants {
            enabled: false,
            rights: BTreeSet::from([Right::Status]),
            installed: 42,
            ..Grants::default()
        };
        assert_eq!(parse_grants(&serialize_grants(&grants), &manifest), grants);
        assert_eq!(
            parse_grants("garbage\n[x]\nenabled = true", &manifest),
            Grants::default()
        );
    }

    const NET: &str = "api = 2\nname = \"net\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"d\"\nrights = [\"network\", \"status\"]\n\n[network]\nhosts = [\"a.example\", \"b.example:8443\"]\n";

    #[test]
    fn approved_servers_read_back_and_carry_the_network_right() {
        let manifest = manifest::parse(NET).unwrap();
        let hosts = BTreeSet::from(["b.example:8443".to_owned(), "evil.example".to_owned()]);
        // The right follows the servers: asked for or not.
        let mut grants = Grants {
            rights: BTreeSet::from([Right::Status]),
            hosts,
            ..Grants::default()
        };
        grants.limit_to(&manifest);
        assert_eq!(
            grants.rights,
            BTreeSet::from([Right::Network, Right::Status])
        );
        assert_eq!(grants.hosts, BTreeSet::from(["b.example:8443".to_owned()]));
        let mut grants = Grants {
            rights: BTreeSet::from([Right::Network, Right::Status]),
            ..Grants::default()
        };
        grants.limit_to(&manifest);
        assert_eq!(
            grants.rights,
            BTreeSet::from([Right::Status]),
            "no server, no network"
        );
        assert!(grants.hosts.is_empty());
        let grants = Grants {
            enabled: true,
            rights: BTreeSet::from([Right::Network]),
            hosts: BTreeSet::from(["a.example".to_owned()]),
            reads: BTreeSet::new(),
            installed: 7,
        };
        let text = serialize_grants(&grants);
        assert!(text.contains("\"a.example\""), "{text}");
        assert_eq!(parse_grants(&text, &manifest), grants);
        // A file that names a server the manifest does not (any more) grants nothing for it.
        let text = "enabled = true\nrights = [\"network\"]\nhosts = [\"evil.example\"]\n";
        assert_eq!(parse_grants(text, &manifest).rights, BTreeSet::new());
        // An API 1 plugin never gets the right, whatever the file says.
        let old = manifest::parse(&fixtures::manifest("old", &["network"], &[])).unwrap();
        let text = "enabled = true\nrights = [\"network\"]\nhosts = [\"a.example\"]\n";
        let read = parse_grants(text, &old);
        assert!(read.rights.is_empty() && read.hosts.is_empty());
        // Old files without servers write and read as before.
        assert!(!serialize_grants(&Grants::default()).contains("hosts"));
    }

    const HINT: &str = "api = 2\nname = \"hint\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"d\"\nrights = [\"channel.read\", \"status\"]\nreads = [\"feed.alarms\", \"feed.other\"]\n";

    #[test]
    fn approved_channels_read_back_and_carry_the_right_to_read() {
        let manifest = manifest::parse(HINT).unwrap();
        let mut grants = Grants {
            enabled: true,
            rights: BTreeSet::from([Right::Status]),
            reads: BTreeSet::from(["feed.alarms".to_owned(), "evil.data".to_owned()]),
            installed: 9,
            ..Grants::default()
        };
        grants.limit_to(&manifest);
        assert_eq!(grants.reads, BTreeSet::from(["feed.alarms".to_owned()]));
        assert_eq!(
            grants.rights,
            BTreeSet::from([Right::Status, Right::ChannelRead])
        );
        let text = serialize_grants(&grants);
        assert!(
            text.contains("reads = [") && text.contains("\"feed.alarms\""),
            "{text}"
        );
        assert_eq!(parse_grants(&text, &manifest), grants);
        // The right alone grants nothing; a channel the manifest does not read is dropped.
        let text = "enabled = true\nrights = [\"channel.read\"]\nreads = [\"evil.data\"]\n";
        assert!(parse_grants(text, &manifest).rights.is_empty());
        assert!(!serialize_grants(&Grants::default()).contains("reads"));
    }

    #[test]
    fn an_install_keeps_only_the_approved_servers() {
        let data = TempDir::missing("patina");
        let review = inspect_bytes(
            &fixtures::unsigned(NET, fixtures::WASM),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert_eq!(review.default_grants(), BTreeSet::from([Right::Status]));
        let installed = commit_with(
            &review,
            &BTreeSet::from([Right::Status]),
            &BTreeSet::from(["a.example".to_owned()]),
            &BTreeSet::new(),
            &data,
            1,
            || Ok(()),
        )
        .unwrap();
        assert!(installed.has(Right::Network));
        let (listed, _) = list(&data);
        assert_eq!(
            listed[0].grants.hosts,
            BTreeSet::from(["a.example".to_owned()])
        );
        assert!(listed[0].has(Right::Network));
    }

    #[test]
    fn trust_follows_the_remembered_key() {
        let data = TempDir::missing("patina");
        let first = inspect_bytes(
            &fixtures::signed(&fixtures::signature_a()),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert_eq!(
            first.trust,
            Trust::NewKey {
                key: fixtures::KEY_A.into()
            }
        );
        commit(&first, &BTreeSet::new(), &data, 1).unwrap();
        let again = inspect_bytes(
            &fixtures::signed(&fixtures::signature_a()),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert_eq!(
            again.trust,
            Trust::Known {
                key: fixtures::KEY_A.into()
            }
        );
        assert_eq!(again.installed_version.as_deref(), Some("1.0.0"));
        let changed = inspect_bytes(
            &fixtures::signed(&fixtures::signature_b()),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert!(matches!(changed.trust, Trust::Changed { .. }));
        let unsigned = inspect_bytes(
            &fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert_eq!(unsigned.trust, Trust::Unsigned { was_signed: true });
        // Installing with the new key replaces the remembered one.
        let installed = commit(&changed, &BTreeSet::new(), &data, 2).unwrap();
        assert_eq!(read_keys(&data).unwrap().get("demo"), Some(fixtures::KEY_B));
        assert!(load_wasm(&installed, &read_keys(&data).unwrap()).is_ok());
        // A key store that does not know the key any more refuses to load it.
        assert!(load_wasm(&installed, &KeyStore::default()).is_err());
    }

    #[test]
    fn another_key_than_the_installed_one_is_a_change_without_a_remembered_key() {
        let data = TempDir::missing("patina");
        install(&data, &fixtures::signed(&fixtures::signature_a()), &[]).unwrap();
        // The remembered keys are gone (deleted, or a store of another machine).
        fs::remove_file(keys_path(&data)).unwrap();
        let changed = inspect_bytes(
            &fixtures::signed(&fixtures::signature_b()),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert_eq!(
            changed.trust,
            Trust::Changed {
                old: fixtures::KEY_A.into(),
                new: fixtures::KEY_B.into()
            }
        );
        let same = inspect_bytes(
            &fixtures::signed(&fixtures::signature_a()),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert!(!same.trust.is_danger(), "{:?}", same.trust);
    }

    #[test]
    fn a_bad_signature_refuses_the_file() {
        let data = TempDir::missing("patina");
        let mixed = SignatureFiles {
            public_key: fixtures::PUB_A.into(),
            ..fixtures::signature_b()
        };
        assert!(inspect_bytes(&fixtures::signed(&mixed), Path::new("/x"), &data).is_err());
        assert!(!plugins_dir(&data).exists());
        // Version 1.0.1's manifest (and its signature) with version 1.0.0's module (and its):
        // every file verifies on its own with the same key, the pair does not.
        let v1 = fixtures::signature_a();
        let v2 = fixtures::signature_a2();
        let combined = archive::write(&[
            (archive::MANIFEST, fixtures::MANIFEST_V2.as_bytes()),
            (archive::WASM, fixtures::WASM),
            (archive::PUBLIC_KEY, fixtures::PUB_A.as_bytes()),
            (archive::MANIFEST_SIG, v2.manifest_sig.as_bytes()),
            (archive::WASM_SIG, v1.wasm_sig.as_bytes()),
        ]);
        assert!(inspect_bytes(&combined, Path::new("/x"), &data).is_err());
    }

    #[test]
    fn an_update_keeps_a_plugin_the_user_switched_off_off() {
        let data = TempDir::missing("patina");
        let v2 = fixtures::signature_a2();
        let update = archive::write(&[
            (archive::MANIFEST, fixtures::MANIFEST_V2.as_bytes()),
            (archive::WASM, fixtures::WASM_V2),
            (archive::PUBLIC_KEY, v2.public_key.as_bytes()),
            (archive::MANIFEST_SIG, v2.manifest_sig.as_bytes()),
            (archive::WASM_SIG, v2.wasm_sig.as_bytes()),
        ]);
        // A fresh install is on.
        let mut installed = install(
            &data,
            &fixtures::signed(&fixtures::signature_a()),
            &[Right::Hosts],
        )
        .unwrap();
        assert!(installed.grants.enabled);
        // Switched off, it stays off through an update with the same key ...
        installed.grants.enabled = false;
        save_grants(&installed).unwrap();
        let updated = install(&data, &update, &[Right::Hosts]).unwrap();
        assert_eq!(updated.manifest.version, "1.0.1");
        assert!(!updated.grants.enabled);
        assert!(!list(&data).0[0].grants.enabled, "as saved");
        // ... and through a replacement with another key that came with an import.
        let mut review = inspect_bytes(
            &fixtures::signed(&fixtures::signature_b()),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        review.origin = Origin::Import;
        assert!(
            !commit(&review, &BTreeSet::new(), &data, 3)
                .unwrap()
                .grants
                .enabled
        );
        // Switched on again, an update keeps it on.
        let mut on = list(&data).0.remove(0);
        on.grants.enabled = true;
        save_grants(&on).unwrap();
        assert!(install(&data, &update, &[]).unwrap().grants.enabled);
        // Removed and installed again: a fresh install, on.
        let mut off = list(&data).0.remove(0);
        off.grants.enabled = false;
        save_grants(&off).unwrap();
        remove(&data, "demo").unwrap();
        assert!(install(&data, &update, &[]).unwrap().grants.enabled);
    }

    #[test]
    fn an_unsigned_file_after_a_removed_signed_plugin_is_a_step_down() {
        let data = TempDir::missing("patina");
        install(&data, &fixtures::signed(&fixtures::signature_a()), &[]).unwrap();
        remove(&data, "demo").unwrap();
        let review = inspect_bytes(
            &fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert_eq!(review.trust, Trust::Unsigned { was_signed: true });
    }

    #[test]
    fn a_changed_file_on_disk_is_not_loaded() {
        let data = TempDir::missing("patina");
        let installed = install(&data, &fixtures::signed(&fixtures::signature_a()), &[]).unwrap();
        let wasm = installed.dir.join(archive::WASM);
        fs::write(&wasm, b"\0asm\x01\0\0\0\0").unwrap();
        assert!(load_wasm(&installed, &read_keys(&data).unwrap()).is_err());
    }

    #[test]
    fn an_upgrade_swaps_the_folder_and_leaves_nothing_behind() {
        let data = TempDir::missing("patina");
        install(
            &data,
            &fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM),
            &[Right::Hosts],
        )
        .unwrap();
        let newer = fixtures::MANIFEST.replace("1.0.0", "1.1.0");
        let installed = install(&data, &fixtures::unsigned(&newer, fixtures::WASM), &[]).unwrap();
        assert_eq!(installed.manifest.version, "1.1.0");
        let names: Vec<_> = fs::read_dir(plugins_dir(&data))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec!["demo".to_owned()]);
        assert!(!installed.dir.join(archive::PUBLIC_KEY).exists());
    }

    #[test]
    fn a_symlinked_plugins_folder_is_refused() {
        let data = TempDir::sub("patina");
        let elsewhere = TempDir::sub("elsewhere");
        std::os::unix::fs::symlink(elsewhere.path(), plugins_dir(&data)).unwrap();
        assert!(install(
            &data,
            &fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM),
            &[]
        )
        .is_err());
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
        let (listed, problems) = list(&data);
        assert!(listed.is_empty());
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn listing_skips_foreign_folders_and_cleans_leftovers() {
        let data = TempDir::missing("patina");
        install(
            &data,
            &fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM),
            &[],
        )
        .unwrap();
        let plugins = plugins_dir(&data);
        // No process can have this pid (above the kernel's limit of 2^22).
        fs::create_dir(plugins.join(".tmp-demo-99999999")).unwrap();
        fs::create_dir(plugins.join("Bad Name")).unwrap();
        fs::create_dir(plugins.join("empty")).unwrap();
        // A folder whose manifest names another plugin.
        fs::create_dir(plugins.join("other")).unwrap();
        fs::write(
            plugins.join("other").join(archive::MANIFEST),
            fixtures::MANIFEST,
        )
        .unwrap();
        let (listed, problems) = list(&data);
        assert_eq!(listed.len(), 1);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(!plugins.join(".tmp-demo-99999999").exists());
        // Without grants.toml a plugin is off and has no rights.
        fs::remove_file(listed[0].dir.join(GRANTS)).unwrap();
        let (listed, _) = list(&data);
        assert_eq!(listed[0].grants, Grants::default());
    }

    #[test]
    fn every_plugin_folder_counts_against_the_limit_and_none_is_dropped_silently() {
        let data = TempDir::missing("patina");
        install(
            &data,
            &fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM),
            &[],
        )
        .unwrap();
        let plugins = plugins_dir(&data);
        // Folders that cannot be read (no manifest, say from a newer Patina) still take a place.
        for n in 1..MAX_INSTALLED {
            fs::create_dir(plugins.join(format!("p{n:03}"))).unwrap();
        }
        let manifest = fixtures::manifest("zeta", &["palette"], &[]);
        let error =
            install(&data, &fixtures::unsigned(&manifest, fixtures::WASM), &[]).unwrap_err();
        assert!(error.contains(&MAX_INSTALLED.to_string()), "{error}");
        assert!(!plugins.join("zeta").exists());
        // More folders than the limit (made by hand): the ones left out are named.
        fs::create_dir(plugins.join("zz-last")).unwrap();
        let (_, problems) = list(&data);
        assert!(
            problems
                .iter()
                .any(|problem| problem.starts_with("zz-last: ")),
            "{problems:?}"
        );
    }

    #[test]
    fn remove_keeps_the_key() {
        let data = TempDir::missing("patina");
        let installed = install(&data, &fixtures::signed(&fixtures::signature_a()), &[]).unwrap();
        remove(&data, "demo").unwrap();
        assert!(!installed.dir.exists());
        assert_eq!(read_keys(&data).unwrap().get("demo"), Some(fixtures::KEY_A));
        assert!(remove(&data, "demo").is_ok(), "already gone");
        assert!(remove(&data, "../x").is_err());
        let again = inspect_bytes(
            &fixtures::signed(&fixtures::signature_b()),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        assert!(matches!(again.trust, Trust::Changed { .. }));
    }

    #[test]
    fn the_origin_reads_back_and_anything_odd_is_a_plugin_file() {
        for origin in [
            Origin::File,
            Origin::Import,
            Origin::Repo {
                id: "official".into(),
            },
            Origin::Repo {
                id: "team-2".into(),
            },
        ] {
            assert_eq!(Origin::parse(&origin.serialize()), origin);
        }
        for text in [
            "",
            "source = \"repo\"\n",
            "source = \"repo\"\nrepo = \"a b\"\n",
            "source = \"repo\"\nrepo = \"../x\"\n",
            "source = \"cloud\"\n",
            "source = 3\n",
            "[x]\nsource = \"import\"\n",
            "\u{0}source = \"import\"",
        ] {
            assert_eq!(Origin::parse(text), Origin::File, "{text:?}");
        }
        // The first value counts.
        assert_eq!(
            Origin::parse("source = \"import\"\nsource = \"repo\"\nrepo = \"x\"\n"),
            Origin::Import
        );
    }

    #[test]
    fn the_origin_is_written_at_install_and_never_read_through_a_link() {
        let data = TempDir::missing("patina");
        let mut review = inspect_bytes(
            &fixtures::signed(&fixtures::signature_a()),
            Path::new("/x.patina-plugin"),
            &data,
        )
        .unwrap();
        assert_eq!(
            review.origin,
            Origin::File,
            "a plugin file unless the caller says"
        );
        review.origin = Origin::Repo {
            id: "official".into(),
        };
        let installed = commit(&review, &BTreeSet::new(), &data, 100).unwrap();
        assert_eq!(installed.origin, review.origin);
        let path = installed.dir.join(ORIGIN);
        assert_eq!(mode(&path), 0o600);
        assert_eq!(list(&data).0[0].origin, review.origin);
        // Installed before Patina 0.12: no file, a plugin file.
        fs::remove_file(&path).unwrap();
        assert_eq!(list(&data).0[0].origin, Origin::File);
        // A link is never followed, a file too large is not read.
        let elsewhere = data.join("elsewhere.toml");
        fs::write(&elsewhere, Origin::Import.serialize()).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert_eq!(list(&data).0[0].origin, Origin::File);
        fs::remove_file(&path).unwrap();
        let mut big = Origin::Import.serialize();
        big += &"#".repeat(MAX_ORIGIN_FILE as usize);
        fs::write(&path, big).unwrap();
        assert_eq!(list(&data).0[0].origin, Origin::File);
    }

    #[test]
    fn saved_grants_are_read_by_the_next_listing() {
        let data = TempDir::missing("patina");
        let mut installed = install(
            &data,
            &fixtures::signed(&fixtures::signature_a()),
            &[Right::Hosts],
        )
        .unwrap();
        installed.grants.enabled = false;
        installed.grants.rights.clear();
        save_grants(&installed).unwrap();
        assert_eq!(mode(&installed.dir.join(GRANTS)), 0o600);
        let (listed, _) = list(&data);
        assert_eq!(listed[0].grants, installed.grants);
    }

    #[test]
    fn inspect_reads_a_file() {
        let data = TempDir::missing("patina");
        let dir = TempDir::new();
        let file = dir.join("demo.patina-plugin");
        fs::write(&file, fixtures::signed(&fixtures::signature_a())).unwrap();
        assert_eq!(inspect(&file, &data).unwrap().manifest.name, "demo");
        assert!(inspect(&dir.join("missing"), &data).is_err());
        assert!(inspect(dir.path(), &data).is_err(), "a folder is no file");
    }

    #[test]
    fn listing_leaves_the_staging_folders_of_this_process_alone() {
        let data = TempDir::missing("patina");
        install(
            &data,
            &fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM),
            &[],
        )
        .unwrap();
        let plugins = plugins_dir(&data);
        let pid = std::process::id();
        // An install and a removal running in this process (a reload lists meanwhile) ...
        let own_tmp = plugins.join(format!(".tmp-net-{pid}"));
        let own_old = plugins.join(format!(".old-demo-{pid}"));
        // ... and the leftover of a process that is gone (no pid is above 2^22).
        let dead = plugins.join(".tmp-net-99999999");
        for dir in [&own_tmp, &own_old, &dead] {
            fs::create_dir(dir).unwrap();
        }
        let (listed, problems) = list(&data);
        assert_eq!(listed.len(), 1);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(own_tmp.exists() && own_old.exists());
        assert!(!dead.exists());
    }

    #[test]
    fn listing_leaves_the_staging_folders_of_other_running_processes_alone() {
        let data = TempDir::missing("patina");
        install(
            &data,
            &fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM),
            &[],
        )
        .unwrap();
        let plugins = plugins_dir(&data);
        // Another Patina process (`--new-instance`) installing or removing a plugin: the
        // parent of the test runs, and so does pid 1 (of another user unless the test is root).
        let parent = plugins.join(format!(".tmp-net-{}", std::os::unix::process::parent_id()));
        let init = plugins.join(".old-demo-1");
        // Not a pid: left over from something else, removed.
        let odd = [".tmp-net-x", ".old-demo-0", ".tmp-net-12x", ".tmp-"].map(|n| plugins.join(n));
        for dir in [&parent, &init].into_iter().chain(&odd) {
            fs::create_dir(dir).unwrap();
        }
        let (listed, problems) = list(&data);
        assert_eq!(listed.len(), 1);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(parent.exists() && init.exists());
        for dir in &odd {
            assert!(!dir.exists(), "{}", dir.display());
        }
        assert!(staging_owner_alive(&format!(
            ".tmp-x-{}",
            std::process::id()
        )));
        assert!(!staging_owner_alive(".tmp-x-99999999"));
    }

    #[test]
    fn the_grants_of_a_removed_plugin_are_not_saved() {
        let data = TempDir::missing("patina");
        let installed = install(
            &data,
            &fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM),
            &[Right::Hosts],
        )
        .unwrap();
        remove(&data, "demo").unwrap();
        let error = save_grants(&installed).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(!installed.dir.exists(), "the folder is not made again");
        let (listed, problems) = list(&data);
        assert!(listed.is_empty());
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn a_key_that_cannot_be_remembered_installs_nothing() {
        let data = TempDir::missing("patina");
        let review = inspect_bytes(
            &fixtures::signed(&fixtures::signature_a()),
            Path::new("/x"),
            &data,
        )
        .unwrap();
        // The key store cannot be written: a folder in its place.
        let keys = keys_path(&data);
        fs::create_dir_all(&keys).unwrap();
        fs::write(keys.join("x"), b"x").unwrap();
        assert!(commit(&review, &BTreeSet::new(), &data, 1).is_err());
        assert_eq!(fs::read_dir(plugins_dir(&data)).unwrap().count(), 0);
        let (listed, problems) = list(&data);
        assert!(listed.is_empty());
        assert!(problems.is_empty(), "{problems:?}");
        // Once it can be written, the install goes through and loads.
        fs::remove_dir_all(&keys).unwrap();
        let installed = commit(&review, &BTreeSet::new(), &data, 2).unwrap();
        assert_eq!(read_keys(&data).unwrap().get("demo"), Some(fixtures::KEY_A));
        assert!(load_wasm(&installed, &read_keys(&data).unwrap()).is_ok());
    }

    #[test]
    fn the_policy_refuses_plugins_at_review_and_install() {
        use crate::policy::{self, AllowedPlugin, PluginAccess, Policy};
        let listed = |key: &str| Policy {
            plugins: PluginAccess::Listed(vec![AllowedPlugin {
                name: None,
                key: Some(key.to_owned()),
            }]),
            ..Policy::unrestricted()
        };
        let data = TempDir::missing("patina");
        let signed_a = fixtures::signed(&fixtures::signature_a());
        let unsigned = fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM);
        let source = Path::new("/x.patina-plugin");
        // A review made while the policy allowed the plugin.
        let review = inspect_bytes(&signed_a, source, &data).unwrap();

        policy::set_policy_for_test(Policy {
            plugins: PluginAccess::Off,
            ..Policy::unrestricted()
        });
        assert_eq!(
            inspect_bytes(&signed_a, source, &data).unwrap_err(),
            "The system policy does not allow plugins."
        );
        policy::set_policy_for_test(listed(fixtures::KEY_B));
        assert!(inspect_bytes(&signed_a, source, &data).is_err());
        assert!(inspect_bytes(&unsigned, source, &data).is_err());
        // The install itself refuses too, and writes nothing.
        assert!(commit(&review, &BTreeSet::new(), &data, 1).is_err());
        assert!(fs::symlink_metadata(plugins_dir(&data).join("demo")).is_err());

        policy::set_policy_for_test(listed(fixtures::KEY_A));
        assert!(inspect_bytes(&unsigned, source, &data).is_err());
        let review = inspect_bytes(&signed_a, source, &data).unwrap();
        assert!(commit(&review, &BTreeSet::new(), &data, 1).is_ok());
    }
}
