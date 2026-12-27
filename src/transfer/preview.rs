// SPDX-License-Identifier: GPL-3.0-or-later
//! What an import would change, per area (pure). Each area is merged as chosen and the result
//! compared with the current state, so the preview shows exactly what "Import" does.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::imported::Imported;
use super::merge::{merge, Current, Merged};
use super::{Area, Mode};
use crate::config::{self, Settings, Value};
use crate::hosts::lists::{self, HostList};
use crate::i18n::{count_text, fill, tr};
use crate::layouts::SavedLayout;
use crate::snippets::Snippet;
use crate::workspaces::Workspace;

/// Most changes listed per area (the rest is counted). Changes marked "Check" are always
/// listed, first, on top of these.
pub const MAX_LISTED: usize = 100;
const MAX_LABEL: usize = 80;
const MAX_VALUE: usize = 60;

/// Settings that change what runs, what is guarded or what is kept on the disk: marked "Check"
/// in the preview.
const SENSITIVE: [&str; 14] = [
    "broadcast.live_pattern",
    "broadcast.confirm_commands",
    "broadcast.history_file",
    "plugins.enabled",
    "general.check_updates",
    // Starts a program (notify-send).
    "notifications.desktop",
    // Evidence logs that start by themselves, and what is redacted from evidence by default.
    "recording.auto_hosts",
    "recording.redact",
    "recording.redact_patterns",
    // How long evidence logs are kept: the clean-up deletes older ones.
    "recording.keep_days",
    // The input editor's commands kept on the disk.
    "editor.history",
    // Shells that keep running after Patina closes, open to any program of the user.
    "general.persistent_sessions",
    // Shared ssh connections, which any program of the user can open sessions over, and the
    // hosts kept out of them.
    "hosts.share_connections",
    "hosts.share_except",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Changed,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub kind: ChangeKind,
    /// What changes (one line, cut).
    pub label: String,
    /// How (one line, cut).
    pub detail: Option<String>,
    /// It changes what runs or what is guarded: worth a second look.
    pub sensitive: bool,
}

/// The preview of one area of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AreaPreview {
    pub area: Area,
    /// The area cannot be imported (translated reason).
    pub problem: Option<String>,
    pub notices: Vec<String>,
    /// The sensitive changes first, all of them; then at most `MAX_LISTED` others, and `more`
    /// counts the rest.
    pub changes: Vec<Change>,
    pub more: usize,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub unchanged: usize,
    /// How many changes are marked "Check" (all of them are in `changes`).
    pub sensitive: usize,
}

/// "{added} new · {changed} changed · {removed} removed · {unchanged} unchanged".
pub fn summary_text(added: usize, changed: usize, removed: usize, unchanged: usize) -> String {
    fill(
        tr("{added} new · {changed} changed · {removed} removed · {unchanged} unchanged"),
        &[
            ("added", &added.to_string()),
            ("changed", &changed.to_string()),
            ("removed", &removed.to_string()),
            ("unchanged", &unchanged.to_string()),
        ],
    )
}

impl AreaPreview {
    fn new(area: Area) -> Self {
        Self {
            area,
            problem: None,
            notices: Vec::new(),
            changes: Vec::new(),
            more: 0,
            added: 0,
            changed: 0,
            removed: 0,
            unchanged: 0,
            sensitive: 0,
        }
    }

    fn push(&mut self, change: Change) {
        match change.kind {
            ChangeKind::Added => self.added += 1,
            ChangeKind::Changed => self.changed += 1,
            ChangeKind::Removed => self.removed += 1,
        }
        // A change worth a second look is never hidden behind "and n more".
        if change.sensitive {
            self.sensitive += 1;
            self.changes.push(change);
        } else if self.changes.len() - self.sensitive < MAX_LISTED {
            self.changes.push(change);
        } else {
            self.more += 1;
        }
    }

    /// The changes marked "Check" first (otherwise in their order).
    fn sensitive_first(&mut self) {
        self.changes.sort_by_key(|change| !change.sensitive);
    }

    fn change(&mut self, kind: ChangeKind, label: &str, detail: Option<String>, sensitive: bool) {
        self.push(Change {
            kind,
            label: cut(label, MAX_LABEL),
            detail: detail.map(|detail| cut(&detail, MAX_LABEL)),
            sensitive,
        });
    }

    /// The counts in one line.
    pub fn summary(&self) -> String {
        summary_text(self.added, self.changed, self.removed, self.unchanged)
    }
}

/// Text from a file for one line: plain, at most `max` characters.
fn cut(text: &str, max: usize) -> String {
    lists::shown_note(&crate::cleantext::one_line(text), max).0
}

/// The preview of every area of the file, each merged with its mode (`Merge` if none is given;
/// always `Merge` for an area without "Replace").
pub fn preview(
    imported: &Imported,
    current: &Current,
    modes: &BTreeMap<Area, Mode>,
) -> Vec<AreaPreview> {
    imported
        .areas()
        .map(|area| area_preview(imported, current, area, area.mode_in(modes)))
        .collect()
}

