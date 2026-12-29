//! The config file of the relay (`relay.toml`). It may live on a read-only file system: the
//! relay never writes it. Everything the relay writes (invitations, redeemed access keys, the
//! identity key) lives in the state folder named here (see `store.rs`).

use patina_link::relay::MAX_RELAY_FRAME_LEN;
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

/// The longest time a limit may name.
const MAX_SECS: u64 = 365 * 86_400;

/// How clients reach the relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// TLS 1.3 straight on the port, frames with a length prefix.
    Tls,
    /// TLS 1.3 by the relay itself, WebSocket inside.
    Wss,
    /// Plain WebSocket for a reverse proxy in front that terminates TLS (port 443).
    Ws,
}

/// The header in which a trusted proxy names the client address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum ForwardedHeader {
    /// `X-Forwarded-For`; its last entry (the one the proxy added) counts.
    #[default]
    #[serde(rename = "x-forwarded-for")]
    XForwardedFor,
    /// `X-Real-IP`.
    #[serde(rename = "x-real-ip")]
    XRealIp,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listen {
    /// Address and port, freely chosen; an address of a WireGuard interface keeps the relay
    /// inside that network.
    pub address: SocketAddr,
    #[serde(default = "default_mode")]
    pub mode: Mode,
    /// Bind to this network interface as well (SO_BINDTODEVICE), e.g. `wg0`.
    #[serde(default)]
    pub interface: Option<String>,
    /// Only so that older files still parse: the relay always refuses TLS clients without a
    /// hybrid post-quantum key exchange, and `false` is refused at start.
    #[serde(default = "yes")]
    pub pq_only: bool,
    /// Mode `ws`: peers (the reverse proxy) whose `X-Forwarded-For` names the real client
    /// address for the per-address limits and the brake.
    #[serde(default)]
    pub trusted_proxies: Vec<std::net::IpAddr>,
    /// The only header read from a trusted proxy; a request without it counts as the proxy's
    /// own address.
    #[serde(default)]
    pub forwarded_header: ForwardedHeader,
    /// Mode `ws` on an address other than loopback: the proxy reaches the relay over a network
    /// (e.g. a container network). Access keys then cross that network unencrypted.
    #[serde(default)]
    pub allow_plain_remote: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default = "d_max_connections")]
    pub max_connections: usize,
    #[serde(default = "d_per_key")]
    pub max_connections_per_key: usize,
    #[serde(default = "d_per_ip")]
    pub max_connections_per_ip: usize,
    #[serde(default = "d_addresses")]
    pub max_addresses_per_connection: usize,
    /// Bytes per second an access key may send, over all its connections.
    #[serde(default = "d_bandwidth")]
    pub bandwidth_per_key: u64,
    #[serde(default = "d_handshake")]
    pub handshake_timeout_secs: u64,
    #[serde(default = "d_idle")]
    pub idle_timeout_secs: u64,
    /// The brake on failed attempts: the first wait, doubled on every further failure.
    #[serde(default = "d_brake_base")]
    pub brake_base_secs: u64,
    #[serde(default = "d_brake_max")]
    pub brake_max_secs: u64,
}

impl Default for Limits {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}

/// The hard cap of [`Storage::max_object_bytes`]: an object travels in one relay frame
/// (at most 128 KiB) with its envelope and the request around it.
pub const MAX_OBJECT_BYTES_CAP: usize = 100 * 1024;
/// The smallest [`Storage::max_object_bytes`]: the envelope alone (ids and the writer's
/// signature) takes about 4.8 KB, so anything below would refuse every object.
pub const MIN_OBJECT_BYTES: usize = 8 * 1024;

