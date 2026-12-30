// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's own host lists (named groups with an optional user) and host notes.
//!
//! File: `$XDG_CONFIG_HOME/patina/hosts.toml` (default
//! `~/.config/patina/hosts.toml`), mode 600 in a directory of mode 700, written
//! atomically. Format (a small subset of TOML, read and written here):
//!
//! ```toml
//! [[list]]
//! name = "DNS live"
//! user = "root"          # optional: the user of every host without its own
//! # own_user = true      # instead of `user`: your login name on each computer
//! device_only = true     # optional (default false): never exported
//! hosts = ["dns-live-01", "admin@dns-live-02"]   # user@host: this host's own user
//!
//! [[note]]
//! host = "dns-live-01"
//! text = "Primary resolver – reboot only on Sundays"
//!
//! [[connection]]         # optional: how a host is reached (default: ssh)
//! host = "sw01"
//! type = "telnet"        # ssh, tsh, mosh, telnet or serial
//! port = 2001            # telnet only (default 23)
//! # serial = "usb0"      # serial only: the serial profile (default: the one named like the host)
//! ```
//!
//! A connection belongs to a host name as a note does (and is cleaned the same way, see
//! [`clean_connections`]); it applies to that host in every host list. The table came with
//! 2.0.0-alpha.3 and adds nothing an older Patina must understand: it ignores the table (and
//! backs the file up before it rewrites it).
//!
//! A list's user is [`ListUser`]: none (ssh decides), "own" (the local login name, looked up on
//! the computer the list is opened on, so an exported list works elsewhere) or a given name.
//! A host's own `user@host` always wins over it. With both `own_user = true` and `user`,
//! `own_user` counts (and a rewrite backs the file up first, see below).
//!
//! A note belongs to a host name as written (looked up without regard to case, see
//! [`Notes`]); it is one plain line of at most `MAX_NOTE_CHARS` characters. Notes with an
//! invalid host or no text, and later notes for a host that has one, are dropped when the file
//! is read (see [`clean_notes`]): the file can be edited by hand.
//!
//! Strings are basic (`"…"` with `\" \\ \n \t \r \b \f \uXXXX \UXXXXXXXX`) or
//! literal (`'…'`). Arrays may span lines and end with a comma. Comments start
//! with `#`. Unknown keys and tables are ignored (their values must be strings,
//! string arrays or single-line scalars). A syntax error makes the whole file
//! unreadable: Patina then refuses to overwrite it instead of losing lists.
//! Comments are not kept when Patina writes the file. Before it rewrites a file that has
//! something it would drop (comments of the user's own, unknown keys or tables, a list without
//! a name or with a name used before), the file is copied to `hosts.toml.bak`, as for the
//! settings (`config::save_protected`).

#[cfg(test)]
use std::io::Write;
#[cfg(test)]
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Mutex;

use super::launch::{validate_host, validate_user};
use super::Connect;
#[cfg(test)]
use super::SOURCE_LISTS;
#[cfg(test)]
use super::{Host, HostSource, SourceId};
#[cfg(test)]
use crate::config;
use crate::formats::{self, Kind as Format};
use crate::i18n::{fill, tr};

#[cfg(test)]
const FILE_NAME: &str = "hosts.toml";
/// The first line of the file as Patina writes it.
const HEADER: &str = "# Patina host lists. Written by Patina; comments are not kept.";
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Longest list name, in characters.
pub const MAX_NAME_CHARS: usize = 100;
/// Most hosts in one list.
pub const MAX_HOSTS: usize = 10_000;
/// Longest host note, in characters.
pub const MAX_NOTE_CHARS: usize = 120;
/// Most host notes in the file (later ones are dropped).
pub const MAX_NOTES: usize = 10_000;

/// The user of every host of a list that has no user of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ListUser {
    /// No user: ssh/tsh decide (`~/.ssh/config`, the Teleport profile, the local name).
    #[default]
    Unset,
    /// The login name of the person on the computer the list is opened on (resolved on each
    /// device: a list exported on one computer and imported on another uses the other's name).
    Own,
    /// This user.
    Other(String),
}

impl ListUser {
    /// The name of an `Other` user.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Other(name) => Some(name),
            Self::Unset | Self::Own => None,
        }
    }

    /// The login for a host without its own user; `own` is the local login name
    /// (`launch::own_user`).
    pub fn resolve<'a>(&'a self, own: Option<&'a str>) -> Option<&'a str> {
        match self {
            Self::Unset => None,
            Self::Own => own,
            Self::Other(name) => Some(name),
        }
    }
}

/// One entry of a list: a host, optionally with its own user (`user@host` in the file).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ListHost {
    pub host: String,
    /// The host's own user; it wins over the list's.
    pub user: Option<String>,
}

impl ListHost {
    /// The entry as written: split at the last `@` (as pasted text is), so `"@x"` has the user
    /// `""` and `"a@"` the host `""`. Lossless: `from_entry(e).entry() == e`.
    pub fn from_entry(entry: &str) -> Self {
        match entry.rsplit_once('@') {
            Some((user, host)) => Self {
                host: host.to_owned(),
                user: Some(user.to_owned()),
            },
            None => Self {
                host: entry.to_owned(),
                user: None,
            },
        }
    }

    /// `user@host`, or `host` without a user of its own.
    pub fn entry(&self) -> String {
        match &self.user {
            Some(user) => format!("{user}@{}", self.host),
            None => self.host.clone(),
        }
    }

    /// The login passed for this entry: its own user, else the list's (`own`: the local login
    /// name).
    pub fn login<'a>(&'a self, list: &'a ListUser, own: Option<&'a str>) -> Option<&'a str> {
        self.user.as_deref().or_else(|| list.resolve(own))
    }
}

impl From<super::paste::ParsedHost> for ListHost {
    fn from(parsed: super::paste::ParsedHost) -> Self {
        Self {
            host: parsed.host,
            user: parsed.user,
        }
    }
}

impl From<&str> for ListHost {
    fn from(entry: &str) -> Self {
        Self::from_entry(entry)
    }
}

impl From<String> for ListHost {
    fn from(entry: String) -> Self {
        Self::from_entry(&entry)
    }
}

/// An entry equals the text it is written as (`user@host` or `host`).
impl PartialEq<&str> for ListHost {
    fn eq(&self, other: &&str) -> bool {
        match &self.user {
            Some(user) => {
                other
                    .strip_prefix(user.as_str())
                    .and_then(|rest| rest.strip_prefix('@'))
                    == Some(self.host.as_str())
            }
            None => *other == self.host,
        }
    }
}

/// A named group of hosts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostList {
    pub name: String,
    /// The user of the hosts without their own.
    pub user: ListUser,
    pub hosts: Vec<ListHost>,
    /// Kept on this device only: an export of the settings leaves the list out.
    pub device_only: bool,
}

/// A short note about a host, shown beside it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostNote {
    pub host: String,
    pub text: String,
}

/// How one host is reached (a `[[connection]]` table), as written in the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostConnection {
    pub host: String,
    /// `ssh`, `tsh`, `mosh`, `telnet` or `serial`.
    pub kind: String,
    /// The telnet port (`None`: 23).
    pub port: Option<i64>,
    /// The serial profile of a serial console (`None`: the profile named like the host).
    pub serial: Option<String>,
}

