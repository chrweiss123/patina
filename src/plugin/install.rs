// SPDX-License-Identifier: GPL-3.0-or-later
//! Installed plugins of API 7 in the data folder.
//!
//! ```text
//! <data>/plugins/<id>/         the package as it was verified: plugin.toml, the component or
//!                              scripts, l10n/, HASHES, plugin.pub and plugin.sig (mode 700/600)
//! <data>/plugin-consent/<id>.toml   what the user granted: kept apart from the package
//! <data>/plugin-keys.toml      the signing key (fingerprint) remembered per plugin
//! ```
//!
//! The package folder is only ever replaced as a whole (a fresh hidden folder, two renames), so
//! a plugin is the old version or the new one. Consent is a file of its own: an update swaps the
//! package and leaves the user's choices alone, and a plugin cannot widen them by shipping a new
//! file. Every listing verifies the folder again (hashes, signature) and compares the signer
//! with the remembered key, so a file changed on disk keeps the plugin from loading.
//!
//! **Consent on an update.** The consent record notes which rights and network targets were
//! asked for when the user decided. An update that asks for nothing outside that keeps the
//! granted rights (those it still asks for); one that asks for a right or target that was not
//! asked before needs the user's answer again ([`Need::Again`]). A package that is unsigned or
//! signed with another key than the installed version keeps nothing: every right is decided
//! again ([`Need::Fresh`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::archive::{self, ArchiveError, Package};
use super::manifest::{self, Manifest};
#[cfg(test)]
use super::sign;
use super::trust::{self, KeyStore, Trust};

pub const CONSENT_DIR: &str = "plugin-consent";
const MAX_CONSENT_FILE: u64 = 64 << 10;
/// At most this many plugins are installed (and listed), as in 2.x.
pub use super::MAX_INSTALLED;

pub fn plugins_dir(data_dir: &Path) -> PathBuf {
    super::plugins_dir(data_dir)
}

pub fn consent_path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join(CONSENT_DIR).join(format!("{id}.toml"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    Archive(String),
    /// The system policy does not allow the plugin.
    Policy(String),
    /// A changed or missing signature that the caller did not accept.
    Danger,
    /// Rights or targets handed to `commit` that the manifest does not ask for.
    NotAsked(String),
    /// An update needs the user's answer for what is new (`commit` got none).
    ConsentNeeded,
    TooMany,
    Io(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Archive(e) | InstallError::Policy(e) | InstallError::Io(e) => write!(f, "{e}"),
            InstallError::Danger => write!(f, "the package is unsigned or signed with another key than before; it is installed only when the user accepts that"),
            InstallError::NotAsked(what) => write!(f, "{what} is not asked for in plugin.toml"),
            InstallError::ConsentNeeded => write!(f, "this update asks for something new; the user has to decide first"),
            InstallError::TooMany => write!(f, "at most {MAX_INSTALLED} plugins can be installed"),
        }
    }
}

impl std::error::Error for InstallError {}

impl From<io::Error> for InstallError {
    fn from(e: io::Error) -> Self {
        InstallError::Io(e.to_string())
    }
}

// ---------------------------------------------------------------------------
// Consent
// ---------------------------------------------------------------------------

/// What the user decided about a plugin.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Consent {
    /// Switched on. A plugin without a consent file is off.
    pub enabled: bool,
    /// The version the user decided for (for display).
    pub version: String,
    /// The rights the manifest asked for at that time, and the network targets it declared.
    pub asked: BTreeSet<String>,
    pub asked_targets: BTreeSet<String>,
    /// The rights the user granted, and the targets (`name=host`) they approved.
    pub granted: BTreeSet<String>,
    pub targets: BTreeSet<String>,
    /// The Patina commands (`[commands] patina`) the manifest named when the user decided: a
    /// longer list in an update is a new question, like a new right.
    #[serde(default)]
    pub commands: BTreeSet<String>,
    /// Unix seconds.
    pub installed: u64,
}

