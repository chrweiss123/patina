// SPDX-License-Identifier: GPL-3.0-or-later
//! The areas of an export file, each read by the parser of the file it stands for (pure).
//!
//! What cannot be used is left out with a notice; an area that cannot be used at all gets a
//! problem and is not offered. Host lists marked "Only on this device" are dropped here too: an
//! export never holds them, so a file that does was made by hand.

use std::collections::{BTreeMap, BTreeSet};

use super::bundle::{Bundle, Meta};
use super::Area;
use crate::hosts::lists::{self, HostsFile};
use crate::i18n::{count_text, fill, tr};
use crate::layouts::SavedLayout;
use crate::modules::broadcast::saved::{self as broadcast_saved, Selection};
use crate::plugin::Right;
use crate::snippets::Snippets;

/// A color scheme file of the export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeImport {
    pub stem: String,
    pub text: String,
    /// The scheme's name.
    pub name: String,
}

/// A plugin of the export, read far enough to compare and review it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginImport {
    pub name: String,
    /// The plugin archive as it was exported.
    pub archive: Vec<u8>,
    pub version: String,
    pub signed: bool,
    /// The rights the other device granted (only those the manifest asks for and this version
    /// can grant). A suggestion: nothing is granted from it.
    pub granted: BTreeSet<Right>,
    /// The servers of its manifest the other device approved (a suggestion, as `granted`).
    pub hosts: BTreeSet<String>,
    /// The channels of other plugins the other device let it read (a suggestion, as `granted`).
    pub reads: BTreeSet<String>,
    /// Of the manifest and the module (see [`plugin_hash`]).
    pub hash: u64,
}

/// The content of an export file.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub meta: Meta,
    /// The text of `config.toml` (read over the current settings when it is merged).
    pub settings: Option<String>,
    pub snippets: Option<Snippets>,
    pub rules: Option<crate::rules::RuleSet>,
    pub layouts: Option<Vec<SavedLayout>>,
    pub hosts: Option<HostsFile>,
    pub selections: Option<Vec<Selection>>,
    pub themes: Option<Vec<ThemeImport>>,
    pub plugins: Option<Vec<PluginImport>>,
    /// The SSH tunnels (each with its problem, if any; none starts by itself).
    pub tunnels: Option<crate::tunnels::TunnelSet>,
    /// The workspaces (an export holds no environment variables, a backup does).
    pub workspaces: Option<crate::workspaces::Workspaces>,
    /// The VPN profiles (without keys).
    pub vpn: Option<Vec<crate::vpn::Profile>>,
    /// Hints from reading the areas (translated).
    pub notices: BTreeMap<Area, Vec<String>>,
    /// Areas of the file that cannot be imported at all, with the reason (translated).
    pub problems: BTreeMap<Area, String>,
}

/// The hash a plugin is compared by: its manifest and its module.
pub fn plugin_hash(manifest: &str, wasm: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    manifest.hash(&mut hasher);
    wasm.hash(&mut hasher);
    hasher.finish()
}