impl HostConnection {
    /// The connection it stands for; `None` for an unknown type, a port that is not a telnet
    /// port, or a serial profile for anything but a serial console (or with an invalid name).
    pub fn connect(&self) -> Option<Connect> {
        if self.serial.is_some() && self.kind != "serial" {
            return None;
        }
        if self
            .serial
            .as_deref()
            .is_some_and(|name| !super::launch::validate_profile_name(name))
        {
            return None;
        }
        match (self.kind.as_str(), self.port) {
            ("telnet", None) => Some(Connect::Telnet(super::TELNET_PORT)),
            ("telnet", Some(port)) => u16::try_from(port)
                .ok()
                .filter(|port| *port > 0)
                .map(Connect::Telnet),
            (_, Some(_)) => None,
            ("ssh" | "tsh" | "mosh" | "serial", None) => Connect::from_id(&self.kind),
            _ => None,
        }
    }

    /// The entry for `host` reached with `connect` (`serial`: a serial console's profile).
    pub fn new(host: &str, connect: Connect, serial: Option<&str>) -> Self {
        Self {
            host: host.to_owned(),
            kind: connect.kind().to_owned(),
            port: match connect {
                Connect::Telnet(port) if port != super::TELNET_PORT => Some(i64::from(port)),
                _ => None,
            },
            serial: serial
                .filter(|_| connect == Connect::Serial)
                .map(str::to_owned),
        }
    }
}

/// The connections as Patina keeps them: a valid host name and a connection it knows (see
/// [`HostConnection::connect`]); later entries for a host that has one and those beyond
/// `MAX_NOTES` are dropped, as for notes. The order stays.
pub fn clean_connections(connections: Vec<HostConnection>) -> Vec<HostConnection> {
    let mut seen = std::collections::HashSet::new();
    connections
        .into_iter()
        .filter(|entry| validate_host(&entry.host) && entry.connect().is_some())
        .filter(|entry| seen.insert(note_key(&entry.host)))
        .take(MAX_NOTES)
        .collect()
}

/// The connections by host (see `note_key`): how each host of a list is reached.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Connections(std::collections::HashMap<String, HostConnection>);

impl Connections {
    pub fn new(connections: &[HostConnection]) -> Self {
        let mut map = std::collections::HashMap::new();
        for entry in clean_connections(connections.to_vec()) {
            map.entry(note_key(&entry.host)).or_insert(entry);
        }
        Self(map)
    }

    /// The entry of `host` (a host name without a user), if it has one.
    pub fn get(&self, host: &str) -> Option<&HostConnection> {
        self.0.get(&note_key(host))
    }

    #[cfg(test)]
    /// How `host` is reached: its entry's connection, else ssh.
    pub fn connect(&self, host: &str) -> Connect {
        self.get(host)
            .and_then(HostConnection::connect)
            .unwrap_or_default()
    }
}

/// Everything `hosts.toml` holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostsFile {
    pub lists: Vec<HostList>,
    pub notes: Vec<HostNote>,
    pub connections: Vec<HostConnection>,
}

/// A note text as Patina keeps it: one plain line (white space collapsed, control and
/// invisible characters removed) of at most `MAX_NOTE_CHARS` characters; `None` if nothing
/// is left.
pub fn sanitize_note(raw: &str) -> Option<String> {
    crate::cleantext::name(raw, MAX_NOTE_CHARS)
}

/// The key a note is found by: the host name without regard to case (an IPv6 address with or
/// without its brackets).
pub fn note_key(host: &str) -> String {
    super::host_key(host)
}

/// The notes by host, for showing them beside the host (see `note_key`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notes(std::collections::HashMap<String, String>);

impl Notes {
    /// The notes as `clean_notes` keeps them (of two for one host, the first counts).
    pub fn new(notes: &[HostNote]) -> Self {
        let mut map = std::collections::HashMap::new();
        for note in clean_notes(notes.to_vec()) {
            map.entry(note_key(&note.host)).or_insert(note.text);
        }
        Self(map)
    }

    /// The note of `host` (a host name without a user).
    pub fn get(&self, host: &str) -> Option<&str> {
        self.0.get(&note_key(host)).map(String::as_str)
    }
}

/// `text` cut to `max` characters for a narrow place, with "…" when something is left out
/// (the whole text is then shown as its tooltip).
pub fn shown_note(text: &str, max: usize) -> (String, bool) {
    crate::cleantext::ellipsize(text, max)
}

/// The notes as Patina keeps them: the host must be a valid host name (without a user) and
/// the text is cleaned (`sanitize_note`); notes without either are dropped, so are later notes
/// for a host that has one, and those beyond `MAX_NOTES`. The order stays.
pub fn clean_notes(notes: Vec<HostNote>) -> Vec<HostNote> {
    let mut seen = std::collections::HashSet::new();
    notes
        .into_iter()
        .filter_map(|note| {
            if !validate_host(&note.host) {
                return None;
            }
            let text = sanitize_note(&note.text)?;
            seen.insert(note_key(&note.host)).then_some(HostNote {
                host: note.host,
                text,
            })
        })
        .take(MAX_NOTES)
        .collect()
}

impl HostList {
    /// The hosts as the text of an editor: one entry (see [`ListHost::entry`]) per line.
    pub fn hosts_text(&self) -> String {
        self.hosts
            .iter()
            .map(ListHost::entry)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Checks and tidies a list before it is saved: the name is trimmed and must
    /// be 1 to 100 printable characters; an `Other` user is trimmed (blank becomes
    /// `Unset`) and must be valid; every host and every host's own user must be valid.
    /// Duplicates (same host by `host_key` with the same own user) are removed, keeping
    /// the first. Errors are texts for the user.
    pub fn normalized(mut self) -> Result<Self, String> {
        self.name = self.name.trim().to_owned();
        // A list is a group of the inventory: its name is a label (no spaces or commas).
        if !patina_inventory::valid_label(&self.name) {
            return Err(tr(
                "The list name must be 1 to 64 characters long, without spaces or commas.",
            )
            .to_owned());
        }
        if let ListUser::Other(user) = &self.user {
            let user = user.trim().to_owned();
            if user.is_empty() {
                self.user = ListUser::Unset;
            } else if validate_user(&user) {
                self.user = ListUser::Other(user);
            } else {
                return Err(invalid_user(&user));
            }
        }
        for entry in &self.hosts {
            if !validate_host(&entry.host) {
                return Err(fill(
                    tr("Invalid host name: {host}"),
                    &[("host", &super::printable(&entry.host))],
                ));
            }
            if let Some(user) = entry.user.as_deref().filter(|user| !validate_user(user)) {
                return Err(invalid_user(user));
            }
        }
        let mut seen = std::collections::HashSet::new();
        self.hosts
            .retain(|entry| seen.insert((super::host_key(&entry.host), entry.user.clone())));
        if self.hosts.len() > MAX_HOSTS {
            return Err(tr("A list can hold at most 10000 hosts.").to_owned());
        }
        Ok(self)
    }
}

/// "Invalid user name: {user}" with a printable user.
fn invalid_user(user: &str) -> String {
    fill(
        tr("Invalid user name: {user}"),
        &[("user", &super::printable(user))],
    )
}

#[cfg(test)]
/// The real file. In tests: `None`.
pub fn default_path() -> Option<PathBuf> {
    super::files::config_file(FILE_NAME)
}

#[cfg(test)]
/// Reads all lists. A missing file means no lists. Lists without a name and
/// later lists with an already used name are dropped; entries are kept as written
/// (the source filters invalid ones).
pub fn load(path: &Path) -> Result<Vec<HostList>, String> {
    load_file(path).map(|file| file.lists)
}

#[cfg(test)]
/// Reads the lists (as `load` does) and the notes (cleaned, see `clean_notes`). A missing file
/// holds nothing.
pub fn load_file(path: &Path) -> Result<HostsFile, String> {
    let text = match super::files::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(HostsFile::default()),
        Err(err) => return Err(super::read_error(path, err)),
    };
    let file = parse_file(&text).map_err(|err| super::read_error(path, err))?;
    Ok(kept(file))
}