/// Limits of the end-to-end encrypted team storage (`[storage]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    /// Largest stored object in bytes, counted as it is stored: the encrypted content with its
    /// envelope (ids and the writer's signature, about 4.8 KB). 8192 to 102400.
    #[serde(default = "d_object")]
    pub max_object_bytes: usize,
    /// All objects together, bytes.
    #[serde(default = "d_total")]
    pub max_total_bytes: u64,
    #[serde(default = "d_per_folder")]
    pub max_objects_per_folder: usize,
    /// Team log bytes one member who is not an Admin may add in 24 hours (rolling, counted
    /// from the log's entries), so nobody but an Admin can fill the log.
    #[serde(default = "d_member_log")]
    pub member_log_bytes_per_day: u64,
    /// The last part of the team log's size cap that only Admins may use, and only for the
    /// entries that restore control (Block, Remove, SetRole, SetFeatures, SetSettings; an
    /// admin code's AdminByCode too).
    #[serde(default = "d_log_reserve")]
    pub admin_log_reserve_bytes: u64,
}

impl Default for Storage {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}

/// The relay admin code (`[admin]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Admin {
    /// How long a new admin code works, seconds (default 24 hours, at most 30 days); after
    /// that it is refused and `patina-relay admin-code` must issue a new one.
    #[serde(default = "d_code_valid")]
    pub code_valid_secs: u64,
}

impl Default for Admin {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}

/// The longest validity of an admin code.
pub const MAX_ADMIN_CODE_SECS: u64 = 30 * 86_400;

/// An access key the operator listed by hand (`patina-relay key new <id>` prints the entry).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessKeyEntry {
    pub id: String,
    /// The key's verifier (SHA3-256 of its public half), hex. Not a secret.
    pub verifier: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub listen: Listen,
    /// The writable state folder: identity key, invitations, redeemed access keys.
    pub state_dir: PathBuf,
    /// Host name or address (and port; behind a proxy host and path) clients use; only
    /// printed into invitation links.
    #[serde(default)]
    pub public_address: Option<String>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub storage: Storage,
    #[serde(default)]
    pub admin: Admin,
    #[serde(default)]
    pub access_keys: Vec<AccessKeyEntry>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let mut config = Self::parse(&text)?;
        if config.state_dir.is_relative() {
            let base = path.parent().unwrap_or(Path::new("."));
            config.state_dir = base.join(&config.state_dir);
        }
        Ok(config)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|e| format!("config: {e}"))?;
        // `::ffff:a.b.c.d` is the IPv4 address a dual-stack socket reports as such.
        for ip in &mut config.listen.trusted_proxies {
            *ip = ip.to_canonical();
        }
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), String> {
        let l = &self.limits;
        if l.bandwidth_per_key < MAX_RELAY_FRAME_LEN as u64 {
            return Err(format!(
                "limits.bandwidth_per_key must be at least {MAX_RELAY_FRAME_LEN} (one frame)"
            ));
        }
        if [
            l.max_connections,
            l.max_connections_per_key,
            l.max_connections_per_ip,
        ]
        .contains(&0)
            || l.max_addresses_per_connection == 0
            || l.handshake_timeout_secs == 0
            || l.idle_timeout_secs == 0
        {
            return Err("limits must not be 0".into());
        }
        // Far larger times overflow the relay's clock arithmetic (and panic it).
        if [
            l.handshake_timeout_secs,
            l.idle_timeout_secs,
            l.brake_base_secs,
            l.brake_max_secs,
        ]
        .iter()
        .any(|&secs| secs > MAX_SECS)
        {
            return Err(format!(
                "limits: times must not exceed {MAX_SECS} seconds (a year)"
            ));
        }
        let s = &self.storage;
        if !(MIN_OBJECT_BYTES..=MAX_OBJECT_BYTES_CAP).contains(&s.max_object_bytes) {
            return Err(format!(
                "storage.max_object_bytes must be between {MIN_OBJECT_BYTES} and \
                 {MAX_OBJECT_BYTES_CAP} (an object counts with its envelope of about 4.8 KB)"
            ));
        }
        if s.max_total_bytes < s.max_object_bytes as u64 || s.max_objects_per_folder == 0 {
            return Err(
                "storage: max_total_bytes must hold at least one object, and \
                 max_objects_per_folder must not be 0"
                    .into(),
            );
        }
        // One record of the log at most: a member can always add an entry, an Admin can
        // always add one Block, and members keep at least one entry's room.
        let record = crate::teamstore::MAX_LOG_ENTRY_LEN as u64 + 4;
        if s.member_log_bytes_per_day < record
            || s.admin_log_reserve_bytes < record
            || s.admin_log_reserve_bytes > crate::teamstore::MAX_LOG_BYTES - record
        {
            return Err(format!(
                "storage: member_log_bytes_per_day and admin_log_reserve_bytes must be at least \
                 {record}, and admin_log_reserve_bytes at most {}",
                crate::teamstore::MAX_LOG_BYTES - record
            ));
        }
        if !(1..=MAX_ADMIN_CODE_SECS).contains(&self.admin.code_valid_secs) {
            return Err(format!(
                "admin.code_valid_secs must be between 1 and {MAX_ADMIN_CODE_SECS} (30 days)"
            ));
        }
        if self.listen.mode == Mode::Ws
            && !self.listen.address.ip().is_loopback()
            && !self.listen.allow_plain_remote
        {
            return Err(
                "mode ws listens without TLS: use a loopback address for the reverse proxy, \
                 or set listen.allow_plain_remote = true"
                    .into(),
            );
        }
        if !self.listen.pq_only {
            return Err(
                "listen.pq_only = false is no longer supported: the relay always requires \
                 a hybrid post-quantum key exchange; remove the line"
                    .into(),
            );
        }
        for key in &self.access_keys {
            if crate::codes::parse_hex::<32>(&key.verifier).is_none()
                || !crate::codes::valid_id(&key.id)
            {
                return Err(format!("access key {:?}: bad id or verifier", key.id));
            }
        }
        Ok(())
    }
}

