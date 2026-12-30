// SPDX-License-Identifier: GPL-3.0-or-later
//! Merging an import into the current state, per area (pure).
//!
//! | area | Merge | Replace |
//! |------|-------|---------|
//! | Settings & shortcuts | the file's values; shortcuts and profiles by name (the file wins, local ones stay) | the file's values, shortcuts and profiles |
//! | Snippets, Layouts | by name (the file wins in place, new ones last), up to the limit | the file's list |
//! | Rules | rules by name as snippets; the allow list joined | the file's rules and allow list |
//! | Host lists & notes | lists by name, notes by host (the file wins) | the file's lists and notes |
//! | Saved broadcast selections | by name (the file wins in place, new ones last), up to the limit | the file's selections |
//! | Own color schemes | the file's are written (the file wins) | ... and other local ones removed |
//! | Plugins | new or different ones go to the install review | (not offered) |
//! | SSH tunnels | by name (the file wins in place, new ones last), up to the limit | the file's tunnels |
//!
//! Always kept: the settings of this device (`config::DEVICE_KEYS`) and the environment of each
//! profile (by name), host lists marked "Only on this device" (they also win a name clash) and
//! the notes of hosts only they hold. An export also leaves those hosts out of the saved
//! broadcast selections. The switch "automatic" of the rules belongs to this device: an import
//! of rules turns it off (an export writes it as off).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::imported::{Imported, PluginImport, ThemeImport};
use super::{Area, Mode};
use crate::broadcast_saved::{self, Selection};
use crate::cleantext::same_name;
use crate::config::{self, Settings};
use crate::hosts::lists::{self, HostList, HostNote, HostsFile};
use crate::i18n::{count_text, fill, tr};
use crate::layouts::SavedLayout;
use crate::session_state::{LaunchSnap, Layout as Tree};
use crate::snippets::Snippet;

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
    pub selections: Vec<Selection>,
    /// The usable color scheme files (one per stem, as the backup before an import holds them).
    pub themes: Vec<LocalTheme>,
    /// Stems whose `<stem>.toml` is in the folder but is not one of `themes` (a link, a file
    /// Patina cannot use, past the first 32, a second file of a stem): an import never writes
    /// over these.
    pub blocked_themes: BTreeSet<String>,
    pub plugins: Vec<LocalPlugin>,
    /// The VPN profiles of `vpn.toml`.
    pub vpn: Vec<crate::vpn::Profile>,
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
    /// The saved broadcast selections when they are imported.
    pub selections: Option<Vec<Selection>>,
    pub themes: Option<ThemeChanges>,
    /// Plugins that are new or differ from the installed ones (each goes through the review).
    pub plugins: Vec<PluginImport>,
    /// The VPN profiles when they are imported.
    pub vpn: Option<Vec<crate::vpn::Profile>>,
    /// Hints of the merge (translated), by area.
    pub notices: BTreeMap<Area, Vec<String>>,
}

impl Merged {
    /// The hint that `count` entries of `area` did not fit (see [`count_notice`]); nothing
    /// for 0.
    fn left_out(&mut self, area: Area, one: &'static str, many: &'static str, count: usize) {
        if let Some(notice) = count_notice(one, many, count) {
            self.notices.insert(area, vec![notice]);
        }
    }
}

/// `current` with the entries of `file`: an entry with the same name (exactly, else without
/// case) is replaced in place, a new one is added at the end while there is room for it (at most `max`). Also returns how many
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
        // Exactly the name first: entries may differ only in case (VPN profiles).
        let exact = list.iter().position(|known| name(known) == name(entry));
        match exact.or_else(|| {
            list.iter()
                .position(|known| same_name(name(known), name(entry)))
        }) {
            Some(index) => list[index] = entry.clone(),
            None if list.len() < max => list.push(entry.clone()),
            None => left_out += 1,
        }
    }
    (list, left_out)
}

/// A list area of the file in `mode`: merged by name (see [`by_name`]) or the file's list as it
/// is. Also returns how many entries did not fit.
fn merge_list<T: Clone>(
    mode: Mode,
    current: &[T],
    file: &[T],
    name: impl Fn(&T) -> &str,
    max: usize,
) -> (Vec<T>, usize) {
    match mode {
        Mode::Merge => by_name(current, file, name, max),
        Mode::Replace => (file.to_vec(), 0),
    }
}

/// `base` with each of `incoming` put in place of the first entry with the same `key`, or
/// appended when there is none.
fn upsert_by<T>(
    mut base: Vec<T>,
    incoming: impl IntoIterator<Item = T>,
    key: impl Fn(&T) -> String,
) -> Vec<T> {
    let mut at: HashMap<String, usize> = HashMap::new();
    for (index, item) in base.iter().enumerate() {
        at.entry(key(item)).or_insert(index);
    }
    for item in incoming {
        let item_key = key(&item);
        match at.get(&item_key) {
            Some(&index) => base[index] = item,
            None => {
                at.insert(item_key, base.len());
                base.push(item);
            }
        }
    }
    base
}

/// The notice for `count` entries (`one` for exactly one, else `many` with `{count}`, both
/// untranslated; see `count_text`), or nothing for a count of 0.
pub(crate) fn count_notice(one: &'static str, many: &'static str, count: usize) -> Option<String> {
    (count > 0).then(|| count_text(count, one, many))
}

/// The hosts (by `lists::note_key`) that only lists marked "Only on this device" hold.
pub fn private_hosts(file: &HostsFile) -> HashSet<String> {
    let keys = |device_only: bool| {
        file.lists
            .iter()
            .filter(move |list| list.device_only == device_only)
            .flat_map(|list| list.hosts.iter().map(|entry| lists::note_key(&entry.host)))
    };
    let shared: HashSet<String> = keys(false).collect();
    keys(true).filter(|key| !shared.contains(key)).collect()
}

/// The key a host pattern is checked against [`private_hosts`] by: trimmed, without a trailing
/// dot, then as `lists::note_key`.
fn pattern_key(pattern: &str) -> String {
    let pattern = pattern.trim();
    lists::note_key(pattern.strip_suffix('.').unwrap_or(pattern))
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
        connections: file
            .connections
            .iter()
            .filter(|entry| !private.contains(&lists::note_key(&entry.host)))
            .cloned()
            .collect(),
    }
}

