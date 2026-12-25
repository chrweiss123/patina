// SPDX-License-Identifier: GPL-3.0-or-later
//! SSH tunnels (port forwards): the profiles of `tunnels.toml`, their validation and the
//! warnings shown for them.
//!
//! A tunnel is started only when the user clicks Start; nothing here starts anything. The
//! ssh command line is built in [`argv`] only, from values that passed [`check`]: every host
//! and user name comes from a strict character set and never starts with `-`, the listen
//! address is an IP literal and ports are numbers, so no value can be read as an option.
//!
//! Plain Rust without iced (the fuzz crate compiles it too).

pub mod allowed;
pub mod argv;
pub mod file;
pub mod probe;
pub mod status;

use std::net::{IpAddr, Ipv6Addr};

use crate::config::Value;
use crate::hosts::launch::{validate_host, validate_user};
use crate::hosts::printable_max;
use crate::i18n::{fill, tr};

/// Most tunnels kept from the file.
pub const MAX_TUNNELS: usize = 64;
/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 64;
/// Most jump hosts of one tunnel.
pub const MAX_JUMPS: usize = 4;
/// Largest tunnels file that is read (and written).
pub const MAX_FILE_BYTES: u64 = 64 << 10;
/// The listen address of a new tunnel (and of one without `bind`).
pub const DEFAULT_BIND: &str = "127.0.0.1";

/// How a value is shown in a message or a summary (control characters made visible).
const SHOWN_CHARS: usize = 64;

/// The kind of forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// `-L`: a port here leads to a target seen from the ssh host.
    Local,
    /// `-D`: a SOCKS proxy here, connections leave from the ssh host.
    Socks,
    /// `-R`: a port on the ssh host leads to a target seen from this computer.
    Remote,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Local, Kind::Socks, Kind::Remote];

    /// The id in `tunnels.toml` and in the policy.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Local => "local",
            Kind::Socks => "socks",
            Kind::Remote => "remote",
        }
    }

    /// The kind of an id (exact, lower case).
    pub fn from_id(id: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.id() == id)
    }

    /// ssh's option for it.
    pub fn flag(self) -> &'static str {
        match self {
            Kind::Local => "-L",
            Kind::Socks => "-D",
            Kind::Remote => "-R",
        }
    }

    /// For the user (translated).
    pub fn label(self) -> &'static str {
        match self {
            Kind::Local => tr("Local (-L)"),
            Kind::Socks => tr("SOCKS (-D)"),
            Kind::Remote => tr("Remote (-R)"),
        }
    }

    /// Whether it forwards to a target (local and remote; SOCKS has none).
    pub fn has_target(self) -> bool {
        self != Kind::Socks
    }
}

/// One `[[tunnel]]` as the user (or the settings page) wrote it. [`check`] says whether it can
/// start; `problem` holds why not (set by [`check_set`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Tunnel {
    pub name: String,
    pub kind: Kind,
    /// The ssh host: an alias of `~/.ssh/config`, a name or an IP address.
    pub host: String,
    /// The login name (else ssh and `~/.ssh/config` decide).
    pub user: Option<String>,
    /// The ssh port (else ssh and `~/.ssh/config` decide).
    pub ssh_port: Option<u16>,
    /// Jump hosts (`-J`), in this order, each `[user@]host[:port]`.
    pub jump: Vec<String>,
    /// The listen address as written (local and SOCKS: here; remote: on the ssh host).
    pub bind: String,
    /// The listen port (0: missing).
    pub listen: u16,
    /// Local: seen from the ssh host; remote: seen from this computer. None for SOCKS.
    pub target: Option<String>,
    pub target_port: Option<u16>,
    /// Keys that are unknown, of the wrong kind or there a second time, kept as they were read
    /// (they are written back, so nothing is lost; any of them keeps the tunnel from starting).
    pub(crate) extra: Vec<(String, Value)>,
    /// Why the tunnel cannot start (`None`: it can).
    pub problem: Option<Problem>,
}

impl Default for Tunnel {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: Kind::Local,
            host: String::new(),
            user: None,
            ssh_port: None,
            jump: Vec::new(),
            bind: DEFAULT_BIND.to_owned(),
            listen: 0,
            target: None,
            target_port: None,
            extra: Vec::new(),
            problem: None,
        }
    }
}

