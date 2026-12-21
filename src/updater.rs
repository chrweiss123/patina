// SPDX-License-Identifier: GPL-3.0-or-later
//! Self-update via GitHub releases.
//!
//! This is the **only** place in the program that touches the network:
//! HTTPS (rustls), only this repo's release API and its download URLs,
//! with a timeout and no telemetry. Only packages carrying a valid minisign
//! signature from the built-in key are installed.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use iced::futures::SinkExt;
use iced::futures::Stream;
use iced::Subscription;
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;

use crate::i18n::{fill, tr};

/// URL of the latest-release query.
const API_URL: &str = "https://api.github.com/repos/chrweiss123/patina/releases/latest";
/// Packages are only downloaded from here.
const DOWNLOAD_PREFIX: &str = "https://github.com/chrweiss123/patina/releases/download/";
/// Release page URL for manual updates.
const RELEASES_URL: &str = "https://github.com/chrweiss123/patina/releases";
/// The built-in public key.
const PUBLIC_KEY: &str = include_str!("../assets/minisign.pub");

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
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
    /// Arch Linux: updates go through the AUR helper.
    Arch,
    /// Tarball or unknown: hint only.
    Manual,
}

/// A package together with its signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub signature_url: String,
}

/// A newer version that is available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Available {
    /// Release tag, e.g. `v0.2.1`.
    pub tag: String,
    /// Version number without the `v`.
    pub version: String,
    pub kind: InstallKind,
    /// Only present for Deb, Rpm and AppImage.
    pub asset: Option<Asset>,
}

impl Available {
    /// Can Patina apply this update itself?
    pub fn installable(&self) -> bool {
        self.asset.is_some()
    }

    /// Hint text for install kinds without self-update.
    pub fn manual_hint(&self) -> String {
        match self.kind {
            InstallKind::Arch => tr("Update through your AUR helper, e.g.: yay -Syu patina-bin").to_owned(),
            _ => fill(tr("Download the new package from {url}"), &[("url", RELEASES_URL)]),
        }
    }
}

/// Is the update check active? Off in debug builds and with `PATINA_NO_UPDATE=1`.
pub fn enabled() -> bool {
    !cfg!(debug_assertions) && std::env::var("PATINA_NO_UPDATE").map_or(true, |v| v != "1")
}

/// Checks for a newer version at startup and every 24 hours after that.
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
            sleep(CHECK_INTERVAL).await;
        }
    })
}

/// Runs blocking code on its own thread without occupying the executor.
pub async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.await.map_err(|_| tr("Background task aborted").to_owned())
}

async fn sleep(duration: Duration) {
    let _ = blocking(move || std::thread::sleep(duration)).await;
}

// ---------------------------------------------------------------------------
// Checking
// ---------------------------------------------------------------------------

/// Asks GitHub for the latest release. `Ok(None)`: nothing new.
pub fn check() -> Result<Option<Available>, String> {
    let agent = agent(true)?;
    let json = get(&agent, API_URL, MAX_JSON_BYTES, true)?;
    let json = String::from_utf8(json).map_err(|_| tr("Response is not text").to_owned())?;
    parse_release(&json, env!("CARGO_PKG_VERSION"), detect_kind())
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
}

/// Evaluates the release response. Only returns releases newer than `current`.
fn parse_release(json: &str, current: &str, kind: InstallKind) -> Result<Option<Available>, String> {
    let release: ReleaseJson = serde_json::from_str(json).map_err(|e| fill(tr("Release response unreadable: {error}"), &[("error", &e.to_string())]))?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let Some(version) = release.tag_name.strip_prefix('v') else { return Ok(None) };
    let (Some(offered), Some(running)) = (parse_version(version), parse_version(current)) else {
        return Ok(None);
    };
    // Only newer versions, never a downgrade.
    if offered <= running {
        return Ok(None);
    }

    let suffix = match kind {
        InstallKind::Deb => Some("_amd64.deb"),
        InstallKind::Rpm => Some(".x86_64.rpm"),
        InstallKind::AppImage(_) => Some("-x86_64.AppImage"),
        InstallKind::Arch | InstallKind::Manual => None,
    };
    let asset = match suffix {
        None => None,
        Some(suffix) => {
            let find = |name: &str| {
                release
                    .assets
                    .iter()
                    .find(|a| a.name == name && a.browser_download_url.starts_with(DOWNLOAD_PREFIX))
                    .map(|a| a.browser_download_url.clone())
            };
            let package = release
                .assets
                .iter()
                .find(|a| a.name.ends_with(suffix) && a.name.contains(version))
                .ok_or_else(|| fill(tr("Release {tag} contains no matching package"), &[("tag", &release.tag_name)]))?;
            let url = find(&package.name).ok_or(tr("Download URL not trusted"))?;
            let signature_url = find(&format!("{}.minisig", package.name))
                .ok_or_else(|| fill(tr("Release {tag} contains no signature"), &[("tag", &release.tag_name)]))?;
            Some(Asset { name: package.name.clone(), url, signature_url })
        }
    };
    Ok(Some(Available { tag: release.tag_name.clone(), version: version.to_owned(), kind, asset }))
}

