// SPDX-License-Identifier: GPL-3.0-or-later
//! Team libraries in the application: the libraries the user set up, the git jobs, the review
//! of what a fetch brings, the publish, and applying it all to Patina's own snippets, rules,
//! host lists, runbooks, plugin stores and host info. Git, the compare and the apply run off the window's
//! thread, one job at a time ([`State::busy`]); only the snippets and rules are taken over on
//! it, and only when they did not change while the job ran.
//!
//! Nothing happens without a click: "Fetch" fetches and shows what would change (added,
//! changed, removed per item, and the conflicts with the user's own edits); only "Apply"
//! changes anything here, and only once every conflict has a choice. "Publish" fetches first:
//! when the library moved on, the user sees and applies that first; then the list of what
//! would be sent, each line can be left out, and only "Publish" commits and pushes (never with
//! force: a push the library refuses fetches again and shows why). A library may fetch when
//! Patina starts (off by default): that fetch only shows its review, it applies nothing.
//!
//! What Patina took from a library is marked in its lists (`library::badge`). A rule from a
//! library is always switched off and never automatic when it arrives; a later update keeps
//! whatever the user switched here (`items.rs` leaves both out of the canonical text).
//! "Make a local copy" adds an own copy that no library touches.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;

use crate::host_info;
use crate::hosts::lists::{self, HostsFile};
use crate::i18n::{count_text, fill, tr};
use crate::library::git::{FileWrite, Files, Git, GitError};
use crate::library::items::{self, Item};
use crate::library::layout::{self, Kind};
use crate::library::manifest::{self, Manifest};
use crate::library::merge::{self, Change, Choice, Plan, Tree};
use crate::library::store::{self, Library, Synced};
use crate::plugin::store as kv;
use crate::rules::Spec;
use crate::settings_library::{self as page, Request};
use crate::snippets::Snippets;
use crate::{App, Message};

/// Why the library was fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Fetch,
    /// Publish after it, if the library brings nothing.
    Publish,
}

/// What a fetch found.
#[derive(Debug)]
pub struct Fetched {
    pub commit: Option<String>,
    pub files: Files,
}

#[derive(Clone, Debug)]
pub enum Msg {
    Fetched {
        id: String,
        purpose: Purpose,
        result: Arc<Result<Fetched, GitError>>,
    },
    Published {
        id: String,
        /// The paths sent, with what they were sent as (`None`: removed).
        sent: Arc<Vec<(String, Option<String>)>>,
        result: Arc<Result<String, GitError>>,
    },
    /// The own items no library holds (read off the window's thread).
    Candidates(Arc<Vec<page::Candidate>>),
    /// A fetch was compared with the items here (off the window's thread; `Err`: the job
    /// broke off).
    Compared {
        id: String,
        purpose: Purpose,
        result: Arc<Result<Compared, String>>,
    },
    /// A review was applied (off the window's thread).
    Applied {
        id: String,
        /// Set when nothing came in (see [`App::library_apply`]).
        auto: Option<Auto>,
        result: Arc<Result<Applied, String>>,
    },
}

/// What [`compare`] found.
#[derive(Debug)]
pub struct Compared {
    /// The review, or why the library cannot be used.
    pub review: Result<Review, String>,
    /// Items of the library here that cannot be read (they stay as they are).
    pub unreadable: usize,
}

/// An apply that nothing came in for: it takes the new commit and goes on with the fetch's
/// purpose (a publish goes on to its list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Auto {
    pub purpose: Purpose,
    pub unreadable: usize,
}

/// What [`apply`] did.
#[derive(Clone, Debug)]
pub enum Applied {
    /// An item here changed since the fetch: compared again, the user checks once more.
    Changed(Box<Review>),
    /// A conflict has no choice yet.
    Unresolved,
    Done(Box<Done>),
}

/// An apply that was carried out.
#[derive(Clone, Debug)]
pub struct Done {
    pub review: Review,
    /// The library's items now.
    pub items: BTreeMap<String, Synced>,
    pub written: Written,
    /// The snippets and rules the apply started from: when they changed here meanwhile, its
    /// snippets and rules are not taken (they would overwrite the newer ones).
    pub snippets: Snippets,
    pub rules: Vec<Spec>,
    pub copies: usize,
    /// Items that could not be put here (before writing).
    pub failed: usize,
    /// Own items changed while it ran: some of the changes were not taken.
    pub stale: bool,
    /// For a publish: what it would send (`None`: nothing).
    pub outgoing: Option<Outgoing>,
}

/// What [`write_files`] wrote; the snippets and rules (`Some`: changed) are taken over on the
/// window's thread.
#[derive(Clone, Debug, Default)]
pub struct Written {
    pub snippets: Option<Snippets>,
    pub rules: Option<Vec<Spec>>,
    /// The host lists now, when they changed.
    pub hosts: Option<Vec<lists::HostList>>,
    pub runbooks: bool,
    /// The host info file was written.
    pub info: bool,
    pub notices: Vec<String>,
    pub failed: usize,
}

/// What a fetch brings, until the user applies or discards it.
#[derive(Clone, Debug)]
pub struct Review {
    pub id: String,
    pub commit: Option<String>,
    pub theirs: Tree,
    pub mine: Tree,
    /// Path → the name here that `mine` was read from.
    pub names: BTreeMap<String, String>,
    pub plan: Plan,
    pub choices: BTreeMap<String, Choice>,
    pub skipped: usize,
    /// Files of the library Patina could not use (a new item never goes over one).
    pub unusable: BTreeSet<String>,
    /// The library has no manifest yet: a publish writes one.
    pub needs_manifest: bool,
}

/// What a publish would send, until the user confirms it.
#[derive(Clone, Debug)]
pub struct Outgoing {
    pub id: String,
    pub commit: Option<String>,
    pub changes: Vec<(String, Change)>,
    pub include: Vec<bool>,
    pub mine: Tree,
    /// The library has no manifest yet: the publish writes one.
    pub needs_manifest: bool,
}

#[derive(Default)]
pub struct State {
    /// The folder of the libraries (`None`: no data folder, as in tests).
    pub dir: Option<PathBuf>,
    pub git: Option<Git>,
    pub libraries: Vec<Library>,
    /// Folders whose `library.json` could not be used.
    pub bad: usize,
    /// The library a job runs for (git, compare or apply; one at a time). A result for
    /// another library, or when none runs, is stale and dropped.
    pub busy: Option<String>,
    /// The library to remove as soon as its git job ends.
    pub remove_after: Option<String>,
    /// Libraries still to fetch after the start (one after the other, until one has
    /// something to review).
    pub start_queue: Vec<String>,
    /// The last outcome per library; `true`: an error.
    pub status: HashMap<String, (String, bool)>,
    pub review: Option<Review>,
    pub outgoing: Option<Outgoing>,
    /// `inventory.json` (`None`: no host lists, as in tests).
    pub hosts_file: Option<PathBuf>,
    /// Patina's data folder for the plugin stores (`None`: no plugin data).
    pub data_dir: Option<PathBuf>,
    /// The team library source "Relay" (shared folders over a relay).
    pub relay: crate::remote::team::share_app::Shares,
    /// Tests: git jobs run at once, on the calling thread.
    #[cfg(test)]
    pub run_now: bool,
}

impl State {
    /// The libraries of the real data folder.
    pub fn at_start() -> State {
        let dir = store::default_dir();
        let (libraries, bad) = dir.as_deref().map(store::load_all).unwrap_or_default();
        if bad > 0 {
            log::warn!("{bad} team library folder(s) could not be read");
        }
        State {
            dir,
            git: Git::system(),
            libraries,
            bad,
            hosts_file: crate::inventory_lists::default_path(),
            data_dir: crate::plugin::data_dir(),
            ..State::default()
        }
    }

    fn library(&self, id: &str) -> Option<&Library> {
        self.libraries.iter().find(|library| library.id == id)
    }

    fn library_mut(&mut self, id: &str) -> Option<&mut Library> {
        self.libraries.iter_mut().find(|library| library.id == id)
    }

    /// [`tracked_key`] of every item any library holds.
    fn tracked(&self) -> BTreeSet<(Kind, String)> {
        self.libraries
            .iter()
            .flat_map(|library| library.items.iter())
            .filter_map(|(path, item)| {
                let kind = layout::kind_of(path)?;
                Some(tracked_key(kind, layout::plugin_of(path), &item.local))
            })
            .collect()
    }
}

/// (kind, name here) of an item; for plugin data the name is `plugin/key` (the same key of
/// two plugins is two items).
fn tracked_key(kind: Kind, plugin: Option<&str>, name: &str) -> (Kind, String) {
    match (kind, plugin) {
        (Kind::PluginData, Some(plugin)) => (kind, format!("{plugin}/{name}")),
        _ => (kind, name.to_owned()),
    }
}