impl Consent {
    /// Narrows the choices to what `m` asks: a right the manifest does not ask for is not
    /// granted, targets follow `net.fetch`.
    pub fn limit_to(&mut self, m: &Manifest) {
        let asked: BTreeSet<String> = m.rights.iter().map(|r| r.id.clone()).collect();
        let targets = target_ids(m);
        self.granted.retain(|r| asked.contains(r));
        self.targets.retain(|t| targets.contains(t));
        if !self.granted.contains("net.fetch") {
            self.targets.clear();
        }
        self.asked = asked;
        self.asked_targets = targets;
        self.commands = m.patina_commands.iter().cloned().collect();
    }

    #[cfg(test)]
    pub fn grants(&self, right: &str) -> bool {
        self.enabled && self.granted.contains(right)
    }
}

fn target_ids(m: &Manifest) -> BTreeSet<String> {
    m.consent_targets().into_iter().collect()
}

fn asked_ids(m: &Manifest) -> BTreeSet<String> {
    m.rights.iter().map(|r| r.id.clone()).collect()
}

/// What `m` asks that the user did not decide about before.
pub fn added_by(consent: &Consent, m: &Manifest) -> (Vec<String>, Vec<String>) {
    let mut rights: Vec<String> = asked_ids(m).difference(&consent.asked).cloned().collect();
    // A Patina command the user never saw on the plugin's list: the right is asked again.
    if m.patina_commands
        .iter()
        .any(|c| !consent.commands.contains(c))
        && !rights.iter().any(|r| r == "commands.patina")
    {
        rights.push("commands.patina".to_owned());
    }
    (
        rights,
        target_ids(m)
            .difference(&consent.asked_targets)
            .cloned()
            .collect(),
    )
}

/// Reads a consent record; a missing or broken one is "nothing granted, off".
pub fn read_consent(data_dir: &Path, id: &str) -> Consent {
    crate::config::read_bounded(&consent_path(data_dir, id), MAX_CONSENT_FILE)
        .ok()
        .flatten()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn write_consent(data_dir: &Path, id: &str, consent: &Consent) -> io::Result<()> {
    let text = format!(
        "# What the user decided about this plugin (Patina). Rights not asked for by the plugin are ignored.\n{}",
        toml::to_string(consent).map_err(io::Error::other)?
    );
    crate::config::write_atomic(&consent_path(data_dir, id), |f| {
        std::io::Write::write_all(f, text.as_bytes())
    })
}

// ---------------------------------------------------------------------------
// Keys (trust on first use)
// ---------------------------------------------------------------------------

pub fn read_keys(data_dir: &Path) -> io::Result<KeyStore> {
    Ok(
        crate::config::read_bounded(&super::keys_path(data_dir), trust::MAX_KEYS_FILE)?
            .map(|text| trust::parse(&text))
            .unwrap_or_default(),
    )
}

// ---------------------------------------------------------------------------
// The folder on disk
// ---------------------------------------------------------------------------

fn write_keys(data_dir: &Path, keys: &KeyStore) -> io::Result<()> {
    let path = super::keys_path(data_dir);
    crate::formats::backup_before_rewrite(
        &path,
        crate::formats::Kind::PluginKeys,
        trust::MAX_KEYS_FILE,
    )?;
    crate::config::write_atomic(&path, |file| {
        io::Write::write_all(file, trust::serialize(keys).as_bytes())
    })
}

fn sync_dir(dir: &Path) {
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
}

/// Removes a leftover entry: a link or file is unlinked, a folder removed with its content.
fn remove_entry(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Puts the folder `tmp` in place of `plugins/<name>`; an old version is moved away first and
/// removed afterwards (back in place if the second rename fails).
fn swap(plugins: &Path, name: &str, tmp: &Path) -> io::Result<()> {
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

/// The names of the plugin folders in `plugins` (readable or not), without staging folders.
fn folder_names(plugins: &Path) -> Vec<String> {
    fs::read_dir(plugins)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| !name.starts_with('.') && manifest::valid_plugin_id(name))
                .collect()
        })
        .unwrap_or_default()
}