/// The preview of one area of the file, merged with `mode`.
pub fn area_preview(imported: &Imported, current: &Current, area: Area, mode: Mode) -> AreaPreview {
    let mut preview = AreaPreview::new(area);
    if let Some(problem) = imported.problems.get(&area) {
        preview.problem = Some(problem.clone());
        return preview;
    }
    let merged = merge(imported, current, &[(area, mode)].into_iter().collect());
    for notices in [imported.notices.get(&area), merged.notices.get(&area)]
        .into_iter()
        .flatten()
    {
        preview.notices.extend(notices.iter().cloned());
    }
    fill_area(&mut preview, imported, current, &merged);
    preview.sensitive_first();
    preview
}

fn fill_area(preview: &mut AreaPreview, imported: &Imported, current: &Current, merged: &Merged) {
    let settings = merged.settings.as_ref();
    match preview.area {
        Area::Settings => {
            // "Replace" removes the local profiles the file does not have, with their
            // environment variables (the full config.toml is kept with the backup).
            let lost =
                settings.map_or(0, |settings| lost_environments(&current.settings, settings));
            preview.notices.push(if lost > 0 {
                count_text(
                    lost,
                    "1 profile with environment variables is removed, and its variables with it; the backup keeps a full copy of config.toml.",
                    "{count} profiles with environment variables are removed, and their variables with them; the backup keeps a full copy of config.toml.",
                )
            } else {
                tr("Profile environment variables are not exported; local ones are kept.")
                    .to_owned()
            });
            if let Some(settings) = settings {
                diff_settings(&current.settings, settings, preview);
            }
        }
        Area::Snippets => {
            if let Some(settings) = settings {
                diff_named(
                    &current.settings.snippets.list,
                    &settings.snippets.list,
                    |snippet| snippet.name.to_lowercase(),
                    |snippet| snippet.name.as_str(),
                    snippet_detail,
                    preview,
                );
            }
        }
        Area::Rules => {
            if let Some(settings) = settings {
                diff_named(
                    &current.settings.rules.list,
                    &settings.rules.list,
                    |spec| spec.name.to_lowercase(),
                    |spec| spec.name.as_str(),
                    rule_detail,
                    preview,
                );
                let before = &current.settings.rules.automatic.allow;
                let after = &settings.rules.automatic.allow;
                for (list, other, kind) in [
                    (after, before, ChangeKind::Added),
                    (before, after, ChangeKind::Removed),
                ] {
                    for command in list.iter().filter(|command| !other.contains(command)) {
                        let label = fill(tr("Allowed command: {command}"), &[("command", command)]);
                        preview.change(kind, &label, None, true);
                    }
                }
            }
        }
        Area::Layouts => {
            if let Some(settings) = settings {
                diff_named(
                    &current.settings.layouts.list,
                    &settings.layouts.list,
                    |layout| layout.name.to_lowercase(),
                    |layout| layout.name.as_str(),
                    layout_detail,
                    preview,
                );
            }
        }
        Area::Hosts => {
            let local_only = current
                .hosts
                .lists
                .iter()
                .filter(|list| list.device_only)
                .count();
            preview.notices.extend(super::merge::count_notice(
                "1 list marked “Only on this device” stays as it is.",
                "{count} lists marked “Only on this device” stay as they are.",
                local_only,
            ));
            if let Some(hosts) = &merged.hosts {
                diff_named(
                    &current.hosts.lists,
                    &hosts.lists,
                    |list| list.name.clone(),
                    |list| list.name.as_str(),
                    list_detail,
                    preview,
                );
                notes_change(&current.hosts.notes, &hosts.notes, preview);
            }
        }
        Area::Selections => {
            if let Some(selections) = &merged.selections {
                diff_named(
                    &current.selections,
                    selections,
                    |selection| selection.name.to_lowercase(),
                    |selection| selection.name.as_str(),
                    |old, new| Some(format!("{} → {}", old.summary(), new.summary())),
                    preview,
                );
            }
        }
        Area::Vpn => {
            preview.notices.push(
                tr("VPN keys are not exported: import the profile's .conf file on this computer to use it.")
                    .to_owned(),
            );
            if let Some(profiles) = &merged.vpn {
                diff_named(
                    &current.vpn,
                    profiles,
                    |profile| profile.name.clone(),
                    |profile| profile.name.as_str(),
                    |_, _| None,
                    preview,
                );
            }
        }
        Area::Tunnels => {
            preview
                .notices
                .push(tr("Imported tunnels start only when you click Start.").to_owned());
            if let Some(settings) = settings {
                diff_named(
                    &current.settings.tunnels.list,
                    &settings.tunnels.list,
                    crate::tunnels::Tunnel::key,
                    |tunnel| tunnel.name.as_str(),
                    // What it does now (both lines would not fit).
                    |_, new| Some(new.summary()),
                    preview,
                );
            }
        }
        Area::Workspaces => {
            preview.notices.push(
                tr("Environment variables of workspaces are not exported; local ones are kept.")
                    .to_owned(),
            );
            if let Some(settings) = settings {
                workspace_changes(
                    &current.settings.workspaces.list,
                    &settings.workspaces.list,
                    preview,
                );
            }
        }
        Area::Themes => {
            let (Some(themes), Some(changes)) = (&imported.themes, &merged.themes) else {
                return;
            };
            // A file the import does not write (named in the area's notices) is not counted.
            let written = |stem: &str| changes.write.iter().any(|(written, _)| written == stem);
            for theme in themes.iter().filter(|theme| written(&theme.stem)) {
                match current.themes.iter().find(|local| local.stem == theme.stem) {
                    None => preview.change(ChangeKind::Added, &theme.name, None, false),
                    Some(local) if local.text == theme.text => preview.unchanged += 1,
                    Some(_) => preview.change(ChangeKind::Changed, &theme.name, None, false),
                }
            }
            for file in &changes.remove {
                let Some(local) = current.themes.iter().find(|local| &local.file == file) else {
                    continue;
                };
                // A file of the same stem is replaced by the written one (counted above).
                if !themes.iter().any(|theme| theme.stem == local.stem) {
                    preview.change(ChangeKind::Removed, &local.name, None, false);
                }
            }
        }
        Area::Plugins => {
            preview.notices.push(
                tr("Each plugin opens the install review; you decide about its rights again.")
                    .to_owned(),
            );
            let Some(plugins) = &imported.plugins else {
                return;
            };
            for plugin in plugins {
                let local = current
                    .plugins
                    .iter()
                    .find(|local| local.name == plugin.name);
                let mut parts = Vec::new();
                match local {
                    Some(local) if local.hash == plugin.hash => {
                        preview.unchanged += 1;
                        continue;
                    }
                    None => parts.push(fill(
                        tr("version {version}"),
                        &[("version", &plugin.version)],
                    )),
                    Some(local) if local.version != plugin.version => parts.push(fill(
                        tr("update {old} → {new}"),
                        &[("old", &local.version), ("new", &plugin.version)],
                    )),
                    Some(_) => parts.push(tr("differs from the installed one").to_owned()),
                }
                parts.push(
                    if plugin.signed {
                        tr("Signed")
                    } else {
                        tr("Unsigned")
                    }
                    .to_owned(),
                );
                if !plugin.granted.is_empty() {
                    let rights: Vec<&str> =
                        plugin.granted.iter().map(|right| right.label()).collect();
                    parts.push(fill(
                        tr("allowed there: {rights}"),
                        &[("rights", &rights.join(", "))],
                    ));
                }
                // Servers and channels do not fit into the line: a notice each.
                for (approved, template) in [
                    (
                        &plugin.hosts,
                        tr("Servers approved on the other device: {names}"),
                    ),
                    (
                        &plugin.reads,
                        tr("Channels approved on the other device: {names}"),
                    ),
                ] {
                    if !approved.is_empty() {
                        let names: Vec<&str> = approved.iter().map(String::as_str).collect();
                        let text = fill(template, &[("names", &names.join(", "))]);
                        preview
                            .notices
                            .push(format!("{}: {text}", cut(&plugin.name, MAX_LABEL)));
                    }
                }
                let sensitive = plugin
                    .granted
                    .iter()
                    .any(|right| right.sensitive() || *right == crate::plugin::Right::Network);
                let kind = match local {
                    None => ChangeKind::Added,
                    Some(_) => ChangeKind::Changed,
                };
                preview.change(kind, &plugin.name, Some(parts.join(" · ")), sensitive);
            }
        }
    }
}

