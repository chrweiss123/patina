// SPDX-License-Identifier: GPL-3.0-or-later
//! The host inventory of the app: the one place that knows every host.
//!
//! It is filled from three sources and asked by everything that needs hosts (quick connect,
//! broadcast selections, live protection, the cockpit, the settings page):
//! - `~/.ssh/config` with its includes (`inventory_import`), read again when the window gets the
//!   focus and a file changed (the modification times are compared; no watcher thread);
//! - the hosts the user typed in, with tags, groups, notes and the way each is reached
//!   (`inventory_store`, the file `inventory.json`);
//! - modules (a plugin with the right `hosts`, Teleport) as `Source::Module`.
//!
//! The store is the truth for everything Patina keeps itself: [`InventoryApp::rebuild`] makes
//! the [`Inventory`] from the store, the imported ssh hosts and the module hosts, so no change
//! is made twice. A host of a module never replaces a manual or ssh_config host (it is left out
//! with a notice), and every host passes `Host::validate` before it is stored.
//!
//! The host lists of 2.x live on as groups: [`InventoryApp::host_lists`] gives the groups in the
//! old shape for the code that still asks for lists (snippet scopes, host info, the editor).

use crate::host_info::{Entry, Level, Link};
use crate::hosts::lists::{HostConnection, HostList, HostNote, ListHost, ListUser};
use crate::hosts::{self, Connect, SourceId};
use crate::inventory_import::{self, Imported, Roots, Stamp};
use crate::inventory_store::{
    self as store, Stored, StoredGroup, StoredHost, StoredInfo, MAX_FACTS,
};
use crate::snippet_scope::Scope;
use patina_ids::{HostKey, ModuleId};
use patina_inventory::{valid_label, valid_name, Host, Inventory, Source};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// The reserved tag that marks a host as live (see `guard::is_live` for the pattern way).
pub const LIVE_TAG: &str = "live";
/// The facts kept by host name (`Stored::meta`).
const NOTE: &str = "note";
const CONNECT: &str = "connect";
const SERIAL: &str = "serial";
/// The facts of a module host that keep what quick connect shows of its source.
const SRC: &str = "src";
const SRC_LABEL: &str = "src_label";

/// Tags and groups of a host (lowercase tags).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Labels {
    pub tags: BTreeSet<String>,
    pub groups: BTreeSet<String>,
}

pub struct InventoryApp {
    inv: Arc<Inventory>,
    store: Stored,
    path: Option<PathBuf>,
    stamp: Stamp,
    /// A fingerprint of the text of the file as this inventory read or wrote it (`None`: there
    /// was no file). A save finds out by it that another process wrote the file meanwhile.
    disk: Option<u64>,
    /// Why the file could not be read: nothing is saved over it then.
    error: Option<String>,
    /// Entries of the file that were left out (it is backed up before the first rewrite).
    dropped: usize,
    backed_up: bool,
    roots: Option<Roots>,
    ssh: Imported,
    modules: BTreeMap<String, Vec<Host>>,
    /// Tags and groups the sources themselves give (a `# patina:` comment); not stored.
    provided: HashMap<String, Labels>,
    /// Labels of every host by lower-case name and host name.
    labels: HashMap<String, Labels>,
    lists: Arc<Vec<HostList>>,
    /// Texts for the user from the last changes (taken by the app).
    notices: Vec<String>,
    /// Hosts of the ssh configuration that a manual host of the same name hides.
    pub shadowed: usize,
    publish: bool,
}

impl InventoryApp {
    /// The inventory of the files at `path` and the ssh configuration in `roots`. Without a
    /// path nothing is read or saved (tests); without roots no ssh configuration is read.
    pub fn open(path: Option<PathBuf>, roots: Option<Roots>) -> Self {
        let mut app = Self {
            inv: Arc::new(Inventory::new()),
            store: Stored::default(),
            stamp: path.as_deref().and_then(stamp_of),
            disk: None,
            path,
            error: None,
            dropped: 0,
            backed_up: false,
            roots,
            ssh: Imported::default(),
            modules: BTreeMap::new(),
            provided: HashMap::new(),
            labels: HashMap::new(),
            lists: Arc::new(Vec::new()),
            notices: Vec::new(),
            shadowed: 0,
            publish: false,
        };
        app.read_store();
        app.read_ssh();
        app.rebuild();
        app
    }

    /// The inventory now (cheap to keep: a snapshot that later changes do not touch).
    pub fn inventory(&self) -> &Arc<Inventory> {
        &self.inv
    }

    #[cfg(test)]
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    /// Whether the file was copied to `inventory.json.bak` by a save of this inventory.
    pub fn took_backup(&self) -> bool {
        self.backed_up
    }

    /// The reason the file is not used, if it could not be read.
    pub fn store_error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// What the reading of the ssh configuration found (for the hosts page).
    pub fn ssh(&self) -> &Imported {
        &self.ssh
    }

    /// The files the app polls for changes: the inventory file, the ssh configuration and what
    /// it includes.
    pub fn watched(&self) -> Vec<PathBuf> {
        self.path
            .iter()
            .cloned()
            .chain(self.ssh.watched.iter().map(|(path, _)| path.clone()))
            .collect()
    }

    /// The texts for the user collected since the last call.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    // ---- reading ----

    fn read_store(&mut self) {
        self.error = None;
        self.dropped = 0;
        let Some(path) = self.path.clone() else {
            return;
        };
        self.stamp = stamp_of(&path);
        let read = crate::config::read_bounded(&path, store::MAX_FILE_BYTES);
        self.disk = read
            .as_ref()
            .ok()
            .and_then(|text| text.as_deref().map(fingerprint));
        match read {
            Ok(None) => {
                self.store = Stored::default();
            }
            Ok(Some(text)) => match store::parse(&text) {
                Ok((stored, dropped)) => {
                    self.store = stored;
                    self.dropped = dropped;
                    if dropped > 0 {
                        self.notices.push(count_of(
                            dropped,
                            "inventory.json: 1 entry could not be used and was left out.",
                            "inventory.json: {count} entries could not be used and were left out.",
                        ));
                    }
                }
                Err(reason) => self.refuse(&path, &reason),
            },
            Err(err) => self.refuse(&path, &err.to_string()),
        }
    }

    fn refuse(&mut self, path: &std::path::Path, reason: &str) {
        self.store = Stored::default();
        let shown = hosts::printable(reason);
        self.notices.push(crate::i18n::fill(
            crate::i18n::tr(
                "{file} cannot be read ({reason}); it is left as it is and nothing is saved to it.",
            ),
            &[
                ("file", &hosts::printable(&path.display().to_string())),
                ("reason", &shown),
            ],
        ));
        self.error = Some(shown);
    }

    fn read_ssh(&mut self) {
        self.ssh = self
            .roots
            .as_ref()
            .map(inventory_import::import)
            .unwrap_or_default();
    }

    /// Reads the ssh configuration again (the button) and shows what it holds now.
    pub fn rescan_ssh(&mut self) {
        self.read_ssh();
        self.rebuild();
    }

    /// Reads again what changed on disk (the file, the ssh configuration and its includes), when
    /// the window gets the focus. Whether anything changed.
    pub fn refresh(&mut self) -> bool {
        let mut changed = false;
        if self.path.is_some() && self.stamp != self.path.as_deref().and_then(stamp_of) {
            self.read_store();
            changed = true;
        }
        if self.roots.is_some() && self.ssh.changed() {
            self.read_ssh();
            changed = true;
        }
        if changed {
            self.rebuild();
        }
        changed
    }

    // ---- building ----