#[cfg(test)]
/// The notice for host lists text `text` written by a newer Patina, if it is such a text. The
/// lists have no notices of their own when they are read, so the page that shows them says it.
pub fn newer_notice(text: &str) -> Option<String> {
    match formats::check(Format::Hosts, formats::toml_version(Format::Hosts, text)?) {
        formats::Check::Newer(version) => Some(formats::newer_notice(Format::Hosts, version)),
        formats::Check::Ok(_) | formats::Check::Invalid => None,
    }
}

/// [`newer_notice`] of the file at `path` (a missing or unreadable file: none).
#[cfg(test)]
pub fn newer_notice_at(path: &Path) -> Option<String> {
    let text = super::files::read_bounded(path, MAX_FILE_BYTES).ok()??;
    newer_notice(&text)
}

/// What Patina keeps of a file as it was read.
pub fn kept(file: HostsFile) -> HostsFile {
    HostsFile {
        lists: named_once(file.lists),
        notes: clean_notes(file.notes),
        connections: clean_connections(file.connections),
    }
}

/// The lists without those that have no name or a name used before.
fn named_once(mut lists: Vec<HostList>) -> Vec<HostList> {
    let mut names = std::collections::HashSet::new();
    lists.retain(|list| !list.name.trim().is_empty() && names.insert(list.name.clone()));
    lists
}

#[cfg(test)]
/// Whether rewriting a file with this text would drop something of it: lists `load` leaves out,
/// keys and tables Patina does not know, or comments of the user's own. (A file that cannot be
/// read at all is never rewritten: `load` refuses it first.)
fn loses(text: &str) -> bool {
    let Ok((file, ignored)) = parse_counting(text) else {
        return true;
    };
    let kept = kept(file.clone());
    ignored > 0
        || kept.lists.len() != file.lists.len()
        || kept.notes != file.notes
        || kept.connections != file.connections
        || config::has_own_comments(text, &serialize(&kept), &[HEADER])
}

#[cfg(test)]
/// Backups of host list files written by this process (see `config::save_protected`).
static BACKUPS: Mutex<config::Backups> = Mutex::new(config::Backups::new());

#[cfg(test)]
/// Writes the lists and notes (atomic, mode 600). A file with content the rewrite would drop is
/// backed up first: `Ok(Some(notice))` then says where.
pub fn save(path: &Path, file: &HostsFile) -> Result<Option<String>, String> {
    let mut backups = BACKUPS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The whole path, as in the settings notice (a cut one could not be found).
    let shown = |backup: &Path| backup.display().to_string();
    match config::save_protected(path, Format::Hosts, &mut backups, MAX_FILE_BYTES, loses, |out| {
        out.write_all(serialize(file).as_bytes())
    }) {
        Ok(config::Saved::Written) => Ok(None),
        Ok(config::Saved::Migrated(backup)) => {
            Ok(Some(formats::migrated_notice(Format::Hosts, &backup)))
        }
        Ok(config::Saved::BackedUp(backup)) => Ok(Some(fill(
            tr("The host lists file had content Patina could not keep; the previous version was saved as {path}."),
            &[("path", &shown(&backup))],
        ))),
        Err(config::SaveError::Io(err)) => Err(super::write_error(path, err)),
        Err(config::SaveError::MigrationBackupsFull) => {
            Err(super::write_error(path, formats::backups_full_reason()))
        }
        Err(config::SaveError::BackupInUse(backup)) => Err(fill(
            tr("The host lists were not saved: the file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away."),
            &[("path", &shown(&backup))],
        )),
    }
}

#[cfg(test)]
/// Adds a list, or replaces the one with the same name (in place). The list is
/// normalized first; the notes stay. Refuses to touch a file that cannot be read.
/// `Ok(Some(notice))`: the old file was backed up (see `save`).
pub fn add_list(path: &Path, list: HostList) -> Result<Option<String>, String> {
    put_list(path, list, false)
}

#[cfg(test)]
/// `add_list` for a list from a place that does not show "Only on this device" (the "Open
/// hosts" dialog): a list it replaces keeps that mark.
pub fn add_list_keeping_mark(path: &Path, list: HostList) -> Result<Option<String>, String> {
    put_list(path, list, true)
}

#[cfg(test)]
fn put_list(path: &Path, list: HostList, keep_mark: bool) -> Result<Option<String>, String> {
    let mut list = list.normalized()?;
    let mut file = load_file(path)?;
    match file.lists.iter_mut().find(|known| known.name == list.name) {
        Some(known) => {
            if keep_mark {
                list.device_only = known.device_only;
            }
            *known = list;
        }
        None => file.lists.push(list),
    }
    save(path, &file)
}

#[cfg(test)]
/// Removes the list with this name, if there is one (otherwise the file is left alone).
/// `Ok(Some(notice))`: the old file was backed up (see `save`).
pub fn remove_list(path: &Path, name: &str) -> Result<Option<String>, String> {
    let mut file = load_file(path)?;
    let before = file.lists.len();
    file.lists.retain(|list| list.name != name);
    if file.lists.len() == before {
        return Ok(None);
    }
    save(path, &file)
}

#[cfg(test)]
/// Replaces all notes (cleaned, see `clean_notes`); the lists stay. Refuses to touch a file
/// that cannot be read. `Ok(Some(notice))`: the old file was backed up (see `save`).
pub fn set_notes(path: &Path, notes: Vec<HostNote>) -> Result<Option<String>, String> {
    let mut file = load_file(path)?;
    file.notes = clean_notes(notes);
    save(path, &file)
}

#[cfg(test)]
/// Replaces all connections (cleaned, see `clean_connections`); lists and notes stay. Refuses
/// to touch a file that cannot be read. `Ok(Some(notice))`: the old file was backed up.
pub fn set_connections(
    path: &Path,
    connections: Vec<HostConnection>,
) -> Result<Option<String>, String> {
    let mut file = load_file(path)?;
    file.connections = clean_connections(connections);
    save(path, &file)
}

#[cfg(test)]
/// All lists as hosts; each list is its own source (`SourceId::List(name)`).
pub struct ListsSource {
    path: Option<PathBuf>,
}

#[cfg(test)]
impl ListsSource {
    pub fn new() -> Self {
        Self {
            path: default_path(),
        }
    }

    #[cfg(test)]
    pub fn with_path(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }
}

#[cfg(test)]
impl HostSource for ListsSource {
    fn id(&self) -> &str {
        SOURCE_LISTS
    }

    fn label(&self) -> String {
        tr("Host lists").to_owned()
    }