/// Patina's own items, read once for a merge and changed in place by an apply; written back
/// only where something changed ([`App::library_write`]).
struct Local {
    snippets: Snippets,
    snippets_changed: bool,
    rules: Vec<Spec>,
    rules_changed: bool,
    hosts: Option<(PathBuf, HostsFile)>,
    hosts_changed: bool,
    /// `host-info.toml` beside the host lists file (`None`: no such folder, or a file with
    /// entries Patina cannot read, which is never rewritten).
    info: Option<(PathBuf, Vec<host_info::Entry>)>,
    info_changed: bool,
    runbooks: Option<PathBuf>,
    /// File name → new text (`None`: remove).
    runbook_writes: BTreeMap<String, Option<String>>,
    data_dir: Option<PathBuf>,
    /// (plugin, key) → new value (`None`: remove).
    data_writes: BTreeMap<(String, String), Option<String>>,
}

impl Local {
    /// Patina's own items: `snippets` and `rules` as they are, the host lists read from
    /// `hosts_file`, the runbooks and plugin stores read when asked for.
    fn read(
        snippets: Snippets,
        rules: Vec<Spec>,
        hosts_file: Option<PathBuf>,
        runbooks: Option<PathBuf>,
        data_dir: Option<PathBuf>,
    ) -> Local {
        let info = hosts_file
            .clone()
            .and_then(|path| read_info(&path).map(|entries| (path, entries)));
        let hosts = hosts_file.and_then(|path| {
            let file = crate::inventory_lists::load_file(&path).ok()?;
            Some((path, file))
        });
        Local {
            snippets,
            snippets_changed: false,
            rules,
            rules_changed: false,
            hosts,
            hosts_changed: false,
            info,
            info_changed: false,
            runbooks,
            runbook_writes: BTreeMap::new(),
            data_dir,
            data_writes: BTreeMap::new(),
        }
    }

    /// The item of `kind` called `name` here (`path`: its library path, for plugin data).
    fn get(&self, kind: Kind, path: &str, name: &str) -> Option<Item> {
        match kind {
            Kind::Snippet => self.snippets.get(name).cloned().map(Item::Snippet),
            Kind::Rule => self
                .rules
                .iter()
                .find(|spec| spec.name == name)
                .cloned()
                .map(|spec| Item::Rule(Box::new(spec))),
            Kind::HostList => self
                .hosts
                .as_ref()?
                .1
                .lists
                .iter()
                .find(|list| list.name == name)
                .cloned()
                .map(Item::HostList),
            Kind::HostInfo => self
                .info
                .as_ref()?
                .1
                .iter()
                .find(|entry| entry.name == name)
                .cloned()
                .map(Item::HostInfo),
            Kind::Runbook => {
                if let Some(write) = self.runbook_writes.get(name) {
                    return write.clone().map(Item::Runbook);
                }
                let folder = self.runbooks.as_ref()?;
                if !runbook_name_ok(name) {
                    return None;
                }
                let text =
                    crate::config::read_bounded(&folder.join(name), layout::MAX_ITEM_BYTES as u64)
                        .ok()??;
                Some(Item::Runbook(text))
            }
            Kind::PluginData => {
                let plugin = layout::plugin_of(path)?.to_owned();
                if let Some(write) = self.data_writes.get(&(plugin.clone(), name.to_owned())) {
                    return write.clone().map(Item::Data);
                }
                let store = self.store(&plugin)?;
                let bytes = store.get(name).ok()??;
                String::from_utf8(bytes).ok().map(Item::Data)
            }
        }
    }

    fn store(&self, plugin: &str) -> Option<Arc<kv::Store>> {
        let dir = self.data_dir.as_ref()?;
        crate::plugin::valid_name(plugin)
            .then(|| kv::open(dir, plugin, crate::policy::current().plugin_store_limit()))
    }

    /// Whether items of `kind` can be read and written here (for plugin data: of `path`'s
    /// plugin).
    fn available(&self, kind: Kind, path: &str) -> bool {
        match kind {
            Kind::Snippet | Kind::Rule => true,
            Kind::HostList => self.hosts.is_some(),
            Kind::HostInfo => self.info.is_some(),
            Kind::Runbook => self.runbooks.is_some(),
            Kind::PluginData => layout::plugin_of(path)
                .and_then(|plugin| self.store(plugin))
                .is_some_and(|store| store.keys("").is_ok()),
        }
    }

    /// Whether `name` is taken by an item of `kind` (for plugin data: in `path`'s plugin).
    fn taken(&self, kind: Kind, path: &str, name: &str) -> bool {
        self.get(kind, path, name).is_some()
    }

    /// Puts `item` here: in place of `replace` (the item `mine` was read from), or as a new
    /// item under its name (a free one when that is taken). Its name here.
    fn put(
        &mut self,
        kind: Kind,
        path: &str,
        replace: Option<&str>,
        item: Item,
    ) -> Result<String, String> {
        let full = || tr("The list is full.").to_owned();
        match (kind, item) {
            (Kind::Snippet, Item::Snippet(mut snippet)) => {
                let at =
                    replace.and_then(|old| self.snippets.list.iter().position(|s| s.name == old));
                if let Some(at) = at {
                    self.snippets.list.remove(at);
                }
                if self.snippets.name_taken(&snippet.name, None) {
                    snippet.name = self.snippets.free_name(&snippet.name);
                }
                if self.snippets.list.len() >= crate::snippets::MAX_SNIPPETS {
                    return Err(full());
                }
                let name = snippet.name.clone();
                self.snippets
                    .list
                    .insert(at.unwrap_or(self.snippets.list.len()), snippet);
                self.snippets_changed = true;
                Ok(name)
            }
            (Kind::Rule, Item::Rule(mut spec)) => {
                let at = replace.and_then(|old| self.rules.iter().position(|s| s.name == old));
                // Off and never automatic when it arrives; an update keeps what the user
                // switched here.
                let (enabled, automatic) = at
                    .map(|at| (self.rules[at].enabled, self.rules[at].automatic))
                    .unwrap_or((false, false));
                spec.enabled = enabled;
                spec.automatic = automatic;
                if let Some(at) = at {
                    self.rules.remove(at);
                }
                let rules = &self.rules;
                let taken = |name: &str| {
                    rules
                        .iter()
                        .any(|s| crate::cleantext::same_name(&s.name, name))
                };
                if taken(&spec.name) {
                    spec.name = crate::cleantext::free_name(
                        &spec.name,
                        crate::rules::MAX_NAME_CHARS,
                        taken,
                    );
                }
                if self.rules.len() >= crate::rules::MAX_RULES {
                    return Err(full());
                }
                let name = spec.name.clone();
                self.rules.insert(at.unwrap_or(self.rules.len()), *spec);
                self.rules_changed = true;
                Ok(name)
            }
            (Kind::HostList, Item::HostList(mut list)) => {
                let Some((_, file)) = &mut self.hosts else {
                    return Err(tr("Host lists are not available here.").to_owned());
                };
                // A list only on this device is never replaced: the library's goes beside it.
                let at = replace.and_then(|old| {
                    file.lists
                        .iter()
                        .position(|l| l.name == old && !l.device_only)
                });
                if let Some(at) = at {
                    list.device_only = false;
                    file.lists.remove(at);
                }
                let lists_now = &file.lists;
                let taken = |name: &str| lists_now.iter().any(|l| l.name == name);
                if taken(&list.name) {
                    list.name =
                        crate::cleantext::free_name(&list.name, lists::MAX_NAME_CHARS, taken);
                }
                let name = list.name.clone();
                file.lists.insert(at.unwrap_or(file.lists.len()), list);
                self.hosts_changed = true;
                Ok(name)
            }
            (Kind::HostInfo, Item::HostInfo(mut entry)) => {
                let Some((_, entries)) = &mut self.info else {
                    return Err(tr("Host info is not available here.").to_owned());
                };
                let at = replace.and_then(|old| entries.iter().position(|e| e.name == old));
                let old = at.map(|at| entries.remove(at));
                let now = &*entries;
                let taken = |name: &str| {
                    now.iter()
                        .any(|e| crate::cleantext::same_name(&e.name, name))
                };
                if taken(&entry.name) {
                    entry.name =
                        crate::cleantext::free_name(&entry.name, host_info::MAX_NAME_CHARS, taken);
                }
                if entries.len() >= host_info::MAX_ENTRIES {
                    return Err(full());
                }
                let name = entry.name.clone();
                let place = at.unwrap_or(entries.len());
                entries.insert(place, entry);
                // A file over the reader's cap would be read as nothing at all.
                if host_info::serialize(entries).len() as u64 > host_info::MAX_FILE_BYTES {
                    entries.remove(place);
                    if let Some(old) = old {
                        entries.insert(place, old);
                    }
                    return Err(full());
                }
                self.info_changed = true;
                Ok(name)
            }
            (Kind::Runbook, Item::Runbook(text)) => {
                if self.runbooks.is_none() {
                    return Err(tr("Runbooks are not available here.").to_owned());
                }
                if replace.is_some_and(|old| self.unreadable(kind, path, old)) {
                    // Never over a runbook here that cannot be read.
                    return Err(String::new());
                }
                let file = path.rsplit('/').next().unwrap_or("runbook.md");
                let name = match replace {
                    Some(old) => old.to_owned(),
                    None => self.free_runbook(file),
                };
                self.runbook_writes.insert(name.clone(), Some(text));
                Ok(name)
            }
            (Kind::PluginData, Item::Data(value)) => {
                let (Some(plugin), Some(key)) = (layout::plugin_of(path), layout::key_of(path))
                else {
                    return Err(tr("Plugin data are not available here.").to_owned());
                };
                if !self.available(kind, path) {
                    return Err(tr("Plugin data are not available here.").to_owned());
                }
                self.data_writes
                    .insert((plugin.to_owned(), key.clone()), Some(value));
                Ok(key)
            }
            _ => Err(tr("The item does not fit its folder.").to_owned()),
        }
    }