/// The saved broadcast selections an export holds: without the hosts that only lists marked
/// "Only on this device" hold, and without a pattern that names such a host (compared as the
/// filter compares: case, a `user@` and a trailing dot ignored; other patterns stay, they may
/// match shared hosts too). A selection left with neither hosts nor patterns is left out. Also
/// how many were changed and how many left out.
pub fn exported_selections(
    list: &[Selection],
    hosts: &HostsFile,
) -> (Vec<Selection>, usize, usize) {
    let private = private_hosts(hosts);
    let (mut kept, mut changed, mut left_out) = (Vec::new(), 0, 0);
    for selection in list {
        let mut shared = selection.clone();
        shared
            .hosts
            .retain(|host| !private.contains(&lists::note_key(host)));
        shared.patterns.retain(|pattern| {
            let host = pattern.rsplit('@').next().unwrap_or(pattern.as_str());
            !private.contains(&pattern_key(host))
        });
        if shared == *selection {
            kept.push(shared);
        } else if shared.hosts.is_empty() && shared.patterns.is_empty() {
            left_out += 1;
        } else {
            changed += 1;
            kept.push(shared);
        }
    }
    (kept, changed, left_out)
}

/// What the backup before an import holds of `hosts.toml` (it stays on this device): the lists
/// an import can change (never those marked "Only on this device") and every note. An import
/// can put a private host into a shared list; going back then has to bring its note back too.
pub fn backed_up_hosts(file: &HostsFile) -> HostsFile {
    HostsFile {
        lists: file
            .lists
            .iter()
            .filter(|list| !list.device_only)
            .cloned()
            .collect(),
        notes: file.notes.clone(),
        connections: file.connections.clone(),
    }
}

/// The names (in lower case) of the lists marked "Only on this device".
fn device_only_names(file: &HostsFile) -> HashSet<String> {
    file.lists
        .iter()
        .filter(|list| list.device_only)
        .map(|list| list.name.to_lowercase())
        .collect()
}

/// The hosts the panes of a layout connect to.
fn layout_hosts(layout: &SavedLayout) -> Vec<&str> {
    let mut hosts = Vec::new();
    for tab in &layout.tabs {
        let mut stack = vec![&tab.tree];
        while let Some(node) = stack.pop() {
            match node {
                Tree::Split { a, b, .. } => {
                    stack.push(b);
                    stack.push(a);
                }
                Tree::Pane { launch, .. } => hosts.extend(launch.as_ref().map(LaunchSnap::host)),
            }
        }
    }
    hosts
}

/// A tab name as a host group gives it ("name (1/2)", or just "name"), without the numbers.
fn group_name(tab: &str) -> &str {
    let numbered = |numbers: &str| {
        numbers.split_once('/').is_some_and(|(index, total)| {
            !index.is_empty()
                && !total.is_empty()
                && index
                    .chars()
                    .chain(total.chars())
                    .all(|c| c.is_ascii_digit())
        })
    };
    tab.strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" ("))
        .filter(|(_, numbers)| numbered(numbers))
        .map_or(tab, |(name, _)| name)
}

/// The layouts an export holds: none with a pane of a host that only lists marked "Only on
/// this device" hold, nor with a tab named after such a list (a host group's tab keeps the
/// list's name). Also how many are left out.
pub fn exported_layouts(list: &[SavedLayout], hosts: &HostsFile) -> (Vec<SavedLayout>, usize) {
    let private = private_hosts(hosts);
    let names = device_only_names(hosts);
    let mut kept = Vec::new();
    let mut left_out = 0;
    for layout in list {
        let private_host = layout_hosts(layout)
            .iter()
            .any(|host| private.contains(&lists::note_key(host)));
        let private_group = layout.tabs.iter().any(|tab| {
            tab.options
                .name
                .as_deref()
                .is_some_and(|name| names.contains(&group_name(name).to_lowercase()))
        });
        if private_host || private_group {
            left_out += 1;
        } else {
            kept.push(layout.clone());
        }
    }
    (kept, left_out)
}

/// The workspaces an export holds: none that names a host list marked "Only on this device" or
/// a host only such lists hold. None carries its environment variables: like those of profiles
/// they stay on this computer. Also how many are left out.
pub fn exported_workspaces(
    list: &[crate::workspaces::Workspace],
    hosts: &HostsFile,
) -> (Vec<crate::workspaces::Workspace>, usize) {
    let private = private_hosts(hosts);
    let names = device_only_names(hosts);
    let mut kept = Vec::new();
    let mut left_out = 0;
    for space in list {
        let private_host = space.hosts.iter().any(|entry| {
            private.contains(&lists::note_key(&lists::ListHost::from_entry(entry).host))
        });
        let private_list = space
            .host_lists
            .iter()
            .any(|name| names.contains(&name.to_lowercase()));
        if private_host || private_list {
            left_out += 1;
        } else {
            kept.push(crate::workspaces::Workspace {
                env: Vec::new(),
                ..space.clone()
            });
        }
    }
    (kept, left_out)
}

/// The rules of the file merged into `target` (`current`: the rules before), with the notices.
/// The rules go by name like the snippets; the allow list is joined (Merge) or the file's
/// (Replace); the switch "automatic" of this device goes off. Names that clash
/// now switch the later rule off.
fn merge_rules(
    target: &mut crate::rules::RuleSet,
    current: &crate::rules::RuleSet,
    file: &crate::rules::RuleSet,
    mode: Mode,
) -> Vec<String> {
    let mut notices = Vec::new();
    let (list, left_out) = merge_list(
        mode,
        &current.list,
        &file.list,
        |spec| spec.name.as_str(),
        crate::rules::MAX_RULES,
    );
    target.list = list;
    notices.extend(count_notice(
        "1 rule does not fit and is left out.",
        "{count} rules do not fit and are left out.",
        left_out,
    ));
    target.automatic.allow = match mode {
        Mode::Merge => {
            let mut allow = current.automatic.allow.clone();
            for entry in &file.automatic.allow {
                if allow.len() < crate::rules::MAX_ALLOW && !allow.contains(entry) {
                    allow.push(entry.clone());
                }
            }
            allow
        }
        Mode::Replace => file.automatic.allow.clone(),
    };
    // The switch is this device's: an import of rules turns it off until the user turns it on
    // again here.
    target.automatic.enabled = false;
    if current.automatic.enabled {
        notices.push(tr("The import switched automatic rules off.").to_owned());
    }
    crate::rules::check::check_set(target);
    if file.list.iter().any(|spec| spec.automatic) {
        notices.push(
            tr("Imported rules may run commands without asking only when automatic is switched on on this device.")
                .to_owned(),
        );
    }
    notices
}

