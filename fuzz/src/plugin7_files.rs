// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin API 7: `plugin.toml` on its own, and the `.patina-plugin` package (a ustar archive
//! with a hash list and a hybrid signature). Accepted input keeps every limit and rule the
//! program relies on.

use std::collections::BTreeSet;

use crate::plugin::archive::{self, Package};
use crate::plugin::manifest::{self, Manifest};
use crate::plugin::net;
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
    // The right for the network is asked for exactly when the manifest names a server or lets
    // the user type one.
    let typed = m
        .settings
        .iter()
        .flat_map(|s| &s.items)
        .filter(|i| matches!(i.kind, manifest::SettingKind::NetTarget(_)))
        .count();
    assert_eq!(m.asks("net.fetch"), !m.net.is_empty() || typed > 0);
    assert!(m.net.len() + typed <= manifest::MAX_TARGETS || typed > manifest::MAX_TARGETS);
    if typed > 0 {
        assert!(m.api_minor >= 1);
    }
    for item in m.settings.iter().flat_map(|s| &s.items) {
        let manifest::SettingKind::NetTarget(schema) = &item.kind else {
            continue;
        };
        assert!(!schema.ports.is_empty() && schema.ports.len() <= net::MAX_SCHEMA_PORTS);
        assert!(schema.ports.iter().all(|p| *p != 0));
        assert!(schema.host.is_some() || schema.ip);
        assert!(schema.host.as_deref().is_none_or(net::valid_host_pattern));
        assert!(m.net.iter().all(|t| t.name != item.key));
        // The default is nothing or an address of the schema in its normal form.
        if let manifest::SettingValue::Text(d) = &item.default {
            if !d.is_empty() {
                let entry = net::parse_target(d, schema).expect("the default fits");
                assert_eq!(entry.id(), *d);
            }
        }
    }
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
    for item in m.settings.iter().flat_map(|s| &s.items) {
        match &item.kind {
            manifest::SettingKind::Button { command, .. } => {
                assert!(m.api_minor >= 1 && m.docks.command.contains(command));
                assert_eq!(item.default, manifest::SettingValue::Text(String::new()));
            }
            manifest::SettingKind::Tree => {
                assert!(m.api_minor >= 1);
                assert_eq!(item.default, manifest::SettingValue::Text(String::new()));
            }
            manifest::SettingKind::Choice(list) => {
                for (_, _, color) in list {
                    assert!(color
                        .as_deref()
                        .is_none_or(|c| manifest::CHOICE_COLORS.contains(&c)));
                    assert!(color.is_none() || m.api_minor >= 1);
                }
            }
            _ => {}
        }
    }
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

/// Rows of a `tree` setting: an accepted text is within the limits, kept in a normal form that
/// reads back to the same rows, and names only colours of the design.
fn check_tree(text: &str) {
    use crate::plugin::tree;
    let Ok(rows) = tree::parse(text) else {
        return;
    };
    let flat = tree::flat(&rows);
    assert!(flat.len() <= tree::MAX_ROWS);
    for (level, row) in &flat {
        assert!((1..=tree::MAX_LEVELS).contains(level));
        assert!(!row.label.is_empty());
        assert!(row.label.chars().count() <= tree::MAX_TEXT);
        assert!(row.value.chars().count() <= tree::MAX_TEXT);
        assert!(row
            .color
            .as_deref()
            .is_none_or(|c| manifest::CHOICE_COLORS.contains(&c)));
    }
    let normal = tree::canonical(&rows);
    assert!(normal.len() <= tree::MAX_BYTES || rows.is_empty());
    assert_eq!(
        tree::parse(&normal).expect("its own form is accepted"),
        rows
    );
    assert_eq!(tree::canonical(&tree::parse(&normal).unwrap()), normal);
}

/// A schema from the first byte, an address from the rest: an accepted address is in its normal
/// form (typed again it gives the same entry), on a port and a name the schema allows, and
/// without a private address unless the schema says so.
pub fn plugin7_target(data: &[u8]) {
    let Some((&flags, rest)) = data.split_first() else {
        return;
    };
    let Ok(text) = std::str::from_utf8(rest) else {
        return;
    };
    // The top bit: the rest is the text of a `tree` setting, not an address.
    if flags & 0x80 != 0 {
        check_tree(text);
        return;
    }
    let hosts = [
        None,
        Some("example.org"),
        Some("*.example.org"),
        Some("*.a.b.example.org"),
    ];
    let schema = net::NetSchema {
        host: hosts[usize::from(flags & 3)].map(str::to_owned),
        ports: [vec![443], vec![443, 8443], vec![80, 8080, 443]][usize::from((flags >> 2) % 3)]
            .clone(),
        ip: flags & 0x10 != 0,
        private: flags & 0x20 != 0,
    };
    if schema.host.is_none() && !schema.ip {
        return;
    }
    let Ok(entry) = net::parse_target(text, &schema) else {
        return;
    };
    assert!(schema.ports.contains(&entry.port));
    assert!(!entry.name.is_empty() && entry.name.len() <= 253);
    assert!(
        entry.name.bytes().all(|b| b.is_ascii_graphic()),
        "{:?}",
        entry.name
    );
    assert!(!entry.name.bytes().any(|b| b.is_ascii_uppercase()));
    let again = net::parse_target(&entry.id(), &schema).expect("its own form is accepted");
    assert_eq!(again, entry);
    assert_eq!(again.id(), entry.id());
    let resource = entry.resource();
    assert!(resource.ends_with(&format!(":{}", entry.port)));
    match entry.name.parse::<std::net::IpAddr>() {
        Ok(ip) => {
            assert!(schema.ip);
            assert!(schema.private || net::is_public(ip), "{ip}");
        }
        Err(_) => assert!(schema.host.is_some()),
    }
}