impl Tunnel {
    /// The key of its name: names are the same when their keys are.
    pub fn key(&self) -> String {
        name_key(&self.name)
    }

    /// One line about what it does, e.g. `-L 127.0.0.1:5432 → db.internal:5432 via db-bastion`
    /// (control characters made visible; also for a tunnel with a problem).
    pub fn summary(&self) -> String {
        let shown = |text: &str| printable_max(text, SHOWN_CHARS);
        let from = format!("{}:{}", shown(&addr(&self.bind)), self.listen);
        let host = shown(&self.host);
        if self.kind.has_target() {
            let to = format!(
                "{}:{}",
                shown(&addr(self.target.as_deref().unwrap_or("?"))),
                self.target_port.unwrap_or(0)
            );
            fill(
                tr("{flag} {from} → {to} via {host}"),
                &[
                    ("flag", self.kind.flag()),
                    ("from", &from),
                    ("to", &to),
                    ("host", &host),
                ],
            )
        } else {
            fill(
                tr("{flag} {from} via {host}"),
                &[("flag", self.kind.flag()), ("from", &from), ("host", &host)],
            )
        }
    }

    /// `bind:listen` as shown and as ssh reads it (IPv6 in brackets).
    pub fn listen_text(&self) -> String {
        format!("{}:{}", addr(&self.bind), self.listen)
    }

    /// `target:port` as shown (IPv6 in brackets), for local and remote tunnels.
    pub fn target_text(&self) -> Option<String> {
        let target = self.target.as_deref()?;
        Some(format!("{}:{}", addr(target), self.target_port?))
    }
}

/// The key of a name: trimmed, lower case.
pub fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Everything in `tunnels.toml`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TunnelSet {
    pub list: Vec<Tunnel>,
}

impl TunnelSet {
    /// The tunnel of this name (case does not count).
    pub fn get(&self, name: &str) -> Option<&Tunnel> {
        let key = name_key(name);
        self.list.iter().find(|tunnel| tunnel.key() == key)
    }
}

/// Why a tunnel cannot start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    NoName,
    NameTooLong,
    NameHidden,
    NameTwice,
    BadKind,
    BadHost(String),
    BadUser(String),
    BadPort,
    BadJump(String),
    TooManyJumps,
    BadBind(String),
    NoTarget,
    TargetForSocks,
    BadTarget(String),
    /// A known key with a value Patina cannot use, or given twice.
    BadValue(String),
    /// A key Patina does not know (perhaps from a newer version).
    UnknownKey(String),
    /// A line inside the tunnel could not be read (kept as [`BROKEN_LINE`] in `extra`, so the
    /// tunnel stays refused after a save, until the file is fixed).
    BrokenLine,
    /// An IPv6 address as a jump host other than the last (ssh passes those through a shell,
    /// where the brackets are a pattern).
    Ipv6Jump(String),
}

