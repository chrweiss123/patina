// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin repositories in the app: `plugin-repos.toml` (beside the config file) and the client
//! that fetches a list and downloads a package. Blocking: never on the UI thread.
//!
//! The network is the one of the plugin right (`plugin_net.rs`): https only, certificates
//! checked, no redirects, timeouts, a cap on every answer. Every call looks at the system policy
//! again (`sources::effective_repos` marks what it does not allow) and reads the file again, so
//! nothing is decided from an old state. The list is verified against the pinned fingerprint
//! and must not be older than the last accepted one (`RepoFile::seen`, written before the list
//! is used); a package is checked against its entry (`repo::check_download`) before it goes on
//! to the install review. Nothing is written to the plugin folder here.

use std::io::Write as _;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::formats::Kind;
use crate::i18n::{fill, tr};
use crate::plugin::install::{self, Review};
use crate::plugin::net::{self, FetchError, Fetcher, Method, Plan, Transfer};
use crate::plugin::repo::{self, IndexEntry, Offer, RepoError};
use crate::plugin::sign;
use crate::plugin::sources::{
    self, RepoDef, RepoFile, RepoOrigin, RepoUrl, RepoView, MAX_USER_REPOS, POLICY_PREFIX,
};
use crate::policy::Policy;
use crate::settings_plugins::{Listing, RepoRow};

/// The file beside the config file.
pub const FILE: &str = "plugin-repos.toml";
/// A larger file is not read.
const MAX_FILE: u64 = 256 << 10;
/// A list with its key and signature.
const LIST_TOTAL: Duration = Duration::from_secs(20);
/// A package of the most the archive limit allows.
const PACKAGE_TOTAL: Duration = Duration::from_secs(120);

/// One change of the file at a time.
static CHANGING: Mutex<()> = Mutex::new(());

/// `plugin-repos.toml` beside the config file. Tests have none.
#[cfg(not(test))]
pub fn path() -> Option<std::path::PathBuf> {
    Some(crate::config::config_path()?.with_file_name(FILE))
}

#[cfg(test)]
pub fn path() -> Option<std::path::PathBuf> {
    None
}

/// Reads the file; a missing one is an empty list. A file that cannot be read is an error: it is
/// never replaced by a new one.
pub fn read(path: &Path) -> Result<RepoFile, String> {
    match crate::config::read_bounded(path, MAX_FILE) {
        Ok(None) => Ok(RepoFile::default()),
        Ok(Some(text)) => Ok(sources::parse_repo_file(&text)),
        Err(e) => Err(fill(
            tr("The repositories could not be read: {reason}"),
            &[("reason", &e.to_string())],
        )),
    }
}

fn write(path: &Path, file: &RepoFile) -> Result<(), String> {
    let saved =
        crate::formats::backup_before_rewrite(path, Kind::PluginRepos, MAX_FILE).and_then(|()| {
            crate::config::write_atomic(path, |out| {
                out.write_all(sources::serialize_repo_file(file).as_bytes())
            })
        });
    saved.map_err(|e| {
        fill(
            tr("The repositories could not be saved: {reason}"),
            &[("reason", &e.to_string())],
        )
    })
}

/// The repositories as the page shows them: the policy's first, then the user's.
pub fn rows(file: &RepoFile, policy: &Policy) -> Vec<RepoRow> {
    sources::effective_repos(file, policy)
        .into_iter()
        .map(|RepoView { def, blocked }| RepoRow {
            policy: def.origin == RepoOrigin::Policy,
            id: def.id,
            name: def.name,
            url: def.url.as_str().to_owned(),
            key: def.key,
            blocked,
            enabled: def.enabled,
        })
        .collect()
}

/// The repositories for the page when it opens. A file that cannot be read still shows the
/// policy's repositories, with the reason.
pub fn load(path: Option<&Path>, policy: &Policy) -> (Vec<RepoRow>, Option<String>) {
    match path.map(read) {
        Some(Err(why)) => (rows(&RepoFile::default(), policy), Some(why)),
        Some(Ok(file)) => (rows(&file, policy), None),
        None => (rows(&RepoFile::default(), policy), None),
    }
}