    /// Makes the inventory again from the store, the ssh hosts and the module hosts.
    fn rebuild(&mut self) {
        let mut inv = Inventory::new();
        inv.set_overlay(self.store.overlay());
        // Facts are found without regard to case, by the name of the host, and for a host that
        // is connected by its address (not by an ssh alias) by that address as well: the
        // connection types and notes of 2.x were written by host name.
        let facts_of: HashMap<String, &BTreeMap<String, String>> = self
            .store
            .meta
            .iter()
            .map(|(name, facts)| (hosts::host_key(name), facts))
            .collect();
        let with_facts = |mut host: Host| {
            let by_address = !matches!(host.source, Source::SshConfig { .. });
            let found = facts_of.get(&hosts::host_key(&host.name)).or_else(|| {
                by_address
                    .then(|| facts_of.get(&hosts::host_key(&host.hostname)))
                    .flatten()
            });
            if let Some(facts) = found {
                for (k, v) in facts.iter() {
                    host.meta.insert(k.clone(), v.clone());
                }
            }
            host
        };
        let mut taken: HashSet<String> = HashSet::new();
        self.provided.clear();
        for stored in &self.store.hosts {
            if let Some(host) = stored.to_host() {
                taken.insert(host.name.to_lowercase());
                let _ = inv.add(with_facts(host));
            }
        }
        // The files in the order they were read; a manual host of the same name hides a host
        // of the configuration (the user typed it on purpose).
        let mut by_file: Vec<(String, Vec<Host>)> = Vec::new();
        self.shadowed = 0;
        for host in &self.ssh.hosts {
            if taken.contains(&host.name.to_lowercase()) {
                self.shadowed += 1;
                continue;
            }
            self.provided.insert(
                host.name.to_lowercase(),
                Labels {
                    tags: host.tags.clone(),
                    groups: host.groups.clone(),
                },
            );
            let Source::SshConfig { file, .. } = &host.source else {
                continue;
            };
            let host = with_facts(host.clone());
            match by_file.iter_mut().find(|(f, _)| f == file) {
                Some((_, hosts)) => hosts.push(host),
                None => by_file.push((file.clone(), vec![host])),
            }
        }
        for (file, hosts) in by_file {
            for key in inv.replace_source(&Source::SshConfig { file, line: 0 }, hosts) {
                self.notices.push(refused_text(&key));
            }
        }
        taken.extend(self.ssh.hosts.iter().map(|h| h.name.to_lowercase()));
        for (module, hosts) in &self.modules {
            let Ok(id) = ModuleId::parse(module) else {
                continue;
            };
            let (keep, shadowed): (Vec<Host>, Vec<Host>) = hosts
                .iter()
                .cloned()
                .map(&with_facts)
                .partition(|h| !taken.contains(&h.name.to_lowercase()));
            if !shadowed.is_empty() {
                self.notices.push(crate::i18n::fill(
                    crate::i18n::tr("{count} hosts of “{module}” were left out: a host of that name exists already."),
                    &[
                        ("count", &shadowed.len().to_string()),
                        ("module", &hosts::printable(module)),
                    ],
                ));
            }
            for key in inv.replace_source(&Source::Module(id), keep) {
                self.notices.push(refused_text(&key));
            }
        }
        self.labels.clear();
        // By address first: hosts that share one share it as a name too, and a tag of one of
        // them counts (the tag `live` must not be missed because another alias came first).
        for host in inv.iter() {
            let shared = self.labels.entry(host.hostname.to_lowercase()).or_default();
            shared.tags.extend(host.tags.iter().cloned());
            shared.groups.extend(host.groups.iter().cloned());
        }
        // A host's own name is its own labels, whatever another host has for that address.
        for host in inv.iter() {
            let own = Labels {
                tags: host.tags.clone(),
                groups: host.groups.clone(),
            };
            self.labels.insert(host.name.to_lowercase(), own);
        }
        self.inv = Arc::new(inv);
        self.lists = Arc::new(self.build_lists());
        if self.publish {
            self.publish_ports();
        }
    }

    /// Lets `hosts::command` pass the ports of the hosts of this inventory to ssh (`-p`); only
    /// the application's own inventory does, not the page that reads it again, and not tests.
    pub fn publishing(mut self) -> Self {
        self.publish = !cfg!(test);
        self.publish_ports();
        self
    }

    /// Hands the ports of the typed-in hosts and the modules' to `hosts::command`. The ports of
    /// the ssh configuration stay with ssh.
    pub fn publish_ports(&self) {
        let ports = self
            .inv
            .iter()
            .filter(|host| !matches!(host.source, Source::SshConfig { .. }))
            .filter_map(|host| Some((hosts::host_key(&row_name(host)), host.port?)))
            .collect();
        hosts::launch::set_ports(ports);
    }

    // ---- asking ----

    /// The tags and groups of a host, by the name it is known by (any case, `user@` and
    /// brackets as in `hosts::comparable_host`).
    pub fn labels_of(&self, host: &str) -> Option<&Labels> {
        self.labels.get(&hosts::comparable_host(host))
    }

    /// The names (and host names) of the hosts that carry the tag `live`, as `comparable_host`.
    pub fn live_names(&self) -> HashSet<String> {
        let mut names = HashSet::new();
        for host in self.inv.by_tag(LIVE_TAG) {
            names.insert(hosts::comparable_host(&host.name));
            names.insert(hosts::comparable_host(&host.hostname));
        }
        names
    }

    /// Whether the host carries the tag `live`.
    pub fn is_live_tagged(&self, host: &str) -> bool {
        self.labels_of(host)
            .is_some_and(|l| l.tags.contains(LIVE_TAG))
    }

    // ---- changing ----

    /// Writes the store; the inventory is made again first.
    fn commit(&mut self) -> Result<(), String> {
        self.rebuild();
        self.save()
    }

    /// Writes `inventory.json` (atomic, mode 600). A file with entries that were left out when it
    /// was read is copied to `inventory.json.bak` first. A file that could not be read is never
    /// overwritten.
    pub fn save(&mut self) -> Result<(), String> {
        if let Some(reason) = &self.error {
            return Err(reason.clone());
        }
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let text = store::serialize(&self.store)?;
        // Never write over what another process wrote since this inventory read the file: take
        // its version, drop the change that was not saved and say so (the user repeats it).
        // A file that cannot be read now is not ours to replace either.
        let unchanged = crate::config::read_bounded(&path, store::MAX_FILE_BYTES)
            .is_ok_and(|text| text.map(|text| fingerprint(&text)) == self.disk);
        if !unchanged {
            self.read_store();
            self.rebuild();
            return Err(crate::i18n::tr(
                "inventory.json was changed by another Patina process. Its version is loaded; your change was not saved. Please make it again.",
            )
            .to_owned());
        }
        // A file with entries that were left out is copied to `inventory.json.bak` first, also
        // when an earlier copy exists (it holds other entries than these).
        if self.dropped > 0 {
            let backup = path.with_extension("json.bak");
            let _ = std::fs::remove_file(&backup);
            std::fs::copy(&path, &backup).map_err(|e| e.to_string())?;
            self.backed_up = true;
        }
        crate::config::write_atomic(&path, |file| {
            std::io::Write::write_all(file, text.as_bytes())
        })
        .map_err(|e| hosts::write_error(&path, e))?;
        self.disk = Some(fingerprint(&text));
        self.stamp = stamp_of(&path);
        self.dropped = 0;
        Ok(())
    }

    fn manual_index(&self, name: &str) -> Option<usize> {
        self.store
            .hosts
            .iter()
            .position(|h| h.name.eq_ignore_ascii_case(name))
    }

    /// The name of the host that `name` stands for: the old shapes (the cockpit, the lists) call
    /// a typed-in or module host by its address, which may differ from its name. A name no host
    /// has stays as it is.
    fn name_of(&self, name: &str) -> String {
        let found = self
            .inv
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .or_else(|| {
                self.inv.iter().find(|h| {
                    !matches!(h.source, Source::SshConfig { .. })
                        && h.hostname.eq_ignore_ascii_case(name)
                })
            });
        found.map_or_else(|| name.to_owned(), |h| h.name.clone())
    }

    /// Whether a host of this name exists, whatever its source.
    pub fn knows(&self, name: &str) -> bool {
        self.inv.iter().any(|h| h.name.eq_ignore_ascii_case(name))
    }

    /// Adds a host of the user. The name must not belong to a host already.
    pub fn add_manual(&mut self, host: StoredHost) -> Result<(), String> {
        if host.to_host().is_none() {
            return Err(crate::i18n::tr("This is not a usable host.").to_owned());
        }
        if self.knows(&host.name) {
            return Err(crate::i18n::tr("A host with this name exists.").to_owned());
        }
        if self.store.hosts.len() >= store::MAX_HOSTS {
            return Err(crate::i18n::tr("There are too many hosts.").to_owned());
        }
        self.store.hosts.push(host);
        self.commit()
    }

