// SPDX-License-Identifier: GPL-3.0-or-later
//! The file `relays.toml` next to the config file: the registered relays, which relays each
//! paired device may be reached through (in order), and the direct path. Nothing secret: the
//! access keys and the address secrets are in the keyring (`access.rs`). The same small TOML
//! subset as `config.toml`:
//!
//! ```toml
//! version = 1
//! reachable = false           # paired devices may reach this one (the remote end runs)
//! while_closed = false        # also while the window is closed (in the session service)
//! pq_only = true              # the outer layer (TLS) only with a hybrid post-quantum group
//!
//! [[relay]]
//! name = "home"
//! host = "relay.example.org"
//! port = 7443
//! mode = "tls"                # "tls", "wss" (the relay serves WebSocket) or "proxy"
//! path = "/"                  # the WebSocket path (wss, proxy)
//! fingerprint = "ab12:…"      # the pinned identity of the relay
//!
//! [[device]]                  # a paired device (its fingerprint, see docs/protocol.md)
//! fingerprint = "0123…"
//! relays = ["home", "work"]   # tried in this order
//! addresses = ["home=…"]      # the device's address at each relay (it tells us)
//! direct = "192.168.1.20:7450" # optional: its direct path, tried first
//!
//! [direct]
//! enabled = false
//! listen = ["192.168.1.10:7450"]   # only these addresses, never 0.0.0.0
//! ```
//!
//! Reading never fails and never panics: an entry with a value that does not fit is left out
//! and counted (the file is then backed up before Patina rewrites it). Written with mode 600 into
//! a folder with mode 700, atomically. No relay is preset: the list starts empty.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use crate::config::{self, Line, Value};
use crate::formats::{self, Check, Kind as Format};
use crate::vpn::conf::domain_ok;

/// The largest file read.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
/// The most relays kept.
pub const MAX_RELAYS: usize = 32;
/// The most paired devices with routes.
pub const MAX_DEVICES: usize = 256;
/// The most addresses the direct path listens on.
pub const MAX_LISTEN: usize = 16;
/// The longest relay name.
pub const MAX_NAME_CHARS: usize = 32;
/// The longest WebSocket path.
pub const MAX_PATH_CHARS: usize = 256;
/// Bytes of a relay address (`patina_link::RelayAddress`).
pub const ADDR_LEN: usize = 16;

const HEADER: &str =
    "# Patina relays and paths (Settings → Remote access → Relays). Access keys are in the\n\
# keyring, never here. No relay is preset; Patina connects only to relays listed here.\n";

/// How a relay is reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The relay terminates TLS 1.3 itself; frames with a length in front.
    #[default]
    Tls,
    /// The relay terminates TLS 1.3 itself and speaks WebSocket inside.
    Wss,
    /// A reverse proxy with a public certificate terminates TLS and passes a WebSocket on.
    Proxy,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Tls, Mode::Wss, Mode::Proxy];

    pub fn key(self) -> &'static str {
        match self {
            Mode::Tls => "tls",
            Mode::Wss => "wss",
            Mode::Proxy => "proxy",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Mode::ALL.into_iter().find(|m| m.key() == key)
    }

    /// Whether frames travel inside a WebSocket (and `path` matters).
    pub fn websocket(self) -> bool {
        self != Mode::Tls
    }
}

/// The pinned identity of a relay: 32 bytes of SHA-384 of its public key, as the relay prints
/// it (16 groups of four lowercase hex digits with `:`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RelayFingerprint(String);