/// Adds a repository of the user's: `url` and `key` as the page checked them.
pub fn add(
    path: &Path,
    policy: &Policy,
    name: &str,
    url: &str,
    key: &str,
    now: u64,
) -> Result<Vec<RepoRow>, String> {
    let url = RepoUrl::parse(url)
        .map_err(|_| tr("The address is not valid (https://, a name, no query).").to_owned())?;
    if !sources::key_ok(key) {
        return Err(tr("The fingerprint is 64 hexadecimal digits (0-9, a-f).").to_owned());
    }
    if !repo::one_line(name, repo::MAX_REPO_NAME) {
        return Err(tr("The name is one line of at most 60 characters.").to_owned());
    }
    policy.check_repo(RepoOrigin::User, url.as_str(), key)?;
    let _changing = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
    let mut file = read(path)?;
    let known = file.repos.iter().any(|r| r.url == url)
        || policy.repos.iter().any(|r| r.url == url.as_str());
    if known {
        return Err(tr("This repository is already in the list.").to_owned());
    }
    if file.repos.len() >= MAX_USER_REPOS {
        return Err(tr("There are too many repositories.").to_owned());
    }
    let taken: Vec<&str> = file.repos.iter().map(|r| r.id.as_str()).collect();
    let id = sources::new_id(name, &taken);
    file.repos.push(RepoDef {
        id,
        name: name.to_owned(),
        url,
        key: key.to_owned(),
        origin: RepoOrigin::User,
        enabled: true,
        added: now,
    });
    write(path, &file)?;
    Ok(rows(&file, policy))
}

/// Removes a repository of the user's; one the policy sets stays.
pub fn remove(path: &Path, policy: &Policy, id: &str) -> Result<Vec<RepoRow>, String> {
    if id.starts_with(POLICY_PREFIX) {
        return Err(
            tr("This repository is set by the system policy and cannot be removed.").to_owned(),
        );
    }
    let _changing = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
    let mut file = read(path)?;
    let at = file
        .repos
        .iter()
        .position(|r| r.id == id)
        .ok_or_else(|| tr("There is no such repository.").to_owned())?;
    let gone = file.repos.remove(at);
    file.seen
        .retain(|seen| seen.url != gone.url.as_str() || seen.key != gone.key);
    write(path, &file)?;
    Ok(rows(&file, policy))
}

/// The repository `id` if it may be used now (the policy allows it and it is switched on).
fn usable(file: &RepoFile, policy: &Policy, id: &str) -> Result<RepoDef, String> {
    let view = sources::effective_repos(file, policy)
        .into_iter()
        .find(|view| view.def.id == id)
        .ok_or_else(|| tr("There is no such repository.").to_owned())?;
    if let Some(why) = view.blocked {
        return Err(why);
    }
    if !view.def.enabled {
        return Err(tr("This repository is switched off in plugin-repos.toml.").to_owned());
    }
    Ok(view.def)
}

fn fetch_text(error: FetchError) -> String {
    match error {
        FetchError::Refused => tr("The request was refused."),
        FetchError::Timeout => tr("The repository did not answer in time."),
        FetchError::Tls => tr("The certificate of the repository was not accepted."),
        FetchError::Connect => tr("The repository could not be reached."),
        FetchError::TooLarge => tr("The answer is larger than allowed."),
        FetchError::Failed => tr("The request failed."),
    }
    .to_owned()
}

/// What is wrong with a list or package, in the user's language.
pub fn repo_text(error: &RepoError) -> String {
    match error {
        RepoError::BadUrl | RepoError::HttpsOnly => tr("The address is not valid (https://, a name, no query).").to_owned(),
        RepoError::TooLarge => tr("The list is too large.").to_owned(),
        RepoError::NotUtf8
        | RepoError::BadJson(_)
        | RepoError::Invalid(_)
        | RepoError::Duplicate(_) => tr("The list is not valid.").to_owned(),
        RepoError::OtherFormat(n) => fill(
            tr("The list has format {format}; Patina 3 reads format 7 (a repository of plugins for Patina 2 is not usable)."),
            &[("format", &n.to_string())],
        ),
        RepoError::KeyChanged => tr("The key of the repository is not the pinned one. Remove the repository and add it again only if you trust the change.").to_owned(),
        RepoError::BadSignature(_) => tr("The signature of the list is wrong.").to_owned(),
        RepoError::Rollback { .. } => {
            tr("The list is older than the last one accepted from this repository.").to_owned()
        }
        RepoError::Unsigned => {
            tr("The package is not signed; a repository lists signed packages only.").to_owned()
        }
        RepoError::Archive(why) => fill(
            tr("The package is not valid: {reason}"),
            &[("reason", &crate::plugin::shown(why, 200))],
        ),
        RepoError::Size => tr("The package has another size than the list says.").to_owned(),
        RepoError::Checksum => {
            tr("The package has another checksum than the list says.").to_owned()
        }
        RepoError::PackageKey => {
            tr("The package is signed with another key than the list says.").to_owned()
        }
        RepoError::Mismatch(_) => tr("The package says something else than the list.").to_owned(),
    }
}