/// True if the process whose pid ends the staging folder `name` (`.tmp-<plugin>-<pid>`,
/// `.old-<plugin>-<pid>`) still runs: an install or removal of another Patina process on the same
/// plugins folder (`--new-instance`) may still be going on, so the folder is left alone. A pid
/// taken over by another program only keeps the folder until that program ends.
fn staging_owner_alive(name: &str) -> bool {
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

// ---------------------------------------------------------------------------
// Review and install
// ---------------------------------------------------------------------------

/// What the user has to decide for a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Need {
    /// A new plugin: every right is the user's choice.
    Fresh,
    /// An update that asks for nothing new: the granted rights stay.
    Keep,
    /// An update that asks for something new.
    Again {
        rights: Vec<String>,
        targets: Vec<String>,
    },
}

/// A package read and checked, waiting for the user's decision.
#[derive(Clone, Debug)]
pub struct Review {
    pub package: Package,
    /// How the signer relates to the key remembered for the plugin (a fingerprint).
    pub trust: Trust,
    pub installed_version: Option<String>,
    pub need: Need,
    /// The consent of the installed version (the defaults of an update).
    pub previous: Option<Consent>,
}

impl Review {
    /// An unsigned package or a changed signing key: the install needs an explicit "yes".
    pub fn danger(&self) -> bool {
        self.trust.is_danger()
    }
}

/// Reads and checks a package file for the install review.
pub fn inspect(bytes: &[u8], data_dir: &Path) -> Result<Review, InstallError> {
    let package = archive::open(bytes).map_err(|e| InstallError::Archive(e.to_string()))?;
    let id = package.manifest.id.clone();
    let mut keys = read_keys(data_dir)?;
    let existing = read_one(data_dir, &id, &keys).ok();
    // Without a remembered key the installed version's signer is the one a new file must match.
    if let Some(key) = existing.as_ref().and_then(|i| i.package.signer.as_deref()) {
        if keys.get(&id).is_none() {
            keys.set(&id, key, 0);
        }
    }
    let trust = trust::assess(
        &keys,
        &id,
        package.signer.as_deref(),
        existing
            .as_ref()
            .is_some_and(|i| i.package.signer.is_some()),
    );
    // The system policy may refuse the plugin: the review never opens for it.
    crate::policy::current()
        .check_plugin(&id, trust.key())
        .map_err(InstallError::Policy)?;
    let previous = existing.as_ref().map(|i| i.consent.clone());
    // A package that is unsigned or signed with another key than the installed one is not the
    // same author's update: it inherits nothing the user granted.
    let need = match &previous {
        None => Need::Fresh,
        Some(_) if trust.is_danger() => Need::Fresh,
        Some(c) => match added_by(c, &package.manifest) {
            (r, t) if r.is_empty() && t.is_empty() => Need::Keep,
            (rights, targets) => Need::Again { rights, targets },
        },
    };
    Ok(Review {
        trust,
        installed_version: existing.map(|i| i.package.manifest.version),
        need,
        previous,
        package,
    })
}

/// An installed plugin as found on disk, verified.
#[derive(Clone, Debug)]
pub struct Installed {
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "only the tests of the folder read it")
    )]
    pub dir: PathBuf,
    pub package: Package,
    pub consent: Consent,
}

impl Installed {
    pub fn id(&self) -> &str {
        &self.package.manifest.id
    }

    /// Running: switched on and the package verified.
    pub fn enabled(&self) -> bool {
        self.consent.enabled
    }
}

