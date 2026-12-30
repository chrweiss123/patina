// SPDX-License-Identifier: GPL-3.0-or-later
//! Hosts for the host picker: where they come from, how they are searched and
//! how a connection is started.
//!
//! Every origin of hosts is a [`HostSource`]. The built-in ones are the
//! `~/.ssh/config` (`ssh_config`), the user's own host lists (`lists`), the
//! connection history (`history`) and Teleport (`teleport`). Further sources (for
//! example a plugin for a CMDB) implement the same trait and are added to the
//! [`Registry`].
//!
//! Security rules that hold for the whole module:
//! - Patina itself makes no network access; `ssh` and `tsh` run as separate
//!   processes.
//! - Nothing here stores credentials. The files hold host names, user names and
//!   list names only.
//! - Host and user names never pass through a shell: [`launch::command`] returns
//!   a program and its argument vector after strict validation.

// The UI is added in a later step; until then most of this is used by tests only.

pub mod detect;
pub mod extra;
pub mod files;
pub mod fuzzy;
pub mod history;
pub mod launch;
pub mod lists;
pub mod paste;
pub mod ssh_config;
pub mod ssh_resolve;
pub mod teleport;

// Shortcuts for the UI.
pub use detect::{is_remote_command, ssh_endpoint};
pub use fuzzy::search;
pub use launch::{command, split_port, validate_host, validate_user};
pub use paste::{parse_list, ParsedList};

use serde::{Deserialize, Serialize};

use crate::i18n::{fill, tr};

/// Id of the `~/.ssh/config` source (also the settings flag).
pub const SOURCE_SSH: &str = "ssh";
/// Id of the source for the user's own host lists.
pub const SOURCE_LISTS: &str = "lists";
/// Id of the connection history source.
pub const SOURCE_HISTORY: &str = "history";
/// Id of the Teleport source.
pub const SOURCE_TELEPORT: &str = "teleport";

/// How a connection to a host is started.
///
/// In files (history, session, layouts) a connection is its [`id`](Self::id): `ssh`, `tsh`,
/// `ssh:<port>` (a port other than 22), `mosh`, `telnet` (port 23) or `telnet:<port>`, `serial`. An older Patina does not know the
/// newer ids: it drops such an entry (see `docs/connection-types.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum Connect {
    /// `ssh [-l user] -- host`
    #[default]
    Ssh,
    /// `ssh -p port [-l user] -- host` (a port other than 22, from `ssh://host:port`).
    SshPort(u16),
    /// `tsh ssh [-l user] -- host`
    Tsh,
    /// `mosh -- [user@]host` (only when `mosh` is installed here; see `launch::available`).
    Mosh,
    /// `telnet [-l user] -- host port`: unencrypted, so a pane asks before it connects.
    Telnet(u16),
    /// A serial console: the "host" is the name of a serial profile or of a host whose
    /// connection names one (see `serial_app.rs`); no program runs, Patina opens the device.
    Serial,
}

/// The port of a telnet connection without one.
pub const TELNET_PORT: u16 = 23;
/// The port of an ssh connection without one.
pub const SSH_PORT: u16 = 22;

/// A port from 1 to 65535 in plain digits (no sign, no blanks, at most five digits).
pub fn parse_port(text: &str) -> Option<u16> {
    if text.is_empty() || text.len() > 5 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|port| *port > 0)
}

impl Connect {
    /// The id in the files (layouts, history, session, plugin hosts). Not a program name: the
    /// argv builder (`launch.rs`) names its programs itself.
    pub fn id(self) -> String {
        match self {
            Connect::Ssh => "ssh".to_owned(),
            Connect::SshPort(port) => format!("ssh:{port}"),
            Connect::Tsh => "tsh".to_owned(),
            Connect::Mosh => "mosh".to_owned(),
            Connect::Telnet(TELNET_PORT) => "telnet".to_owned(),
            Connect::Telnet(port) => format!("telnet:{port}"),
            Connect::Serial => "serial".to_owned(),
        }
    }