    fn load(&self) -> Result<Vec<Host>, String> {
        let Some(path) = &self.path else {
            return Ok(Vec::new());
        };
        let own = super::launch::own_user();
        let mut hosts = Vec::new();
        let file = load_file(path)?;
        let connections = Connections::new(&file.connections);
        for list in file.lists {
            // The list's user for hosts without their own; an invalid one counts as none.
            let list_user = match list.user.resolve(own) {
                Some(user) if !validate_user(user) => ListUser::Unset,
                _ => list.user.clone(),
            };
            let valid = |entry: &ListHost| {
                validate_host(&entry.host) && entry.user.as_deref().is_none_or(validate_user)
            };
            for entry in list.hosts.into_iter().filter(valid) {
                let user = entry.login(&list_user, own).map(str::to_owned);
                let connect = connections.connect(&entry.host);
                hosts.push(Host {
                    user,
                    name: entry.host,
                    connect,
                    source: SourceId::List(list.name.clone()),
                });
            }
        }
        Ok(hosts)
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// The file content for `file`. `parse_file` reads it back unchanged.
pub fn serialize(file: &HostsFile) -> String {
    use crate::config::quote;
    let mut out = formats::header_with_version(&format!("{HEADER}\n"), Format::Hosts);
    for list in &file.lists {
        out.push_str("\n[[list]]\n");
        out.push_str(&format!("name = {}\n", quote(&list.name)));
        match &list.user {
            ListUser::Other(user) if !user.is_empty() => {
                out.push_str(&format!("user = {}\n", quote(user)));
            }
            ListUser::Own => out.push_str("own_user = true\n"),
            ListUser::Other(_) | ListUser::Unset => {}
        }
        if list.device_only {
            out.push_str("device_only = true\n");
        }
        if list.hosts.is_empty() {
            out.push_str("hosts = []\n");
        } else {
            out.push_str("hosts = [\n");
            for entry in &list.hosts {
                out.push_str(&format!("    {},\n", quote(&entry.entry())));
            }
            out.push_str("]\n");
        }
    }
    for note in &file.notes {
        out.push_str("\n[[note]]\n");
        out.push_str(&format!("host = {}\n", quote(&note.host)));
        out.push_str(&format!("text = {}\n", quote(&note.text)));
    }
    for entry in &file.connections {
        out.push_str("\n[[connection]]\n");
        out.push_str(&format!("host = {}\n", quote(&entry.host)));
        out.push_str(&format!("type = {}\n", quote(&entry.kind)));
        if let Some(port) = entry.port {
            out.push_str(&format!("port = {port}\n"));
        }
        if let Some(serial) = &entry.serial {
            out.push_str(&format!("serial = {}\n", quote(serial)));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// A value of a key.
enum Value {
    Str(String),
    Array(Vec<String>),
    /// `true` or `false`.
    Bool(bool),
    /// A whole number (the version line; elsewhere only allowed for unknown keys).
    Int(i64),
    /// Something else on one line (date, float, …): only allowed for unknown keys.
    Other,
}

/// Parses the lists of the file content. Errors name the line.
#[cfg(test)]
pub fn parse(text: &str) -> Result<Vec<HostList>, String> {
    parse_file(text).map(|file| file.lists)
}

/// Parses the file content: the lists and notes as written (not cleaned). Errors name the line.
pub fn parse_file(text: &str) -> Result<HostsFile, String> {
    parse_counting(text).map(|(file, _)| file)
}

/// `parse_file`, with the number of keys and tables that were ignored (unknown ones).
fn parse_counting(text: &str) -> Result<(HostsFile, usize), String> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        pos: 0,
        line: 1,
        ignored: 0,
        version_seen: false,
    };
    let file = parser.file()?;
    Ok((file, parser.ignored))
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    /// Unknown keys and tables seen (a rewrite drops them).
    ignored: usize,
    /// Whether the version line was read (see `formats.rs`).
    version_seen: bool,
}

/// Where the parser is: before any table, in a `[[list]]`, in a `[[note]]`, or in another table.
enum Table {
    Root,
    List,
    Note,
    Connection,
    Other,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn error(&self, problem: &str) -> String {
        self.error_at(self.line, problem)
    }

    fn error_at(&self, line: usize, problem: &str) -> String {
        fill(
            tr("line {line}: {problem}"),
            &[("line", &line.to_string()), ("problem", problem)],
        )
    }

    /// Spaces and tabs.
    fn skip_blank(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.pos += 1;
        }
    }

    fn skip_comment(&mut self) {
        if self.peek() == Some('#') {
            while self.peek().is_some_and(|c| c != '\n') {
                self.pos += 1;
            }
        }
    }

    /// Blanks, comments and line breaks.
    fn skip_space(&mut self) {
        loop {
            self.skip_blank();
            self.skip_comment();
            match self.peek() {
                Some('\n') => {
                    self.bump();
                }
                Some('\r') if self.chars.get(self.pos + 1) == Some(&'\n') => {
                    self.pos += 1;
                }
                _ => return,
            }
        }
    }

    /// After a header or value: only blanks and a comment up to the line end.
    fn end_of_line(&mut self) -> Result<(), String> {
        self.skip_blank();
        self.skip_comment();
        if self.peek() == Some('\r') {
            self.pos += 1;
        }
        match self.bump() {
            None | Some('\n') => Ok(()),
            Some(_) => Err(self.error(tr("unexpected text after the value"))),
        }
    }

    fn file(&mut self) -> Result<HostsFile, String> {
        let mut file = HostsFile::default();
        // Per list: the `user` key and whether `own_user = true` (resolved at the end).
        let mut users: Vec<(Option<String>, bool)> = Vec::new();
        let mut table = Table::Root;
        loop {
            self.skip_space();
            match self.peek() {
                None => {
                    for (list, (user, own)) in file.lists.iter_mut().zip(users) {
                        let user = user.filter(|user| !user.is_empty());
                        list.user = if own {
                            // `own_user` wins; the user a rewrite drops counts as ignored.
                            if user.is_some() {
                                self.ignored += 1;
                            }
                            ListUser::Own
                        } else {
                            user.map_or(ListUser::Unset, ListUser::Other)
                        };
                    }
                    return Ok(file);
                }
                Some('[') => {
                    table = self.header()?;
                    match table {
                        Table::List => {
                            file.lists.push(HostList::default());
                            users.push((None, false));
                        }
                        Table::Note => file.notes.push(HostNote::default()),
                        Table::Connection => file.connections.push(HostConnection::default()),
                        Table::Other => self.ignored += 1,
                        Table::Root => {}
                    }
                }
                Some(_) => {
                    let key = self.key()?;
                    self.skip_blank();
                    if self.peek() != Some('=') {
                        return Err(self.error(tr("expected \"=\" after the key")));
                    }
                    self.pos += 1;
                    self.skip_blank();
                    let value = self.value()?;
                    let value_line = self.line;
                    self.end_of_line()?;
                    if let (Table::List, Some(list), Some((user, own))) =
                        (&table, file.lists.last_mut(), users.last_mut())
                    {
                        match (key.as_str(), value) {
                            ("name", Value::Str(name)) => list.name = name,
                            ("user", Value::Str(name)) => *user = Some(name),
                            ("own_user", Value::Bool(on)) => *own = on,
                            ("hosts", Value::Array(hosts)) => {
                                list.hosts = hosts.iter().map(|e| ListHost::from_entry(e)).collect()
                            }
                            ("device_only", Value::Bool(on)) => list.device_only = on,
                            ("name" | "user" | "own_user" | "hosts" | "device_only", _) => {
                                return Err(self.error_at(value_line, tr("unexpected value type")))
                            }
                            _ => self.ignored += 1,
                        }
                    } else if let (Table::Note, Some(note)) = (&table, file.notes.last_mut()) {
                        match (key.as_str(), value) {
                            ("host", Value::Str(host)) => note.host = host,
                            ("text", Value::Str(text)) => note.text = text,
                            ("host" | "text", _) => {
                                return Err(self.error_at(value_line, tr("unexpected value type")))
                            }
                            _ => self.ignored += 1,
                        }
                    } else if let (Table::Connection, Some(entry)) =
                        (&table, file.connections.last_mut())
                    {
                        match (key.as_str(), value) {
                            ("host", Value::Str(host)) => entry.host = host,
                            ("type", Value::Str(kind)) => entry.kind = kind,
                            ("port", Value::Int(port)) => entry.port = Some(port),
                            ("serial", Value::Str(name)) => entry.serial = Some(name),
                            ("host" | "type" | "port" | "serial", _) => {
                                return Err(self.error_at(value_line, tr("unexpected value type")))
                            }
                            _ => self.ignored += 1,
                        }
                    } else if matches!(table, Table::Root) {
                        // The version line of this or an older format; anything else before
                        // the first table (also a newer format) is dropped by a rewrite. Keys of
                        // other tables are counted with their table.
                        match (key.as_str(), value) {
                            ("version", Value::Int(number))
                                if !self.version_seen
                                    && matches!(
                                        formats::check(Format::Hosts, number),
                                        formats::Check::Ok(_)
                                    ) =>
                            {
                                self.version_seen = true;
                            }
                            _ => self.ignored += 1,
                        }
                    }
                }
            }
        }
    }

    /// `[[list]]`, `[[note]]`, `[[other]]` or `[other]`.
    fn header(&mut self) -> Result<Table, String> {
        self.bump();
        let double = self.peek() == Some('[');
        if double {
            self.bump();
        }
        self.skip_blank();
        let name = self.key()?;
        self.skip_blank();
        for _ in 0..if double { 2 } else { 1 } {
            if self.peek() != Some(']') {
                return Err(self.error(tr("invalid table header")));
            }
            self.pos += 1;
        }
        self.end_of_line()?;
        Ok(match (double, name.as_str()) {
            (true, "list") => Table::List,
            (true, "note") => Table::Note,
            (true, "connection") => Table::Connection,
            _ => Table::Other,
        })
    }

    /// A bare key (`A-Z a-z 0-9 _ -`, dotted parts allowed) or a quoted one.
    fn key(&mut self) -> Result<String, String> {
        match self.peek() {
            Some('"') => self.basic_string(),
            Some('\'') => self.literal_string(),
            _ => {
                let start = self.pos;
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                {
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err(self.error(tr("expected a key")));
                }
                Ok(self.chars[start..self.pos].iter().collect())
            }
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        match self.peek() {
            Some('"') => self.basic_string().map(Value::Str),
            Some('\'') => self.literal_string().map(Value::Str),
            Some('[') => self.array().map(Value::Array),
            Some(c) if c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.') => {
                let start = self.pos;
                while self.peek().is_some_and(|c| !matches!(c, '\n' | '#')) {
                    self.pos += 1;
                }
                let scalar: String = self.chars[start..self.pos].iter().collect();
                Ok(match scalar.trim_end() {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    other => other.parse().map_or(Value::Other, Value::Int),
                })
            }
            _ => Err(self.error(tr("expected a value"))),
        }
    }

    /// An array of strings; line breaks, comments and a trailing comma allowed.
    fn array(&mut self) -> Result<Vec<String>, String> {
        self.bump();
        let mut items = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                Some(']') => {
                    self.bump();
                    return Ok(items);
                }
                Some('"') => items.push(self.basic_string()?),
                Some('\'') => items.push(self.literal_string()?),
                _ => return Err(self.error(tr("expected a string in the list"))),
            }
            self.skip_space();
            match self.bump() {
                Some(',') => {}
                Some(']') => return Ok(items),
                _ => return Err(self.error(tr("expected \",\" or \"]\""))),
            }
        }
    }

