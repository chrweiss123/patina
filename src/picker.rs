// SPDX-License-Identifier: GPL-3.0-or-later
//! The host quick picker (Ctrl+Shift+H): a modal search over the hosts of all
//! enabled sources, with multi-selection and an optional user.
//!
//! This module holds the picker's state, its pure rules (filtering, highlight,
//! selection, group name, the typed host) and its view. `main.rs` opens it,
//! loads the hosts on a background thread and starts the chosen hosts through
//! `App::open_hosts`, which validates every host again and runs ssh/tsh
//! directly, without a shell.
//!
//! It also holds the rule that turns the foreground process of a pane into a
//! history entry (`seen_connection`, `connection_to_record`).
//!
//! A row whose host has documentation links in the host info (`host_info.rs`, matched like
//! the card of a host pane) shows a pill: one link opens on a click, several are listed below
//! the list to pick one. `main.rs` opens them like the card's links (checked again, only on a
//! click); presentation mode hides them.

use crate::present_view::{text, text_input};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, responsive, row, scrollable};
use iced::{Element, Length, Padding, Size};

use crate::fonts;
use crate::host_info::{Entry, Link};
use crate::hosts::lists::HostList;
use crate::hosts::{self, Connect, Host, SourceId};
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, dim, ButtonKind, PillKind};
use patina_ids::HostKey;
use patina_inventory::Inventory;

/// Most rows shown at once (the best matches); keeps typing fast with many hosts.
pub const MAX_ROWS: usize = 200;
/// Pitch of the rows in the list: the row (40) and the gap below it (2).
pub fn row_height() -> f32 {
    dim::list_row_height() + row_gap()
}
/// Rows moved by PageUp / PageDown.
const PAGE_ROWS: isize = 10;
/// Two clicks on the same row within this time open it.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Source id of the row offered for a typed host name.
pub const SOURCE_TYPED: &str = "typed";
/// Source id prefix of a paired device's row (its fingerprint follows): it opens the device's
/// kept shells (`remote/shells_app.rs`), never a connection to a host of that name.
pub const SOURCE_DEVICE: &str = "paired-device:";
/// Longest host note shown in a row (cut with "…").
const NOTE_CHARS: usize = 50;
/// Longest label of a documentation link shown in a pill (cut with "…").
const DOC_LABEL_CHARS: usize = 24;

/// Height of the panel (the list scrolls), its distance from the top edge and the
/// room kept at the other window edges (design pixels).
fn panel_height() -> f32 {
    dim::scaled(480.0)
}
/// Distance of the panel from the top edge in design pixels (scaled by the modal layer).
const PANEL_TOP: f32 = 104.0;
fn panel_margin() -> f32 {
    dim::scaled(24.0)
}
/// Gap below each row (part of the row pitch).
pub fn row_gap() -> f32 {
    dim::scaled(2.0)
}

/// What a background load found: the hosts, one line per source that failed, and the
/// subtitles and badges of the hosts whose source gave some (see `hosts::extra`).
pub type Found = (Vec<Host>, Vec<String>, Arc<hosts::extra::Extras>);

/// Messages of the picker's widgets.
#[derive(Clone, Debug)]
pub enum Msg {
    /// Text of the search field changed.
    Query(String),
    /// Text of the user field changed.
    User(String),
    /// Result of the background load: load id, then hosts, per-source errors and the
    /// extras of the hosts (or the error of the load itself).
    Loaded(u64, Result<Found, String>),
    /// Click on a row (index into the shown rows).
    Click(usize),
    /// The list was scrolled: offset and visible height.
    Scrolled { offset: f32, height: f32 },
    /// The documentation pill of a row (index into the shown rows).
    Docs(usize),
    /// A documentation link was clicked: what it shows and its address.
    OpenDoc(String, String),
    /// The "Connect" button.
    Connect,
    /// "Cancel" or a click beside the panel.
    Close,
}

/// What a key does in the picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCommand {
    /// Move the highlight by this many rows.
    Move(isize),
    /// Toggle the highlighted row's selection, then move by this many rows.
    Toggle(isize),
    Open,
    Close,
}

/// The picker's keys: Up/Down (PageUp/PageDown) move, Tab (Shift+Tab) toggles the
/// selection and moves down (up), Enter opens, Escape closes. Everything else
/// belongs to the input fields.
pub fn key_command(key: &Key, modifiers: Modifiers) -> Option<KeyCommand> {
    if modifiers.control() || modifiers.alt() {
        return None;
    }
    let Key::Named(named) = key else {
        return None;
    };
    Some(match named {
        Named::ArrowUp => KeyCommand::Move(-1),
        Named::ArrowDown => KeyCommand::Move(1),
        Named::PageUp => KeyCommand::Move(-PAGE_ROWS),
        Named::PageDown => KeyCommand::Move(PAGE_ROWS),
        Named::Tab if modifiers.shift() => KeyCommand::Toggle(-1),
        Named::Tab => KeyCommand::Toggle(1),
        Named::Enter => KeyCommand::Open,
        Named::Escape => KeyCommand::Close,
        _ => return None,
    })
}

/// Hosts to open, as `App::open_hosts` takes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    /// Group name (ignored for a single host).
    pub name: String,
    pub hosts: Vec<Host>,
    /// User override; `None` leaves it to the host or ssh.
    pub user: Option<String>,
}

/// The open picker.
#[derive(Debug)]
pub struct Picker {
    /// Identifiers of the input fields and the list (focus, scrolling).
    pub search_id: iced::widget::Id,
    pub user_id: iced::widget::Id,
    pub list_id: iced::widget::Id,
    /// Id of the load this picker waits for; older results are ignored.
    pub load_id: u64,
    pub query: String,
    pub user: String,
    /// All hosts of all sources; `None` while they are loading.
    hosts: Option<Vec<Host>>,
    /// One line per source that could not be loaded.
    pub errors: Vec<String>,
    /// The shown rows: the typed host (if any), then the best matches.
    rows: Vec<Host>,
    /// Whether `rows[0]` is the typed host.
    typed_row: bool,
    /// Index of the highlighted row.
    pub highlight: usize,
    /// Selected hosts, in the order they were selected.
    selected: Vec<Host>,
    last_click: Option<(usize, Instant)>,
    /// Scroll offset and visible height of the list.
    viewport: (f32, f32),
    /// The user's host notes, shown in the rows (not searched).
    notes: Arc<hosts::lists::Notes>,
    /// The subtitles and badges of the loaded hosts (plugin API 3).
    extras: Arc<hosts::extra::Extras>,
    /// Whether a connection type's program is installed (see `conntype::available`); tests
    /// set their own.
    available: fn(Connect) -> bool,
    /// Why the typed `mosh://` or `telnet://` host is not offered: its program is missing.
    missing: Option<String>,
    /// The host info entries and the saved host lists they may name (see `set_docs`).
    docs: Arc<Vec<Entry>>,
    doc_lists: Vec<HostList>,
    /// The documentation links of each shown row (empty: none).
    row_docs: Vec<Vec<Link>>,
    /// The row whose several links are listed below the list.
    docs_shown: Option<usize>,
    /// The inventory the first `n_inv` hosts come from, and where each is (by key): quick connect
    /// searches it with `Inventory::find` and shows the tags and groups of its rows as chips.
    inventory: Option<Arc<Inventory>>,
    inv_index: HashMap<String, usize>,
    inv_keys: Vec<String>,
    n_inv: usize,
    /// The inventory key of each shown row (none for others and the typed host).
    row_keys: Vec<Option<String>>,
}

/// Ids for the background loads.
static NEXT_LOAD: AtomicU64 = AtomicU64::new(1);

impl Picker {
    /// All hosts loaded so far (presentation mode masks their names).
    pub fn all_hosts(&self) -> &[Host] {
        self.hosts.as_deref().unwrap_or_default()
    }