impl RelayFingerprint {
    /// Reads a fingerprint with or without the colons, in any case.
    pub fn parse(text: &str) -> Option<Self> {
        let hex: String = text
            .trim()
            .chars()
            .filter(|c| *c != ':' && *c != ' ')
            .collect::<String>()
            .to_ascii_lowercase();
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let groups: Vec<&str> = (0..16).map(|i| &hex[i * 4..i * 4 + 4]).collect();
        Some(Self(groups.join(":")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The first four groups, for lists.
    pub fn short(&self) -> &str {
        &self.0[..19]
    }
}

/// One registered relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relay {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub mode: Mode,
    /// The WebSocket path (`wss`, `proxy`); starts with `/`.
    pub path: String,
    pub fingerprint: RelayFingerprint,
}

impl Relay {
    /// Whether every field is usable.
    pub fn valid(&self) -> bool {
        name_ok(&self.name) && host_ok(&self.host) && self.port != 0 && path_ok(&self.path)
    }
}

/// A device's address at one relay (it registered it there and told us end to end).
pub type Addr = [u8; ADDR_LEN];

/// Through which paths a paired device is reached.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceRoute {
    /// The device's fingerprint (`patina_link::Fingerprint`, its text form).
    pub device: String,
    /// The relays it may be reached through, in order (names of [`Relay`]s).
    pub relays: Vec<String>,
    /// Its address at each relay, by relay name.
    pub addresses: Vec<(String, Addr)>,
    /// Its direct path (LAN, WireGuard), tried before the relays.
    pub direct: Option<SocketAddr>,
}

impl DeviceRoute {
    pub fn address_at(&self, relay: &str) -> Option<&Addr> {
        self.addresses
            .iter()
            .find(|(name, _)| name == relay)
            .map(|(_, a)| a)
    }
}

/// The direct path: incoming link connections on approved addresses only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Direct {
    /// Off by default; on only when the user switched it on (and the policy allows it).
    pub enabled: bool,
    /// The addresses to listen on, each bound on its own. Never an unspecified address.
    pub listen: Vec<SocketAddr>,
}

/// Everything in `relays.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub relays: Vec<Relay>,
    pub devices: Vec<DeviceRoute>,
    pub direct: Direct,
    /// Refuse relays whose outer layer has no hybrid post-quantum group.
    pub pq_only: bool,
    /// Paired devices may reach this device (off by default).
    pub reachable: bool,
    /// ... also while the window is closed: the session service is the remote end then.
    pub while_closed: bool,
}

impl Default for Paths {
    fn default() -> Self {
        Self {
            relays: Vec::new(),
            devices: Vec::new(),
            direct: Direct::default(),
            pq_only: true,
            reachable: false,
            while_closed: false,
        }
    }
}

impl Paths {
    pub fn relay(&self, name: &str) -> Option<&Relay> {
        self.relays.iter().find(|r| r.name == name)
    }

    pub fn route(&self, device: &str) -> Option<&DeviceRoute> {
        self.devices.iter().find(|d| d.device == device)
    }

    /// The relays `device` may be reached through, in its order, without relays that are no
    /// longer registered.
    pub fn relays_for(&self, device: &str) -> Vec<&Relay> {
        self.route(device)
            .map(|route| route.relays.iter().filter_map(|n| self.relay(n)).collect())
            .unwrap_or_default()
    }

    /// Removes a relay and every reference to it.
    pub fn remove_relay(&mut self, name: &str) {
        self.relays.retain(|r| r.name != name);
        for d in &mut self.devices {
            d.relays.retain(|n| n != name);
            d.addresses.retain(|(n, _)| n != name);
        }
    }
}

/// Whether `name` can name a relay: 1 to 32 letters, digits, spaces and `_ . + = -`, not
/// starting or ending with a space.
pub fn name_ok(name: &str) -> bool {
    crate::vpn::file::name_ok(name) && name.chars().count() <= MAX_NAME_CHARS
}

/// A host name or an IP address (IPv6 without brackets).
pub fn host_ok(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok() || domain_ok(host)
}

fn path_ok(path: &str) -> bool {
    path.starts_with('/')
        && path.chars().count() <= MAX_PATH_CHARS
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-._~%".contains(&b))
}

/// Whether the direct path may listen on `addr`: a concrete address (never 0.0.0.0 or ::)
/// and a port.
pub fn listen_ok(addr: &SocketAddr) -> bool {
    !addr.ip().is_unspecified() && !addr.ip().is_multicast() && addr.port() != 0
}

/// The form a device fingerprint is kept in: 64 lowercase hex digits.
pub fn device_key(text: &str) -> Option<String> {
    patina_link::Fingerprint::parse(text).map(|f| hex(&f.0))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex_addr(text: &str) -> Option<Addr> {
    if text.len() != ADDR_LEN * 2 || !text.is_ascii() {
        return None;
    }
    let mut out = [0u8; ADDR_LEN];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// `relays.toml` next to the config file (`$XDG_CONFIG_HOME/patina/`).
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name("relays.toml")
}

/// The result of reading the file text.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub paths: Paths,
    /// Entries, lines or keys that could not be used.
    pub dropped: usize,
    /// The format version, when it is newer than this Patina's.
    pub newer: Option<i64>,
}

enum Draft {
    Relay(Box<RelayDraft>),
    Device(DeviceRoute, bool),
}

#[derive(Default)]
struct RelayDraft {
    name: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    mode: Mode,
    path: Option<String>,
    fingerprint: Option<RelayFingerprint>,
    bad: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Top,
    Direct,
    Entry,
    Unknown,
}