    /// The connection of an [`id`](Self::id) (exact, lowercase; a telnet port from 1 to 65535
    /// in plain digits).
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "ssh" => Some(Connect::Ssh),
            "tsh" => Some(Connect::Tsh),
            "mosh" => Some(Connect::Mosh),
            "telnet" => Some(Connect::Telnet(TELNET_PORT)),
            "serial" => Some(Connect::Serial),
            _ => match id.split_once(':')? {
                ("telnet", port) => parse_port(port).map(Connect::Telnet),
                ("ssh", port) => parse_port(port)
                    .filter(|port| *port != SSH_PORT)
                    .map(Connect::SshPort),
                _ => None,
            },
        }
    }

    /// Whether this is an ssh connection (with or without a port of its own).
    pub fn is_ssh(self) -> bool {
        matches!(self, Connect::Ssh | Connect::SshPort(_))
    }

    /// The short name the interface shows beside a host (`ssh`, `tsh`, `mosh`, `telnet`,
    /// `serial`): the same in every language.
    pub fn kind(self) -> &'static str {
        match self {
            Connect::Ssh | Connect::SshPort(_) => "ssh",
            Connect::Tsh => "tsh",
            Connect::Mosh => "mosh",
            Connect::Telnet(_) => "telnet",
            Connect::Serial => "serial",
        }
    }

    /// Whether everything goes over the network in the clear (telnet).
    pub fn unencrypted(self) -> bool {
        matches!(self, Connect::Telnet(_))
    }
}

impl From<Connect> for String {
    fn from(connect: Connect) -> Self {
        connect.id()
    }
}

impl TryFrom<String> for Connect {
    type Error = String;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        Connect::from_id(&id).ok_or_else(|| format!("unknown connection {id:?}"))
    }
}

/// Where a host comes from: a small, stable identifier plus a display label.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SourceId {
    /// `~/.ssh/config` and its includes.
    SshConfig,
    /// One of the user's own host lists, by name.
    List(String),
    /// The connection history.
    History,
    /// Teleport (`tsh ls`).
    Teleport,
    /// A source added later (for example by a plugin).
    Other { id: String, label: String },
}

impl SourceId {
    /// Stable identifier: `ssh`, `list:<name>`, `history`, `teleport` or the
    /// id of another source.
    #[cfg(test)]
    pub fn id(&self) -> String {
        match self {
            Self::SshConfig => SOURCE_SSH.to_owned(),
            Self::List(name) => format!("list:{name}"),
            Self::History => SOURCE_HISTORY.to_owned(),
            Self::Teleport => SOURCE_TELEPORT.to_owned(),
            Self::Other { id, .. } => id.clone(),
        }
    }

    /// Label for the UI, in the current language (list names as they are).
    pub fn label(&self) -> String {
        match self {
            Self::SshConfig => tr("SSH config").to_owned(),
            Self::List(name) => name.clone(),
            Self::History => tr("History").to_owned(),
            Self::Teleport => "Teleport".to_owned(),
            Self::Other { label, .. } => label.clone(),
        }
    }
}

/// A host the user can connect to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Host {
    /// Host name, ssh alias or IP address (validated by the source).
    pub name: String,
    /// Default user; `None` leaves the choice to ssh/tsh.
    pub user: Option<String>,
    pub source: SourceId,
    pub connect: Connect,
}

impl Host {
    /// `user@name`, or just `name` without a user (for display).
    pub fn target(&self) -> String {
        match &self.user {
            Some(user) => format!("{user}@{}", self.name),
            None => self.name.clone(),
        }
    }
}

/// A provider of hosts.
///
/// `load` may block (files, `tsh` with a timeout), so it is only ever called
/// from a background thread, never from the UI thread.
pub trait HostSource: Send + Sync {
    /// Stable identifier, also used as the settings flag (`ssh`, `lists`, …).
    fn id(&self) -> &str;
    /// Name for the UI (settings, error notices), in the current language.
    fn label(&self) -> String;
    /// All hosts of this source. Errors are short texts for the user.
    fn load(&self) -> Result<Vec<Host>, String>;
    /// [`load`](Self::load) with the extras of the hosts that have some (plugin API 3); the
    /// built-in sources have none.
    fn load_with_extras(&self) -> Result<(Vec<Host>, extra::Extras), String> {
        self.load().map(|hosts| (hosts, extra::Extras::new()))
    }
}