impl Problem {
    /// For the user (translated; values from the file made printable).
    pub fn message(&self) -> String {
        let shown = |text: &str| printable_max(text, SHOWN_CHARS);
        match self {
            Problem::NoName => tr("The tunnel needs a name.").to_owned(),
            Problem::NameTooLong => fill(
                tr("The name is longer than {count} characters."),
                &[("count", &MAX_NAME_CHARS.to_string())],
            ),
            Problem::NameHidden => {
                tr("The name has control characters or characters that are not shown.").to_owned()
            }
            Problem::NameTwice => tr("Another tunnel has the same name.").to_owned(),
            Problem::BadKind => {
                tr("Unknown kind of tunnel; use local, socks or remote.").to_owned()
            }
            Problem::BadHost(host) if host.is_empty() => {
                tr("The tunnel needs an SSH host.").to_owned()
            }
            Problem::BadHost(host) => {
                fill(tr("Invalid host name: {host}"), &[("host", &shown(host))])
            }
            Problem::BadUser(user) => {
                fill(tr("Invalid user name: {user}"), &[("user", &shown(user))])
            }
            Problem::BadPort => tr("Ports are numbers from 1 to 65535.").to_owned(),
            Problem::BadJump(hop) => fill(
                tr("Invalid jump host: {host} (use [user@]host[:port])"),
                &[("host", &shown(hop))],
            ),
            Problem::TooManyJumps => fill(
                tr("At most {count} jump hosts."),
                &[("count", &MAX_JUMPS.to_string())],
            ),
            Problem::BadBind(bind) => fill(
                tr("The listen address must be an IP address such as 127.0.0.1 or ::1: {bind}"),
                &[("bind", &shown(bind))],
            ),
            Problem::NoTarget => {
                tr("Local and remote tunnels need a target host and port.").to_owned()
            }
            Problem::TargetForSocks => {
                tr("A SOCKS tunnel has no target; leave the target host and port empty.").to_owned()
            }
            Problem::BadTarget(target) => fill(
                tr("Invalid target host: {host}"),
                &[("host", &shown(target))],
            ),
            Problem::BadValue(key) => fill(
                tr("The setting “{key}” has a value Patina cannot use or is given twice."),
                &[("key", &shown(key))],
            ),
            Problem::UnknownKey(key) => fill(
                tr("Unknown setting “{key}” (perhaps from a newer Patina)."),
                &[("key", &shown(key))],
            ),
            Problem::BrokenLine => {
                tr("A line of this tunnel in tunnels.toml could not be read. Fix the file.")
                    .to_owned()
            }
            Problem::Ipv6Jump(hop) => fill(
                tr("An IPv6 address works only as the last jump host: {host}. Use a name from ~/.ssh/config for the others."),
                &[("host", &shown(hop))],
            ),
        }
    }
}

/// Something to know about a tunnel that can start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    /// The listen address is not a loopback address.
    NotLoopback,
    /// The listen port is below 1024.
    Privileged,
    /// Every remote tunnel.
    Remote,
}

impl Warning {
    /// For the user (translated), about `tunnel`.
    pub fn message(self, tunnel: &Tunnel) -> String {
        let shown = |text: &str| printable_max(text, SHOWN_CHARS);
        match (self, tunnel.kind) {
            (Warning::NotLoopback, Kind::Remote) => tr(
                "Others who can reach the ssh host can reach this port if its server allows it (GatewayPorts).",
            )
            .to_owned(),
            (Warning::NotLoopback, _) => tr(
                "Other computers in your network can use this tunnel. Keep 127.0.0.1 unless you need that.",
            )
            .to_owned(),
            (Warning::Privileged, Kind::Remote) => tr(
                "Ports below 1024 on the ssh host need a root login there; the ssh host will probably refuse it.",
            )
            .to_owned(),
            (Warning::Privileged, _) => tr(
                "Ports below 1024 need administrator rights; ssh will probably not be able to listen.",
            )
            .to_owned(),
            (Warning::Remote, _) => fill(
                tr("A remote tunnel opens a way from {host} into this computer. Anyone who can reach port {port} there reaches {target}:{tport} here. If the server has GatewayPorts yes, the port is open to everyone who can reach the ssh host, whatever listen address you choose. Use it only with hosts you trust."),
                &[
                    ("host", &shown(&tunnel.host)),
                    ("port", &tunnel.listen.to_string()),
                    ("target", &shown(&addr(tunnel.target.as_deref().unwrap_or("?")))),
                    ("tport", &tunnel.target_port.unwrap_or(0).to_string()),
                ],
            ),
        }
    }
}

/// Whether `host` may be the ssh host, a jump host or a target: [`validate_host`] (strict
/// characters, never a leading `-`) and no `%` (IPv6 zones are not supported for tunnels:
/// `%` is a placeholder in ssh's ProxyJump and ProxyCommand).
pub fn valid_host(host: &str) -> bool {
    validate_host(host) && !host.contains('%')
}

/// A listen address: an IP literal only (IPv4 or IPv6, without brackets or zone).
pub fn parse_bind(text: &str) -> Option<IpAddr> {
    text.parse().ok()
}

/// Whether `bind` is a loopback address (127.0.0.0/8 or ::1).
pub fn is_loopback(bind: &str) -> bool {
    parse_bind(bind).is_some_and(|address| address.is_loopback())
}

/// An address as ssh reads it in a forward: IPv6 in brackets (brackets in the text first
/// removed), anything else as it is.
pub fn addr(text: &str) -> String {
    let bare = text
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(text);
    if bare.contains(':') {
        format!("[{bare}]")
    } else {
        bare.to_owned()
    }
}