    /// Replaces the manual host `name` (it may be renamed to a free name).
    pub fn update_manual(&mut self, name: &str, host: StoredHost) -> Result<(), String> {
        let Some(i) = self.manual_index(name) else {
            return Err(crate::i18n::tr("This host is not one you typed in.").to_owned());
        };
        if host.to_host().is_none() {
            return Err(crate::i18n::tr("This is not a usable host.").to_owned());
        }
        if !host.name.eq_ignore_ascii_case(name) && self.knows(&host.name) {
            return Err(crate::i18n::tr("A host with this name exists.").to_owned());
        }
        if host.name != name {
            if let Some(facts) = self.store.meta.remove(name) {
                self.store.meta.insert(host.name.clone(), facts);
            }
        }
        self.store.hosts[i] = host;
        self.commit()
    }

    /// Removes the manual host `name`, with the facts kept about it.
    pub fn remove_manual(&mut self, name: &str) -> Result<(), String> {
        let Some(i) = self.manual_index(name) else {
            return Ok(());
        };
        let removed = self.store.hosts.remove(i);
        self.store.meta.remove(&removed.name);
        self.commit()
    }

    /// Sets the tags and groups of any host by name: a manual host keeps them itself, any
    /// other host as labels added by hand (what the source itself gives is not stored). Invalid
    /// labels are refused.
    pub fn set_labels(
        &mut self,
        name: &str,
        tags: &BTreeSet<String>,
        groups: &BTreeSet<String>,
    ) -> Result<(), String> {
        let name = self.name_of(name);
        let name = name.as_str();
        let tags: BTreeSet<String> = tags.iter().map(|t| t.to_lowercase()).collect();
        if tags.iter().chain(groups).any(|l| !valid_label(l)) {
            return Err(crate::i18n::tr(
                "A tag or group has no spaces or commas and at most 64 characters.",
            )
            .to_owned());
        }
        if !self.knows(name) {
            return Err(crate::i18n::tr("This host is not known.").to_owned());
        }
        if let Some(i) = self.manual_index(name) {
            let host = &mut self.store.hosts[i];
            host.tags = tags;
            host.groups = groups.clone();
            host.listed &= !host.groups.is_empty();
        } else {
            let own = self
                .provided
                .get(&name.to_lowercase())
                .cloned()
                .unwrap_or_default();
            let entry = store::StoredLabels {
                tags: tags.difference(&own.tags).cloned().collect(),
                groups: groups.difference(&own.groups).cloned().collect(),
            };
            if entry.tags.is_empty() && entry.groups.is_empty() {
                self.store.labels.remove(name);
            } else {
                self.store.labels.insert(name.to_owned(), entry);
            }
        }
        self.commit()
    }

    /// Gives the host `name` the tags `tags`, keeping its groups. A host the inventory does not
    /// know yet (one from the history) becomes a typed-in host with these tags.
    pub fn set_tags(&mut self, name: &str, tags: &BTreeSet<String>) -> Result<(), String> {
        let name = self.name_of(name);
        let name = name.as_str();
        if !self.knows(name) {
            if tags.is_empty() {
                return Ok(());
            }
            self.add_manual(StoredHost {
                name: name.to_owned(),
                ..StoredHost::default()
            })?;
        }
        let groups = self
            .labels_of(name)
            .map(|l| l.groups.clone())
            .unwrap_or_default();
        self.set_labels(name, tags, &groups)
    }

    /// The tags of every host by `hosts::host_key` of its row name (the cockpit's view). The old
    /// shape knows a typed-in host by its address only: hosts that share one have their tags
    /// joined, so a tag such as `live` is never hidden by another name of the same machine.
    pub fn tag_map(&self) -> BTreeMap<String, Vec<String>> {
        self.by_row(|h| &h.tags)
    }

    /// The groups of every host, in the same way.
    pub fn group_map(&self) -> BTreeMap<String, Vec<String>> {
        self.by_row(|h| &h.groups)
    }

    fn by_row(&self, labels: impl Fn(&Host) -> &BTreeSet<String>) -> BTreeMap<String, Vec<String>> {
        let mut map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for host in self.inv.iter().filter(|h| !labels(h).is_empty()) {
            map.entry(hosts::host_key(&row_name(host)))
                .or_default()
                .extend(labels(host).iter().cloned());
        }
        map.into_iter()
            .map(|(key, set)| (key, set.into_iter().collect()))
            .collect()
    }

    fn set_fact(&mut self, name: &str, key: &str, value: Option<String>) {
        let facts = self.store.meta.entry(name.to_owned()).or_default();
        match value {
            Some(v) if facts.len() < MAX_FACTS || facts.contains_key(key) => {
                facts.insert(key.to_owned(), v);
            }
            Some(_) => {}
            None => {
                facts.remove(key);
            }
        }
        if facts.is_empty() {
            self.store.meta.remove(name);
        }
    }

    // ---- modules ----

    /// Sets the hosts a module provides (an empty list takes them away). Hosts that clash with
    /// a manual or ssh_config host are left out with a notice.
    #[cfg(test)]
    pub fn set_module(&mut self, module: &str, hosts: Vec<Host>) {
        if hosts.is_empty() {
            self.modules.remove(module);
        } else {
            self.modules.insert(module.to_owned(), hosts);
        }
        self.rebuild();
    }

    /// The hosts of a source that is not the inventory's own (a plugin, Teleport) as the picker
    /// loaded them, kept as the hosts of their module. Hosts the user must not take for the
    /// inventory's (history, serial consoles, paired devices) are not handed in.
    pub fn set_module_rows(&mut self, rows: &[hosts::Host]) {
        let mut by_module: BTreeMap<String, Vec<Host>> = BTreeMap::new();
        for row in rows {
            if let Some((module, host)) = module_host(row) {
                by_module.entry(module).or_default().push(host);
            }
        }
        let known: Vec<String> = self.modules.keys().cloned().collect();
        let changed = known.iter().any(|m| !by_module.contains_key(m))
            || by_module
                .iter()
                .any(|(m, h)| self.modules.get(m) != Some(h));
        if changed {
            self.modules = by_module;
            self.rebuild();
        }
    }

    /// The rows quick connect and the cockpit show: the inventory's hosts first (the ssh
    /// configuration unless `ssh` is off, the typed-in hosts unless `lists` is off), then the
    /// rows of the other sources (history, serial consoles, paired devices) of `loaded`, whose
    /// module rows enter the inventory on the way. The keys name the leading inventory rows.
    pub fn compose(
        &mut self,
        loaded: Vec<hosts::Host>,
        ssh: bool,
        lists: bool,
    ) -> (Vec<hosts::Host>, Vec<HostKey>) {
        self.set_module_rows(&loaded);
        let (mut rows, keys) = self.rows(ssh, lists);
        rows.extend(loaded.into_iter().filter(|r| module_host(r).is_none()));
        (rows, keys)
    }

    /// The inventory's hosts as rows, with their keys (see [`InventoryApp::compose`]).
    pub fn rows(&self, ssh: bool, lists: bool) -> (Vec<hosts::Host>, Vec<HostKey>) {
        let mut rows = Vec::new();
        let mut keys = Vec::new();
        for host in self.inv.iter() {
            let shown = match host.source {
                Source::SshConfig { .. } => ssh,
                Source::Manual => lists,
                Source::Module(_) => true,
            };
            if shown {
                rows.push(row(host));
                keys.push(host.key.clone());
            }
        }
        (rows, keys)
    }

    // ---- the old shapes: lists, notes, connections, info ----

    /// The groups as host lists.
    pub fn host_lists(&self) -> Arc<Vec<HostList>> {
        Arc::clone(&self.lists)
    }

    fn build_lists(&self) -> Vec<HostList> {
        let names: BTreeSet<&str> = self
            .inv
            .groups()
            .into_iter()
            .chain(self.store.groups.keys().map(String::as_str))
            .collect();
        let mut members: HashMap<&str, Vec<ListHost>> = HashMap::new();
        for host in self.inv.iter() {
            for group in &host.groups {
                members.entry(group.as_str()).or_default().push(ListHost {
                    host: row_name(host),
                    // The user of a host of the ssh configuration is left to ssh.
                    user: match host.source {
                        Source::SshConfig { .. } => None,
                        _ => host.user.clone(),
                    },
                });
            }
        }
        names
            .into_iter()
            .map(|name| {
                let meta = self.store.groups.get(name).cloned().unwrap_or_default();
                HostList {
                    name: name.to_owned(),
                    user: if meta.own_user {
                        ListUser::Own
                    } else {
                        meta.user.map_or(ListUser::Unset, ListUser::Other)
                    },
                    hosts: members.remove(name).unwrap_or_default(),
                    device_only: meta.device_only,
                }
            })
            .collect()
    }