    /// Removes the item of `kind` called `name`.
    fn remove(&mut self, kind: Kind, path: &str, name: &str) {
        match kind {
            Kind::Snippet => {
                let before = self.snippets.list.len();
                self.snippets.list.retain(|s| s.name != name);
                self.snippets_changed |= before != self.snippets.list.len();
            }
            Kind::Rule => {
                let before = self.rules.len();
                self.rules.retain(|s| s.name != name);
                self.rules_changed |= before != self.rules.len();
            }
            Kind::HostList => {
                if let Some((_, file)) = &mut self.hosts {
                    let before = file.lists.len();
                    file.lists.retain(|l| l.name != name);
                    self.hosts_changed |= before != file.lists.len();
                }
            }
            Kind::HostInfo => {
                if let Some((_, entries)) = &mut self.info {
                    let before = entries.len();
                    entries.retain(|e| e.name != name);
                    self.info_changed |= before != entries.len();
                }
            }
            Kind::Runbook => {
                if runbook_name_ok(name) {
                    self.runbook_writes.insert(name.to_owned(), None);
                }
            }
            Kind::PluginData => {
                if let Some(plugin) = layout::plugin_of(path) {
                    self.data_writes
                        .insert((plugin.to_owned(), name.to_owned()), None);
                }
            }
        }
    }

    /// Adds `item` as an own copy under a free name; its name here.
    fn copy(&mut self, kind: Kind, path: &str, item: Item) -> Result<String, String> {
        match (kind, &item) {
            (Kind::Runbook, _) => {
                let file = path.rsplit('/').next().unwrap_or("runbook.md");
                let stem = file.strip_suffix(".md").unwrap_or(file);
                let name = self.free_runbook(&format!("{stem}-copy.md"));
                if let Item::Runbook(text) = item {
                    self.runbook_writes.insert(name.clone(), Some(text));
                }
                Ok(name)
            }
            (Kind::PluginData, Item::Data(value)) => {
                let plugin = layout::plugin_of(path).unwrap_or_default().to_owned();
                let key = layout::key_of(path).unwrap_or_default();
                let free = crate::cleantext::free_name(&format!("{key} copy"), 200, |name| {
                    self.taken(kind, path, name)
                });
                self.data_writes
                    .insert((plugin, free.clone()), Some(value.clone()));
                Ok(free)
            }
            (Kind::HostList, _) => {
                // A list is a group of the inventory: its name has no spaces.
                let name = item.name().unwrap_or_default();
                let free = (1..)
                    .map(|n| match n {
                        1 => format!("{name}-copy"),
                        n => format!("{name}-copy-{n}"),
                    })
                    .find(|candidate| !self.taken(kind, path, candidate))
                    .expect("a number is free");
                self.put(kind, path, None, item.renamed(&free))
            }
            _ => {
                let name = item.name().unwrap_or_default();
                let base = format!("{name} {}", tr("copy"));
                let free = crate::cleantext::free_name(&base, crate::rules::MAX_NAME_CHARS, |n| {
                    self.taken(kind, path, n)
                });
                self.put(kind, path, None, item.renamed(&free))
            }
        }
    }

    /// A runbook file name that is free: `name`, else `stem-2.md`, ...
    fn free_runbook(&self, name: &str) -> String {
        let stem = name.strip_suffix(".md").unwrap_or(name);
        (1..)
            .map(|n| match n {
                1 => format!("{stem}.md"),
                n => format!("{stem}-{n}.md"),
            })
            .find(|candidate| {
                !self.runbook_on_disk(candidate) && !self.taken(Kind::Runbook, "", candidate)
            })
            .expect("a number is free")
    }

    /// Whether a file `name` is in the runbooks folder (also one Patina cannot read: too
    /// large, not UTF-8; it is still the user's) and no write of this apply is planned for it.
    fn runbook_on_disk(&self, name: &str) -> bool {
        !self.runbook_writes.contains_key(name)
            && self
                .runbooks
                .as_ref()
                .is_some_and(|folder| std::fs::symlink_metadata(folder.join(name)).is_ok())
    }

    /// Whether the item of `kind` called `name` is here but cannot be read.
    fn unreadable(&self, kind: Kind, path: &str, name: &str) -> bool {
        kind == Kind::Runbook && self.runbook_on_disk(name) && self.get(kind, path, name).is_none()
    }
}

/// The entries of the host info file at `path` (none without a file); `None` when Patina
/// cannot read every entry of it (it is never written over then).
fn read_info(path: &Path) -> Option<Vec<host_info::Entry>> {
    crate::inventory_lists::load_info(path)
}

/// A runbook file name Patina writes: a file name of the layout ending in `.md`.
fn runbook_name_ok(name: &str) -> bool {
    layout::kind_of(&format!("runbooks/{name}")) == Some(Kind::Runbook)
}

/// Whether `item` is a host list marked "Only on this device" (a library never reads it).
fn device_only(item: &Item) -> bool {
    matches!(item, Item::HostList(list) if list.device_only)
}

/// The name here of a library item that Patina does not hold yet.
fn name_for(kind: Kind, path: &str, text: &str) -> Option<String> {
    match kind {
        Kind::Runbook => path.rsplit('/').next().map(str::to_owned),
        Kind::PluginData => layout::key_of(path),
        _ => items::parse(kind, text.as_bytes())?
            .name()
            .map(str::to_owned),
    }
}

/// A short description of an item for the lists of the page.
fn shown_name(kind: Kind, path: &str, text: Option<&String>, local: Option<&String>) -> String {
    if let Some(local) = local {
        return local.clone();
    }
    text.and_then(|text| name_for(kind, path, text))
        .unwrap_or_else(|| path.to_owned())
}

/// Mine for the merge: the items Patina holds from `library`, and for each new item of
/// `theirs` an own item of the same name that no library holds (it would be overwritten,
/// so it is a conflict unless it is the same). With the names they were read from.
fn read_mine(
    local: &Local,
    library: &Library,
    theirs: &Tree,
    tracked: &BTreeSet<(Kind, String)>,
) -> (Tree, BTreeMap<String, String>) {
    let mut mine = Tree::new();
    let mut names = BTreeMap::new();
    for (path, synced) in &library.items {
        let Some(kind) = layout::kind_of(path) else {
            continue;
        };
        let here = local.get(kind, path, &synced.local);
        if !local.available(kind, path)
            || here.as_ref().is_some_and(device_only)
            || (here.is_none() && local.unreadable(kind, path, &synced.local))
        {
            // Not reachable here (no plugin store, no host lists file, a runbook that
            // cannot be read) or only on this device: unchanged, never a removal, never
            // sent.
            if let Some(base) = &synced.base {
                mine.insert(path.clone(), base.clone());
            }
        } else if let Some(item) = here {
            mine.insert(path.clone(), items::render(&item));
        }
        names.insert(path.clone(), synced.local.clone());
    }
    for (path, text) in theirs {
        if library.items.contains_key(path) {
            continue;
        }
        let Some(kind) = layout::kind_of(path) else {
            continue;
        };
        let Some(name) = name_for(kind, path, text) else {
            continue;
        };
        // Held by another library: it comes in under a free name. Plugin data cannot get
        // one (the key is what the plugin reads), so its value here is always compared.
        if kind != Kind::PluginData && tracked.contains(&tracked_key(kind, None, &name)) {
            continue;
        }
        // A list only on this device is not compared: the library's comes in beside it.
        if let Some(item) = local
            .get(kind, path, &name)
            .filter(|item| !device_only(item))
        {
            mine.insert(path.clone(), items::render(&item));
            names.insert(path.clone(), name);
        }
    }
    (mine, names)
}