/// Installs the reviewed package. `granted` and `targets` are the user's answer (`None`: keep
/// the previous choices, only for [`Need::Keep`]); `accept_danger` is their "yes" to an unsigned
/// package or a changed key. A new plugin is switched on; an update keeps the switch.
pub fn commit(
    review: &Review,
    granted: Option<&BTreeSet<String>>,
    targets: Option<&BTreeSet<String>>,
    accept_danger: bool,
    data_dir: &Path,
    now: u64,
) -> Result<Installed, InstallError> {
    let m = &review.package.manifest;
    let id = m.id.as_str();
    if review.danger() && !accept_danger {
        return Err(InstallError::Danger);
    }
    // The final gate before anything is written (the policy holds since the review was made).
    crate::policy::current()
        .check_plugin(id, review.trust.key())
        .map_err(InstallError::Policy)?;
    let mut consent = match (&review.need, granted) {
        (Need::Keep, None) => {
            let mut c = review.previous.clone().unwrap_or_default();
            c.version = m.version.clone();
            c
        }
        (Need::Again { .. }, None) | (Need::Fresh, None) => {
            return Err(InstallError::ConsentNeeded)
        }
        (need, Some(granted)) => {
            let asked = asked_ids(m);
            if let Some(r) = granted.iter().find(|r| !asked.contains(*r)) {
                return Err(InstallError::NotAsked(format!("the right \"{r}\"")));
            }
            let declared = target_ids(m);
            let approved = targets.cloned().unwrap_or_default();
            if let Some(t) = approved.iter().find(|t| !declared.contains(*t)) {
                return Err(InstallError::NotAsked(format!(
                    "the network target \"{t}\""
                )));
            }
            Consent {
                enabled: match (need, &review.previous) {
                    (Need::Fresh, _) | (_, None) => true,
                    (_, Some(p)) => p.enabled,
                },
                version: m.version.clone(),
                granted: granted.clone(),
                targets: approved,
                installed: now,
                ..Consent::default()
            }
        }
    };
    consent.limit_to(m);
    if review.previous.is_none() {
        consent.installed = now;
    }

    let io_error = |e: io::Error| InstallError::Io(e.to_string());
    let plugins = plugins_dir(data_dir);
    crate::logging::make_state_dir(data_dir).map_err(io_error)?;
    crate::logging::make_state_dir(&plugins).map_err(io_error)?;
    let target = plugins.join(id);
    if review.installed_version.is_none()
        && fs::symlink_metadata(&target).is_err()
        && folder_names(&plugins).len() >= MAX_INSTALLED
    {
        return Err(InstallError::TooMany);
    }
    // Nothing of this id is installed: what an earlier plugin of the name left (its store and
    // setting values, when its folder was deleted outside Patina) is not for the new one.
    if fs::symlink_metadata(&target).is_err() {
        super::store::remove(data_dir, id).map_err(io_error)?;
        super::values::remove(data_dir, id).map_err(io_error)?;
    }
    let tmp = plugins.join(format!(".tmp-{id}-{}", std::process::id()));
    remove_entry(&tmp).map_err(io_error)?;
    fs::DirBuilder::new()
        .mode_700()
        .create(&tmp)
        .map_err(io_error)?;
    let mut keys_before: Option<KeyStore> = None;
    let written = (|| -> io::Result<()> {
        write_package(&tmp, &review.package)?;
        sync_dir(&tmp);
        // The key is remembered before the files go in place: a plugin in place whose key was
        // never remembered would be refused at every load.
        if let Some(key) = review.trust.key() {
            let read = read_keys(data_dir);
            let mut keys = read.as_ref().cloned().unwrap_or_default();
            if keys.get(id) != Some(key) {
                keys.set(id, key, now);
                write_keys(data_dir, &keys)?;
                keys_before = read.ok();
            }
        }
        swap(&plugins, id, &tmp)
    })();
    if let Err(e) = written {
        let _ = remove_entry(&tmp);
        // A key remembered for files that did not go in place is forgotten again.
        if let Some(keys) = keys_before {
            let _ = write_keys(data_dir, &keys);
        }
        return Err(io_error(e));
    }
    // If this fails the plugin is installed without consent: off, nothing granted.
    write_consent(data_dir, id, &consent).map_err(io_error)?;
    Ok(Installed {
        dir: target,
        package: review.package.clone(),
        consent,
    })
}

