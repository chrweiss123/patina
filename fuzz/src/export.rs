// SPDX-License-Identifier: GPL-3.0-or-later
//! The export file (`.patina-export`): the container and its description. Accepted input keeps
//! the limits, names and areas the import relies on, and is written back to the same content.
//! Its areas then go through the import as far as it is pure: reading each area, merging and
//! replacing into a fixed state of this device, and the preview.

use std::collections::{BTreeMap, BTreeSet};

use crate::config::{self, Settings};
use crate::hosts::lists::{HostList, HostNote, HostsFile};
use crate::transfer::bundle::{self, Bundle, BundleError};
use crate::transfer::imported::Imported;
use crate::transfer::merge::{self, Current, LocalPlugin, LocalTheme};
use crate::transfer::preview::{self, MAX_LISTED};
use crate::transfer::{Area, Mode};

/// An export file.
pub fn export_file(data: &[u8]) {
    let Ok(read) = bundle::read(data) else {
        return;
    };
    assert!((1..=bundle::FORMAT).contains(&read.meta.format));
    // At most 20 characters of the file's text, and "…" when it was cut.
    assert!(read.meta.patina.chars().count() <= 21);
    assert!(!read.meta.patina.chars().any(crate::cleantext::is_hidden));
    assert!(read.themes.len() <= crate::themefile::MAX_THEMES);
    assert!(read.plugins.len() <= crate::plugin::MAX_INSTALLED);
    for (stem, text) in &read.themes {
        assert!(crate::themefile::stem_ok(stem), "stem {stem:?}");
        assert!(text.len() as u64 <= crate::themefile::MAX_FILE_BYTES);
    }
    for plugin in &read.plugins {
        assert!(
            crate::plugin::valid_name(&plugin.name),
            "name {:?}",
            plugin.name
        );
        assert!(plugin.archive.len() as u64 <= crate::plugin::archive::MAX_ARCHIVE);
    }
    for (area, text) in &read.texts {
        let (_, max) = area.info().file.expect("a text area is one file");
        assert!(text.len() as u64 <= max);
        assert!(read.meta.areas.contains(area));
    }
    match bundle::write(&read) {
        Ok(written) => assert_eq!(bundle::read(&written).as_ref(), Ok(&read)),
        // Only when the input left out the closing blocks right at the limit.
        Err(BundleError::TooLarge) => {}
        Err(error) => panic!("an accepted file cannot be written: {error:?}"),
    }
    import(read);
}

/// This device: a profile with its environment, shortcuts, a snippet, a shared and a private
/// host list with notes, a color scheme and a plugin.
fn current() -> Current {
    let mut settings = Settings::default();
    settings.general.log_level = config::LogLevelSetting::Debug;
    settings.appearance.font_size = 17.0;
    settings.meter.disk_device = "sda".into();
    settings.keys.insert("new_tab".into(), "ctrl+t".into());
    settings.profiles.list.push(crate::profiles::Profile {
        name: "Work".into(),
        shell: "/bin/bash".into(),
        env: vec![("TOKEN".into(), "local".into())],
        ..crate::profiles::Profile::default()
    });
    settings.profiles.default = "Work".into();
    settings.snippets.list.push(crate::snippets::Snippet {
        name: "Disk".into(),
        text: "df -h".into(),
        ..crate::snippets::Snippet::default()
    });
    settings.rules.automatic.allow.push("uptime".into());
    settings.rules.list.push(crate::rules::Spec {
        name: "Disk".into(),
        pattern: "full".into(),
        message: "Disk full".into(),
        ..crate::rules::Spec::default()
    });
    let list = |name: &str, host: &str, device_only: bool| HostList {
        name: name.into(),
        user: Default::default(),
        hosts: vec![host.into()],
        device_only,
    };
    let note = |host: &str| HostNote {
        host: host.into(),
        text: "note".into(),
    };
    Current {
        settings,
        hosts: HostsFile {
            lists: vec![list("web", "web1", false), list("lab", "lab1", true)],
            notes: vec![note("web1"), note("lab1")],
            connections: Vec::new(),
        },
        selections: vec![crate::modules::broadcast::saved::Selection {
            name: "web".into(),
            hosts: vec!["web1".into()],
            patterns: Vec::new(),
        }],
        themes: vec![LocalTheme {
            stem: "mine".into(),
            file: "mine.toml".into(),
            text: "name = \"Mine\"\n".into(),
            name: "Mine".into(),
        }],
        // A `link.toml` here that is not a usable color scheme.
        blocked_themes: BTreeSet::from(["link".to_owned()]),
        plugins: vec![LocalPlugin {
            name: "demo".into(),
            version: "1.0.0".into(),
            hash: 0,
        }],
        vpn: Vec::new(),
    }
}