/// The rules an export holds: none that names a host only lists marked "Only on this device"
/// hold, or such a list as its group (leaving the name out would widen the rule). Also how
/// many are left out.
pub fn exported_rules(
    list: &[crate::rules::Spec],
    hosts: &HostsFile,
) -> (Vec<crate::rules::Spec>, usize) {
    let private = private_hosts(hosts);
    let names = device_only_names(hosts);
    let (kept, left_out): (Vec<_>, Vec<_>) = list.iter().cloned().partition(|spec| {
        !spec
            .hosts
            .iter()
            .any(|pattern| private.contains(&pattern_key(pattern)))
            && !spec
                .groups
                .iter()
                .any(|group| names.contains(&group.to_lowercase()))
    });
    (kept, left_out.len())
}

/// The host a tunnel's host field names, however it is written: without `user@`, a `:port`,
/// IPv6 brackets and a trailing dot, as `lists::note_key`.
fn private_key(raw: &str) -> String {
    let text = raw.trim();
    let text = text.rsplit('@').next().unwrap_or(text);
    let text = text.trim_end_matches('.');
    let host = if text.parse::<std::net::Ipv6Addr>().is_ok() {
        text
    } else if let Some(inner) = text.strip_prefix('[') {
        inner.split(']').next().unwrap_or(inner)
    } else {
        text.split(':').next().unwrap_or(text)
    };
    lists::note_key(host.trim_end_matches('.'))
}

/// The SSH tunnels an export holds: none whose ssh host, jump host or target is a host only
/// lists marked "Only on this device" hold. Also how many are left out.
pub fn exported_tunnels(
    list: &[crate::tunnels::Tunnel],
    hosts: &HostsFile,
) -> (Vec<crate::tunnels::Tunnel>, usize) {
    let private = private_hosts(hosts);
    // Whatever the field holds (also `user@`, `:port` or a value that is not valid), over-filtering
    // is the safe direction.
    let is_private = |host: &str| {
        private.contains(&pattern_key(crate::tunnels::bare_host(host)))
            || private.contains(&private_key(host))
    };
    let jump_private = |jump: &str| match crate::tunnels::parse_hop(jump.trim()) {
        Some(hop) => is_private(&hop.host),
        None => is_private(jump),
    };
    let (kept, left_out): (Vec<_>, Vec<_>) = list.iter().cloned().partition(|tunnel| {
        !is_private(&tunnel.host)
            && !tunnel.jump.iter().any(|jump| jump_private(jump))
            && !tunnel.target.as_deref().is_some_and(is_private)
    });
    (kept, left_out.len())
}

