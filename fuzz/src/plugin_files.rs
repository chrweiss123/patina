// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin files: the `.patina-plugin` archive (ustar subset) with the manifest inside it, and
//! `manifest.toml` on its own. Accepted input keeps every limit the program relies on.

use std::collections::BTreeSet;

use crate::plugin::archive::{self, Archive};
use crate::plugin::manifest::{self, Manifest};
use crate::plugin::{valid_name, Right};

/// What every accepted manifest promises.
fn check_manifest(manifest: &Manifest) {
    assert!(valid_name(&manifest.name), "name {:?}", manifest.name);
    assert_eq!(manifest.api, manifest::API);
    assert!(manifest.commands.len() <= manifest::MAX_COMMANDS);
    let mut ids = BTreeSet::new();
    for command in &manifest.commands {
        assert!(valid_name(&command.id), "command id {:?}", command.id);
        assert!(ids.insert(&command.id), "command id twice: {:?}", command.id);
        for title in std::iter::once(&command.title).chain(&command.title_de) {
            assert!(title.chars().count() <= manifest::MAX_TITLE);
            assert!(!title.chars().any(crate::cleantext::is_hidden), "hidden: {title:?}");
        }
    }
    let rights: BTreeSet<Right> = manifest.rights.iter().copied().collect();
    assert_eq!(rights.len(), manifest.rights.len(), "a right twice");
    for text in [&manifest.title, &manifest.author, &manifest.description, &manifest.version]
        .into_iter()
        .chain(&manifest.title_de)
        .chain(&manifest.description_de)
    {
        assert!(!text.is_empty() && text.trim() == text.as_str());
        assert!(!text.chars().any(crate::cleantext::is_hidden), "hidden: {text:?}");
        assert!(text.chars().count() <= manifest::MAX_DESCRIPTION);
    }
    assert!(
        manifest.status_interval == 0 || manifest::STATUS_INTERVAL.contains(&manifest.status_interval)
    );
}

fn check_archive(archive: &Archive) {
    assert!(archive.manifest.len() <= archive::MAX_MANIFEST);
    assert!(archive.wasm.len() <= archive::MAX_WASM);
    assert!(archive.wasm.starts_with(archive::WASM_MAGIC));
    if let Some(sig) = &archive.signature {
        for text in [&sig.public_key, &sig.manifest_sig, &sig.wasm_sig] {
            assert!(text.len() <= archive::MAX_SMALL);
        }
    }
}

/// A plugin archive; on success its manifest is read too.
pub fn plugin_archive(data: &[u8]) {
    if let Ok(archive) = archive::parse(data) {
        check_archive(&archive);
        if let Ok(manifest) = manifest::parse(&archive.manifest) {
            check_manifest(&manifest);
        }
    }
}

/// `manifest.toml` on its own (UTF-8 only, like the archive member).
pub fn plugin_manifest(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(manifest) = manifest::parse(text) {
        check_manifest(&manifest);
        // The rights read back from their ids.
        for right in &manifest.rights {
            assert_eq!(Right::from_id(right.id()), Some(*right));
        }
    }
}