    /// Saves a list as a group: its hosts join the group (a host that does not exist is made),
    /// those that left it are taken out. `original` is the name before a rename.
    /// `keep_mark`: a list it replaces keeps "only on this device".
    pub fn put_list(
        &mut self,
        list: HostList,
        original: Option<&str>,
        keep_mark: bool,
    ) -> Result<(), String> {
        self.put_list_inner(list, original, keep_mark)?;
        self.commit()
    }

    fn put_list_inner(
        &mut self,
        list: HostList,
        original: Option<&str>,
        keep_mark: bool,
    ) -> Result<(), String> {
        let list = list.normalized()?;
        if let Some(old) = original.filter(|old| *old != list.name) {
            self.drop_group(old);
        }
        let device_only = if keep_mark {
            self.store
                .groups
                .get(&list.name)
                .map_or(list.device_only, |g| g.device_only)
        } else {
            list.device_only
        };
        let group = StoredGroup {
            user: list.user.name().map(str::to_owned),
            own_user: list.user == ListUser::Own,
            device_only,
        };
        self.store.groups.insert(list.name.clone(), group);
        let mut wanted: HashSet<String> = HashSet::new();
        // The hosts that exist: those of other sources as of the last build, the typed-in ones
        // as they are in the store (a list may have made or removed some just now).
        let mut known: HashMap<String, String> = HashMap::new();
        let others = self
            .inv
            .iter()
            .filter(|h| h.source != Source::Manual)
            .map(|h| (h.name.clone(), h.hostname.clone(), h.source.clone()));
        let typed = self.store.hosts.iter().map(|h| {
            (
                h.name.clone(),
                h.hostname.clone().unwrap_or_default(),
                Source::Manual,
            )
        });
        let all: Vec<_> = others.chain(typed).collect();
        for (name, _, _) in &all {
            known.insert(name.to_lowercase(), name.clone());
        }
        // A list names its hosts by address (the old shape): the host of that address is the
        // one meant, not a second one (an ssh alias stands for what ssh makes of it).
        for (name, hostname, source) in &all {
            if !matches!(source, Source::SshConfig { .. }) && !hostname.is_empty() {
                known
                    .entry(hostname.to_lowercase())
                    .or_insert_with(|| name.clone());
            }
        }
        // An address that several hosts share stands for the one that is in the group already.
        let members: HashSet<String> = self
            .members_of(&list.name)
            .iter()
            .map(|n| n.to_lowercase())
            .collect();
        let member_at = |address: &str| {
            all.iter()
                .filter(|(_, hostname, source)| {
                    !matches!(source, Source::SshConfig { .. })
                        && hostname.eq_ignore_ascii_case(address)
                })
                .map(|(name, _, _)| name)
                .find(|name| members.contains(&name.to_lowercase()))
        };
        for entry in &list.hosts {
            let alias = alias_of(&entry.host);
            let lower = alias.to_lowercase();
            let name = match known.get(&lower) {
                Some(name) if name.to_lowercase() != lower => {
                    member_at(&lower).unwrap_or(name).clone()
                }
                Some(name) => name.clone(),
                None => {
                    if self.store.hosts.len() >= store::MAX_HOSTS {
                        return Err(crate::i18n::tr("There are too many hosts.").to_owned());
                    }
                    self.store.hosts.push(StoredHost {
                        name: alias.clone(),
                        hostname: (alias != entry.host).then(|| entry.host.clone()),
                        user: entry.user.clone(),
                        listed: true,
                        ..StoredHost::default()
                    });
                    known.insert(lower, alias.clone());
                    alias
                }
            };
            wanted.insert(name.to_lowercase());
            self.join_group(&name, &list.name, entry.user.as_deref());
        }
        // A list names a host by its address and keeps one entry for hosts that share it (a router
        // that forwards ports to several): the other hosts of a listed address stay in the group.
        let listed: HashSet<String> = list
            .hosts
            .iter()
            .map(|e| alias_of(&e.host).to_lowercase())
            .collect();
        let same_address = |name: &str| {
            all.iter().any(|(n, hostname, source)| {
                n.eq_ignore_ascii_case(name)
                    && !matches!(source, Source::SshConfig { .. })
                    && listed.contains(&hostname.to_lowercase())
            })
        };
        for name in self.members_of(&list.name) {
            if !wanted.contains(&name.to_lowercase()) && !same_address(&name) {
                self.leave_group(&name, &list.name);
            }
        }
        Ok(())
    }

    /// The names of the hosts the user put in a group (typed-in hosts and labels added by hand;
    /// a group a source itself gives cannot be left).
    fn members_of(&self, group: &str) -> Vec<String> {
        self.store
            .hosts
            .iter()
            .filter(|h| h.groups.contains(group))
            .map(|h| h.name.clone())
            .chain(
                self.store
                    .labels
                    .iter()
                    .filter(|(_, l)| l.groups.contains(group))
                    .map(|(name, _)| name.clone()),
            )
            .collect()
    }

    fn join_group(&mut self, name: &str, group: &str, user: Option<&str>) {
        if let Some(i) = self.manual_index(name) {
            let host = &mut self.store.hosts[i];
            host.groups.insert(group.to_owned());
            if let Some(user) = user {
                host.user = Some(user.to_owned());
            }
        } else {
            self.store
                .labels
                .entry(name.to_owned())
                .or_default()
                .groups
                .insert(group.to_owned());
        }
    }

    fn leave_group(&mut self, name: &str, group: &str) {
        if let Some(i) = self.manual_index(name) {
            let host = &mut self.store.hosts[i];
            host.groups.remove(group);
            let bare = host.listed
                && host.groups.is_empty()
                && host.tags.is_empty()
                && !self.store.meta.contains_key(&host.name);
            if bare {
                self.store.hosts.remove(i);
            }
        } else if let Some(labels) = self.store.labels.get_mut(name) {
            labels.groups.remove(group);
            if labels.tags.is_empty() && labels.groups.is_empty() {
                self.store.labels.remove(name);
            }
        }
    }

    fn drop_group(&mut self, group: &str) {
        for name in self.members_of(group) {
            self.leave_group(&name, group);
        }
        self.store.groups.remove(group);
    }

    /// Removes a group (its hosts stay, a host that only a list made goes).
    pub fn remove_list(&mut self, name: &str) -> Result<(), String> {
        self.drop_group(name);
        self.commit()
    }

    /// Makes the lists, notes and connection types of `file` the inventory's: lists that are not
    /// in it are removed. One save for all (the path-based `hosts::lists` functions use it).
    pub fn apply_hosts_file(
        &mut self,
        file: &crate::hosts::lists::HostsFile,
    ) -> Result<(), String> {
        let wanted: HashSet<&str> = file.lists.iter().map(|l| l.name.as_str()).collect();
        let stale: Vec<String> = self
            .store
            .groups
            .keys()
            .chain(self.store.hosts.iter().flat_map(|h| h.groups.iter()))
            .chain(self.store.labels.values().flat_map(|l| l.groups.iter()))
            .filter(|g| !wanted.contains(g.as_str()))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        for group in stale {
            self.drop_group(&group);
        }
        for list in &file.lists {
            self.put_list_inner(list.clone(), None, false)?;
        }
        self.replace_notes(file.notes.clone());
        self.replace_connections(file.connections.clone());
        for detail in crate::hosts::lists::clean_details(file.details.clone()) {
            let found = self.store.hosts.iter_mut().find(|h| {
                h.hostname
                    .as_deref()
                    .unwrap_or(&h.name)
                    .eq_ignore_ascii_case(&detail.host)
            });
            if let Some(host) = found {
                host.port = detail.port_number();
                if detail.user.is_some() {
                    host.user = detail.user.clone();
                }
                host.tags = detail.tags.iter().map(|tag| tag.to_lowercase()).collect();
            }
        }
        self.commit()
    }

