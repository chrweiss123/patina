// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads a WireGuard `.conf` file (as `wg-quick` and the WireGuard apps write it) for the
//! import. Strict and bounded: a key it does not know, a repeated single key, a value that does
//! not fit or a file over the limits is an error with its line number, never a guess. The
//! wg-quick keys that only make sense for a system interface (`Table`, `SaveConfig`, `FwMark`)
//! are skipped, and so are its `PreUp`/`PostUp`/`PreDown`/`PostDown` commands: Patina never
//! runs a command from a profile. Never panics (fuzz target `wireguard_conf`).

use std::net::IpAddr;

use super::{
    key_from_base64, Cidr, Peer, Profile, Secrets, MAX_ENDPOINT_CHARS, MAX_LIST, MAX_PEERS,
};
use crate::i18n::{fill, tr};

/// The largest `.conf` file read.
pub const MAX_FILE_BYTES: usize = 64 * 1024;
/// The longest line.
const MAX_LINE_CHARS: usize = 4096;

/// What the import takes from a `.conf` file. The name is left empty: it comes from the file
/// name or the user.
#[derive(Debug, PartialEq, Eq)]
pub struct Imported {
    pub profile: Profile,
    pub secrets: Secrets,
    /// The number of wg-quick keys that were skipped (commands among them).
    pub skipped: usize,
}

/// Why a file could not be read; `line` counts from 1 (0: the file as a whole).
#[derive(Debug, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub kind: ErrorKind,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ErrorKind {
    TooLarge,
    LineTooLong,
    NotUnderstood,
    /// A key outside of `[Interface]` or `[Peer]`.
    OutsideSection,
    UnknownSection,
    UnknownKey,
    Repeated,
    BadKey,
    BadAddress,
    BadNumber,
    BadEndpoint,
    BadDns,
    TooMany,
    SecondInterface,
    NoInterface,
    NoPrivateKey,
    NoPeer,
    PeerWithoutPublicKey,
    PeerWithoutEndpoint,
    PeerWithoutAllowedIps,
    SamePeerTwice,
}

impl Error {
    /// The message for the user (translated), with the line number.
    pub fn text(&self) -> String {
        let what = match self.kind {
            ErrorKind::TooLarge => tr("The file is larger than 64 KB."),
            ErrorKind::LineTooLong => tr("The line is too long."),
            ErrorKind::NotUnderstood => tr("The line is not understood."),
            ErrorKind::OutsideSection => tr("The setting is outside of [Interface] and [Peer]."),
            ErrorKind::UnknownSection => tr("Unknown section."),
            ErrorKind::UnknownKey => tr("Unknown setting."),
            ErrorKind::Repeated => tr("The setting appears twice."),
            ErrorKind::BadKey => tr("The key is not a valid WireGuard key."),
            ErrorKind::BadAddress => tr("The address or network is not valid."),
            ErrorKind::BadNumber => tr("The number is not valid."),
            ErrorKind::BadEndpoint => tr("The endpoint is not host:port."),
            ErrorKind::BadDns => tr("The DNS entry is neither an address nor a domain."),
            ErrorKind::TooMany => tr("Too many entries."),
            ErrorKind::SecondInterface => tr("There is a second [Interface]."),
            ErrorKind::NoInterface => tr("The file has no [Interface]."),
            ErrorKind::NoPrivateKey => tr("[Interface] has no PrivateKey."),
            ErrorKind::NoPeer => tr("The file has no [Peer]."),
            ErrorKind::PeerWithoutPublicKey => tr("A [Peer] has no PublicKey."),
            ErrorKind::PeerWithoutEndpoint => {
                tr("A [Peer] has no Endpoint (Patina only connects to peers it can reach).")
            }
            ErrorKind::PeerWithoutAllowedIps => tr("A [Peer] has no AllowedIPs."),
            ErrorKind::SamePeerTwice => tr("Two [Peer] sections have the same PublicKey."),
        };
        if self.line == 0 {
            what.to_owned()
        } else {
            fill(
                tr("Line {line}: {problem}"),
                &[("line", &self.line.to_string()), ("problem", what)],
            )
        }
    }
}

#[derive(PartialEq)]
enum Section {
    None,
    Interface,
    Peer,
}