/// Reads the text of `relays.toml`.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut draft: Option<Draft> = None;
    let mut section = Section::Top;
    let lines: Vec<&str> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        let parsed_line = match config::parse_line(line) {
            Some(Line::ArrayStart(key, first)) => {
                match config::scan_array(first, &lines[index..]) {
                    Ok((items, used)) => {
                        index += used;
                        Some(Line::Pair(key, Value::Array(items)))
                    }
                    Err(skip) => {
                        index += skip;
                        None
                    }
                }
            }
            other => other,
        };
        match parsed_line {
            Some(Line::Blank) => {}
            Some(Line::TableArray(name)) if name == "relay" || name == "device" => {
                finish(&mut draft, &mut parsed);
                draft = Some(if name == "relay" {
                    Draft::Relay(Box::default())
                } else {
                    Draft::Device(DeviceRoute::default(), false)
                });
                section = Section::Entry;
            }
            Some(Line::Table(name)) if name == "direct" => {
                finish(&mut draft, &mut parsed);
                section = Section::Direct;
            }
            Some(Line::Table(_) | Line::TableArray(_)) => {
                finish(&mut draft, &mut parsed);
                section = Section::Unknown;
                parsed.dropped += 1;
            }
            Some(Line::Pair(key, value)) => {
                let fits = match section {
                    Section::Top => top_pair(&mut parsed, &key, value),
                    Section::Direct => direct_pair(&mut parsed.paths.direct, &key, value),
                    Section::Entry => match draft.as_mut() {
                        Some(Draft::Relay(r)) => {
                            let ok = relay_pair(r, &key, value);
                            r.bad |= !ok;
                            true
                        }
                        Some(Draft::Device(d, bad)) => {
                            *bad |= !device_pair(d, &key, value);
                            true
                        }
                        None => false,
                    },
                    Section::Unknown => true,
                };
                if !fits {
                    parsed.dropped += 1;
                }
            }
            None | Some(Line::ArrayStart(..)) => match draft.as_mut() {
                Some(Draft::Relay(r)) if section == Section::Entry => r.bad = true,
                Some(Draft::Device(_, bad)) if section == Section::Entry => *bad = true,
                _ => parsed.dropped += 1,
            },
        }
    }
    finish(&mut draft, &mut parsed);
    // Routes may only name registered relays.
    let names: HashSet<String> = parsed.paths.relays.iter().map(|r| r.name.clone()).collect();
    for d in &mut parsed.paths.devices {
        let before = d.relays.len() + d.addresses.len();
        d.relays.retain(|n| names.contains(n));
        d.addresses.retain(|(n, _)| names.contains(n));
        parsed.dropped += before - d.relays.len() - d.addresses.len();
    }
    parsed
}

fn top_pair(parsed: &mut Parsed, key: &str, value: Value) -> bool {
    match (key, value) {
        ("version", Value::Int(v)) => {
            if let Check::Newer(v) = formats::check(Format::Relays, v) {
                parsed.newer = Some(v);
            }
            true
        }
        ("pq_only", Value::Bool(on)) => {
            parsed.paths.pq_only = on;
            true
        }
        ("reachable", Value::Bool(on)) => {
            parsed.paths.reachable = on;
            true
        }
        ("while_closed", Value::Bool(on)) => {
            parsed.paths.while_closed = on;
            true
        }
        _ => false,
    }
}

fn direct_pair(direct: &mut Direct, key: &str, value: Value) -> bool {
    match (key, value) {
        ("enabled", Value::Bool(on)) => direct.enabled = on,
        ("listen", Value::Array(items)) => {
            let addrs: Option<Vec<SocketAddr>> = items
                .iter()
                .map(|s| s.parse::<SocketAddr>().ok().filter(listen_ok))
                .collect();
            match addrs {
                Some(addrs) if addrs.len() <= MAX_LISTEN => direct.listen = addrs,
                _ => return false,
            }
        }
        _ => return false,
    }
    true
}

fn relay_pair(r: &mut RelayDraft, key: &str, value: Value) -> bool {
    match (key, value) {
        ("name", Value::Str(s)) if name_ok(&s) => r.name = Some(s),
        ("host", Value::Str(s)) if host_ok(&s) => r.host = Some(s),
        ("port", Value::Int(p)) if (1..=65535).contains(&p) => r.port = Some(p as u16),
        ("mode", Value::Str(s)) => match Mode::from_key(&s) {
            Some(m) => r.mode = m,
            None => return false,
        },
        ("path", Value::Str(s)) if path_ok(&s) => r.path = Some(s),
        ("fingerprint", Value::Str(s)) => match RelayFingerprint::parse(&s) {
            Some(f) => r.fingerprint = Some(f),
            None => return false,
        },
        _ => return false,
    }
    true
}