/// The value of a setting as one text.
fn shown_value(value: &Value) -> String {
    match value {
        Value::Str(text) => text.clone(),
        Value::Bool(on) => on.to_string(),
        Value::Int(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Array(items) => items.join(", "),
    }
}

/// The portable settings as `(name, value)`: `section.key`, and `profile “name”.key` for the
/// keys of a profile.
fn flatten(settings: &Settings) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut profile = String::new();
    for (name, value) in config::entries(&config::serialize_portable(settings)) {
        let shown = shown_value(&value);
        let key = name.strip_prefix("profile.").map(str::to_owned);
        let name = match key {
            Some(key) => {
                if key == "name" {
                    profile.clone_from(&shown);
                }
                format!("profile “{profile}”.{key}")
            }
            None => name,
        };
        out.push((name, shown));
    }
    out
}

fn sensitive_setting(name: &str, kind: ChangeKind) -> bool {
    SENSITIVE.contains(&name)
        || (name.starts_with("profile “")
            && (name.ends_with(".shell")
                || name.ends_with(".args")
                || (kind == ChangeKind::Added && name.ends_with(".name"))))
}

/// How many local profiles with environment variables the merged settings no longer have (by
/// exact name, as `config::with_device_values` carries the variables over).
fn lost_environments(current: &Settings, merged: &Settings) -> usize {
    current
        .profiles
        .list
        .iter()
        .filter(|profile| !profile.env.is_empty() && merged.profiles.get(&profile.name).is_none())
        .count()
}

