// SPDX-License-Identifier: GPL-3.0-or-later
//! Merging an import into the current state, per area (pure).
//!
//! | area | Merge | Replace |
//! |------|-------|---------|
//! | Settings & shortcuts | the file's values; shortcuts and profiles by name (the file wins, local ones stay) | the file's values, shortcuts and profiles |
//! | Snippets, Layouts | by name (the file wins in place, new ones last), up to the limit | the file's list |
//! | Host lists & notes | lists by name, notes by host (the file wins) | the file's lists and notes |
//! | Own color schemes | the file's are written (the file wins) | ... and other local ones removed |
//! | Plugins | new or different ones go to the install review | (not offered) |
//!
//! Always kept: the settings of this device (`config::DEVICE_KEYS`) and the environment of each
//! profile (by name), host lists marked "Only on this device" (they also win a name clash) and
//! the notes of hosts only they hold.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::imported::{Imported, PluginImport, ThemeImport};
use super::{Area, Mode};
use crate::config::{self, Settings};
use crate::hosts::lists::{self, HostList, HostNote, HostsFile};
use crate::i18n::{fill, tr};

/// A valid color scheme file of this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTheme {
    pub stem: String,
    /// Its name in the folder (`<stem>.toml`, the ending in any case).
    pub file: String,
    pub text: String,
    /// The scheme's name.
    pub name: String,
}

/// An installed plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalPlugin {
    pub name: String,
    pub version: String,
    /// See `imported::plugin_hash`.
    pub hash: u64,
}

/// The state an import is merged into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Current {
    /// With the snippets and layouts.
    pub settings: Settings,
    pub hosts: HostsFile,
    pub themes: Vec<LocalTheme>,
    pub plugins: Vec<LocalPlugin>,
}

/// What happens to the color scheme files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeChanges {
    /// Written as `<stem>.toml`: stem and text.
    pub write: Vec<(String, String)>,
    /// File names removed from the folder.
    pub remove: Vec<String>,
}

/// The result of merging the chosen areas.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Merged {
    /// The new settings (with snippets and layouts) when one of these areas is imported.
    pub settings: Option<Settings>,
    pub hosts: Option<HostsFile>,
    pub themes: Option<ThemeChanges>,
    /// Plugins that are new or differ from the installed ones (each goes through the review).
    pub plugins: Vec<PluginImport>,
    /// Hints of the merge (translated), by area.
    pub notices: BTreeMap<Area, Vec<String>>,
}

/// Names of snippets, layouts and profiles compare without regard to case.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// `current` with the entries of `file`: an entry with the same name is replaced in place, a new
/// one is added at the end while there is room for it (at most `max`). Also returns how many
/// did not fit.
fn by_name<T: Clone>(
    current: &[T],
    file: &[T],
    name: impl Fn(&T) -> &str,
    max: usize,
) -> (Vec<T>, usize) {
    let mut list = current.to_vec();
    let mut left_out = 0;
    for entry in file {
        match list
            .iter()
            .position(|known| same_name(name(known), name(entry)))
        {
            Some(index) => list[index] = entry.clone(),
            None if list.len() < max => list.push(entry.clone()),
            None => left_out += 1,
        }
    }
    (list, left_out)
}

/// The hosts (by `lists::note_key`) that only lists marked "Only on this device" hold.
pub fn private_hosts(file: &HostsFile) -> HashSet<String> {
    let keys = |device_only: bool| {
        file.lists
            .iter()
            .filter(move |list| list.device_only == device_only)
            .flat_map(|list| list.hosts.iter().map(|host| lists::note_key(host)))
    };
    let shared: HashSet<String> = keys(false).collect();
    keys(true).filter(|key| !shared.contains(key)).collect()
}

/// What an export holds of `hosts.toml`: no list marked "Only on this device" and no note of a
/// host only such lists hold.
pub fn exported_hosts(file: &HostsFile) -> HostsFile {
    let private = private_hosts(file);
    HostsFile {
        lists: file
            .lists
            .iter()
            .filter(|list| !list.device_only)
            .cloned()
            .collect(),
        notes: file
            .notes
            .iter()
            .filter(|note| !private.contains(&lists::note_key(&note.host)))
            .cloned()
            .collect(),
    }
}