/// A source that could not be loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceError {
    /// `HostSource::id` of the failed source.
    pub source: String,
    pub label: String,
    pub message: String,
}

impl SourceError {
    /// One line for a notice: "<label>: <message>".
    pub fn notice(&self) -> String {
        format!("{}: {}", self.label, self.message)
    }
}

/// Result of [`Registry::load`]: the hosts of all sources that worked, in
/// registry order (duplicates across sources are kept; each carries its source),
/// and one entry per source that failed.
#[derive(Debug, Default)]
pub struct Loaded {
    pub hosts: Vec<Host>,
    pub errors: Vec<SourceError>,
    /// The extras of the hosts whose source gave some.
    pub extras: extra::Extras,
}

/// The set of active host sources.
#[derive(Default)]
pub struct Registry {
    sources: Vec<Box<dyn HostSource>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in sources whose id passes `enabled`, in the order history,
    /// own lists, `~/.ssh/config`, Teleport (most personal first).
    pub fn with_builtin(enabled: impl Fn(&str) -> bool) -> Self {
        type Make = fn() -> Box<dyn HostSource>;
        let mut registry = Self::new();
        let builtin: [(&str, Make); 4] = [
            (SOURCE_HISTORY, || Box::new(history::HistorySource::new())),
            (SOURCE_LISTS, || Box::new(lists::ListsSource::new())),
            (SOURCE_SSH, || Box::new(ssh_config::SshConfigSource::new())),
            (
                SOURCE_TELEPORT,
                || Box::new(teleport::TeleportSource::new()),
            ),
        ];
        for (id, make) in builtin {
            if enabled(id) {
                registry.register(make());
            }
        }
        registry
    }

    /// Adds a source. A second source with an id already present is ignored
    /// (returns `false`).
    pub fn register(&mut self, source: Box<dyn HostSource>) -> bool {
        if self.sources.iter().any(|known| known.id() == source.id()) {
            return false;
        }
        self.sources.push(source);
        true
    }

    /// Ids of the registered sources, in order.
    #[cfg(test)]
    pub fn ids(&self) -> Vec<&str> {
        self.sources.iter().map(|source| source.id()).collect()
    }

    /// Loads all sources in parallel and waits for them. A source that fails,
    /// or even panics, only adds an entry to `errors`; the others are unaffected.
    ///
    /// Blocks for as long as the slowest source (Teleport: a few seconds at
    /// most), so it must run on a background thread, never on the UI thread.
    pub fn load(&self) -> Loaded {
        type SourceResult = Result<(Vec<Host>, extra::Extras), String>;
        let results: Vec<SourceResult> = std::thread::scope(|scope| {
            let handles: Vec<_> = self
                .sources
                .iter()
                .map(|source| scope.spawn(|| source.load_with_extras()))
                .collect();
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|_| Err(tr("The source failed unexpectedly.").to_owned()))
                })
                .collect()
        });
        let mut loaded = Loaded::default();
        for (source, result) in self.sources.iter().zip(results) {
            match result {
                Ok((hosts, extras)) => {
                    loaded.hosts.extend(hosts);
                    loaded.extras.extend(extras);
                }
                Err(message) => loaded.errors.push(SourceError {
                    source: source.id().to_owned(),
                    label: source.label(),
                    message,
                }),
            }
        }
        loaded
    }
}

/// The key two host names are compared by: ASCII lowercase, the brackets of an IPv6 address
/// ignored (`[::1]` and `::1` are one host).
pub fn host_key(host: &str) -> String {
    host.strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host)
        .to_ascii_lowercase()
}

