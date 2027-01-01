// SPDX-License-Identifier: GPL-3.0-or-later
//! Self-update via GitHub releases.
//!
//! Besides the plugin requests to servers the user approved (`plugin_net`),
//! this is the only place in the program that touches the network:
//! HTTPS (rustls), only this repo's release API and its download URLs,
//! with a timeout and no telemetry. Only packages carrying a valid minisign
//! signature from the built-in key are installed.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use iced::futures::SinkExt;
use iced::futures::Stream;
use iced::Subscription;
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::i18n::{fill, tr};
use crate::update_log::{self, Step};

/// URL of the latest-release query.
const API_URL: &str = "https://api.github.com/repos/chrweiss123/patina/releases/latest";
/// Packages are only downloaded from here.
const DOWNLOAD_PREFIX: &str = "https://github.com/chrweiss123/patina/releases/download/";
/// Release page URL for manual updates.
pub const RELEASES_URL: &str = "https://github.com/chrweiss123/patina/releases";
/// The built-in public key.
const PUBLIC_KEY: &str = include_str!("../assets/minisign.pub");

/// Limits for the release query and the signatures: small responses, one
/// budget for the whole exchange.
const QUERY_TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(30),
    read: Duration::from_secs(30),
    total: Duration::from_secs(30),
};
/// Limits for the package download: several megabytes may take a while on a
/// slow line. Connecting and every single read must still make progress; the
/// total only stops a download that never ends.
const DOWNLOAD_TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(30),
    read: Duration::from_secs(30),
    total: Duration::from_secs(15 * 60),
};
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the checker looks whether [`CHECK_INTERVAL`] has passed: a sleep of a whole day
/// would not count the time the computer was suspended.
const CHECK_POLL: Duration = Duration::from_secs(5 * 60);
/// Delay before the first check so startup is not slowed down.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(10);
const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 4 * 1024;
const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;

/// How this installation is updated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallKind {
    Deb,
    Rpm,
    /// Path of the AppImage file.
    AppImage(PathBuf),
    /// Arch Linux, the package `patina` of the release: updated with `pkexec pacman -U`.
    Pacman,
    /// Arch Linux, another package (the AUR's `patina-bin`): updates go through the AUR helper.
    Arch,
    /// Tarball or unknown: hint only.
    Manual,
    /// The Patina package repository is set up for the package manager, which updates Patina
    /// from there: hint only.
    Repo(RepoTool),
    /// The system policy says the administrator installs updates (`mode = "notice"`): hint only.
    Managed,
}

impl InstallKind {
    /// How the update log and the problem report name it (English, no path).
    pub fn label(&self) -> &'static str {
        match self {
            InstallKind::Deb => "deb package",
            InstallKind::Rpm => "rpm package",
            InstallKind::AppImage(_) => "AppImage",
            InstallKind::Pacman => "pacman package",
            InstallKind::Arch => "AUR package",
            InstallKind::Manual => "tarball or unknown",
            InstallKind::Repo(RepoTool::Apt) => "Patina repository (apt)",
            InstallKind::Repo(RepoTool::Dnf) => "Patina repository (dnf)",
            InstallKind::Repo(RepoTool::Pacman) => "Patina repository (pacman)",
            InstallKind::Managed => "managed by the administrator",
        }
    }

    /// The command that updates Patina where a package manager does it (the Updates card shows
    /// it with a copy button); `None` where Patina updates itself or only a hint helps.
    pub fn update_command(&self) -> Option<&'static str> {
        match self {
            InstallKind::Repo(RepoTool::Apt) => Some("sudo apt update && sudo apt install patina"),
            InstallKind::Repo(RepoTool::Dnf) => Some("sudo dnf upgrade patina"),
            InstallKind::Repo(RepoTool::Pacman) => Some("sudo pacman -Syu patina"),
            // The AUR helper varies; yay is the common one.
            InstallKind::Arch => Some("yay -Syu patina-bin"),
            InstallKind::Deb
            | InstallKind::Rpm
            | InstallKind::AppImage(_)
            | InstallKind::Pacman
            | InstallKind::Manual
            | InstallKind::Managed => None,
        }
    }
}

/// The package manager that updates Patina from the Patina package repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoTool {
    Apt,
    Dnf,
    Pacman,
}

/// A package together with its signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub signature_url: String,
    /// The size the release names, if any (for the card; the download counts what comes).
    pub size: Option<u64>,
}

/// A newer version that is available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Available {
    /// Release tag, e.g. `v0.2.1`.
    pub tag: String,
    /// Version number without the `v`.
    pub version: String,
    pub kind: InstallKind,
    /// Only present for Deb, Rpm, Pacman and AppImage.
    pub asset: Option<Asset>,
}

impl Available {
    /// Can Patina apply this update itself?
    pub fn installable(&self) -> bool {
        self.asset.is_some()
    }

    /// Hint text for install kinds without self-update (the command, if any, is shown beside
    /// it: [`InstallKind::update_command`]).
    pub fn manual_hint(&self) -> String {
        match self.kind {
            InstallKind::Arch => {
                tr("Installed from the AUR: update it with your AUR helper.").to_owned()
            }
            InstallKind::Repo(_) => tr(
                "Installed from the Patina package repository: update it with your package manager.",
            )
            .to_owned(),
            InstallKind::Managed => {
                tr("Your administrator installs updates of Patina (system policy).").to_owned()
            }
            _ => fill(
                tr("Download the new package from {url}"),
                &[("url", RELEASES_URL)],
            ),
        }
    }
}

/// Is the update check active? Off in debug builds, with `PATINA_NO_UPDATE=1` and when the
/// system policy says `mode = "off"`.
pub fn enabled() -> bool {
    enabled_with(
        cfg!(debug_assertions),
        std::env::var("PATINA_NO_UPDATE").ok().as_deref(),
        crate::policy::current(),
    )
}

/// [`enabled`] for a build (`debug`), the value of `PATINA_NO_UPDATE` and a policy.
fn enabled_with(debug: bool, no_update: Option<&str>, policy: &crate::policy::Policy) -> bool {
    !debug && no_update != Some("1") && policy.allows("updates.check", None)
}

/// Checks for a newer version at startup and every 24 hours after that (by the wall clock too,
/// see `clock::period_passed`: a laptop that sleeps at night checks once a calendar day).
pub fn subscription() -> Subscription<Available> {
    if enabled() {
        Subscription::run(checker)
    } else {
        Subscription::none()
    }
}

fn checker() -> impl Stream<Item = Available> {
    iced::stream::channel(1, async |mut out| {
        sleep(FIRST_CHECK_DELAY).await;
        loop {
            // Errors (no network, rate limit reached, …) are silent: next attempt in 24 h.
            if let Ok(Ok(Some(available))) = blocking(check).await {
                let _ = out.send(available).await;
            }
            let (checked, checked_secs) = (std::time::Instant::now(), crate::clock::now_secs());
            while !crate::clock::period_passed(
                CHECK_INTERVAL,
                checked.elapsed(),
                checked_secs,
                crate::clock::now_secs(),
            ) {
                sleep(CHECK_POLL).await;
            }
        }
    })
}

/// Runs blocking code on its own thread without occupying the executor.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.await
        .map_err(|_| tr("Background task aborted").to_owned())
}

async fn sleep(duration: Duration) {
    let _ = blocking(move || std::thread::sleep(duration)).await;
}

// ---------------------------------------------------------------------------
// Checking
// ---------------------------------------------------------------------------

/// Asks GitHub for the latest release. `Ok(None)`: nothing new. The result is logged.
pub fn check() -> Result<Option<Available>, String> {
    let result = (|| {
        let agent = agent(true, QUERY_TIMEOUTS);
        let json = get(&agent, API_URL, MAX_JSON_BYTES, true)?;
        let json = String::from_utf8(json).map_err(|_| tr("Response is not text").to_owned())?;
        let found = parse_release(&json, env!("CARGO_PKG_VERSION"), detect_kind())?;
        Ok(found.map(|available| managed_by(available, crate::policy::current())))
    })();
    update_log::searched(&result);
    result
}

/// `available` as the system policy lets Patina offer it: when the administrator installs
/// updates, it is a hint without a package.
fn managed_by(available: Available, policy: &crate::policy::Policy) -> Available {
    if !policy.allows("updates.install", None) {
        Available {
            kind: InstallKind::Managed,
            asset: None,
            ..available
        }
    } else {
        available
    }
}

#[derive(Deserialize)]
struct ReleaseJson {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<AssetJson>,
}

#[derive(Deserialize)]
struct AssetJson {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
}

/// Evaluates the release response. Only returns releases newer than `current`.
fn parse_release(
    json: &str,
    current: &str,
    kind: InstallKind,
) -> Result<Option<Available>, String> {
    let release: ReleaseJson = serde_json::from_str(json).map_err(|e| {
        fill(
            tr("Release response unreadable: {error}"),
            &[("error", &e.to_string())],
        )
    })?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let Some(version) = release.tag_name.strip_prefix('v') else {
        return Ok(None);
    };
    // Only newer versions, never a downgrade.
    if !is_newer(version, current) {
        return Ok(None);
    }

    let asset = match kind {
        InstallKind::Arch | InstallKind::Manual | InstallKind::Repo(_) | InstallKind::Managed => {
            None
        }
        InstallKind::Deb | InstallKind::Rpm | InstallKind::Pacman | InstallKind::AppImage(_) => {
            // Every file of a release carries the same signed comment, so the
            // signature alone does not tell the packages apart: the name must
            // fit the install kind and the URL must point at exactly that file
            // of exactly this release.
            let expected_url = |name: &str| format!("{DOWNLOAD_PREFIX}{}/{name}", release.tag_name);
            let package = release
                .assets
                .iter()
                .find(|a| {
                    is_safe_asset_name(&a.name) && package_name_matches(&kind, &a.name, version)
                })
                .ok_or_else(|| {
                    fill(
                        tr("Release {tag} contains no matching package"),
                        &[("tag", &release.tag_name)],
                    )
                })?;
            let url = expected_url(&package.name);
            if package.browser_download_url != url {
                return Err(tr("Download URL not trusted").to_owned());
            }
            let signature_name = format!("{}.minisig", package.name);
            let signature = release
                .assets
                .iter()
                .find(|a| a.name == signature_name)
                .ok_or_else(|| {
                    fill(
                        tr("Release {tag} contains no signature"),
                        &[("tag", &release.tag_name)],
                    )
                })?;
            let signature_url = expected_url(&signature_name);
            if signature.browser_download_url != signature_url {
                return Err(tr("Download URL not trusted").to_owned());
            }
            Some(Asset {
                name: package.name.clone(),
                url,
                signature_url,
                size: package.size,
            })
        }
    };
    Ok(Some(Available {
        tag: release.tag_name.clone(),
        version: version.to_owned(),
        kind,
        asset,
    }))
}

/// A plain file name: no path parts, no control characters.
fn is_safe_asset_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && !name.contains(['/', '\\'])
        && !name.contains("..")
        && !name.chars().any(char::is_control)
}

/// Does `name` have the exact form the release build gives the package for
/// this install kind (see `packaging/build-*.sh`)?
fn package_name_matches(kind: &InstallKind, name: &str, version: &str) -> bool {
    match kind {
        InstallKind::Deb => name == format!("patina_{version}_amd64.deb"),
        InstallKind::AppImage(_) => name == format!("Patina-{version}-x86_64.AppImage"),
        // patina-<version>-<release>.x86_64.rpm
        InstallKind::Rpm => name
            .strip_prefix(&format!("patina-{version}-"))
            .and_then(|rest| rest.strip_suffix(".x86_64.rpm"))
            .is_some_and(crate::cleantext::is_digits),
        // patina-<version>-<pkgrel>-x86_64.pkg.tar.zst
        InstallKind::Pacman => name
            .strip_prefix(&format!("patina-{version}-"))
            .and_then(|rest| rest.strip_suffix("-x86_64.pkg.tar.zst"))
            .is_some_and(crate::cleantext::is_digits),
        InstallKind::Arch | InstallKind::Manual | InstallKind::Repo(_) | InstallKind::Managed => {
            false
        }
    }
}

/// Is `offered` (`X.Y.Z`) a newer version than `than`? Unreadable versions are never newer.
///
/// `than`, the installed version, may also be a pre-release `X.Y.Z-alpha.N`, `-beta.N` or
/// `-rc.N`: the release `X.Y.Z` is newer than every pre-release of it. Only releases are ever
/// offered, so `offered` stays strict.
pub fn is_newer(offered: &str, than: &str) -> bool {
    let (Some(offered), Some((than, stage))) = (parse_version(offered), parse_installed(than))
    else {
        return false;
    };
    offered > than || (offered == than && stage != Stage::Release)
}

/// Where a version stands among the versions of one `X.Y.Z`, in this order: its pre-releases
/// `X.Y.Z-alpha.N` < `X.Y.Z-beta.N` < `X.Y.Z-rc.N` (each by `N`) < the release `X.Y.Z`. The
/// same order as the package versions (packaging/pkg-version.sh).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stage {
    Alpha(u64),
    Beta(u64),
    Rc(u64),
    Release,
}

/// Splits an installed version: `X.Y.Z` ([`Stage::Release`]) or a pre-release `X.Y.Z-alpha.N`,
/// `X.Y.Z-beta.N` or `X.Y.Z-rc.N` (`N` digits only). Anything else is rejected.
pub(crate) fn parse_installed(text: &str) -> Option<((u64, u64, u64), Stage)> {
    let Some((core, pre)) = text.split_once('-') else {
        return Some((parse_version(text)?, Stage::Release));
    };
    let (word, number) = pre.split_once('.')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = number.parse().ok()?;
    let stage = match word {
        "alpha" => Stage::Alpha(number),
        "beta" => Stage::Beta(number),
        "rc" => Stage::Rc(number),
        _ => return None,
    };
    Some((parse_version(core)?, stage))
}

/// Splits `X.Y.Z`; anything else (e.g. with suffixes) is rejected.
pub(crate) fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split('.');
    let mut next = || -> Option<u64> {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// Variables of the AppImage runtime as Patina was started with them.
struct LaunchEnv {
    appimage: Option<OsString>,
    appdir: Option<OsString>,
}

static LAUNCH_ENV: OnceLock<LaunchEnv> = OnceLock::new();

fn launch_env() -> &'static LaunchEnv {
    LAUNCH_ENV.get_or_init(|| LaunchEnv {
        appimage: std::env::var_os("APPIMAGE"),
        appdir: std::env::var_os("APPDIR"),
    })
}