/// Merges the chosen areas (`choices`) of `imported` into `current`. Areas the file does not
/// hold, or cannot be imported, are left alone.
pub fn merge(imported: &Imported, current: &Current, choices: &BTreeMap<Area, Mode>) -> Merged {
    let mut merged = Merged::default();
    let chosen = |area: Area| {
        choices
            .get(&area)
            .copied()
            .filter(|_| !imported.problems.contains_key(&area))
    };
    let mut settings: Option<Settings> = None;
    if let (Some(mode), Some(text)) = (chosen(Area::Settings), &imported.settings) {
        let (read, notices) = merge_settings(text, &current.settings, mode);
        settings = Some(read);
        merged.notices.insert(Area::Settings, notices);
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Snippets), &imported.snippets) {
        let target = settings.get_or_insert_with(|| current.settings.clone());
        let (list, left_out) = match mode {
            Mode::Merge => by_name(
                &current.settings.snippets.list,
                &file.list,
                |snippet| snippet.name.as_str(),
                crate::snippets::MAX_SNIPPETS,
            ),
            Mode::Replace => (file.list.clone(), 0),
        };
        target.snippets.list = list;
        if left_out > 0 {
            merged.notices.insert(
                Area::Snippets,
                vec![fill(
                    tr("{count} snippets do not fit and are left out."),
                    &[("count", &left_out.to_string())],
                )],
            );
        }
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Layouts), &imported.layouts) {
        let target = settings.get_or_insert_with(|| current.settings.clone());
        let old = &current.settings.layouts.list;
        let (mut list, left_out) = match mode {
            Mode::Merge => by_name(
                old,
                file,
                |layout| layout.name.as_str(),
                crate::layouts::MAX_LAYOUTS,
            ),
            Mode::Replace => (file.clone(), 0),
        };
        crate::layouts::keep_ids(old, &mut list);
        target.layouts.list = list;
        if left_out > 0 {
            merged.notices.insert(
                Area::Layouts,
                vec![fill(
                    tr("{count} layouts do not fit and are left out."),
                    &[("count", &left_out.to_string())],
                )],
            );
        }
    }
    merged.settings = settings;
    if let (Some(mode), Some(file)) = (chosen(Area::Hosts), &imported.hosts) {
        let mut notices = Vec::new();
        merged.hosts = Some(merge_hosts(file, &current.hosts, mode, &mut notices));
        merged.notices.insert(Area::Hosts, notices);
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Themes), &imported.themes) {
        merged.themes = Some(merge_themes(file, &current.themes, mode));
    }
    if let (Some(_), Some(file)) = (chosen(Area::Plugins), &imported.plugins) {
        merged.plugins = file
            .iter()
            .filter(|plugin| {
                current
                    .plugins
                    .iter()
                    .find(|local| local.name == plugin.name)
                    .is_none_or(|local| local.hash != plugin.hash)
            })
            .cloned()
            .collect();
    }
    merged
}

/// The settings of the file (`text`) merged into `current`, with the notices.
fn merge_settings(text: &str, current: &Settings, mode: Mode) -> (Settings, Vec<String>) {
    let mut notices = Vec::new();
    let read = match mode {
        Mode::Merge => {
            let mut read = config::parse_over(text, current).settings;
            // Shortcuts: those of the file, then the local ones it does not have, up to the limit.
            let mut keys = std::mem::take(&mut read.keys);
            for (action, chord) in &current.keys {
                if keys.len() >= config::MAX_KEY_ENTRIES {
                    break;
                }
                keys.entry(action.clone()).or_insert_with(|| chord.clone());
            }
            read.keys = keys;
            // Profiles by name: the file's replace local ones in place (keeping the local name,
            // so its environment stays), new ones come last.
            let mut list = current.profiles.list.clone();
            let mut left_out = 0;
            for profile in std::mem::take(&mut read.profiles.list) {
                match list
                    .iter()
                    .position(|known| same_name(&known.name, &profile.name))
                {
                    Some(index) => {
                        let name = std::mem::take(&mut list[index].name);
                        list[index] = crate::profiles::Profile { name, ..profile };
                    }
                    None if list.len() < crate::profiles::MAX_PROFILES => list.push(profile),
                    None => left_out += 1,
                }
            }
            if left_out > 0 {
                notices.push(fill(
                    tr("{count} profiles do not fit and are left out."),
                    &[("count", &left_out.to_string())],
                ));
            }
            // The file's default profile (as named here) if there is one, else the local one.
            let default = list
                .iter()
                .find(|profile| same_name(&profile.name, &read.profiles.default))
                .map(|profile| profile.name.clone());
            read.profiles.default = default.unwrap_or_else(|| current.profiles.default.clone());
            read.profiles.list = list;
            read
        }
        Mode::Replace => {
            let base = config::with_device_values(Settings::default(), current);
            let mut read = config::parse_over(text, &base).settings;
            // Snippets and layouts are areas of their own.
            read.snippets = current.snippets.clone();
            read.layouts.list = current.layouts.list.clone();
            read
        }
    };
    // The settings of this device, and each profile's environment, stay.
    (config::with_device_values(read, current), notices)
}

