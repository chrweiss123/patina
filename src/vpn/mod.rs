// SPDX-License-Identifier: GPL-3.0-or-later
//! VPN for a pane: a WireGuard tunnel that only one pane's shell uses.
//!
//! - [`conf`] reads a WireGuard `.conf` file (the import); its two kinds of keys go into the
//!   keyring ([`keys`]), everything else into the profile file `vpn.toml` ([`file`]).
//! - [`ns`] is the start helper: Patina starts it instead of the shell. It moves itself into a
//!   user, network and mount namespace of its own, creates the tunnel device there, routes only
//!   through it, puts the profile's DNS in place, hands the device to Patina and becomes the
//!   shell. The namespace has no other interface than the tunnel and the loopback.
//! - [`engine`] runs in Patina, outside the namespace: WireGuard in user space (boringtun's
//!   protocol code) between the device and UDP sockets of the normal network. When Patina or
//!   the engine stops, the device goes away with its routes: nothing of the shell gets out.
//!
//! No root, no system file is changed, nothing is installed.

pub mod allowed;
pub mod conf;
#[cfg(not(fuzzing))]
pub mod engine;
pub mod file;
#[cfg(not(fuzzing))]
pub mod keys;
pub mod ns;

use std::fmt;
use std::net::IpAddr;

/// The most peers of a profile.
pub const MAX_PEERS: usize = 16;
/// The most addresses, DNS entries or allowed networks of one list.
pub const MAX_LIST: usize = 64;
/// The longest profile name.
pub const MAX_NAME_CHARS: usize = 32;
/// The longest endpoint (`host:port`).
pub const MAX_ENDPOINT_CHARS: usize = 260;

/// A network or an address with its prefix length (`10.0.0.2/32`, `::/0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cidr {
    pub addr: IpAddr,
    pub prefix: u8,
}

impl Cidr {
    /// `addr/prefix`, or a bare address (its full length). Never panics.
    pub fn parse(text: &str) -> Option<Cidr> {
        let text = text.trim();
        let (addr, prefix) = match text.split_once('/') {
            Some((addr, prefix)) => (addr, Some(prefix)),
            None => (text, None),
        };
        let addr: IpAddr = addr.parse().ok()?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            // Digits only: "+8" or " 8" are no prefix lengths.
            Some(p) if !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()) => {
                p.parse::<u8>().ok().filter(|p| *p <= max)?
            }
            Some(_) => return None,
            None => max,
        };
        Some(Cidr { addr, prefix })
    }

    /// Whether `ip` lies in this network.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(net) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(net) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

impl fmt::Display for Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

/// A peer of a profile, without its preshared key (that is in the keyring).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// The peer's public key, base64 as in the `.conf` file.
    pub public_key: String,
    /// `host:port` (a name, an IPv4 address or `[IPv6]`); resolved when the tunnel starts.
    pub endpoint: String,
    /// The networks reached through this peer; they become the routes of the namespace.
    pub allowed_ips: Vec<Cidr>,
    /// `PersistentKeepalive` in seconds.
    pub keepalive: Option<u16>,
    /// Whether the keyring holds a preshared key for this peer.
    pub preshared: bool,
}

/// A WireGuard profile without secrets: what `vpn.toml` holds and an export carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    /// The addresses of the tunnel interface.
    pub addresses: Vec<Cidr>,
    /// Name servers for the namespace's `resolv.conf`.
    pub dns: Vec<IpAddr>,
    /// Search domains (the names in `DNS =` that are no addresses, as wg-quick reads them).
    pub search: Vec<String>,
    pub mtu: Option<u16>,
    pub peers: Vec<Peer>,
}

impl Profile {
    /// Every network routed into the tunnel (the allowed networks of all peers), without
    /// repeats.
    pub fn routes(&self) -> Vec<Cidr> {
        let mut out: Vec<Cidr> = Vec::new();
        for cidr in self.peers.iter().flat_map(|peer| &peer.allowed_ips) {
            if !out.contains(cidr) {
                out.push(*cidr);
            }
        }
        out
    }
}

/// The secrets of a profile: they live in the keyring, and in memory only while a tunnel
/// starts. Overwritten with zeros when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct Secrets {
    pub private_key: [u8; 32],
    /// One per peer, in the order of [`Profile::peers`].
    pub preshared: Vec<Option<[u8; 32]>>,
}

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never the keys, also not in a test failure or a log line.
        f.write_str("Secrets(..)")
    }
}

impl Drop for Secrets {
    fn drop(&mut self) {
        wipe(&mut self.private_key);
        for key in self.preshared.iter_mut().flatten() {
            wipe(key);
        }
    }
}