fn device_pair(d: &mut DeviceRoute, key: &str, value: Value) -> bool {
    match (key, value) {
        ("fingerprint", Value::Str(s)) => match device_key(&s) {
            Some(key) => d.device = key,
            None => return false,
        },
        ("relays", Value::Array(names)) if names.iter().all(|n| name_ok(n)) => {
            let mut seen = HashSet::new();
            if !names.iter().all(|n| seen.insert(n.clone())) {
                return false;
            }
            d.relays = names;
        }
        ("addresses", Value::Array(items)) => {
            let parsed: Option<Vec<(String, Addr)>> = items
                .iter()
                .map(|item| {
                    let (name, addr) = item.rsplit_once('=')?;
                    Some((name.to_owned(), unhex_addr(addr)?)).filter(|(n, _)| name_ok(n))
                })
                .collect();
            match parsed {
                Some(list) => d.addresses = list,
                None => return false,
            }
        }
        ("direct", Value::Str(s)) => match s.parse::<SocketAddr>() {
            Ok(a) if a.port() != 0 && !a.ip().is_unspecified() => d.direct = Some(a),
            _ => return false,
        },
        _ => return false,
    }
    true
}

fn finish(draft: &mut Option<Draft>, parsed: &mut Parsed) {
    match draft.take() {
        None => {}
        Some(Draft::Relay(r)) => {
            let relay = (|| {
                if r.bad {
                    return None;
                }
                let mode = r.mode;
                Some(Relay {
                    name: r.name?,
                    host: r.host?,
                    port: r.port?,
                    path: r.path.unwrap_or_else(|| "/".into()),
                    mode,
                    fingerprint: r.fingerprint?,
                })
            })();
            match relay {
                Some(relay)
                    if parsed.paths.relays.len() < MAX_RELAYS
                        && parsed.paths.relay(&relay.name).is_none() =>
                {
                    parsed.paths.relays.push(relay)
                }
                _ => parsed.dropped += 1,
            }
        }
        Some(Draft::Device(d, bad)) => {
            if !bad
                && !d.device.is_empty()
                && parsed.paths.devices.len() < MAX_DEVICES
                && parsed.paths.route(&d.device).is_none()
            {
                parsed.paths.devices.push(d);
            } else {
                parsed.dropped += 1;
            }
        }
    }
}

/// The file text for `paths`.
pub fn serialize(paths: &Paths) -> String {
    let mut out = formats::header_with_version(HEADER, Format::Relays);
    out.push_str(&format!("reachable = {}\n", paths.reachable));
    out.push_str(&format!("while_closed = {}\n", paths.while_closed));
    out.push_str(&format!("pq_only = {}\n", paths.pq_only));
    for r in paths.relays.iter().take(MAX_RELAYS) {
        out.push_str("\n[[relay]]\n");
        out.push_str(&format!("name = {}\n", config::quote(&r.name)));
        out.push_str(&format!("host = {}\n", config::quote(&r.host)));
        out.push_str(&format!("port = {}\n", r.port));
        out.push_str(&format!("mode = {}\n", config::quote(r.mode.key())));
        out.push_str(&format!("path = {}\n", config::quote(&r.path)));
        out.push_str(&format!(
            "fingerprint = {}\n",
            config::quote(r.fingerprint.as_str())
        ));
    }
    for d in paths.devices.iter().take(MAX_DEVICES) {
        out.push_str("\n[[device]]\n");
        out.push_str(&format!("fingerprint = {}\n", config::quote(&d.device)));
        out.push_str(&format!("relays = {}\n", config::array(&d.relays)));
        let addresses: Vec<String> = d
            .addresses
            .iter()
            .map(|(n, a)| format!("{n}={}", hex(a)))
            .collect();
        out.push_str(&format!("addresses = {}\n", config::array(&addresses)));
        if let Some(direct) = d.direct {
            out.push_str(&format!(
                "direct = {}\n",
                config::quote(&direct.to_string())
            ));
        }
    }
    out.push_str("\n[direct]\n");
    out.push_str(&format!("enabled = {}\n", paths.direct.enabled));
    let listen: Vec<String> = paths.direct.listen.iter().map(|a| a.to_string()).collect();
    out.push_str(&format!("listen = {}\n", config::array(&listen)));
    out
}