/// Writes what an apply changed in `local` to the host lists file, the runbooks folder and the
/// plugin stores; the snippets and rules are only handed on (see [`App::library_take`]).
fn write_files(local: &Local) -> Written {
    let mut written = Written {
        snippets: local.snippets_changed.then(|| local.snippets.clone()),
        rules: local.rules_changed.then(|| local.rules.clone()),
        ..Written::default()
    };
    if let (true, Some((path, file))) = (local.hosts_changed, &local.hosts) {
        match crate::inventory_lists::save(path, file) {
            Ok(Some(notice)) => written.notices.push(notice),
            Ok(None) => {}
            Err(error) => {
                written.failed += 1;
                written.notices.push(error);
            }
        }
        written.hosts = Some(file.lists.clone());
    }
    if let (true, Some((path, entries))) = (local.info_changed, &local.info) {
        match crate::inventory_lists::save_info(path, entries) {
            Ok(Some(notice)) => written.notices.push(notice),
            Ok(None) => {}
            Err(_) => written.failed += 1,
        }
        written.info = true;
    }
    if let Some(folder) = &local.runbooks {
        for (name, text) in &local.runbook_writes {
            let path = folder.join(name);
            let result = match text {
                Some(text) => crate::config::write_atomic(&path, |file| {
                    std::io::Write::write_all(file, text.as_bytes())
                }),
                None => match std::fs::remove_file(&path) {
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    other => other,
                },
            };
            if result.is_err() {
                written.failed += 1;
            }
        }
        written.runbooks = !local.runbook_writes.is_empty();
    }
    let mut by_plugin: BTreeMap<&str, Vec<(&str, &Option<String>)>> = BTreeMap::new();
    for ((plugin, key), value) in &local.data_writes {
        by_plugin.entry(plugin).or_default().push((key, value));
    }
    for (plugin, writes) in by_plugin {
        let Some(store) = local.store(plugin) else {
            written.failed += writes.len();
            continue;
        };
        // All of a plugin's writes or none: what was written before a failure is put back.
        let mut undo: Vec<(&str, Option<Vec<u8>>)> = Vec::new();
        let ok = writes.iter().all(|(key, value)| {
            let before = store.get(key).ok().flatten();
            let done = match value {
                Some(value) => store.set(key, value.as_bytes()).is_ok(),
                None => store.delete(key).is_ok(),
            };
            if done {
                undo.push((key, before));
            }
            done
        });
        if ok {
            store.flush();
        } else {
            for (key, before) in undo.into_iter().rev() {
                let _ = match before {
                    Some(bytes) => store.set(key, &bytes),
                    None => store.delete(key).map(|_| ()),
                };
            }
            written.failed += writes.len();
        }
    }
    if written.failed > 0 {
        log::warn!(
            "team library: {} item(s) could not be written",
            written.failed
        );
    }
    written
}

/// Compares what a fetch found with the items here: the review, or why the library cannot be
/// used. Reads nothing but `local` (it runs off the window's thread).
fn compare(
    id: &str,
    library: &Library,
    tracked: &BTreeSet<(Kind, String)>,
    fetched: &Fetched,
    local: &Local,
) -> Result<Review, String> {
    let mut needs_manifest = true;
    if let Some(bytes) = fetched.files.files.get(layout::MANIFEST) {
        needs_manifest = false;
        match manifest::parse(&String::from_utf8_lossy(bytes)) {
            manifest::Read::Ok(_) => {}
            manifest::Read::Newer(_) => {
                let text = tr("This library was made by a newer Patina: update Patina to use it.");
                return Err(text.to_owned());
            }
            manifest::Read::Bad => {
                let text = tr("The library's patina-library.toml cannot be read.");
                return Err(text.to_owned());
            }
        }
    }
    let mut theirs = Tree::new();
    let mut skipped = fetched.files.skipped;
    for (path, bytes) in &fetched.files.files {
        let Some(kind) = layout::kind_of(path) else {
            continue;
        };
        match items::canonical(kind, bytes) {
            Some(text) => {
                theirs.insert(path.clone(), text);
            }
            None => skipped += 1,
        }
    }
    let unusable: BTreeSet<String> = fetched
        .files
        .paths
        .iter()
        .filter(|path| !theirs.contains_key(*path))
        .cloned()
        .collect();
    let (mine, names) = read_mine(local, library, &theirs, tracked);
    let plan = merge::plan(&library.base(), &mine, &theirs);
    Ok(Review {
        id: id.to_owned(),
        commit: fetched.commit.clone(),
        theirs,
        mine,
        names,
        plan,
        choices: BTreeMap::new(),
        skipped,
        unusable,
        needs_manifest,
    })
}

/// How many items of `library` are here but cannot be read (they stay as they are).
fn unreadable(local: &Local, library: &Library) -> usize {
    library
        .items
        .iter()
        .filter(|(path, item)| {
            layout::kind_of(path).is_some_and(|kind| local.unreadable(kind, path, &item.local))
        })
        .count()
}

/// Puts the items of `kind` back as they were in `old`: changes that were not taken here keep
/// their old state, so the next fetch brings them again.
fn keep_old(items: &mut BTreeMap<String, Synced>, old: &BTreeMap<String, Synced>, kind: Kind) {
    items.retain(|path, _| layout::kind_of(path) != Some(kind));
    let of_kind = old
        .iter()
        .filter(|(path, _)| layout::kind_of(path) == Some(kind));
    items.extend(of_kind.map(|(path, item)| (path.clone(), item.clone())));
}

/// Applies `review` to `local` once every conflict has a choice, writes the files and, for a
/// `publish`, lists what it would send. Reads and writes nothing of the application (it runs
/// off the window's thread); the snippets and rules are taken over in [`App::library_applied`].
fn apply(
    review: Review,
    library: &Library,
    tracked: &BTreeSet<(Kind, String)>,
    mut local: Local,
    publish: bool,
) -> Applied {
    let (mine, names) = read_mine(&local, library, &review.theirs, tracked);
    if mine != review.mine {
        // An item here changed since the fetch: compare again, the user checks once more.
        let plan = merge::plan(&library.base(), &mine, &review.theirs);
        return Applied::Changed(Box::new(Review {
            mine,
            names,
            plan,
            choices: BTreeMap::new(),
            ..review
        }));
    }
    let Some(outcome) = merge::resolve(&review.plan, &review.choices) else {
        return Applied::Unresolved;
    };
    let snippets = local.snippets.clone();
    let rules = local.rules.clone();
    let hosts = local.hosts.clone();
    let info = local.info.clone();
    let paths: BTreeSet<&String> = review
        .theirs
        .keys()
        .chain(library.items.keys())
        .chain(outcome.tree.keys())
        .collect();
    let mut items = BTreeMap::new();
    let mut failed = 0;
    // Paths changed here, with what they should be now.
    let mut changed: Vec<(String, Option<&String>)> = Vec::new();
    for path in paths {
        let Some(kind) = layout::kind_of(path) else {
            continue;
        };
        let target = outcome.tree.get(path);
        let replace = review.names.get(path).map(String::as_str);
        let mut name = replace.map(str::to_owned);
        if target != review.mine.get(path) {
            let written = match target {
                Some(text) => match items::parse(kind, text.as_bytes()) {
                    Some(item) => local.put(kind, path, replace, item).map(|n| name = Some(n)),
                    None => Err(String::new()),
                },
                None => {
                    if let Some(old) = replace {
                        local.remove(kind, path, old);
                    }
                    Ok(())
                }
            };
            if written.is_err() {
                // Not here: the item keeps its old base, the next fetch tries again.
                failed += 1;
                if let Some(old) = library.items.get(path) {
                    items.insert(path.clone(), old.clone());
                }
                continue;
            }
            changed.push((path.clone(), target));
        }
        let base = review.theirs.get(path).cloned();
        if target.is_none() && base.is_none() {
            continue;
        }
        let name = name.or_else(|| name_for(kind, path, target.or(base.as_ref())?));
        if let Some(local_name) = name {
            items.insert(
                path.clone(),
                Synced {
                    local: local_name,
                    base,
                },
            );
        }
    }
    let copies = outcome.copies.len();
    for (path, text) in &outcome.copies {
        let copied = layout::kind_of(path)
            .and_then(|kind| Some((kind, items::parse(kind, text.as_bytes())?)))
            .map(|(kind, item)| local.copy(kind, path, item));
        if !matches!(copied, Some(Ok(_))) {
            failed += 1;
        }
    }
    // The host lists file changed since it was read (saved on its page meanwhile): never
    // written over, its lists come again with the next fetch.
    let mut stale = false;
    if let (true, Some((path, file))) = (local.hosts_changed, &hosts) {
        if crate::inventory_lists::load_file(path).ok().as_ref() != Some(file) {
            local.hosts_changed = false;
            keep_old(&mut items, &library.items, Kind::HostList);
            stale = true;
        }
    }
    // The same for the host info file (edited by hand meanwhile).
    if let (true, Some((path, entries))) = (local.info_changed, &info) {
        if read_info(path).as_ref() != Some(entries) {
            local.info_changed = false;
            keep_old(&mut items, &library.items, Kind::HostInfo);
            stale = true;
        }
    }
    let written = write_files(&local);
    let (hosts_file, runbooks, data_dir) = (
        hosts.map(|(path, _)| path),
        local.runbooks.clone(),
        local.data_dir.clone(),
    );
    let now = || {
        Local::read(
            local.snippets.clone(),
            local.rules.clone(),
            hosts_file.clone(),
            runbooks.clone(),
            data_dir.clone(),
        )
    };
    if written.failed > 0 {
        // What did not reach the disk keeps its old state: the next fetch tries again
        // (taking the library's version as the base would make it look removed here).
        let now = now();
        for (path, target) in &changed {
            let Some(kind) = layout::kind_of(path) else {
                continue;
            };
            let Some(synced) = items.get(path) else {
                continue;
            };
            let render = |item: Item| items::render(&item.renamed(&synced.local));
            let here = now.get(kind, path, &synced.local).map(render);
            let wanted = target
                .and_then(|text| items::parse(kind, text.as_bytes()))
                .map(render);
            if here != wanted {
                match library.items.get(path) {
                    Some(old) => items.insert(path.clone(), old.clone()),
                    None => items.remove(path),
                };
            }
        }
    }
    let mut outgoing = None;
    if publish {
        let mut after = Library {
            items,
            commit: review.commit.clone(),
            ..library.clone()
        };
        let blocked = move_new_items(&mut after, &review.unusable);
        let (mine, _) = read_mine(&now(), &after, &Tree::new(), tracked);
        let mut changes = merge::outgoing(&after.base(), &mine);
        changes.retain(|(path, _)| !blocked.contains(path));
        if !changes.is_empty() {
            outgoing = Some(Outgoing {
                id: review.id.clone(),
                commit: after.commit.clone(),
                include: vec![true; changes.len()],
                changes,
                mine,
                needs_manifest: review.needs_manifest,
            });
        }
        items = after.items;
    }
    Applied::Done(Box::new(Done {
        review,
        items,
        written,
        snippets,
        rules,
        copies,
        failed,
        stale,
        outgoing,
    }))
}