/// Records the AppImage variables before they are removed from the
/// environment (see `session::clear_startup_env`).
pub fn remember_launch_env() {
    launch_env();
}

/// The AppImage file, if this very program runs from it. `APPIMAGE` alone is
/// not enough: it is inherited by every process started from a shell inside
/// the AppImage, including a Patina from a different installation.
fn appimage_path(appimage: Option<&OsStr>, appdir: Option<&OsStr>, exe: &Path) -> Option<PathBuf> {
    let appimage = Path::new(appimage.filter(|p| !p.is_empty())?);
    let appdir = Path::new(appdir.filter(|p| !p.is_empty())?);
    let appdir = fs::canonicalize(appdir).unwrap_or_else(|_| appdir.to_path_buf());
    let inside = appimage.is_absolute() && appdir.parent().is_some() && exe.starts_with(&appdir);
    inside.then(|| appimage.to_path_buf())
}

/// The AppImage file when this very program runs from one (the session service is started
/// from it: the AppImage's mount goes away with the window).
#[cfg_attr(
    any(test, fuzzing),
    allow(dead_code, reason = "tests never start the session service")
)]
pub(crate) fn running_appimage() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let env = launch_env();
    appimage_path(env.appimage.as_deref(), env.appdir.as_deref(), &exe)
}

/// Detects how Patina is updated: by the package manager from the Patina repository, or as
/// the package (or file) it was installed as.
pub(crate) fn detect_kind() -> InstallKind {
    let kind = detect_package_kind();
    repo_tool(Path::new("/"), &kind).map_or(kind, InstallKind::Repo)
}

/// Detects how Patina was installed.
fn detect_package_kind() -> InstallKind {
    let Ok(exe) = std::env::current_exe() else {
        return InstallKind::Manual;
    };
    let exe = without_deleted_mark(exe);
    let env = launch_env();
    if let Some(path) = appimage_path(env.appimage.as_deref(), env.appdir.as_deref(), &exe) {
        return InstallKind::AppImage(path);
    }
    // Arch: the local pacman database says which package owns the file (read, nothing started).
    match pacman_owner(Path::new(PACMAN_DB), &exe).as_deref() {
        Some("patina") => return InstallKind::Pacman,
        Some(_) => return InstallKind::Arch,
        None => {}
    }
    // The package manager only owns the file if it knows it (absolute paths: a program of the
    // same name in PATH cannot pretend).
    let owned_by = |tool: &str, args: &[&str]| {
        Command::new(tool)
            .args(args)
            .arg(&exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if owned_by("/usr/bin/dpkg", &["-S"]) {
        InstallKind::Deb
    } else if owned_by("/usr/bin/rpm", &["-qf"]) {
        InstallKind::Rpm
    } else if owned_by(PACMAN, &["-Qo"]) {
        // A pacman with another database path: only the hint.
        InstallKind::Arch
    } else {
        InstallKind::Manual
    }
}

/// Linux names the file of a running program `<path> (deleted)` once a package upgrade has
/// replaced it (apt, dnf and pacman do, while the window stays open): the path without the mark
/// is the new file of the package, which the package manager knows. Without this, every check
/// after such an upgrade found an unknown installation and gave the hint of a tarball.
fn without_deleted_mark(exe: PathBuf) -> PathBuf {
    if exe.exists() {
        return exe;
    }
    match exe
        .to_str()
        .and_then(|text| text.strip_suffix(" (deleted)"))
    {
        Some(path) => PathBuf::from(path),
        None => exe,
    }
}

/// The local pacman database (one folder `<name>-<version>-<rel>` per package with the files
/// `desc` and `files`).
const PACMAN_DB: &str = "/var/lib/pacman/local";
/// Largest `desc` or `files` read from it.
const MAX_PACMAN_FILE_BYTES: u64 = 4 << 20;

/// The name of the package in the pacman database `db` that owns `exe` (an absolute path).
/// Only packages whose folder starts with `patina` are looked at: another package owning the
/// file is not found here (the `pacman -Qo` check covers it). Nothing is started.
fn pacman_owner(db: &Path, exe: &Path) -> Option<String> {
    // The database lists paths without the leading slash.
    let wanted = exe.strip_prefix("/").ok()?.to_str()?;
    let read = |path: PathBuf| crate::config::read_bounded(&path, MAX_PACMAN_FILE_BYTES).ok()?;
    let mut folders: Vec<PathBuf> = fs::read_dir(db)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(b"patina"))
        .map(|entry| entry.path())
        .collect();
    folders.sort();
    folders.into_iter().find_map(|folder| {
        let files = read(folder.join("files"))?;
        if !files.lines().any(|line| line == wanted) {
            return None;
        }
        let desc = read(folder.join("desc"))?;
        let mut lines = desc.lines();
        lines.find(|line| *line == "%NAME%")?;
        lines
            .next()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    })
}

// ---------------------------------------------------------------------------
// Installations from the Patina package repository
// ---------------------------------------------------------------------------

/// How apt names the files it fetched from the Patina repository in `/var/lib/apt/lists`
/// (`chrweiss123.github.io_patina_apt_dists_stable_InRelease`, …).
const APT_LISTS_PREFIX: &[u8] = b"chrweiss123.github.io_patina_apt_";
/// The URL of the rpm repository as a `.repo` file names it.
const RPM_REPO_URL: &str = "chrweiss123.github.io/patina/rpm";
/// Most folder entries looked at in `/var/lib/apt/lists` and `/etc/yum.repos.d`.
const MAX_APT_LISTS: usize = 10_000;
const MAX_REPO_FILES: usize = 256;
/// Largest apt source or dnf `.repo` file read, and the largest `pacman.conf`.
const MAX_REPO_FILE_BYTES: u64 = 256 << 10;
const MAX_PACMAN_CONF_BYTES: u64 = 1 << 20;

/// Is the Patina repository set up for the package manager of `kind`? Then that package
/// manager updates Patina (also a package installed directly from the release). `root` is `/`
/// (in tests a folder standing in for it). Only file names and configuration files are read:
/// nothing is started, nothing needs root.
fn repo_tool(root: &Path, kind: &InstallKind) -> Option<RepoTool> {
    let (tool, set_up) = match kind {
        InstallKind::Deb => (RepoTool::Apt, apt_repo(root)),
        InstallKind::Rpm => (RepoTool::Dnf, dnf_repo(root)),
        InstallKind::Pacman => (RepoTool::Pacman, pacman_repo(root)),
        // The AUR package keeps its own hint; no package manager updates an AppImage.
        InstallKind::AppImage(_)
        | InstallKind::Arch
        | InstallKind::Manual
        | InstallKind::Repo(_)
        | InstallKind::Managed => return None,
    };
    set_up.then_some(tool)
}

/// The text of a configuration file; `None` if it is missing, unreadable or too large.
fn read_config(path: &Path, max: u64) -> Option<String> {
    crate::config::read_bounded(path, max).ok().flatten()
}

/// apt: `sources.list.d/patina.sources` (or `patina.list`) of the README exists, or apt has
/// fetched from the repository under any source name. The file's name is enough: hardened
/// systems keep sources unreadable for users. A readable one that is switched off does not
/// count.
fn apt_repo(root: &Path) -> bool {
    let parts = root.join("etc/apt/sources.list.d");
    let configured = [("patina.sources", true), ("patina.list", false)]
        .into_iter()
        .any(|(name, deb822)| {
            let path = parts.join(name);
            path.is_file()
                && !read_config(&path, MAX_REPO_FILE_BYTES)
                    .is_some_and(|text| apt_source_off(&text, deb822))
        });
    configured
        || has_entry(
            &root.join("var/lib/apt/lists"),
            APT_LISTS_PREFIX,
            MAX_APT_LISTS,
        )
}

/// Is a readable apt source switched off: `Enabled: no` or another value apt reads as false
/// (deb822), or no `deb` line (one-line format, everything commented out)?
fn apt_source_off(text: &str, deb822: bool) -> bool {
    if deb822 {
        text.lines().any(|line| {
            line.split_once(':').is_some_and(|(key, value)| {
                key.trim().eq_ignore_ascii_case("enabled") && apt_false(value.trim())
            })
        })
    } else {
        !text
            .lines()
            .any(|line| line.split_whitespace().next() == Some("deb"))
    }
}

/// Does apt read this boolean value as false? Like apt's `StringToBool`: a number is its own
/// value, words are compared ignoring case.
fn apt_false(value: &str) -> bool {
    match value.parse::<i64>() {
        Ok(number) => number == 0,
        Err(_) => ["no", "false", "without", "off", "disable"]
            .iter()
            .any(|off| value.eq_ignore_ascii_case(off)),
    }
}

/// Does the folder have an entry whose name starts with `prefix`? At most `limit` entries are
/// looked at.
fn has_entry(dir: &Path, prefix: &[u8], limit: usize) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .take(limit)
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().as_encoded_bytes().starts_with(prefix))
    })
}

/// dnf: `yum.repos.d/patina.repo` of the README exists (unreadable: its name is enough; readable:
/// one section must be switched on), or another `.repo` file has a switched-on section with the
/// repository's URL.
fn dnf_repo(root: &Path) -> bool {
    let dir = root.join("etc/yum.repos.d");
    let own = dir.join("patina.repo");
    if own.is_file() {
        match read_config(&own, MAX_REPO_FILE_BYTES) {
            None => return true,
            Some(text) if dnf_sections(&text).iter().any(|(on, _)| *on) => return true,
            Some(_) => {}
        }
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return false;
    };
    entries
        .take(MAX_REPO_FILES)
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| *path != own && path.extension().is_some_and(|ext| ext == "repo"))
        .any(|path| {
            read_config(&path, MAX_REPO_FILE_BYTES).is_some_and(|text| {
                dnf_sections(&text)
                    .iter()
                    .any(|(on, patina)| *on && *patina)
            })
        })
}

/// The sections of a dnf `.repo` file: (switched on, names the Patina repository's URL).
fn dnf_sections(text: &str) -> Vec<(bool, bool)> {
    let mut sections: Vec<(bool, bool)> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if line.starts_with('[') {
            sections.push((true, false));
            continue;
        }
        let Some(section) = sections.last_mut() else {
            continue;
        };
        if let Some((key, value)) = line.split_once('=') {
            if key.trim().eq_ignore_ascii_case("enabled") {
                let value = value.trim();
                section.0 = !["0", "no", "false", "off"]
                    .iter()
                    .any(|off| value.eq_ignore_ascii_case(off));
            }
        }
        if line.contains(RPM_REPO_URL) {
            section.1 = true;
        }
    }
    sections
}

/// pacman: `pacman.conf` has the section `[patina]` (the README adds it there; included files
/// are not followed).
fn pacman_repo(root: &Path) -> bool {
    read_config(&root.join("etc/pacman.conf"), MAX_PACMAN_CONF_BYTES)
        .is_some_and(|text| text.lines().any(|line| line.trim() == "[patina]"))
}

// ---------------------------------------------------------------------------
// Downloading and verifying
// ---------------------------------------------------------------------------

/// How long the steps of one request may take (the updater and the plugin requests, `plugin_net`).
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    /// Name lookup and connection setup including TLS, each.
    pub connect: Duration,
    /// Waiting for the response headers, and every single read.
    pub read: Duration,
    /// The whole exchange including the body.
    pub total: Duration,
}

impl Timeouts {
    /// Sets these timeouts on the configuration of an agent.
    pub fn apply(
        self,
        builder: ureq::config::ConfigBuilder<ureq::typestate::AgentScope>,
    ) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
        builder
            .timeout_resolve(Some(self.connect))
            .timeout_connect(Some(self.connect))
            .timeout_recv_response(Some(self.read))
            .timeout_per_read(Some(self.read))
            .timeout_global(Some(self.total))
    }
}

/// The key exchange groups of every HTTPS client, the hybrid post-quantum ones first. The classical
/// ones are only for servers without a hybrid group: TLS 1.3 signs the whole handshake, so a man
/// in the middle cannot strip the hybrid groups from a server that has them.
pub fn kx_groups() -> Vec<&'static dyn rustls::crypto::SupportedKxGroup> {
    use rustls::crypto::aws_lc_rs::kx_group;
    vec![
        kx_group::X25519MLKEM768,
        kx_group::SECP384R1MLKEM1024,
        kx_group::X25519,
        kx_group::SECP256R1,
        kx_group::SECP384R1,
    ]
}

/// The TLS settings of every HTTPS client in Patina (the updater, `plugin_net`, the plugin
/// repositories and the AI providers): rustls with aws-lc-rs, given here and never taken from a
/// process default, the groups of [`kx_groups`], certificates checked against `roots`.
pub fn tls_config(roots: RootCerts) -> TlsConfig {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = kx_groups();
    TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .root_certs(roots)
        .build()
}

