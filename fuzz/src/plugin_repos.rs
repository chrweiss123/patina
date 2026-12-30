// SPDX-License-Identifier: GPL-3.0-or-later
//! `plugin-repos.toml`: the repositories of the user, what was accepted from them, the daily
//! look and the trusted sources. The user may edit it by hand and a backup may bring back an
//! old one, so it is not trusted on reading.

use crate::plugin::sources::{self, RepoUrl};

/// Whatever the bytes are, reading gives a list within every limit, with valid addresses and
/// keys only, and what is written reads back as the same list.
pub fn plugin_repos(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let file = sources::parse_repo_file(text);
    assert!(file.repos.len() <= sources::MAX_USER_REPOS);
    assert!(file.seen.len() <= sources::MAX_SEEN);
    assert!(file.trusted.repos.len() <= sources::MAX_TRUSTED_REPOS);
    assert!(file.trusted.keys.len() <= sources::MAX_TRUSTED_KEYS);
    for repo in &file.repos {
        assert!(sources::key_ok(&repo.key), "{:?}", repo.key);
        assert_eq!(RepoUrl::parse(repo.url.as_str()).as_ref(), Ok(&repo.url));
        assert!(!repo.id.starts_with(sources::POLICY_PREFIX));
    }
    for daily in &file.daily {
        assert!(sources::key_ok(&daily.key), "{:?}", daily.key);
        assert!(RepoUrl::parse(&daily.url).is_ok(), "{:?}", daily.url);
        // Never two choices for the same address and key.
        assert_eq!(
            file.daily
                .iter()
                .filter(|d| d.url == daily.url && d.key == daily.key)
                .count(),
            1
        );
    }
    for trusted in &file.trusted.repos {
        assert!(sources::key_ok(&trusted.key));
    }
    for key in &file.trusted.keys {
        assert!(sources::key_ok(&key.key));
        assert!(!key.label.contains('\n'));
    }
    let written = sources::serialize_repo_file(&file);
    let again = sources::parse_repo_file(&written);
    assert_eq!(again, file);
    assert_eq!(sources::serialize_repo_file(&again), written);
}