/// Moves the not yet published items of `library` whose path holds a file of the library that
/// Patina could not use to a free path; the paths that cannot move (plugin data, named by its
/// key), which are therefore not published.
fn move_new_items(library: &mut Library, unusable: &BTreeSet<String>) -> Vec<String> {
    let mut blocked = Vec::new();
    let clashes: Vec<String> = library
        .items
        .iter()
        .filter(|(path, item)| item.base.is_none() && unusable.contains(*path))
        .map(|(path, _)| path.clone())
        .collect();
    for path in &clashes {
        let (Some(kind), Some(item)) = (layout::kind_of(path), library.items.remove(path)) else {
            continue;
        };
        let name = match kind {
            Kind::Runbook => item.local.strip_suffix(".md").unwrap_or(&item.local),
            _ => &item.local,
        };
        let taken = |p: &str| library.items.contains_key(p) || unusable.contains(p);
        match layout::free_path(kind, name, layout::plugin_of(path), taken) {
            Some(free) => library.items.insert(free, item),
            None => {
                blocked.push(path.clone());
                library.items.insert(path.clone(), item)
            }
        };
    }
    blocked
}

impl App {
    /// Patina's own items as they are now.
    fn library_local(&self) -> Local {
        let (snippets, rules, hosts_file, runbooks, data_dir) = self.library_local_parts();
        Local::read(snippets, rules, hosts_file, runbooks, data_dir)
    }

    /// What [`Local::read`] reads from: the own snippets and rules, the files and folders.
    fn library_local_parts(
        &self,
    ) -> (
        Snippets,
        Vec<Spec>,
        Option<PathBuf>,
        Option<PathBuf>,
        Option<PathBuf>,
    ) {
        (
            self.settings.snippets.clone(),
            self.settings.rules.list.clone(),
            self.library.hosts_file.clone(),
            self.config_file
                .path
                .as_deref()
                .map(crate::runbook::folder_beside),
            self.library.data_dir.clone(),
        )
    }

    /// Writes back what an apply changed in `local`.
    fn library_write(&mut self, local: Local) -> usize {
        let written = write_files(&local);
        let failed = written.failed;
        self.library_take(written);
        failed
    }

    /// Takes over what [`write_files`] wrote: the snippets and rules, the pages that show
    /// the items.
    fn library_take(&mut self, written: Written) {
        if let Some(snippets) = written.snippets {
            self.settings.snippets = snippets;
            self.save_snippets();
            self.snippets_changed();
        }
        if let Some(rules) = written.rules {
            self.settings.rules.list = rules;
            crate::rules::check::check_set(&mut self.settings.rules);
            self.save_rules();
            self.rules_rebuild();
        }
        for notice in written.notices {
            self.add_notice(notice);
        }
        if let (Some(lists), Some(dialog)) = (written.hosts, &mut self.settings_dialog) {
            dialog.hosts.lists = lists;
        }
        if written.runbooks {
            self.runbooks_opened();
        }
        if written.info {
            self.host_info_reload();
        }
        self.dialog_reload();
    }

    /// The badges of every item from a library.
    fn library_badges(&self) {
        let badges = self
            .library
            .libraries
            .iter()
            .flat_map(|library| {
                library.items.iter().filter_map(|(path, item)| {
                    Some((
                        (layout::kind_of(path)?, item.local.clone()),
                        library.name.clone(),
                    ))
                })
            })
            .collect();
        crate::library::set_badges(badges);
    }

    fn library_status(&mut self, id: &str, text: String, error: bool) {
        self.library.status.insert(id.to_owned(), (text, error));
    }

    fn library_save(&mut self, id: &str) {
        let (Some(dir), Some(library)) = (self.library.dir.clone(), self.library.library(id))
        else {
            return;
        };
        if let Err(err) = store::save(&dir, library) {
            log::warn!("team library state could not be saved: {}", err.kind());
            let text = tr("The library state could not be saved.").to_owned();
            self.library_status(id, text, true);
        }
    }

    /// The libraries that fetch when Patina starts (their review waits on the page).
    pub(crate) fn library_start(&mut self) -> Task<Message> {
        self.library_badges();
        self.library.start_queue = self
            .library
            .libraries
            .iter()
            .rev()
            .filter(|library| library.fetch_at_start)
            .map(|library| library.id.clone())
            .collect();
        self.library_next_start()
    }

    /// The next fetch of the start, unless a review waits for the user.
    fn library_next_start(&mut self) -> Task<Message> {
        if self.library.review.is_some() || self.library.busy.is_some() {
            self.library.start_queue.clear();
            return Task::none();
        }
        // One the policy refuses (or without git) starts nothing: go on with the next.
        while let Some(id) = self.library.start_queue.pop() {
            let task = self.library_fetch(&id, Purpose::Fetch);
            if self.library.busy.is_some() || self.library.review.is_some() {
                return task;
            }
        }
        Task::none()
    }

    /// Starts a fetch of library `id` (making its clone first if there is none).
    fn library_fetch(&mut self, id: &str, purpose: Purpose) -> Task<Message> {
        if self.library.busy.is_some() {
            return Task::none();
        }
        let Some(library) = self.library.library(id).cloned() else {
            return Task::none();
        };
        // One review at a time: the waiting one is never replaced unseen.
        let waiting = self
            .library
            .review
            .as_ref()
            .filter(|review| review.id != id);
        if let Some(other) = waiting.and_then(|review| self.library.library(&review.id)) {
            let text = fill(
                tr("Apply or discard the changes from “{name}” first."),
                &[("name", &other.name)],
            );
            self.library_status(id, text, true);
            return Task::none();
        }
        if let Some(why) = crate::library::allowed::refusal_logged(&library.url) {
            self.library_status(id, why.to_owned(), true);
            return Task::none();
        }
        let (Some(git), Some(dir)) = (self.library.git.clone(), self.library.dir.clone()) else {
            self.library_status(id, GitError::NotInstalled.message(), true);
            return Task::none();
        };
        self.library.busy = Some(id.to_owned());
        self.library_status(id, tr("Fetching…").to_owned(), false);
        let repo = dir.join(&library.id).join(store::REPO);
        let id = id.to_owned();
        let job = move || {
            if !repo.exists() {
                git.init(&repo, &library.url, &library.branch)?;
            }
            let commit = git.fetch(&repo, &library.branch)?;
            let files = match &commit {
                Some(commit) => git.read(&repo, commit)?,
                None => Files::default(),
            };
            Ok(Fetched { commit, files })
        };
        #[cfg(test)]
        if self.library.run_now {
            return self.library_message(Msg::Fetched {
                id,
                purpose,
                result: Arc::new(job()),
            });
        }
        Task::perform(crate::updater::blocking(job), move |result| {
            let result = result.unwrap_or_else(|why| Err(GitError::Start(why)));
            Message::Library(Msg::Fetched {
                id: id.clone(),
                purpose,
                result: Arc::new(result),
            })
        })
    }

    /// Forgets library `id` and removes its folder (its items stay here as the user's own).
    fn library_remove(&mut self, id: &str) {
        if let Some(dir) = &self.library.dir {
            let _ = store::remove(dir, id);
        }
        self.library.libraries.retain(|library| library.id != id);
        self.library.status.remove(id);
        self.library.start_queue.retain(|queued| queued != id);
        if self.library.review.as_ref().is_some_and(|r| r.id == id) {
            self.library.review = None;
        }
        if self.library.outgoing.as_ref().is_some_and(|o| o.id == id) {
            self.library.outgoing = None;
        }
        self.library_badges();
    }

