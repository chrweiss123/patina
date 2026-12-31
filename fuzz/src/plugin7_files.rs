// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin API 7: `plugin.toml` on its own, and the `.patina-plugin` package (a ustar archive
//! with a hash list and a hybrid signature). Accepted input keeps every limit and rule the
//! program relies on.

use std::collections::BTreeSet;

use crate::plugin::archive::{self, Package};
use crate::plugin::manifest::{self, Manifest};
use crate::plugin::{repo, sign};

/// A manifest that was accepted: ids, version, counts, and rights and docks that agree.
fn check_manifest(m: &Manifest) {
    assert!(manifest::valid_plugin_id(&m.id), "{:?}", m.id);
    let version: Vec<&str> = m.version.split('.').collect();
    assert!(
        version.len() == 3 && version.iter().all(|p| p.parse::<u32>().is_ok()),
        "{:?}",
        m.version
    );
    assert!((1..=manifest::MAX_AUTHORS).contains(&m.authors.len()));
    assert!(m.rights.len() <= manifest::MAX_RIGHTS);
    let mut seen = BTreeSet::new();
    for right in &m.rights {
        assert!(manifest::right_known(&right.id), "{:?}", right.id);
        assert!(seen.insert(&right.id), "twice: {:?}", right.id);
        assert!(!right.why.is_empty() && right.why.chars().count() <= manifest::MAX_WHY);
    }
    for (right, ids) in m.docks.used() {
        assert!(m.asks(right), "{right} without its right");
        assert!(ids.len() <= manifest::MAX_DOCK_IDS);
    }
    assert_eq!(m.asks("net.fetch"), !m.net.is_empty());
    // API 7.1: what only 7.1 knows says so; the list of Patina commands and its right agree;
    // every `enabled_by` names a declared contribution and a flag of the manifest.
    assert!(m.api_minor <= manifest::API_MINOR);
    if m.api_minor == 0 {
        assert!(m
            .rights
            .iter()
            .all(|r| !manifest::RIGHTS_71.contains(&r.id.as_str())));
        assert!(m.patina_commands.is_empty() && !m.docks.code_marks);
        assert!(m.docks.enabled_by.is_empty());
    }
    assert_eq!(m.asks("commands.patina"), !m.patina_commands.is_empty());
    assert!(m.patina_commands.len() <= manifest::MAX_PATINA_COMMANDS);
    assert!(m.patina_commands.iter().all(|c| !c.starts_with("plugin.")));
    if m.docks.code_marks {
        assert!(m.asks("dock.mark") && m.asks("pane.read"));
    }
    assert!(m.docks.enabled_by.len() <= manifest::MAX_ENABLED_BY);
    for setting in m.docks.enabled_by.values() {
        assert!(m
            .settings
            .iter()
            .flat_map(|s| &s.items)
            .any(|i| { i.key == *setting && matches!(i.kind, manifest::SettingKind::Flag) }));
    }
    assert_eq!(m.asks("dock.settings"), !m.settings.is_empty());
    assert!(m.net.len() <= manifest::MAX_TARGETS);
    assert!(m.settings.len() <= manifest::MAX_SECTIONS);
    // Every file it names can be a member of a package, and the entry is one of them.
    let files = m.files();
    assert!(files.contains(&m.entry.file().to_owned()));
    for f in &files {
        assert!(archive::member_limit(f).is_some(), "{f:?}");
    }
    assert!(!m.summary().is_empty());
}

/// `plugin.toml` (UTF-8 only, like the archive member).
pub fn plugin7_manifest(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(m) = manifest::parse(text) {
        check_manifest(&m);
    }
}

/// A package that was opened: its files are the ones the manifest names, within their limits,
/// and it can be written again and read back the same.
fn check_package(p: &Package) {
    check_manifest(&p.manifest);
    let names: BTreeSet<String> = p.manifest.files().into_iter().collect();
    assert_eq!(p.files.keys().cloned().collect::<BTreeSet<_>>(), names);
    for (name, bytes) in &p.files {
        let limit = archive::member_limit(name).expect("a member name");
        assert!(bytes.len() <= limit, "{name}");
    }
    assert!(p.hashes.len() <= archive::MAX_HASHES);
    assert_eq!(p.signature.is_some(), p.signer.is_some());
    if let Some(fp) = &p.signer {
        assert!(sign::fingerprint_ok(fp), "{fp:?}");
    }
    let again = p.to_bytes().expect("a package opened can be written");
    assert_eq!(archive::open(&again).expect("and read again"), *p);
}

/// A package; the same bytes are also read as the signed list of a repository.
pub fn plugin7_archive(data: &[u8]) {
    if let Ok(p) = archive::open(data) {
        check_package(&p);
    }
    if let Ok(index) = repo::parse_index(data) {
        assert!(index.entries.len() <= crate::plugin::repo::MAX_ENTRIES);
    }
}
