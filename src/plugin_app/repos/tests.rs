// SPDX-License-Identifier: GPL-3.0-or-later
//! The client against the local test HTTPS server (no real network): what is accepted and what
//! is refused, what is written and what is not.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::plugin::fixtures::{self, key};
use crate::plugin::sign::SigningKey;
use crate::plugin_net::Net;
use crate::test_dir::TempDir;
use crate::test_https::{Leaf, Server};
use crate::updater::Timeouts;

const ROOMY: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    read: Duration::from_secs(10),
    total: Duration::from_secs(20),
};
const FILE_PATH: &str = "files/demo-1.0.0.patina-plugin";

/// A repository on the test server: its keys, its package, its files.
struct Site {
    server: Server,
    repo_key: SigningKey,
    plugin_key: SigningKey,
    package: Vec<u8>,
}

impl Site {
    fn new() -> Site {
        let plugin_key = key();
        let site = Site {
            server: Server::start(Leaf::Trusted),
            repo_key: key(),
            package: fixtures::signed_bytes(&plugin_key),
            plugin_key,
        };
        site.publish(1000);
        site
    }

    fn client(&self) -> Net {
        Net::for_tests(self.server.ca(), ROOMY)
    }

    fn url(&self) -> String {
        format!("https://localhost:{}/repo/", self.server.port())
    }

    fn pin(&self) -> String {
        sign::fingerprint(&self.repo_key.verifying_key())
    }

    fn put(&self, name: &str, body: Vec<u8>) {
        self.server.set_file(&format!("/repo/{name}"), 200, body);
    }

    /// The list signed with `signer`, generated at `generated`, for the entries `entries`.
    fn publish_as(&self, signer: &SigningKey, generated: u64, entries: &[IndexEntry]) {
        let json = repo::index_json("Test repository", generated, entries);
        let sig = sign::sign(signer, sign::CONTEXT_INDEX, json.as_bytes()).unwrap();
        self.put(
            "repo.pub",
            sign::public_file(&signer.verifying_key()).into_bytes(),
        );
        self.put("index.json.sig", sig.into_bytes());
        self.put("index.json", json.into_bytes());
    }

    fn entry(&self) -> IndexEntry {
        repo::entry_for(&self.package, FILE_PATH).unwrap()
    }

    fn publish(&self, generated: u64) {
        self.publish_as(&self.repo_key, generated, &[self.entry()]);
        self.put(FILE_PATH, self.package.clone());
    }

    fn requests(&self) -> usize {
        self.server.seen().len()
    }
}

/// A folder with `plugin-repos.toml` that has the site as a repository of the user's; the id.
fn with_repo(site: &Site) -> (TempDir, PathBuf, String) {
    let dir = TempDir::new();
    let path = dir.path().join(FILE);
    let rows = add(
        &path,
        &Policy::unrestricted(),
        "Test",
        &site.url(),
        &site.pin(),
        5,
    )
    .unwrap();
    let id = rows[0].id.clone();
    (dir, path, id)
}

fn open() -> Policy {
    Policy::unrestricted()
}

fn policy_of(text: &str) -> Policy {
    let parsed = crate::policy::parse(&format!("version = 3\n{text}"));
    assert_eq!(parsed.problems, []);
    parsed.policy
}

#[test]
fn the_list_of_repositories_is_saved_and_read_back() {
    let dir = TempDir::new();
    let path = dir.path().join("config").join(FILE);
    let (url_a, url_b) = ("https://a.example/plugins/", "https://b.example:8443/");
    let (key_a, key_b) = ("a".repeat(64), "b".repeat(64));
    add(&path, &open(), "Alpha", url_a, &key_a, 7).unwrap();
    let rows = add(&path, &open(), "Beta", url_b, &key_b, 8).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["Alpha", "Beta"]
    );
    assert!(rows
        .iter()
        .all(|r| !r.policy && r.blocked.is_none() && r.enabled));
    let mut file = read(&path).unwrap();
    assert_eq!(file.repos.len(), 2);
    assert_eq!(
        (
            file.repos[0].url.as_str(),
            file.repos[0].key.as_str(),
            file.repos[0].added
        ),
        (url_a, key_a.as_str(), 7)
    );
    assert!(file.note_generated(url_a, &key_a, 1234));
    write(&path, &file).unwrap();
    assert_eq!(read(&path).unwrap(), file);
    assert_eq!(
        read(&path).unwrap().last_generated(url_a, &key_a),
        Some(1234)
    );
    // The file is private, the folder too.
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    // Removing one removes what is remembered of it, and nothing else.
    file.note_generated(url_b, &key_b, 9);
    write(&path, &file).unwrap();
    let rows = remove(&path, &open(), &rows[0].id).unwrap();
    assert_eq!(rows.len(), 1);
    let file = read(&path).unwrap();
    assert_eq!(file.last_generated(url_a, &key_a), None);
    assert_eq!(file.last_generated(url_b, &key_b), Some(9));
}