/// The keyring slots of the secret settings of a package that its install must clear first:
/// those of a package nobody vouches for (unsigned, or another key than before: the saved token
/// is bound to the plugin's key, and every unsigned plugin has the same one), whenever it
/// decides every right again.
pub fn token_slots_to_forget(review: &Review) -> Vec<String> {
    if (review.package.signer.is_some() && !review.danger()) || !matches!(review.need, Need::Fresh)
    {
        return Vec::new();
    }
    let m = &review.package.manifest;
    m.settings
        .iter()
        .flat_map(|s| &s.items)
        .filter(|i| super::values::is_secret(i))
        .map(|i| super::secret::slot(&m.id, Some(&i.key)))
        .collect()
}

/// A directory builder with mode 700 (the folders of the data directory).
trait Mode700 {
    fn mode_700(&mut self) -> &mut Self;
}

impl Mode700 for fs::DirBuilder {
    fn mode_700(&mut self) -> &mut Self {
        std::os::unix::fs::DirBuilderExt::mode(self, 0o700)
    }
}

fn write_package(dir: &Path, p: &Package) -> io::Result<()> {
    for (name, data) in package_members(p) {
        let path = dir.join(name);
        if let Some(parent) = path.parent().filter(|parent| *parent != dir) {
            if !parent.exists() {
                fs::DirBuilder::new().mode_700().create(parent)?;
            }
        }
        crate::config::write_new(&path, data)?;
    }
    Ok(())
}

/// The members of a package as the files of its folder.
fn package_members(p: &Package) -> Vec<(&str, &[u8])> {
    let mut m: BTreeMap<&str, &[u8]> = BTreeMap::new();
    m.insert(super::MANIFEST, p.manifest_text.as_bytes());
    m.insert(archive::HASHES, p.hashes.as_bytes());
    for (n, d) in &p.files {
        m.insert(n, d);
    }
    if let Some((k, s)) = &p.signature {
        m.insert(archive::PUBLIC_KEY, k.as_bytes());
        m.insert(archive::SIGNATURE, s.as_bytes());
    }
    m.into_iter().collect()
}

// ---------------------------------------------------------------------------
// Reading what is installed
// ---------------------------------------------------------------------------

/// A regular file (never a link) of at most `max` bytes.
fn read_member(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.file_type().is_file() {
        return Err("not a regular file".to_owned());
    }
    let bytes = crate::config::read_capped_to(path, max as u64).map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err("too large".to_owned());
    }
    Ok(bytes)
}

/// The files of a plugin folder: its own files and `l10n/`, nothing else.
fn folder_files(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    let mut walk = vec![(dir.to_path_buf(), String::new())];
    while let Some((path, prefix)) = walk.pop() {
        for entry in fs::read_dir(&path).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "a file name that is not text".to_owned())?;
            let rel = format!("{prefix}{name}");
            let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
            if meta.is_dir() && rel == "l10n" {
                walk.push((entry.path(), "l10n/".to_owned()));
            } else if meta.file_type().is_file() {
                let max =
                    archive::member_limit(&rel).ok_or_else(|| format!("unexpected file {rel}"))?;
                out.push((
                    rel.clone(),
                    read_member(&entry.path(), max).map_err(|e| format!("{rel}: {e}"))?,
                ));
            } else {
                return Err(format!("{rel} is not a plain file"));
            }
            if out.len() > archive::MAX_MEMBERS {
                return Err("too many files".to_owned());
            }
        }
    }
    Ok(out)
}

/// Reads the folder `dir` of plugin `id`, verifies it again and compares the signer with the
/// remembered key.
fn read_one(data_dir: &Path, id: &str, keys: &KeyStore) -> Result<Installed, String> {
    let dir = plugins_dir(data_dir).join(id);
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err("not a folder".to_owned()),
        Err(e) => return Err(e.to_string()),
    }
    let files = folder_files(&dir)?;
    let members: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice()))
        .collect();
    let package = archive::assemble(&members).map_err(|e: ArchiveError| e.to_string())?;
    if package.manifest.id != id {
        return Err("the folder name does not match the plugin's id".to_owned());
    }
    if let Some(signer) = &package.signer {
        if keys.get(id) != Some(signer.as_str()) {
            return Err("the plugin's signing key is not the remembered one".to_owned());
        }
    }
    let mut consent = read_consent(data_dir, id);
    consent.limit_to(&package.manifest);
    Ok(Installed {
        dir,
        package,
        consent,
    })
}