fn agent(https_only: bool, timeouts: Timeouts) -> ureq::Agent {
    let builder = ureq::Agent::config_builder()
        .tls_config(tls_config(RootCerts::WebPki))
        .https_only(https_only)
        // Redirects are followed by `call_following`, which checks every hop.
        .max_redirects(0);
    timeouts
        .apply(builder)
        .user_agent(format!("patina/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent()
}

/// The hosts a redirect of the updater may lead to: the release page and the hosts GitHub serves
/// release assets from (`objects.` before 2025, `release-assets.` now).
const REDIRECT_HOSTS: [&str; 4] = [
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];
/// The most redirects one request follows.
const MAX_REDIRECTS: usize = 5;

/// Checks one redirect target: `https` on the default port, no user info, a host of
/// [`REDIRECT_HOSTS`] (which keeps out IP addresses and look-alike names). The message names
/// nothing of the target, which is the server's text.
fn redirect_allowed(url: &str) -> Result<(), String> {
    let refused =
        || tr("The server redirected to a place that is not a GitHub release host").to_owned();
    let uri: ureq::http::Uri = url.parse().map_err(|_| refused())?;
    let authority = uri.authority().ok_or_else(refused)?;
    let plain = uri.scheme_str() == Some("https")
        && !authority.as_str().contains('@')
        && authority.port().is_none_or(|port| port.as_u16() == 443)
        && REDIRECT_HOSTS
            .iter()
            .any(|host| host.eq_ignore_ascii_case(authority.host()));
    if plain {
        Ok(())
    } else {
        Err(refused())
    }
}

/// The URL a `Location` header names: absolute, or a path on the same server (not `//host`).
fn redirect_url(current: &str, location: &str) -> Result<String, String> {
    if location.starts_with("https://") || location.starts_with("http://") {
        return Ok(location.to_owned());
    }
    let origin = current
        .split_once("://")
        .and_then(|(scheme, rest)| Some((scheme, rest.split(['/', '?', '#']).next()?)));
    match origin {
        Some((scheme, host)) if location.starts_with('/') && !location.starts_with("//") => {
            Ok(format!("{scheme}://{host}{location}"))
        }
        _ => {
            Err(tr("The server redirected to a place that is not a GitHub release host").to_owned())
        }
    }
}

/// `GET url`, following at most [`MAX_REDIRECTS`] redirects; `allowed` must accept every target
/// before it is requested. A refused hop ends the request with an error, nothing is read from it.
fn call_following(
    agent: &ureq::Agent,
    url: &str,
    json: bool,
    allowed: &dyn Fn(&str) -> Result<(), String>,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let mut url = url.to_owned();
    for hop in 0..=MAX_REDIRECTS {
        let mut request = agent.get(&url);
        if json {
            request = request.header("Accept", "application/vnd.github+json");
        }
        let response = request.call().map_err(|e| e.to_string())?;
        if !response.status().is_redirection() {
            return Ok(response);
        }
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .filter(|_| hop < MAX_REDIRECTS)
            .ok_or_else(|| tr("The server redirected too often or without a target").to_owned())?;
        let next = redirect_url(&url, location)?;
        allowed(&next)?;
        url = next;
    }
    unreachable!("the loop returns or fails on its last hop")
}

fn get(agent: &ureq::Agent, url: &str, limit: u64, json: bool) -> Result<Vec<u8>, String> {
    let mut response = call_following(agent, url, json, &redirect_allowed)
        .map_err(|e| fill(tr("{url}: {error}"), &[("url", url), ("error", &e)]))?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| {
            fill(
                tr("{url}: {error}"),
                &[("url", url), ("error", &e.to_string())],
            )
        })
}

/// Verifies package and signature against the built-in key.
fn verify(data: &[u8], signature: &str, tag: &str) -> Result<(), String> {
    verify_with(PUBLIC_KEY, data, signature, tag)
}

fn verify_with(public_key: &str, data: &[u8], signature: &str, tag: &str) -> Result<(), String> {
    let signature = check_signature(public_key, data, signature)?;
    // The signed comment binds the package to exactly this release (no swapping in an old one).
    if signature.trusted_comment() != format!("Patina {tag}") {
        return Err(tr("Signature belongs to a different release").to_owned());
    }
    Ok(())
}

/// Checks a minisign `signature` (the `.minisig` text) of `data` against `public_key` (the text of a
/// `minisign.pub` file: comment line and key line). Returns the signature for its comments; the
/// trusted comment is not checked here. Also used for plugins (`plugin::trust`).
pub fn check_signature(
    public_key: &str,
    data: &[u8],
    signature: &str,
) -> Result<Signature, String> {
    let key = PublicKey::decode(public_key).map_err(|e| {
        fill(
            tr("Public key invalid: {error}"),
            &[("error", &e.to_string())],
        )
    })?;
    let signature = Signature::decode(signature).map_err(|e| {
        fill(
            tr("Signature unreadable: {error}"),
            &[("error", &e.to_string())],
        )
    })?;
    // Older minisign versions sign without pre-hashing; that is equally secure.
    key.verify(data, &signature, true).map_err(|e| {
        fill(
            tr("Signature invalid: {error}"),
            &[("error", &e.to_string())],
        )
    })?;
    Ok(signature)
}

/// How far an update is, reported while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// `done` bytes of the package are here, of `total` if known.
    Download { done: u64, total: Option<u64> },
    /// The signature and the format are checked.
    Verify,
    /// The package manager installs it (the password may be asked), or the AppImage is replaced.
    Install,
}

/// Why an update did not end installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The user cancelled the download.
    Cancelled,
    /// `step` failed; `detail` says why (without secrets, see `update_log::clean_detail`).
    Failed { step: Step, detail: String },
}

impl Failure {
    /// Logs the failure of `step` and gives it with its cleaned detail.
    fn of(step: Step, detail: &str) -> Self {
        update_log::failed(step, detail);
        Failure::Failed {
            step,
            detail: update_log::clean_detail(detail),
        }
    }
}

/// How often the download reports its progress at most.
const PROGRESS_EVERY: Duration = Duration::from_millis(150);
/// The most memory set aside ahead for a package (the size the server names is not trusted).
const MAX_RESERVED_BYTES: u64 = 64 << 20;

/// Fetches `url` (at most `limit` bytes) in pieces, reporting the bytes done, and stops when
/// `cancel` is set. `size` is the size the release named, used when the server names none.
fn get_with_progress(
    agent: &ureq::Agent,
    url: &str,
    limit: u64,
    size: Option<u64>,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<Vec<u8>, Failure> {
    use std::io::Read;
    let failed = |error: String| {
        Failure::of(
            Step::Download,
            &fill(tr("{url}: {error}"), &[("url", url), ("error", &error)]),
        )
    };
    let mut response = call_following(agent, url, false, &redirect_allowed).map_err(failed)?;
    let total = response
        .body()
        .content_length()
        .or(size)
        .filter(|total| *total <= limit);
    let mut reader = response.body_mut().with_config().limit(limit).reader();
    let reserve = total.unwrap_or(0).min(MAX_RESERVED_BYTES);
    let mut data = Vec::with_capacity(usize::try_from(reserve).unwrap_or(0));
    let mut chunk = vec![0u8; 64 << 10];
    let mut reported: Option<Instant> = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            update_log::cancelled();
            return Err(Failure::Cancelled);
        }
        let read = reader.read(&mut chunk).map_err(|e| failed(e.to_string()))?;
        if read == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..read]);
        if reported.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY) {
            reported = Some(Instant::now());
            progress(Progress::Download {
                done: data.len() as u64,
                total,
            });
        }
    }
    progress(Progress::Download {
        done: data.len() as u64,
        total,
    });
    Ok(data)
}

/// Downloads package and signature and returns the verified package data with its signature.
/// `query` fetches the signature, `download` the package. Each step is logged.
fn download_verified(
    query: &ureq::Agent,
    download: &ureq::Agent,
    asset: &Asset,
    tag: &str,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, String), Failure> {
    let signature = get(query, &asset.signature_url, MAX_SIGNATURE_BYTES, false)
        .map_err(|e| Failure::of(Step::Download, &e))?;
    let signature = String::from_utf8(signature)
        .map_err(|_| Failure::of(Step::Signature, tr("Signature is not text")))?;
    let data = get_with_progress(
        download,
        &asset.url,
        MAX_PACKAGE_BYTES,
        asset.size,
        progress,
        cancel,
    )?;
    update_log::done(
        Step::Download,
        &format!("{} ({} bytes)", asset.name, data.len()),
    );
    // A cancel that came after the last chunk still counts: nothing is verified or installed.
    if cancel.load(Ordering::Relaxed) {
        update_log::cancelled();
        return Err(Failure::Cancelled);
    }
    progress(Progress::Verify);
    verify(&data, &signature, tag).map_err(|e| Failure::of(Step::Signature, &e))?;
    Ok((data, signature))
}

// ---------------------------------------------------------------------------
// Installing
// ---------------------------------------------------------------------------

/// Downloads, verifies and installs, reporting the steps to `progress`; a set `cancel` stops
/// the download. Every step is logged (`update_log`). Running shells are left untouched; the
/// new version only takes effect after a restart.
pub fn install_with(
    available: &Available,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<(), Failure> {
    if !crate::rights_app::allowed("updates.install", None) {
        return Err(Failure::of(
            Step::Install,
            tr("The system policy does not allow installing updates."),
        ));
    }
    let asset = available.asset.as_ref().ok_or_else(|| {
        Failure::of(
            Step::Install,
            tr("This installation kind has no self-update"),
        )
    })?;
    let (data, signature) = download_verified(
        &agent(true, QUERY_TIMEOUTS),
        &agent(true, DOWNLOAD_TIMEOUTS),
        asset,
        &available.tag,
        progress,
        cancel,
    )?;
    // All files of a release share one signed comment: make sure this one
    // really is the package for this install kind before handing it on.
    check_format(&available.kind, &data).map_err(|e| Failure::of(Step::Signature, &e))?;
    update_log::done(
        Step::Signature,
        &format!("valid (Patina {})", available.tag),
    );
    if cancel.load(Ordering::Relaxed) {
        update_log::cancelled();
        return Err(Failure::Cancelled);
    }
    progress(Progress::Install);
    let installed = if let InstallKind::AppImage(target) = &available.kind {
        replace_file(target, &data)
    } else {
        match PackageKind::of(&available.kind) {
            Some(package) => {
                install_package(&data, &signature, &asset.name, package, &available.tag)
            }
            None => Err(tr("Self-update not possible").to_owned()),
        }
    };
    installed.map_err(|e| Failure::of(Step::Install, &e))?;
    update_log::done(
        Step::Install,
        &format!(
            "{} installed, takes effect after a restart",
            available.version
        ),
    );
    Ok(())
}

/// Checks the file format of a verified package against the install kind.
fn check_format(kind: &InstallKind, data: &[u8]) -> Result<(), String> {
    let ok = match kind {
        // ELF executable with the AppImage type 2 marker.
        InstallKind::AppImage(_) => {
            data.starts_with(b"\x7fELF") && data.get(8..11) == Some(b"AI\x02".as_slice())
        }
        // ar archive whose first member is `debian-binary`.
        InstallKind::Deb => data.starts_with(b"!<arch>\ndebian-binary"),
        // RPM lead.
        InstallKind::Rpm => data.starts_with(b"\xed\xab\xee\xdb"),
        // A zstd frame (the compressed tar of a pacman package).
        InstallKind::Pacman => data.starts_with(b"\x28\xb5\x2f\xfd"),
        InstallKind::Arch | InstallKind::Manual | InstallKind::Repo(_) | InstallKind::Managed => {
            false
        }
    };
    if ok {
        Ok(())
    } else {
        Err(tr("The downloaded file is not a package for this installation").to_owned())
    }
}

/// Replaces a file atomically (same directory, then rename).
/// The running instance keeps its old file until it exits.
fn replace_file(target: &Path, data: &[u8]) -> Result<(), String> {
    let name = target
        .file_name()
        .ok_or(tr("Invalid path of the AppImage file"))?;
    let mut temp_name = name.to_os_string();
    temp_name.push(".new");
    let temp = target.with_file_name(temp_name);
    let result = (|| -> std::io::Result<()> {
        let _ = fs::remove_file(&temp);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&temp)?;
        // Make executable regardless of the umask.
        file.set_permissions(fs::Permissions::from_mode(0o755))?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&temp, target)
    })();
    result.map_err(|e| {
        let _ = fs::remove_file(&temp);
        fill(
            tr("{path} cannot be replaced: {error}"),
            &[
                ("path", &target.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })
}

/// The programs that install a package as root, by absolute path: pkexec looks a bare name
/// up in the caller's `PATH`, where a program of the same user could stand in for the real one
/// and get root rights the moment the password is typed.
const PKEXEC: &str = "/usr/bin/pkexec";
const APT: &str = "/usr/bin/apt";
const DNF: &str = "/usr/bin/dnf";
const PACMAN: &str = "/usr/bin/pacman";
/// The installed program (where the deb, rpm and pacman packages put it): pkexec runs it as
/// root for the install step, [`root_install_from_args`].
const PATINA: &str = "/usr/bin/patina";
/// Its first argument for the install step.
const ROOT_INSTALL: &str = "--root-install";
/// Where the install step puts its copy of the package: a folder only root can write to, so no
/// one can rename the copy's folder away (as in a `TMPDIR` of the user's).
const ROOT_COPIES: &str = "/var/cache";

/// The packages Patina installs itself through the package manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackageKind {
    Deb,
    Rpm,
    Pacman,
}

impl PackageKind {
    fn of(kind: &InstallKind) -> Option<Self> {
        match kind {
            InstallKind::Deb => Some(Self::Deb),
            InstallKind::Rpm => Some(Self::Rpm),
            InstallKind::Pacman => Some(Self::Pacman),
            _ => None,
        }
    }

    /// Its name on the command line of the install step.
    fn id(self) -> &'static str {
        match self {
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Pacman => "pacman",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        [Self::Deb, Self::Rpm, Self::Pacman]
            .into_iter()
            .find(|kind| kind.id() == id)
    }

    fn install_kind(self) -> InstallKind {
        match self {
            Self::Deb => InstallKind::Deb,
            Self::Rpm => InstallKind::Rpm,
            Self::Pacman => InstallKind::Pacman,
        }
    }

    /// The package manager (an absolute path) and its arguments before the package file.
    fn tool(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Deb => (APT, &["install", "-y"]),
            Self::Rpm => (DNF, &["install", "-y"]),
            // `--noconfirm` is safe here: the package conflicts with nothing installed (the
            // AUR's `patina-bin` is the `Arch` kind and never gets this far).
            Self::Pacman => (PACMAN, &["-U", "--noconfirm"]),
        }
    }
}