/// A host name without the brackets an IPv6 address may have (as ssh takes it after `--`).
pub fn bare_host(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host)
}

/// A port as text: 1 to 65535, digits only.
pub fn parse_port(text: &str) -> Option<u16> {
    if text.is_empty() || text.len() > 5 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok().filter(|port| *port > 0)
}

/// A jump host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hop {
    pub user: Option<String>,
    /// Without brackets.
    pub host: String,
    pub port: Option<u16>,
}

/// Reads `[user@]host[:port]` or `[user@][ipv6][:port]`; `None` if any part is not valid.
pub fn parse_hop(text: &str) -> Option<Hop> {
    let (user, rest) = match text.split_once('@') {
        Some((user, rest)) => (Some(user), rest),
        None => (None, text),
    };
    if user.is_some_and(|user| !validate_user(user)) {
        return None;
    }
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        let (address, after) = inner.split_once(']')?;
        address.parse::<Ipv6Addr>().ok()?;
        let port = match after {
            "" => None,
            _ => Some(parse_port(after.strip_prefix(':')?)?),
        };
        (address, port)
    } else {
        let (host, port) = match rest.split_once(':') {
            Some((host, port)) => (host, Some(parse_port(port)?)),
            None => (rest, None),
        };
        if !valid_host(host) || host.contains(':') {
            return None;
        }
        (host, port)
    };
    Some(Hop {
        user: user.map(str::to_owned),
        host: host.to_owned(),
        port,
    })
}

impl Hop {
    /// As ssh's `-J` reads it, rebuilt from the parts (never the user's text as it was).
    pub fn arg(&self) -> String {
        let mut out = String::new();
        if let Some(user) = &self.user {
            out += user;
            out += "@";
        }
        out += &addr(&self.host);
        if let Some(port) = self.port {
            out += &format!(":{port}");
        }
        out
    }
}

/// The key under which a line of a tunnel that could not be read is kept in `extra` (never one
/// of [`KEYS`]).
pub const BROKEN_LINE: &str = "broken_line";

/// The keys of a `[[tunnel]]`.
pub const KEYS: [&str; 10] = [
    "name",
    "kind",
    "host",
    "user",
    "ssh_port",
    "jump",
    "bind",
    "listen",
    "target",
    "target_port",
];

fn check_name(name: &str) -> Result<(), Problem> {
    let name = name.trim();
    if name.is_empty() {
        Err(Problem::NoName)
    } else if name.chars().any(crate::cleantext::is_hidden) {
        Err(Problem::NameHidden)
    } else if name.chars().count() > MAX_NAME_CHARS {
        Err(Problem::NameTooLong)
    } else {
        Ok(())
    }
}

/// The problem of a key kept in `extra`.
fn extra_problem(key: &str) -> Problem {
    match key {
        "kind" => Problem::BadKind,
        "ssh_port" | "listen" | "target_port" => Problem::BadPort,
        BROKEN_LINE => Problem::BrokenLine,
        _ if KEYS.contains(&key) => Problem::BadValue(key.to_owned()),
        _ => Problem::UnknownKey(key.to_owned()),
    }
}