    pub(crate) fn library_message(&mut self, message: Msg) -> Task<Message> {
        let id = match &message {
            Msg::Fetched { id, .. }
            | Msg::Published { id, .. }
            | Msg::Compared { id, .. }
            | Msg::Applied { id, .. } => id,
            Msg::Candidates(candidates) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.library.candidates = candidates.as_ref().clone();
                    dialog.library.trim();
                }
                return Task::none();
            }
        };
        if self.library.busy.as_ref() != Some(id) {
            // Nothing waits for it: it would overwrite a newer state.
            log::warn!("team library: a stale job result was dropped");
            return Task::none();
        }
        self.library.busy = None;
        if self.library.remove_after.as_ref() == Some(id) {
            // Removed while a job ran for it: what the job did no longer counts.
            let id = id.clone();
            self.library.remove_after = None;
            self.library_remove(&id);
            let task = self.library_next_start();
            self.library_page_refresh();
            return task;
        }
        let task = match message {
            Msg::Fetched {
                id,
                purpose,
                result,
            } => match result.as_ref() {
                Ok(_) => self.library_compare(&id, purpose, result),
                Err(error) => {
                    log::warn!("team library fetch failed ({})", error.log_kind());
                    self.library_status(&id, error.message(), true);
                    Task::none()
                }
            },
            Msg::Compared {
                id,
                purpose,
                result,
            } => match result.as_ref() {
                Ok(compared) => self.library_compared(&id, purpose, compared),
                Err(why) => {
                    self.library_status(&id, why.clone(), true);
                    Task::none()
                }
            },
            Msg::Applied { id, auto, result } => match result.as_ref() {
                Ok(applied) => self.library_applied(&id, auto, applied.clone()),
                Err(why) => {
                    self.library_status(&id, why.clone(), true);
                    Task::none()
                }
            },
            Msg::Published { id, sent, result } => {
                self.library_published(&id, &sent, result.as_ref())
            }
            Msg::Candidates(_) => Task::none(),
        };
        // The fetches of the start go on once this one is done.
        let task = if self.library.start_queue.is_empty() || self.library.busy.is_some() {
            task
        } else {
            Task::batch([task, self.library_next_start()])
        };
        self.library_page_refresh();
        Task::batch([task, self.library_candidates_job()])
    }

    /// Runs `job` off the window's thread (in tests at once); `done` makes the message of its
    /// result.
    fn library_job<T: Send + Sync + 'static>(
        &mut self,
        job: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(Arc<Result<T, String>>) -> Msg + Send + 'static,
    ) -> Task<Message> {
        #[cfg(test)]
        if self.library.run_now {
            return self.library_message(done(Arc::new(Ok(job()))));
        }
        Task::perform(crate::updater::blocking(job), move |result| {
            Message::Library(done(Arc::new(result)))
        })
    }

    /// A fetch came back: compares it with the items here (off the window's thread).
    fn library_compare(
        &mut self,
        id: &str,
        purpose: Purpose,
        fetched: Arc<Result<Fetched, GitError>>,
    ) -> Task<Message> {
        let Some(library) = self.library.library(id).cloned() else {
            return Task::none();
        };
        self.library.busy = Some(id.to_owned());
        self.library_status(id, tr("Comparing…").to_owned(), false);
        let tracked = self.library.tracked();
        let (snippets, rules, hosts_file, runbooks, data_dir) = self.library_local_parts();
        let job_id = id.to_owned();
        let job = move || {
            let local = Local::read(snippets, rules, hosts_file, runbooks, data_dir);
            let review = match fetched.as_ref() {
                Ok(fetched) => compare(&job_id, &library, &tracked, fetched, &local),
                Err(error) => Err(error.message()),
            };
            Compared {
                review,
                unreadable: unreadable(&local, &library),
            }
        };
        let id = id.to_owned();
        self.library_job(job, move |result| Msg::Compared {
            id,
            purpose,
            result,
        })
    }

    /// The compare came back: shows what comes in (or, when nothing does, applies at once to
    /// take the new commit; a publish then goes on to its list).
    fn library_compared(
        &mut self,
        id: &str,
        purpose: Purpose,
        compared: &Compared,
    ) -> Task<Message> {
        let review = match &compared.review {
            Ok(review) => review.clone(),
            Err(why) => {
                self.library_status(id, why.clone(), true);
                self.library_tell_unreadable(id, compared.unreadable);
                return Task::none();
            }
        };
        if review.plan.is_empty() {
            // Nothing comes in: the new commit and bases are taken at once.
            self.library.review = Some(review);
            let auto = Auto {
                purpose,
                unreadable: compared.unreadable,
            };
            return self.library_apply(Some(auto));
        }
        let text = match purpose {
            Purpose::Publish => tr("The library has changes: apply them, then publish."),
            Purpose::Fetch => tr("Fetched: check the changes below and apply them."),
        };
        self.library_status(id, text.to_owned(), false);
        self.library_tell_unreadable(id, compared.unreadable);
        self.library.outgoing = None;
        self.library.review = Some(review);
        Task::none()
    }

    /// Items left as they are because they cannot be read here: the status says so.
    fn library_tell_unreadable(&mut self, id: &str, unreadable: usize) {
        if let (true, Some((text, _))) = (unreadable > 0, self.library.status.get_mut(id)) {
            *text += " ";
            *text += &count_text(
                unreadable,
                "1 item here could not be read and stays as it is.",
                "{count} items here could not be read and stay as they are.",
            );
        }
    }

    /// Applies the review (off the window's thread) once every conflict has a choice; `auto`:
    /// nothing came in.
    fn library_apply(&mut self, auto: Option<Auto>) -> Task<Message> {
        if self.library.busy.is_some() {
            return Task::none();
        }
        let Some(review) = self.library.review.clone() else {
            return Task::none();
        };
        let Some(library) = self.library.library(&review.id).cloned() else {
            return Task::none();
        };
        let id = review.id.clone();
        self.library.busy = Some(id.clone());
        self.library_status(&id, tr("Applying…").to_owned(), false);
        let tracked = self.library.tracked();
        let (snippets, rules, hosts_file, runbooks, data_dir) = self.library_local_parts();
        let publish = auto.is_some_and(|auto| auto.purpose == Purpose::Publish);
        let job = move || {
            let local = Local::read(snippets, rules, hosts_file, runbooks, data_dir);
            apply(review, &library, &tracked, local, publish)
        };
        self.library_job(job, move |result| Msg::Applied { id, auto, result })
    }

    /// The apply came back: takes over the snippets and rules (unless they changed here
    /// meanwhile) and the library's new state.
    fn library_applied(&mut self, id: &str, auto: Option<Auto>, applied: Applied) -> Task<Message> {
        let done = match applied {
            Applied::Changed(review) => {
                let text = tr("Your items changed since the fetch: check the changes again.");
                self.library_status(id, text.to_owned(), false);
                self.library.review = Some(*review);
                return Task::none();
            }
            Applied::Unresolved => {
                let text = tr("Choose for every conflict what to keep: nothing is overwritten without your choice.");
                self.library_status(id, text.to_owned(), false);
                return Task::none();
            }
            Applied::Done(done) => *done,
        };
        let Done {
            review,
            mut items,
            mut written,
            snippets,
            rules,
            copies,
            mut failed,
            mut stale,
            outgoing,
        } = done;
        self.library.review = None;
        let old = self
            .library
            .library(id)
            .map(|library| library.items.clone())
            .unwrap_or_default();
        // Edited here while the apply ran: the newer snippets or rules stay.
        if written.snippets.is_some() && self.settings.snippets != snippets {
            written.snippets = None;
            keep_old(&mut items, &old, Kind::Snippet);
            stale = true;
        }
        if written.rules.is_some() && self.settings.rules.list != rules {
            written.rules = None;
            keep_old(&mut items, &old, Kind::Rule);
            stale = true;
        }
        failed += written.failed;
        self.library_take(written);
        if let Some(library) = self.library.library_mut(id) {
            library.items = items;
            library.commit = review.commit.clone();
        }
        self.library_save(id);
        self.library_badges();
        let incoming = review.plan.incoming.len() + review.plan.conflicts.len();
        let mut text = if incoming == 0 {
            tr("Up to date.").to_owned()
        } else {
            count_text(incoming, "Applied 1 change.", "Applied {count} changes.")
        };
        if copies > 0 {
            text += " ";
            text += &count_text(copies, "1 local copy kept.", "{count} local copies kept.");
        }
        if review.skipped > 0 {
            text += " ";
            text += &count_text(
                review.skipped,
                "1 file of the library could not be used.",
                "{count} files of the library could not be used.",
            );
        }
        if failed > 0 {
            text += " ";
            text += &count_text(
                failed,
                "1 item could not be written here.",
                "{count} items could not be written here.",
            );
        }
        if stale {
            text += " ";
            text += tr("Some of your items changed meanwhile and stay as they are: fetch again.");
        }
        self.library_status(id, text, failed > 0);
        let Some(auto) = auto else {
            return Task::none();
        };
        if auto.purpose == Purpose::Publish && !stale {
            let text = match &outgoing {
                Some(_) => tr("Check what will be published."),
                None => tr("Nothing to publish."),
            };
            self.library_status(id, text.to_owned(), false);
            self.library.outgoing = outgoing;
        }
        self.library_tell_unreadable(id, auto.unreadable);
        Task::none()
    }

    /// Starts the publish the user confirmed.
    fn library_push(&mut self) -> Task<Message> {
        let Some(outgoing) = self.library.outgoing.take() else {
            return Task::none();
        };
        let Some(library) = self.library.library(&outgoing.id).cloned() else {
            return Task::none();
        };
        let (Some(git), Some(dir)) = (self.library.git.clone(), self.library.dir.clone()) else {
            return Task::none();
        };
        if self.library.busy.is_some() {
            self.library.outgoing = Some(outgoing);
            return Task::none();
        }
        let sent: Vec<(String, Option<String>)> = outgoing
            .changes
            .iter()
            .zip(&outgoing.include)
            .filter(|(_, include)| **include)
            .map(|((path, _), _)| (path.clone(), outgoing.mine.get(path).cloned()))
            .collect();
        if sent.is_empty() {
            return Task::none();
        }
        let mut writes: Vec<FileWrite> = sent
            .iter()
            .map(|(path, text)| (path.clone(), text.clone().map(String::into_bytes)))
            .collect();
        if outgoing.needs_manifest {
            let text = manifest::serialize(&Manifest {
                format: manifest::FORMAT,
                name: library.name.clone(),
                description: String::new(),
            });
            writes.push((layout::MANIFEST.to_owned(), Some(text.into_bytes())));
        }
        let message = format!(
            "Update the team library from Patina ({} item{})",
            sent.len(),
            if sent.len() == 1 { "" } else { "s" }
        );
        self.library.busy = Some(library.id.clone());
        self.library_status(&library.id, tr("Publishing…").to_owned(), false);
        let repo = dir.join(&library.id).join(store::REPO);
        let id = library.id.clone();
        let parent = outgoing.commit.clone();
        let sent = Arc::new(sent);
        let job = move || git.publish(&repo, &library.branch, parent.as_deref(), &writes, &message);
        #[cfg(test)]
        if self.library.run_now {
            return self.library_message(Msg::Published {
                id,
                sent,
                result: Arc::new(job()),
            });
        }
        Task::perform(crate::updater::blocking(job), move |result| {
            let result = result.unwrap_or_else(|why| Err(GitError::Start(why)));
            Message::Library(Msg::Published {
                id: id.clone(),
                sent: sent.clone(),
                result: Arc::new(result),
            })
        })
    }

    fn library_published(
        &mut self,
        id: &str,
        sent: &[(String, Option<String>)],
        result: &Result<String, GitError>,
    ) -> Task<Message> {
        match result {
            Ok(commit) => {
                if let Some(library) = self.library.library_mut(id) {
                    library.commit = Some(commit.clone());
                    for (path, text) in sent {
                        match text {
                            Some(text) => {
                                if let Some(item) = library.items.get_mut(path) {
                                    item.base = Some(text.clone());
                                }
                            }
                            None => {
                                library.items.remove(path);
                            }
                        }
                    }
                }
                self.library_save(id);
                self.library_badges();
                let text = count_text(
                    sent.len(),
                    "Published 1 change.",
                    "Published {count} changes.",
                );
                self.library_status(id, text, false);
                Task::none()
            }
            Err(GitError::Rejected) => {
                // Never forced: fetch what came in and show it.
                self.library_status(id, GitError::Rejected.message(), true);
                self.library_fetch(id, Purpose::Publish)
            }
            Err(error) => {
                log::warn!("team library publish failed ({})", error.log_kind());
                self.library_status(id, error.message(), true);
                Task::none()
            }
        }
    }

    /// A request of the settings page.
    pub(crate) fn library_request(&mut self, request: Request) -> Task<Message> {
        let task = match request {
            Request::Add { name, url, branch } => self.library_add(name, url, branch),
            Request::Remove(id) => {
                if self.library.busy.as_deref() == Some(id.as_str()) {
                    let text = tr("It is removed as soon as git is done.").to_owned();
                    self.library_status(&id, text, false);
                    self.library.remove_after = Some(id);
                } else {
                    self.library_remove(&id);
                }
                Task::none()
            }
            Request::Fetch(id) => self.library_fetch(&id, Purpose::Fetch),
            Request::Publish(id) => self.library_fetch(&id, Purpose::Publish),
            Request::FetchAtStart(id, on) => {
                if let Some(library) = self.library.library_mut(&id) {
                    library.fetch_at_start = on;
                }
                self.library_save(&id);
                Task::none()
            }
            // The review and the library's items stay as they are while a job runs for them.
            Request::Choose(..)
            | Request::Apply
            | Request::Discard
            | Request::Share(..)
            | Request::Copy(..)
                if self.library.busy.is_some() =>
            {
                Task::none()
            }
            Request::Choose(path, choice) => {
                if let Some(review) = &mut self.library.review {
                    if review.plan.conflicts.iter().any(|c| c.path == path) {
                        review.choices.insert(path, choice);
                    }
                }
                Task::none()
            }
            Request::Apply => self.library_apply(None),
            Request::Discard => {
                if let Some(review) = self.library.review.take() {
                    self.library_status(&review.id, tr("Nothing was changed.").to_owned(), false);
                }
                Task::none()
            }
            Request::Include(index, on) => {
                if let Some(include) = self
                    .library
                    .outgoing
                    .as_mut()
                    .and_then(|outgoing| outgoing.include.get_mut(index))
                {
                    *include = on;
                }
                Task::none()
            }
            Request::ConfirmPublish => self.library_push(),
            Request::CancelPublish => {
                if let Some(outgoing) = self.library.outgoing.take() {
                    self.library_status(
                        &outgoing.id,
                        tr("Nothing was published.").to_owned(),
                        false,
                    );
                }
                Task::none()
            }
            Request::Share(id, kind, name, plugin) => {
                self.library_share(&id, kind, &name, plugin.as_deref());
                Task::none()
            }
            Request::Copy(id, path) => {
                self.library_copy(&id, &path);
                Task::none()
            }
            Request::Expanded => Task::none(),
            Request::Relay(request) => self.relay_library_request(request),
        };
        self.library_page_refresh();
        Task::batch([task, self.library_candidates_job()])
    }

    fn library_add(&mut self, name: String, url: String, branch: String) -> Task<Message> {
        let checked = layout::clean_name(&name).and_then(|name| {
            layout::check_url(&url)?;
            layout::check_branch(&branch)?;
            Ok(name)
        });
        let name = match checked {
            Ok(name) => name,
            Err(why) => {
                self.library_page_error(why.message().to_owned());
                return Task::none();
            }
        };
        if let Some(why) = crate::library::allowed::refusal_logged(&url) {
            self.library_page_error(why.to_owned());
            return Task::none();
        }
        if self.library.libraries.len() >= layout::MAX_LIBRARIES {
            self.library_page_error(tr("There are as many libraries as Patina keeps.").to_owned());
            return Task::none();
        }
        let Some(dir) = self.library.dir.clone() else {
            self.library_page_error(tr("Patina has no data folder for libraries.").to_owned());
            return Task::none();
        };
        // Every folder there, also one whose state could not be read: it is never taken over
        // (its clone would still fetch from its own URL).
        let taken: Vec<String> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .chain(self.library.libraries.iter().map(|l| l.id.clone()))
            .collect();
        let library = Library {
            version: store::VERSION,
            id: store::free_id(&name, &taken),
            name,
            url,
            branch,
            ..Library::default()
        };
        if let Err(err) = store::save(&dir, &library) {
            log::warn!("team library could not be saved: {}", err.kind());
            self.library_page_error(tr("The library state could not be saved.").to_owned());
            return Task::none();
        }
        let id = library.id.clone();
        self.library.libraries.push(library);
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.library.added();
        }
        self.library_fetch(&id, Purpose::Fetch)
    }

    fn library_page_error(&mut self, text: String) {
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.library.error = Some(text);
        }
    }

    /// Adds an own item to library `id`: it goes out with the next publish.
    fn library_share(&mut self, id: &str, kind: Kind, name: &str, plugin: Option<&str>) {
        if self
            .library
            .tracked()
            .contains(&tracked_key(kind, plugin, name))
        {
            return;
        }
        let local = self.library_local();
        let Some(library) = self.library.library(id) else {
            return;
        };
        let taken = |path: &str| library.items.contains_key(path);
        let path = match kind {
            Kind::Runbook => {
                let stem = name.strip_suffix(".md").unwrap_or(name);
                layout::free_path(kind, stem, None, taken)
            }
            _ => layout::free_path(kind, name, plugin, taken),
        };
        let Some(path) = path else {
            return;
        };
        // Only an item that is here; a host list marked "only on this device" never leaves it.
        match local.get(kind, &path, name) {
            None => return,
            Some(Item::HostList(list)) if list.device_only => return,
            Some(_) => {}
        }
        if let Some(library) = self.library.library_mut(id) {
            library.items.insert(
                path,
                Synced {
                    local: name.to_owned(),
                    base: None,
                },
            );
        }
        self.library_save(id);
        self.library_badges();
        let text = tr("Added: it goes out with the next publish.").to_owned();
        self.library_status(id, text, false);
    }

    /// "Make a local copy" of an item of library `id`.
    fn library_copy(&mut self, id: &str, path: &str) {
        let Some(synced) = self
            .library
            .library(id)
            .and_then(|l| l.items.get(path))
            .cloned()
        else {
            return;
        };
        let Some(kind) = layout::kind_of(path) else {
            return;
        };
        let mut local = self.library_local();
        let item = local.get(kind, path, &synced.local).or_else(|| {
            synced
                .base
                .as_ref()
                .and_then(|text| items::parse(kind, text.as_bytes()))
        });
        let Some(item) = item else {
            return;
        };
        let result = local.copy(kind, path, item);
        let failed = self.library_write(local);
        let (text, error) = match result {
            Ok(name) if failed == 0 => (
                fill(
                    tr("Copied as “{name}”: your own, no library changes it."),
                    &[("name", &name)],
                ),
                false,
            ),
            Ok(_) | Err(_) => (tr("The copy could not be made.").to_owned(), true),
        };
        self.library_status(id, text, error);
    }

    /// The text of an own snippet or runbook (`name`: the runbook's file name), for the team
    /// library source "Relay".
    pub(crate) fn library_own_text(&self, kind: Kind, name: &str) -> Option<String> {
        let path = format!("{}/{name}", kind.folder());
        self.library_local()
            .get(kind, &path, name)
            .map(|item| items::render(&item))
    }

    /// The own snippets and runbooks (names; runbooks by file name), for "Relay".
    pub(crate) fn library_own_names(&self) -> Vec<(Kind, String)> {
        let local = self.library_local();
        let mut out: Vec<(Kind, String)> = local
            .snippets
            .list
            .iter()
            .map(|s| (Kind::Snippet, s.name.clone()))
            .collect();
        if let Some(folder) = &local.runbooks {
            if let Ok((entries, _)) = crate::runbook::list(folder) {
                for entry in entries {
                    let file = entry
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default();
                    if runbook_name_ok(file) {
                        out.push((Kind::Runbook, file.to_owned()));
                    }
                }
            }
        }
        out
    }

    /// Adds the item text `text` of `kind` called `name` as a new own item (a free name when
    /// it is taken), for "Relay"; its name here.
    pub(crate) fn library_add_own(
        &mut self,
        kind: Kind,
        name: &str,
        text: &str,
    ) -> Result<String, String> {
        let failed = || tr("It could not be added to your own items.").to_owned();
        let item = items::parse(kind, text.as_bytes()).ok_or_else(failed)?;
        let item = match kind {
            Kind::Snippet => item.renamed(name),
            _ => item,
        };
        let file = if runbook_name_ok(name) {
            name.to_owned()
        } else {
            format!("{}.md", layout::slug(name))
        };
        let path = format!("{}/{file}", kind.folder());
        let mut local = self.library_local();
        let result = local.put(kind, &path, None, item);
        if self.library_write(local) > 0 {
            return Err(failed());
        }
        result
    }

    /// Reads the own items no library holds for the page, off the window's thread (only
    /// while the items of a library are shown).
    fn library_candidates_job(&mut self) -> Task<Message> {
        let shown = self
            .settings_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.library.expanded.is_some());
        if !shown {
            return Task::none();
        }
        let tracked = self.library.tracked();
        let (snippets, rules, hosts_file, runbooks, data_dir) = self.library_local_parts();
        let job = move || {
            let local = Local::read(snippets, rules, hosts_file, runbooks, data_dir);
            candidates(&local, &tracked)
        };
        #[cfg(test)]
        if self.library.run_now {
            return self.library_message(Msg::Candidates(Arc::new(job())));
        }
        Task::perform(crate::updater::blocking(job), |result| {
            Message::Library(Msg::Candidates(Arc::new(result.unwrap_or_default())))
        })
    }
}

