//! The config file of the relay (`relay.toml`). It may live on a read-only file system: the
//! relay never writes it. Everything the relay writes (invitations, redeemed access keys, the
//! identity key) lives in the state folder named here (see `store.rs`).

use serde::Deserialize;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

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
    /// Refuse TLS clients that do not offer a hybrid post-quantum key exchange.
    #[serde(default = "yes")]
    pub pq_only: bool,
    /// Mode `ws`: peers (the reverse proxy) whose `X-Forwarded-For` names the real client
    /// address for the per-address limits and the brake.
    #[serde(default)]
    pub trusted_proxies: Vec<std::net::IpAddr>,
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
    /// Largest frame in bytes (payload plus the relay header).
    #[serde(default = "d_frame")]
    pub max_frame_bytes: usize,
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

/// An access key the operator listed by hand (`patina-relay key new <id>` prints the line).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessKeyEntry {
    pub id: String,
    /// SHA-384 of the key, hex.
    pub sha384: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub listen: Listen,
    /// The writable state folder: identity key, invitations, redeemed access keys.
    pub state_dir: PathBuf,
    /// Host name or address clients use; only printed into invitations.
    #[serde(default)]
    pub public_address: Option<String>,
    #[serde(default)]
    pub limits: Limits,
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
        let config: Self = toml::from_str(text).map_err(|e| format!("config: {e}"))?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), String> {
        let l = &self.limits;
        if l.max_frame_bytes < 1024 || l.max_frame_bytes > 16 << 20 {
            return Err("limits.max_frame_bytes must be between 1024 and 16 MiB".into());
        }
        if l.bandwidth_per_key < l.max_frame_bytes as u64 {
            return Err("limits.bandwidth_per_key must be at least max_frame_bytes".into());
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
        for key in &self.access_keys {
            if crate::codes::parse_hash(&key.sha384).is_none() || !crate::codes::valid_id(&key.id) {
                return Err(format!("access key {:?}: bad id or sha384", key.id));
            }
        }
        Ok(())
    }
}

fn default_mode() -> Mode {
    Mode::Tls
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
fn d_frame() -> usize {
    256 * 1024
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_config_takes_safe_defaults() {
        let c =
            Config::parse("state_dir = \"/s\"\n[listen]\naddress = \"0.0.0.0:7443\"\n").unwrap();
        assert_eq!(c.listen.mode, Mode::Tls);
        assert!(c.listen.pq_only);
        assert_eq!(c.limits.max_frame_bytes, 256 * 1024);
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
    fn unknown_keys_and_bad_hashes_are_refused() {
        let base = "state_dir = \"/s\"\n[listen]\naddress = \"0.0.0.0:7443\"\n";
        assert!(Config::parse(&format!("{base}colour = 1\n")).is_err());
        assert!(Config::parse(&format!(
            "{base}[[access_keys]]\nid = \"pc\"\nsha384 = \"abc\"\n"
        ))
        .is_err());
    }
}