/// Splits `X.Y.Z`; anything else (e.g. with suffixes) is rejected.
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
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

/// Detects how Patina was installed.
fn detect_kind() -> InstallKind {
    if let Some(path) = std::env::var_os("APPIMAGE").filter(|p| !p.is_empty()) {
        return InstallKind::AppImage(PathBuf::from(path));
    }
    let Ok(exe) = std::env::current_exe() else { return InstallKind::Manual };
    // The package manager only owns the file if it knows it.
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
    if owned_by("dpkg", &["-S"]) {
        InstallKind::Deb
    } else if owned_by("rpm", &["-qf"]) {
        InstallKind::Rpm
    } else if owned_by("pacman", &["-Qo"]) {
        InstallKind::Arch
    } else {
        InstallKind::Manual
    }
}

// ---------------------------------------------------------------------------
// Downloading and verifying
// ---------------------------------------------------------------------------

fn agent(https_only: bool) -> Result<ureq::Agent, String> {
    // ring offers no post-quantum algorithms; classic TLS 1.3/1.2 is enough for the update query.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(provider)
        .build();
    Ok(ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(https_only)
        .timeout_global(Some(REQUEST_TIMEOUT))
        .user_agent(format!("patina/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent())
}

fn get(agent: &ureq::Agent, url: &str, limit: u64, json: bool) -> Result<Vec<u8>, String> {
    let mut request = agent.get(url);
    if json {
        request = request.header("Accept", "application/vnd.github+json");
    }
    let mut response = request.call().map_err(|e| fill(tr("{url}: {error}"), &[("url", url), ("error", &e.to_string())]))?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| fill(tr("{url}: {error}"), &[("url", url), ("error", &e.to_string())]))
}

/// Verifies package and signature against the built-in key.
fn verify(data: &[u8], signature: &str, tag: &str) -> Result<(), String> {
    verify_with(PUBLIC_KEY, data, signature, tag)
}

fn verify_with(public_key: &str, data: &[u8], signature: &str, tag: &str) -> Result<(), String> {
    let key = PublicKey::decode(public_key).map_err(|e| fill(tr("Public key invalid: {error}"), &[("error", &e.to_string())]))?;
    let signature = Signature::decode(signature).map_err(|e| fill(tr("Signature unreadable: {error}"), &[("error", &e.to_string())]))?;
    // Older minisign versions sign without pre-hashing; that is equally secure.
    key.verify(data, &signature, true).map_err(|e| fill(tr("Signature invalid: {error}"), &[("error", &e.to_string())]))?;
    // The signed comment binds the package to exactly this release (no swapping in an old one).
    if signature.trusted_comment() != format!("Patina {tag}") {
        return Err(tr("Signature belongs to a different release").to_owned());
    }
    Ok(())
}

/// Downloads package and signature and returns the verified package data.
fn download_verified(agent: &ureq::Agent, asset: &Asset, tag: &str) -> Result<Vec<u8>, String> {
    let signature = get(agent, &asset.signature_url, MAX_SIGNATURE_BYTES, false)?;
    let signature = String::from_utf8(signature).map_err(|_| tr("Signature is not text").to_owned())?;
    let data = get(agent, &asset.url, MAX_PACKAGE_BYTES, false)?;
    verify(&data, &signature, tag)?;
    Ok(data)
}

// ---------------------------------------------------------------------------
// Installing
// ---------------------------------------------------------------------------

/// Downloads, verifies and installs. Running shells are left untouched; the new
/// version only takes effect after a restart.
pub fn install(available: &Available) -> Result<(), String> {
    let asset = available.asset.as_ref().ok_or(tr("This installation kind has no self-update"))?;
    let data = download_verified(&agent(true)?, asset, &available.tag)?;
    match &available.kind {
        InstallKind::AppImage(target) => replace_file(target, &data),
        InstallKind::Deb => install_package(&data, &asset.name, "apt", &["install", "-y"]),
        InstallKind::Rpm => install_package(&data, &asset.name, "dnf", &["install", "-y"]),
        InstallKind::Arch | InstallKind::Manual => Err(tr("Self-update not possible").to_owned()),
    }
}

/// Replaces a file atomically (same directory, then rename).
/// The running instance keeps its old file until it exits.
fn replace_file(target: &Path, data: &[u8]) -> Result<(), String> {
    let name = target.file_name().ok_or(tr("Invalid path of the AppImage file"))?;
    let mut temp_name = name.to_os_string();
    temp_name.push(".new");
    let temp = target.with_file_name(temp_name);
    let result = (|| -> std::io::Result<()> {
        let _ = fs::remove_file(&temp);
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o755).open(&temp)?;
        // Make executable regardless of the umask.
        file.set_permissions(fs::Permissions::from_mode(0o755))?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&temp, target)
    })();
    result.map_err(|e| {
        let _ = fs::remove_file(&temp);
        fill(tr("{path} cannot be replaced: {error}"), &[("path", &target.display().to_string()), ("error", &e.to_string())])
    })
}