/// A peer while it is read.
#[derive(Default)]
struct PeerDraft {
    line: usize,
    public_key: Option<String>,
    preshared: Option<[u8; 32]>,
    endpoint: Option<String>,
    allowed_ips: Option<Vec<Cidr>>,
    keepalive: Option<Option<u16>>,
}

/// Reads the text of a `.conf` file.
pub fn parse(text: &str) -> Result<Imported, Error> {
    let err = |line, kind| Error { line, kind };
    if text.len() > MAX_FILE_BYTES {
        return Err(err(0, ErrorKind::TooLarge));
    }
    let mut section = Section::None;
    let mut seen_interface = false;
    let mut private_key: Option<[u8; 32]> = None;
    let mut addresses: Option<Vec<Cidr>> = None;
    let mut dns: Option<(Vec<IpAddr>, Vec<String>)> = None;
    let mut mtu: Option<u16> = None;
    let mut listen_port = false;
    let mut skipped = 0;
    let mut peers: Vec<PeerDraft> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let n = index + 1;
        if raw.chars().count() > MAX_LINE_CHARS {
            return Err(err(n, ErrorKind::LineTooLong));
        }
        // `#` starts a comment anywhere (keys and base64 never hold one).
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            let name = name
                .strip_suffix(']')
                .ok_or(err(n, ErrorKind::NotUnderstood))?
                .trim();
            if name.eq_ignore_ascii_case("interface") {
                if seen_interface {
                    return Err(err(n, ErrorKind::SecondInterface));
                }
                seen_interface = true;
                section = Section::Interface;
            } else if name.eq_ignore_ascii_case("peer") {
                if peers.len() >= MAX_PEERS {
                    return Err(err(n, ErrorKind::TooMany));
                }
                peers.push(PeerDraft {
                    line: n,
                    ..PeerDraft::default()
                });
                section = Section::Peer;
            } else {
                return Err(err(n, ErrorKind::UnknownSection));
            }
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or(err(n, ErrorKind::NotUnderstood))?;
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        if key.is_empty() {
            return Err(err(n, ErrorKind::NotUnderstood));
        }
        // A single key may appear once; list keys may repeat and add up (as wg-quick does).
        fn once<T>(slot: &mut Option<T>, value: T, n: usize) -> Result<(), Error> {
            if slot.is_some() {
                return Err(Error {
                    line: n,
                    kind: ErrorKind::Repeated,
                });
            }
            *slot = Some(value);
            Ok(())
        }
        match section {
            Section::None => return Err(err(n, ErrorKind::OutsideSection)),
            Section::Interface => match key.as_str() {
                "privatekey" => {
                    let key = key_from_base64(value).ok_or(err(n, ErrorKind::BadKey))?;
                    once(&mut private_key, key, n)?;
                }
                "address" => {
                    let list = addresses.get_or_insert_with(Vec::new);
                    for item in items(value, n)? {
                        list.push(Cidr::parse(item).ok_or(err(n, ErrorKind::BadAddress))?);
                    }
                    if list.len() > MAX_LIST {
                        return Err(err(n, ErrorKind::TooMany));
                    }
                }
                "dns" => {
                    let (servers, search) = dns.get_or_insert_with(Default::default);
                    for item in items(value, n)? {
                        match item.parse::<IpAddr>() {
                            Ok(ip) => servers.push(ip),
                            Err(_) if domain_ok(item) => search.push(item.to_owned()),
                            Err(_) => return Err(err(n, ErrorKind::BadDns)),
                        }
                    }
                    if servers.len() > MAX_LIST || search.len() > MAX_LIST {
                        return Err(err(n, ErrorKind::TooMany));
                    }
                }
                "mtu" => {
                    let value = number(value)
                        .filter(|v| (576..=9000).contains(v))
                        .ok_or(err(n, ErrorKind::BadNumber))?;
                    once(&mut mtu, value as u16, n)?;
                }
                // A client needs no fixed port; the value is checked, then not used.
                "listenport" => {
                    number(value)
                        .filter(|v| *v <= 65535)
                        .ok_or(err(n, ErrorKind::BadNumber))?;
                    if std::mem::replace(&mut listen_port, true) {
                        return Err(err(n, ErrorKind::Repeated));
                    }
                }
                "table" | "saveconfig" | "fwmark" | "preup" | "postup" | "predown" | "postdown" => {
                    skipped += 1;
                }
                _ => return Err(err(n, ErrorKind::UnknownKey)),
            },
            Section::Peer => {
                let peer = peers.last_mut().ok_or(err(n, ErrorKind::OutsideSection))?;
                match key.as_str() {
                    "publickey" => {
                        let key = key_from_base64(value).ok_or(err(n, ErrorKind::BadKey))?;
                        once(&mut peer.public_key, super::key_to_base64(&key), n)?;
                    }
                    "presharedkey" => {
                        let key = key_from_base64(value).ok_or(err(n, ErrorKind::BadKey))?;
                        once(&mut peer.preshared, key, n)?;
                    }
                    "endpoint" => {
                        if !endpoint_ok(value) {
                            return Err(err(n, ErrorKind::BadEndpoint));
                        }
                        once(&mut peer.endpoint, value.to_owned(), n)?;
                    }
                    "allowedips" => {
                        let list = peer.allowed_ips.get_or_insert_with(Vec::new);
                        for item in items(value, n)? {
                            list.push(Cidr::parse(item).ok_or(err(n, ErrorKind::BadAddress))?);
                        }
                        if list.len() > MAX_LIST {
                            return Err(err(n, ErrorKind::TooMany));
                        }
                    }
                    "persistentkeepalive" => {
                        let value = if value.eq_ignore_ascii_case("off") {
                            None
                        } else {
                            let v = number(value)
                                .filter(|v| *v <= 65535)
                                .ok_or(err(n, ErrorKind::BadNumber))?;
                            (v > 0).then_some(v as u16)
                        };
                        once(&mut peer.keepalive, value, n)?;
                    }
                    _ => return Err(err(n, ErrorKind::UnknownKey)),
                }
            }
        }
    }
    if !seen_interface {
        return Err(err(0, ErrorKind::NoInterface));
    }
    let private_key = private_key.ok_or(err(0, ErrorKind::NoPrivateKey))?;
    if peers.is_empty() {
        return Err(err(0, ErrorKind::NoPeer));
    }
    let mut out_peers = Vec::with_capacity(peers.len());
    let mut preshared = Vec::with_capacity(peers.len());
    for draft in peers {
        let line = draft.line;
        let public_key = draft
            .public_key
            .ok_or(err(line, ErrorKind::PeerWithoutPublicKey))?;
        if out_peers
            .iter()
            .any(|peer: &Peer| peer.public_key == public_key)
        {
            return Err(err(line, ErrorKind::SamePeerTwice));
        }
        let endpoint = draft
            .endpoint
            .ok_or(err(line, ErrorKind::PeerWithoutEndpoint))?;
        let allowed_ips = draft
            .allowed_ips
            .filter(|list| !list.is_empty())
            .ok_or(err(line, ErrorKind::PeerWithoutAllowedIps))?;
        out_peers.push(Peer {
            public_key,
            endpoint,
            allowed_ips,
            keepalive: draft.keepalive.flatten(),
            preshared: draft.preshared.is_some(),
        });
        preshared.push(draft.preshared);
    }
    let (dns, search) = dns.unwrap_or_default();
    Ok(Imported {
        profile: Profile {
            name: String::new(),
            addresses: addresses.unwrap_or_default(),
            dns,
            search,
            mtu,
            peers: out_peers,
        },
        secrets: Secrets {
            private_key,
            preshared,
        },
        skipped,
    })
}