/// Zeros that the compiler does not leave out as dead stores.
pub fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: `byte` is a valid, aligned, exclusive reference.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

impl Secrets {
    /// The text kept in the keyring: one `name=base64` line per key.
    pub fn to_text(&self) -> String {
        let mut out = format!("private={}\n", key_to_base64(&self.private_key));
        for (index, key) in self.preshared.iter().enumerate() {
            if let Some(key) = key {
                out.push_str(&format!("psk{index}={}\n", key_to_base64(key)));
            }
        }
        out
    }

    /// Reads [`Secrets::to_text`] for a profile with `peers` peers; `None` for anything else.
    pub fn from_text(text: &str, peers: usize) -> Option<Secrets> {
        let mut private = None;
        let mut preshared = vec![None; peers];
        for line in text.lines().filter(|line| !line.is_empty()) {
            let (name, value) = line.split_once('=')?;
            // The base64 itself ends in '=': the split above takes the first one.
            let key = key_from_base64(value)?;
            if name == "private" {
                private = Some(key);
            } else {
                let index: usize = name.strip_prefix("psk")?.parse().ok()?;
                *preshared.get_mut(index)? = Some(key);
            }
        }
        Some(Secrets {
            private_key: private?,
            preshared,
        })
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// A 32-byte WireGuard key as base64 (44 characters, one `=`).
pub fn key_to_base64(key: &[u8; 32]) -> String {
    let mut out = String::with_capacity(44);
    for chunk in key.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(BASE64[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A WireGuard key from its base64 form: exactly 44 characters ending in one `=`, with no
/// stray bits in the last character (the canonical form `wg` writes). `None` otherwise.
pub fn key_from_base64(text: &str) -> Option<[u8; 32]> {
    let bytes = text.as_bytes();
    if bytes.len() != 44 || bytes[43] != b'=' {
        return None;
    }
    let value = |c: u8| BASE64.iter().position(|&b| b == c).map(|v| v as u32);
    let mut out = [0u8; 32];
    let mut bits = 0u64;
    let mut count = 0;
    let mut at = 0;
    for &c in &bytes[..43] {
        bits = (bits << 6) | u64::from(value(c)?);
        count += 6;
        if count >= 8 {
            count -= 8;
            out[at] = (bits >> count) as u8;
            at += 1;
            bits &= (1 << count) - 1;
        }
    }
    // 43 characters carry 258 bits: the last two must be zero.
    (at == 32 && bits == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_go_through_base64_both_ways() {
        let key: [u8; 32] = std::array::from_fn(|i| (i * 37 + 11) as u8);
        let text = key_to_base64(&key);
        assert_eq!(text.len(), 44);
        assert_eq!(key_from_base64(&text), Some(key));
        // A known pair: 32 zero bytes.
        assert_eq!(
            key_to_base64(&[0; 32]),
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
        );
        for bad in [
            "",
            "AAAA",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB=",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA*=",
            "ÄAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        ] {
            assert_eq!(key_from_base64(bad), None, "{bad}");
        }
    }

    #[test]
    fn networks_parse_and_contain() {
        let net = Cidr::parse("10.1.0.0/16").unwrap();
        assert!(net.contains("10.1.200.3".parse().unwrap()));
        assert!(!net.contains("10.2.0.1".parse().unwrap()));
        assert!(!net.contains("::1".parse().unwrap()));
        assert!(Cidr::parse("0.0.0.0/0")
            .unwrap()
            .contains("8.8.8.8".parse().unwrap()));
        assert!(Cidr::parse("::/0")
            .unwrap()
            .contains("2001:db8::1".parse().unwrap()));
        assert_eq!(Cidr::parse("fd00::2").unwrap().prefix, 128);
        assert_eq!(Cidr::parse("10.0.0.2").unwrap().to_string(), "10.0.0.2/32");
        for bad in [
            "10.0.0.0/33",
            "::/129",
            "10.0.0.0/",
            "10.0.0.0/+8",
            "x/8",
            "10.0.0/8",
        ] {
            assert_eq!(Cidr::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn secrets_text_goes_both_ways_and_hides_in_debug() {
        let secrets = Secrets {
            private_key: [7; 32],
            preshared: vec![None, Some([9; 32])],
        };
        let text = secrets.to_text();
        assert_eq!(Secrets::from_text(&text, 2), Some(secrets.clone()));
        assert_eq!(Secrets::from_text(&text, 1), None);
        assert_eq!(Secrets::from_text("psk0=x\n", 1), None);
        assert_eq!(format!("{secrets:?}"), "Secrets(..)");
    }
}