/// Stores the verified package in a private directory and has `pkexec` install it.
fn install_package(data: &[u8], file_name: &str, tool: &str, args: &[&str]) -> Result<(), String> {
    let dir = private_cache_dir()?;
    let path = dir.join(file_name);
    let write = || -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        file.write_all(data)?;
        file.sync_all()
    };
    write().map_err(|e| fill(tr("{path} not writable: {error}"), &[("path", &path.display().to_string()), ("error", &e.to_string())]))?;

    let status = Command::new("pkexec").arg(tool).args(args).arg(&path).stdin(Stdio::null()).status();
    let manual = fill(
        tr("Manually: sudo {command}"),
        &[("command", &format!("{tool} {} {}", args.join(" "), path.display()))],
    );
    match status {
        Ok(status) if status.success() => {
            let _ = fs::remove_dir_all(&dir);
            Ok(())
        }
        Ok(status) => Err(fill(tr("Installation ended with {status}. {manual}"), &[("status", &status.to_string()), ("manual", &manual)])),
        Err(e) => Err(fill(tr("pkexec could not be started ({error}). {manual}"), &[("error", &e.to_string()), ("manual", &manual)])),
    }
}

/// Fresh directory `~/.cache/patina/update` (mode 0700).
fn private_cache_dir() -> Result<PathBuf, String> {
    let base = match std::env::var_os("XDG_CACHE_HOME").filter(|p| !p.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").ok_or(tr("HOME is not set"))?).join(".cache"),
    };
    let dir = base.join("patina").join("update");
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| fill(tr("{path} cannot be created: {error}"), &[("path", &dir.display().to_string()), ("error", &e.to_string())]))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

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
        ];
        let assets: Vec<String> = names
            .iter()
            .flat_map(|n| [n.clone(), format!("{n}.minisig")])
            .map(|n| format!(r#"{{"name":"{n}","browser_download_url":"{base}/{n}"}}"#))
            .collect();
        format!(r#"{{"tag_name":"{tag}"{extra},"assets":[{}]}}"#, assets.join(","))
    }

    #[test]
    fn versions_are_parsed_strictly() {
        assert_eq!(parse_version("0.2.1"), Some((0, 2, 1)));
        assert_eq!(parse_version("10.0.12"), Some((10, 0, 12)));
        for bad in ["", "1", "1.2", "1.2.3.4", "1.2.x", "1.2.3-rc1", "v1.2.3", "1..3", "+1.2.3"] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
        assert!(parse_version("0.10.0") > parse_version("0.9.9"));
    }

    #[test]
    fn newer_release_is_offered_per_install_kind() {
        let json = release_json("v0.2.1", "");
        let deb = parse_release(&json, "0.2.0", InstallKind::Deb).unwrap().unwrap();
        assert_eq!(deb.version, "0.2.1");
        let asset = deb.asset.unwrap();
        assert_eq!(asset.name, "patina_0.2.1_amd64.deb");
        assert_eq!(asset.signature_url, format!("{DOWNLOAD_PREFIX}v0.2.1/patina_0.2.1_amd64.deb.minisig"));

        let rpm = parse_release(&json, "0.2.0", InstallKind::Rpm).unwrap().unwrap();
        assert_eq!(rpm.asset.unwrap().name, "patina-0.2.1-1.x86_64.rpm");
        let image = parse_release(&json, "0.2.0", InstallKind::AppImage("/x/P.AppImage".into())).unwrap().unwrap();
        assert_eq!(image.asset.unwrap().name, "Patina-0.2.1-x86_64.AppImage");

        // Arch and manual installs only get a hint.
        let arch = parse_release(&json, "0.2.0", InstallKind::Arch).unwrap().unwrap();
        assert!(!arch.installable());
        assert!(arch.manual_hint().contains("patina-bin"));
        assert!(!parse_release(&json, "0.2.0", InstallKind::Manual).unwrap().unwrap().installable());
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
        assert_eq!(parse_release(&release_json("v0.2.1-rc1", ""), "0.2.0", InstallKind::Deb), Ok(None));
        assert_eq!(parse_release(&release_json("0.2.1", ""), "0.2.0", InstallKind::Deb), Ok(None));
    }

    #[test]
    fn untrusted_download_urls_and_missing_signatures_are_rejected() {
        let evil = release_json("v0.2.1", "").replace(DOWNLOAD_PREFIX, "https://example.org/");
        assert!(parse_release(&evil, "0.2.0", InstallKind::Deb).is_err());
        let unsigned = release_json("v0.2.1", "").replace("amd64.deb.minisig", "amd64.deb.txt");
        assert!(parse_release(&unsigned, "0.2.0", InstallKind::Deb).is_err());
        assert!(parse_release("not json", "0.2.0", InstallKind::Deb).is_err());
    }

    #[test]
    fn embedded_public_key_is_valid() {
        PublicKey::decode(PUBLIC_KEY).expect("assets/minisign.pub must be valid");
    }

    #[test]
    fn valid_signature_is_accepted() {
        assert_eq!(verify_with(TEST_KEY, DATA, TEST_SIGNATURE, "v0.2.1"), Ok(()));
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
        let mangled = TEST_SIGNATURE.replace("trusted comment: Patina v0.2.1", "trusted comment: Patina v9.9.9");
        assert!(verify_with(TEST_KEY, DATA, &mangled, "v9.9.9").is_err());
    }

    #[test]
    fn replace_file_swaps_atomically_and_keeps_mode() {
        let dir = std::env::temp_dir().join(format!("patina-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("Patina.AppImage");
        fs::write(&target, b"old").unwrap();
        replace_file(&target, b"new").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        assert!(!dir.join("Patina.AppImage.new").exists());
        // Unwritable target: error, and the original stays untouched.
        let missing = dir.join("missing").join("P.AppImage");
        assert!(replace_file(&missing, b"x").is_err());
        fs::remove_dir_all(&dir).unwrap();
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
                let body = routes.iter().find(|(p, _)| *p == path).map(|(_, b)| b.clone());
                let head = if body.is_some() { "200 OK" } else { "404 Not Found" };
                let body = body.unwrap_or_default();
                let _ = write!(stream, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn download_checks_the_signature_before_returning_data() {
        // `verify` uses the real key; this goes through the test key instead.
        let base = serve(vec![("/p", DATA.to_vec()), ("/p.minisig", TEST_SIGNATURE.as_bytes().to_vec())]);
        let agent = agent(false).unwrap();
        let signature = get(&agent, &format!("{base}/p.minisig"), MAX_SIGNATURE_BYTES, false).unwrap();
        let data = get(&agent, &format!("{base}/p"), MAX_PACKAGE_BYTES, false).unwrap();
        assert_eq!(data, DATA);
        assert_eq!(verify_with(TEST_KEY, &data, std::str::from_utf8(&signature).unwrap(), "v0.2.1"), Ok(()));

        // With the real key the same delivery is rejected.
        let asset = Asset {
            name: "p".into(),
            url: format!("{base}/p"),
            signature_url: format!("{base}/p.minisig"),
        };
        assert!(download_verified(&agent, &asset, "v0.2.1").is_err());
        // Missing file and size limit
        assert!(get(&agent, &format!("{base}/missing"), MAX_PACKAGE_BYTES, false).is_err());
        assert!(get(&agent, &format!("{base}/p"), 4, false).is_err());
    }

    #[test]
    fn production_agent_refuses_plain_http() {
        let base = serve(vec![("/p", DATA.to_vec())]);
        assert!(get(&agent(true).unwrap(), &format!("{base}/p"), 1024, false).is_err());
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
}