/// The own items no library holds, for "Add to library".
fn candidates(local: &Local, tracked: &BTreeSet<(Kind, String)>) -> Vec<page::Candidate> {
    {
        let mut out = Vec::new();
        let mut push = |kind: Kind, name: String, plugin: Option<String>| {
            if !tracked.contains(&tracked_key(kind, plugin.as_deref(), &name)) {
                out.push(page::Candidate { kind, name, plugin });
            }
        };
        for snippet in &local.snippets.list {
            push(Kind::Snippet, snippet.name.clone(), None);
        }
        for spec in &local.rules {
            push(Kind::Rule, spec.name.clone(), None);
        }
        if let Some((_, file)) = &local.hosts {
            for list in file.lists.iter().filter(|list| !list.device_only) {
                push(Kind::HostList, list.name.clone(), None);
            }
        }
        if let Some((_, entries)) = &local.info {
            for entry in entries {
                push(Kind::HostInfo, entry.name.clone(), None);
            }
        }
        if let Some(folder) = &local.runbooks {
            if let Ok((entries, _)) = crate::runbook::list(folder) {
                for entry in entries {
                    let file = entry
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default();
                    if runbook_name_ok(file) {
                        push(Kind::Runbook, file.to_owned(), None);
                    }
                }
            }
        }
        if let Some(dir) = &local.data_dir {
            for plugin in plugins_with_data(dir) {
                let Some(store) = local.store(&plugin) else {
                    continue;
                };
                for key in store.keys(layout::SHARED_PREFIX).unwrap_or_default() {
                    if layout::encode_key(&key).is_some() {
                        push(Kind::PluginData, key, Some(plugin.clone()));
                    }
                }
            }
        }
        out
    }
}