/// The import of an accepted file keeps what belongs to this device, and the limits.
fn import(read: Bundle) {
    let areas = read.meta.areas.clone();
    let imported = Imported::from_bundle(read);
    assert!(imported.areas().eq(areas.iter().copied()));
    if let Some(hosts) = &imported.hosts {
        assert!(hosts.lists.iter().all(|list| !list.device_only));
    }
    // A plugin the preview calls signed has a signature that verifies.
    for plugin in imported.plugins.iter().flatten() {
        let parsed = crate::plugin::archive::parse(&plugin.archive).expect("read before");
        assert_eq!(plugin.signed, parsed.signature.is_some());
        if let Some(sig) = &parsed.signature {
            let verified =
                crate::plugin::trust::verify(sig, parsed.manifest.as_bytes(), &parsed.wasm);
            assert!(verified.is_ok(), "{} counts as signed", plugin.name);
        }
    }
    let current = current();
    for mode in [Mode::Merge, Mode::Replace] {
        let choices: BTreeMap<Area, Mode> = areas.iter().map(|area| (*area, mode)).collect();
        let merged = merge::merge(&imported, &current, &choices);
        if let Some(settings) = &merged.settings {
            // The device values (and the profile environments by name) are this device's.
            assert!(config::with_device_values(settings.clone(), &current.settings) == *settings);
            assert!(settings.snippets.list.len() <= crate::snippets::MAX_SNIPPETS);
            // The switch "automatic" belongs to this device (off here), whatever the file says.
            assert!(!settings.rules.automatic.enabled);
            assert!(settings.rules.list.len() <= crate::rules::MAX_RULES);
            assert!(settings.rules.automatic.allow.len() <= crate::rules::MAX_ALLOW);
            assert!(settings.layouts.list.len() <= crate::layouts::MAX_LAYOUTS);
            assert!(settings.profiles.list.len() <= crate::profiles::MAX_PROFILES);
            assert!(settings.keys.len() <= config::MAX_KEY_ENTRIES);
        }
        if let Some(hosts) = &merged.hosts {
            // The private list stays as it is, and so does the note of its host.
            assert!(hosts.lists.contains(&current.hosts.lists[1]));
            assert_eq!(
                hosts.lists.iter().filter(|list| list.device_only).count(),
                1
            );
            assert!(hosts.notes.contains(&current.hosts.notes[1]));
        }
        if let Some(selections) = &merged.selections {
            // As the file keeps them: each one valid, within the limit.
            assert!(selections.len() <= crate::modules::broadcast::saved::MAX_SELECTIONS);
            for selection in selections {
                assert_eq!(selection.normalised().as_ref(), Some(selection));
            }
        }
        if let Some(themes) = &merged.themes {
            assert!(themes
                .write
                .iter()
                .all(|(stem, _)| crate::themefile::stem_ok(stem) && stem != "link"));
        }
        for area in preview::preview(&imported, &current, &choices) {
            assert!(areas.contains(&area.area));
            // Every change to check is listed, first; of the others at most MAX_LISTED.
            let marked = area
                .changes
                .iter()
                .filter(|change| change.sensitive)
                .count();
            assert_eq!(marked, area.sensitive);
            assert!(area.changes[..marked].iter().all(|change| change.sensitive));
            assert!(area.changes.len() - marked <= MAX_LISTED);
            assert_eq!(
                area.added + area.changed + area.removed,
                area.changes.len() + area.more
            );
            for change in &area.changes {
                assert!(!change.label.chars().any(crate::cleantext::is_hidden));
            }
        }
    }
}