/// A host name for comparing (snippet scopes, broadcast filters, saved selections, output
/// comparison): without `user@`, IPv6 brackets and a trailing dot (in any order, until none is
/// left, so the result stays the same when it is made again), lowercase. Not checked.
pub fn comparable_host(raw: &str) -> String {
    let mut host = raw.rsplit('@').next().unwrap_or(raw).trim();
    loop {
        let next = host
            .strip_suffix('.')
            .or_else(|| {
                host.strip_prefix('[')
                    .and_then(|inner| inner.strip_suffix(']'))
            })
            .unwrap_or(host);
        if next == host {
            break;
        }
        host = next;
    }
    host.to_lowercase()
}

/// Makes text from files or other programs safe for a one-line notice:
/// control characters and those that reorder or hide text become `?`, and it is cut to
/// 80 characters.
pub(crate) fn printable(text: &str) -> String {
    printable_max(text, 80)
}

/// [`printable`], cut to `max` characters.
pub(crate) fn printable_max(text: &str, max: usize) -> String {
    let mut out: String = text
        .chars()
        .take(max)
        .map(|c| {
            if crate::cleantext::is_hidden(c) {
                '?'
            } else {
                c
            }
        })
        .collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

/// "Could not read {file}: {error}" with a printable error.
pub(crate) fn read_error(file: &std::path::Path, error: impl std::fmt::Display) -> String {
    fill(
        tr("Could not read {file}: {error}"),
        &[
            ("file", &printable(&file.display().to_string())),
            ("error", &printable(&error.to_string())),
        ],
    )
}

/// "Could not save {file}: {error}" with a printable error.
pub(crate) fn write_error(file: &std::path::Path, error: impl std::fmt::Display) -> String {
    fill(
        tr("Could not save {file}: {error}"),
        &[
            ("file", &printable(&file.display().to_string())),
            ("error", &printable(&error.to_string())),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparable_hosts_have_one_form() {
        for (raw, host) in [
            ("root@[FE80::1]", "fe80::1"),
            ("[fe80::1].", "fe80::1"),
            ("[fe80::1.]", "fe80::1"),
            (" ann@Web-01.Example. ", "web-01.example"),
            ("web", "web"),
            ("", ""),
        ] {
            assert_eq!(comparable_host(raw), host, "{raw}");
            assert_eq!(comparable_host(host), host, "{raw} again");
        }
    }

    struct Fixed(&'static str, Result<Vec<Host>, String>);

    impl HostSource for Fixed {
        fn id(&self) -> &str {
            self.0
        }
        fn label(&self) -> String {
            format!("Label {}", self.0)
        }
        fn load(&self) -> Result<Vec<Host>, String> {
            self.1.clone()
        }
    }

    struct Panics;

    impl HostSource for Panics {
        fn id(&self) -> &str {
            "panics"
        }
        fn label(&self) -> String {
            "Panics".to_owned()
        }
        fn load(&self) -> Result<Vec<Host>, String> {
            panic!("broken source")
        }
    }

    fn host(name: &str, id: &str) -> Host {
        Host {
            name: name.to_owned(),
            user: None,
            source: SourceId::Other {
                id: id.to_owned(),
                label: id.to_owned(),
            },
            connect: Connect::Ssh,
        }
    }

    #[test]
    fn source_ids_are_stable() {
        assert_eq!(SourceId::SshConfig.id(), "ssh");
        assert_eq!(SourceId::List("DNS live".into()).id(), "list:DNS live");
        assert_eq!(SourceId::History.id(), "history");
        assert_eq!(SourceId::Teleport.id(), "teleport");
        assert_eq!(
            SourceId::Other {
                id: "cams".into(),
                label: "CAMS".into()
            }
            .id(),
            "cams"
        );
        assert_eq!(SourceId::List("DNS live".into()).label(), "DNS live");
        assert_eq!(
            SourceId::Other {
                id: "cams".into(),
                label: "CAMS".into()
            }
            .label(),
            "CAMS"
        );
    }

    #[test]
    fn connection_ids_round_trip() {
        for connect in [
            Connect::Ssh,
            Connect::Tsh,
            Connect::Mosh,
            Connect::Telnet(23),
            Connect::Telnet(2001),
            Connect::Telnet(65535),
            Connect::SshPort(2222),
            Connect::SshPort(65535),
            Connect::Serial,
        ] {
            assert_eq!(
                Connect::from_id(&connect.id()),
                Some(connect),
                "{connect:?}"
            );
            let json = serde_json::to_string(&connect).unwrap();
            assert_eq!(serde_json::from_str::<Connect>(&json).unwrap(), connect);
        }
        assert_eq!(Connect::Telnet(23).id(), "telnet");
        assert_eq!(Connect::Telnet(2001).id(), "telnet:2001");
        assert_eq!(Connect::SshPort(2222).id(), "ssh:2222");
        assert!(Connect::SshPort(2222).is_ssh() && !Connect::Tsh.is_ssh());
        for bad in [
            "",
            "SSH",
            "rsh",
            "telnet:",
            "telnet:0",
            "telnet:65536",
            "telnet:+23",
            "telnet:-1",
            "telnet: 23",
            "telnet:023456",
            "telnet:2x",
            "serial:a",
            "ssh:",
            "ssh:22",
            "ssh:0",
            "ssh:65536",
            "ssh:+2222",
            "ssh:2x",
            "ssh: 2222",
            "tsh:2222",
        ] {
            assert_eq!(Connect::from_id(bad), None, "{bad:?}");
        }
        assert!(serde_json::from_str::<Connect>("\"rsh\"").is_err());
        assert!(Connect::Telnet(23).unencrypted() && !Connect::Mosh.unencrypted());
    }

    #[test]
    fn target_includes_the_user() {
        let mut h = host("db1", "x");
        assert_eq!(h.target(), "db1");
        h.user = Some("root".into());
        assert_eq!(h.target(), "root@db1");
    }

    #[test]
    fn one_failing_source_does_not_break_the_others() {
        let mut registry = Registry::new();
        assert!(registry.register(Box::new(Fixed(
            "a",
            Ok(vec![host("a1", "a"), host("a2", "a")])
        ))));
        assert!(registry.register(Box::new(Fixed("b", Err("offline".into())))));
        assert!(registry.register(Box::new(Panics)));
        assert!(registry.register(Box::new(Fixed("c", Ok(vec![host("c1", "c")])))));
        // Same id again: ignored.
        assert!(!registry.register(Box::new(Fixed("a", Ok(vec![host("zz", "a")])))));
        assert_eq!(registry.ids(), ["a", "b", "panics", "c"]);

        let loaded = registry.load();
        let names: Vec<&str> = loaded.hosts.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["a1", "a2", "c1"]);
        assert_eq!(loaded.errors.len(), 2);
        assert_eq!(
            loaded.errors[0],
            SourceError {
                source: "b".into(),
                label: "Label b".into(),
                message: "offline".into()
            }
        );
        assert_eq!(loaded.errors[0].notice(), "Label b: offline");
        assert_eq!(loaded.errors[1].source, "panics");
    }

    #[test]
    fn builtin_sources_follow_the_flags() {
        assert_eq!(
            Registry::with_builtin(|_| true).ids(),
            ["history", "lists", "ssh", "teleport"]
        );
        assert_eq!(
            Registry::with_builtin(|id| id != "teleport" && id != "lists").ids(),
            ["history", "ssh"]
        );
        assert!(Registry::with_builtin(|_| false).ids().is_empty());
        // In tests the built-in sources never touch the user's real files or tsh.
        let loaded = Registry::with_builtin(|_| true).load();
        assert!(
            loaded.hosts.is_empty() && loaded.errors.is_empty(),
            "{loaded:?}"
        );
    }

    #[test]
    fn printable_removes_control_characters_and_cuts() {
        assert_eq!(printable("a\x1b[31m\nb"), "a?[31m?b");
        let long = "x".repeat(100);
        assert_eq!(printable(&long), format!("{}…", "x".repeat(80)));
    }
}