#[test]
fn a_repository_is_added_only_when_it_is_valid_and_new() {
    let dir = TempDir::new();
    let path = dir.path().join(FILE);
    let key = "c".repeat(64);
    let add_one = |url: &str, key: &str| add(&path, &open(), "N", url, key, 1);
    assert!(add_one("https://c.example/", &key).is_ok());
    // Twice, with another path or another key, no https, a bad key, a bad name.
    assert!(add_one("https://c.example/", &key).is_err());
    assert!(add_one("http://d.example/", &key).is_err());
    assert!(add_one("https://127.0.0.1/", &key).is_err());
    assert!(add_one("https://d.example/?x=1", &key).is_err());
    assert!(add_one("https://d.example/", "short").is_err());
    assert!(add_one("https://d.example/", &"C".repeat(64)).is_err());
    assert!(add(&path, &open(), "", "https://d.example/", &key, 1).is_err());
    assert!(add(&path, &open(), " x", "https://d.example/", &key, 1).is_err());
    assert_eq!(read(&path).unwrap().repos.len(), 1);
    for n in 0..MAX_USER_REPOS {
        let _ = add_one(&format!("https://n{n}.example/"), &key);
    }
    assert_eq!(read(&path).unwrap().repos.len(), MAX_USER_REPOS);
    assert!(add_one("https://last.example/", &key).is_err());
}

#[test]
fn a_file_that_cannot_be_read_is_never_replaced() {
    let dir = TempDir::new();
    let path = dir.path().join(FILE);
    std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
    let key = "c".repeat(64);
    assert!(add(&path, &open(), "N", "https://c.example/", &key, 1).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), [0xff, 0xfe, 0x00]);
    let (rows, warning) = load(Some(&path), &open());
    assert!(rows.is_empty() && warning.is_some());
}

#[test]
fn a_list_is_fetched_verified_and_remembered() {
    let site = Site::new();
    let (_dir, path, id) = with_repo(&site);
    let listing = fetch_list(&site.client(), &path, &open(), &id).unwrap();
    assert_eq!(listing.repo, id);
    assert_eq!(listing.name, "Test repository");
    assert_eq!(listing.entries, [site.entry()]);
    assert_eq!(
        read(&path)
            .unwrap()
            .last_generated(&site.url(), &site.pin()),
        Some(1000)
    );
    // Only GET requests, only to the repository's folder, and not a request more than needed.
    let seen = site.server.seen();
    assert_eq!(seen.len(), 3);
    assert!(seen
        .iter()
        .all(|s| s.method == "GET" && s.path.starts_with("/repo/")));
}

#[test]
fn nothing_is_fetched_when_a_repository_is_added_or_listed() {
    let site = Site::new();
    let (_dir, path, _) = with_repo(&site);
    let _ = load(Some(&path), &open());
    assert_eq!(site.requests(), 0);
}