/// Whether `tunnel` can start, and what to warn about. Checks every value again (the stored
/// `problem` is not trusted); [`argv::command`] calls it before it builds a command.
pub fn check(tunnel: &Tunnel) -> Result<Vec<Warning>, Problem> {
    check_name(&tunnel.name)?;
    if let Some((key, _)) = tunnel.extra.first() {
        return Err(extra_problem(key));
    }
    if !valid_host(&tunnel.host) {
        return Err(Problem::BadHost(tunnel.host.clone()));
    }
    if let Some(user) = &tunnel.user {
        if !validate_user(user) {
            return Err(Problem::BadUser(user.clone()));
        }
    }
    if tunnel.ssh_port == Some(0) || tunnel.listen == 0 || tunnel.target_port == Some(0) {
        return Err(Problem::BadPort);
    }
    if tunnel.jump.len() > MAX_JUMPS {
        return Err(Problem::TooManyJumps);
    }
    if let Some(hop) = tunnel.jump.iter().find(|hop| parse_hop(hop).is_none()) {
        return Err(Problem::BadJump(hop.clone()));
    }
    // ssh runs every jump host but the last through a shell (ProxyCommand), where an IPv6
    // address in brackets is a pattern.
    let before_last = tunnel.jump.len().saturating_sub(1);
    if let Some(hop) = tunnel.jump[..before_last]
        .iter()
        .find(|hop| parse_hop(hop).is_some_and(|hop| hop.host.parse::<Ipv6Addr>().is_ok()))
    {
        return Err(Problem::Ipv6Jump(hop.clone()));
    }
    let Some(bind) = parse_bind(&tunnel.bind) else {
        return Err(Problem::BadBind(tunnel.bind.clone()));
    };
    if tunnel.kind.has_target() {
        let (Some(target), Some(_)) = (&tunnel.target, tunnel.target_port) else {
            return Err(Problem::NoTarget);
        };
        if !valid_host(target) {
            return Err(Problem::BadTarget(target.clone()));
        }
    } else if tunnel.target.is_some() || tunnel.target_port.is_some() {
        return Err(Problem::TargetForSocks);
    }
    let mut warnings = Vec::new();
    if !bind.is_loopback() {
        warnings.push(Warning::NotLoopback);
    }
    if tunnel.listen < 1024 {
        warnings.push(Warning::Privileged);
    }
    if tunnel.kind == Kind::Remote {
        warnings.push(Warning::Remote);
    }
    Ok(warnings)
}