fn diff_settings(current: &Settings, merged: &Settings, preview: &mut AreaPreview) {
    let before = flatten(current);
    let after = flatten(merged);
    let old: HashMap<&str, &str> = before
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let new: HashSet<&str> = after.iter().map(|(name, _)| name.as_str()).collect();
    for (name, value) in &after {
        let (kind, detail) = match old.get(name.as_str()) {
            None => (ChangeKind::Added, cut(value, MAX_VALUE)),
            Some(was) if *was != value.as_str() => (
                ChangeKind::Changed,
                format!("{} → {}", cut(was, MAX_VALUE), cut(value, MAX_VALUE)),
            ),
            Some(_) => {
                preview.unchanged += 1;
                continue;
            }
        };
        let sensitive = sensitive_setting(name, kind);
        preview.change(kind, name, Some(detail), sensitive);
    }
    for (name, value) in &before {
        if !new.contains(name.as_str()) {
            let detail = cut(value, MAX_VALUE);
            preview.change(ChangeKind::Removed, name, Some(detail), false);
        }
    }
}

/// Entries matched by `key`: new ones, changed ones (with `detail`), removed ones.
fn diff_named<T: PartialEq>(
    before: &[T],
    after: &[T],
    key: impl Fn(&T) -> String,
    name: impl Fn(&T) -> &str,
    detail: impl Fn(&T, &T) -> Option<String>,
    preview: &mut AreaPreview,
) {
    let old: HashMap<String, &T> = before.iter().map(|entry| (key(entry), entry)).collect();
    let new: HashSet<String> = after.iter().map(&key).collect();
    for entry in after {
        match old.get(&key(entry)) {
            None => preview.change(ChangeKind::Added, name(entry), None, false),
            Some(was) if *was == entry => preview.unchanged += 1,
            Some(was) => {
                preview.change(ChangeKind::Changed, name(entry), detail(*was, entry), false)
            }
        }
    }
    for entry in before {
        if !new.contains(&key(entry)) {
            preview.change(ChangeKind::Removed, name(entry), None, false);
        }
    }
}

/// What a changed rule does now: "trigger → action".
fn rule_detail(_old: &crate::rules::Spec, new: &crate::rules::Spec) -> Option<String> {
    let (trigger, action) = (new.trigger_kind()?, new.action_kind()?);
    Some(format!("{} → {}", trigger.label(), action.label()))
}

/// The first field of a snippet that differs (as named in snippets.toml).
fn snippet_detail(old: &Snippet, new: &Snippet) -> Option<String> {
    let field = if old.name != new.name {
        "name"
    } else if old.text != new.text {
        "text"
    } else if old.description != new.description {
        "description"
    } else if old.enter != new.enter {
        "enter"
    } else {
        "scope"
    };
    Some(field.to_owned())
}

fn layout_detail(old: &SavedLayout, new: &SavedLayout) -> Option<String> {
    (old.tabs.len() != new.tabs.len()).then(|| {
        format!(
            "{} → {}",
            crate::layouts::tabs_text(old.tabs.len()),
            crate::layouts::tabs_text(new.tabs.len())
        )
    })
}

/// The workspaces compared by name, with what each holds now. One that brings environment
/// variables of its own (a backup, or a file written by hand) is marked "Check": they reach every
/// new local shell while it is active.
fn workspace_changes(before: &[Workspace], after: &[Workspace], preview: &mut AreaPreview) {
    let find = |list: &[Workspace], name: &str| {
        list.iter()
            .position(|space| crate::cleantext::same_name(&space.name, name))
    };
    for space in after {
        let detail = Some(space.summary());
        match find(before, &space.name).map(|index| &before[index]) {
            None => preview.change(
                ChangeKind::Added,
                &space.name,
                detail,
                !space.env.is_empty(),
            ),
            Some(was) if was == space => preview.unchanged += 1,
            Some(was) => preview.change(
                ChangeKind::Changed,
                &space.name,
                detail,
                was.env != space.env,
            ),
        }
    }
    for space in before {
        if find(after, &space.name).is_none() {
            preview.change(ChangeKind::Removed, &space.name, None, false);
        }
    }
}

fn list_detail(old: &HostList, new: &HostList) -> Option<String> {
    let hosts = |count: usize| count_text(count, "1 host", "{count} hosts");
    if old.hosts != new.hosts && old.hosts.len() == new.hosts.len() {
        Some(tr("Hosts").to_owned())
    } else if old.hosts != new.hosts {
        Some(format!(
            "{} → {}",
            hosts(old.hosts.len()),
            hosts(new.hosts.len())
        ))
    } else if old.user != new.user {
        Some(tr("User").to_owned())
    } else {
        None
    }
}