fn default_mode() -> Mode {
    Mode::Tls
}
fn d_code_valid() -> u64 {
    86_400
}
fn yes() -> bool {
    true
}
fn d_max_connections() -> usize {
    512
}
fn d_per_key() -> usize {
    16
}
fn d_per_ip() -> usize {
    32
}
fn d_addresses() -> usize {
    64
}
fn d_bandwidth() -> u64 {
    8 << 20
}
fn d_handshake() -> u64 {
    10
}
fn d_idle() -> u64 {
    300
}
fn d_brake_base() -> u64 {
    1
}
fn d_brake_max() -> u64 {
    300
}
fn d_object() -> usize {
    64 * 1024
}
fn d_total() -> u64 {
    256 << 20
}
fn d_per_folder() -> usize {
    10_000
}
fn d_member_log() -> u64 {
    4 << 20
}
fn d_log_reserve() -> u64 {
    8 << 20
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_config_takes_safe_defaults() {
        let c =
            Config::parse("state_dir = \"/s\"\n[listen]\naddress = \"0.0.0.0:7443\"\n").unwrap();
        assert_eq!(c.listen.mode, Mode::Tls);
        assert!(c.listen.pq_only);
        assert_eq!(c.limits.bandwidth_per_key, 8 << 20);
        assert_eq!(c.storage.max_object_bytes, 65_536);
        assert_eq!(c.storage.max_total_bytes, 256 << 20);
        assert_eq!(c.storage.max_objects_per_folder, 10_000);
        assert_eq!(c.storage.member_log_bytes_per_day, 4 << 20);
        assert_eq!(c.storage.admin_log_reserve_bytes, 8 << 20);
    }

    #[test]
    fn storage_limits_are_checked() {
        let base = "state_dir = \"/s\"\n[listen]\naddress = \"0.0.0.0:7443\"\n[storage]\n";
        let parse = |lines: &str| Config::parse(&format!("{base}{lines}"));
        assert!(parse("max_object_bytes = 102400\n").is_ok());
        assert!(parse("max_object_bytes = 102401\n").is_err());
        assert!(parse("max_object_bytes = 0\n").is_err());
        assert!(parse("max_object_bytes = 8191\n").is_err());
        assert!(parse("max_object_bytes = 8192\n").is_ok());
        assert!(parse("max_total_bytes = 9000\n").is_err());
        assert!(parse("max_total_bytes = 9000\nmax_object_bytes = 9000\n").is_ok());
        assert!(parse("max_objects_per_folder = 0\n").is_err());
        assert!(parse("member_log_bytes_per_day = 98308\n").is_ok());
        assert!(parse("member_log_bytes_per_day = 98307\n").is_err());
        assert!(parse("admin_log_reserve_bytes = 98307\n").is_err());
        assert!(parse("admin_log_reserve_bytes = 268337148\n").is_ok());
        assert!(parse("admin_log_reserve_bytes = 268337149\n").is_err());
        assert!(parse("colour = 1\n").is_err());
    }

    #[test]
    fn the_admin_code_validity_is_bounded() {
        let base = "state_dir = \"/s\"\n[listen]\naddress = \"0.0.0.0:7443\"\n";
        assert_eq!(Config::parse(base).unwrap().admin.code_valid_secs, 86_400);
        let parse = |line: &str| Config::parse(&format!("{base}[admin]\n{line}\n"));
        assert_eq!(
            parse("code_valid_secs = 3600")
                .unwrap()
                .admin
                .code_valid_secs,
            3600
        );
        assert!(parse("code_valid_secs = 2592000").is_ok());
        assert!(parse("code_valid_secs = 2592001").is_err());
        assert!(parse("code_valid_secs = 0").is_err());
        assert!(parse("colour = 1").is_err());
    }

    #[test]
    fn an_old_pq_only_line_parses_but_false_is_refused() {
        let file = |value: &str| {
            format!("state_dir = \"/s\"\n[listen]\naddress = \"0.0.0.0:7443\"\npq_only = {value}\n")
        };
        assert!(Config::parse(&file("true")).is_ok());
        let error = Config::parse(&file("false")).unwrap_err();
        assert!(
            error.contains("pq_only = false is no longer supported"),
            "{error}"
        );
    }

    #[test]
    fn plain_websocket_stays_on_loopback_unless_allowed() {
        let base = "state_dir = \"/s\"\n[listen]\nmode = \"ws\"\n";
        assert!(Config::parse(&format!("{base}address = \"0.0.0.0:80\"\n")).is_err());
        assert!(Config::parse(&format!("{base}address = \"127.0.0.1:80\"\n")).is_ok());
        assert!(Config::parse(&format!(
            "{base}address = \"10.0.0.2:80\"\nallow_plain_remote = true\n"
        ))
        .is_ok());
    }

    #[test]
    fn times_beyond_a_year_are_refused() {
        // Such times overflowed the clock arithmetic of the relay and panicked it (a huge
        // brake_base_secs during the brake left its state poisoned for every later connection).
        let base = "state_dir = \"/s\"\n[listen]\naddress = \"0.0.0.0:7443\"\n[limits]\n";
        for key in [
            "handshake_timeout_secs",
            "idle_timeout_secs",
            "brake_base_secs",
            "brake_max_secs",
        ] {
            assert!(Config::parse(&format!("{base}{key} = 31536000\n")).is_ok());
            assert!(
                Config::parse(&format!("{base}{key} = 18446744073709551615\n")).is_err(),
                "{key}"
            );
        }
    }

    #[test]
    fn unknown_keys_and_bad_hashes_are_refused() {
        let base = "state_dir = \"/s\"\n[listen]\naddress = \"0.0.0.0:7443\"\n";
        assert!(Config::parse(&format!("{base}colour = 1\n")).is_err());
        assert!(Config::parse(&format!(
            "{base}[[access_keys]]\nid = \"pc\"\nverifier = \"abc\"\n"
        ))
        .is_err());
    }
}