#[test]
fn a_list_signed_with_another_key_than_the_pinned_one_is_refused() {
    let site = Site::new();
    let dir = TempDir::new();
    let path = dir.path().join(FILE);
    // The user pinned another fingerprint than the repository's.
    let rows = add(&path, &open(), "Test", &site.url(), &"0".repeat(64), 5).unwrap();
    let why = fetch_list(&site.client(), &path, &open(), &rows[0].id).unwrap_err();
    assert_eq!(why, repo_text(&RepoError::KeyChanged));
    assert_eq!(read(&path).unwrap().seen, []);
    // The repository swapped its key (and signed the list with it): the pinned one stays.
    let (_dir, path, id) = with_repo(&site);
    site.publish_as(&key(), 1001, &[site.entry()]);
    let why = fetch_list(&site.client(), &path, &open(), &id).unwrap_err();
    assert_eq!(why, repo_text(&RepoError::KeyChanged));
    // A list that was changed after it was signed.
    site.publish(1002);
    let list = repo::index_json("Test repository", 1002, &[site.entry()]);
    site.put(
        "index.json",
        list.replace("Test repository", "Other name").into_bytes(),
    );
    let why = fetch_list(&site.client(), &path, &open(), &id).unwrap_err();
    assert_eq!(why, repo_text(&RepoError::BadSignature(String::new())));
    assert_eq!(read(&path).unwrap().seen, []);
}

#[test]
fn an_older_list_than_the_last_accepted_one_is_refused() {
    let site = Site::new();
    let (_dir, path, id) = with_repo(&site);
    fetch_list(&site.client(), &path, &open(), &id).unwrap();
    site.publish(900);
    let why = fetch_list(&site.client(), &path, &open(), &id).unwrap_err();
    assert_eq!(
        why,
        repo_text(&RepoError::Rollback {
            seen: 1000,
            got: 900
        })
    );
    assert_eq!(
        read(&path)
            .unwrap()
            .last_generated(&site.url(), &site.pin()),
        Some(1000)
    );
    // The same generation is fine; a newer one moves the mark forward, and never back.
    site.publish(1000);
    assert!(fetch_list(&site.client(), &path, &open(), &id).is_ok());
    site.publish(2000);
    assert!(fetch_list(&site.client(), &path, &open(), &id).is_ok());
    assert_eq!(
        read(&path)
            .unwrap()
            .last_generated(&site.url(), &site.pin()),
        Some(2000)
    );
    site.publish(1999);
    assert!(fetch_list(&site.client(), &path, &open(), &id).is_err());
}

#[test]
fn a_list_of_plugins_for_patina_2_or_a_bad_answer_is_refused() {
    let site = Site::new();
    let (_dir, path, id) = with_repo(&site);
    let old = r#"{"format": 1, "name": "Old", "generated": 5, "plugins": []}"#;
    let sig = sign::sign(&site.repo_key, sign::CONTEXT_INDEX, old.as_bytes()).unwrap();
    site.put("index.json", old.as_bytes().to_vec());
    site.put("index.json.sig", sig.into_bytes());
    let why = fetch_list(&site.client(), &path, &open(), &id).unwrap_err();
    assert_eq!(why, repo_text(&RepoError::OtherFormat(1)));
    // A redirect is not followed, a missing file is no list.
    site.server.set_file(
        "/repo/index.json",
        302,
        b"https://elsewhere.invalid/".to_vec(),
    );
    assert!(fetch_list(&site.client(), &path, &open(), &id).is_err());
    site.server
        .set_file("/repo/index.json", 404, b"no".to_vec());
    assert!(fetch_list(&site.client(), &path, &open(), &id).is_err());
    // A list over the limit is refused as too large.
    site.put("index.json", vec![b' '; repo::MAX_INDEX as usize + 1]);
    assert!(fetch_list(&site.client(), &path, &open(), &id).is_err());
    assert_eq!(read(&path).unwrap().seen, []);
}

#[test]
fn a_server_with_a_certificate_that_does_not_fit_is_refused() {
    for leaf in [Leaf::OtherName, Leaf::Untrusted] {
        let server = Server::start(leaf);
        let dir = TempDir::new();
        let path = dir.path().join(FILE);
        let url = format!("https://localhost:{}/repo/", server.port());
        let rows = add(&path, &open(), "T", &url, &"a".repeat(64), 1).unwrap();
        let client = Net::for_tests(server.ca(), ROOMY);
        let why = fetch_list(&client, &path, &open(), &rows[0].id).unwrap_err();
        assert_eq!(why, fetch_text(FetchError::Tls), "{leaf:?}");
    }
}