/// Stores the verified package and its signature in a private directory and has `pkexec` run
/// the install step of the installed program on them ([`root_install_from_args`]). Root never
/// installs the file in this directory: a program of this user could put another package in its
/// place while the password is asked.
fn install_package(
    data: &[u8],
    signature: &str,
    file_name: &str,
    package: PackageKind,
    tag: &str,
) -> Result<(), String> {
    let (tool, _) = package.tool();
    all_found(&[PKEXEC, PATINA, tool])?;
    let dir = private_cache_dir()?;
    let path = dir.join(file_name);
    let signature_path = dir.join(format!("{file_name}.minisig"));
    for (file, bytes) in [(&path, data), (&signature_path, signature.as_bytes())] {
        crate::config::write_new(file, bytes).map_err(|e| {
            fill(
                tr("{path} not writable: {error}"),
                &[
                    ("path", &file.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
    }

    let status = Command::new(PKEXEC)
        .arg(PATINA)
        .args([ROOT_INSTALL, package.id(), tag])
        .arg(&path)
        .arg(&signature_path)
        .stdin(Stdio::null())
        .status();
    // The same step: it checks the files again before anything is installed.
    let manual = fill(
        tr("Manually: sudo {command}"),
        &[(
            "command",
            &format!(
                "{PATINA} {ROOT_INSTALL} {} {tag} {} {}",
                package.id(),
                path.display(),
                signature_path.display()
            ),
        )],
    );
    match status {
        Ok(status) if status.success() => {
            let _ = fs::remove_dir_all(&dir);
            Ok(())
        }
        Ok(status) => Err(fill(
            tr("Installation ended with {status}. {manual}"),
            &[("status", &status.to_string()), ("manual", &manual)],
        )),
        Err(e) => Err(fill(
            tr("pkexec could not be started ({error}). {manual}"),
            &[("error", &e.to_string()), ("manual", &manual)],
        )),
    }
}

/// An error naming the first of `programs` (absolute paths) that is missing.
fn all_found(programs: &[&str]) -> Result<(), String> {
    match programs
        .iter()
        .copied()
        .find(|program| !Path::new(program).is_file())
    {
        Some(missing) => Err(fill(
            tr("{program} was not found. Install the package by hand."),
            &[("program", missing)],
        )),
        None => Ok(()),
    }
}

/// `patina --root-install <kind> <tag> <package> <signature>` (run as root by pkexec, see
/// [`install_package`]): the exit code of the install step; `None` for any other command line.
pub fn root_install_from_args(mut args: impl Iterator<Item = OsString>) -> Option<i32> {
    if args.next()?.as_os_str() != OsStr::new(ROOT_INSTALL) {
        return None;
    }
    // The system policy (read as root, with the same trust check) may leave installing to the
    // administrator: then nothing is read or installed.
    if !crate::rights_app::allowed("updates.install", None) {
        eprintln!("patina: the system policy does not allow installing updates");
        return Some(1);
    }
    let Ok([kind, tag, package, signature]) = <[OsString; 4]>::try_from(args.collect::<Vec<_>>())
    else {
        eprintln!("patina: {ROOT_INSTALL} needs <kind> <tag> <package> <signature>");
        return Some(2);
    };
    let checked = root_checked(
        PUBLIC_KEY,
        env!("CARGO_PKG_VERSION"),
        &kind,
        &tag,
        Path::new(&package),
        Path::new(&signature),
    );
    let installed = checked.and_then(|(package, name, data)| {
        let (tool, args) = package.tool();
        install_copy(Path::new(ROOT_COPIES), name, &data, |copy| {
            Command::new(tool)
                .args(args)
                .arg(copy)
                .stdin(Stdio::null())
                .status()
                .map(|status| status.code().unwrap_or(1))
        })
    });
    Some(installed.unwrap_or_else(|error| {
        eprintln!("patina: {error}");
        1
    }))
}

/// The install step's checks, as root, of the package and signature the user's Patina stored:
/// each is read once, and the package must carry a valid signature of `public_key` for release
/// `tag`, be newer than `current`, and have the file name and format of the install kind.
/// Gives the kind, the file name and the checked bytes.
fn root_checked(
    public_key: &str,
    current: &str,
    kind: &OsStr,
    tag: &OsStr,
    package: &Path,
    signature: &Path,
) -> Result<(PackageKind, String, Vec<u8>), String> {
    let kind = kind
        .to_str()
        .and_then(PackageKind::from_id)
        .ok_or("unknown install kind")?;
    let tag = tag.to_str().ok_or("invalid release tag")?;
    let version = tag.strip_prefix('v').ok_or("invalid release tag")?;
    // Never a downgrade, not even with the password.
    if !is_newer(version, current) {
        return Err(format!("{tag} is not newer than {current}"));
    }
    let name = package
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|name| {
            is_safe_asset_name(name) && package_name_matches(&kind.install_kind(), name, version)
        })
        .ok_or("the package file name does not fit")?
        .to_owned();
    let data = root_read(package, MAX_PACKAGE_BYTES)?;
    let signature = String::from_utf8(root_read(signature, MAX_SIGNATURE_BYTES)?)
        .map_err(|_| tr("Signature is not text").to_owned())?;
    verify_with(public_key, &data, &signature, tag)?;
    check_format(&kind.install_kind(), &data)?;
    Ok((kind, name, data))
}

/// What the install step says when it cannot read a package file: never the path or the reason,
/// because as root it would tell the user about files and folders they cannot see.
const ROOT_UNREADABLE: &str = "the package files could not be read";

/// Reads a package file of at most `max` bytes for the install step (as root). The file is in the
/// user's cache folder, so neither that folder nor the file may be a symbolic link (root would
/// open whatever it points at, devices included), nobody else may write to the folder, and the
/// file must be a regular file. It is opened without blocking and without becoming the
/// controlling terminal, and checked through the open handle.
fn root_read(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let read = || -> std::io::Result<Option<Vec<u8>>> {
        let file = root_open(path)?;
        if !file.metadata()?.is_file() {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        file.take(max + 1).read_to_end(&mut bytes)?;
        Ok((bytes.len() as u64 <= max).then_some(bytes))
    };
    match read() {
        Ok(Some(bytes)) => Ok(bytes),
        Ok(None) | Err(_) => Err(ROOT_UNREADABLE.to_owned()),
    }
}

/// Opens `path` for [`root_read`]: its folder with `O_DIRECTORY | O_NOFOLLOW` (and only if no
/// one but its owner can write to it), then the file in that open folder with `O_NOFOLLOW`, so
/// neither can be swapped for a link in between.
fn root_open(path: &Path) -> std::io::Result<fs::File> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{AsRawFd, FromRawFd};
    let (Some(dir), Some(name)) = (
        path.parent().filter(|dir| !dir.as_os_str().is_empty()),
        path.file_name(),
    ) else {
        return Err(std::io::Error::other("no folder"));
    };
    let dir = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | crate::logging::NO_FOLLOW)
        .open(dir)?;
    if dir.metadata()?.permissions().mode() & 0o022 != 0 {
        return Err(std::io::Error::other("the folder is writable by others"));
    }
    let name = CString::new(name.as_bytes())?;
    let flags =
        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    // SAFETY: `name` is a valid C string and `dir` an open descriptor, both alive for the call.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` was just opened by the call above and nothing else owns it.
    Ok(unsafe { fs::File::from_raw_fd(fd) })
}

/// Writes `data` as `name` into a fresh folder in `base` that only root can change (the step
/// runs as root), runs `install` on that copy and removes the folder again.
fn install_copy(
    base: &Path,
    name: String,
    data: &[u8],
    install: impl FnOnce(&Path) -> std::io::Result<i32>,
) -> Result<i32, String> {
    let error = |error: std::io::Error| error.to_string();
    // `mkdir` fails on anything already there: the folder is new and ours.
    let mut made = None;
    for attempt in 0..100u32 {
        let dir = base.join(format!("patina-update-{}-{attempt}", std::process::id()));
        match fs::DirBuilder::new().mode(0o755).create(&dir) {
            Ok(()) => {
                made = Some(dir);
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(error(err)),
        }
    }
    let dir = made.ok_or("no folder for the package")?;
    let copy = dir.join(name);
    let result = crate::config::write_new(&copy, data)
        .and_then(|()| install(&copy))
        .map_err(error);
    let _ = fs::remove_dir_all(&dir);
    result
}

/// Fresh directory `~/.cache/patina/update` (mode 0700).
fn private_cache_dir() -> Result<PathBuf, String> {
    let base = crate::envpath::cache_home_from(
        std::env::var_os("XDG_CACHE_HOME"),
        std::env::var_os("HOME"),
    )
    .ok_or(tr("HOME is not set"))?;
    private_cache_dir_in(&base)
}

/// `<base>/patina/update`, emptied and recreated (mode 0700). `base` is an absolute directory.
fn private_cache_dir_in(base: &Path) -> Result<PathBuf, String> {
    let dir = base.join("patina").join("update");
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| {
            fill(
                tr("{path} cannot be created: {error}"),
                &[
                    ("path", &dir.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_cache_folder_is_private_and_emptied() {
        let temp = crate::test_dir::TempDir::new();
        let base = temp.path();
        let dir = private_cache_dir_in(base).unwrap();
        assert_eq!(dir, base.join("patina").join("update"));
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        fs::write(dir.join("old"), "x").unwrap();
        let again = private_cache_dir_in(base).unwrap();
        assert!(!again.join("old").exists());
    }

    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn https_clients_offer_the_hybrid_groups_first() {
        let names: Vec<_> = kx_groups().iter().map(|group| group.name()).collect();
        assert_eq!(names[0], rustls::NamedGroup::X25519MLKEM768);
        let hybrid = |name: &rustls::NamedGroup| {
            matches!(
                name,
                rustls::NamedGroup::X25519MLKEM768 | rustls::NamedGroup::secp384r1MLKEM1024
            )
        };
        let first_classical = names.iter().position(|name| !hybrid(name)).unwrap();
        assert!(names[first_classical..].iter().all(|name| !hybrid(name)));
        assert_eq!(first_classical, 2);
    }

    // Throwaway key for tests only; signature over `DATA` with the comment "Patina v0.2.1".
    const TEST_KEY: &str = "untrusted comment: minisign public key: 3E2CE19AF54525E3\nRWTjJUX1muEsPlWrMx0FYz3O2gwRx6XtYSvHNKdvGx6Ln6gLjXHl/8qN\n";
    const TEST_SIGNATURE: &str = "untrusted comment: signature\nRUTjJUX1muEsPlDnmTpRId0JpzO0AwUsK9PEk3X6T9FDCefWkuJ4OzAWjQCC8qsEkgUMISB5xbXjsNNOGO+IsAVABc2iSW/yigw=\ntrusted comment: Patina v0.2.1\n4hDZsVoHhK1AJQpjqqLlT4Zrte9/JajJuxtsONlV8vnoYJl/Z4LATCV0nAz5p4vGwxAq9ibtmaZ9mbjPcEXSCQ==\n";
    const DATA: &[u8] = b"Patina-Testinhalt\n";

    fn release_json(tag: &str, extra: &str) -> String {
        let v = tag.trim_start_matches('v');
        let base = format!("{DOWNLOAD_PREFIX}{tag}");
        let names = [
            format!("patina_{v}_amd64.deb"),
            format!("patina-{v}-1.x86_64.rpm"),
            format!("Patina-{v}-x86_64.AppImage"),
            format!("patina-{v}-1-x86_64.pkg.tar.zst"),
            format!("patina-{v}-x86_64-linux.tar.gz"),
        ];
        let assets: Vec<String> = names
            .iter()
            .flat_map(|n| [n.clone(), format!("{n}.minisig")])
            .map(|n| format!(r#"{{"name":"{n}","browser_download_url":"{base}/{n}"}}"#))
            .collect();
        format!(
            r#"{{"tag_name":"{tag}"{extra},"assets":[{}]}}"#,
            assets.join(",")
        )
    }

    #[test]
    fn versions_are_parsed_strictly() {
        assert_eq!(parse_version("0.2.1"), Some((0, 2, 1)));
        assert_eq!(parse_version("10.0.12"), Some((10, 0, 12)));
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.2.3-rc1",
            "v1.2.3",
            "1..3",
            "+1.2.3",
        ] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
        assert!(parse_version("0.10.0") > parse_version("0.9.9"));
    }

    #[test]
    fn newer_release_is_offered_per_install_kind() {
        let json = release_json("v0.2.1", "");
        let deb = parse_release(&json, "0.2.0", InstallKind::Deb)
            .unwrap()
            .unwrap();
        assert_eq!(deb.version, "0.2.1");
        let asset = deb.asset.unwrap();
        assert_eq!(asset.name, "patina_0.2.1_amd64.deb");
        assert_eq!(
            asset.signature_url,
            format!("{DOWNLOAD_PREFIX}v0.2.1/patina_0.2.1_amd64.deb.minisig")
        );

        let rpm = parse_release(&json, "0.2.0", InstallKind::Rpm)
            .unwrap()
            .unwrap();
        assert_eq!(rpm.asset.unwrap().name, "patina-0.2.1-1.x86_64.rpm");
        let image = parse_release(
            &json,
            "0.2.0",
            InstallKind::AppImage("/x/P.AppImage".into()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(image.asset.unwrap().name, "Patina-0.2.1-x86_64.AppImage");

        // The Arch package of the release updates itself.
        let pacman = parse_release(&json, "0.2.0", InstallKind::Pacman)
            .unwrap()
            .unwrap();
        assert!(pacman.installable());
        let asset = pacman.asset.unwrap();
        assert_eq!(asset.name, "patina-0.2.1-1-x86_64.pkg.tar.zst");
        assert_eq!(
            asset.url,
            format!("{DOWNLOAD_PREFIX}v0.2.1/patina-0.2.1-1-x86_64.pkg.tar.zst")
        );
        assert_eq!(asset.signature_url, format!("{}.minisig", asset.url));

        // The AUR package and manual installs only get a hint.
        let arch = parse_release(&json, "0.2.0", InstallKind::Arch)
            .unwrap()
            .unwrap();
        assert!(!arch.installable());
        assert!(arch.manual_hint().contains("AUR helper"));
        assert_eq!(arch.kind.update_command(), Some("yay -Syu patina-bin"));
        assert!(!parse_release(&json, "0.2.0", InstallKind::Manual)
            .unwrap()
            .unwrap()
            .installable());
    }

    #[test]
    fn same_older_draft_and_prerelease_are_ignored() {
        let json = release_json("v0.2.1", "");
        assert_eq!(parse_release(&json, "0.2.1", InstallKind::Deb), Ok(None));
        assert_eq!(parse_release(&json, "0.3.0", InstallKind::Deb), Ok(None));
        let draft = release_json("v0.2.1", r#","draft":true"#);
        assert_eq!(parse_release(&draft, "0.2.0", InstallKind::Deb), Ok(None));
        let pre = release_json("v0.2.1", r#","prerelease":true"#);
        assert_eq!(parse_release(&pre, "0.2.0", InstallKind::Deb), Ok(None));
        // Tags with suffixes or without a "v" are not offered.
        assert_eq!(
            parse_release(&release_json("v0.2.1-rc1", ""), "0.2.0", InstallKind::Deb),
            Ok(None)
        );
        assert_eq!(
            parse_release(&release_json("0.2.1", ""), "0.2.0", InstallKind::Deb),
            Ok(None)
        );
    }

    #[test]
    fn untrusted_download_urls_and_missing_signatures_are_rejected() {
        let evil = release_json("v0.2.1", "").replace(DOWNLOAD_PREFIX, "https://example.org/");
        assert!(parse_release(&evil, "0.2.0", InstallKind::Deb).is_err());
        let unsigned = release_json("v0.2.1", "").replace("amd64.deb.minisig", "amd64.deb.txt");
        assert!(parse_release(&unsigned, "0.2.0", InstallKind::Deb).is_err());
        assert!(parse_release(&evil, "0.2.0", InstallKind::Pacman).is_err());
        let unsigned = release_json("v0.2.1", "").replace("pkg.tar.zst.minisig", "pkg.tar.zst.txt");
        assert!(parse_release(&unsigned, "0.2.0", InstallKind::Pacman).is_err());
        // A release without the Arch package offers nothing to install.
        let without =
            release_json("v0.2.1", "").replace("-1-x86_64.pkg.tar.zst", "-1-any.pkg.tar.zst");
        assert!(parse_release(&without, "0.2.0", InstallKind::Pacman).is_err());
        assert!(parse_release("not json", "0.2.0", InstallKind::Deb).is_err());
    }

    #[test]
    fn download_urls_must_point_at_exactly_this_file_of_this_release() {
        let json = release_json("v0.2.1", "");
        let image = InstallKind::AppImage("/x/P.AppImage".into());
        // The signed tarball, renamed as the AppImage (same signed comment).
        let renamed = json.replace(
            "v0.2.1/Patina-0.2.1-x86_64.AppImage\"",
            "v0.2.1/patina-0.2.1-x86_64-linux.tar.gz\"",
        );
        assert_ne!(renamed, json);
        assert!(parse_release(&renamed, "0.2.0", image.clone()).is_err());
        let renamed_sig = json.replace(
            "v0.2.1/Patina-0.2.1-x86_64.AppImage.minisig\"",
            "v0.2.1/patina-0.2.1-x86_64-linux.tar.gz.minisig\"",
        );
        assert_ne!(renamed_sig, json);
        assert!(parse_release(&renamed_sig, "0.2.0", image.clone()).is_err());
        // A file of a different release under the trusted prefix.
        let other_tag = json.replace(
            "v0.2.1/patina_0.2.1_amd64.deb\"",
            "v0.1.0/patina_0.2.1_amd64.deb\"",
        );
        assert_ne!(other_tag, json);
        assert!(parse_release(&other_tag, "0.2.0", InstallKind::Deb).is_err());
        // Extra path parts or query strings are not accepted either.
        let query = json.replace(
            "v0.2.1/patina_0.2.1_amd64.deb\"",
            "v0.2.1/patina_0.2.1_amd64.deb?x=1\"",
        );
        assert!(parse_release(&query, "0.2.0", InstallKind::Deb).is_err());
    }

    #[test]
    fn asset_names_must_be_plain_and_fit_the_install_kind() {
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "../patina_0.2.1_amd64.deb",
            "x..y",
            "a\nb",
            "a\u{7f}b",
        ] {
            assert!(!is_safe_asset_name(bad), "{bad:?}");
        }
        assert!(is_safe_asset_name("patina_0.2.1_amd64.deb"));

        let image = InstallKind::AppImage("/x/P.AppImage".into());
        assert!(package_name_matches(
            &InstallKind::Deb,
            "patina_0.2.1_amd64.deb",
            "0.2.1"
        ));
        assert!(package_name_matches(
            &InstallKind::Rpm,
            "patina-0.2.1-1.x86_64.rpm",
            "0.2.1"
        ));
        assert!(package_name_matches(
            &InstallKind::Rpm,
            "patina-0.2.1-12.x86_64.rpm",
            "0.2.1"
        ));
        assert!(package_name_matches(
            &image,
            "Patina-0.2.1-x86_64.AppImage",
            "0.2.1"
        ));
        for name in [
            "patina-0.2.1-1-x86_64.pkg.tar.zst",
            "patina-0.2.1-12-x86_64.pkg.tar.zst",
        ] {
            assert!(
                package_name_matches(&InstallKind::Pacman, name, "0.2.1"),
                "{name}"
            );
        }
        for (kind, name) in [
            (&InstallKind::Deb, "patina_0.2.10_amd64.deb"),
            (&InstallKind::Deb, "evil-patina_0.2.1_amd64.deb"),
            (&InstallKind::Deb, "patina-0.2.1-1.x86_64.rpm"),
            (&InstallKind::Rpm, "patina-0.2.1-.x86_64.rpm"),
            (&InstallKind::Rpm, "patina-0.2.1-1/x.x86_64.rpm"),
            (&InstallKind::Rpm, "patina_0.2.1_amd64.deb"),
            (&image, "patina-0.2.1-x86_64-linux.tar.gz-x86_64.AppImage"),
            (&image, "Patina-0.2.1-x86_64.AppImage.minisig"),
            (&InstallKind::Arch, "patina_0.2.1_amd64.deb"),
            (&InstallKind::Arch, "patina-0.2.1-1-x86_64.pkg.tar.zst"),
            (&InstallKind::Pacman, "patina-0.2.1-1-any.pkg.tar.zst"),
            (&InstallKind::Pacman, "patina-0.2.1-1-x86_64.pkg.tar.xz"),
            (
                &InstallKind::Pacman,
                "patina-bin-0.2.1-1-x86_64.pkg.tar.zst",
            ),
            (&InstallKind::Pacman, "patina-0.2.1-1a-x86_64.pkg.tar.zst"),
            (&InstallKind::Pacman, "patina-0.2.1--x86_64.pkg.tar.zst"),
            (&InstallKind::Pacman, "patina-0.2.1-1/x-x86_64.pkg.tar.zst"),
            (&InstallKind::Pacman, "patina-0.2.10-1-x86_64.pkg.tar.zst"),
            (&InstallKind::Pacman, "patina-0.2.1-1.x86_64.rpm"),
            (&InstallKind::Pacman, "patina-0.2.1-x86_64-linux.tar.gz"),
            (&InstallKind::Rpm, "patina-0.2.1-1-x86_64.pkg.tar.zst"),
        ] {
            assert!(
                !package_name_matches(kind, name, "0.2.1"),
                "{kind:?} {name}"
            );
        }

        // A release whose only "AppImage" is a renamed other file offers nothing to install.
        let json = release_json("v0.2.1", "").replace(
            "Patina-0.2.1-x86_64.AppImage",
            "Patina-0.2.1-x86_64.tar.gz-x86_64.AppImage",
        );
        assert!(parse_release(&json, "0.2.0", image).is_err());
        let json = release_json("v0.2.1", "")
            .replace("patina_0.2.1_amd64.deb", "..%2Fpatina_0.2.1_amd64.deb");
        assert!(parse_release(&json, "0.2.0", InstallKind::Deb).is_err());
    }

    #[test]
    fn package_contents_must_fit_the_install_kind() {
        let image = InstallKind::AppImage("/x/P.AppImage".into());
        let mut appimage = b"\x7fELF\x02\x01\x01\x00AI\x02\x00\x00\x00\x00\x00".to_vec();
        appimage.extend_from_slice(&[0; 64]);
        let plain_elf = b"\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00".to_vec();
        let deb =
            b"!<arch>\ndebian-binary   1342943816  0     0     100644  4         `\n2.0\n".to_vec();
        let rpm = b"\xed\xab\xee\xdb\x03\x00\x00\x00".to_vec();
        let tarball = b"\x1f\x8b\x08\x00\x00\x00\x00\x00".to_vec();
        let zstd = b"\x28\xb5\x2f\xfd\x04\x58\x00\x00".to_vec();

        assert_eq!(check_format(&image, &appimage), Ok(()));
        assert_eq!(check_format(&InstallKind::Deb, &deb), Ok(()));
        assert_eq!(check_format(&InstallKind::Rpm, &rpm), Ok(()));
        for data in [
            &plain_elf,
            &deb,
            &rpm,
            &tarball,
            &b"\x7fELF"[..].to_vec(),
            &Vec::new(),
        ] {
            assert!(check_format(&image, data).is_err());
        }
        for data in [&appimage, &rpm, &tarball] {
            assert!(check_format(&InstallKind::Deb, data).is_err());
        }
        for data in [&appimage, &deb, &tarball, &zstd] {
            assert!(check_format(&InstallKind::Rpm, data).is_err());
        }
        assert_eq!(check_format(&InstallKind::Pacman, &zstd), Ok(()));
        for data in [&appimage, &deb, &rpm, &tarball, &Vec::new()] {
            assert!(check_format(&InstallKind::Pacman, data).is_err());
        }
        assert!(check_format(&InstallKind::Deb, &zstd).is_err());
        assert!(check_format(&InstallKind::Arch, &zstd).is_err());
        assert!(check_format(&InstallKind::Manual, &appimage).is_err());
    }

    #[test]
    fn appimage_is_only_detected_when_running_from_it() {
        let temp = crate::test_dir::TempDir::new();
        let dir = temp.path();
        fs::create_dir_all(dir.join("usr/bin")).unwrap();
        let dir = fs::canonicalize(dir).unwrap();
        let exe = dir.join("usr/bin/patina");
        let image = OsStr::new("/home/u/Patina.AppImage");
        let appdir = dir.as_os_str();
        assert_eq!(
            appimage_path(Some(image), Some(appdir), &exe),
            Some(PathBuf::from("/home/u/Patina.AppImage"))
        );
        // Inherited from a shell inside the AppImage, but running from a package.
        assert_eq!(
            appimage_path(Some(image), Some(appdir), Path::new("/usr/bin/patina")),
            None
        );
        // APPDIR missing or empty, APPIMAGE missing, empty or relative.
        assert_eq!(appimage_path(Some(image), None, &exe), None);
        assert_eq!(appimage_path(Some(image), Some(OsStr::new("")), &exe), None);
        assert_eq!(appimage_path(None, Some(appdir), &exe), None);
        assert_eq!(
            appimage_path(Some(OsStr::new("")), Some(appdir), &exe),
            None
        );
        assert_eq!(
            appimage_path(Some(OsStr::new("Patina.AppImage")), Some(appdir), &exe),
            None
        );
        // "/" contains everything and proves nothing.
        assert_eq!(
            appimage_path(Some(image), Some(OsStr::new("/")), &exe),
            None
        );
        // A prefix that is not a path component does not count.
        let mut sibling = dir.as_os_str().to_owned();
        sibling.push("-other/usr/bin/patina");
        assert_eq!(
            appimage_path(Some(image), Some(appdir), Path::new(&sibling)),
            None
        );
    }

    /// A package folder of a pacman database.
    fn pacman_package(db: &Path, folder: &str, name: &str, files: &[&str]) {
        let dir = db.join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("desc"),
            format!("%NAME%\n{name}\n\n%VERSION%\n0.8.0-1\n\n%ARCH%\nx86_64\n"),
        )
        .unwrap();
        let mut list = String::from("%FILES%\n");
        for file in files {
            list.push_str(file);
            list.push('\n');
        }
        fs::write(dir.join("files"), list).unwrap();
    }

    #[test]
    fn a_program_file_replaced_by_an_upgrade_is_still_found_by_its_path() {
        let temp = crate::test_dir::TempDir::new();
        let file = temp.path().join("patina");
        fs::write(&file, b"new").unwrap();
        let mark = temp.path().join("patina (deleted)");
        assert_eq!(without_deleted_mark(mark.clone()), file);
        assert_eq!(without_deleted_mark(file.clone()), file);
        // A file that really has this name (and nothing else is there) stays as it is.
        fs::remove_file(&file).unwrap();
        fs::write(&mark, b"x").unwrap();
        assert_eq!(without_deleted_mark(mark.clone()), mark);
        // Nothing to strip: unchanged.
        let other = temp.path().join("gone");
        assert_eq!(without_deleted_mark(other.clone()), other);
    }

    #[test]
    fn the_pacman_database_tells_the_arch_package_apart() {
        let temp = crate::test_dir::TempDir::new();
        let db = temp.path().join("local");
        let exe = Path::new("/usr/bin/patina");
        assert_eq!(pacman_owner(&db, exe), None, "no database");
        fs::create_dir_all(&db).unwrap();
        assert_eq!(pacman_owner(&db, exe), None, "empty database");
        pacman_package(
            &db,
            "bash-5.2-1",
            "bash",
            &["usr/", "usr/bin/", "usr/bin/bash"],
        );
        pacman_package(
            &db,
            "patina-0.8.0-1",
            "patina",
            &[
                "usr/",
                "usr/bin/",
                "usr/bin/patina",
                "usr/share/doc/patina/README.md",
            ],
        );
        assert_eq!(pacman_owner(&db, exe).as_deref(), Some("patina"));
        assert_eq!(
            pacman_owner(&db, Path::new("/usr/bin/bash")),
            None,
            "not a patina folder"
        );
        assert_eq!(
            pacman_owner(&db, Path::new("/opt/patina")),
            None,
            "not listed"
        );
        assert_eq!(
            pacman_owner(&db, Path::new("usr/bin/patina")),
            None,
            "relative"
        );
        assert_eq!(
            pacman_owner(&db, Path::new("/usr/bin")),
            None,
            "only whole lines count"
        );

        // The AUR package instead.
        let aur = temp.path().join("aur");
        pacman_package(
            &aur,
            "patina-bin-0.7.1-1",
            "patina-bin",
            &["usr/bin/patina"],
        );
        assert_eq!(pacman_owner(&aur, exe).as_deref(), Some("patina-bin"));

        // A broken entry: no name, an oversized list, a folder instead of a file.
        let broken = temp.path().join("broken");
        pacman_package(&broken, "patina-0.8.0-1", "patina", &["usr/bin/patina"]);
        fs::write(broken.join("patina-0.8.0-1/desc"), "%VERSION%\n0.8.0-1\n").unwrap();
        assert_eq!(pacman_owner(&broken, exe), None);
        fs::write(broken.join("patina-0.8.0-1/desc"), "%NAME%\n\n").unwrap();
        assert_eq!(pacman_owner(&broken, exe), None, "an empty name");
        fs::write(
            broken.join("patina-0.8.0-1/files"),
            "usr/bin/patina\n".repeat((MAX_PACMAN_FILE_BYTES / 10) as usize),
        )
        .unwrap();
        assert_eq!(pacman_owner(&broken, exe), None, "too large");
        fs::remove_file(broken.join("patina-0.8.0-1/files")).unwrap();
        fs::create_dir(broken.join("patina-0.8.0-1/files")).unwrap();
        assert_eq!(pacman_owner(&broken, exe), None);
        // Nothing of this reads through a program: the real database path is absolute.
        assert!(Path::new(PACMAN_DB).is_absolute());
    }

    /// A folder standing in for `/` with `files` (path below it, contents), and the package
    /// manager `repo_tool` sees for `kind` there.
    fn repo_tool_with(kind: &InstallKind, files: &[(&str, &[u8])]) -> Option<RepoTool> {
        let temp = crate::test_dir::TempDir::new();
        for (path, contents) in files {
            let path = temp.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        repo_tool(temp.path(), kind)
    }

    const APT_SOURCES: &str = "Types: deb\nURIs: https://chrweiss123.github.io/patina/apt\nSuites: stable\nComponents: main\nArchitectures: amd64\nSigned-By: /etc/apt/keyrings/patina.asc\n";
    const DNF_REPO: &str = "[patina]\nname=Patina\nbaseurl=https://chrweiss123.github.io/patina/rpm\nenabled=1\ngpgcheck=1\nrepo_gpgcheck=1\ngpgkey=https://chrweiss123.github.io/patina/patina-repo.asc\n";
    const PACMAN_CONF: &str = "[options]\nArchitecture = auto\n\n[core]\nInclude = /etc/pacman.d/mirrorlist\n\n[patina]\nSigLevel = Required\nServer = https://chrweiss123.github.io/patina/arch/$arch\n";

    #[test]
    fn repository_setup_is_recognised_per_package_manager() {
        let deb = &InstallKind::Deb;
        let rpm = &InstallKind::Rpm;
        let pacman = &InstallKind::Pacman;
        for kind in [deb, rpm, pacman] {
            assert_eq!(repo_tool_with(kind, &[]), None, "{kind:?}");
        }

        // apt: the README's source file, or what apt fetched from the repository.
        let sources = "etc/apt/sources.list.d/patina.sources";
        let list = "etc/apt/sources.list.d/patina.list";
        let apt = Some(RepoTool::Apt);
        assert_eq!(
            repo_tool_with(deb, &[(sources, APT_SOURCES.as_bytes())]),
            apt
        );
        let off = format!("{APT_SOURCES}Enabled: no\n");
        assert_eq!(repo_tool_with(deb, &[(sources, off.as_bytes())]), None);
        // Every value apt reads as false switches the source off.
        for value in [
            " No ", "false", "FALSE", "off", "0", "00", "disable", "without",
        ] {
            let off = format!("{APT_SOURCES} enabled : {value}\n");
            assert_eq!(
                repo_tool_with(deb, &[(sources, off.as_bytes())]),
                None,
                "{value}"
            );
        }
        for value in ["yes", "true", "on", "1", "enable"] {
            let on = format!("{APT_SOURCES}Enabled: {value}\n");
            assert_eq!(
                repo_tool_with(deb, &[(sources, on.as_bytes())]),
                apt,
                "{value}"
            );
        }
        // A file that cannot be read (here: not text) counts by its name.
        assert_eq!(repo_tool_with(deb, &[(sources, &b"\xff\xfe"[..])]), apt);
        let line = "deb [signed-by=/etc/apt/keyrings/patina.asc] https://chrweiss123.github.io/patina/apt stable main\n";
        assert_eq!(repo_tool_with(deb, &[(list, line.as_bytes())]), apt);
        let commented = format!("# {line}");
        assert_eq!(repo_tool_with(deb, &[(list, commented.as_bytes())]), None);
        let lists = "var/lib/apt/lists/chrweiss123.github.io_patina_apt_dists_stable_InRelease";
        assert_eq!(repo_tool_with(deb, &[(lists, &b""[..])]), apt);
        let other = "var/lib/apt/lists/deb.debian.org_debian_dists_bookworm_InRelease";
        assert_eq!(repo_tool_with(deb, &[(other, &b""[..])]), None);
        let other = "etc/apt/sources.list.d/debian.sources";
        assert_eq!(
            repo_tool_with(deb, &[(other, APT_SOURCES.as_bytes())]),
            None
        );

        // dnf: the README's .repo file, or any .repo file with the repository's URL.
        let own = "etc/yum.repos.d/patina.repo";
        let dnf = Some(RepoTool::Dnf);
        assert_eq!(repo_tool_with(rpm, &[(own, DNF_REPO.as_bytes())]), dnf);
        let off = DNF_REPO.replace("enabled=1", "enabled = 0");
        assert_eq!(repo_tool_with(rpm, &[(own, off.as_bytes())]), None);
        let off = DNF_REPO.replace("enabled=1", "Enabled=False");
        assert_eq!(repo_tool_with(rpm, &[(own, off.as_bytes())]), None);
        assert_eq!(repo_tool_with(rpm, &[(own, &b"\xff\xfe"[..])]), dnf);
        assert_eq!(
            repo_tool_with(rpm, &[(own, &b""[..])]),
            None,
            "nothing set up"
        );
        let other = "etc/yum.repos.d/other.repo";
        let named = "[mine]\nbaseurl=https://chrweiss123.github.io/patina/rpm\n";
        assert_eq!(repo_tool_with(rpm, &[(other, named.as_bytes())]), dnf);
        let commented = "[mine]\n#baseurl=https://chrweiss123.github.io/patina/rpm\n";
        assert_eq!(repo_tool_with(rpm, &[(other, commented.as_bytes())]), None);
        let off = format!("{named}enabled=0\n");
        assert_eq!(repo_tool_with(rpm, &[(other, off.as_bytes())]), None);
        // Another section switched off does not matter.
        let two = format!("[a]\nbaseurl=https://example.org/\nenabled=0\n\n{named}");
        assert_eq!(repo_tool_with(rpm, &[(other, two.as_bytes())]), dnf);
        let text = "etc/yum.repos.d/other.repo.rpmsave";
        assert_eq!(repo_tool_with(rpm, &[(text, named.as_bytes())]), None);

        // pacman: the section [patina] in pacman.conf.
        let conf = "etc/pacman.conf";
        let section = Some(RepoTool::Pacman);
        assert_eq!(
            repo_tool_with(pacman, &[(conf, PACMAN_CONF.as_bytes())]),
            section
        );
        let indented = PACMAN_CONF.replace("[patina]", "  [patina]  ");
        assert_eq!(
            repo_tool_with(pacman, &[(conf, indented.as_bytes())]),
            section
        );
        for other in ["#[patina]", "[patina-testing]", "[patina-bin]"] {
            let changed = PACMAN_CONF.replace("[patina]", other);
            assert_eq!(
                repo_tool_with(pacman, &[(conf, changed.as_bytes())]),
                None,
                "{other}"
            );
        }
    }

    #[test]
    fn repository_files_of_another_manager_do_not_count() {
        let everything: &[(&str, &[u8])] = &[
            (
                "etc/apt/sources.list.d/patina.sources",
                APT_SOURCES.as_bytes(),
            ),
            ("etc/yum.repos.d/patina.repo", DNF_REPO.as_bytes()),
            ("etc/pacman.conf", PACMAN_CONF.as_bytes()),
        ];
        assert_eq!(
            repo_tool_with(&InstallKind::Deb, &everything[2..]),
            None,
            "a .deb with pacman's repository"
        );
        assert_eq!(repo_tool_with(&InstallKind::Rpm, &everything[..1]), None);
        assert_eq!(repo_tool_with(&InstallKind::Pacman, &everything[..2]), None);
        // The AUR package, an AppImage and manual installs keep their behaviour.
        for kind in [
            InstallKind::Arch,
            InstallKind::Manual,
            InstallKind::AppImage("/x/P.AppImage".into()),
            InstallKind::Repo(RepoTool::Apt),
        ] {
            assert_eq!(repo_tool_with(&kind, everything), None, "{kind:?}");
        }
    }

    #[test]
    fn repository_installs_get_a_hint_and_no_package() {
        let json = release_json("v0.2.1", "");
        let zstd = b"\x28\xb5\x2f\xfd\x04\x58\x00\x00".to_vec();
        let deb = b"!<arch>\ndebian-binary   1342943816  0     0     100644  4         `\n2.0\n";
        for (tool, command) in [
            (RepoTool::Apt, "sudo apt update && sudo apt install patina"),
            (RepoTool::Dnf, "sudo dnf upgrade patina"),
            (RepoTool::Pacman, "sudo pacman -Syu patina"),
        ] {
            let kind = InstallKind::Repo(tool);
            let offer = parse_release(&json, "0.2.0", kind.clone())
                .unwrap()
                .unwrap();
            assert_eq!(offer.version, "0.2.1");
            assert_eq!(offer.asset, None);
            assert!(!offer.installable());
            let hint = offer.manual_hint();
            assert!(hint.contains("package repository"), "{hint}");
            assert_eq!(offer.kind.update_command(), Some(command));
            assert!(install_quietly(&offer).is_err());
            for name in [
                "patina_0.2.1_amd64.deb",
                "patina-0.2.1-1.x86_64.rpm",
                "patina-0.2.1-1-x86_64.pkg.tar.zst",
            ] {
                assert!(!package_name_matches(&kind, name, "0.2.1"), "{name}");
            }
            assert!(check_format(&kind, &zstd).is_err());
            assert!(check_format(&kind, deb).is_err());
            // Same or older: nothing to say.
            assert_eq!(parse_release(&json, "0.2.1", kind), Ok(None));
        }
    }

    #[test]
    fn newer_versions_are_recognized() {
        assert!(is_newer("0.2.1", "0.2.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.2.1", "0.2.1"));
        assert!(!is_newer("0.2.0", "0.2.1"));
        assert!(!is_newer("garbage", "0.2.1"));
        assert!(!is_newer("0.2.1", "garbage"));
    }

    #[test]
    fn a_release_candidate_is_updated_to_its_release() {
        // Installed 1.0.0-rc.1: the release 1.0.0 and later ones are newer, nothing before.
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(is_newer("1.0.0", "1.0.0-rc.12"));
        assert!(is_newer("1.0.1", "1.0.0-rc.1"));
        assert!(is_newer("1.1.0", "1.0.0-rc.2"));
        assert!(!is_newer("0.13.0", "1.0.0-rc.1"));
        assert!(!is_newer("0.13.5", "1.0.0-rc.1"));
        // A plain version is not newer than itself.
        assert!(!is_newer("1.0.0", "1.0.0"));
        // Only releases are offered: a candidate is never newer, whatever is installed.
        assert!(!is_newer("1.0.0-rc.2", "1.0.0-rc.1"));
        assert!(!is_newer("1.0.0-rc.1", "0.13.0"));
        // Other suffixes of the installed version stay unreadable.
        for installed in [
            "1.0.0-rc",
            "1.0.0-rc.",
            "1.0.0-rc1",
            "1.0.0-rc.x",
            "1.0.0-rc.1.2",
            "1.0.0-rc.+1",
            "1.0.0-beta",
            "1.0.0-alpha1",
            "1.0.0-Alpha.1",
            "1.0.0-gamma.1",
            "1.0.0-dev.1",
            "1.0.0-alpha.1-rc.1",
            "1.0.0+build",
            "1.0.0-rc.1+build",
            "1.0-rc.1",
            "-rc.1",
            "-alpha.1",
            "1.0.0-rc.99999999999999999999999",
        ] {
            assert!(!is_newer("2.0.0", installed), "{installed}");
            assert_eq!(parse_installed(installed), None, "{installed}");
        }
        // The running version is always readable, also when it is a pre-release.
        assert!(parse_installed(env!("CARGO_PKG_VERSION")).is_some());

        // The release check of an installed candidate offers the release with its package.
        let found = parse_release(&release_json("v1.0.0", ""), "1.0.0-rc.1", InstallKind::Deb)
            .unwrap()
            .unwrap();
        assert_eq!(found.version, "1.0.0");
        assert_eq!(found.asset.unwrap().name, "patina_1.0.0_amd64.deb");
        assert_eq!(
            parse_release(&release_json("v0.13.0", ""), "1.0.0-rc.1", InstallKind::Deb),
            Ok(None)
        );
    }

    #[test]
    fn an_alpha_or_beta_is_updated_to_its_release() {
        // Installed 2.0.0-alpha.1: the release 2.0.0 and later ones are newer, 1.x is not.
        assert!(is_newer("2.0.0", "2.0.0-alpha.1"));
        assert!(is_newer("2.0.0", "2.0.0-beta.3"));
        assert!(is_newer("2.0.1", "2.0.0-alpha.1"));
        assert!(is_newer("2.1.0", "2.0.0-beta.1"));
        assert!(!is_newer("1.0.0", "2.0.0-alpha.1"));
        assert!(!is_newer("1.9.9", "2.0.0-beta.1"));
        // Pre-releases are never offered, also not a later stage of the same version.
        assert!(!is_newer("2.0.0-beta.1", "2.0.0-alpha.1"));
        assert!(!is_newer("2.0.0-rc.1", "2.0.0-alpha.1"));
        assert!(!is_newer("2.0.0-alpha.1", "1.0.0"));
        // The installed version is read with its stage and number.
        assert_eq!(
            parse_installed("2.0.0-alpha.1"),
            Some(((2, 0, 0), Stage::Alpha(1)))
        );
        assert_eq!(
            parse_installed("2.0.0-beta.12"),
            Some(((2, 0, 0), Stage::Beta(12)))
        );
        assert_eq!(
            parse_installed("1.0.0-rc.2"),
            Some(((1, 0, 0), Stage::Rc(2)))
        );
        assert_eq!(parse_installed("2.0.0"), Some(((2, 0, 0), Stage::Release)));
        // A pre-release version like the coming one reads, whatever Cargo.toml says now.
        assert!(parse_installed("2.0.0-alpha.1").is_some());

        // The release check of an installed alpha offers the release with its package.
        let found = parse_release(
            &release_json("v2.0.0", ""),
            "2.0.0-alpha.1",
            InstallKind::Deb,
        )
        .unwrap()
        .unwrap();
        assert_eq!(found.version, "2.0.0");
        assert_eq!(found.asset.unwrap().name, "patina_2.0.0_amd64.deb");
        assert_eq!(
            parse_release(
                &release_json("v1.0.0", ""),
                "2.0.0-alpha.1",
                InstallKind::Deb
            ),
            Ok(None)
        );
    }

    #[test]
    fn a_1_0_install_is_offered_2_0_0_and_never_a_pre_release_of_it() {
        let release = release_json("v2.0.0", "");
        for installed in ["1.0.0", "1.0.1"] {
            for (kind, package) in [
                (InstallKind::Deb, "patina_2.0.0_amd64.deb"),
                (InstallKind::Rpm, "patina-2.0.0-1.x86_64.rpm"),
                (InstallKind::Pacman, "patina-2.0.0-1-x86_64.pkg.tar.zst"),
                (
                    InstallKind::AppImage("/x/P.AppImage".into()),
                    "Patina-2.0.0-x86_64.AppImage",
                ),
            ] {
                let found = parse_release(&release, installed, kind).unwrap().unwrap();
                assert_eq!(found.version, "2.0.0", "{installed}");
                assert_eq!(found.asset.unwrap().name, package, "{installed}");
            }
            let hint = parse_release(&release, installed, InstallKind::Arch)
                .unwrap()
                .unwrap();
            assert_eq!(hint.version, "2.0.0");
            assert!(!hint.installable());
            // A pre-release of 2.0.0 is never offered to a 1.0 install, flagged or not.
            for tag in ["v2.0.0-beta.2", "v2.0.0-alpha.1", "v2.0.0-rc.1"] {
                for extra in ["", r#","prerelease":true"#] {
                    assert_eq!(
                        parse_release(&release_json(tag, extra), installed, InstallKind::Deb),
                        Ok(None),
                        "{installed} {tag} {extra}"
                    );
                }
            }
        }
        // An installed beta gets 2.0.0 as well; 2.0.0 itself is offered nothing older.
        assert!(parse_release(&release, "2.0.0-beta.2", InstallKind::Rpm)
            .unwrap()
            .is_some());
        assert_eq!(
            parse_release(&release_json("v1.0.1", ""), "2.0.0", InstallKind::Deb),
            Ok(None)
        );
    }

    #[test]
    fn pre_releases_sort_alpha_beta_rc_then_the_release() {
        let order = [
            "1.0.0",
            "2.0.0-alpha.1",
            "2.0.0-alpha.2",
            "2.0.0-alpha.10",
            "2.0.0-beta.1",
            "2.0.0-rc.1",
            "2.0.0-rc.2",
            "2.0.0",
            "2.0.1-alpha.1",
            "2.0.1",
        ];
        let parsed: Vec<_> = order
            .iter()
            .map(|text| parse_installed(text).expect(text))
            .collect();
        for (pair, texts) in parsed.windows(2).zip(order.windows(2)) {
            assert!(pair[0] < pair[1], "{} < {}", texts[0], texts[1]);
        }
        assert!(Stage::Alpha(9) < Stage::Beta(1));
        assert!(Stage::Beta(9) < Stage::Rc(1));
        assert!(Stage::Rc(u64::MAX) < Stage::Release);
    }

    #[test]
    fn embedded_public_key_is_valid() {
        PublicKey::decode(PUBLIC_KEY).expect("assets/minisign.pub must be valid");
    }

    #[test]
    fn valid_signature_is_accepted() {
        assert_eq!(
            verify_with(TEST_KEY, DATA, TEST_SIGNATURE, "v0.2.1"),
            Ok(())
        );
    }

    #[test]
    fn tampered_or_foreign_packages_are_rejected() {
        // Tampered data
        assert!(verify_with(TEST_KEY, b"Patina-Testinhalt!\n", TEST_SIGNATURE, "v0.2.1").is_err());
        // Signature for a different release (swapping in an old package)
        let err = verify_with(TEST_KEY, DATA, TEST_SIGNATURE, "v0.3.0").unwrap_err();
        assert!(err.contains("different release"), "{err}");
        // Wrong key (the real built-in one does not match the throwaway test key)
        assert!(verify_with(PUBLIC_KEY, DATA, TEST_SIGNATURE, "v0.2.1").is_err());
        // Corrupted signature
        assert!(verify_with(TEST_KEY, DATA, "garbage", "v0.2.1").is_err());
        let mangled = TEST_SIGNATURE.replace(
            "trusted comment: Patina v0.2.1",
            "trusted comment: Patina v9.9.9",
        );
        assert!(verify_with(TEST_KEY, DATA, &mangled, "v9.9.9").is_err());
    }

    #[test]
    fn packages_are_installed_by_programs_with_an_absolute_path() {
        for program in [PKEXEC, APT, DNF, PACMAN, PATINA, ROOT_COPIES] {
            assert!(Path::new(program).is_absolute(), "{program}");
        }
        // A missing program: an error before anything is written or started.
        let error = all_found(&["/bin/sh", "/nonexistent/apt"]).unwrap_err();
        assert!(error.contains("/nonexistent/apt"), "{error}");
        assert!(all_found(&["/bin/sh"]).is_ok());
        // pkexec itself is not looked up in PATH either.
        assert!(!include_str!("updater.rs").contains(concat!("Command::new(\"", "pkexec")));
    }

    #[test]
    fn the_install_step_runs_only_for_its_own_command_line() {
        let args = |list: &[&str]| {
            list.iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
                .into_iter()
        };
        assert_eq!(root_install_from_args(args(&[])), None);
        assert_eq!(root_install_from_args(args(&["--version"])), None);
        assert_eq!(
            root_install_from_args(args(&["--new-instance", ROOT_INSTALL])),
            None
        );
        assert_eq!(
            root_install_from_args(args(&[ROOT_INSTALL, "deb"])),
            Some(2)
        );
        // Checked before anything is installed: a package that is not there ends it.
        let missing = [
            ROOT_INSTALL,
            "deb",
            "v999.0.0",
            "/nonexistent/patina_999.0.0_amd64.deb",
            "/nonexistent/patina_999.0.0_amd64.deb.minisig",
        ];
        assert_eq!(root_install_from_args(args(&missing)), Some(1));
    }

    #[test]
    fn the_install_step_checks_the_files_again() {
        let temp = crate::test_dir::TempDir::new();
        let dir = temp.path();
        let package = dir.join("patina_0.2.1_amd64.deb");
        let signature = dir.join("patina_0.2.1_amd64.deb.minisig");
        fs::write(&package, DATA).unwrap();
        fs::write(&signature, TEST_SIGNATURE).unwrap();
        let check = |kind: &str, tag: &str, current: &str, package: &Path| {
            root_checked(
                TEST_KEY,
                current,
                OsStr::new(kind),
                OsStr::new(tag),
                package,
                &signature,
            )
            .map(|(kind, name, _)| (kind, name))
        };
        // Signature, release, version and name pass; the test data is no Debian package.
        let not_a_package = tr("The downloaded file is not a package for this installation");
        assert_eq!(
            check("deb", "v0.2.1", "0.2.0", package.as_path()),
            Err(not_a_package.to_owned())
        );
        // Not newer than the installed version, an unknown kind, a name of another kind.
        let error = check("deb", "v0.2.1", "0.2.1", package.as_path()).unwrap_err();
        assert!(error.contains("not newer"), "{error}");
        assert!(check("apt", "v0.2.1", "0.2.0", package.as_path()).is_err());
        assert!(check("rpm", "v0.2.1", "0.2.0", package.as_path()).is_err());
        assert!(check("deb", "0.2.1", "0.2.0", package.as_path()).is_err());
        // The signature of another release.
        let other = dir.join("patina_0.2.2_amd64.deb");
        fs::write(&other, DATA).unwrap();
        let error = check("deb", "v0.2.2", "0.2.0", other.as_path()).unwrap_err();
        assert_ne!(error, not_a_package);
        // Another file put in the package's place: the signature does not fit.
        fs::write(&package, b"!<arch>\ndebian-binary other").unwrap();
        let error = check("deb", "v0.2.1", "0.2.0", package.as_path()).unwrap_err();
        assert_ne!(error, not_a_package);
    }

    #[test]
    fn the_install_step_follows_no_links_and_names_nothing_it_found() {
        use std::os::unix::fs::symlink;
        let temp = crate::test_dir::TempDir::new();
        let dir = temp.path().join("update");
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let file = dir.join("patina_0.2.1_amd64.deb");
        fs::write(&file, DATA).unwrap();
        assert_eq!(root_read(&file, DATA.len() as u64).unwrap(), DATA);
        let unreadable = Err(ROOT_UNREADABLE.to_owned());
        // Larger than allowed, missing, not a regular file.
        assert_eq!(root_read(&file, DATA.len() as u64 - 1), unreadable);
        assert_eq!(root_read(&dir.join("missing.deb"), 10), unreadable);
        fs::create_dir(dir.join("folder.deb")).unwrap();
        assert_eq!(root_read(&dir.join("folder.deb"), 10), unreadable);
        // The file is a link (to a regular file here; it could be a device).
        let link = dir.join("link.deb");
        symlink(&file, &link).unwrap();
        assert!(fs::read(&link).is_ok());
        assert_eq!(root_read(&link, 1 << 20), unreadable);
        // The folder is a link.
        let linked_dir = temp.path().join("linked");
        symlink(&dir, &linked_dir).unwrap();
        let through_link = linked_dir.join("patina_0.2.1_amd64.deb");
        assert!(fs::read(&through_link).is_ok());
        assert_eq!(root_read(&through_link, 1 << 20), unreadable);
        // Others may write to the folder.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o770)).unwrap();
        assert_eq!(root_read(&file, 1 << 20), unreadable);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(root_read(&file, 1 << 20).is_ok());
        // The whole step does not name the path either.
        let error = root_checked(
            TEST_KEY,
            "0.2.0",
            OsStr::new("deb"),
            OsStr::new("v0.2.1"),
            &through_link,
            &dir.join("missing.minisig"),
        )
        .unwrap_err();
        assert_eq!(error, ROOT_UNREADABLE);
        assert!(!error.contains("update"), "{error}");
    }

    #[test]
    fn the_install_step_installs_a_copy_in_a_new_folder() {
        let temp = crate::test_dir::TempDir::new();
        let base = temp.path();
        let pid = std::process::id();
        // Something already there under the first name is never used.
        fs::create_dir(base.join(format!("patina-update-{pid}-0"))).unwrap();
        let mut seen = None;
        let code = install_copy(base, "patina_0.2.1_amd64.deb".into(), DATA, |copy| {
            seen = Some((copy.to_owned(), fs::read(copy)?));
            Ok(7)
        });
        assert_eq!(code, Ok(7));
        let (copy, bytes) = seen.unwrap();
        let folder = base.join(format!("patina-update-{pid}-1"));
        assert_eq!(copy, folder.join("patina_0.2.1_amd64.deb"));
        assert_eq!(bytes, DATA);
        assert!(!folder.exists(), "removed afterwards");
        // A failed install is told, and its folder goes too.
        let failed = install_copy(base, "x.deb".into(), DATA, |_| {
            Err(std::io::Error::other("no"))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read_dir(base).unwrap().count(), 1);
    }

    #[test]
    fn replace_file_swaps_atomically_and_keeps_mode() {
        let temp = crate::test_dir::TempDir::new();
        let dir = temp.path();
        let target = dir.join("Patina.AppImage");
        fs::write(&target, b"old").unwrap();
        replace_file(&target, b"new").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert!(!dir.join("Patina.AppImage.new").exists());
        // Unwritable target: error, and the original stays untouched.
        let missing = dir.join("missing").join("P.AppImage");
        assert!(replace_file(&missing, b"x").is_err());
    }

    /// Small HTTP server that serves a fixed response per connection.
    fn serve(routes: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let body = routes
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, b)| b.clone());
                let head = if body.is_some() {
                    "200 OK"
                } else {
                    "404 Not Found"
                };
                let body = body.unwrap_or_default();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });
        format!("http://{addr}")
    }

    /// A server that answers `/start` with `status` and the `Location` given; everything else with
    /// a plain 200 (counted in the second value).
    fn serve_redirect(status: &'static str, location: String) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                counted.fetch_add(1, Ordering::SeqCst);
                let response = if request.contains("GET /start") || request.contains("GET /loop") {
                    let to = if request.contains("GET /loop") {
                        "/loop"
                    } else {
                        location.as_str()
                    };
                    format!("HTTP/1.1 {status}\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_owned()
                };
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (format!("http://{addr}"), hits)
    }

    #[test]
    fn redirect_targets_must_be_https_github_release_hosts() {
        for ok in [
            "https://github.com/chrweiss123/patina/releases/download/v3.3.0/a",
            "https://objects.githubusercontent.com/x?sig=1",
            "https://release-assets.githubusercontent.com/github-production-release-asset/1",
            "https://GitHub.com:443/x",
            "https://api.github.com/repositories/1/releases/latest",
        ] {
            assert_eq!(redirect_allowed(ok), Ok(()), "{ok}");
        }
        for bad in [
            "http://github.com/x",
            "https://example.org/x",
            "https://github.com.evil.example/x",
            "https://evilgithub.com/x",
            "https://github.com@evil.example/x",
            "https://evil.example@github.com/x",
            "https://github.com:8443/x",
            "https://github.com./x",
            "https://127.0.0.1/x",
            "https://[::1]/x",
            "https://140.82.112.3/x",
            "https://2130706433/x",
            "https://githubusercontent.com/x",
            "https://raw.githubusercontent.com/x",
            "ftp://github.com/x",
            "//github.com/x",
            "/x",
            "",
        ] {
            assert!(redirect_allowed(bad).is_err(), "{bad}");
        }
        // The message names nothing of the target.
        assert!(!redirect_allowed("https://evil.example/secret")
            .unwrap_err()
            .contains("evil"));
    }

    #[test]
    fn odd_spellings_cannot_smuggle_another_host_past_the_redirect_list() {
        // What the checker reads is what the client connects to (one parser for both), and
        // whatever the parser does not take as plain is refused.
        for bad in [
            "https://evil.example\\@github.com/x",
            "https://github.com\\@evil.example/x",
            "https://evil.example#@github.com/x",
            "https://evil.example?@github.com/x",
            "https://github.com:443@evil.example/x",
            "https://github.com:443:8080/x",
            "https://github.com:0/x",
            "https://github.com%2eevil.example/x",
            "https://github%2ecom/x",
            "https://github.com%00.evil.example/x",
            "https://github.com\t.evil.example/x",
            "https://github.com /x",
            "https://\u{ff47}ithub.com/x",
            "https://github.com\u{2024}evil.example/x",
            "https://github.com。evil.example/x",
            "https://xn--github-3ya.com/x",
            "https:github.com/x",
            "https:///github.com/x",
            "https:/github.com/x",
            "HTTPS://evil.example/x",
            "https://api.github.com.evil.example/x",
            "https://.github.com/x",
            "https://objects.githubusercontent.com.evil.example/x",
            "https://[::ffff:140.82.112.3]/x",
            "https://0x8c.0x52.0x70.0x03/x",
            "https://github.com.:443/x",
            "https://user@github.com/x",
            ":@github.com",
        ] {
            assert!(redirect_allowed(bad).is_err(), "{bad:?}");
        }
        // Mixed case and the explicit default port are fine.
        assert_eq!(
            redirect_allowed("https://OBJECTS.githubusercontent.COM:443/x"),
            Ok(())
        );
    }

    #[test]
    fn a_location_is_never_resolved_against_another_host_than_the_current_one() {
        // A relative target stays on the server that sent it; anything that is not a plain
        // path is refused before the list even looks at it.
        let at = "https://github.com/a";
        for location in [
            "//evil.example/x",
            "\\\\evil.example\\x",
            "/\\evil.example/x",
            "x",
            "?a=b",
            "#x",
            "HTTPS://evil.example/x",
            "ftp://github.com/x",
            "data:text/plain,x",
            " https://github.com/x",
        ] {
            let allowed = redirect_url(at, location).and_then(|next| {
                assert!(
                    next.starts_with("https://github.com/") || next.contains("://"),
                    "{location:?} -> {next:?}"
                );
                redirect_allowed(&next).map(|()| next)
            });
            if let Ok(next) = allowed {
                assert!(
                    next.starts_with("https://github.com/"),
                    "{location:?} -> {next:?}"
                );
            }
        }
    }

    #[test]
    fn location_headers_are_absolute_or_a_path_on_the_same_server() {
        let at = "https://github.com/a/b?x=1";
        assert_eq!(
            redirect_url(at, "/c/d"),
            Ok("https://github.com/c/d".into())
        );
        assert_eq!(
            redirect_url(at, "https://objects.githubusercontent.com/z"),
            Ok("https://objects.githubusercontent.com/z".into())
        );
        assert!(redirect_url(at, "//evil.example/x").is_err());
        assert!(redirect_url(at, "x/y").is_err());
        assert!(redirect_url(at, "").is_err());
    }

    #[test]
    fn a_refused_redirect_is_not_followed_and_leaves_a_calm_message() {
        let agent = agent(false, QUERY_TIMEOUTS);
        let (base, hits) = serve_redirect("302 Found", "http://127.0.0.2:1/x".into());
        // Production list: the loopback target is not on it.
        let error = get(&agent, &format!("{base}/start"), 1024, false).unwrap_err();
        assert!(error.contains("not a GitHub release host"), "{error}");
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "only the first request was made"
        );
        // A hop down to plain http or to an IP literal is refused the same way.
        for target in [
            "http://github.com/x",
            "https://140.82.112.3/x",
            "//github.com/x",
        ] {
            let (base, hits) = serve_redirect("301 Moved Permanently", target.into());
            assert!(
                get(&agent, &format!("{base}/start"), 1024, false).is_err(),
                "{target}"
            );
            assert_eq!(hits.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn an_allowed_redirect_is_followed_and_a_loop_ends() {
        let agent = agent(false, QUERY_TIMEOUTS);
        let any = |_: &str| Ok(());
        let (base, hits) = serve_redirect("307 Temporary Redirect", "/final".into());
        let response = call_following(&agent, &format!("{base}/start"), false, &any).unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        // A loop stops after the hop limit with a message.
        let (base, hits) = serve_redirect("302 Found", "/loop".into());
        let error = call_following(&agent, &format!("{base}/loop"), false, &any).unwrap_err();
        assert!(error.contains("too often"), "{error}");
        assert_eq!(hits.load(Ordering::SeqCst), MAX_REDIRECTS + 1);
        // A redirect without a target.
        let (base, _) = serve_redirect("302 Found", String::new());
        assert!(call_following(&agent, &format!("{base}/start"), false, &any).is_err());
    }

    #[test]
    fn download_checks_the_signature_before_returning_data() {
        // `verify` uses the real key; this goes through the test key instead.
        let base = serve(vec![
            ("/p", DATA.to_vec()),
            ("/p.minisig", TEST_SIGNATURE.as_bytes().to_vec()),
        ]);
        let agent = agent(false, QUERY_TIMEOUTS);
        let signature = get(
            &agent,
            &format!("{base}/p.minisig"),
            MAX_SIGNATURE_BYTES,
            false,
        )
        .unwrap();
        let data = get(&agent, &format!("{base}/p"), MAX_PACKAGE_BYTES, false).unwrap();
        assert_eq!(data, DATA);
        assert_eq!(
            verify_with(
                TEST_KEY,
                &data,
                std::str::from_utf8(&signature).unwrap(),
                "v0.2.1"
            ),
            Ok(())
        );

        // With the real key the same delivery is rejected.
        let asset = Asset {
            name: "p".into(),
            url: format!("{base}/p"),
            signature_url: format!("{base}/p.minisig"),
            size: None,
        };
        let mut steps = Vec::new();
        let result = download_verified(
            &agent,
            &agent,
            &asset,
            "v0.2.1",
            &mut |step| steps.push(step),
            &AtomicBool::new(false),
        );
        assert!(matches!(
            result,
            Err(Failure::Failed {
                step: Step::Signature,
                ..
            })
        ));
        // The whole package came, then the signature was checked.
        assert_eq!(steps.last(), Some(&Progress::Verify), "{steps:?}");
        assert!(steps.contains(&Progress::Download {
            done: DATA.len() as u64,
            total: Some(DATA.len() as u64)
        }));
        // Missing file and size limit
        assert!(get(&agent, &format!("{base}/missing"), MAX_PACKAGE_BYTES, false).is_err());
        assert!(get(&agent, &format!("{base}/p"), 4, false).is_err());
    }

    #[test]
    fn production_agent_refuses_plain_http() {
        let base = serve(vec![("/p", DATA.to_vec())]);
        assert!(get(
            &agent(true, QUERY_TIMEOUTS),
            &format!("{base}/p"),
            1024,
            false
        )
        .is_err());
        assert!(get(
            &agent(true, DOWNLOAD_TIMEOUTS),
            &format!("{base}/p"),
            1024,
            false
        )
        .is_err());
    }

    /// Serves `chunks` of a body with `pause` between them (one connection).
    fn serve_slowly(chunks: usize, pause: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {chunks}\r\nConnection: close\r\n\r\n"
                );
                for _ in 0..chunks {
                    let _ = stream.flush();
                    std::thread::sleep(pause);
                    if stream.write_all(b"x").is_err() {
                        break;
                    }
                }
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn slow_but_steady_downloads_are_not_cut_off() {
        let short = Duration::from_millis(400);
        let query = Timeouts {
            connect: short,
            read: short,
            total: short,
        };
        let download = Timeouts {
            connect: short,
            read: short,
            total: Duration::from_secs(30),
        };
        // Every read arrives in time, the whole body takes longer than `short`.
        let base = serve_slowly(8, Duration::from_millis(100));
        assert!(get(&agent(false, query), &format!("{base}/p"), 1024, false).is_err());
        let base = serve_slowly(8, Duration::from_millis(100));
        assert_eq!(
            get(&agent(false, download), &format!("{base}/p"), 1024, false),
            Ok(b"xxxxxxxx".to_vec())
        );
        // A stalled connection still ends after the per-read limit.
        let base = serve_slowly(2, Duration::from_secs(2));
        assert!(get(&agent(false, download), &format!("{base}/p"), 1024, false).is_err());
        // The real limits: the package download gets far more time than the query.
        assert!(DOWNLOAD_TIMEOUTS.total >= Duration::from_secs(10 * 60));
        assert!(DOWNLOAD_TIMEOUTS.read <= Duration::from_secs(60));
        assert!(QUERY_TIMEOUTS.total <= Duration::from_secs(60));
    }

    /// Real TLS path to GitHub; only runs on request: `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs network"]
    fn live_check_reaches_github() {
        // Without a published release GitHub answers 404; otherwise a response arrives.
        match check() {
            Ok(_) => {}
            Err(e) => assert!(e.contains("404"), "{e}"),
        }
    }

    #[test]
    fn updates_are_off_in_debug_builds() {
        assert!(!enabled());
    }

    fn notice_only() -> crate::policy::Policy {
        crate::policy::Policy::denying(&["updates.install"])
    }

    /// [`install_with`] without progress and without cancelling.
    fn install_quietly(offer: &Available) -> Result<(), Failure> {
        install_with(offer, &mut |_| {}, &AtomicBool::new(false))
    }

    #[test]
    fn a_download_reports_progress_and_stops_when_cancelled() {
        let agent = agent(false, QUERY_TIMEOUTS);
        // Cancelled at the first report: the rest never comes.
        let base = serve_slowly(40, Duration::from_millis(20));
        let cancel = AtomicBool::new(false);
        let mut reports = 0;
        let result = get_with_progress(
            &agent,
            &format!("{base}/p"),
            MAX_PACKAGE_BYTES,
            None,
            &mut |step| {
                reports += 1;
                assert!(matches!(
                    step,
                    Progress::Download {
                        total: Some(40),
                        ..
                    }
                ));
                cancel.store(true, Ordering::Relaxed);
            },
            &cancel,
        );
        assert_eq!(result, Err(Failure::Cancelled));
        assert_eq!(reports, 1);
        // Not cancelled: all of it, the last report says so.
        let base = serve_slowly(3, Duration::from_millis(1));
        let mut last = None;
        let data = get_with_progress(
            &agent,
            &format!("{base}/p"),
            MAX_PACKAGE_BYTES,
            None,
            &mut |step| last = Some(step),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(data, b"xxx");
        assert_eq!(
            last,
            Some(Progress::Download {
                done: 3,
                total: Some(3)
            })
        );
        // Larger than allowed: a download failure, not a crash.
        let base = serve_slowly(10, Duration::from_millis(1));
        let result = get_with_progress(
            &agent,
            &format!("{base}/p"),
            4,
            None,
            &mut |_| {},
            &AtomicBool::new(false),
        );
        assert!(matches!(
            result,
            Err(Failure::Failed {
                step: Step::Download,
                ..
            })
        ));
    }

    #[test]
    fn install_kinds_have_labels_and_commands() {
        assert_eq!(InstallKind::Deb.label(), "deb package");
        assert_eq!(InstallKind::Deb.update_command(), None);
        assert_eq!(
            InstallKind::AppImage("/home/u/P.AppImage".into()).label(),
            "AppImage"
        );
        assert_eq!(
            InstallKind::Repo(RepoTool::Apt).update_command(),
            Some("sudo apt update && sudo apt install patina")
        );
        assert_eq!(InstallKind::Managed.update_command(), None);
        assert_eq!(InstallKind::Manual.update_command(), None);
    }

    fn deb_offer() -> Available {
        Available {
            tag: "v999.0.0".into(),
            version: "999.0.0".into(),
            kind: InstallKind::Deb,
            asset: Some(Asset {
                name: "patina_999.0.0_amd64.deb".into(),
                url: "https://example.invalid/patina_999.0.0_amd64.deb".into(),
                signature_url: "https://example.invalid/patina_999.0.0_amd64.deb.minisig".into(),
                size: Some(14_200_000),
            }),
        }
    }

    #[test]
    fn the_policy_can_turn_update_checks_off() {
        use crate::policy::Policy;
        let open = Policy::unrestricted();
        let off = Policy::denying(&["updates.*"]);
        assert!(enabled_with(false, None, &open));
        assert!(enabled_with(false, Some("0"), &open));
        assert!(!enabled_with(false, Some("1"), &open));
        assert!(!enabled_with(true, None, &open));
        assert!(!enabled_with(false, None, &off));
        assert!(enabled_with(false, None, &notice_only()));
    }

    #[test]
    fn notice_only_offers_no_package() {
        let managed = managed_by(deb_offer(), &notice_only());
        assert!(!managed.installable());
        assert_eq!(managed.kind, InstallKind::Managed);
        assert_eq!(managed.version, "999.0.0");
        assert_eq!(
            managed.manual_hint(),
            "Your administrator installs updates of Patina (system policy)."
        );
        assert_eq!(
            managed_by(deb_offer(), &crate::policy::Policy::unrestricted()),
            deb_offer()
        );
        assert!(!package_name_matches(
            &InstallKind::Managed,
            "patina_999.0.0_amd64.deb",
            "999.0.0"
        ));
        assert!(check_format(&InstallKind::Managed, b"!<arch>\ndebian-binary").is_err());
    }

    #[test]
    fn install_refuses_under_notice_only() {
        crate::policy::set_policy_for_test(notice_only());
        // Refused before any request is made (the server does not exist).
        assert_eq!(
            install_quietly(&deb_offer()),
            Err(Failure::Failed {
                step: Step::Install,
                detail: "The system policy does not allow installing updates.".to_owned()
            })
        );
    }

    #[test]
    fn the_root_step_refuses_under_notice_only() {
        crate::policy::set_policy_for_test(notice_only());
        let args = [
            ROOT_INSTALL,
            "deb",
            "v999.0.0",
            "/nonexistent/patina_999.0.0_amd64.deb",
            "/nonexistent/patina_999.0.0_amd64.deb.minisig",
        ]
        .map(OsString::from);
        assert_eq!(root_install_from_args(args.into_iter()), Some(1));
        // Any other command line is still not the install step.
        assert_eq!(
            root_install_from_args([OsString::from("--version")].into_iter()),
            None
        );
    }
}