/// The host lists and notes of the file merged into `current`. The notes of hosts that only
/// lists marked "Only on this device" hold stay as they are (they come first, so the limit of
/// notes never drops them).
fn merge_hosts(
    file: &HostsFile,
    current: &HostsFile,
    mode: Mode,
    notices: &mut Vec<String>,
) -> HostsFile {
    let local_only: HashSet<&str> = current
        .lists
        .iter()
        .filter(|list| list.device_only)
        .map(|list| list.name.as_str())
        .collect();
    let mut incoming: Vec<HostList> = Vec::new();
    for list in file.lists.iter().filter(|list| !list.device_only) {
        if local_only.contains(list.name.as_str()) {
            notices.push(fill(
                tr("“{name}” is marked “Only on this device” here; the list of that name in the file is left out."),
                &[("name", &crate::hosts::printable(&list.name))],
            ));
        } else {
            incoming.push(list.clone());
        }
    }
    let private = private_hosts(current);
    let file_notes = file
        .notes
        .iter()
        .filter(|note| !private.contains(&lists::note_key(&note.host)));
    match mode {
        Mode::Merge => {
            let mut all = current.lists.clone();
            let mut at: HashMap<String, usize> = HashMap::new();
            for (index, list) in all.iter().enumerate() {
                at.entry(list.name.clone()).or_insert(index);
            }
            for list in incoming {
                match at.get(&list.name) {
                    Some(&index) => all[index] = list,
                    None => {
                        at.insert(list.name.clone(), all.len());
                        all.push(list);
                    }
                }
            }
            let mut notes = current.notes.clone();
            let mut at: HashMap<String, usize> = HashMap::new();
            for (index, note) in notes.iter().enumerate() {
                at.entry(lists::note_key(&note.host)).or_insert(index);
            }
            for note in file_notes {
                let key = lists::note_key(&note.host);
                match at.get(&key) {
                    Some(&index) => notes[index] = note.clone(),
                    None => {
                        at.insert(key, notes.len());
                        notes.push(note.clone());
                    }
                }
            }
            HostsFile {
                lists: all,
                notes: lists::clean_notes(notes),
            }
        }
        Mode::Replace => {
            let mut all = incoming;
            all.extend(
                current
                    .lists
                    .iter()
                    .filter(|list| list.device_only)
                    .cloned(),
            );
            let mut notes: Vec<HostNote> = current
                .notes
                .iter()
                .filter(|note| private.contains(&lists::note_key(&note.host)))
                .cloned()
                .collect();
            notes.extend(file_notes.cloned());
            HostsFile {
                lists: all,
                notes: lists::clean_notes(notes),
            }
        }
    }
}