impl App {
    /// The settings page shows the libraries as they are now.
    pub(crate) fn library_page_refresh(&mut self) {
        if self.settings_dialog.is_none() {
            return;
        }
        let policy = crate::policy::current();
        let rows: Vec<page::Row> = self
            .library
            .libraries
            .iter()
            .map(|library| page::Row {
                id: library.id.clone(),
                name: library.name.clone(),
                url: library.url.clone(),
                branch: library.branch.clone(),
                fetch_at_start: library.fetch_at_start,
                status: self.library.status.get(&library.id).cloned(),
                refused: crate::library::allowed::refusal(policy, &library.url).map(str::to_owned),
                items: library
                    .items
                    .iter()
                    .filter_map(|(path, item)| {
                        Some(page::Item {
                            path: path.clone(),
                            kind: layout::kind_of(path)?,
                            name: item.local.clone(),
                            unpublished: item.base.is_none(),
                        })
                    })
                    .collect(),
            })
            .collect();
        let review = self.library.review.as_ref().map(|review| {
            let library = self.library.library(&review.id);
            let local = |path: &String| library.and_then(|l| l.items.get(path)).map(|i| &i.local);
            page::ReviewView {
                library: library.map(|l| l.name.clone()).unwrap_or_default(),
                incoming: review
                    .plan
                    .incoming
                    .iter()
                    .filter_map(|(path, change)| {
                        let kind = layout::kind_of(path)?;
                        let text = review.theirs.get(path).or_else(|| review.mine.get(path));
                        Some((kind, shown_name(kind, path, text, local(path)), *change))
                    })
                    .collect(),
                conflicts: review
                    .plan
                    .conflicts
                    .iter()
                    .filter_map(|conflict| {
                        let kind = layout::kind_of(&conflict.path)?;
                        let text = conflict.theirs.as_ref().or(conflict.mine.as_ref());
                        Some(page::ConflictView {
                            path: conflict.path.clone(),
                            kind,
                            name: shown_name(kind, &conflict.path, text, local(&conflict.path)),
                            mine: conflict.mine.is_some(),
                            theirs: conflict.theirs.is_some(),
                            choice: review.choices.get(&conflict.path).copied(),
                        })
                    })
                    .collect(),
            }
        });
        let outgoing = self.library.outgoing.as_ref().map(|outgoing| {
            let library = self.library.library(&outgoing.id);
            page::OutgoingView {
                library: library.map(|l| l.name.clone()).unwrap_or_default(),
                changes: outgoing
                    .changes
                    .iter()
                    .zip(&outgoing.include)
                    .filter_map(|((path, change), include)| {
                        let kind = layout::kind_of(path)?;
                        let local = library.and_then(|l| l.items.get(path)).map(|i| &i.local);
                        Some((
                            kind,
                            shown_name(kind, path, outgoing.mine.get(path), local),
                            *change,
                            *include,
                        ))
                    })
                    .collect(),
            }
        });
        let busy = self.library.busy.clone();
        let blocked = (!crate::library::allowed::enabled(policy))
            .then(|| tr("The system policy does not allow team libraries.").to_owned())
            .or_else(|| {
                self.library
                    .git
                    .is_none()
                    .then(|| GitError::NotInstalled.message())
            });
        if let Some(dialog) = &mut self.settings_dialog {
            let page = &mut dialog.library;
            page.rows = rows;
            page.review = review;
            page.outgoing = outgoing;
            page.busy = busy;
            page.blocked = blocked;
            page.presets = crate::library::allowed::urls(policy).unwrap_or_default();
            page.unreadable = self.library.bad;
            page.trim();
        }
        self.relay_library_refresh();
    }
}

/// The plugins with a data folder (a store) in `data_dir`.
fn plugins_with_data(data_dir: &Path) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(data_dir.join(kv::DIR)) else {
        return Vec::new();
    };
    let mut plugins: Vec<String> = read
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|name| crate::plugin::valid_name(name))
        .take(256)
        .collect();
    plugins.sort();
    plugins
}

#[cfg(test)]
mod tests;