    /// The next character of a string; a line end inside it is an error.
    fn string_char(&mut self) -> Result<char, String> {
        match self.peek() {
            Some(c) if c != '\n' => {
                self.pos += 1;
                Ok(c)
            }
            _ => Err(self.error(tr("unterminated string"))),
        }
    }

    fn literal_string(&mut self) -> Result<String, String> {
        self.bump();
        let mut out = String::new();
        loop {
            match self.string_char()? {
                '\'' => return Ok(out),
                c => out.push(c),
            }
        }
    }

    fn basic_string(&mut self) -> Result<String, String> {
        self.bump();
        let mut out = String::new();
        loop {
            match self.string_char()? {
                '"' => return Ok(out),
                '\\' => {
                    let c = match self.string_char()? {
                        '"' => '"',
                        '\\' => '\\',
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'u' => self.unicode(4)?,
                        'U' => self.unicode(8)?,
                        _ => return Err(self.error(tr("invalid escape sequence"))),
                    };
                    out.push(c);
                }
                c => out.push(c),
            }
        }
    }

    fn unicode(&mut self, digits: usize) -> Result<char, String> {
        let mut code = 0u32;
        for _ in 0..digits {
            let digit = self
                .peek()
                .and_then(|c| c.to_digit(16))
                .ok_or_else(|| self.error(tr("invalid escape sequence")))?;
            self.pos += 1;
            code = code * 16 + digit;
        }
        char::from_u32(code).ok_or_else(|| self.error(tr("invalid escape sequence")))
    }
}

#[cfg(test)]
mod tests {
    use super::super::files::test_support::{mode, TempDir};
    use super::*;

    fn list(name: &str, user: Option<&str>, hosts: &[&str]) -> HostList {
        HostList {
            name: name.to_owned(),
            user: user.map_or(ListUser::Unset, |user| ListUser::Other(user.to_owned())),
            hosts: hosts.iter().map(|h| ListHost::from_entry(h)).collect(),
            device_only: false,
        }
    }

    fn only(lists: Vec<HostList>) -> HostsFile {
        HostsFile {
            lists,
            notes: Vec::new(),
            connections: Vec::new(),
        }
    }