/// The comma-separated items of a list value; an empty item is an error.
fn items(value: &str, n: usize) -> Result<Vec<&str>, Error> {
    let list: Vec<&str> = value.split(',').map(str::trim).collect();
    if list.iter().any(|item| item.is_empty()) || list.len() > MAX_LIST {
        return Err(Error {
            line: n,
            kind: if list.len() > MAX_LIST {
                ErrorKind::TooMany
            } else {
                ErrorKind::NotUnderstood
            },
        });
    }
    Ok(list)
}

/// Decimal digits only (at most 5), as a number.
fn number(value: &str) -> Option<u32> {
    (!value.is_empty() && value.len() <= 5 && value.bytes().all(|b| b.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

/// A DNS name: labels of letters, digits and hyphens, at most 253 characters.
pub fn domain_ok(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name);
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// `host:port`, `[v6]:port` or `v4:port` with a port from 1 to 65535.
pub fn endpoint_ok(value: &str) -> bool {
    split_endpoint(value).is_some()
}

/// The host and port of an endpoint (the host without brackets).
pub fn split_endpoint(value: &str) -> Option<(&str, u16)> {
    if value.chars().count() > MAX_ENDPOINT_CHARS {
        return None;
    }
    let (host, port) = value.rsplit_once(':')?;
    let port = number(port).filter(|p| (1..=65535).contains(p))? as u16;
    let host = if let Some(inner) = host.strip_prefix('[') {
        let inner = inner.strip_suffix(']')?;
        inner.parse::<std::net::Ipv6Addr>().ok()?;
        inner
    } else {
        if host.parse::<std::net::Ipv4Addr>().is_err() && !domain_ok(host) {
            return None;
        }
        host
    };
    Some((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIV: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
    const PUB: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";
    const PSK: &str = "FpCyhws9cxwWoV4xELtfJvjJN+zQVRPISllRWgeopVE=";

    fn sample() -> String {
        format!(
            "[Interface]\n# a comment\nPrivateKey = {PRIV}\nAddress = 10.8.0.2/24, fd00::2/64\n\
             DNS = 10.8.0.1, corp.example\nMTU = 1380\nListenPort = 51820\nPostUp = iptables -A x\n\n\
             [Peer]\nPublicKey = {PUB}\nPresharedKey = {PSK}\nEndpoint = vpn.example.com:51820\n\
             AllowedIPs = 0.0.0.0/0, ::/0\nPersistentKeepalive = 25\n"
        )
    }

    #[test]
    fn a_typical_file_is_read_with_keys_apart() {
        let imported = parse(&sample()).unwrap();
        let profile = &imported.profile;
        assert_eq!(profile.addresses.len(), 2);
        assert_eq!(profile.dns, ["10.8.0.1".parse::<IpAddr>().unwrap()]);
        assert_eq!(profile.search, ["corp.example"]);
        assert_eq!(profile.mtu, Some(1380));
        assert_eq!(profile.peers.len(), 1);
        let peer = &profile.peers[0];
        assert_eq!(peer.public_key, PUB);
        assert_eq!(peer.endpoint, "vpn.example.com:51820");
        assert_eq!(peer.keepalive, Some(25));
        assert!(peer.preshared);
        assert_eq!(imported.secrets.private_key, key_from_base64(PRIV).unwrap());
        assert_eq!(imported.secrets.preshared, [key_from_base64(PSK)]);
        // The PostUp command was skipped, not kept anywhere.
        assert_eq!(imported.skipped, 1);
        // Nothing of the secrets is in the profile.
        let shown = format!("{profile:?}");
        assert!(!shown.contains(PRIV) && !shown.contains(PSK));
    }

    #[test]
    fn keys_and_sections_ignore_case_and_lists_add_up() {
        let text = format!(
            "[interface]\nprivatekey={PRIV}\naddress=10.0.0.2\naddress=10.0.0.3\n[PEER]\n\
             publickey={PUB}\nendpoint=[2001:db8::1]:51820\nallowedips=10.0.0.0/8\nAllowedIPs=192.168.0.0/16\n\
             PersistentKeepalive = off\n"
        );
        let imported = parse(&text).unwrap();
        assert_eq!(imported.profile.addresses.len(), 2);
        assert_eq!(imported.profile.peers[0].allowed_ips.len(), 2);
        assert_eq!(imported.profile.peers[0].keepalive, None);
        assert!(!imported.profile.peers[0].preshared);
    }

    #[test]
    fn mistakes_name_their_line() {
        let base = sample();
        let cases: Vec<(String, usize, ErrorKind)> = vec![
            (
                base.replace("MTU = 1380", "MTU = 99"),
                6,
                ErrorKind::BadNumber,
            ),
            (
                base.replace("MTU = 1380", "Mtu = 1380\nMTU = 1400"),
                7,
                ErrorKind::Repeated,
            ),
            (
                base.replace("ListenPort", "Bogus"),
                7,
                ErrorKind::UnknownKey,
            ),
            (base.replace(PUB, "abc"), 11, ErrorKind::BadKey),
            (
                base.replace("vpn.example.com:51820", "vpn.example.com"),
                13,
                ErrorKind::BadEndpoint,
            ),
            (base.replace("::/0", "::/200"), 14, ErrorKind::BadAddress),
            (
                base.replace("corp.example", "bad_name!"),
                5,
                ErrorKind::BadDns,
            ),
            (
                base.replace("[Peer]", "[Other]"),
                10,
                ErrorKind::UnknownSection,
            ),
            (format!("Key = 1\n{base}"), 1, ErrorKind::OutsideSection),
            (
                format!("{base}[Interface]\n"),
                16,
                ErrorKind::SecondInterface,
            ),
        ];
        for (text, line, kind) in cases {
            assert_eq!(parse(&text).unwrap_err(), Error { line, kind }, "{text}");
        }
        let cut = |marker: &str| {
            sample()
                .lines()
                .filter(|l| !l.starts_with(marker))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(
            parse(&cut("PrivateKey")).unwrap_err().kind,
            ErrorKind::NoPrivateKey
        );
        assert_eq!(
            parse(&cut("Endpoint")).unwrap_err().kind,
            ErrorKind::PeerWithoutEndpoint
        );
        assert_eq!(
            parse(&cut("AllowedIPs")).unwrap_err().kind,
            ErrorKind::PeerWithoutAllowedIps
        );
        assert_eq!(
            parse(&cut("PublicKey")).unwrap_err().kind,
            ErrorKind::PeerWithoutPublicKey
        );
        let no_peer: String = sample().split("[Peer]").next().unwrap().to_owned();
        assert_eq!(parse(&no_peer).unwrap_err().kind, ErrorKind::NoPeer);
        assert_eq!(parse("").unwrap_err().kind, ErrorKind::NoInterface);
        let twice = format!(
            "{}[Peer]\nPublicKey = {PUB}\nEndpoint = 1.2.3.4:1\nAllowedIPs = 1.2.3.4/32\n",
            sample()
        );
        assert_eq!(parse(&twice).unwrap_err().kind, ErrorKind::SamePeerTwice);
        // Messages carry the line number and no value.
        let message = parse(&base.replace(PUB, "abc")).unwrap_err().text();
        assert!(
            message.contains("11") && !message.contains("abc"),
            "{message}"
        );
    }

    #[test]
    fn limits_hold() {
        assert_eq!(
            parse(&"#".repeat(MAX_FILE_BYTES + 1)).unwrap_err().kind,
            ErrorKind::TooLarge
        );
        assert_eq!(
            parse(&format!("#{}\n", "x".repeat(MAX_LINE_CHARS)))
                .unwrap_err()
                .kind,
            ErrorKind::LineTooLong
        );
        let mut many = format!("[Interface]\nPrivateKey = {PRIV}\n");
        for i in 0..=MAX_PEERS {
            many.push_str(&format!(
                "[Peer]\nPublicKey = {PUB}\nEndpoint = h{i}:1\nAllowedIPs = 10.0.0.{i}/32\n"
            ));
        }
        assert_eq!(parse(&many).unwrap_err().kind, ErrorKind::TooMany);
        let list = vec!["10.0.0.1/32"; MAX_LIST + 1].join(",");
        let text = sample().replace("0.0.0.0/0, ::/0", &list);
        assert_eq!(parse(&text).unwrap_err().kind, ErrorKind::TooMany);
    }

    #[test]
    fn endpoints_are_checked() {
        assert_eq!(split_endpoint("1.2.3.4:51820"), Some(("1.2.3.4", 51820)));
        assert_eq!(split_endpoint("[::1]:5"), Some(("::1", 5)));
        assert_eq!(
            split_endpoint("a-b.example:65535"),
            Some(("a-b.example", 65535))
        );
        for bad in [
            "h:0", "h:65536", "::1:5", "[x]:5", "h", ":5", "-h:5", "h :5", "h:5x",
        ] {
            assert_eq!(split_endpoint(bad), None, "{bad}");
        }
    }
}