/// Sets `problem` of every tunnel: its own, or [`Problem::NameTwice`] for the second and
/// later tunnel of a name (case does not count).
pub fn check_set(set: &mut TunnelSet) {
    let mut seen = std::collections::HashSet::new();
    for tunnel in &mut set.list {
        tunnel.problem = check(tunnel).err();
        let fresh = seen.insert(tunnel.key());
        if tunnel.problem.is_none() && !fresh {
            tunnel.problem = Some(Problem::NameTwice);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A valid local tunnel.
    pub(crate) fn local(name: &str) -> Tunnel {
        Tunnel {
            name: name.to_owned(),
            host: "db-bastion".to_owned(),
            listen: 5432,
            target: Some("db.internal".to_owned()),
            target_port: Some(5432),
            ..Tunnel::default()
        }
    }

    #[test]
    fn kinds_have_ids_and_flags() {
        for kind in Kind::ALL {
            assert_eq!(Kind::from_id(kind.id()), Some(kind));
        }
        assert_eq!(Kind::from_id("Local"), None);
        assert_eq!(Kind::from_id(""), None);
        assert_eq!(
            Kind::ALL.map(Kind::flag),
            ["-L", "-D", "-R"],
            "the order of the flags"
        );
    }

    #[test]
    fn a_valid_tunnel_passes_with_its_warnings() {
        assert_eq!(check(&local("db")), Ok(Vec::new()));
        let socks = Tunnel {
            kind: Kind::Socks,
            target: None,
            target_port: None,
            listen: 1080,
            ..local("s")
        };
        assert_eq!(check(&socks), Ok(Vec::new()));
        let open = Tunnel {
            bind: "0.0.0.0".into(),
            listen: 80,
            ..local("o")
        };
        assert_eq!(
            check(&open),
            Ok(vec![Warning::NotLoopback, Warning::Privileged])
        );
        let remote = Tunnel {
            kind: Kind::Remote,
            ..local("r")
        };
        assert_eq!(check(&remote), Ok(vec![Warning::Remote]));
        let text = Warning::Remote.message(&remote);
        assert!(
            text.contains("db-bastion") && text.contains("5432"),
            "{text}"
        );
        let six = Tunnel {
            bind: "::1".into(),
            host: "[fe80::2]".into(),
            target: Some("2001:db8::5".into()),
            user: Some("deploy".into()),
            ssh_port: Some(2222),
            jump: vec!["jump1.example.org".into(), "admin@[::1]:2222".into()],
            ..local("six")
        };
        assert_eq!(check(&six), Ok(Vec::new()));
    }

    #[test]
    fn injection_and_odd_values_are_problems() {
        for host in [
            "",
            "-oProxyCommand=sh",
            "--",
            "-J",
            "a b",
            "a;b",
            "$(id)",
            "`id`",
            "a\nb",
            "fe80::1%eth0",
            "h%h",
            "a,b",
            "user@host",
        ] {
            let tunnel = Tunnel {
                host: host.into(),
                ..local("x")
            };
            assert_eq!(
                check(&tunnel),
                Err(Problem::BadHost(host.into())),
                "{host:?}"
            );
        }
        for user in ["-oUser=x", "-l", "", "a b", "a@b"] {
            let tunnel = Tunnel {
                user: Some(user.into()),
                ..local("x")
            };
            assert_eq!(
                check(&tunnel),
                Err(Problem::BadUser(user.into())),
                "{user:?}"
            );
        }
        for hop in [
            "-oProxyCommand=x",
            "a,b",
            "[::1",
            "u@-h",
            "h:0",
            "h:65536",
            "h:+22",
            "::1",
            "[fe80::1%eth0]",
            "-u@h",
            "h:22:33",
            "",
        ] {
            let tunnel = Tunnel {
                jump: vec![hop.into()],
                ..local("x")
            };
            assert_eq!(check(&tunnel), Err(Problem::BadJump(hop.into())), "{hop:?}");
        }
        for target in ["-x", "a b", "h%1"] {
            let tunnel = Tunnel {
                target: Some(target.into()),
                ..local("x")
            };
            assert_eq!(
                check(&tunnel),
                Err(Problem::BadTarget(target.into())),
                "{target:?}"
            );
        }
        for bind in [
            "-1",
            "127.0.0.1 -oX",
            "localhost",
            "[::1]",
            "",
            "*",
            "fe80::1%eth0",
        ] {
            let tunnel = Tunnel {
                bind: bind.into(),
                ..local("x")
            };
            assert_eq!(
                check(&tunnel),
                Err(Problem::BadBind(bind.into())),
                "{bind:?}"
            );
        }
        let ports = [
            Tunnel {
                listen: 0,
                ..local("x")
            },
            Tunnel {
                ssh_port: Some(0),
                ..local("x")
            },
            Tunnel {
                target_port: Some(0),
                ..local("x")
            },
        ];
        for tunnel in ports {
            assert_eq!(check(&tunnel), Err(Problem::BadPort));
        }
        let too_many = Tunnel {
            jump: vec!["j".into(); MAX_JUMPS + 1],
            ..local("x")
        };
        assert_eq!(check(&too_many), Err(Problem::TooManyJumps));
        let no_target = Tunnel {
            target_port: None,
            ..local("x")
        };
        assert_eq!(check(&no_target), Err(Problem::NoTarget));
        let socks_target = Tunnel {
            kind: Kind::Socks,
            ..local("x")
        };
        assert_eq!(check(&socks_target), Err(Problem::TargetForSocks));
    }

    #[test]
    fn names_are_checked() {
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        for (name, problem) in [
            ("", Problem::NoName),
            ("   ", Problem::NoName),
            ("a\nb", Problem::NameHidden),
            ("a\u{202e}b", Problem::NameHidden),
            (long.as_str(), Problem::NameTooLong),
        ] {
            let tunnel = Tunnel {
                name: name.to_owned(),
                ..local("x")
            };
            assert_eq!(check(&tunnel), Err(problem), "{name:?}");
        }
        let mut set = TunnelSet {
            list: vec![local("DB"), local("db "), local("other")],
        };
        check_set(&mut set);
        assert_eq!(set.list[0].problem, None);
        assert_eq!(set.list[1].problem, Some(Problem::NameTwice));
        assert_eq!(set.list[2].problem, None);
        assert_eq!(set.get(" Db").map(|t| t.name.as_str()), Some("DB"));
        assert!(set.get("nope").is_none());
    }

    #[test]
    fn extra_keys_keep_a_tunnel_from_starting() {
        for (key, problem) in [
            ("kind", Problem::BadKind),
            ("listen", Problem::BadPort),
            ("host", Problem::BadValue("host".into())),
            ("colour", Problem::UnknownKey("colour".into())),
        ] {
            let tunnel = Tunnel {
                extra: vec![(key.to_owned(), Value::Bool(true))],
                ..local("x")
            };
            assert_eq!(check(&tunnel), Err(problem), "{key}");
        }
    }

    #[test]
    fn hops_are_rebuilt_from_their_parts() {
        let hop = parse_hop("admin@jump2.example.org:2222").unwrap();
        assert_eq!(hop.user.as_deref(), Some("admin"));
        assert_eq!(hop.host, "jump2.example.org");
        assert_eq!(hop.port, Some(2222));
        assert_eq!(hop.arg(), "admin@jump2.example.org:2222");
        assert_eq!(
            parse_hop("[2001:db8::1]:22").unwrap().arg(),
            "[2001:db8::1]:22"
        );
        assert_eq!(parse_hop("[::1]").unwrap().arg(), "[::1]");
        assert_eq!(parse_hop("j").unwrap().arg(), "j");
    }

    #[test]
    fn addresses_and_summaries() {
        assert_eq!(addr("::1"), "[::1]");
        assert_eq!(addr("[::1]"), "[::1]");
        assert_eq!(addr("127.0.0.1"), "127.0.0.1");
        assert_eq!(bare_host("[fe80::2]"), "fe80::2");
        assert!(is_loopback("127.0.0.1") && is_loopback("::1") && is_loopback("127.0.0.2"));
        assert!(!is_loopback("0.0.0.0") && !is_loopback("localhost"));
        assert_eq!(parse_port("22"), Some(22));
        for bad in ["", "0", "65536", "+1", "-1", " 1", "123456"] {
            assert_eq!(parse_port(bad), None, "{bad:?}");
        }
        assert_eq!(
            local("db").summary(),
            "-L 127.0.0.1:5432 → db.internal:5432 via db-bastion"
        );
        let socks = Tunnel {
            kind: Kind::Socks,
            target: None,
            target_port: None,
            listen: 1080,
            host: "a\x1bb".into(),
            ..local("s")
        };
        assert_eq!(socks.summary(), "-D 127.0.0.1:1080 via a?b");
    }

    #[test]
    fn an_ipv6_jump_host_works_only_as_the_last_one() {
        let with = |jump: &[&str]| Tunnel {
            jump: jump.iter().map(|hop| (*hop).to_owned()).collect(),
            ..local("j")
        };
        assert_eq!(
            check(&with(&["[2001:db8::1]:22", "bastion"])),
            Err(Problem::Ipv6Jump("[2001:db8::1]:22".into()))
        );
        assert_eq!(
            check(&with(&["ops@[::1]", "a", "b"])),
            Err(Problem::Ipv6Jump("ops@[::1]".into()))
        );
        assert!(check(&with(&["bastion", "[2001:db8::1]"])).is_ok());
        assert!(check(&with(&["[::1]"])).is_ok());
        assert!(check(&with(&["a", "10.0.0.1:2222", "[::1]:22"])).is_ok());
        assert_eq!(
            check(&Tunnel {
                extra: vec![(BROKEN_LINE.to_owned(), Value::Str(String::from("jump = [")))],
                ..local("b")
            }),
            Err(Problem::BrokenLine)
        );
        assert!(!KEYS.contains(&BROKEN_LINE));
    }

    #[test]
    fn every_problem_has_a_message() {
        for problem in [
            Problem::NoName,
            Problem::NameTooLong,
            Problem::NameHidden,
            Problem::NameTwice,
            Problem::BadKind,
            Problem::BadHost(String::new()),
            Problem::BadHost("a\x1b".into()),
            Problem::BadUser("u".into()),
            Problem::BadPort,
            Problem::BadJump("j".into()),
            Problem::TooManyJumps,
            Problem::BadBind("b".into()),
            Problem::NoTarget,
            Problem::TargetForSocks,
            Problem::BadTarget("t".into()),
            Problem::BadValue("k".into()),
            Problem::UnknownKey("k".into()),
            Problem::BrokenLine,
            Problem::Ipv6Jump("[::1]".into()),
        ] {
            let text = problem.message();
            assert!(!text.is_empty() && !text.contains('\x1b'), "{problem:?}");
        }
    }

    #[test]
    fn the_texts_are_translated() {
        for source in [
            include_str!("mod.rs"),
            include_str!("file.rs"),
            include_str!("argv.rs"),
            include_str!("allowed.rs"),
        ] {
            crate::i18n::tests::assert_translated(source);
        }
    }
}