    fn note(host: &str, text: &str) -> HostNote {
        HostNote {
            host: host.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn connections_are_read_cleaned_written_and_applied() {
        let text = "\
[[list]]
name = \"Lab\"
hosts = [\"sw01\", \"root@m1\", \"web\", \"usb0\"]

[[connection]]
host = \"SW01\"
type = \"telnet\"
port = 2001

[[connection]]
host = \"m1\"
type = \"mosh\"

[[connection]]
host = \"usb0\"
type = \"serial\"
serial = \"cisco-a\"

[[connection]]
host = \"sw01\"
type = \"ssh\"

[[connection]]
host = \"bad\"
type = \"rsh\"

[[connection]]
host = \"p\"
type = \"mosh\"
port = 22

[[connection]]
host = \"q\"
type = \"telnet\"
port = 70000

[[connection]]
host = \"r\"
type = \"ssh\"
serial = \"x\"
";
        let file = parse_file(text).unwrap();
        assert_eq!(file.connections.len(), 8);
        let kept = kept(file);
        let hosts: Vec<&str> = kept.connections.iter().map(|c| c.host.as_str()).collect();
        // The second entry for sw01 and the invalid ones are dropped.
        assert_eq!(hosts, ["SW01", "m1", "usb0"]);
        assert!(loses(text), "a rewrite drops entries: backed up first");
        let connections = Connections::new(&kept.connections);
        assert_eq!(connections.connect("sw01"), Connect::Telnet(2001));
        assert_eq!(connections.connect("M1"), Connect::Mosh);
        assert_eq!(connections.connect("usb0"), Connect::Serial);
        assert_eq!(
            connections.get("usb0").unwrap().serial.as_deref(),
            Some("cisco-a")
        );
        assert_eq!(connections.connect("web"), Connect::Ssh);

        // Round trip, and `new` writes what `connect` reads back.
        let written = serialize(&kept);
        assert_eq!(kept, parse_file(&written).unwrap());
        assert!(!loses(&written));
        for (connect, serial) in [
            (Connect::Telnet(23), None),
            (Connect::Telnet(2323), None),
            (Connect::Mosh, None),
            (Connect::Tsh, None),
            (Connect::Serial, Some("usb0")),
            (Connect::Serial, None),
        ] {
            let entry = HostConnection::new("h", connect, serial);
            assert_eq!(entry.connect(), Some(connect), "{entry:?}");
            assert_eq!(entry.serial.as_deref(), serial);
        }
        // A serial profile is only kept for a serial console.
        assert_eq!(
            HostConnection::new("h", Connect::Mosh, Some("x")).serial,
            None
        );

        // The source gives each list host its connection.
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        std::fs::write(&path, &written).unwrap();
        let hosts = ListsSource::with_path(path.clone()).load().unwrap();
        let connect: Vec<(String, Connect)> =
            hosts.into_iter().map(|h| (h.name, h.connect)).collect();
        assert_eq!(
            connect,
            [
                ("sw01".to_owned(), Connect::Telnet(2001)),
                ("m1".to_owned(), Connect::Mosh),
                ("web".to_owned(), Connect::Ssh),
                ("usb0".to_owned(), Connect::Serial),
            ]
        );
        // Setting them keeps lists and notes.
        set_notes(&path, vec![note("web", "front")]).unwrap();
        set_connections(&path, vec![HostConnection::new("web", Connect::Mosh, None)]).unwrap();
        let file = load_file(&path).unwrap();
        assert_eq!(file.lists.len(), 1);
        assert_eq!(file.notes, [note("web", "front")]);
        assert_eq!(
            file.connections,
            [HostConnection::new("web", Connect::Mosh, None)]
        );
        // A wrong value type is a syntax error, as for the other tables.
        assert!(parse_file("[[connection]]\nport = \"23\"\n").is_err());
    }

    #[test]
    fn reads_the_documented_format() {
        let text = "\
# my lists
top = 1

[[list]]
name = \"DNS live\"   # comment
user = \"root\"
hosts = [\"dns-live-01\", 'dns-live-02']

[other]
name = \"ignored\"

[[list]]
'name' = \"Web \\\"prod\\\" \\u00e4\\U0001F600\"
enabled = true
extra = [\"x\"]
hosts = [
    \"web01\", # first
    \"web02\",
]
";
        assert_eq!(
            parse(text).unwrap(),
            [
                list("DNS live", Some("root"), &["dns-live-01", "dns-live-02"]),
                list("Web \"prod\" ä😀", None, &["web01", "web02"])
            ]
        );
        assert_eq!(parse("").unwrap(), []);
        assert_eq!(
            parse("[[list]]\r\nname = \"a\"\r\nhosts = []\r\n").unwrap(),
            [list("a", None, &[])]
        );
    }

    #[test]
    fn syntax_errors_name_the_line() {
        for (text, line) in [
            ("[[list]]\nname = \"open\n", 2),
            ("[[list]]\nname \"x\"\n", 2),
            ("[[list]]\nhosts = [\"a\" \"b\"]\n", 2),
            ("[[list]]\n\nhosts = [1, 2]\n", 3),
            ("[[list]\n", 1),
            ("[[list]]\nname = \"a\" junk\n", 2),
            ("[[list]]\nname = \"\\x\"\n", 2),
            ("[[list]]\nname = \"\\uD800\"\n", 2),
            ("[[list]]\nname = [\"a\"]\n", 2),
            ("[[list]]\nhosts = \"a\"\n", 2),
            ("= 1\n", 1),
            ("[[list]]\nhosts = [\n\"a\",\n", 4),
        ] {
            let err = parse(text).unwrap_err();
            assert!(
                err.starts_with(&format!("line {line}:")),
                "{text:?} → {err}"
            );
        }
    }

    #[test]
    fn round_trip() {
        let lists = vec![
            list("DNS live", Some("root"), &["dns-live-01", "dns-live-02"]),
            list("odd \"name\" \\ with\ttab\nnewline \u{1} ✓", None, &[]),
            list("x", Some("u"), &["a"]),
        ];
        assert_eq!(parse(&serialize(&only(lists.clone()))).unwrap(), lists);

        // Pseudo-random strings from a small alphabet with all special characters.
        let alphabet: Vec<char> = "ab@ \"\\'\n\t\r#[]=,\u{0}\u{7f}ä😀".chars().collect();
        let mut state: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = |n: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as usize % n
        };
        for _ in 0..300 {
            let mut text = |len: usize| {
                (0..len)
                    .map(|_| alphabet[next(alphabet.len())])
                    .collect::<String>()
            };
            let name = text(8);
            let user = text(3);
            let hosts = vec![
                ListHost::from_entry(&text(5)),
                ListHost::from_entry(&text(0)),
            ];
            let notes = vec![
                HostNote {
                    host: text(4),
                    text: text(9),
                },
                HostNote::default(),
            ];
            let user = match next(3) {
                0 => ListUser::Own,
                1 if !user.is_empty() => ListUser::Other(user),
                _ => ListUser::Unset,
            };
            let file = HostsFile {
                connections: Vec::new(),
                lists: vec![HostList {
                    name,
                    user,
                    hosts,
                    device_only: next(2) == 0,
                }],
                notes,
            };
            assert_eq!(parse_file(&serialize(&file)).unwrap(), file);
        }
    }

    #[test]
    fn never_panics_on_garbage() {
        let alphabet: Vec<char> = "[]\"'\\=,#\n abu0{}".chars().collect();
        let mut state: u64 = 7;
        for _ in 0..2000 {
            let len = (state % 40) as usize;
            let text: String = (0..len)
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    alphabet[(state >> 33) as usize % alphabet.len()]
                })
                .collect();
            let _ = parse(&text);
        }
        for text in [
            "[",
            "[[",
            "[[list",
            "a",
            "a =",
            "a = [",
            "a = '",
            "a = \"\\u12",
            "\"",
            "'",
        ] {
            assert!(parse(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn normalizing() {
        let ok = list("  DNS  ", Some(" "), &["a", "b", "A", "a"])
            .normalized()
            .unwrap();
        assert_eq!(ok, list("DNS", None, &["a", "b"]));
        assert!(list("", None, &[]).normalized().is_err());
        assert!(list(&"x".repeat(101), None, &[]).normalized().is_err());
        assert!(list("a\nb", None, &[]).normalized().is_err());
        assert!(list("n", Some("-x"), &[]).normalized().is_err());
        assert!(list("n", None, &["ok", "-oProxyCommand=x"])
            .normalized()
            .is_err());
    }

    #[test]
    fn add_replace_remove() {
        let temp = TempDir::new();
        let path = temp.0.join("patina").join("hosts.toml");
        assert_eq!(load(&path).unwrap(), []);
        add_list(&path, list("A", Some("root"), &["a1", "a2"])).unwrap();
        add_list(&path, list("B", None, &["b1"])).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        // Same name: replaced in place.
        add_list(&path, list("A", None, &["a3"])).unwrap();
        assert_eq!(
            load(&path).unwrap(),
            [list("A", None, &["a3"]), list("B", None, &["b1"])]
        );
        assert!(add_list(&path, list("C", None, &["bad host"])).is_err());
        assert_eq!(remove_list(&path, "A"), Ok(None));
        assert_eq!(remove_list(&path, "A"), Ok(None));
        assert_eq!(load(&path).unwrap(), [list("B", None, &["b1"])]);
        // Patina's own file never needs a backup.
        assert!(!path.with_file_name("hosts.toml.bak").exists());
    }

    #[test]
    fn a_file_with_content_a_rewrite_would_drop_is_backed_up_first() {
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        let backup = temp.0.join("hosts.toml.bak");
        let twice = "[[list]]\nname = \"web\"\nhosts = [\"w1\", \"w2\"]\n\n[[list]]\nname = \"web\"\nhosts = [\"w3\", \"w4\"]\n";
        std::fs::write(&path, twice).unwrap();
        let notice = add_list(&path, list("db", None, &["d1"])).unwrap();
        assert!(notice.is_some_and(|notice| notice.contains("hosts.toml.bak")));
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), twice);
        assert_eq!(mode(&backup), 0o600);
        assert_eq!(
            load(&path).unwrap(),
            [list("web", None, &["w1", "w2"]), list("db", None, &["d1"])]
        );
        // The rewritten file is Patina's own: the next save needs no backup.
        assert_eq!(remove_list(&path, "db"), Ok(None));

        // What else counts: comments, unknown keys and tables, lists without a name.
        assert!(!loses(&serialize(&only(vec![list(
            "a #1",
            Some("u"),
            &["h"]
        )]))));
        assert!(!loses("[[list]]\nname = 'a'\nhosts = [ \"h\" , ]\n"));
        for text in [
            "# mine\n[[list]]\nname = \"a\"\nhosts = []\n",
            "[[list]]\nname = \"a\" # mine\nhosts = []\n",
            "[[list]]\nname = \"a\"\nhosts = [\n  \"h\", # mine\n]\n",
            "[[list]]\nname = \"a\"\nhosts = []\ncolor = \"red\"\n",
            "top = 1\n[[list]]\nname = \"a\"\nhosts = []\n",
            "[other]\n[[list]]\nname = \"a\"\nhosts = []\n",
            "[[list]]\nhosts = [\"h\"]\n",
        ] {
            assert!(loses(text), "{text:?}");
        }
    }

    #[test]
    fn a_broken_file_is_not_overwritten() {
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        std::fs::write(&path, "[[list]]\nname = \"broken\n").unwrap();
        assert!(load(&path).is_err());
        assert!(add_list(&path, list("A", None, &[])).is_err());
        assert!(remove_list(&path, "broken").is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[[list]]\nname = \"broken\n"
        );
    }

    #[test]
    fn duplicate_and_nameless_lists_are_dropped_on_load() {
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        std::fs::write(&path, "[[list]]\nhosts=[\"x\"]\n[[list]]\nname=\"a\"\nhosts=[\"1\"]\n[[list]]\nname=\"a\"\nhosts=[\"2\"]\n").unwrap();
        assert_eq!(load(&path).unwrap(), [list("a", None, &["1"])]);
    }

    #[test]
    fn source_has_one_id_per_list_and_skips_invalid_entries() {
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        std::fs::write(&path, "[[list]]\nname=\"A\"\nuser=\"root\"\nhosts=[\"a1\",\"-bad\"]\n[[list]]\nname=\"B\"\nuser=\"-x\"\nhosts=[\"b1\"]\n").unwrap();
        let source = ListsSource::with_path(path);
        assert_eq!(source.id(), "lists");
        let hosts = source.load().unwrap();
        assert_eq!(
            hosts,
            [
                Host {
                    name: "a1".into(),
                    user: Some("root".into()),
                    source: SourceId::List("A".into()),
                    connect: Connect::Ssh
                },
                Host {
                    name: "b1".into(),
                    user: None,
                    source: SourceId::List("B".into()),
                    connect: Connect::Ssh
                },
            ]
        );
        assert!(ListsSource::new().load().unwrap().is_empty());
    }

    #[test]
    fn reads_notes_and_lists_kept_on_this_device() {
        let text = "\
[[list]]
name = \"DNS live\"
device_only = true   # never exported
hosts = [\"dns-live-01\"]

[[list]]
name = \"web\"
device_only = false
hosts = []

[[note]]
host = \"dns-live-01\"
text = \"Primary resolver\"
color = \"red\"

[[note]]
text = 'no host'
";
        let file = parse_file(text).unwrap();
        let mut dns = list("DNS live", None, &["dns-live-01"]);
        dns.device_only = true;
        assert_eq!(file.lists, [dns, list("web", None, &[])]);
        assert_eq!(
            file.notes,
            [note("dns-live-01", "Primary resolver"), note("", "no host")]
        );
        // The note without a host is dropped, the unknown key too: a rewrite backs up first.
        assert_eq!(
            kept(file.clone()).notes,
            [note("dns-live-01", "Primary resolver")]
        );
        assert!(loses(text));
        assert!(!loses(&serialize(&kept(file))));
        for (text, line) in [
            ("[[list]]\ndevice_only = \"yes\"\n", 2),
            ("[[list]]\ndevice_only = 1\n", 2),
            ("[[note]]\nhost = [\"a\"]\n", 2),
            ("[[note]]\n\ntext = true\n", 3),
        ] {
            let err = parse(text).unwrap_err();
            assert!(
                err.starts_with(&format!("line {line}:")),
                "{text:?} → {err}"
            );
        }
        // An older file reads as before; `true` is a value of its own only as a whole word.
        assert_eq!(
            parse("[[list]]\nname = \"a\"\nenabled = trueish\nhosts = []\n").unwrap(),
            [list("a", None, &[])]
        );
    }

    #[test]
    fn notes_are_cleaned_when_read_and_written() {
        let long = "x".repeat(MAX_NOTE_CHARS + 30);
        let cleaned = clean_notes(vec![
            note("web01", "  Primary\tweb\nserver \u{202e}  "),
            note("WEB01", "a later note of the same host"),
            note("root@db1", "a user is no host"),
            note("-bad", "no host name"),
            note("db1", " \u{7} "),
            note("[2001:db8::1]", &long),
        ]);
        assert_eq!(
            cleaned,
            [
                note("web01", "Primary web server"),
                note("[2001:db8::1]", &"x".repeat(MAX_NOTE_CHARS)),
            ]
        );
        assert_eq!(sanitize_note("  "), None);
        assert_eq!(note_key("Web01.Example"), "web01.example");
        let many: Vec<HostNote> = (0..MAX_NOTES + 5)
            .map(|n| note(&format!("h{n}"), "x"))
            .collect();
        assert_eq!(clean_notes(many).len(), MAX_NOTES);
    }

    #[test]
    fn notes_are_found_by_host_without_regard_to_case() {
        let notes = Notes::new(&[
            note("Web01", "primary"),
            note("web01", "a second one"),
            note("[2001:db8::1]", "v6"),
            note("-bad", "dropped"),
            note("db1", " \u{202e}cut\nline "),
        ]);
        assert_eq!(notes.get("WEB01"), Some("primary"));
        assert_eq!(notes.get("2001:DB8::1"), Some("v6"));
        assert_eq!(notes.get("[2001:db8::1]"), Some("v6"));
        assert_eq!(notes.get("db1"), Some("cut line"));
        assert_eq!(notes.get("-bad"), None);
        assert_eq!(notes.get("web02"), None);
        assert_eq!(Notes::default().get("web01"), None);
        assert_eq!(shown_note("short", 10), ("short".to_owned(), false));
        assert_eq!(shown_note("abcd efgh", 6), ("abcd…".to_owned(), true));
        assert_eq!(shown_note("äöüäöü", 6), ("äöüäöü".to_owned(), false));
        assert_eq!(shown_note("äöüäöüx", 6), ("äöüäö…".to_owned(), true));
    }

    #[test]
    fn lists_and_notes_keep_each_other() {
        let temp = TempDir::new();
        let path = temp.0.join("patina").join("hosts.toml");
        assert_eq!(load_file(&path).unwrap(), HostsFile::default());
        add_list(&path, list("A", None, &["a1"])).unwrap();
        assert_eq!(
            set_notes(&path, vec![note("a1", "first"), note("b1", " second ")]),
            Ok(None)
        );
        let mut device = list("B", Some("root"), &["b1"]);
        device.device_only = true;
        add_list(&path, device.clone()).unwrap();
        remove_list(&path, "A").unwrap();
        let file = load_file(&path).unwrap();
        assert_eq!(file.lists, [device]);
        assert_eq!(file.notes, [note("a1", "first"), note("b1", "second")]);
        assert_eq!(mode(&path), 0o600);
        set_notes(&path, Vec::new()).unwrap();
        assert!(load_file(&path).unwrap().notes.is_empty());
        assert_eq!(load(&path).unwrap().len(), 1);
        // The "Open hosts" dialog saves without the mark: the list keeps it; the settings change it.
        add_list_keeping_mark(&path, list("B", None, &["b2"])).unwrap();
        assert!(load(&path).unwrap()[0].device_only);
        add_list(&path, list("B", None, &["b2"])).unwrap();
        assert!(!load(&path).unwrap()[0].device_only);
        add_list_keeping_mark(&path, list("C", None, &["c1"])).unwrap();
        assert!(!load(&path).unwrap()[1].device_only);
        // Patina's own file never needs a backup.
        assert!(!path.with_file_name("hosts.toml.bak").exists());
        // A file that cannot be read keeps its notes too.
        std::fs::write(&path, "[[note]]\nhost = \"x\n").unwrap();
        assert!(set_notes(&path, vec![note("a1", "x")]).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[[note]]\nhost = \"x\n"
        );
    }

    #[test]
    fn entries_are_kept_as_written() {
        for entry in [
            "web01",
            "admin@web01",
            "@x",
            "a@",
            "a@b@c",
            "@",
            "",
            "[::1]",
        ] {
            assert_eq!(ListHost::from_entry(entry).entry(), entry);
            assert_eq!(ListHost::from_entry(entry), entry);
        }
        let odd = ListHost::from_entry("a@b@c");
        assert_eq!((odd.user.as_deref(), odd.host.as_str()), (Some("a@b"), "c"));
        assert_eq!(ListHost::from_entry("@x").user.as_deref(), Some(""));
        assert_eq!(ListHost::from_entry("a@").host, "");
        assert_ne!(ListHost::from_entry("root@web"), "admin@web");
        assert_ne!(ListHost::from_entry("web"), "x@web");
    }

    #[test]
    fn list_users_and_hosts_with_their_own_user() {
        let text = "\
[[list]]
name = \"DNS live\"
user = \"root\"
hosts = [\"dns-live-01\", \"admin@dns-live-02\"]

[[list]]
name = \"mine\"
own_user = true
hosts = [\"a\"]

[[list]]
name = \"none\"
own_user = false
user = \"\"
hosts = []
";
        let lists = parse(text).unwrap();
        assert_eq!(lists[0].user, ListUser::Other("root".into()));
        assert_eq!(lists[0].hosts, ["dns-live-01", "admin@dns-live-02"]);
        assert_eq!(lists[0].hosts[1].user.as_deref(), Some("admin"));
        assert_eq!(lists[1].user, ListUser::Own);
        assert_eq!(lists[2].user, ListUser::Unset);
        // Written back: the same lists, without the keys that say nothing.
        let written = serialize(&only(lists.clone()));
        assert!(written.contains("own_user = true\n"), "{written}");
        assert_eq!(written.matches("own_user").count(), 1, "{written}");
        assert_eq!(parse(&written).unwrap(), lists);
        assert!(!loses(&written));

        // A list with a user is written as before, after the version line.
        let old = serialize(&only(vec![list("A", Some("root"), &["a1", "a2"])]));
        assert_eq!(
            old,
            format!("{HEADER}\nversion = 1\n\n[[list]]\nname = \"A\"\nuser = \"root\"\nhosts = [\n    \"a1\",\n    \"a2\",\n]\n")
        );
        assert_eq!(parse(&old).unwrap()[0].user, ListUser::Other("root".into()));

        // Both: the own user counts, the other is dropped by a rewrite (so it backs up first).
        let both = "[[list]]\nname = \"a\"\nuser = \"root\"\nown_user = true\nhosts = []\n";
        assert_eq!(parse(both).unwrap()[0].user, ListUser::Own);
        assert!(loses(both));
        for (text, line) in [
            ("[[list]]\nown_user = \"yes\"\n", 2),
            ("[[list]]\n\nown_user = 1\n", 3),
        ] {
            let err = parse(text).unwrap_err();
            assert!(
                err.starts_with(&format!("line {line}:")),
                "{text:?} → {err}"
            );
        }
        assert_eq!(ListUser::Other("x".into()).name(), Some("x"));
        assert_eq!(ListUser::Own.name(), None);
        assert_eq!(ListUser::Own.resolve(Some("me")), Some("me"));
        assert_eq!(ListUser::Own.resolve(None), None);
        assert_eq!(ListUser::Unset.resolve(Some("me")), None);
    }

    #[test]
    fn normalizing_hosts_with_their_own_user() {
        let ok = list(
            "n",
            Some("deploy"),
            &[
                "web01",
                "admin@web01",
                "WEB01",
                "admin@Web01",
                "[::1]",
                "::1",
            ],
        )
        .normalized()
        .unwrap();
        assert_eq!(ok.hosts, ["web01", "admin@web01", "[::1]"]);
        assert_eq!(ok.user, ListUser::Other("deploy".into()));
        for bad in ["-x@web", "@web", "web@-h", "a@b@c", "root@"] {
            assert!(list("n", None, &[bad]).normalized().is_err(), "{bad}");
        }
        let mut own = list("n", None, &["a"]);
        own.user = ListUser::Own;
        assert_eq!(own.clone().normalized().unwrap().user, ListUser::Own);
        own.user = ListUser::Other(" ".into());
        assert_eq!(own.normalized().unwrap().user, ListUser::Unset);
    }

    #[test]
    fn the_source_gives_each_host_its_login() {
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        std::fs::write(
            &path,
            "[[list]]\nname=\"O\"\nuser=\"deploy\"\nhosts=[\"a\",\"root@b\",\"-x@c\",\"@d\"]\n\
             [[list]]\nname=\"M\"\nown_user=true\nhosts=[\"e\",\"admin@f\"]\n\
             [[list]]\nname=\"U\"\nhosts=[\"g\",\"ops@h\"]\n",
        )
        .unwrap();
        let logins: Vec<(String, Option<String>)> = ListsSource::with_path(path)
            .load()
            .unwrap()
            .into_iter()
            .map(|host| (host.name, host.user))
            .collect();
        let expect = |name: &str, user: Option<&str>| (name.to_owned(), user.map(str::to_owned));
        assert_eq!(
            logins,
            [
                expect("a", Some("deploy")),
                expect("b", Some("root")),
                expect("e", Some("tester")),
                expect("f", Some("admin")),
                expect("g", None),
                expect("h", Some("ops")),
            ]
        );
        let entry = ListHost::from_entry("web");
        assert_eq!(entry.login(&ListUser::Own, None), None);
        assert_eq!(
            ListHost::from_entry("x@web").login(&ListUser::Own, Some("me")),
            Some("x")
        );
    }
}