/// Reads the paths at `path`: `Ok(None)` when there is no file.
pub fn load(path: &Path) -> std::io::Result<Option<Parsed>> {
    Ok(config::read_bounded(path, MAX_FILE_BYTES)?.map(|text| parse(&text)))
}

/// The paths of the user (empty when there is no file or it cannot be read).
pub fn load_user() -> Paths {
    config::config_path()
        .map(|c| path_beside(&c))
        .and_then(|p| load(&p).ok().flatten())
        .map(|parsed| parsed.paths)
        .unwrap_or_default()
}

/// Saves `paths` atomically (600 in a 700 folder). A file with content Patina could not keep
/// is copied to `relays.toml.bak` first.
pub fn save(path: &Path, paths: &Paths) -> Result<config::Saved, config::SaveError> {
    let text = serialize(paths);
    config::save_protected(
        path,
        Format::Relays,
        &mut config::Backups::new(),
        MAX_FILE_BYTES,
        |old| {
            let parsed = parse(old);
            parsed.dropped > 0 || parsed.newer.is_some()
        },
        |file| std::io::Write::write_all(file, text.as_bytes()),
    )
}

/// What a `patina-relay invite` line gives: where the relay is, its pinned identity and the
/// one-time code (`patina-relay://host[:port][/path]?mode=tls|wss|proxy&fp=…&code=…`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub host: String,
    pub port: u16,
    pub mode: Mode,
    pub path: String,
    pub fingerprint: RelayFingerprint,
    pub code: String,
}