#[test]
fn a_package_that_differs_from_its_entry_is_refused() {
    let site = Site::new();
    let (_dir, path, id) = with_repo(&site);
    let client = site.client();
    let listing = fetch_list(&client, &path, &open(), &id).unwrap();
    let entry = listing.entries[0].clone();
    // As listed: accepted, byte for byte.
    assert_eq!(
        download(&client, &path, &open(), &id, &entry).unwrap(),
        site.package
    );
    let refused = |entry: &IndexEntry, want: Option<String>| {
        let why = download(&client, &path, &open(), &id, entry).unwrap_err();
        if let Some(want) = want {
            assert_eq!(why, want);
        }
    };
    // Another file of the same size (signed by someone else): the checksum is wrong.
    let other_key = key();
    let other = fixtures::signed_bytes(&other_key);
    site.put(FILE_PATH, other.clone());
    refused(&entry, Some(repo_text(&RepoError::Checksum)));
    // The list names the checksum of the other file but the first signer: wrong signer.
    let mut named = entry.clone();
    named.size = other.len() as u64;
    named.sha256 = repo::sha256_hex(&other);
    refused(&named, Some(repo_text(&RepoError::PackageKey)));
    // A file that is shorter than the list says; one that is longer.
    site.put(FILE_PATH, site.package[..site.package.len() - 1].to_vec());
    refused(&entry, Some(repo_text(&RepoError::Size)));
    site.put(FILE_PATH, [site.package.clone(), vec![0]].concat());
    refused(&entry, Some(fetch_text(FetchError::TooLarge)));
    // The manifest says another version than the entry.
    site.put(FILE_PATH, site.package.clone());
    let mut newer = entry.clone();
    newer.version = "1.0.1".to_owned();
    refused(&newer, Some(repo_text(&RepoError::Mismatch("version"))));
    // An unsigned package is no package of a repository.
    let unsigned = fixtures::unsigned_bytes();
    site.put(FILE_PATH, unsigned.clone());
    let mut plain = entry.clone();
    plain.size = unsigned.len() as u64;
    plain.sha256 = repo::sha256_hex(&unsigned);
    refused(&plain, Some(repo_text(&RepoError::Unsigned)));
    // A missing file, and a path that is no file of a repository.
    site.server
        .set_file(&format!("/repo/{FILE_PATH}"), 404, b"x".to_vec());
    refused(&entry, None);
    let before = site.requests();
    let mut escaping = entry.clone();
    escaping.file = "../files/demo.patina-plugin".to_owned();
    refused(&escaping, None);
    assert_eq!(site.requests(), before, "no request for a bad path");
}

#[test]
fn the_download_goes_through_the_review_and_writes_nothing() {
    let site = Site::new();
    let (_dir, path, id) = with_repo(&site);
    let data = TempDir::new();
    let client = site.client();
    let entry = fetch_list(&client, &path, &open(), &id).unwrap().entries[0].clone();
    let review = review(&client, &path, &open(), &id, &entry, data.path()).unwrap();
    assert_eq!(review.package.manifest.id, "demo");
    assert_eq!(review.need, install::Need::Fresh);
    // Nothing of the plugin is on the disk before the user presses Install.
    assert!(std::fs::read_dir(data.path()).unwrap().next().is_none());
    let granted = std::collections::BTreeSet::new();
    install::commit(
        &review,
        Some(&granted),
        Some(&granted),
        false,
        data.path(),
        9,
    )
    .unwrap();
    assert!(install::plugins_dir(data.path()).join("demo").is_dir());
    // The installed version is newer than the list's: no way back.
    let newer = fixtures::version("1.1.0", &site.plugin_key);
    let newer = install::inspect(&newer, data.path()).unwrap();
    install::commit(
        &newer,
        Some(&granted),
        Some(&granted),
        false,
        data.path(),
        10,
    )
    .unwrap();
    let why = super::review(&client, &path, &open(), &id, &entry, data.path()).unwrap_err();
    assert!(why.contains("newer") || why.contains("neuer"), "{why}");
}