/// The color scheme files to write and remove.
fn merge_themes(file: &[ThemeImport], current: &[LocalTheme], mode: Mode) -> ThemeChanges {
    let write: Vec<(String, String)> = file
        .iter()
        .map(|theme| (theme.stem.clone(), theme.text.clone()))
        .collect();
    let remove = current
        .iter()
        .filter(
            |local| match file.iter().find(|theme| theme.stem == local.stem) {
                // The same stem with another ending (`.TOML`): the written file takes its place.
                Some(theme) => local.file != format!("{}.toml", theme.stem),
                None => mode == Mode::Replace,
            },
        )
        .map(|local| local.file.clone())
        .collect();
    ThemeChanges { write, remove }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::profiles::Profile;
    use crate::snippets::Snippet;
    use crate::transfer::bundle::{Bundle, Meta, PluginEntry, FORMAT};

    pub(crate) fn list(name: &str, hosts: &[&str], device_only: bool) -> HostList {
        HostList {
            name: name.into(),
            user: None,
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            device_only,
        }
    }

    pub(crate) fn note(host: &str, text: &str) -> HostNote {
        HostNote {
            host: host.into(),
            text: text.into(),
        }
    }

    fn snippet(name: &str, text: &str) -> Snippet {
        Snippet {
            name: name.into(),
            text: text.into(),
            ..Snippet::default()
        }
    }

    /// The state of this device: settings with a profile (and its environment), shortcuts, two
    /// snippets, a shared and a device-only host list with notes, a color scheme, a plugin.
    pub(crate) fn current() -> Current {
        let mut settings = Settings::default();
        settings.general.log_level = config::LogLevelSetting::Debug;
        settings.appearance.font_size = 18.0;
        settings.meter.disk_device = "sda".into();
        settings.keys.insert("new_tab".into(), "ctrl+t".into());
        settings.keys.insert("close_tab".into(), "ctrl+w".into());
        settings.profiles.list.push(Profile {
            name: "Work".into(),
            shell: "/bin/bash".into(),
            env: vec![("TOKEN".into(), "local-secret".into())],
            ..Profile::default()
        });
        settings.profiles.default = "Work".into();
        settings.snippets.list = vec![snippet("Disk", "df -h"), snippet("Load", "uptime")];
        Current {
            settings,
            hosts: HostsFile {
                lists: vec![
                    list("web", &["web1", "web2"], false),
                    list("lab", &["lab1", "web1"], true),
                ],
                notes: vec![note("web1", "front"), note("lab1", "my lab box")],
            },
            themes: vec![
                LocalTheme {
                    stem: "mine".into(),
                    file: "mine.toml".into(),
                    text: "name = \"Mine\"\n".into(),
                    name: "Mine".into(),
                },
                LocalTheme {
                    stem: "old".into(),
                    file: "old.TOML".into(),
                    text: "name = \"Old\"\n".into(),
                    name: "Old".into(),
                },
            ],
            plugins: vec![LocalPlugin {
                name: "demo".into(),
                version: "1.0.0".into(),
                hash: 7,
            }],
        }
    }

    /// An import with every area, made from a bundle of the other device.
    pub(crate) fn imported() -> Imported {
        let config = "[general]\nlanguage = \"de\"\nlog_level = \"trace\"\ndefault_profile = \"work\"\n\
                      [appearance]\nfont_size = 30.0\n[keys]\nnew_tab = \"ctrl+shift+t\"\nsplit = \"ctrl+s\"\n\
                      [[profile]]\nname = \"work\"\nshell = \"/bin/zsh\"\n\n[[profile]]\nname = \"Ops\"\nshell = \"/bin/sh\"\n";
        let bundle = Bundle {
            meta: Meta {
                format: FORMAT,
                patina: "0.9.0".into(),
                created: 1,
                areas: Area::ALL.into_iter().collect(),
            },
            texts: [
                (Area::Settings, config.to_owned()),
                (
                    Area::Snippets,
                    "[[snippet]]\nname = \"disk\"\ntext = \"df -h /\"\n\n[[snippet]]\nname = \"Top\"\ntext = \"top\"\n"
                        .to_owned(),
                ),
                (Area::Layouts, String::new()),
                (
                    Area::Hosts,
                    "[[list]]\nname = \"web\"\nhosts = [\"web1\", \"web3\"]\n\n[[list]]\nname = \"lab\"\nhosts = [\"x\"]\n\n\
                     [[list]]\nname = \"db\"\nhosts = [\"db1\"]\n\n[[note]]\nhost = \"WEB1\"\ntext = \"new front\"\n\n\
                     [[note]]\nhost = \"db1\"\ntext = \"database\"\n"
                        .to_owned(),
                ),
            ]
            .into_iter()
            .collect(),
            themes: vec![
                ("mine".into(), "name = \"Mine 2\"\n".into()),
                ("old".into(), "name = \"Old\"\n".into()),
                ("new".into(), "name = \"New\"\n".into()),
            ],
            plugins: vec![PluginEntry {
                name: "demo".into(),
                archive: crate::plugin::fixtures::unsigned(
                    crate::plugin::fixtures::MANIFEST,
                    crate::plugin::fixtures::WASM,
                ),
                grants: None,
            }],
        };
        Imported::from_bundle(bundle)
    }

    fn only(area: Area, mode: Mode) -> BTreeMap<Area, Mode> {
        [(area, mode)].into_iter().collect()
    }

    #[test]
    fn settings_merge_keeps_device_values_profiles_and_shortcuts() {
        let current = current();
        let merged = merge(&imported(), &current, &only(Area::Settings, Mode::Merge));
        let settings = merged.settings.unwrap();
        assert_eq!(settings.general.language, config::LanguageSetting::German);
        // Device values stay, even though the file names them.
        assert_eq!(settings.general.log_level, config::LogLevelSetting::Debug);
        assert_eq!(settings.appearance.font_size, 18.0);
        assert_eq!(settings.meter.disk_device, "sda");
        // Shortcuts: the file wins, local ones stay.
        assert_eq!(settings.keys["new_tab"], "ctrl+shift+t");
        assert_eq!(settings.keys["split"], "ctrl+s");
        assert_eq!(settings.keys["close_tab"], "ctrl+w");
        // Profiles by name: "work" replaces "Work" (keeping the name and its environment).
        let names: Vec<&str> = settings
            .profiles
            .list
            .iter()
            .map(|profile| profile.name.as_str())
            .collect();
        assert_eq!(names, ["Work", "Ops"]);
        assert_eq!(settings.profiles.list[0].shell, "/bin/zsh");
        assert_eq!(
            settings.profiles.list[0].env,
            [("TOKEN".to_owned(), "local-secret".to_owned())]
        );
        assert!(settings.profiles.list[1].env.is_empty());
        assert_eq!(settings.profiles.default, "Work");
        // Snippets are another area.
        assert_eq!(settings.snippets, current.settings.snippets);
        assert!(merged.hosts.is_none() && merged.themes.is_none());
    }

    #[test]
    fn settings_replace_takes_the_file_but_not_the_device_values() {
        let current = current();
        let merged = merge(&imported(), &current, &only(Area::Settings, Mode::Replace));
        let settings = merged.settings.unwrap();
        assert_eq!(settings.general.log_level, config::LogLevelSetting::Debug);
        assert_eq!(settings.appearance.font_size, 18.0);
        assert_eq!(settings.keys.len(), 2);
        assert!(!settings.keys.contains_key("close_tab"));
        let names: Vec<&str> = settings
            .profiles
            .list
            .iter()
            .map(|profile| profile.name.as_str())
            .collect();
        assert_eq!(names, ["work", "Ops"]);
        // "work" is another name than "Work" here: no environment comes along.
        assert!(settings.profiles.list[0].env.is_empty());
        assert_eq!(settings.profiles.default, "work");
        // Every other setting is the file's or the default.
        assert_eq!(settings.terminal, Settings::default().terminal);
        assert_eq!(settings.snippets, current.settings.snippets);
    }

    #[test]
    fn snippets_merge_by_name_and_replace() {
        let current = current();
        let imported = imported();
        let merged = merge(&imported, &current, &only(Area::Snippets, Mode::Merge));
        let list = merged.settings.unwrap().snippets.list;
        let names: Vec<&str> = list.iter().map(|snippet| snippet.name.as_str()).collect();
        assert_eq!(names, ["disk", "Load", "Top"]);
        assert_eq!(list[0].text, "df -h /");
        let merged = merge(&imported, &current, &only(Area::Snippets, Mode::Replace));
        let settings = merged.settings.unwrap();
        assert_eq!(settings.snippets, imported.snippets.clone().unwrap());
        // Only the snippets changed.
        assert_eq!(settings.keys, current.settings.keys);
        // Over the limit: the rest is left out with a notice.
        let mut full = current.clone();
        full.settings.snippets.list = (0..crate::snippets::MAX_SNIPPETS)
            .map(|n| snippet(&format!("s{n}"), "x"))
            .collect();
        let merged = merge(&imported, &full, &only(Area::Snippets, Mode::Merge));
        assert_eq!(
            merged.settings.unwrap().snippets.list.len(),
            crate::snippets::MAX_SNIPPETS
        );
        assert_eq!(merged.notices[&Area::Snippets].len(), 1);
    }

    #[test]
    fn host_lists_keep_what_belongs_to_this_device() {
        let current = current();
        let imported = imported();
        let merged = merge(&imported, &current, &only(Area::Hosts, Mode::Merge));
        let hosts = merged.hosts.unwrap();
        let names: Vec<&str> = hosts.lists.iter().map(|list| list.name.as_str()).collect();
        assert_eq!(names, ["web", "lab", "db"]);
        assert_eq!(hosts.lists[0].hosts, ["web1", "web3"]);
        // The device-only "lab" wins the clash.
        assert_eq!(hosts.lists[1], current.hosts.lists[1]);
        assert_eq!(merged.notices[&Area::Hosts].len(), 1);
        assert_eq!(
            hosts.notes,
            [
                note("WEB1", "new front"),
                note("lab1", "my lab box"),
                note("db1", "database")
            ]
        );
        let merged = merge(&imported, &current, &only(Area::Hosts, Mode::Replace));
        let hosts = merged.hosts.unwrap();
        let names: Vec<&str> = hosts.lists.iter().map(|list| list.name.as_str()).collect();
        assert_eq!(names, ["web", "db", "lab"]);
        assert!(hosts.lists[2].device_only);
        // The note of the private host stays (first); others are the file's.
        assert_eq!(
            hosts.notes,
            [
                note("lab1", "my lab box"),
                note("WEB1", "new front"),
                note("db1", "database")
            ]
        );
    }

    #[test]
    fn notes_of_private_hosts_stay() {
        let current = current();
        let mut imported = imported();
        imported
            .hosts
            .as_mut()
            .unwrap()
            .notes
            .push(note("LAB1", "from the other device"));
        for mode in [Mode::Merge, Mode::Replace] {
            let hosts = merge(&imported, &current, &only(Area::Hosts, mode))
                .hosts
                .unwrap();
            assert!(
                hosts.notes.contains(&note("lab1", "my lab box")),
                "{mode:?}"
            );
            assert!(
                !hosts
                    .notes
                    .iter()
                    .any(|note| note.text == "from the other device"),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn private_hosts_are_left_out_of_an_export() {
        let current = current();
        assert_eq!(
            private_hosts(&current.hosts),
            ["lab1".to_owned()].into_iter().collect::<HashSet<String>>()
        );
        let exported = exported_hosts(&current.hosts);
        assert_eq!(exported.lists, [current.hosts.lists[0].clone()]);
        assert_eq!(exported.notes, [note("web1", "front")]);
    }

    #[test]
    fn color_schemes_are_written_and_replace_removes_the_rest() {
        let mut current = current();
        current.themes.push(LocalTheme {
            stem: "gone".into(),
            file: "gone.toml".into(),
            text: "name = \"Gone\"\n".into(),
            name: "Gone".into(),
        });
        let imported = imported();
        let merged = merge(&imported, &current, &only(Area::Themes, Mode::Merge));
        let themes = merged.themes.unwrap();
        assert_eq!(themes.write.len(), 3);
        assert_eq!(
            themes.remove,
            ["old.TOML"],
            "the same stem with another ending"
        );
        let merged = merge(&imported, &current, &only(Area::Themes, Mode::Replace));
        assert_eq!(merged.themes.unwrap().remove, ["old.TOML", "gone.toml"]);
    }

    #[test]
    fn plugins_go_to_the_review_unless_they_are_the_same() {
        let mut current = current();
        let imported = imported();
        let merged = merge(&imported, &current, &only(Area::Plugins, Mode::Merge));
        assert_eq!(merged.plugins.len(), 1, "another hash");
        current.plugins[0].hash = imported.plugins.as_ref().unwrap()[0].hash;
        let merged = merge(&imported, &current, &only(Area::Plugins, Mode::Merge));
        assert!(merged.plugins.is_empty(), "the same plugin");
        current.plugins.clear();
        let merged = merge(&imported, &current, &only(Area::Plugins, Mode::Merge));
        assert_eq!(merged.plugins.len(), 1, "a new plugin");
    }

    #[test]
    fn areas_not_chosen_or_unusable_stay() {
        let current = current();
        let mut imported = imported();
        let merged = merge(&imported, &current, &BTreeMap::new());
        assert_eq!(merged, Merged::default());
        imported.problems.insert(Area::Hosts, "broken".into());
        let merged = merge(&imported, &current, &only(Area::Hosts, Mode::Replace));
        assert!(merged.hosts.is_none());
    }
}