/// The snippets an export holds. Their scopes lose the names of lists marked "Only on this
/// device" and the host patterns that name a host only such lists hold. A snippet offered only
/// there is left out (its scope would offer it everywhere otherwise). Also how many scopes
/// were changed and how many snippets are left out.
pub fn exported_snippets(list: &[Snippet], hosts: &HostsFile) -> (Vec<Snippet>, usize, usize) {
    let private = private_hosts(hosts);
    let names = device_only_names(hosts);
    let mut kept = Vec::new();
    let (mut changed, mut left_out) = (0, 0);
    for snippet in list {
        let mut scope = snippet.scope.clone();
        scope
            .host_lists
            .retain(|name| !names.contains(&name.to_lowercase()));
        scope
            .hosts
            .retain(|pattern| !private.contains(&pattern_key(pattern)));
        if scope == snippet.scope {
            kept.push(snippet.clone());
        } else if scope.is_everywhere() {
            left_out += 1;
        } else {
            changed += 1;
            kept.push(Snippet {
                scope,
                ..snippet.clone()
            });
        }
    }
    (kept, changed, left_out)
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
        let (list, left_out) = merge_list(
            mode,
            &current.settings.snippets.list,
            &file.list,
            |snippet| snippet.name.as_str(),
            crate::snippets::MAX_SNIPPETS,
        );
        target.snippets.list = list;
        merged.left_out(
            Area::Snippets,
            "1 snippet does not fit and is left out.",
            "{count} snippets do not fit and are left out.",
            left_out,
        );
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Rules), &imported.rules) {
        let target = settings.get_or_insert_with(|| current.settings.clone());
        let notices = merge_rules(&mut target.rules, &current.settings.rules, file, mode);
        merged.notices.insert(Area::Rules, notices);
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Layouts), &imported.layouts) {
        let target = settings.get_or_insert_with(|| current.settings.clone());
        let old = &current.settings.layouts.list;
        let (mut list, left_out) = merge_list(
            mode,
            old,
            file,
            |layout| layout.name.as_str(),
            crate::layouts::MAX_LAYOUTS,
        );
        crate::layouts::keep_ids(old, &mut list);
        target.layouts.list = list;
        merged.left_out(
            Area::Layouts,
            "1 layout does not fit and is left out.",
            "{count} layouts do not fit and are left out.",
            left_out,
        );
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Tunnels), &imported.tunnels) {
        let target = settings.get_or_insert_with(|| current.settings.clone());
        let (list, left_out) = merge_list(
            mode,
            &current.settings.tunnels.list,
            &file.list,
            |tunnel| tunnel.name.trim(),
            crate::tunnels::MAX_TUNNELS,
        );
        target.tunnels.list = list;
        crate::tunnels::check_set(&mut target.tunnels);
        merged.left_out(
            Area::Tunnels,
            "1 tunnel does not fit and is left out.",
            "{count} tunnels do not fit and are left out.",
            left_out,
        );
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Workspaces), &imported.workspaces) {
        let target = settings.get_or_insert_with(|| current.settings.clone());
        let old = &current.settings.workspaces.list;
        let (mut list, left_out) = merge_list(
            mode,
            old,
            &file.list,
            |space| space.name.as_str(),
            crate::workspaces::MAX_WORKSPACES,
        );
        // An export carries no environment variables: a workspace without any keeps those of the
        // local one of the same name (a backup holds them and brings them back).
        for space in list.iter_mut().filter(|space| space.env.is_empty()) {
            if let Some(local) = old.iter().find(|local| same_name(&local.name, &space.name)) {
                space.env.clone_from(&local.env);
            }
        }
        target.workspaces.list = list;
        merged.left_out(
            Area::Workspaces,
            "1 workspace does not fit and is left out.",
            "{count} workspaces do not fit and are left out.",
            left_out,
        );
    }
    merged.settings = settings;
    if let (Some(mode), Some(file)) = (chosen(Area::Hosts), &imported.hosts) {
        let mut notices = Vec::new();
        merged.hosts = Some(merge_hosts(file, &current.hosts, mode, &mut notices));
        merged.notices.insert(Area::Hosts, notices);
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Selections), &imported.selections) {
        let (list, left_out) = merge_list(
            mode,
            &current.selections,
            file,
            |selection| selection.name.as_str(),
            broadcast_saved::MAX_SELECTIONS,
        );
        merged.selections = Some(list);
        merged.left_out(
            Area::Selections,
            "1 saved broadcast selection does not fit and is left out.",
            "{count} saved broadcast selections do not fit and are left out.",
            left_out,
        );
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Vpn), &imported.vpn) {
        // What the system policy refuses is not taken (it would not start anyway).
        let policy = crate::policy::current();
        let allowed: Vec<crate::vpn::Profile> = file
            .iter()
            .filter(|profile| crate::vpn::allowed::check(policy, "vpn.import", profile).is_ok())
            .cloned()
            .collect();
        let refused = file.len() - allowed.len();
        let (list, left_out) = merge_list(
            mode,
            &current.vpn,
            &allowed,
            |profile| profile.name.as_str(),
            crate::vpn::file::MAX_PROFILES,
        );
        merged.vpn = Some(list);
        let mut notices = Vec::new();
        notices.extend(count_notice(
            "1 VPN profile does not fit and is left out.",
            "{count} VPN profiles do not fit and are left out.",
            left_out,
        ));
        notices.extend(count_notice(
            "1 VPN profile is not allowed by the system policy and is left out.",
            "{count} VPN profiles are not allowed by the system policy and are left out.",
            refused,
        ));
        if !notices.is_empty() {
            merged.notices.insert(Area::Vpn, notices);
        }
    }
    if let (Some(mode), Some(file)) = (chosen(Area::Themes), &imported.themes) {
        let (changes, notices) = merge_themes(file, current, mode);
        merged.themes = Some(changes);
        if !notices.is_empty() {
            merged.notices.insert(Area::Themes, notices);
        }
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
            notices.extend(count_notice(
                "1 profile does not fit and is left out.",
                "{count} profiles do not fit and are left out.",
                left_out,
            ));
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
            // Snippets, rules, layouts and tunnels are areas of their own.
            read.snippets = current.snippets.clone();
            read.rules = current.rules.clone();
            read.layouts.list = current.layouts.list.clone();
            read.tunnels = current.tunnels.clone();
            read.workspaces = current.workspaces.clone();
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
    // List names compare ignoring case, as everything that looks a list up does (`same_name`).
    let local_only: HashSet<String> = current
        .lists
        .iter()
        .filter(|list| list.device_only)
        .map(|list| list.name.to_lowercase())
        .collect();
    let mut incoming: Vec<HostList> = Vec::new();
    for list in file.lists.iter().filter(|list| !list.device_only) {
        if local_only.contains(&list.name.to_lowercase()) {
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
    // Connections (how a host is reached) go along with the notes, by the same rules.
    let file_connections = file
        .connections
        .iter()
        .filter(|entry| !private.contains(&lists::note_key(&entry.host)));
    match mode {
        Mode::Merge => HostsFile {
            lists: upsert_by(current.lists.clone(), incoming, |list| {
                list.name.to_lowercase()
            }),
            notes: lists::clean_notes(upsert_by(
                current.notes.clone(),
                file_notes.cloned(),
                |note| lists::note_key(&note.host),
            )),
            connections: lists::clean_connections(upsert_by(
                current.connections.clone(),
                file_connections.cloned(),
                |entry| lists::note_key(&entry.host),
            )),
        },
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
            let mut connections: Vec<lists::HostConnection> = current
                .connections
                .iter()
                .filter(|entry| private.contains(&lists::note_key(&entry.host)))
                .cloned()
                .collect();
            connections.extend(file_connections.cloned());
            HostsFile {
                lists: all,
                notes: lists::clean_notes(notes),
                connections: lists::clean_connections(connections),
            }
        }
    }
}

/// The color scheme files to write and remove, and a notice for each file of the import that
/// is not written because a file of that name here is not a usable color scheme. The other
/// ending of such a stem (`.TOML`) stays too.
fn merge_themes(
    file: &[ThemeImport],
    current: &Current,
    mode: Mode,
) -> (ThemeChanges, Vec<String>) {
    let blocked = &current.blocked_themes;
    let notices = file
        .iter()
        .filter(|theme| blocked.contains(&theme.stem))
        .map(|theme| {
            fill(
                tr("{file} is not written: the file of that name here is not a color scheme Patina can use (a link, a file it cannot read, or past the first 32)."),
                &[("file", &format!("{}.toml", theme.stem))],
            )
        })
        .collect();
    let write: Vec<(String, String)> = file
        .iter()
        .filter(|theme| !blocked.contains(&theme.stem))
        .map(|theme| (theme.stem.clone(), theme.text.clone()))
        .collect();
    let remove = current
        .themes
        .iter()
        .filter(|local| !blocked.contains(&local.stem))
        .filter(
            |local| match file.iter().find(|theme| theme.stem == local.stem) {
                // The same stem with another ending (`.TOML`): the written file takes its place.
                Some(theme) => local.file != format!("{}.toml", theme.stem),
                None => mode == Mode::Replace,
            },
        )
        .map(|local| local.file.clone())
        .collect();
    (ThemeChanges { write, remove }, notices)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn count_notices_use_the_singular_for_one() {
        let one = "1 snippet does not fit and is left out.";
        let many = "{count} snippets do not fit and are left out.";
        assert_eq!(count_notice(one, many, 0), None);
        assert_eq!(count_notice(one, many, 1).as_deref(), Some(one));
        assert_eq!(
            count_notice(one, many, 2).as_deref(),
            Some("2 snippets do not fit and are left out.")
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = count_notice(one, many, 1);
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(
            german.as_deref(),
            Some("1 Snippet passt nicht mehr hinein und wird ausgelassen.")
        );
    }
    use crate::layouts::SavedTab;
    use crate::profiles::Profile;
    use crate::session_state::{SplitAxis, TabOptions};
    use crate::snippet_scope::Scope;
    use crate::transfer::bundle::{Bundle, Meta, PluginEntry, FORMAT};

    pub(crate) fn list(name: &str, hosts: &[&str], device_only: bool) -> HostList {
        HostList {
            name: name.into(),
            user: Default::default(),
            hosts: hosts.iter().map(|host| (*host).into()).collect(),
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

    pub(crate) fn selection(name: &str, hosts: &[&str], patterns: &[&str]) -> Selection {
        Selection {
            name: name.into(),
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            patterns: patterns
                .iter()
                .map(|pattern| (*pattern).to_owned())
                .collect(),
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
                connections: Vec::new(),
                lists: vec![
                    list("web", &["web1", "web2"], false),
                    list("lab", &["lab1", "web1"], true),
                ],
                notes: vec![note("web1", "front"), note("lab1", "my lab box")],
            },
            selections: vec![
                selection("Web", &["web1", "web2"], &[]),
                selection("Lab", &["lab1"], &[]),
            ],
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
            blocked_themes: BTreeSet::new(),
            plugins: vec![LocalPlugin {
                name: "demo".into(),
                version: "1.0.0".into(),
                hash: 7,
            }],
            vpn: Vec::new(),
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
                (
                    Area::Rules,
                    "[automatic]\nenabled = true\nallow = [\"uptime\"]\n\n[[rule]]\nname = \"Disk\"\ntrigger = \"output\"\n\
                     pattern = \"full\"\naction = \"notice\"\nmessage = \"Disk full\"\n"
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
                (
                    Area::Selections,
                    r#"{"version": 1, "selections": [
                        {"name": "web", "hosts": ["web1", "web3"]},
                        {"name": "DB", "patterns": ["db-*"]}
                    ]}"#
                    .to_owned(),
                ),
                (
                    Area::Tunnels,
                    "[[tunnel]]\nname = \"db\"\nkind = \"local\"\nhost = \"web1\"\nlisten = 5432\ntarget = \"db1\"\n\
                     target_port = 5432\n\n[[tunnel]]\nname = \"Proxy\"\nkind = \"socks\"\nhost = \"web3\"\nlisten = 1080\n"
                        .to_owned(),
                ),
                (
                    Area::Workspaces,
                    "[[workspace]]\nname = \"lab\"\nlayout = \"Ops\"\nhosts = [\"web3\"]\n\n\
                     [[workspace]]\nname = \"New\"\nenv = [\"STAGE=test\"]\n"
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

    /// Two entries whose names differ only in case (VPN profiles from `Office.conf` and
    /// `office.conf`): an entry of the file replaces the one with exactly its name, not the
    /// first one that matches without case.
    #[test]
    fn an_exact_name_is_replaced_before_one_that_differs_in_case() {
        let current = [("Office", 1), ("office", 2), ("lab", 3)];
        let file = [("office", 9), ("LAB", 8)];
        let (list, left_out) = by_name(&current, &file, |entry| entry.0, 10);
        assert_eq!(list, [("Office", 1), ("office", 9), ("LAB", 8)]);
        assert_eq!(left_out, 0);
    }

    #[test]
    fn rules_merge_by_name_and_an_import_switches_automatic_off() {
        let imported = imported();
        let mut current = current();
        current.settings.rules = crate::rules::file::parse(
            "[automatic]\nenabled = false\nallow = [\"df -h\", \"uptime\"]\n\n[[rule]]\nname = \"Load\"\n\
             trigger = \"command_end\"\naction = \"mark\"\nmark = \"tab\"\n",
        )
        .rules;
        let merged = merge(&imported, &current, &only(Area::Rules, Mode::Merge));
        let rules = merged.settings.unwrap().rules;
        let names: Vec<&str> = rules.list.iter().map(|spec| spec.name.as_str()).collect();
        assert_eq!(names, ["Load", "Disk"]);
        assert_eq!(rules.automatic.allow, ["df -h", "uptime"]);
        // The file says "on"; this device says "off" and stays so.
        assert!(!rules.automatic.enabled);
        let merged = merge(&imported, &current, &only(Area::Rules, Mode::Replace));
        let rules = merged.settings.unwrap().rules;
        let names: Vec<&str> = rules.list.iter().map(|spec| spec.name.as_str()).collect();
        assert_eq!(names, ["Disk"]);
        assert_eq!(rules.automatic.allow, ["uptime"]);
        assert!(!rules.automatic.enabled);
        // An import of rules switches automatic off on this device; the settings area leaves
        // the rules alone.
        current.settings.rules.automatic.enabled = true;
        for mode in [Mode::Merge, Mode::Replace] {
            let merged = merge(&imported, &current, &only(Area::Rules, mode));
            assert!(!merged.settings.unwrap().rules.automatic.enabled);
            assert!(merged.notices[&Area::Rules]
                .iter()
                .any(|n| n == "The import switched automatic rules off."));
        }
        for mode in [Mode::Merge, Mode::Replace] {
            let merged = merge(&imported, &current, &only(Area::Settings, mode));
            assert_eq!(merged.settings.unwrap().rules, current.settings.rules);
        }
    }

    #[test]
    fn imported_rules_that_may_run_alone_get_a_notice() {
        let mut imported = imported();
        let mut rules =
            crate::rules::file::parse(include_str!("../../fuzz/corpus/rules_toml/basic-seed"))
                .rules;
        rules.automatic.enabled = true;
        imported.rules = Some(rules);
        let current = current();
        let merged = merge(&imported, &current, &only(Area::Rules, Mode::Merge));
        let notices = &merged.notices[&Area::Rules];
        assert!(
            notices.iter().any(|n| n.contains("automatic")),
            "{notices:?}"
        );
        let settings = merged.settings.unwrap();
        assert!(!settings.rules.automatic.enabled);
        // Rules a device keeps with automatic on are still off for the gate: their switch is off.
        assert!(settings.rules.list.iter().any(|spec| spec.automatic));
    }

    fn tunnel_names(settings: &Settings) -> Vec<&str> {
        let list = &settings.tunnels.list;
        list.iter().map(|tunnel| tunnel.name.as_str()).collect()
    }

    #[test]
    fn workspaces_merge_by_name_and_keep_their_local_environment() {
        use crate::workspaces::Workspace;
        let imported = imported();
        let mut current = current();
        let lab = Workspace {
            name: "Lab".into(),
            env: vec![("KUBECONFIG".into(), "/home/me/.kube/lab".into())],
            ..Workspace::default()
        };
        let mine = Workspace {
            name: "Mine".into(),
            ..Workspace::default()
        };
        current.settings.workspaces.list = vec![lab.clone(), mine.clone()];
        let merged = merge(&imported, &current, &only(Area::Workspaces, Mode::Merge));
        let list = merged.settings.unwrap().workspaces.list;
        let names: Vec<&str> = list.iter().map(|space| space.name.as_str()).collect();
        assert_eq!(names, ["lab", "Mine", "New"]);
        // The file's workspace without variables keeps the local ones; one with its own keeps them.
        assert_eq!(list[0].env, lab.env);
        assert_eq!(list[0].hosts, ["web3"]);
        assert_eq!(list[2].env, [("STAGE".to_owned(), "test".to_owned())]);
        let merged = merge(&imported, &current, &only(Area::Workspaces, Mode::Replace));
        let list = merged.settings.unwrap().workspaces.list;
        let names: Vec<&str> = list.iter().map(|space| space.name.as_str()).collect();
        assert_eq!(names, ["lab", "New"]);
        assert_eq!(list[0].env, lab.env);
        // A full list: what does not fit is counted.
        current.settings.workspaces.list = (0..crate::workspaces::MAX_WORKSPACES)
            .map(|index| Workspace {
                name: format!("W{index}"),
                ..Workspace::default()
            })
            .collect();
        let merged = merge(&imported, &current, &only(Area::Workspaces, Mode::Merge));
        assert_eq!(
            merged.settings.unwrap().workspaces.list.len(),
            crate::workspaces::MAX_WORKSPACES
        );
        assert!(merged.notices[&Area::Workspaces][0].starts_with('2'));
        // Settings imported with "Replace" leave the workspaces as they are.
        let merged = merge(&imported, &current, &only(Area::Settings, Mode::Replace));
        assert_eq!(
            merged.settings.unwrap().workspaces,
            current.settings.workspaces
        );
    }

    #[test]
    fn workspaces_with_private_hosts_are_not_exported() {
        use crate::workspaces::Workspace;
        let hosts = current().hosts;
        let space = |name: &str, hosts: &[&str], lists: &[&str]| Workspace {
            name: name.into(),
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            host_lists: lists.iter().map(|list| (*list).to_owned()).collect(),
            env: vec![("A".into(), "1".into())],
            ..Workspace::default()
        };
        let list = vec![
            space("Web", &["root@web1"], &["web"]),
            space("Lab host", &["admin@LAB1"], &[]),
            space("Lab list", &[], &["LAB"]),
        ];
        let (kept, left_out) = exported_workspaces(&list, &hosts);
        assert_eq!(left_out, 2);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].name, "Web");
        assert!(kept[0].env.is_empty(), "variables stay on this computer");
        let (kept, left_out) = exported_workspaces(&list, &HostsFile::default());
        assert_eq!((kept.len(), left_out), (3, 0));
    }

    #[test]
    fn tunnels_merge_by_name_or_are_replaced() {
        use crate::tunnels::tests::local;
        let imported = imported();
        let mut current = current();
        let mut old = local("DB");
        old.host = "old-bastion".into();
        current.settings.tunnels.list = vec![old, local("Mine")];
        let merged = merge(&imported, &current, &only(Area::Tunnels, Mode::Merge));
        let settings = merged.settings.unwrap();
        // The file's "db" replaces "DB" in place; "Proxy" is new and comes last.
        assert_eq!(tunnel_names(&settings), ["db", "Mine", "Proxy"]);
        assert_eq!(settings.tunnels.list[0].host, "web1");
        assert!(settings.tunnels.list.iter().all(|t| t.problem.is_none()));
        assert!(!merged.notices.contains_key(&Area::Tunnels));
        let merged = merge(&imported, &current, &only(Area::Tunnels, Mode::Replace));
        assert_eq!(tunnel_names(&merged.settings.unwrap()), ["db", "Proxy"]);
        // Other areas leave the tunnels alone.
        for area in [Area::Settings, Area::Rules] {
            let merged = merge(&imported, &current, &only(area, Mode::Replace));
            assert_eq!(merged.settings.unwrap().tunnels, current.settings.tunnels);
        }
        // A full list keeps its tunnels; the new ones of the file are counted.
        current.settings.tunnels.list = (0..crate::tunnels::MAX_TUNNELS)
            .map(|n| local(&format!("t{n}")))
            .collect();
        let merged = merge(&imported, &current, &only(Area::Tunnels, Mode::Merge));
        assert_eq!(
            merged.settings.unwrap().tunnels.list.len(),
            crate::tunnels::MAX_TUNNELS
        );
        assert!(merged.notices[&Area::Tunnels][0].starts_with('2'));
    }

    #[test]
    fn merged_tunnels_are_checked_again() {
        use crate::tunnels::{tests::local, Problem};
        let mut imported = imported();
        let mut current = current();
        current.settings.tunnels.list = vec![local("A")];
        // Two names that differ only in case in the file: the second one cannot start.
        imported.tunnels = Some(crate::tunnels::TunnelSet {
            list: vec![local("B"), local("b ")],
        });
        let merged = merge(&imported, &current, &only(Area::Tunnels, Mode::Merge));
        let list = merged.settings.unwrap().tunnels.list;
        assert_eq!(list.len(), 2, "the second B replaces the first in place");
        let merged = merge(&imported, &current, &only(Area::Tunnels, Mode::Replace));
        let list = merged.settings.unwrap().tunnels.list;
        assert_eq!(list[0].problem, None);
        assert_eq!(list[1].problem, Some(Problem::NameTwice));
    }

    #[test]
    fn tunnels_over_private_hosts_are_not_exported() {
        use crate::tunnels::tests::local;
        let hosts = current().hosts;
        let shared = local("shared");
        let mut by_host = local("host");
        by_host.host = "LAB1".into();
        let mut by_jump = local("jump");
        by_jump.jump = vec!["web2".into(), "admin@lab1:2222".into()];
        let mut by_target = local("target");
        by_target.target = Some("lab1.".into());
        // web1 is also in a shared list.
        let mut also_shared = local("also shared");
        also_shared.host = "web1".into();
        let list = [shared, by_host, by_jump, by_target, also_shared];
        let (kept, left_out) = exported_tunnels(&list, &hosts);
        let names: Vec<&str> = kept.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["shared", "also shared"]);
        assert_eq!(left_out, 3);
        // Spelled with a user, a port, a trailing dot or as a value that is not valid: still
        // left out.
        for host in ["admin@lab1", "LAB1.", "lab1:22", "admin@lab1:22x", "[lab1]"] {
            let mut tunnel = local("odd");
            tunnel.host = host.into();
            assert!(exported_tunnels(&[tunnel], &hosts).0.is_empty(), "{host}");
            let mut tunnel = local("odd");
            tunnel.target = Some(host.into());
            assert!(exported_tunnels(&[tunnel], &hosts).0.is_empty(), "{host}");
        }
        for hop in ["lab1:0", "admin@lab1:22x", "x@LAB1."] {
            let mut tunnel = local("odd");
            tunnel.jump = vec![hop.into()];
            assert!(exported_tunnels(&[tunnel], &hosts).0.is_empty(), "{hop}");
        }
        assert_eq!(private_key("2001:db8::5"), "2001:db8::5");
        assert_eq!(private_key("ops@[2001:DB8::5]:22"), "2001:db8::5");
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
    fn the_shortcuts_of_the_comfort_features_travel_with_the_settings() {
        use crate::keymap::{Action, Chord, Keymap};
        // 0.10.0: own shortcuts for reopening, the overview and bookmarks, one of them removed.
        let config = "[keys]\nreopen_closed = \"ctrl+alt+r\"\nshow_shortcuts = \"f2\"\ntoggle_bookmark = \"\"\n";
        let bundle = Bundle {
            meta: Meta {
                format: FORMAT,
                patina: "0.10.0".into(),
                created: 1,
                areas: [Area::Settings].into_iter().collect(),
            },
            texts: [(Area::Settings, config.to_owned())].into_iter().collect(),
            themes: Vec::new(),
            plugins: Vec::new(),
        };
        let current = current();
        for mode in [Mode::Merge, Mode::Replace] {
            let merged = merge(
                &Imported::from_bundle(bundle.clone()),
                &current,
                &only(Area::Settings, mode),
            );
            let settings = merged.settings.unwrap();
            assert_eq!(settings.keys["reopen_closed"], "ctrl+alt+r", "{mode:?}");
            assert_eq!(settings.keys["show_shortcuts"], "f2", "{mode:?}");
            assert_eq!(settings.keys["toggle_bookmark"], "", "{mode:?}");
            // (The local test shortcuts are reserved ones; only the imported ones count here.)
            let comfort: BTreeMap<String, String> = settings
                .keys
                .iter()
                .filter(|(id, _)| {
                    ["reopen_closed", "show_shortcuts", "toggle_bookmark"].contains(&id.as_str())
                })
                .map(|(id, chord)| (id.clone(), chord.clone()))
                .collect();
            let (keymap, notices) = Keymap::from_overrides(&comfort);
            assert!(notices.is_empty(), "{notices:?}");
            assert_eq!(
                keymap.chord(Action::ReopenClosed),
                Chord::parse("ctrl+alt+r").ok()
            );
            assert_eq!(keymap.chord(Action::ShowShortcuts), Chord::parse("f2").ok());
            assert_eq!(keymap.chord(Action::ToggleBookmark), None);
            // The others keep their defaults.
            assert!(keymap.is_default(Action::NextBookmark));
        }
        for key in [
            "reopen_closed",
            "show_shortcuts",
            "toggle_bookmark",
            "next_bookmark",
        ] {
            assert!(!config::is_device_key(&format!("keys.{key}")), "{key}");
        }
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
    fn a_shared_list_differing_only_in_case_from_a_device_only_list_is_left_out() {
        let current = HostsFile {
            lists: vec![list("Prod", &["p1"], true), list("Web", &["w1"], false)],
            ..HostsFile::default()
        };
        let file = HostsFile {
            lists: vec![list("prod", &["x1"], false), list("WEB", &["w2"], false)],
            ..HostsFile::default()
        };
        for mode in [Mode::Merge, Mode::Replace] {
            let mut notices = Vec::new();
            let hosts = merge_hosts(&file, &current, mode, &mut notices);
            assert_eq!(notices.len(), 1, "{mode:?}: {notices:?}");
            assert!(notices[0].contains("prod"), "{notices:?}");
            let prod: Vec<&HostList> = hosts
                .lists
                .iter()
                .filter(|list| same_name(&list.name, "prod"))
                .collect();
            assert_eq!(prod, [&current.lists[0]], "{mode:?}");
            // A shared list of another case replaces the local one in place.
            let web: Vec<&HostList> = hosts
                .lists
                .iter()
                .filter(|list| same_name(&list.name, "web"))
                .collect();
            assert_eq!(web, [&file.lists[1]], "{mode:?}");
        }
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
        // A host with its own user in a device-only list makes the host private.
        let file = HostsFile {
            connections: Vec::new(),
            lists: vec![
                list("web", &["web1"], false),
                list("home", &["admin@NAS", "root@web1"], true),
            ],
            notes: Vec::new(),
        };
        assert_eq!(
            private_hosts(&file),
            ["nas".to_owned()].into_iter().collect::<HashSet<String>>()
        );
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
        // A stem whose `.toml` file here is not usable is neither written nor removed.
        current.blocked_themes.insert("old".into());
        let merged = merge(&imported, &current, &only(Area::Themes, Mode::Replace));
        let themes = merged.themes.unwrap();
        assert!(themes.write.iter().all(|(stem, _)| stem != "old"));
        assert_eq!(themes.write.len(), 2);
        assert_eq!(themes.remove, ["gone.toml"]);
        assert!(merged.notices[&Area::Themes][0].contains("old.toml"));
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
    fn the_backup_keeps_every_note() {
        let current = current();
        let backed = backed_up_hosts(&current.hosts);
        assert_eq!(backed.lists, [current.hosts.lists[0].clone()]);
        assert_eq!(backed.notes, current.hosts.notes);
    }

    fn host_pane(host: &str) -> Tree {
        Tree::Pane {
            cwd: None,
            name: None,
            launch: LaunchSnap::new(host, Some("root"), crate::hosts::Connect::Ssh),
            excluded: false,
            profile: None,
            agent: None,
            plugin_view: None,
        }
    }

    fn saved_layout(name: &str, tab: Option<&str>, tree: Tree) -> SavedLayout {
        SavedLayout::new(
            name.into(),
            0,
            vec![SavedTab {
                options: TabOptions {
                    name: tab.map(str::to_owned),
                    ..TabOptions::default()
                },
                focus: 0,
                tree,
            }],
        )
    }

    #[test]
    fn group_tab_names_lose_their_numbers() {
        assert_eq!(group_name("lab (2/3)"), "lab");
        assert_eq!(group_name("lab"), "lab");
        assert_eq!(group_name("a (b) (1/12)"), "a (b)");
        assert_eq!(group_name("lab (x/3)"), "lab (x/3)");
        assert_eq!(group_name("lab (/3)"), "lab (/3)");
        assert_eq!(group_name("(1/2)"), "(1/2)");
    }

    #[test]
    fn layouts_with_private_hosts_are_not_exported() {
        // "lab1" is only in the device-only list "lab"; "web1" is in a shared list too.
        let hosts = current().hosts;
        let split = Tree::Split {
            axis: SplitAxis::Vertical,
            ratio: 0.5,
            a: Box::new(host_pane("web2")),
            b: Box::new(host_pane("LAB1")),
        };
        let list = vec![
            saved_layout("Web", None, host_pane("web1")),
            saved_layout("Lab", None, split),
            saved_layout("Group", Some("lab (2/3)"), host_pane("web1")),
            saved_layout("Other", Some("laboratory"), host_pane("web2")),
        ];
        let (kept, left_out) = exported_layouts(&list, &hosts);
        let names: Vec<&str> = kept.iter().map(|layout| layout.name.as_str()).collect();
        assert_eq!(names, ["Web", "Other"]);
        assert_eq!(left_out, 2);
        // Without private lists every layout goes.
        let (kept, left_out) = exported_layouts(&list, &HostsFile::default());
        assert_eq!((kept.len(), left_out), (4, 0));
    }

    #[test]
    fn snippet_scopes_lose_private_names() {
        let hosts = current().hosts;
        let scoped = |name: &str, scope: Scope| Snippet {
            name: name.into(),
            text: "x".into(),
            scope,
            ..Snippet::default()
        };
        let list = vec![
            scoped("Anywhere", Scope::default()),
            scoped(
                "Lab only",
                Scope {
                    host_lists: vec!["LAB".into()],
                    ..Scope::default()
                },
            ),
            scoped(
                "Lab and web",
                Scope {
                    host_lists: vec!["lab".into(), "web".into()],
                    ..Scope::default()
                },
            ),
            scoped(
                "Lab host",
                Scope {
                    hosts: vec!["lab1.".into(), "db*".into()],
                    ..Scope::default()
                },
            ),
            scoped(
                "Web host",
                Scope {
                    hosts: vec!["web1".into()],
                    ..Scope::default()
                },
            ),
        ];
        let (kept, changed, left_out) = exported_snippets(&list, &hosts);
        let names: Vec<&str> = kept.iter().map(|snippet| snippet.name.as_str()).collect();
        assert_eq!(names, ["Anywhere", "Lab and web", "Lab host", "Web host"]);
        assert_eq!((changed, left_out), (2, 1));
        assert_eq!(kept[1].scope.host_lists, ["web"]);
        assert_eq!(kept[2].scope.hosts, ["db*"]);
        assert_eq!(kept[3], list[4]);
    }

    #[test]
    fn saved_broadcast_selections_by_name_or_replaced() {
        let current = current();
        let merged = merge(&imported(), &current, &only(Area::Selections, Mode::Merge));
        // "web" replaces "Web" in place, "DB" is new, "Lab" stays.
        assert_eq!(
            merged.selections.unwrap(),
            [
                selection("web", &["web1", "web3"], &[]),
                selection("Lab", &["lab1"], &[]),
                selection("DB", &[], &["db-*"]),
            ]
        );
        let merged = merge(
            &imported(),
            &current,
            &only(Area::Selections, Mode::Replace),
        );
        let names: Vec<String> = merged
            .selections
            .unwrap()
            .into_iter()
            .map(|selection| selection.name)
            .collect();
        assert_eq!(names, ["web", "DB"]);
        assert!(merged.settings.is_none() && merged.hosts.is_none());
        // Full: what does not fit is counted.
        let mut full = current.clone();
        full.selections = (0..broadcast_saved::MAX_SELECTIONS)
            .map(|n| selection(&format!("s{n}"), &["h"], &[]))
            .collect();
        let merged = merge(&imported(), &full, &only(Area::Selections, Mode::Merge));
        assert_eq!(
            merged.selections.map(|list| list.len()),
            Some(broadcast_saved::MAX_SELECTIONS)
        );
        assert!(merged.notices[&Area::Selections][0].starts_with('2'));
    }

    #[test]
    fn exported_selections_leave_private_hosts_out() {
        let hosts = current().hosts;
        let list = [
            selection("Mixed", &["web1", "lab1"], &[]),
            selection("Lab only", &["lab1"], &[]),
            selection("Lab and pattern", &["lab1"], &["lab*"]),
            selection("Shared", &["web2"], &[]),
            // A pattern that names a private host is a host name too.
            selection("Lab pattern", &[], &["root@LAB1."]),
            selection("Web and lab pattern", &["web1"], &["lab1", "web*"]),
        ];
        let (kept, changed, left_out) = exported_selections(&list, &hosts);
        assert_eq!(
            kept,
            [
                selection("Mixed", &["web1"], &[]),
                selection("Lab and pattern", &[], &["lab*"]),
                selection("Shared", &["web2"], &[]),
                selection("Web and lab pattern", &["web1"], &["web*"]),
            ]
        );
        assert_eq!((changed, left_out), (3, 2));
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