#[test]
fn what_the_policy_sets_cannot_be_removed_and_what_it_forbids_is_not_requested() {
    let site = Site::new();
    let dir = TempDir::new();
    let path = dir.path().join(FILE);
    let policy = policy_of(&format!(
        "[[plugin_repo]]\nname = \"Corp\"\nurl = \"{}\"\nkey = \"{}\"\n",
        site.url(),
        site.pin()
    ));
    // The user adds the same address: it is the policy's already.
    assert!(add(&path, &policy, "Mine", &site.url(), &site.pin(), 1).is_err());
    add(
        &path,
        &policy,
        "Mine",
        "https://x.example/",
        &"d".repeat(64),
        1,
    )
    .unwrap();
    let rows = load(Some(&path), &policy).0;
    assert_eq!(
        rows.iter().map(|r| r.policy).collect::<Vec<_>>(),
        [true, false]
    );
    assert_eq!(rows[0].id, "policy-corp");
    assert!(rows.iter().all(|r| r.blocked.is_none()));
    // It cannot be removed, by its id or any other way.
    assert!(remove(&path, &policy, "policy-corp").is_err());
    assert!(remove(&path, &policy, "corp").is_err());
    assert_eq!(load(Some(&path), &policy).0.len(), 2);
    // And it works like any other: fetch, remember, download.
    let client = site.client();
    let listing = fetch_list(&client, &path, &policy, "policy-corp").unwrap();
    assert!(download(&client, &path, &policy, "policy-corp", &listing.entries[0]).is_ok());
    assert_eq!(
        read(&path)
            .unwrap()
            .last_generated(&site.url(), &site.pin()),
        Some(1000)
    );
    assert_eq!(
        read(&path).unwrap().repos.len(),
        1,
        "the policy's is not stored as the user's"
    );

    // Repositories forbidden: not listed as usable, no request, nothing added.
    let before = site.requests();
    let none = policy_of("[rights]\ndeny = [\"plugin.repo.use\"]\n");
    let rows = load(Some(&path), &none).0;
    assert!(rows.iter().all(|r| r.blocked.is_some()));
    let (_dir, user_path, id) = with_repo(&site);
    assert!(fetch_list(&client, &user_path, &none, &id).is_err());
    let entry = site.entry();
    assert!(download(&client, &user_path, &none, &id, &entry).is_err());
    assert_eq!(site.requests(), before);
    // No repositories of one's own: the user's are blocked, the policy's are not.
    let no_own = policy_of(&format!(
        "[rights]\ndeny = [\"plugin.repo.add\"]\n[[plugin_repo]]\nname = \"Corp\"\nurl = \"{}\"\nkey = \"{}\"\n",
        site.url(),
        site.pin()
    ));
    assert!(add(
        &path,
        &no_own,
        "N",
        "https://y.example/",
        &"e".repeat(64),
        1
    )
    .is_err());
    let rows = load(Some(&path), &no_own).0;
    assert_eq!(
        rows.iter().map(|r| r.blocked.is_none()).collect::<Vec<_>>(),
        [true, false]
    );
    assert!(fetch_list(&client, &path, &no_own, "mine").is_err());
    // A repository the policy no longer lists is gone.
    let rows = load(Some(&path), &open()).0;
    assert_eq!(rows.len(), 1);
    assert!(fetch_list(&client, &path, &open(), "policy-corp").is_err());
}

#[test]
fn only_the_key_the_policy_allows_can_be_pinned_by_the_user() {
    let dir = TempDir::new();
    let path = dir.path().join(FILE);
    let (good, bad) = ("a".repeat(64), "b".repeat(64));
    let only = policy_of(&format!("[rights]\nonly = [\"plugin.repo.add={good}\"]\n"));
    assert!(add(&path, &only, "G", "https://g.example/", &good, 1).is_ok());
    assert!(add(&path, &only, "B", "https://b.example/", &bad, 1).is_err());
}

#[test]
fn without_a_config_folder_the_repositories_are_the_policys_only() {
    let policy = policy_of(&format!(
        "[[plugin_repo]]\nname = \"Corp\"\nurl = \"https://corp.example/\"\nkey = \"{}\"\n",
        "f".repeat(64)
    ));
    let (rows, warning) = load(None, &policy);
    assert_eq!((rows.len(), warning), (1, None));
}