impl Imported {
    /// The areas the file holds, in their order.
    pub fn areas(&self) -> impl Iterator<Item = Area> + '_ {
        self.meta.areas.iter().copied()
    }

    /// Reads each area of `bundle` with its own parser.
    pub fn from_bundle(bundle: Bundle) -> Imported {
        let mut imported = Imported {
            meta: bundle.meta,
            settings: None,
            snippets: None,
            rules: None,
            layouts: None,
            hosts: None,
            selections: None,
            themes: None,
            plugins: None,
            tunnels: None,
            workspaces: None,
            vpn: None,
            notices: BTreeMap::new(),
            problems: BTreeMap::new(),
        };
        for (area, text) in bundle.texts {
            imported.read_text(area, text);
        }
        if imported.meta.areas.contains(&Area::Themes) {
            let mut themes = Vec::new();
            for (stem, text) in bundle.themes {
                match crate::themefile::parse(&stem, &text).def {
                    Some(def) => themes.push(ThemeImport {
                        stem,
                        text,
                        name: def.name,
                    }),
                    None => imported.notice(
                        Area::Themes,
                        fill(
                            tr("The color scheme file {file} cannot be used and is left out."),
                            &[("file", &format!("{stem}.toml"))],
                        ),
                    ),
                }
            }
            imported.themes = Some(themes);
        }
        if imported.meta.areas.contains(&Area::Plugins) {
            let mut plugins = Vec::new();
            for entry in bundle.plugins {
                match read_plugin(&entry.name, entry.archive, entry.grants.as_deref()) {
                    Ok(plugin) => plugins.push(plugin),
                    Err(error) => imported.notice(
                        Area::Plugins,
                        fill(
                            tr("The plugin {name} cannot be imported: {error}"),
                            &[("name", &entry.name), ("error", &error)],
                        ),
                    ),
                }
            }
            imported.plugins = Some(plugins);
        }
        imported
    }

    fn notice(&mut self, area: Area, text: String) {
        self.notices.entry(area).or_default().push(text);
    }

    /// An area that is one file.
    fn read_text(&mut self, area: Area, text: String) {
        match area {
            Area::Settings => {
                // Only for the notices; the file is read over the current settings when merged.
                let report = crate::config::parse_over(&text, &crate::config::Settings::default());
                for notice in report.notices {
                    self.notice(area, notice);
                }
                self.settings = Some(text);
            }
            Area::Snippets => {
                let parsed = crate::snippets::parse(&text);
                for notice in parsed.notices() {
                    self.notice(area, notice);
                }
                self.snippets = Some(parsed.snippets);
            }
            Area::Rules => {
                let parsed = crate::rules::file::parse(&text);
                for notice in parsed.notices() {
                    self.notice(area, notice);
                }
                self.rules = Some(parsed.rules);
            }
            Area::Layouts => {
                let parsed = crate::layouts::parse(&text);
                for notice in parsed.notices() {
                    self.notice(area, notice);
                }
                self.layouts = Some(parsed.layouts.list);
            }
            Area::Hosts => match lists::parse_file(&text) {
                Ok(file) => {
                    let mut file = lists::kept(file);
                    file.lists.retain(|list| !list.device_only);
                    self.hosts = Some(file);
                }
                Err(error) => {
                    self.problems.insert(area, error);
                }
            },
            Area::Selections => match broadcast_saved::parse(&text) {
                Ok((list, dropped)) => {
                    if dropped > 0 {
                        self.notice(
                            area,
                            count_text(
                                dropped,
                                "1 saved broadcast selection could not be read.",
                                "{count} saved broadcast selections could not be read.",
                            ),
                        );
                    }
                    self.selections = Some(list);
                }
                Err(error) => {
                    self.problems.insert(area, error);
                }
            },
            Area::Tunnels => {
                let parsed = crate::tunnels::file::parse(&text);
                for notice in parsed.notices() {
                    self.notice(area, notice);
                }
                self.tunnels = Some(parsed.set);
            }
            Area::Workspaces => {
                let parsed = crate::workspaces::parse(&text);
                for notice in parsed.notices() {
                    self.notice(area, notice);
                }
                self.workspaces = Some(parsed.workspaces);
            }
            Area::Vpn => {
                let parsed = crate::vpn::file::parse(&text);
                if parsed.dropped > 0 {
                    self.notice(
                        area,
                        count_text(
                            parsed.dropped,
                            "1 VPN profile or line could not be read.",
                            "{count} VPN profiles or lines could not be read.",
                        ),
                    );
                }
                self.vpn = Some(parsed.profiles);
            }
            // Never one file.
            Area::Themes | Area::Plugins => {}
        }
    }
}