/// A file of the repository: status 200 and at most `max` bytes.
fn get(
    client: &dyn Fetcher,
    repo: &RepoUrl,
    rel: &str,
    max: usize,
    total: Duration,
) -> Result<Vec<u8>, String> {
    let path = repo
        .path_for(rel)
        .ok_or_else(|| tr("The address is not valid (https://, a name, no query).").to_owned())?;
    let plan = Plan {
        id: "repository".to_owned(),
        method: Method::Get,
        host: repo.host(),
        path,
        headers: Vec::new(),
        body: None,
        transfer: Transfer {
            max_body: max,
            gzip: false,
            connect: net::CONNECT,
            total,
        },
    };
    let got = client.fetch(&plan, &[], total).map_err(fetch_text)?;
    if got.status != 200 {
        return Err(fill(
            tr("The server answered with the status {status}."),
            &[("status", &got.status.to_string())],
        ));
    }
    Ok(got.body)
}

fn text(bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|_| tr("The list is not valid.").to_owned())
}

/// Fetches and verifies the list of the repository `id`: the key file must have the pinned
/// fingerprint, the list its signature, and it must not be older than the last one accepted
/// (which is written before the list is used).
pub fn fetch_list(
    client: &dyn Fetcher,
    path: &Path,
    policy: &Policy,
    id: &str,
) -> Result<Listing, String> {
    let file = read(path)?;
    let def = usable(&file, policy, id)?;
    let (url, key) = (def.url.as_str().to_owned(), def.key.clone());
    let last = file.last_generated(&url, &key);
    let public = text(get(
        client,
        &def.url,
        repo::KEY_FILE,
        sign::MAX_PUBLIC_FILE,
        LIST_TOTAL,
    )?)?;
    let signature = text(get(
        client,
        &def.url,
        repo::INDEX_SIG,
        sign::MAX_SIGNATURE_FILE,
        LIST_TOTAL,
    )?)?;
    let list = get(
        client,
        &def.url,
        repo::INDEX,
        repo::MAX_INDEX as usize,
        LIST_TOTAL,
    )?;
    let index =
        repo::verify_index(&list, &signature, &public, &key, last).map_err(|e| repo_text(&e))?;
    {
        let _changing = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        // The policy may have changed while the list came in.
        let mut file = read(path)?;
        usable(&file, policy, id)?;
        if file.last_generated(&url, &key) > Some(index.generated) {
            return Err(repo_text(&RepoError::Rollback {
                seen: file.last_generated(&url, &key).unwrap_or(0),
                got: index.generated,
            }));
        }
        if file.last_generated(&url, &key) != Some(index.generated) {
            if !file.note_generated(&url, &key, index.generated) {
                return Err(tr("The list cannot be remembered, so it is not used.").to_owned());
            }
            write(path, &file)?;
        }
    }
    Ok(Listing {
        repo: def.id,
        name: index.name,
        entries: index.entries,
    })
}

/// Downloads the package of `entry` (a verified list's) from the repository `id` and checks it
/// against the entry: size, SHA-256, signer, manifest. The bytes go on to the install review.
pub fn download(
    client: &dyn Fetcher,
    path: &Path,
    policy: &Policy,
    id: &str,
    entry: &IndexEntry,
) -> Result<Vec<u8>, String> {
    let def = usable(&read(path)?, policy, id)?;
    if entry.size == 0
        || entry.size > crate::plugin::archive::MAX_ARCHIVE
        || !repo::valid_file_path(&entry.file)
    {
        return Err(tr("The list is not valid.").to_owned());
    }
    let bytes = get(
        client,
        &def.url,
        &entry.file,
        entry.size as usize,
        PACKAGE_TOTAL,
    )?;
    repo::check_download(entry, &bytes).map_err(|e| repo_text(&e))?;
    Ok(bytes)
}

/// Downloads the package of `entry`, checks it against the entry and reads it for the install
/// review (`install::inspect`: policy, signer, rights). Nothing is written to the plugin folder
/// `data_dir`: that happens when the user presses Install. A repository never takes a plugin
/// back to an older version.
pub fn review(
    client: &dyn Fetcher,
    path: &Path,
    policy: &Policy,
    id: &str,
    entry: &IndexEntry,
    data_dir: &Path,
) -> Result<Review, String> {
    let bytes = download(client, path, policy, id, entry)?;
    let review = install::inspect(&bytes, data_dir).map_err(|e| e.to_string())?;
    if matches!(
        repo::offer(entry, review.installed_version.as_deref()),
        Offer::Older { .. }
    ) {
        return Err(tr("The installed version is newer than the one the list offers.").to_owned());
    }
    Ok(review)
}

#[cfg(test)]
mod tests;