    /// What the typed-in hosts that lists name have besides their groups: the port, the user,
    /// tags (the old shape names a host by its address, as the lists and notes do).
    pub fn details(&self) -> Vec<crate::hosts::lists::HostDetail> {
        let details = self
            .store
            .hosts
            .iter()
            .filter(|h| !h.groups.is_empty())
            .map(|h| crate::hosts::lists::HostDetail {
                host: h.hostname.clone().unwrap_or_else(|| h.name.clone()),
                port: h.port.map(i64::from),
                user: h.user.clone(),
                tags: h.tags.iter().cloned().collect(),
            })
            .collect();
        crate::hosts::lists::clean_details(details)
    }

    pub fn notes(&self) -> Vec<HostNote> {
        self.store
            .meta
            .iter()
            .filter_map(|(host, facts)| {
                Some(HostNote {
                    host: host.clone(),
                    text: facts.get(NOTE)?.clone(),
                })
            })
            .collect()
    }

    /// Replaces all notes.
    pub fn set_notes(&mut self, notes: Vec<HostNote>) -> Result<(), String> {
        self.replace_notes(notes);
        self.commit()
    }

    fn replace_notes(&mut self, notes: Vec<HostNote>) {
        let names: Vec<String> = self.store.meta.keys().cloned().collect();
        for name in names {
            self.set_fact(&name, NOTE, None);
        }
        for note in crate::hosts::lists::clean_notes(notes) {
            if hosts::validate_host(&note.host) {
                self.set_fact(&note.host, NOTE, Some(note.text));
            }
        }
    }

    pub fn connections(&self) -> Vec<HostConnection> {
        self.store
            .meta
            .iter()
            .filter_map(|(host, facts)| {
                let connect = Connect::from_id(facts.get(CONNECT)?)?;
                Some(HostConnection::new(
                    host,
                    connect,
                    facts.get(SERIAL).map(String::as_str),
                ))
            })
            .collect()
    }

    /// Replaces all connection types.
    pub fn set_connections(&mut self, entries: Vec<HostConnection>) -> Result<(), String> {
        self.replace_connections(entries);
        self.commit()
    }

    fn replace_connections(&mut self, entries: Vec<HostConnection>) {
        let names: Vec<String> = self.store.meta.keys().cloned().collect();
        for name in names {
            self.set_fact(&name, CONNECT, None);
            self.set_fact(&name, SERIAL, None);
        }
        for entry in crate::hosts::lists::clean_connections(entries) {
            let (Some(connect), true) = (entry.connect(), hosts::validate_host(&entry.host)) else {
                continue;
            };
            self.set_fact(&entry.host, CONNECT, Some(connect.id()));
            self.set_fact(&entry.host, SERIAL, entry.serial.clone());
        }
    }

    /// The host info entries the store holds that Patina can use, and how many it cannot.
    pub fn info(&self) -> (Vec<Entry>, usize) {
        let mut dropped = 0;
        let entries = self
            .store
            .info
            .iter()
            .filter_map(|stored| {
                let entry = entry_of(stored);
                dropped += usize::from(entry.is_none());
                entry
            })
            .collect();
        (entries, dropped)
    }

    pub fn set_info(&mut self, entries: &[Entry]) -> Result<(), String> {
        self.store.info = entries
            .iter()
            .take(store::MAX_INFO)
            .map(stored_of)
            .collect();
        self.commit()
    }
}