/// Reads an invitation line (the parser of `patina-relay`, so both sides agree on the format).
pub fn parse_invite(text: &str) -> Option<Invite> {
    use patina_relay::client::{Invitation, InviteMode};
    let inv = Invitation::parse(text)?;
    let invite = Invite {
        mode: match inv.mode {
            InviteMode::Tls => Mode::Tls,
            InviteMode::Wss => Mode::Wss,
            InviteMode::Proxy => Mode::Proxy,
        },
        fingerprint: RelayFingerprint::parse(&inv.fingerprint)?,
        host: inv.host,
        port: inv.port,
        path: inv.path,
        code: inv.code,
    };
    (host_ok(&invite.host) && path_ok(&invite.path)).then_some(invite)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::test_dir::TempDir;

    pub(crate) const FP: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

    pub(crate) fn relay(name: &str) -> Relay {
        Relay {
            name: name.into(),
            host: "relay.example.org".into(),
            port: 7443,
            mode: Mode::Tls,
            path: "/".into(),
            fingerprint: RelayFingerprint::parse(FP).unwrap(),
        }
    }

    fn device_fp() -> String {
        "1".repeat(64)
    }

    #[test]
    fn fingerprints_are_read_with_or_without_colons() {
        let f = RelayFingerprint::parse(FP).unwrap();
        assert_eq!(f.as_str().len(), 64 + 15);
        assert_eq!(
            RelayFingerprint::parse(&f.as_str().to_uppercase()),
            Some(f.clone())
        );
        assert_eq!(f.short(), "ab12:ab12:ab12:ab12");
        assert_eq!(RelayFingerprint::parse("ab12"), None);
        assert_eq!(RelayFingerprint::parse(&"g".repeat(64)), None);
    }

    #[test]
    fn the_file_round_trips() {
        let mut paths = Paths::default();
        paths.relays = vec![relay("home"), {
            let mut r = relay("work");
            r.mode = Mode::Proxy;
            r.path = "/patina".into();
            r.port = 443;
            r
        }];
        paths.devices = vec![DeviceRoute {
            device: device_fp(),
            relays: vec!["work".into(), "home".into()],
            addresses: vec![("home".into(), [7; ADDR_LEN])],
            direct: Some("192.168.1.20:7450".parse().unwrap()),
        }];
        paths.direct = Direct {
            enabled: true,
            listen: vec![
                "10.0.0.2:7450".parse().unwrap(),
                "[fd00::2]:7450".parse().unwrap(),
            ],
        };
        paths.pq_only = false;
        paths.reachable = true;
        paths.while_closed = true;
        let text = serialize(&paths);
        let parsed = parse(&text);
        assert_eq!(parsed.dropped, 0, "{text}");
        assert_eq!(parsed.paths, paths);
        let names: Vec<_> = parsed
            .paths
            .relays_for(&device_fp())
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(names, ["work", "home"]);
        assert_eq!(
            parsed.paths.route(&device_fp()).unwrap().address_at("home"),
            Some(&[7; ADDR_LEN])
        );
    }

    #[test]
    fn nothing_is_preset_and_pq_only_is_the_default() {
        let parsed = parse("");
        assert!(parsed.paths.relays.is_empty());
        assert!(!parsed.paths.direct.enabled);
        assert!(parsed.paths.direct.listen.is_empty());
        assert!(parsed.paths.pq_only);
        assert!(!parsed.paths.reachable && !parsed.paths.while_closed);
    }

    #[test]
    fn unusable_entries_are_left_out_and_counted() {
        let text = format!(
            "version = 1\n\
             [[relay]]\nname = \"ok\"\nhost = \"r.example\"\nport = 1\nfingerprint = \"{FP}\"\n\
             [[relay]]\nname = \"bad host\"\nhost = \"a b\"\nport = 1\nfingerprint = \"{FP}\"\n\
             [[relay]]\nname = \"no fp\"\nhost = \"r.example\"\nport = 1\n\
             [[relay]]\nname = \"ok\"\nhost = \"r.example\"\nport = 2\nfingerprint = \"{FP}\"\n\
             [[device]]\nfingerprint = \"{}\"\nrelays = [\"ok\", \"gone\"]\n\
             [direct]\nenabled = true\nlisten = [\"0.0.0.0:7450\"]\n",
            device_fp()
        );
        let parsed = parse(&text);
        assert_eq!(parsed.paths.relays.len(), 1);
        assert_eq!(parsed.paths.relays[0].port, 1);
        assert_eq!(parsed.paths.devices[0].relays, ["ok"]);
        // 0.0.0.0 is never accepted as a listen address.
        assert!(parsed.paths.direct.listen.is_empty());
        assert!(parsed.paths.direct.enabled);
        assert_eq!(parsed.dropped, 5);
    }

    #[test]
    fn listen_addresses_must_be_concrete() {
        assert!(!listen_ok(&"0.0.0.0:7450".parse().unwrap()));
        assert!(!listen_ok(&"[::]:7450".parse().unwrap()));
        assert!(!listen_ok(&"127.0.0.1:0".parse().unwrap()));
        assert!(listen_ok(&"127.0.0.1:7450".parse().unwrap()));
    }

    #[test]
    fn removing_a_relay_removes_it_from_the_routes() {
        let mut paths = Paths {
            relays: vec![relay("a"), relay("b")],
            devices: vec![DeviceRoute {
                device: device_fp(),
                relays: vec!["a".into(), "b".into()],
                addresses: vec![("a".into(), [1; ADDR_LEN])],
                direct: None,
            }],
            ..Paths::default()
        };
        paths.remove_relay("a");
        assert_eq!(paths.relays.len(), 1);
        assert_eq!(paths.devices[0].relays, ["b"]);
        assert!(paths.devices[0].addresses.is_empty());
    }

    pub(crate) const CODE: &str = "abcd-efgh-ijkm-npqr-stuv-wxyz-2345-6789";

    #[test]
    fn invitation_lines_are_read() {
        let line = format!("patina-relay://relay.example.org:7443?mode=tls&fp={FP}&code={CODE}");
        let invite = parse_invite(&line).unwrap();
        assert_eq!(invite.host, "relay.example.org");
        assert_eq!(invite.port, 7443);
        assert_eq!(invite.mode, Mode::Tls);
        assert_eq!(invite.code, CODE);
        assert_eq!(invite.fingerprint, RelayFingerprint::parse(FP).unwrap());
        let ws = parse_invite(&format!(
            "patina-relay://relay.example.org/patina?mode=proxy&fp={FP}&code={CODE}"
        ))
        .unwrap();
        assert_eq!(
            (ws.mode, ws.path.as_str(), ws.port),
            (Mode::Proxy, "/patina", 443)
        );
        assert_eq!(parse_invite("https://relay.example.org"), None);
        assert_eq!(
            parse_invite(&format!("patina-relay://h:1?mode=tls&fp={FP}&code=a;b")),
            None
        );
        assert_eq!(
            parse_invite(&format!("patina-relay://h:1?mode=tls&code={CODE}")),
            None
        );
    }

    #[test]
    fn the_file_is_private() {
        let dir = TempDir::new();
        let path = dir.path().join("patina").join("relays.toml");
        let paths = Paths {
            relays: vec![relay("home")],
            ..Paths::default()
        };
        save(&path, &paths).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(load(&path).unwrap().unwrap().paths, paths);
    }
}