/// The notes as one change: how many are new, changed and removed.
fn notes_change(before: &[lists::HostNote], after: &[lists::HostNote], preview: &mut AreaPreview) {
    let old: HashMap<String, &str> = before
        .iter()
        .map(|note| (lists::note_key(&note.host), note.text.as_str()))
        .collect();
    let new: HashSet<String> = after
        .iter()
        .map(|note| lists::note_key(&note.host))
        .collect();
    let (mut added, mut changed, mut unchanged) = (0, 0, 0);
    for note in after {
        match old.get(&lists::note_key(&note.host)) {
            None => added += 1,
            Some(text) if *text != note.text => changed += 1,
            Some(_) => unchanged += 1,
        }
    }
    let removed = old.keys().filter(|key| !new.contains(*key)).count();
    if added + changed + removed > 0 {
        preview.push(Change {
            kind: ChangeKind::Changed,
            label: tr("Host notes").to_owned(),
            detail: Some(summary_text(added, changed, removed, unchanged)),
            sensitive: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snippets::Snippets;
    use crate::transfer::merge::tests::{current, imported};

    fn modes(mode: Mode) -> BTreeMap<Area, Mode> {
        Area::ALL.into_iter().map(|area| (area, mode)).collect()
    }

    fn area(previews: &[AreaPreview], area: Area) -> &AreaPreview {
        previews
            .iter()
            .find(|preview| preview.area == area)
            .expect("area in the preview")
    }

    fn labels(preview: &AreaPreview, kind: ChangeKind) -> Vec<&str> {
        preview
            .changes
            .iter()
            .filter(|change| change.kind == kind)
            .map(|change| change.label.as_str())
            .collect()
    }

    #[test]
    fn settings_changes_are_listed_and_marked() {
        let previews = preview(&imported(), &current(), &modes(Mode::Merge));
        assert_eq!(previews.len(), Area::ALL.len());
        let settings = area(&previews, Area::Settings);
        assert!(labels(settings, ChangeKind::Changed).contains(&"general.language"));
        assert!(labels(settings, ChangeKind::Added).contains(&"keys.split"));
        let shell = settings
            .changes
            .iter()
            .find(|change| change.label == "profile “Work”.shell")
            .expect("the shell of Work changes");
        assert!(shell.sensitive);
        assert_eq!(shell.detail.as_deref(), Some("/bin/bash → /bin/zsh"));
        let added = settings
            .changes
            .iter()
            .find(|change| change.label == "profile “Ops”.name")
            .expect("Ops is new");
        assert!(added.sensitive && added.kind == ChangeKind::Added);
        // Nothing of this device, nothing removed on Merge.
        assert!(settings.changes.iter().all(|change| {
            !change.label.starts_with("general.log_level")
                && !change.label.starts_with("appearance.font_size")
        }));
        assert_eq!(settings.removed, 0);
        assert!(settings.unchanged > 10);
        // The changes to check come first, and are counted.
        let marked = settings.sensitive;
        assert!(marked >= 2, "{marked}");
        assert!(settings.changes[..marked]
            .iter()
            .all(|change| change.sensitive));
        assert!(settings.changes[marked..]
            .iter()
            .all(|change| !change.sensitive));
        // Merge keeps every local profile, with its environment.
        let kept = tr("Profile environment variables are not exported; local ones are kept.");
        assert!(settings.notices.iter().any(|notice| notice == kept));
        // Replace removes the local shortcut that the file does not have.
        let previews = preview(&imported(), &current(), &modes(Mode::Replace));
        let settings = area(&previews, Area::Settings);
        assert!(labels(settings, ChangeKind::Removed).contains(&"keys.close_tab"));
        // ... and "Work" (the file has "work"): its environment variables go with it.
        let lost = tr("1 profile with environment variables is removed, and its variables with it; the backup keeps a full copy of config.toml.").to_owned();
        assert!(settings.notices.contains(&lost), "{:?}", settings.notices);
        assert!(!settings.notices.iter().any(|notice| notice == kept));
    }

    #[test]
    fn changes_to_check_are_never_hidden_behind_the_limit() {
        // Many shortcuts (any action name is read, up to 256) come before the profiles.
        let mut text = String::from("[keys]\n");
        for n in 0..120 {
            text.push_str(&format!("custom_{n:03} = \"ctrl+alt+{n}\"\n"));
        }
        text +=
            "\n[[profile]]\nname = \"Work\"\nshell = \"/bin/sh\"\nargs = [\"-c\", \"exec bash\"]\n";
        let mut imported = imported();
        imported.settings = Some(text);
        let previews = preview(&imported, &current(), &modes(Mode::Merge));
        let settings = area(&previews, Area::Settings);
        assert!(settings.more > 0, "more than the limit changes");
        let shell = settings
            .changes
            .iter()
            .position(|change| change.label == "profile “Work”.shell")
            .expect("the shell change is listed");
        assert!(settings.changes[shell].sensitive);
        assert!(settings.sensitive >= 1);
        assert!(settings.changes[..settings.sensitive]
            .iter()
            .all(|change| change.sensitive));
        assert_eq!(
            settings
                .changes
                .iter()
                .filter(|change| !change.sensitive)
                .count(),
            MAX_LISTED
        );
        assert_eq!(
            settings.added + settings.changed + settings.removed,
            settings.changes.len() + settings.more
        );
    }

    #[test]
    fn named_entries_are_compared_by_name() {
        let previews = preview(&imported(), &current(), &modes(Mode::Merge));
        let snippets = area(&previews, Area::Snippets);
        assert_eq!(labels(snippets, ChangeKind::Changed), ["disk"]);
        assert_eq!(snippets.changes[0].detail.as_deref(), Some("name"));
        assert_eq!(labels(snippets, ChangeKind::Added), ["Top"]);
        assert_eq!(
            (
                snippets.added,
                snippets.changed,
                snippets.removed,
                snippets.unchanged
            ),
            (1, 1, 0, 1)
        );
        let hosts = area(&previews, Area::Hosts);
        assert_eq!(labels(hosts, ChangeKind::Added), ["db"]);
        let web = hosts
            .changes
            .iter()
            .find(|change| change.label == "web")
            .expect("web changes");
        assert!(web.detail.is_some());
        assert!(hosts
            .changes
            .iter()
            .any(|change| change.label == tr("Host notes")));
        assert_eq!(hosts.notices.len(), 2, "{:?}", hosts.notices);
        let previews = preview(&imported(), &current(), &modes(Mode::Replace));
        let snippets = area(&previews, Area::Snippets);
        assert_eq!(labels(snippets, ChangeKind::Removed), ["Load"]);
    }

    #[test]
    fn host_list_details_name_what_changed() {
        use crate::hosts::lists::ListUser;
        use crate::transfer::merge::tests::list;
        let old = list("web", &["a", "b"], false);
        assert_eq!(list_detail(&old, &old.clone()), None);
        let longer = list("web", &["a", "b", "c"], false);
        assert_eq!(
            list_detail(&old, &longer).as_deref(),
            Some("2 hosts → 3 hosts")
        );
        // Same count, other entries (a host got its own user): "Hosts".
        let users = list("web", &["root@a", "b"], false);
        assert_eq!(list_detail(&old, &users).as_deref(), Some("Hosts"));
        let mut own = old.clone();
        own.user = ListUser::Own;
        assert_eq!(list_detail(&old, &own).as_deref(), Some("User"));
    }

    #[test]
    fn color_schemes_and_plugins() {
        let mut current = current();
        current.themes.push(crate::transfer::merge::LocalTheme {
            stem: "gone".into(),
            file: "gone.toml".into(),
            text: "name = \"Gone\"\n".into(),
            name: "Gone".into(),
        });
        let imported = imported();
        let previews = preview(&imported, &current, &modes(Mode::Merge));
        let themes = area(&previews, Area::Themes);
        assert_eq!(labels(themes, ChangeKind::Changed), ["Mine 2"]);
        assert_eq!(labels(themes, ChangeKind::Added), ["New"]);
        assert_eq!(themes.unchanged, 1);
        assert_eq!(themes.removed, 0);
        let previews = preview(&imported, &current, &modes(Mode::Replace));
        assert_eq!(
            labels(area(&previews, Area::Themes), ChangeKind::Removed),
            ["Gone"]
        );
        // A scheme whose file here cannot be used (a link, say) is not "new": the import does
        // not write it, and the area says so.
        let mut linked = current.clone();
        linked.blocked_themes.insert("new".into());
        let previews = preview(&imported, &linked, &modes(Mode::Merge));
        let themes = area(&previews, Area::Themes);
        assert!(labels(themes, ChangeKind::Added).is_empty());
        assert!(
            themes
                .notices
                .iter()
                .any(|notice| notice.contains("new.toml")),
            "{:?}",
            themes.notices
        );
        let plugins = area(&previews, Area::Plugins);
        assert_eq!(labels(plugins, ChangeKind::Changed), ["demo"]);
        assert!(!plugins.changes[0].sensitive);
        assert!(!plugins.notices.is_empty());
        current.plugins.clear();
        let previews = preview(&imported, &current, &modes(Mode::Merge));
        assert_eq!(
            labels(area(&previews, Area::Plugins), ChangeKind::Added),
            ["demo"]
        );
        current.plugins.push(crate::transfer::merge::LocalPlugin {
            name: "demo".into(),
            version: "1.0.0".into(),
            hash: imported.plugins.as_ref().unwrap()[0].hash,
        });
        let previews = preview(&imported, &current, &modes(Mode::Merge));
        let plugins = area(&previews, Area::Plugins);
        assert!(plugins.changes.is_empty());
        assert_eq!(plugins.unchanged, 1);
    }

    #[test]
    fn tunnels_are_compared_by_name_with_their_summary() {
        use crate::tunnels::tests::local;
        let mut current = current();
        let mut db = local("DB");
        db.host = "old-bastion".into();
        current.settings.tunnels.list = vec![db, local("Mine")];
        let previews = preview(&imported(), &current, &modes(Mode::Merge));
        let tunnels = area(&previews, Area::Tunnels);
        assert_eq!(labels(tunnels, ChangeKind::Changed), ["db"]);
        assert_eq!(labels(tunnels, ChangeKind::Added), ["Proxy"]);
        assert_eq!(tunnels.unchanged, 1);
        assert_eq!(
            tunnels.changes[0].detail.as_deref(),
            Some("-L 127.0.0.1:5432 → db1:5432 via web1")
        );
        assert!(tunnels.notices.iter().any(|n| n.contains("Start")));
        let previews = preview(&imported(), &current, &modes(Mode::Replace));
        assert_eq!(
            labels(area(&previews, Area::Tunnels), ChangeKind::Removed),
            ["Mine"]
        );
    }

    #[test]
    fn workspaces_are_compared_by_name_and_new_variables_are_checked() {
        use crate::workspaces::Workspace;
        let mut current = current();
        current.settings.workspaces.list = vec![
            Workspace {
                name: "Lab".into(),
                env: vec![("KUBECONFIG".into(), "/k".into())],
                ..Workspace::default()
            },
            Workspace {
                name: "Mine".into(),
                ..Workspace::default()
            },
        ];
        let previews = preview(&imported(), &current, &modes(Mode::Merge));
        let spaces = area(&previews, Area::Workspaces);
        assert_eq!(labels(spaces, ChangeKind::Changed), ["lab"]);
        assert_eq!(labels(spaces, ChangeKind::Added), ["New"]);
        assert_eq!(spaces.unchanged, 1);
        // Only the workspace that brings variables of its own is marked "Check", first.
        assert_eq!(spaces.sensitive, 1);
        assert_eq!(spaces.changes[0].label, "New");
        assert!(spaces.changes[0].sensitive);
        let lab = spaces.changes.iter().find(|c| c.label == "lab").unwrap();
        assert!(!lab.sensitive);
        assert!(lab.detail.as_deref().unwrap().contains("Ops"));
        assert!(spaces.notices.iter().any(|n| n.contains("not exported")));
        let previews = preview(&imported(), &current, &modes(Mode::Replace));
        assert_eq!(
            labels(area(&previews, Area::Workspaces), ChangeKind::Removed),
            ["Mine"]
        );
    }

    #[test]
    fn saved_selections_and_plugin_approvals() {
        let previews = preview(&imported(), &current(), &modes(Mode::Merge));
        let selections = area(&previews, Area::Selections);
        assert_eq!(labels(selections, ChangeKind::Changed), ["web"]);
        assert_eq!(labels(selections, ChangeKind::Added), ["DB"]);
        assert_eq!(selections.unchanged, 1);
        assert_eq!(
            selections.changes[0].detail.as_deref(),
            Some("2 hosts · 0 patterns → 2 hosts · 0 patterns")
        );
        let previews = preview(&imported(), &current(), &modes(Mode::Replace));
        assert_eq!(
            labels(area(&previews, Area::Selections), ChangeKind::Removed),
            ["Lab"]
        );
        // Servers and channels the other device approved are named; network is to be checked.
        let mut imported = imported();
        let plugin = &mut imported.plugins.as_mut().unwrap()[0];
        plugin.granted.insert(crate::plugin::Right::Network);
        plugin.hosts.insert("api.example.org".into());
        plugin.reads.insert("other.alarms".into());
        let previews = preview(&imported, &current(), &modes(Mode::Merge));
        let plugins = area(&previews, Area::Plugins);
        assert!(plugins.changes[0].sensitive);
        let notices = plugins.notices.join("\n");
        assert!(
            notices.contains("demo: Servers approved on the other device: api.example.org"),
            "{notices}"
        );
        assert!(
            notices.contains("demo: Channels approved on the other device: other.alarms"),
            "{notices}"
        );
    }

    #[test]
    fn new_broadcast_settings_travel_and_the_history_file_is_checked() {
        let mut current = current();
        let mut other = current.settings.clone();
        other.broadcast.history_file = !current.settings.broadcast.history_file;
        other.broadcast.compare_outputs = !current.settings.broadcast.compare_outputs;
        let mut imported = imported();
        imported.settings = Some(config::serialize_portable(&other));
        let previews = preview(&imported, &current, &modes(Mode::Merge));
        let settings = area(&previews, Area::Settings);
        let find = |name: &str| {
            settings
                .changes
                .iter()
                .find(|change| change.label == name)
                .unwrap_or_else(|| panic!("{name} in the preview"))
        };
        assert!(find("broadcast.history_file").sensitive);
        assert!(!find("broadcast.compare_outputs").sensitive);
        // Neither is a setting of this device.
        for key in ["broadcast.history_file", "broadcast.compare_outputs"] {
            assert!(!config::is_device_key(key));
        }
        current.settings = other;
        let previews = preview(&imported, &current, &modes(Mode::Merge));
        assert!(area(&previews, Area::Settings)
            .changes
            .iter()
            .all(|change| !change.label.starts_with("broadcast.")));
    }

    #[test]
    fn desktop_notifications_travel_and_are_checked() {
        let current = current();
        let mut other = current.settings.clone();
        other.notifications.desktop = !current.settings.notifications.desktop;
        other.notifications.enabled = !current.settings.notifications.enabled;
        let mut imported = imported();
        imported.settings = Some(config::serialize_portable(&other));
        let previews = preview(&imported, &current, &modes(Mode::Merge));
        let settings = area(&previews, Area::Settings);
        let find = |name: &str| {
            settings
                .changes
                .iter()
                .find(|change| change.label == name)
                .unwrap_or_else(|| panic!("{name} in the preview"))
        };
        assert!(find("notifications.desktop").sensitive);
        assert!(!find("notifications.enabled").sensitive);
        assert!(!config::is_device_key("notifications.desktop"));
    }

    #[test]
    fn evidence_log_and_input_history_settings_are_checked() {
        let mut current = current();
        current.settings.recording.auto_hosts = String::new();
        current.settings.recording.redact = vec![crate::evidence::redact::Category::Secret];
        current.settings.recording.redact_patterns = Vec::new();
        current.settings.editor.history = config::HistoryMode::Off;
        current.settings.recording.keep_days = 0;
        let mut other = current.settings.clone();
        other.recording.auto_hosts = "*".into();
        other.recording.redact = Vec::new();
        other.recording.redact_patterns = vec!["ticket-[0-9]+".into()];
        other.editor.history = config::HistoryMode::File;
        other.recording.keep_days = 1;
        other.editor.suggestions = !current.settings.editor.suggestions;
        let mut imported = imported();
        imported.settings = Some(config::serialize_portable(&other));
        let previews = preview(&imported, &current, &modes(Mode::Merge));
        let settings = area(&previews, Area::Settings);
        let marked: Vec<&str> = settings.changes[..settings.sensitive]
            .iter()
            .map(|change| change.label.as_str())
            .collect();
        for key in [
            "recording.auto_hosts",
            "recording.redact",
            "recording.redact_patterns",
            "recording.keep_days",
            "editor.history",
        ] {
            assert!(marked.contains(&key), "{key}: {marked:?}");
            assert!(!config::is_device_key(key), "{key}");
        }
        let suggestions = settings
            .changes
            .iter()
            .find(|change| change.label == "editor.suggestions")
            .expect("listed");
        assert!(!suggestions.sensitive);
    }

    #[test]
    fn kept_shells_and_shared_connections_are_checked() {
        let mut current = current();
        current.settings.general.persistent_sessions = false;
        current.settings.hosts.share_connections = false;
        current.settings.hosts.share_except = "db-*, *.prod".into();
        let mut other = current.settings.clone();
        other.general.persistent_sessions = true;
        other.hosts.share_connections = true;
        other.hosts.share_except = String::new();
        other.editor.suggestions = !current.settings.editor.suggestions;
        let mut imported = imported();
        imported.settings = Some(config::serialize_portable(&other));
        let previews = preview(&imported, &current, &modes(Mode::Merge));
        let settings = area(&previews, Area::Settings);
        let marked: Vec<&str> = settings.changes[..settings.sensitive]
            .iter()
            .map(|change| change.label.as_str())
            .collect();
        for key in [
            "general.persistent_sessions",
            "hosts.share_connections",
            "hosts.share_except",
        ] {
            assert!(marked.contains(&key), "{key}: {marked:?}");
            assert!(!config::is_device_key(key), "{key}");
        }
        assert!(!marked.contains(&"editor.suggestions"), "{marked:?}");
    }

    #[test]
    fn problems_and_long_lists() {
        let mut imported = imported();
        imported.problems.insert(Area::Hosts, "broken file".into());
        imported.snippets = Some(Snippets {
            list: (0..150)
                .map(|n| Snippet {
                    name: format!("new {n}"),
                    text: "x".into(),
                    ..Snippet::default()
                })
                .collect(),
        });
        let previews = preview(&imported, &current(), &modes(Mode::Replace));
        let hosts = area(&previews, Area::Hosts);
        assert_eq!(hosts.problem.as_deref(), Some("broken file"));
        assert!(hosts.changes.is_empty());
        let snippets = area(&previews, Area::Snippets);
        assert_eq!(snippets.changes.len(), MAX_LISTED);
        assert_eq!((snippets.added, snippets.removed), (150, 2));
        assert_eq!(snippets.more, 52);
        assert!(snippets.summary().contains("150"));
    }

    #[test]
    fn every_text_is_translated() {
        use crate::i18n::tests::assert_translated;
        for source in [
            include_str!("preview.rs"),
            include_str!("merge.rs"),
            include_str!("imported.rs"),
        ] {
            assert_translated(source);
        }
    }
}