/// Tells two texts of the file apart (not a security measure).
fn fingerprint(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn stamp_of(path: &std::path::Path) -> Stamp {
    inventory_import::stamp(path)
}

fn count_of(count: usize, one: &'static str, many: &'static str) -> String {
    crate::i18n::count_text(count, one, many)
}

fn refused_text(key: &HostKey) -> String {
    crate::i18n::fill(
        crate::i18n::tr("The host “{key}” was not taken into the inventory: its key is taken or it is not valid."),
        &[("key", &hosts::printable(&key.0))],
    )
}

/// The name a host is connected by in the old shapes: its host name for a host of the user or a
/// module, the alias for one of the ssh configuration (ssh knows what it stands for).
pub fn row_name(host: &Host) -> String {
    match host.source {
        Source::SshConfig { .. } => host.name.clone(),
        _ => host.hostname.clone(),
    }
}

/// An alias for a host name that is no alias itself (an IPv6 address): `fe80::1` is `fe80--1`.
fn alias_of(host: &str) -> String {
    let inner = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if valid_name(inner) {
        return inner.to_owned();
    }
    inner
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(60)
        .collect()
}

/// A host of the inventory as quick connect and the cockpit show it (the old row).
pub fn row(host: &Host) -> hosts::Host {
    let connect = host
        .meta
        .get(CONNECT)
        .and_then(|id| Connect::from_id(id))
        .unwrap_or_default();
    let source = match &host.source {
        Source::SshConfig { .. } => SourceId::SshConfig,
        Source::Manual => match host.groups.iter().next() {
            Some(group) => SourceId::List(group.clone()),
            None => SourceId::Other {
                id: "manual".to_owned(),
                label: crate::i18n::tr("Hosts").to_owned(),
            },
        },
        Source::Module(module) => match host.meta.get(SRC).map(String::as_str) {
            Some(hosts::SOURCE_TELEPORT) => SourceId::Teleport,
            Some(id) => SourceId::Other {
                id: id.to_owned(),
                label: host
                    .meta
                    .get(SRC_LABEL)
                    .cloned()
                    .unwrap_or_else(|| module.to_string()),
            },
            None => SourceId::Other {
                id: module.to_string(),
                label: module.to_string(),
            },
        },
    };
    // The port travels with the row: two hosts of one address on different ports (a router
    // that forwards them) stay apart, and a check probes the port ssh will use. One from the
    // ssh configuration keeps its port in the file, where ssh reads it.
    let connect = match (connect, host.port, &host.source) {
        (Connect::Ssh, Some(port), Source::Manual | Source::Module(_))
            if port != hosts::SSH_PORT =>
        {
            Connect::SshPort(port)
        }
        _ => connect,
    };
    hosts::Host {
        name: row_name(host),
        user: host.user.clone(),
        source,
        connect,
    }
}

/// The module and the inventory host of a row a module loaded (a plugin or Teleport); `None`
/// for the rows that are not the inventory's (history, serial consoles, paired devices, typed).
pub fn module_host(row: &hosts::Host) -> Option<(String, Host)> {
    let (module, id, label) = match &row.source {
        SourceId::Teleport => (
            "teleport".to_owned(),
            hosts::SOURCE_TELEPORT.to_owned(),
            "Teleport".to_owned(),
        ),
        SourceId::Other { id, label } if id.starts_with("plugin:") => (
            id.replacen(':', ".", 1)
                .chars()
                .map(|c| {
                    let c = c.to_ascii_lowercase();
                    if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect(),
            id.clone(),
            label.clone(),
        ),
        _ => return None,
    };
    let name = alias_of(&row.name);
    if name.is_empty() {
        return None;
    }
    let mut host = Host {
        key: HostKey(format!("{module}.{}", name.to_lowercase())),
        name,
        hostname: row.name.clone(),
        user: row.user.clone(),
        port: None,
        tags: BTreeSet::new(),
        groups: BTreeSet::new(),
        source: Source::Module(ModuleId(module.clone())),
        meta: BTreeMap::new(),
    };
    host.meta.insert(SRC.to_owned(), id);
    if label.len() <= 200 && !label.chars().any(char::is_control) {
        host.meta.insert(SRC_LABEL.to_owned(), label);
    }
    if row.connect != Connect::Ssh {
        host.meta.insert(CONNECT.to_owned(), row.connect.id());
    }
    host.validate().ok()?;
    Some((module, host))
}

fn entry_of(stored: &StoredInfo) -> Option<Entry> {
    let level = match stored.level.as_str() {
        "warning" => Level::Warning,
        _ => Level::Info,
    };
    let mut links = Vec::new();
    for raw in &stored.links {
        links.push(Link::parse(raw)?);
    }
    let entry = Entry {
        name: stored.name.clone(),
        scope: Scope {
            hosts: stored.hosts.clone(),
            host_lists: stored.groups.clone(),
            ..Scope::default()
        },
        level,
        text: stored.text.clone(),
        links,
    };
    entry.usable().then_some(entry)
}

fn stored_of(entry: &Entry) -> StoredInfo {
    StoredInfo {
        name: entry.name.clone(),
        hosts: entry.scope.hosts.clone(),
        groups: entry.scope.host_lists.clone(),
        level: if entry.level == Level::Info {
            String::new()
        } else {
            entry.level.key().to_owned()
        },
        text: entry.text.clone(),
        links: entry.links.iter().map(Link::raw).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn manual(name: &str) -> StoredHost {
        StoredHost {
            name: name.to_owned(),
            ..StoredHost::default()
        }
    }

    fn tags(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    fn names(app: &InventoryApp) -> Vec<String> {
        app.inventory().iter().map(|h| h.name.clone()).collect()
    }

    fn with_files() -> (TempDir, Roots, PathBuf) {
        let dir = TempDir::new();
        let home = dir.0.join("home");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        let roots = Roots {
            home,
            system: dir.0.join("etc-ssh"),
        };
        let path = dir.0.join("cfg").join(store::FILE);
        (dir, roots, path)
    }

    fn module_row(plugin: &str, name: &str) -> hosts::Host {
        hosts::Host {
            name: name.to_owned(),
            user: Some("ops".to_owned()),
            source: SourceId::Other {
                id: format!("plugin:{plugin}"),
                label: "CMDB".to_owned(),
            },
            connect: Connect::Ssh,
        }
    }

    #[test]
    fn two_hosts_of_one_address_keep_their_own_ports_in_their_rows() {
        let mut app = InventoryApp::open(None, None);
        for (name, port) in [("nas", 2201), ("pi", 2202)] {
            app.add_manual(StoredHost {
                name: name.to_owned(),
                hostname: Some("home.example.org".to_owned()),
                port: Some(port),
                ..StoredHost::default()
            })
            .unwrap();
        }
        app.add_manual(StoredHost {
            name: "plain".to_owned(),
            port: Some(22),
            ..StoredHost::default()
        })
        .unwrap();
        let (rows, _) = app.rows(true, true);
        let ports: Vec<_> = rows.iter().map(|r| r.connect).collect();
        assert_eq!(
            ports,
            [Connect::SshPort(2201), Connect::SshPort(2202), Connect::Ssh]
        );
        // What ssh is started with, and where a connection check looks.
        for (row, port) in rows.iter().zip(["2201", "2202"]) {
            let (_, args) = hosts::command(row, None).unwrap();
            assert_eq!(args[..2], ["-p", port]);
            assert_eq!(args.iter().filter(|a| *a == "-p").count(), 1, "{args:?}");
        }
        assert_eq!(crate::cockpit::target(&rows[1], None).unwrap().port, 2202);
    }

    #[test]
    fn manual_hosts_and_labels_survive_a_restart_and_a_re_import() {
        let (_dir, roots, path) = with_files();
        std::fs::write(
            roots.config(),
            "# patina: tags web group frontend\nHost web01\n  HostName 10.0.0.1\nHost db01\n",
        )
        .unwrap();
        let mut app = InventoryApp::open(Some(path.clone()), Some(roots.clone()));
        assert_eq!(names(&app), ["web01", "db01"]);
        app.add_manual(manual("nas")).unwrap();
        app.set_labels("db01", &tags(&["prod"]), &tags(&["data"]))
            .unwrap();
        app.set_labels("nas", &tags(&["backup"]), &tags(&[]))
            .unwrap();
        // The comment's tags are the source's: they come back whatever is stored.
        app.set_labels("web01", &tags(&["web", "edge"]), &tags(&["frontend"]))
            .unwrap();
        // The ssh configuration changes: a host goes, one is added; the labels stay.
        std::fs::write(roots.config(), "Host db01\nHost new01\n").unwrap();
        app.rescan_ssh();
        assert_eq!(names(&app), ["nas", "db01", "new01"]);
        assert_eq!(app.inventory().by_tag("prod")[0].name, "db01");
        let again = InventoryApp::open(Some(path), Some(roots));
        assert_eq!(again.inventory().by_tag("backup")[0].name, "nas");
        assert_eq!(again.inventory().by_group("data")[0].name, "db01");
        assert_eq!(again.inventory().by_tag("edge").len(), 0, "web01 is gone");
    }

    #[test]
    fn the_file_is_private_and_written_atomically() {
        let (_dir, _roots, path) = with_files();
        let mut app = InventoryApp::open(Some(path.clone()), None);
        app.add_manual(manual("a")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(!app.refresh(), "our own write is not a change");
        std::fs::write(&path, r#"{"version": 1, "hosts": [{"name": "edited"}]}"#).unwrap();
        // The modification time can be the same second: the length differs.
        assert!(app.refresh());
        assert_eq!(names(&app), ["edited"]);
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let (_dir, _roots, path) = with_files();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "hosts = [oops").unwrap();
        let mut app = InventoryApp::open(Some(path.clone()), None);
        assert!(app.store_error().is_some());
        assert!(!app.take_notices().is_empty());
        assert!(app.add_manual(manual("a")).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hosts = [oops");
    }

    #[test]
    fn entries_left_out_are_counted_and_the_file_is_backed_up_before_a_rewrite() {
        let (_dir, _roots, path) = with_files();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original =
            r#"{"version": 1, "hosts": [{"name": "-oProxyCommand=x"}, {"name": "good"}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut app = InventoryApp::open(Some(path.clone()), None);
        assert_eq!(names(&app), ["good"]);
        assert_eq!(app.take_notices().len(), 1);
        app.add_manual(manual("more")).unwrap();
        assert_eq!(
            std::fs::read_to_string(path.with_extension("json.bak")).unwrap(),
            original
        );
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("ProxyCommand"));
    }

    #[test]
    fn a_second_drop_of_entries_renews_the_backup_too() {
        let (_dir, _roots, path) = with_files();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let first = r#"{"version": 1, "hosts": [{"name": "-oA=x"}, {"name": "good"}]}"#;
        std::fs::write(&path, first).unwrap();
        let mut app = InventoryApp::open(Some(path.clone()), None);
        app.add_manual(manual("one")).unwrap();
        let second = r#"{"version": 1, "hosts": [{"name": "-oB=y"}, {"name": "good"}]}"#;
        std::fs::write(&path, second).unwrap();
        let mut again = InventoryApp::open(Some(path.clone()), None);
        again.add_manual(manual("two")).unwrap();
        let backup = std::fs::read_to_string(path.with_extension("json.bak")).unwrap();
        assert_eq!(backup, second, "the entries of the second file are kept");
    }

    #[test]
    fn a_save_never_overwrites_what_another_process_wrote() {
        let (_dir, _roots, path) = with_files();
        let mut ours = InventoryApp::open(Some(path.clone()), None);
        ours.add_manual(manual("first")).unwrap();
        // Another Patina process opens the file and adds a host.
        let mut theirs = InventoryApp::open(Some(path.clone()), None);
        theirs.add_manual(manual("theirs")).unwrap();
        // Ours still holds the old version: the save is refused, their version is loaded.
        let err = ours.add_manual(manual("mine")).unwrap_err();
        assert!(err.contains("another Patina process"), "{err}");
        assert_eq!(names(&ours), ["first", "theirs"]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("theirs") && !text.contains("mine"));
        // The change made again goes through.
        ours.add_manual(manual("mine")).unwrap();
        assert_eq!(names(&ours), ["first", "theirs", "mine"]);
        // A file that turned unreadable is not replaced either.
        std::fs::write(&path, "not json").unwrap();
        assert!(ours.add_manual(manual("late")).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
    }

    #[test]
    fn the_groups_of_the_ssh_configuration_are_in_the_lists_the_dialogs_show() {
        let (_dir, roots, path) = with_files();
        std::fs::write(
            roots.config(),
            "# patina: group edge\nHost web01\n  HostName 10.0.0.1\nHost db01\n",
        )
        .unwrap();
        let shown = crate::inventory_lists::load_with(&path, Some(roots.clone())).unwrap();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].name, "edge");
        assert_eq!(shown[0].hosts[0].host, "web01");
        // What an export reads is what the file holds: no list of the ssh configuration.
        assert!(crate::inventory_lists::load_file(&path)
            .unwrap()
            .lists
            .is_empty());
        // A list that names an ssh host does not make a typed-in host of that name.
        let mut app = InventoryApp::open(Some(path.clone()), Some(roots));
        let mut list = app.host_lists()[0].clone();
        list.hosts.push(crate::hosts::lists::ListHost {
            host: "db01".to_owned(),
            user: None,
        });
        app.put_list(list, None, false).unwrap();
        assert_eq!(
            app.inventory().iter().filter(|h| h.name == "db01").count(),
            1
        );
        assert!(app.inventory().iter().all(|h| h.source != Source::Manual));
    }

    #[test]
    fn the_cockpit_maps_of_two_names_for_one_address_keep_every_tag_of_that_address() {
        let mut app = InventoryApp::open(None, None);
        for (name, tag) in [("a", "live"), ("b", "test")] {
            let mut host = manual(name);
            host.hostname = Some("10.0.0.9".to_owned());
            host.tags = tags(&[tag]);
            app.add_manual(host).unwrap();
        }
        // The old shape knows the machine by its address only: a tag of one name counts for
        // both (`live` is never hidden), and the order of the hosts does not decide.
        assert_eq!(app.tag_map()["10.0.0.9"], ["live", "test"]);
    }

    #[test]
    fn hostile_names_are_refused() {
        let mut app = InventoryApp::open(None, None);
        for bad in ["-oProxyCommand=x", "a b", "a;b", "$(x)", "", "a@b", "'x'"] {
            assert!(app.add_manual(manual(bad)).is_err(), "{bad}");
        }
        let mut with_user = manual("ok");
        with_user.user = Some("-l".into());
        assert!(app.add_manual(with_user).is_err());
        assert!(app.add_manual(manual("fine")).is_ok());
        assert!(
            app.add_manual(manual("FINE")).is_err(),
            "names are unique ignoring case"
        );
    }

    #[test]
    fn a_module_cannot_replace_a_manual_or_ssh_host() {
        let (_dir, roots, path) = with_files();
        std::fs::write(roots.config(), "Host web01\n").unwrap();
        let mut app = InventoryApp::open(Some(path), Some(roots));
        app.add_manual(manual("nas")).unwrap();
        let rows = [
            module_row("cmdb", "web01"),
            module_row("cmdb", "NAS"),
            module_row("cmdb", "fresh"),
            // The key of a manual host, tried by a module.
            module_row("cmdb", "manual.nas"),
        ];
        app.take_notices();
        app.set_module_rows(&rows);
        let kinds: Vec<(String, bool)> = app
            .inventory()
            .iter()
            .map(|h| (h.name.clone(), matches!(h.source, Source::Module(_))))
            .collect();
        assert_eq!(
            kinds,
            [
                ("nas".to_owned(), false),
                ("web01".to_owned(), false),
                ("fresh".to_owned(), true),
                ("manual.nas".to_owned(), true),
            ]
        );
        assert!(
            app.inventory()
                .get(&HostKey("manual.nas".into()))
                .unwrap()
                .source
                == Source::Manual
        );
        let notices = app.take_notices();
        assert!(
            notices.iter().any(|n| n.contains("plugin.cmdb")),
            "{notices:?}"
        );
        // The module's rows come back as they were loaded (extras are keyed by them).
        let fresh = app.inventory().by_name("fresh").unwrap();
        assert_eq!(row(fresh), rows[2]);
        // A module that stops providing hosts takes them along.
        app.set_module_rows(&[]);
        assert!(app.inventory().by_name("fresh").is_none());
    }

    #[test]
    fn lists_are_groups_and_come_back_as_lists() {
        let mut app = InventoryApp::open(None, None);
        app.add_manual(manual("existing")).unwrap();
        let list = HostList {
            name: "dns-live".into(),
            user: ListUser::Other("root".into()),
            hosts: vec![
                ListHost::from_entry("ns1"),
                ListHost::from_entry("admin@ns2"),
                ListHost::from_entry("existing"),
                ListHost::from_entry("fe80::1"),
            ],
            device_only: true,
        };
        app.put_list(list.clone(), None, false).unwrap();
        assert_eq!(app.inventory().by_group("dns-live").len(), 4);
        let got = app.host_lists();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "dns-live");
        assert_eq!(got[0].user, ListUser::Other("root".into()));
        assert!(got[0].device_only);
        let members: BTreeSet<String> = got[0].hosts.iter().map(ListHost::entry).collect();
        assert_eq!(
            members,
            ["admin@ns2", "existing", "fe80::1", "ns1"]
                .map(String::from)
                .into()
        );
        // Dropping a host from the list takes a host only the list made; `existing` stays.
        let mut smaller = list;
        smaller.hosts = vec![ListHost::from_entry("ns1")];
        app.put_list(smaller, Some("dns-live"), true).unwrap();
        assert_eq!(names(&app), ["existing", "ns1"]);
        assert!(app.host_lists()[0].device_only, "the mark is kept");
        // Renaming moves the group; removing it leaves the typed host.
        let mut renamed = app.host_lists()[0].clone();
        renamed.name = "dns".into();
        app.put_list(renamed, Some("dns-live"), true).unwrap();
        assert_eq!(
            app.host_lists()
                .iter()
                .map(|l| l.name.as_str())
                .collect::<Vec<_>>(),
            ["dns"]
        );
        app.remove_list("dns").unwrap();
        assert!(app.host_lists().is_empty());
        assert_eq!(names(&app), ["existing"]);
    }

    #[test]
    fn notes_and_connection_types_follow_the_host_name() {
        let mut app = InventoryApp::open(None, None);
        app.set_notes(vec![HostNote {
            host: "sw01".into(),
            text: "core switch".into(),
        }])
        .unwrap();
        app.set_connections(vec![HostConnection::new(
            "sw01",
            Connect::Telnet(2001),
            None,
        )])
        .unwrap();
        assert_eq!(app.notes()[0].text, "core switch");
        assert_eq!(app.connections()[0].connect(), Some(Connect::Telnet(2001)));
        // Notes replace each other, connections stay.
        app.set_notes(Vec::new()).unwrap();
        assert!(app.notes().is_empty());
        assert_eq!(app.connections().len(), 1);
        // A host carries its facts into the picker row.
        app.add_manual(manual("sw01")).unwrap();
        let host = app.inventory().by_name("sw01").unwrap();
        assert_eq!(row(host).connect, Connect::Telnet(2001));
    }

    #[test]
    fn connection_types_find_their_host_without_regard_to_case_and_by_address() {
        let mut app = InventoryApp::open(None, None);
        app.add_manual(manual("sw01")).unwrap();
        app.add_manual(StoredHost {
            name: "console".into(),
            hostname: Some("cons.example.org".into()),
            ..StoredHost::default()
        })
        .unwrap();
        app.set_connections(vec![
            HostConnection::new("SW01", Connect::Telnet(2001), None),
            HostConnection::new("Cons.Example.org", Connect::Mosh, None),
        ])
        .unwrap();
        let (rows, _) = app.rows(true, true);
        let connect = |name: &str| rows.iter().find(|r| r.name == name).unwrap().connect;
        assert_eq!(connect("sw01"), Connect::Telnet(2001));
        assert_eq!(connect("cons.example.org"), Connect::Mosh);
    }

    #[test]
    fn saving_a_list_unchanged_keeps_a_host_whose_address_differs_from_its_name() {
        let mut app = InventoryApp::open(None, None);
        let mut nas = StoredHost {
            name: "nas".into(),
            hostname: Some("10.0.0.5".into()),
            port: Some(2222),
            ..StoredHost::default()
        };
        nas.groups.insert("home".into());
        app.add_manual(nas).unwrap();
        let list = app
            .host_lists()
            .iter()
            .find(|l| l.name == "home")
            .cloned()
            .unwrap();
        assert_eq!(list.hosts[0].host, "10.0.0.5");
        app.put_list(list, Some("home"), false).unwrap();
        assert_eq!(names(&app), ["nas"], "no second host for the same address");
        let host = app.inventory().by_name("nas").unwrap();
        assert!(host.groups.contains("home") && host.port == Some(2222));
    }

    #[test]
    fn a_shared_address_in_a_list_stands_for_the_host_in_the_group() {
        let mut app = InventoryApp::open(None, None);
        for name in ["web", "web2"] {
            let mut host = StoredHost {
                name: name.to_owned(),
                hostname: Some("10.0.0.1".to_owned()),
                ..StoredHost::default()
            };
            if name == "web2" {
                host.groups.insert("home".into());
            }
            app.add_manual(host).unwrap();
        }
        let list = app
            .host_lists()
            .iter()
            .find(|l| l.name == "home")
            .cloned()
            .unwrap();
        app.put_list(list, Some("home"), false).unwrap();
        assert!(!app
            .inventory()
            .by_name("web")
            .unwrap()
            .groups
            .contains("home"));
        assert!(app
            .inventory()
            .by_name("web2")
            .unwrap()
            .groups
            .contains("home"));
    }

    #[test]
    fn saving_a_list_unchanged_keeps_every_host_of_a_shared_address() {
        let mut app = InventoryApp::open(None, None);
        for (name, port) in [("nas", 2201), ("pi", 2202)] {
            let mut host = StoredHost {
                name: name.to_owned(),
                hostname: Some("home.example.org".to_owned()),
                port: Some(port),
                ..StoredHost::default()
            };
            host.groups.insert("home".into());
            app.add_manual(host).unwrap();
        }
        let list = app
            .host_lists()
            .iter()
            .find(|l| l.name == "home")
            .cloned()
            .unwrap();
        app.put_list(list, Some("home"), false).unwrap();
        assert_eq!(names(&app), ["nas", "pi"]);
        for name in ["nas", "pi"] {
            let host = app.inventory().by_name(name).unwrap();
            assert!(host.groups.contains("home"), "{name} left the group");
        }
    }

    #[test]
    fn tagging_a_host_by_its_address_tags_the_host() {
        let mut app = InventoryApp::open(None, None);
        app.add_manual(StoredHost {
            name: "nas".into(),
            hostname: Some("10.0.0.5".into()),
            ..StoredHost::default()
        })
        .unwrap();
        app.set_tags("10.0.0.5", &tags(&["prod"])).unwrap();
        assert_eq!(names(&app), ["nas"], "no second host for the same address");
        assert!(app
            .inventory()
            .by_name("nas")
            .unwrap()
            .tags
            .contains("prod"));
        // A name nobody has still makes a host (one from the history).
        app.set_tags("later.example.org", &tags(&["x"])).unwrap();
        assert_eq!(names(&app), ["nas", "later.example.org"]);
    }

    #[test]
    fn a_live_tag_counts_for_every_name_of_the_address() {
        let mut app = InventoryApp::open(None, None);
        for (name, tag) in [("a", "test"), ("b", "live")] {
            let mut host = StoredHost {
                name: name.into(),
                hostname: Some("db.example.org".into()),
                ..StoredHost::default()
            };
            host.tags.insert(tag.into());
            app.add_manual(host).unwrap();
        }
        assert!(app.is_live_tagged("db.example.org"), "by the address");
        assert!(app.is_live_tagged("b"));
        assert!(!app.is_live_tagged("a"), "an alias keeps its own tags");
    }

    #[test]
    fn notes_and_connection_types_of_an_ipv6_host_are_kept() {
        let mut app = InventoryApp::open(None, None);
        app.set_notes(vec![HostNote {
            host: "fe80::1".into(),
            text: "core switch".into(),
        }])
        .unwrap();
        app.set_connections(vec![HostConnection::new(
            "[fe80::2]",
            Connect::Telnet(2323),
            None,
        )])
        .unwrap();
        assert_eq!(app.notes().len(), 1);
        assert_eq!(app.connections().len(), 1);
        // They survive the file.
        let text = store::serialize(&app.store).unwrap();
        let (again, dropped) = store::parse(&text).unwrap();
        assert_eq!(dropped, 0);
        assert_eq!(again, app.store);
    }

    #[test]
    fn info_entries_round_trip_and_unusable_ones_are_counted() {
        let mut app = InventoryApp::open(None, None);
        let entry = Entry {
            name: "Web".into(),
            scope: Scope {
                hosts: vec!["web-*".into()],
                host_lists: vec!["prod".into()],
                ..Scope::default()
            },
            level: Level::Warning,
            text: "Ask #ops first".into(),
            links: vec![Link::parse("Wiki https://wiki.example.org/web").unwrap()],
        };
        app.set_info(std::slice::from_ref(&entry)).unwrap();
        assert_eq!(app.info(), (vec![entry], 0));
        app.store.info.push(StoredInfo {
            name: "bad".into(),
            links: vec!["javascript:alert(1)".into()],
            ..StoredInfo::default()
        });
        assert_eq!(app.info().1, 1);
    }

    #[test]
    fn the_inventory_selects_by_pattern_tag_and_group() {
        let mut app = InventoryApp::open(None, None);
        for (name, tag, group) in [
            ("web1", "prod", "front"),
            ("web2", "test", "front"),
            ("db1", "prod", "data"),
        ] {
            let mut h = manual(name);
            h.tags.insert(tag.into());
            h.groups.insert(group.into());
            app.add_manual(h).unwrap();
        }
        let names =
            |hosts: Vec<&Host>| -> Vec<String> { hosts.iter().map(|h| h.name.clone()).collect() };
        assert_eq!(names(app.inventory().matching("web*")), ["web1", "web2"]);
        assert_eq!(names(app.inventory().by_tag("prod")), ["web1", "db1"]);
        assert_eq!(names(app.inventory().by_group("FRONT")), ["web1", "web2"]);
        assert!(app.labels_of("WEB1").unwrap().tags.contains("prod"));
        assert!(!app.is_live_tagged("web1"));
        app.set_labels("web1", &tags(&["live"]), &tags(&[]))
            .unwrap();
        assert!(app.is_live_tagged("root@Web1."));
    }

    #[test]
    fn ten_thousand_hosts_are_searched_at_once() {
        let mut app = InventoryApp::open(None, None);
        let hosts: Vec<Host> = (0..10_000)
            .map(|i| {
                let mut h = Host::manual(&format!("srv{i:05}"), &format!("srv{i:05}.example.org"));
                h.key = HostKey(format!("bulk.srv{i:05}"));
                h.source = Source::Module(ModuleId("bulk".into()));
                h.tags.insert(if i % 100 == 0 {
                    "edge".into()
                } else {
                    "node".into()
                });
                h
            })
            .collect();
        app.set_module("bulk", hosts);
        let started = std::time::Instant::now();
        for query in ["srv09999", "edge", "e5", "srv 77 node", "zzzz"] {
            let found = app.inventory().find(query);
            assert!(found.len() <= patina_inventory::MAX_FIND);
        }
        assert_eq!(app.inventory().find("srv09999")[0].name, "srv09999");
        assert_eq!(app.inventory().by_tag("edge").len(), 100);
        // 10k hosts, six searches: far below a second even in a debug build on a busy machine.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn compose_keeps_module_rows_that_do_not_shadow_and_names_the_others() {
        let mut app = InventoryApp::open(None, None);
        app.add_manual(StoredHost {
            name: "nas".into(),
            ..StoredHost::default()
        })
        .unwrap();
        let plugin = |name: &str| hosts::Host {
            name: name.into(),
            user: None,
            source: SourceId::Other {
                id: "plugin:cams".into(),
                label: "Cameras".into(),
            },
            connect: Connect::Ssh,
        };
        let history = hosts::Host {
            name: "old".into(),
            user: None,
            source: SourceId::History,
            connect: Connect::Ssh,
        };
        let (rows, keys) = app.compose(vec![plugin("cam1"), plugin("nas"), history], true, true);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["nas", "cam1", "old"], "{names:?}");
        assert_eq!(keys.len(), 2);
        // The typed-in host stays the user's; the plugin's row of that name was refused.
        let nas = rows.iter().find(|r| r.name == "nas").unwrap();
        assert!(!matches!(nas.source, SourceId::Other { ref id, .. } if id == "plugin:cams"));
        assert!(!app.take_notices().is_empty());
        // The ssh and list flags hide their hosts.
        let (rows, _) = app.compose(Vec::new(), true, false);
        assert!(rows.is_empty());
    }
}