    pub fn new() -> Self {
        let mut picker = Self {
            search_id: iced::widget::Id::unique(),
            user_id: iced::widget::Id::unique(),
            list_id: iced::widget::Id::unique(),
            load_id: NEXT_LOAD.fetch_add(1, Ordering::Relaxed),
            query: String::new(),
            user: String::new(),
            hosts: None,
            errors: Vec::new(),
            rows: Vec::new(),
            typed_row: false,
            highlight: 0,
            selected: Vec::new(),
            last_click: None,
            viewport: (0.0, 10.0 * row_height()),
            notes: Arc::default(),
            extras: Arc::default(),
            available: crate::conntype::available,
            missing: None,
            docs: Arc::default(),
            doc_lists: Vec::new(),
            row_docs: Vec::new(),
            docs_shown: None,
            inventory: None,
            inv_index: HashMap::new(),
            inv_keys: Vec::new(),
            n_inv: 0,
            row_keys: Vec::new(),
        };
        picker.refilter();
        picker
    }

    /// The inventory the leading hosts of the load come from: `keys[i]` is the key of host `i`.
    /// Call it before `loaded`.
    pub fn set_inventory(&mut self, inventory: Arc<Inventory>, keys: Vec<HostKey>) {
        self.n_inv = keys.len();
        self.inv_keys = keys.into_iter().map(|key| key.0).collect();
        self.inv_index = self
            .inv_keys
            .iter()
            .enumerate()
            .map(|(i, key)| (key.clone(), i))
            .collect();
        self.inventory = Some(inventory);
    }

    pub fn loading(&self) -> bool {
        self.hosts.is_none()
    }

    /// The host notes the rows show.
    pub fn set_notes(&mut self, notes: Arc<hosts::lists::Notes>) {
        self.notes = notes;
    }

    #[cfg(test)]
    pub fn notes(&self) -> &Arc<hosts::lists::Notes> {
        &self.notes
    }

    /// The note shown in the row of `host` (none for the typed host).
    fn note_of(&self, index: usize, host: &Host) -> Option<&str> {
        if self.has_typed_row() && index == 0 {
            return None;
        }
        self.notes.get(&host.name)
    }

    /// The host info entries whose documentation links the rows offer, with the saved host
    /// lists they may name (`host_info_app::lists_for`).
    pub fn set_docs(&mut self, docs: Arc<Vec<Entry>>, lists: Vec<HostList>) {
        self.docs = docs;
        self.doc_lists = lists;
        self.refilter();
    }

    /// The documentation links of the shown row `index` (none for the typed host and a paired
    /// device).
    pub fn doc_links(&self, index: usize) -> &[Link] {
        self.row_docs.get(index).map_or(&[], Vec::as_slice)
    }

    /// The row whose links are listed below the list, with its links.
    pub fn docs_shown(&self) -> Option<(usize, &[Link])> {
        let index = self.docs_shown?;
        let links = self.doc_links(index);
        (!links.is_empty()).then_some((index, links))
    }

    /// A click on the documentation pill of row `index`: its one link (to open), or with
    /// several the list of them shown below the list (a second click hides it).
    pub fn docs_click(&mut self, index: usize) -> Option<Link> {
        match self.doc_links(index) {
            [] => None,
            [link] => Some(link.clone()),
            _ => {
                self.docs_shown = (self.docs_shown != Some(index)).then_some(index);
                None
            }
        }
    }

    /// The subtitle and badge shown in the row of `host` (none for the typed host).
    fn extra_of(&self, index: usize, host: &Host) -> Option<&hosts::extra::Extra> {
        if self.has_typed_row() && index == 0 {
            return None;
        }
        self.extras.get(host)
    }

    /// The shown rows.
    pub fn rows(&self) -> &[Host] {
        &self.rows
    }

    /// Whether the first row is the typed host.
    pub fn has_typed_row(&self) -> bool {
        self.typed_row
    }

    pub fn selected(&self) -> &[Host] {
        &self.selected
    }

    pub fn is_selected(&self, host: &Host) -> bool {
        self.selected.contains(host)
    }

    /// Takes the result of the background load (only the one this picker waits for).
    pub fn loaded(&mut self, load_id: u64, result: Result<Found, String>) {
        if load_id != self.load_id {
            return;
        }
        match result {
            Ok((hosts, errors, extras)) => {
                self.hosts = Some(hosts);
                self.errors = errors;
                self.extras = extras;
            }
            Err(error) => {
                self.hosts = Some(Vec::new());
                self.extras = Arc::default();
                self.errors = vec![error];
            }
        }
        let highlighted = self.rows.get(self.highlight).cloned();
        self.refilter();
        // Keep the highlight on the same host if it is still there.
        self.highlight = highlighted
            .and_then(|host| self.rows.iter().position(|row| *row == host))
            .unwrap_or(0);
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.refilter();
        self.highlight = 0;
    }

    fn refilter(&mut self) {
        let all: &[Host] = self.hosts.as_deref().unwrap_or(&[]);
        let mut typed = typed_host(&self.query, all);
        // mosh or telnet that is not installed is not offered: the hint says why.
        self.missing = None;
        if let Some(host) = typed
            .as_ref()
            .filter(|host| !(self.available)(host.connect))
        {
            self.missing = crate::conntype::require_with(host.connect, false).err();
            typed = None;
        }
        self.typed_row = typed.is_some();
        // The inventory's hosts are found by `Inventory::find` (name, host name, tags, groups),
        // the others (history, serial consoles, paired devices) by the fuzzy search.
        let split = self.n_inv.min(all.len());
        let (own, others) = all.split_at(split);
        let mut matches: Vec<(&Host, Option<String>)> = Vec::new();
        match (&self.inventory, self.query.trim().is_empty()) {
            (Some(inventory), false) => {
                for found in inventory.find(&self.query) {
                    if let Some(&i) = self.inv_index.get(&found.key.0) {
                        matches.push((&all[i], Some(found.key.0.clone())));
                    }
                }
            }
            _ => {
                for (i, host) in own.iter().enumerate().take(MAX_ROWS) {
                    matches.push((host, self.inv_keys.get(i).cloned()));
                }
            }
        }
        matches.extend(
            hosts::search(&self.query, others)
                .into_iter()
                .map(|h| (h, None)),
        );
        let (rows, keys): (Vec<Host>, Vec<Option<String>>) = typed
            .into_iter()
            .map(|host| (host, None))
            .chain(matches.into_iter().map(|(h, k)| (h.clone(), k)))
            .take(MAX_ROWS)
            .unzip();
        self.rows = rows;
        self.row_keys = keys;
        self.highlight = self.highlight.min(self.rows.len().saturating_sub(1));
        self.row_docs = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, host)| {
                if (self.typed_row && index == 0) || is_device_row(host) {
                    return Vec::new();
                }
                doc_links_of(&self.docs, &self.doc_lists, &host.name)
            })
            .collect();
        self.docs_shown = None;
    }

    /// Moves the highlight, staying within the rows.
    pub fn move_highlight(&mut self, delta: isize) {
        let last = self.rows.len().saturating_sub(1);
        self.highlight = self.highlight.saturating_add_signed(delta).min(last);
    }

    /// Selects a row or removes it from the selection.
    pub fn toggle(&mut self, index: usize) {
        let Some(host) = self.rows.get(index) else {
            return;
        };
        match self.selected.iter().position(|known| known == host) {
            Some(position) => {
                self.selected.remove(position);
            }
            None => self.selected.push(host.clone()),
        }
    }

    /// A click on a row: highlights it and toggles its selection. Returns `true`
    /// for the second click of a double click, which opens the row.
    pub fn click(&mut self, index: usize, now: Instant) -> bool {
        let double = self.last_click.is_some_and(|(last, at)| {
            last == index && now.saturating_duration_since(at) <= DOUBLE_CLICK
        });
        self.highlight = index.min(self.rows.len().saturating_sub(1));
        if double {
            self.last_click = None;
            // The first click selected (or unselected) it; undo that.
            self.toggle(index);
            return true;
        }
        self.last_click = Some((index, now));
        self.toggle(index);
        false
    }

    /// The trimmed user field; `None` when empty.
    pub fn user_override(&self) -> Option<&str> {
        Some(self.user.trim()).filter(|user| !user.is_empty())
    }

    /// The user field is empty or a valid user name.
    pub fn user_ok(&self) -> bool {
        self.user_override().is_none_or(hosts::validate_user)
    }

    /// What Enter opens: the selection, or the highlighted row without one.
    /// `None` without a host or with an invalid user.
    pub fn open_request(&self) -> Option<Open> {
        if !self.user_ok() {
            return None;
        }
        let hosts = if self.selected.is_empty() {
            vec![self.rows.get(self.highlight)?.clone()]
        } else {
            self.selected.clone()
        };
        Some(Open {
            name: group_name(&hosts),
            hosts,
            user: self.user_override().map(str::to_owned),
        })
    }

    /// What a double click on row `index` opens: that host alone.
    pub fn open_row(&self, index: usize) -> Option<Open> {
        let host = self.rows.get(index)?.clone();
        if !self.user_ok() {
            return None;
        }
        Some(Open {
            name: group_name(std::slice::from_ref(&host)),
            hosts: vec![host],
            user: self.user_override().map(str::to_owned),
        })
    }

    /// Scroll offset and visible height of the list, as last known.
    pub fn viewport(&self) -> (f32, f32) {
        self.viewport
    }

    pub fn scrolled(&mut self, offset: f32, height: f32) {
        self.viewport = (offset, height);
    }

    /// The scroll offset that brings the highlighted row into view, if it is not.
    pub fn scroll_target(&self) -> Option<f32> {
        let (offset, height) = self.viewport;
        let top = self.highlight as f32 * row_height();
        if top < offset {
            Some(top)
        } else if top + row_height() > offset + height {
            Some((top + row_height() - height).max(0.0))
        } else {
            None
        }
    }
}