/// A plugin of the export: its archive and manifest must be readable, the manifest must name the
/// plugin as the file does, and a signature must verify (the install review would refuse it too;
/// one that does not is never shown as "Signed").
fn read_plugin(name: &str, archive: Vec<u8>, grants: Option<&str>) -> Result<PluginImport, String> {
    let parsed = crate::plugin::archive::parse(&archive).map_err(|error| error.message())?;
    let manifest =
        crate::plugin::manifest::parse(&parsed.manifest).map_err(|error| error.message())?;
    if manifest.name != name {
        return Err(tr("The plugin's name does not match its file name.").to_owned());
    }
    if let Some(sig) = &parsed.signature {
        crate::plugin::trust::verify(sig, parsed.manifest.as_bytes(), &parsed.wasm)?;
    }
    let grants = grants
        .map(|text| crate::plugin::install::parse_grants(text, &manifest))
        .unwrap_or_default();
    Ok(PluginImport {
        name: name.to_owned(),
        hash: plugin_hash(&parsed.manifest, &parsed.wasm),
        version: manifest.version,
        signed: parsed.signature.is_some(),
        granted: grants.rights,
        hosts: grants.hosts,
        reads: grants.reads,
        archive,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::bundle::tests::sample;

    #[test]
    fn every_area_is_read_by_its_parser() {
        let mut bundle = sample();
        bundle.texts.insert(
            Area::Snippets,
            "[[snippet]]\nname = \"Hello\"\ntext = \"echo hi\"\n".into(),
        );
        bundle.texts.insert(
            Area::Hosts,
            "[[list]]\nname = \"a\"\nhosts = [\"h1\"]\n\n[[list]]\nname = \"mine\"\ndevice_only = true\nhosts = [\"p1\"]\n\n[[note]]\nhost = \"h1\"\ntext = \"one\"\n".into(),
        );
        bundle.themes = vec![
            (
                "good".into(),
                "name = \"Good one\"\nextends = \"patina-dark\"\n".into(),
            ),
            ("broken".into(), "this is no theme\n".into()),
        ];
        let imported = Imported::from_bundle(bundle);
        assert_eq!(imported.areas().count(), 11);
        assert_eq!(imported.workspaces.as_ref().unwrap().list[0].name, "Lab");
        assert_eq!(
            imported.settings.as_deref(),
            Some("[general]\nlanguage = \"de\"\n")
        );
        assert_eq!(imported.snippets.as_ref().unwrap().list[0].name, "Hello");
        assert_eq!(imported.layouts.as_ref().map(Vec::len), Some(0));
        let hosts = imported.hosts.as_ref().unwrap();
        assert_eq!(hosts.lists.len(), 1, "a flagged list is never imported");
        assert_eq!(hosts.notes.len(), 1);
        let selections = imported.selections.as_ref().unwrap();
        assert_eq!(selections.len(), 1);
        assert_eq!(selections[0].hosts, ["h1"]);
        let themes = imported.themes.as_ref().unwrap();
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].name, "Good one");
        assert!(imported.notices[&Area::Themes][0].contains("broken.toml"));
        let plugins = imported.plugins.as_ref().unwrap();
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].name, "demo");
        assert_eq!(plugins[0].version, "1.0.0");
        assert!(!plugins[0].signed);
        assert_eq!(
            plugins[0].granted,
            [Right::Hosts].into_iter().collect::<BTreeSet<_>>()
        );
        let tunnels = imported.tunnels.as_ref().unwrap();
        assert_eq!(tunnels.list.len(), 1);
        assert_eq!(tunnels.list[0].name, "db");
        assert_eq!(tunnels.list[0].problem, None);
        assert!(!imported.notices.contains_key(&Area::Tunnels));
        assert!(imported.problems.is_empty());
    }

    #[test]
    fn a_tunnel_with_a_problem_is_read_with_a_notice() {
        let mut bundle = sample();
        bundle.texts.insert(
            Area::Tunnels,
            "[[tunnel]]\nname = \"bad\"\nkind = \"local\"\nhost = \"-oProxyCommand=x\"\nlisten = 1\ntarget = \"t\"\ntarget_port = 2\n".into(),
        );
        let imported = Imported::from_bundle(bundle);
        let tunnels = imported.tunnels.as_ref().unwrap();
        assert_eq!(tunnels.list.len(), 1);
        assert!(tunnels.list[0].problem.is_some());
        assert_eq!(imported.notices[&Area::Tunnels].len(), 1);
    }

    #[test]
    fn unusable_parts_are_named() {
        let mut bundle = sample();
        bundle
            .texts
            .insert(Area::Hosts, "[[list]]\nname = \"a\"\nhosts = [1, \n".into());
        bundle.plugins[0].name = "other".into();
        bundle.plugins.push(crate::transfer::bundle::PluginEntry {
            name: "broken".into(),
            archive: b"not an archive".to_vec(),
            grants: None,
        });
        let imported = Imported::from_bundle(bundle);
        assert!(imported.problems.contains_key(&Area::Hosts));
        assert!(imported.hosts.is_none());
        assert!(imported.plugins.as_ref().unwrap().is_empty());
        let notices = &imported.notices[&Area::Plugins];
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(notices[0].contains("other") && notices[1].contains("broken"));
    }

    #[test]
    fn a_plugin_counts_as_signed_only_when_its_signature_verifies() {
        use crate::plugin::archive::SignatureFiles;
        use crate::plugin::fixtures;
        let good = read_plugin("demo", fixtures::signed(&fixtures::signature_a()), None).unwrap();
        assert!(good.signed);
        // The three files are there, but key A did not make signature B.
        let mixed = SignatureFiles {
            public_key: fixtures::PUB_A.into(),
            ..fixtures::signature_b()
        };
        assert!(read_plugin("demo", fixtures::signed(&mixed), None).is_err());
        let garbage = SignatureFiles {
            public_key: "garbage".into(),
            manifest_sig: "garbage".into(),
            wasm_sig: "garbage".into(),
        };
        assert!(read_plugin("demo", fixtures::signed(&garbage), None).is_err());
        let unsigned = fixtures::unsigned(fixtures::MANIFEST, fixtures::WASM);
        assert!(!read_plugin("demo", unsigned, None).unwrap().signed);
    }

    #[test]
    fn the_hash_follows_manifest_and_module() {
        let a = plugin_hash("api = 1\n", b"\0asm");
        assert_eq!(a, plugin_hash("api = 1\n", b"\0asm"));
        assert_ne!(a, plugin_hash("api = 2\n", b"\0asm"));
        assert_ne!(a, plugin_hash("api = 1\n", b"\0asm\x01"));
    }
}