/// The installed plugins (at most `MAX_INSTALLED`, by id) and a short problem text for each folder
/// that could not be used. Leftovers of an interrupted install are removed.
pub fn list(data_dir: &Path) -> (Vec<Installed>, Vec<String>) {
    let plugins = plugins_dir(data_dir);
    let mut problems = Vec::new();
    match fs::symlink_metadata(&plugins) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            problems.push(
                "the plugins folder is not a folder (a link?); no plugins are loaded".to_owned(),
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
        if !manifest::valid_plugin_id(&name) || raw.to_str().is_none() {
            problems.push(format!(
                "{}: not a plugin folder",
                crate::hosts::printable(&name)
            ));
            continue;
        }
        names.push(name);
    }
    names.sort();
    if names.len() > MAX_INSTALLED {
        problems.extend(
            names
                .drain(MAX_INSTALLED..)
                .map(|n| format!("{n}: at most {MAX_INSTALLED} plugins can be installed")),
        );
    }
    let keys = read_keys(data_dir).unwrap_or_default();
    let mut installed = Vec::new();
    for name in names {
        match read_one(data_dir, &name, &keys) {
            Ok(p) => installed.push(p),
            Err(e) => problems.push(format!("{name}: {e}")),
        }
    }
    (installed, problems)
}

/// The installed plugin `id`, verified.
pub fn load(data_dir: &Path, id: &str) -> Result<Installed, String> {
    if !manifest::valid_plugin_id(id) {
        return Err("not a plugin id".to_owned());
    }
    let keys = read_keys(data_dir).map_err(|e| e.to_string())?;
    read_one(data_dir, id, &keys)
}

/// Switches a plugin on or off. A plugin without a consent file stays off.
pub fn set_enabled(data_dir: &Path, id: &str, on: bool) -> Result<(), String> {
    let installed = load(data_dir, id)?;
    let mut consent = installed.consent;
    consent.enabled = on;
    write_consent(data_dir, id, &consent).map_err(|e| e.to_string())
}

/// Stores the user's new choices for an installed plugin (what they set on its page).
pub fn set_consent(
    data_dir: &Path,
    id: &str,
    granted: &BTreeSet<String>,
    targets: &BTreeSet<String>,
) -> Result<Consent, InstallError> {
    let installed = load(data_dir, id).map_err(InstallError::Io)?;
    let asked = asked_ids(&installed.package.manifest);
    if let Some(r) = granted.iter().find(|r| !asked.contains(*r)) {
        return Err(InstallError::NotAsked(format!("the right \"{r}\"")));
    }
    let mut consent = Consent {
        granted: granted.clone(),
        targets: targets.clone(),
        ..installed.consent
    };
    consent.limit_to(&installed.package.manifest);
    write_consent(data_dir, id, &consent)?;
    Ok(consent)
}

/// Removes the folder of an installed plugin (gone at once with one rename, cleaned up after).
fn remove_folder(data_dir: &Path, id: &str) -> io::Result<()> {
    let plugins = plugins_dir(data_dir);
    let target = plugins.join(id);
    match fs::symlink_metadata(&target) {
        Ok(meta) if meta.is_dir() => {
            let old = plugins.join(format!(".old-{id}-{}", std::process::id()));
            remove_entry(&old)?;
            fs::rename(&target, &old)?;
            fs::remove_dir_all(&old)
        }
        Ok(_) => fs::remove_file(&target),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Removes an installed plugin and its consent. Its remembered key stays (a later install with
/// another key is still called out).
pub fn remove(data_dir: &Path, id: &str) -> io::Result<()> {
    if !manifest::valid_plugin_id(id) {
        return Err(io::Error::other("invalid plugin id"));
    }
    remove_folder(data_dir, id)?;
    match fs::remove_file(consent_path(data_dir, id)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests;