/// The documentation links of the host info entries that fit `host` (as the card of a host
/// pane that opens: the host alone), warnings' links first.
pub fn doc_links_of(entries: &[Entry], lists: &[HostList], host: &str) -> Vec<Link> {
    if entries.is_empty() {
        return Vec::new();
    }
    let mut target = crate::snippet_scope::Target::default();
    target.add_host(host);
    crate::host_info::matching(entries, &target, lists)
        .into_iter()
        .flat_map(|entry| entry.links.iter().cloned())
        .collect()
}

/// The label of a documentation link in a pill, cut to [`DOC_LABEL_CHARS`].
fn doc_label(link: &Link) -> String {
    let shown = link.shown();
    if shown.chars().count() <= DOC_LABEL_CHARS {
        return shown.to_owned();
    }
    let mut cut: String = shown.chars().take(DOC_LABEL_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// Name of a group of hosts: the list name when all come from the same host
/// list, otherwise "Hosts (N)".
pub fn group_name(hosts: &[Host]) -> String {
    if let Some(SourceId::List(name)) = hosts.first().map(|host| &host.source) {
        if hosts
            .iter()
            .all(|host| matches!(&host.source, SourceId::List(other) if other == name))
        {
            return name.clone();
        }
    }
    fill(
        tr("Hosts ({count})"),
        &[("count", &hosts.len().to_string())],
    )
}

/// The row offered for what was typed: `host` or `user@host` with a valid
/// host (and user) name that no source knows (with that user). `None` otherwise.
///
/// Another connection type is typed in front: `mosh://[user@]host`, `telnet://[user@]host`
/// with an optional `:port` (`telnet://[::1]:2323` for IPv6), `ssh://[user@]host[:port]`. Such a row
/// is offered even for a known host (the type is what was asked for).
pub fn typed_host(query: &str, known: &[Host]) -> Option<Host> {
    let query = query.trim();
    let (query, connect) = typed_connection(query)?;
    let (user, name) = match query.rsplit_once('@') {
        Some((user, name)) => (Some(user), name),
        None => (None, query),
    };
    if !hosts::validate_host(name) || user.is_some_and(|user| !hosts::validate_user(user)) {
        return None;
    }
    let exists = known.iter().any(|host| {
        host.name.eq_ignore_ascii_case(name) && (user.is_none() || host.user.as_deref() == user)
    });
    if exists && connect.is_none() {
        return None;
    }
    Some(Host {
        name: name.to_owned(),
        user: user.map(str::to_owned),
        source: SourceId::Other {
            id: SOURCE_TYPED.to_owned(),
            label: tr("typed").to_owned(),
        },
        connect: connect.unwrap_or_default(),
    })
}

/// The typed text without its `scheme://` and the connection the scheme stands for (`None`:
/// no scheme). A port is cut off the end of an ssh or telnet address (`host:port`,
/// `[v6]:port`; port 22 is plain ssh). `None` for an unknown scheme or an invalid port.
fn typed_connection(query: &str) -> Option<(&str, Option<Connect>)> {
    let Some((scheme, rest)) = query.split_once("://") else {
        return Some((query, None));
    };
    match scheme.to_ascii_lowercase().as_str() {
        "ssh" => {
            let (rest, port) = hosts::split_port(rest)?;
            let connect = match port {
                Some(port) if port != hosts::SSH_PORT => Connect::SshPort(port),
                _ => Connect::Ssh,
            };
            Some((rest, Some(connect)))
        }
        "mosh" => Some((rest, Some(Connect::Mosh))),
        "telnet" => {
            let (rest, port) = hosts::split_port(rest)?;
            Some((
                rest,
                Some(Connect::Telnet(port.unwrap_or(hosts::TELNET_PORT))),
            ))
        }
        _ => None,
    }
}

/// Loads the hosts of the enabled built-in sources (history, Teleport), the serial consoles and
/// the plugins' sources; the inventory's own hosts join in `InventoryApp::compose`. Blocks (files, `tsh` with
/// a timeout): only ever called on a background thread.
pub fn load(history: bool, teleport: bool, extra: Vec<Box<dyn hosts::HostSource>>) -> Found {
    let mut registry = hosts::Registry::with_builtin(|id| match id {
        hosts::SOURCE_HISTORY => history,
        hosts::SOURCE_TELEPORT => teleport,
        _ => false,
    });
    // The serial consoles (`serial.toml`), then the sources of plugins.
    registry.register(Box::new(crate::serial::Source::new()));
    for source in extra {
        registry.register(source);
    }
    let loaded = registry.load();
    (
        loaded.hosts,
        loaded
            .errors
            .iter()
            .map(hosts::SourceError::notice)
            .collect(),
        Arc::new(loaded.extras),
    )
}

/// An ssh or `tsh ssh` connection running in a pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub host: String,
    pub user: Option<String>,
    pub connect: Connect,
}

/// The connection a pane's foreground command line stands for, if any.
pub fn seen_connection(argv: &[String]) -> Option<Seen> {
    let (host, user, port) = hosts::ssh_endpoint(argv)?;
    let program = std::path::Path::new(argv.first()?).file_name()?.to_str()?;
    let connect = match (program, port) {
        ("tsh", _) => Connect::Tsh,
        (_, Some(port)) if port != hosts::SSH_PORT => Connect::SshPort(port),
        _ => Connect::Ssh,
    };
    Some(Seen {
        host,
        user,
        connect,
    })
}

/// Whether `host` is the row of a paired device (see [`SOURCE_DEVICE`]).
pub fn is_device_row(host: &Host) -> bool {
    matches!(&host.source, SourceId::Other { id, .. } if id.starts_with(SOURCE_DEVICE))
}

/// Records each connection of a pane once: `last` is what was seen in the pane
/// before, `current` what runs now. Returns the connection to add to the
/// history (a new one) and remembers it; when the connection ends, the next one
/// counts as new again, even to the same host.
pub fn connection_to_record(last: &mut Option<Seen>, current: Option<Seen>) -> Option<Seen> {
    if *last == current {
        return None;
    }
    *last = current.clone();
    current
}

fn panel_size(window: Size) -> Size {
    let top = dim::scaled(PANEL_TOP);
    Size::new(
        dim::picker_width().min((window.width - 2.0 * panel_margin()).max(0.0)),
        panel_height().min((window.height - top - panel_margin()).max(0.0)),
    )
}

/// The name split into runs, each flagged whether it matches the query (shown in
/// verdigris). Every whitespace-separated term is marked where it occurs as a
/// whole; a term that is only a scattered subsequence (fuzzy match) is marked
/// letter by letter.
pub fn match_spans(name: &str, query: &str) -> Vec<(String, bool)> {
    let chars: Vec<char> = name.chars().collect();
    let lower: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut marked = vec![false; chars.len()];
    for term in query.split_whitespace() {
        let term: Vec<char> = term
            .chars()
            .map(|c| c.to_lowercase().next().unwrap_or(c))
            .collect();
        if term.is_empty() || term.len() > lower.len() {
            continue;
        }
        let mut found = false;
        for start in 0..=lower.len() - term.len() {
            if lower[start..start + term.len()] == term[..] {
                marked[start..start + term.len()].fill(true);
                found = true;
            }
        }
        if !found {
            let mut next = 0;
            let mut hits = Vec::new();
            for &letter in &term {
                match lower[next..].iter().position(|&c| c == letter) {
                    Some(offset) => {
                        hits.push(next + offset);
                        next += offset + 1;
                    }
                    None => {
                        hits.clear();
                        break;
                    }
                }
            }
            for index in hits {
                marked[index] = true;
            }
        }
    }
    let mut spans: Vec<(String, bool)> = Vec::new();
    for (c, flag) in chars.into_iter().zip(marked) {
        match spans.last_mut() {
            Some((run, last)) if *last == flag => run.push(c),
            _ => spans.push((c.to_string(), flag)),
        }
    }
    spans
}

/// Colour family of a severity badge (`None` has no badge).
pub fn severity_kind(severity: hosts::extra::Severity) -> PillKind {
    match severity {
        hosts::extra::Severity::None => PillKind::Neutral,
        hosts::extra::Severity::Info => PillKind::Info,
        hosts::extra::Severity::Warning => PillKind::Copper,
        hosts::extra::Severity::Critical => PillKind::Live,
    }
}

/// Colour family of a source tag.
fn source_kind(source: &SourceId) -> PillKind {
    match source {
        SourceId::List(_) => PillKind::Copper,
        SourceId::Teleport => PillKind::Info,
        SourceId::SshConfig | SourceId::History | SourceId::Other { .. } => PillKind::Neutral,
    }
}

/// Most tag and group chips of a row.
const MAX_CHIPS: usize = 3;

impl Picker {
    fn row_view(&self, index: usize, host: &Host) -> Element<'_, Msg> {
        let highlighted = index == self.highlight;
        let selected = self.is_selected(host);
        let typed = self.has_typed_row() && index == 0;
        let t = theme::tokens();
        let name: Element<'_, Msg> = if typed && host.connect != Connect::Ssh {
            text(fill(
                tr("Connect to {host} with {kind}"),
                &[("host", &host.target()), ("kind", host.connect.kind())],
            ))
            .size(dim::font_ui())
            .into()
        } else if typed {
            text(fill(tr("Connect to {host}"), &[("host", &host.target())]))
                .size(dim::font_ui())
                .into()
        } else if is_device_row(host) {
            text(fill(tr("Kept shells on “{name}”"), &[("name", &host.name)]))
                .size(dim::font_ui())
                .into()
        } else {
            let runs = match_spans(&host.name, &self.query);
            // Masked as one name: a host split by the query's marks is still found.
            let shown = crate::present_view::shown_parts(runs.iter().map(|(run, _)| run.as_str()));
            let spans = runs.into_iter().zip(shown).map(|((_, hit), run)| {
                text(run)
                    .size(dim::font_mono())
                    .font(fonts::TERMINAL_FONT)
                    .color(if hit { t.verdigris_text } else { t.text })
                    .into()
            });
            row(spans).into()
        };
        let mut line = row![overlay::checkbox_mark(selected), name]
            .spacing(dim::space_l())
            .align_y(iced::Alignment::Center);
        if let (Some(user), false) = (&host.user, typed) {
            line = line.push(
                text(format!("· {user}"))
                    .size(dim::font_small())
                    .color(t.text_weak),
            );
        }
        if let Some(note) = self.note_of(index, host) {
            let (shown, _) = hosts::lists::shown_note(note, NOTE_CHARS);
            line = line.push(
                text(format!("· {shown}"))
                    .size(dim::font_small())
                    .color(t.text_weak)
                    .wrapping(text::Wrapping::None),
            );
        }
        let extra = self.extra_of(index, host);
        if let Some(subtitle) = extra.and_then(hosts::extra::Extra::subtitle_shown) {
            line = line.push(
                text(format!("· {subtitle}"))
                    .size(dim::font_small())
                    .color(t.text_weak)
                    .wrapping(text::Wrapping::None),
            );
        }
        let source = match &host.source {
            SourceId::SshConfig => "ssh".to_owned(),
            other => other.label(),
        };
        line = line.push(iced::widget::space::horizontal());
        if let Some((badge, severity)) =
            extra.and_then(|extra| Some((extra.badge()?, extra.severity)))
        {
            line = line.push(overlay::tag(badge, severity_kind(severity)));
        }
        // How the host is reached, when it is not ssh (a serial profile's source says it).
        if !matches!(host.connect, Connect::Ssh | Connect::Serial) {
            let kind = if host.connect.unencrypted() {
                PillKind::Live
            } else {
                PillKind::Neutral
            };
            line = line.push(overlay::tag(host.connect.kind().to_owned(), kind));
        }
        // The tags and groups of the inventory, as chips (hidden in presentation mode: they
        // may name customers or sites).
        if !crate::present_view::active() {
            for (chip, kind) in self.chips(index) {
                line = line.push(overlay::tag(chip, kind));
            }
        }
        line = line.push(overlay::tag(source, source_kind(&host.source)));
        // Documentation links: hidden in presentation mode (a link may name anything).
        let links = self.doc_links(index);
        if !links.is_empty() && !crate::present_view::active() {
            let label = match links {
                [link] => doc_label(link),
                _ => fill(tr("Docs ({count})"), &[("count", &links.len().to_string())]),
            };
            line = line.push(overlay::pill_button(
                label,
                PillKind::Info,
                Msg::Docs(index),
            ));
        }
        let row = button(container(line).center_y(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fixed(dim::list_row_height()))
            .padding([0.0, dim::space_m()])
            .on_press(Msg::Click(index))
            .style(overlay::row_style(highlighted, dim::radius_button_large()));
        // The pitch of the rows (`row_height()`) includes the gap below each.
        container(row)
            .padding(Padding {
                bottom: row_gap(),
                ..Padding::ZERO
            })
            .into()
    }

    /// The chips of the shown row `index`: its tags (neutral), then its groups (copper), at
    /// most [`MAX_CHIPS`] together.
    pub fn chips(&self, index: usize) -> Vec<(String, PillKind)> {
        let host = self
            .row_keys
            .get(index)
            .and_then(Option::as_deref)
            .zip(self.inventory.as_deref())
            .and_then(|(key, inventory)| inventory.get(&HostKey(key.to_owned())));
        let Some(host) = host else {
            return Vec::new();
        };
        host.tags
            .iter()
            .map(|tag| (format!("#{tag}"), PillKind::Neutral))
            .chain(
                host.groups
                    .iter()
                    .map(|group| (group.clone(), PillKind::Copper)),
            )
            .take(MAX_CHIPS)
            .collect()
    }

    /// The search field with its magnifier, and the user field.
    fn header(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let search = text_input(tr("Search hosts"), &self.query)
            .id(self.search_id.clone())
            .on_input(Msg::Query)
            .size(dim::font_heading())
            .padding(0)
            .width(Length::Fill)
            .style(overlay::bare_input_style);
        let user = text_input(tr("User (optional)"), &self.user)
            .id(self.user_id.clone())
            .on_input(Msg::User)
            .size(dim::font_small())
            .font(fonts::UI_MEDIUM)
            .padding(0)
            .width(Length::Fill)
            .style(overlay::bare_input_style);
        let user = container(user)
            .padding([0.0, dim::space_m()])
            .width(Length::Fixed(dim::scaled(170.0)))
            .height(Length::Fixed(dim::scaled(30.0)))
            .align_y(iced::alignment::Vertical::Center)
            .style(overlay::field_frame_style(dim::radius_button(), false));
        let line = row![
            icons::icon(Glyph::Search, t.verdigris_text, dim::scaled(18.0)),
            search,
            user
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        container(line)
            .padding([dim::space_l(), dim::space_xl()])
            .width(Length::Fill)
            .into()
    }

    fn panel(&self, size: Size, anim: f32) -> Element<'_, Msg> {
        let t = theme::tokens();
        let mut content = column![self.header(), overlay::divider()];

        let mut status: Vec<Element<'_, Msg>> = Vec::new();
        if self.loading() {
            status.push(overlay::hint(tr("Loading hosts…")));
        }
        for error in &self.errors {
            status.push(overlay::hint(error.clone()));
        }
        if let Some(missing) = &self.missing {
            status.push(overlay::hint(missing.clone()));
        }
        if !self.user_ok() {
            status.push(overlay::hint_colored(tr("Invalid user name"), t.live_text));
        }
        if !status.is_empty() {
            content = content.push(
                container(column(status).spacing(dim::space_xxs()))
                    .padding([dim::space_s(), dim::space_xl()]),
            );
        }

        let list: Element<'_, Msg> = if self.rows().is_empty() && !self.loading() {
            container(
                text(tr("No matching hosts"))
                    .size(dim::font_ui())
                    .color(t.text_tertiary),
            )
            .padding(dim::space_xl())
            .height(Length::Fill)
            .into()
        } else {
            let rows = column(
                self.rows()
                    .iter()
                    .enumerate()
                    .map(|(index, host)| self.row_view(index, host)),
            );
            scrollable(
                container(rows)
                    .padding(Padding {
                        right: dim::space_l(),
                        ..Padding::ZERO
                    })
                    .width(Length::Fill),
            )
            .direction(theme::scroll_vertical())
            .id(self.list_id.clone())
            .on_scroll(|viewport| Msg::Scrolled {
                offset: viewport.absolute_offset().y,
                height: viewport.bounds().height,
            })
            .height(Length::Fill)
            .into()
        };
        content = content.push(
            container(list)
                .padding([dim::space_s(), dim::space_m()])
                .height(Length::Fill),
        );
        if let Some(docs) = self.docs_view() {
            content = content.push(overlay::divider()).push(docs);
        }

        let hints = row![
            overlay::key_hint("↑↓", tr("move")),
            overlay::key_hint("Tab", tr("select")),
            overlay::key_hint("Enter", tr("connect")),
        ]
        .spacing(dim::scaled(14.0));
        let count: Element<'_, Msg> = if self.selected().is_empty() {
            iced::widget::Space::new().into()
        } else {
            text(fill(
                tr("{count} selected"),
                &[("count", &self.selected().len().to_string())],
            ))
            .size(dim::font_small())
            .color(t.text_icon)
            .into()
        };
        let can_open = self.open_request().is_some();
        let footer = row![
            hints,
            iced::widget::space::horizontal(),
            count,
            overlay::compact_action(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Close)),
            overlay::compact_action(
                tr("Connect"),
                ButtonKind::Primary,
                can_open.then_some(Msg::Connect)
            ),
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        let footer = container(footer)
            .padding([dim::space_m(), dim::space_xl()])
            .width(Length::Fill)
            .style(overlay::footer_style(CardKind::Panel.radius()));
        content = content.push(overlay::divider()).push(footer);

        overlay::card(content, CardKind::Panel, anim)
            .width(Length::Fixed(size.width))
            .height(Length::Fixed(size.height))
            .into()
    }

    /// The links of the row whose documentation pill was clicked, to pick one (none in
    /// presentation mode).
    fn docs_view(&self) -> Option<Element<'_, Msg>> {
        let (index, links) = self.docs_shown()?;
        if crate::present_view::active() {
            return None;
        }
        let host = &self.rows.get(index)?.name;
        let mut items: Vec<Element<'_, Msg>> = vec![overlay::hint(fill(
            tr("Documentation for {host}:"),
            &[("host", host)],
        ))];
        items.extend(links.iter().map(|link| {
            overlay::pill_button(
                doc_label(link),
                PillKind::Info,
                Msg::OpenDoc(link.shown().to_owned(), link.url.clone()),
            )
        }));
        Some(
            container(
                row(items)
                    .spacing(dim::space_s())
                    .align_y(iced::Alignment::Center)
                    .wrap(),
            )
            .padding([dim::space_s(), dim::space_xl()])
            .width(Length::Fill)
            .into(),
        )
    }

    /// The modal picker over the whole window.
    pub fn view(&self, anim: f32) -> Element<'_, Msg> {
        responsive(move |window| {
            let panel = self.panel(panel_size(window), anim);
            // A click beside the panel closes it.
            overlay::modal(panel, Place::Top(PANEL_TOP), Some(Msg::Close), anim)
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str, user: Option<&str>, source: SourceId) -> Host {
        Host {
            name: name.to_owned(),
            user: user.map(str::to_owned),
            source,
            connect: Connect::Ssh,
        }
    }

    fn list(name: &str) -> SourceId {
        SourceId::List(name.to_owned())
    }

    fn loaded_picker(hosts: Vec<Host>) -> Picker {
        let mut picker = Picker::new();
        let id = picker.load_id;
        picker.loaded(id, Ok((hosts, Vec::new(), Arc::default())));
        picker
    }

    fn sample() -> Vec<Host> {
        vec![
            host("web01", None, SourceId::History),
            host("dns-live-01", Some("root"), list("DNS live")),
            host("dns-live-02", None, list("DNS live")),
            host("dns-test-01", None, SourceId::SshConfig),
            host("mail", Some("admin"), SourceId::Teleport),
        ]
    }

    fn names(picker: &Picker) -> Vec<&str> {
        picker.rows().iter().map(|h| h.name.as_str()).collect()
    }

    #[test]
    fn loading_then_filtering() {
        let mut picker = Picker::new();
        assert!(picker.loading());
        assert!(picker.rows().is_empty());
        // A result for another (older) load is ignored.
        picker.loaded(
            picker.load_id + 1000,
            Ok((sample(), Vec::new(), Arc::default())),
        );
        assert!(picker.loading());
        let id = picker.load_id;
        picker.loaded(
            id,
            Ok((
                sample(),
                vec!["Teleport: not logged in".into()],
                Arc::default(),
            )),
        );
        assert!(!picker.loading());
        assert_eq!(picker.errors, ["Teleport: not logged in"]);
        assert_eq!(
            names(&picker),
            ["web01", "dns-live-01", "dns-live-02", "dns-test-01", "mail"]
        );
        // "dns" is itself a valid host name no source knows: offered first.
        picker.set_query("dns".into());
        assert_eq!(
            names(&picker),
            ["dns", "dns-live-01", "dns-live-02", "dns-test-01"]
        );
        assert!(picker.has_typed_row());
        picker.set_query("live 02".into());
        assert!(!picker.has_typed_row());
        assert_eq!(names(&picker), ["dns-live-02"]);
        // A failed load is an error line, not a crash.
        let mut failed = Picker::new();
        let id = failed.load_id;
        failed.loaded(id, Err("aborted".into()));
        assert!(!failed.loading() && failed.rows().is_empty());
        assert_eq!(failed.errors, ["aborted"]);
    }

    #[test]
    fn rows_show_the_subtitle_and_badge_of_their_host() {
        use hosts::extra::{Extra, Severity};
        let _ = crate::view::measure_cell(14.0);
        let alarm = host(
            "alarm1",
            None,
            SourceId::Other {
                id: "plugin:alarms".into(),
                label: "Alarms".into(),
            },
        );
        let mut extras = hosts::extra::Extras::new();
        extras.insert(
            alarm.clone(),
            Extra::new(Some("3 open alarms"), Severity::Critical, Some("2 crit")).unwrap(),
        );
        let mut picker = Picker::new();
        let id = picker.load_id;
        picker.loaded(id, Ok((vec![alarm.clone()], Vec::new(), Arc::new(extras))));
        crate::present_view::start_recording();
        let _ = picker.row_view(0, &alarm);
        let shown = crate::present_view::take_shown();
        assert!(
            shown.iter().any(|text| text == "· 3 open alarms"),
            "{shown:?}"
        );
        assert!(shown.iter().any(|text| text == "2 crit"), "{shown:?}");
        assert_eq!(severity_kind(Severity::Critical), PillKind::Live);
        // A failed load forgets them.
        let id = picker.load_id;
        picker.loaded(id, Err("aborted".into()));
        assert!(picker.extras.is_empty());
    }

    #[test]
    fn presentation_mode_masks_a_name_split_by_the_query_marks() {
        let _ = crate::view::measure_cell(14.0);
        let bastion = host("bastion", None, SourceId::SshConfig);
        let mut picker = Picker::new();
        let id = picker.load_id;
        picker.loaded(id, Ok((vec![bastion.clone()], Vec::new(), Arc::default())));
        picker.set_query("o".into());
        let masker = crate::present::Masker::new(
            &crate::modules::case::evidence::redact::Category::ALL,
            &[],
            vec!["bastion".into()],
            vec![],
        );
        crate::present_view::set(Some(std::rc::Rc::new(masker)));
        crate::present_view::start_recording();
        let at = picker
            .rows()
            .iter()
            .position(|row| *row == bastion)
            .unwrap();
        let _ = picker.row_view(at, &bastion);
        let shown = crate::present_view::take_shown();
        crate::present_view::set(None);
        // Without the masking as one name the runs were "basti", "o", "n".
        assert!(
            shown.iter().all(|text| !text.contains("basti")),
            "{shown:?}"
        );
    }

    #[test]
    fn presentation_mode_masks_a_subtitle_before_it_is_cut() {
        use hosts::extra::{Extra, Severity, MAX_SUBTITLE_CHARS};
        let _ = crate::view::measure_cell(14.0);
        let alarm = host(
            "alarm1",
            None,
            SourceId::Other {
                id: "plugin:alarms".into(),
                label: "Alarms".into(),
            },
        );
        let mut extras = hosts::extra::Extras::new();
        let subtitle = format!("{} bastion", "x".repeat(MAX_SUBTITLE_CHARS - 5));
        extras.insert(
            alarm.clone(),
            Extra::new(Some(&subtitle), Severity::None, None).unwrap(),
        );
        let mut picker = Picker::new();
        let id = picker.load_id;
        picker.loaded(id, Ok((vec![alarm.clone()], Vec::new(), Arc::new(extras))));
        let masker = crate::present::Masker::new(
            &crate::modules::case::evidence::redact::Category::ALL,
            &[],
            vec!["bastion".into()],
            vec![],
        );
        crate::present_view::set(Some(std::rc::Rc::new(masker)));
        crate::present_view::start_recording();
        let _ = picker.row_view(0, &alarm);
        let shown = crate::present_view::take_shown();
        crate::present_view::set(None);
        assert!(shown.iter().any(|text| text.contains("xxx")), "{shown:?}");
        assert!(shown.iter().all(|text| !text.contains("bas")), "{shown:?}");
    }

    #[test]
    fn rows_show_the_note_of_their_host() {
        let _ = crate::view::measure_cell(14.0);
        let mut picker = loaded_picker(sample());
        assert_eq!(picker.note_of(0, &picker.rows()[0]), None);
        let note = |host: &str, text: &str| hosts::lists::HostNote {
            host: host.into(),
            text: text.into(),
        };
        picker.set_notes(Arc::new(hosts::lists::Notes::new(&[
            note("WEB01", "Primary web server"),
            note("dns", "a host no source knows"),
            note("mail", "long ".repeat(30).as_str()),
        ])));
        let rows = picker.rows().to_vec();
        assert_eq!(picker.note_of(0, &rows[0]), Some("Primary web server"));
        assert_eq!(picker.note_of(1, &rows[1]), None);
        let _ = picker.row_view(4, &rows[4]);
        // The row offered for a typed host shows no note.
        picker.set_query("dns".into());
        assert!(picker.has_typed_row());
        let typed = picker.rows()[0].clone();
        assert_eq!(picker.note_of(0, &typed), None);
        for (index, host) in picker.rows().iter().enumerate() {
            let _ = picker.row_view(index, host);
        }
    }

    /// Host info with links for `web-*` (two, a warning) and `dns-live-01` (one), and a
    /// note without links for `mail`.
    const DOCS: &str = "version = 1\n\n[[info]]\nname = \"Web\"\nhosts = [\"web*\"]\n\
        level = \"warning\"\ntext = \"x\"\n\
        links = [\"Runbook https://wiki.example.org/web\", \"https://docs.example.org\"]\n\n\
        [[info]]\nname = \"DNS\"\nhosts = [\"DNS-LIVE-01\"]\ntext = \"y\"\n\
        links = [\"A very long label for the DNS documentation https://dns.example.org\"]\n\n\
        [[info]]\nname = \"Mail\"\nhosts = [\"mail\"]\ntext = \"no links\"\n";

    fn docs_picker() -> Picker {
        let mut picker = loaded_picker(sample());
        let parsed = crate::host_info::parse(DOCS);
        assert_eq!(parsed.dropped, 0, "{parsed:?}");
        picker.set_docs(Arc::new(parsed.entries), Vec::new());
        picker
    }

    fn row_index(picker: &Picker, name: &str) -> usize {
        picker
            .rows()
            .iter()
            .position(|host| host.name == name)
            .unwrap()
    }

    #[test]
    fn rows_offer_the_documentation_links_of_their_host() {
        let _ = crate::view::measure_cell(14.0);
        let mut picker = docs_picker();
        let urls = |picker: &Picker, name: &str| -> Vec<String> {
            let index = row_index(picker, name);
            picker
                .doc_links(index)
                .iter()
                .map(|link| link.url.clone())
                .collect()
        };
        assert_eq!(
            urls(&picker, "web01"),
            ["https://wiki.example.org/web", "https://docs.example.org"]
        );
        assert_eq!(urls(&picker, "dns-live-01"), ["https://dns.example.org"]);
        assert!(urls(&picker, "dns-live-02").is_empty());
        assert!(urls(&picker, "mail").is_empty());
        // One link: the click opens it.
        let dns = row_index(&picker, "dns-live-01");
        let link = picker.docs_click(dns).unwrap();
        assert_eq!(link.url, "https://dns.example.org");
        assert_eq!(picker.docs_shown(), None);
        // Several: the click lists them below the list, a second click hides them.
        let web = row_index(&picker, "web01");
        assert_eq!(picker.docs_click(web), None);
        let (shown, links) = picker.docs_shown().unwrap();
        assert_eq!((shown, links.len()), (web, 2));
        for (index, host) in picker.rows().iter().enumerate() {
            let _ = picker.row_view(index, host);
        }
        let _ = picker.docs_view();
        assert_eq!(picker.docs_click(web), None);
        assert_eq!(picker.docs_shown(), None);
        // No links: nothing.
        let mail = row_index(&picker, "mail");
        assert_eq!(picker.docs_click(mail), None);
        assert_eq!(picker.docs_shown(), None);
        // Typing again closes the list (the rows change).
        assert_eq!(picker.docs_click(web), None);
        picker.set_query("web".into());
        assert_eq!(picker.docs_shown(), None);
    }

    #[test]
    fn the_typed_row_has_no_documentation_and_labels_are_cut() {
        let mut picker = docs_picker();
        picker.set_query("web-99".into());
        assert!(picker.has_typed_row());
        assert!(picker.doc_links(0).is_empty());
        assert_eq!(picker.docs_click(0), None);
        // Without host info nothing is matched at all.
        assert!(doc_links_of(&[], &[], "web01").is_empty());
        let long = crate::host_info::Link {
            label: "A very long label for the DNS documentation".into(),
            url: "https://dns.example.org".into(),
        };
        let label = doc_label(&long);
        assert_eq!(label.chars().count(), DOC_LABEL_CHARS);
        assert!(label.ends_with('…'));
        let short = crate::host_info::Link {
            label: String::new(),
            url: "https://x.org".into(),
        };
        assert_eq!(doc_label(&short), "https://x.org");
    }

    #[test]
    fn presentation_mode_hides_the_documentation_list() {
        let _ = crate::view::measure_cell(14.0);
        let mut picker = docs_picker();
        let web = row_index(&picker, "web01");
        assert_eq!(picker.docs_click(web), None);
        assert!(picker.docs_view().is_some());
        let masker = crate::present::Masker::new(
            &crate::modules::case::evidence::redact::Category::ALL,
            &[],
            vec![],
            vec![],
        );
        crate::present_view::set(Some(std::rc::Rc::new(masker)));
        crate::present_view::start_recording();
        let hidden = picker.docs_view().is_none();
        let dns = row_index(&picker, "dns-live-01");
        let _ = picker.row_view(web, &picker.rows()[web]);
        let _ = picker.row_view(dns, &picker.rows()[dns]);
        let shown = crate::present_view::take_shown();
        crate::present_view::set(None);
        assert!(hidden);
        assert!(
            shown
                .iter()
                .all(|text| !text.contains("Docs") && !text.contains("A very long")),
            "{shown:?}"
        );
    }

    #[test]
    fn rows_are_capped() {
        let many: Vec<Host> = (0..500)
            .map(|i| host(&format!("h{i}"), None, SourceId::History))
            .collect();
        let picker = loaded_picker(many);
        assert_eq!(picker.rows().len(), MAX_ROWS);
    }

    #[test]
    fn highlight_moves_within_the_rows() {
        let mut picker = loaded_picker(sample());
        assert_eq!(picker.highlight, 0);
        picker.move_highlight(-1);
        assert_eq!(picker.highlight, 0);
        picker.move_highlight(2);
        assert_eq!(picker.highlight, 2);
        picker.move_highlight(100);
        assert_eq!(picker.highlight, 4);
        // A new query starts at the top again.
        picker.set_query("d".into());
        assert_eq!(picker.highlight, 0);
        picker.set_query("nothing-matches-this-x".into());
        assert_eq!(picker.highlight, 0);
        picker.move_highlight(1);
        assert_eq!(picker.highlight, 0);
    }

    #[test]
    fn selection_toggles_and_decides_what_opens() {
        let mut picker = loaded_picker(sample());
        // Without a selection Enter opens the highlighted host.
        picker.move_highlight(3);
        let open = picker.open_request().unwrap();
        assert_eq!(open.hosts.len(), 1);
        assert_eq!(open.hosts[0].name, "dns-test-01");
        assert_eq!(open.user, None);

        picker.toggle(1);
        picker.toggle(2);
        picker.toggle(0);
        picker.toggle(0);
        assert_eq!(picker.selected().len(), 2);
        // The selection survives a new query, also for hosts no longer shown.
        picker.set_query("mail".into());
        picker.toggle(0);
        let open = picker.open_request().unwrap();
        let chosen: Vec<&str> = open.hosts.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(chosen, ["dns-live-01", "dns-live-02", "mail"]);
        assert_eq!(open.name, "Hosts (3)");
        // Out of range: nothing.
        picker.toggle(99);
        assert_eq!(picker.selected().len(), 3);
    }

    #[test]
    fn user_field_overrides_and_must_be_valid() {
        let mut picker = loaded_picker(sample());
        picker.user = "  deploy ".into();
        assert_eq!(
            picker.open_request().unwrap().user.as_deref(),
            Some("deploy")
        );
        picker.user = "   ".into();
        assert_eq!(picker.open_request().unwrap().user, None);
        for bad in ["-oProxyCommand=x", "a b", "$(id)"] {
            picker.user = bad.into();
            assert!(!picker.user_ok());
            assert!(picker.open_request().is_none(), "{bad}");
            assert!(picker.open_row(0).is_none(), "{bad}");
        }
    }

    #[test]
    fn group_names() {
        let a = host("a", None, list("DNS live"));
        let b = host("b", None, list("DNS live"));
        let c = host("c", None, list("Other"));
        let d = host("d", None, SourceId::History);
        assert_eq!(group_name(&[a.clone(), b.clone()]), "DNS live");
        assert_eq!(group_name(&[a.clone(), c]), "Hosts (2)");
        assert_eq!(group_name(&[a, b, d.clone()]), "Hosts (3)");
        assert_eq!(group_name(&[d.clone(), d]), "Hosts (2)");
        assert_eq!(group_name(&[]), "Hosts (0)");
    }

    #[test]
    fn typed_host_row() {
        let mut picker = loaded_picker(sample());
        picker.set_query("db7.example.org".into());
        assert!(picker.has_typed_row());
        assert_eq!(picker.rows()[0].name, "db7.example.org");
        assert_eq!(picker.rows()[0].source.id(), SOURCE_TYPED);
        let open = picker.open_request().unwrap();
        assert_eq!(open.hosts[0].name, "db7.example.org");
        // Known hosts are not offered again (case-insensitive).
        picker.set_query("WEB01".into());
        assert!(!picker.has_typed_row());
        assert_eq!(names(&picker), ["web01"]);
        // user@host for a known host without that user is offered.
        picker.set_query("root@web01".into());
        assert!(picker.has_typed_row());
        assert_eq!(picker.rows()[0].user.as_deref(), Some("root"));
        picker.set_query("root@dns-live-01".into());
        assert!(!picker.has_typed_row());
        // Invalid queries never become a host.
        for bad in [
            "-oProxyCommand=sh",
            "a b",
            "a;b",
            "$(id)",
            "host:22",
            "-l@x",
            "bad user@x",
            "",
            "   ",
        ] {
            assert!(typed_host(bad, &[]).is_none(), "{bad:?}");
        }
        // Other connection types are typed in front, also for known hosts.
        picker.available = |_| true;
        for (query, name, user, connect) in [
            ("mosh://root@web01", "web01", Some("root"), Connect::Mosh),
            ("telnet://sw01", "sw01", None, Connect::Telnet(23)),
            (
                "TELNET://admin@sw01:2001",
                "sw01",
                Some("admin"),
                Connect::Telnet(2001),
            ),
            ("telnet://[::1]:2323", "[::1]", None, Connect::Telnet(2323)),
            ("telnet://fe80::1", "fe80::1", None, Connect::Telnet(23)),
            ("ssh://web01", "web01", None, Connect::Ssh),
            ("ssh://web01:22", "web01", None, Connect::Ssh),
            (
                "ssh://root@web01:2222",
                "web01",
                Some("root"),
                Connect::SshPort(2222),
            ),
            ("ssh://[::1]:2222", "[::1]", None, Connect::SshPort(2222)),
            ("ssh://[::1]", "[::1]", None, Connect::Ssh),
            ("ssh://::1", "::1", None, Connect::Ssh),
        ] {
            picker.set_query(query.into());
            assert!(picker.has_typed_row(), "{query}");
            let row = &picker.rows()[0];
            assert_eq!(
                (row.name.as_str(), row.user.as_deref(), row.connect),
                (name, user, connect),
                "{query}"
            );
        }
        for bad in [
            "rsh://web01",
            "telnet://sw01:0",
            "telnet://sw01:99999",
            "telnet://sw01:",
            "telnet://-x",
            "mosh://-oProxyCommand=x",
            "mosh://a b",
            "telnet://[::1]:x",
            "ssh://web01:0",
            "ssh://web01:65536",
            "ssh://web01:",
            "ssh://web01:-1",
            "ssh://web01:22x",
            "ssh://[::1]:x",
            "ssh://[::1]2222",
            "ssh://-oProxyCommand=x:22",
            "ssh://a:b:c@web01",
        ] {
            assert!(typed_host(bad, &[]).is_none(), "{bad:?}");
        }
        // mosh without its program: no row, and the hint says why.
        picker.available = |connect| connect != Connect::Mosh;
        picker.set_query("mosh://web01".into());
        assert!(!picker.has_typed_row());
        assert!(picker
            .missing
            .as_deref()
            .is_some_and(|text| text.contains("mosh")));
        picker.set_query("telnet://web01".into());
        assert!(picker.has_typed_row() && picker.missing.is_none());
        // While loading, a typed host can be opened right away.
        let mut loading = Picker::new();
        loading.set_query("new-host".into());
        assert_eq!(names(&loading), ["new-host"]);
        assert!(loading.open_request().is_some());
    }

    #[test]
    fn click_toggles_and_double_click_opens_the_row() {
        let mut picker = loaded_picker(sample());
        let t0 = Instant::now();
        assert!(!picker.click(2, t0));
        assert_eq!(picker.highlight, 2);
        assert_eq!(picker.selected().len(), 1);
        // Same row again quickly: a double click, the row opens and the selection is as before.
        assert!(picker.click(2, t0 + Duration::from_millis(200)));
        assert!(picker.selected().is_empty());
        assert_eq!(picker.open_row(2).unwrap().hosts[0].name, "dns-live-02");
        // Slow second click or another row: plain toggles.
        assert!(!picker.click(1, t0 + Duration::from_secs(5)));
        assert!(!picker.click(1, t0 + Duration::from_secs(10)));
        assert!(!picker.click(3, t0 + Duration::from_millis(10_100)));
        assert_eq!(picker.selected().len(), 1);
    }

    #[test]
    fn keys() {
        let none = Modifiers::empty();
        assert_eq!(
            key_command(&Key::Named(Named::ArrowDown), none),
            Some(KeyCommand::Move(1))
        );
        assert_eq!(
            key_command(&Key::Named(Named::ArrowUp), none),
            Some(KeyCommand::Move(-1))
        );
        assert_eq!(
            key_command(&Key::Named(Named::Tab), none),
            Some(KeyCommand::Toggle(1))
        );
        assert_eq!(
            key_command(&Key::Named(Named::Tab), Modifiers::SHIFT),
            Some(KeyCommand::Toggle(-1))
        );
        assert_eq!(
            key_command(&Key::Named(Named::Enter), none),
            Some(KeyCommand::Open)
        );
        assert_eq!(
            key_command(&Key::Named(Named::Escape), none),
            Some(KeyCommand::Close)
        );
        // Typing and the input fields' own keys are not picker commands.
        assert_eq!(key_command(&Key::Named(Named::Space), none), None);
        assert_eq!(key_command(&Key::Character("a".into()), none), None);
        assert_eq!(key_command(&Key::Named(Named::Backspace), none), None);
        assert_eq!(key_command(&Key::Named(Named::Tab), Modifiers::CTRL), None);
    }

    #[test]
    fn matching_letters_are_marked() {
        let spans = |name: &str, query: &str| match_spans(name, query);
        assert_eq!(spans("web01", ""), [("web01".to_owned(), false)]);
        assert_eq!(
            spans("dns-live-rec-01", "dns live"),
            [
                ("dns".to_owned(), true),
                ("-".to_owned(), false),
                ("live".to_owned(), true),
                ("-rec-01".to_owned(), false)
            ]
        );
        // Case does not matter; every occurrence is marked.
        assert_eq!(
            spans("Web-web", "WEB"),
            [
                ("Web".to_owned(), true),
                ("-".to_owned(), false),
                ("web".to_owned(), true)
            ]
        );
        // A scattered (fuzzy) term marks its letters one by one.
        assert_eq!(
            spans("db-prod", "dpd"),
            [
                ("d".to_owned(), true),
                ("b-".to_owned(), false),
                ("p".to_owned(), true),
                ("ro".to_owned(), false),
                ("d".to_owned(), true)
            ]
        );
        // No match, nothing marked; the runs always add up to the name.
        assert_eq!(spans("abc", "xyz"), [("abc".to_owned(), false)]);
        assert_eq!(
            spans("grüße.example", "grü")
                .iter()
                .map(|(run, _)| run.as_str())
                .collect::<String>(),
            "grüße.example"
        );
    }

    #[test]
    fn row_pitch_includes_the_gap() {
        assert_eq!(dim::list_row_height() + row_gap(), row_height());
    }

    #[test]
    fn scrolling_keeps_the_highlight_visible() {
        let many: Vec<Host> = (0..50)
            .map(|i| host(&format!("h{i}"), None, SourceId::History))
            .collect();
        let mut picker = loaded_picker(many);
        picker.scrolled(0.0, 5.0 * row_height());
        assert_eq!(picker.scroll_target(), None);
        picker.move_highlight(5);
        assert_eq!(picker.scroll_target(), Some(row_height()));
        picker.scrolled(10.0 * row_height(), 5.0 * row_height());
        assert_eq!(picker.scroll_target(), Some(5.0 * row_height()));
    }

    fn argv(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn connections_are_recognised() {
        assert_eq!(
            seen_connection(&argv("ssh -l root web01")),
            Some(Seen {
                host: "web01".into(),
                user: Some("root".into()),
                connect: Connect::Ssh
            })
        );
        assert_eq!(
            seen_connection(&argv("/usr/bin/tsh ssh node1")),
            Some(Seen {
                host: "node1".into(),
                user: None,
                connect: Connect::Tsh
            })
        );
        for (line, connect) in [
            ("ssh -p 2222 web01", Connect::SshPort(2222)),
            ("ssh ssh://web01:2222", Connect::SshPort(2222)),
            ("ssh -p 22 web01", Connect::Ssh),
        ] {
            assert_eq!(
                seen_connection(&argv(line)).map(|seen| (seen.host, seen.connect)),
                Some(("web01".to_owned(), connect)),
                "{line}"
            );
        }
        assert_eq!(seen_connection(&argv("ssh -p 99999 web01")), None);
        assert_eq!(seen_connection(&argv("bash")), None);
        assert_eq!(seen_connection(&argv("ssh -- -oProxyCommand=x")), None);
        assert_eq!(seen_connection(&[]), None);
    }

    #[test]
    fn each_connection_is_recorded_once() {
        let web = Some(Seen {
            host: "web01".into(),
            user: None,
            connect: Connect::Ssh,
        });
        let db = Some(Seen {
            host: "db".into(),
            user: Some("root".into()),
            connect: Connect::Ssh,
        });
        let mut last = None;
        // Nothing runs: nothing to record.
        assert_eq!(connection_to_record(&mut last, None), None);
        // A new connection is recorded once, not on every tick.
        assert_eq!(connection_to_record(&mut last, web.clone()), web);
        assert_eq!(connection_to_record(&mut last, web.clone()), None);
        assert_eq!(connection_to_record(&mut last, web.clone()), None);
        // Another host straight away (ssh from ssh's shell is not seen; a new ssh is).
        assert_eq!(connection_to_record(&mut last, db.clone()), db);
        // After the connection ended, the same host counts again.
        assert_eq!(connection_to_record(&mut last, None), None);
        assert_eq!(last, None);
        assert_eq!(connection_to_record(&mut last, db.clone()), db);
    }

    #[test]
    fn inventory_hosts_are_found_by_tag_and_group_and_show_chips() {
        use crate::inventory_app::InventoryApp;
        use crate::inventory_store::StoredHost;
        let mut app = InventoryApp::open(None, None);
        for name in ["web01", "web02", "db01"] {
            app.add_manual(StoredHost {
                name: name.into(),
                ..StoredHost::default()
            })
            .unwrap();
        }
        let prod: std::collections::BTreeSet<String> = ["prod".to_owned()].into();
        let site: std::collections::BTreeSet<String> = ["berlin".to_owned()].into();
        app.set_labels("db01", &prod, &site).unwrap();
        let history = host("old-box", None, SourceId::History);
        let (rows, keys) = app.compose(vec![history.clone()], true, true);
        assert_eq!(rows.len(), 4);
        assert_eq!(keys.len(), 3, "the history row is not the inventory's");
        let mut picker = Picker::new();
        let id = picker.load_id;
        picker.set_inventory(Arc::clone(app.inventory()), keys);
        picker.loaded(id, Ok((rows, Vec::new(), Arc::default())));
        // A tag and a group find the host; a name too.
        picker.set_query("prod".into());
        assert_eq!(names(&picker)[1..], ["db01"], "after the typed host");
        picker.set_query("berlin".into());
        assert_eq!(names(&picker)[1..], ["db01"]);
        picker.set_query("web".into());
        assert_eq!(names(&picker)[1..], ["web01", "web02"]);
        // Other sources are searched as before.
        picker.set_query("old".into());
        assert!(names(&picker).contains(&"old-box"));
        // The chips are the tags, then the groups.
        picker.set_query("db01".into());
        let at = picker.rows().iter().position(|h| h.name == "db01").unwrap();
        let chips: Vec<String> = picker.chips(at).into_iter().map(|(t, _)| t).collect();
        assert_eq!(chips, ["#prod", "berlin"]);
        picker.set_query("old".into());
        let at = picker
            .rows()
            .iter()
            .position(|h| h.name == "old-box")
            .unwrap();
        assert!(picker.chips(at).is_empty());
    }
}
