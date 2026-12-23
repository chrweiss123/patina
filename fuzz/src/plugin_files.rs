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
    assert!((1..=manifest::API).contains(&manifest.api));
    // API 1 has none of the stage-2 parts; the servers are few, valid and each once.
    if manifest.api == 1 {
        assert!(manifest.network.is_empty() && manifest.refresh_interval == 0);
    }
    assert!(manifest.network.len() <= crate::plugin::net::MAX_HOSTS);
    for (at, host) in manifest.network.iter().enumerate() {
        assert_eq!(
            crate::plugin::net::parse_host_entry(&host.id()).as_ref(),
            Some(host)
        );
        assert!(!manifest.network[..at].contains(host), "a server twice");
    }
    assert!(
        manifest.refresh_interval == 0
            || manifest::REFRESH_INTERVAL.contains(&manifest.refresh_interval)
    );
    assert!(manifest.commands.len() <= manifest::MAX_COMMANDS);
    let mut ids = BTreeSet::new();
    for command in &manifest.commands {
        assert!(valid_name(&command.id), "command id {:?}", command.id);
        assert!(
            ids.insert(&command.id),
            "command id twice: {:?}",
            command.id
        );
        for title in std::iter::once(&command.title).chain(&command.title_de) {
            assert!(title.chars().count() <= manifest::MAX_TITLE);
            assert!(
                !title.chars().any(crate::cleantext::is_hidden),
                "hidden: {title:?}"
            );
        }
    }
    let rights: BTreeSet<Right> = manifest.rights.iter().copied().collect();
    assert_eq!(rights.len(), manifest.rights.len(), "a right twice");
    for text in [
        &manifest.title,
        &manifest.author,
        &manifest.description,
        &manifest.version,
    ]
    .into_iter()
    .chain(&manifest.title_de)
    .chain(&manifest.description_de)
    {
        assert!(!text.is_empty() && text.trim() == text.as_str());
        assert!(
            !text.chars().any(crate::cleantext::is_hidden),
            "hidden: {text:?}"
        );
        assert!(text.chars().count() <= manifest::MAX_DESCRIPTION);
    }
    assert!(
        manifest.status_interval == 0
            || manifest::STATUS_INTERVAL.contains(&manifest.status_interval)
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

/// A plugin's answer, for every kind of call: what is accepted keeps the rules the app relies on
/// (valid ssh targets, snippets that never press Enter, few actions, harmless text to send).
pub fn plugin_output(data: &[u8]) {
    use crate::plugin::api::{self, Action, Call, Output};
    let calls = [
        Call::Command {
            id: "x".into(),
            context: None,
        },
        Call::Hosts,
        Call::Snippets,
        Call::Status,
        Call::Refresh,
    ];
    for call in &calls {
        let Ok(output) = api::parse_output(call, data, "fuzz", "Fuzz") else {
            continue;
        };
        match output {
            Output::Hosts { hosts, .. } => {
                assert!(hosts.len() <= api::MAX_HOSTS);
                for host in &hosts {
                    assert!(crate::hosts::validate_host(&host.name), "{:?}", host.name);
                    assert!(!host.name.starts_with('-'));
                    if let Some(user) = &host.user {
                        assert!(crate::hosts::validate_user(user) && !user.starts_with('-'));
                    }
                }
            }
            Output::Snippets { snippets, .. } => {
                assert!(snippets.len() <= api::MAX_SNIPPETS);
                for snippet in &snippets {
                    assert!(!snippet.enter, "a plugin snippet presses Enter");
                    assert!(crate::snippets::check_text(&snippet.text).is_ok());
                    assert!(snippet.scope.check().is_ok());
                    assert!(!snippet.name.chars().any(crate::cleantext::is_hidden));
                }
            }
            Output::Actions(actions) => {
                assert!(actions.len() <= api::MAX_ACTIONS);
                for action in &actions {
                    match action {
                        Action::Send { text, .. } => {
                            assert!(call.may_send(), "a background call sends text");
                            assert!(api::send_text_ok(text));
                            assert!(text.len() <= api::MAX_SEND);
                            assert!(!text
                                .chars()
                                .any(|c| c.is_control() && c != '\n' && c != '\t'));
                        }
                        Action::Status { text, secs } => {
                            assert!(
                                !text.is_empty() && text.chars().count() <= api::MAX_STATUS_CHARS
                            );
                            assert!(!text.chars().any(crate::cleantext::is_hidden));
                            assert!(api::STATUS_SECS.contains(secs));
                        }
                        Action::Publish { channel, data } => {
                            assert!(call.may_publish(), "a command publishes");
                            assert!(crate::plugin::valid_name(channel), "{channel:?}");
                            let json = serde_json::to_vec(data).unwrap();
                            assert!(json.len() <= crate::plugin::channels::MAX_DATA);
                        }
                    }
                }
            }
        }
    }
}
