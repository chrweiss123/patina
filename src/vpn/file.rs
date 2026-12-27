// SPDX-License-Identifier: GPL-3.0-or-later
//! The file `vpn.toml` next to the config file: the WireGuard profiles without their keys
//! (those are in the keyring, see `keys.rs`). The same small TOML subset as `config.toml`:
//!
//! ```toml
//! version = 1
//!
//! [[profile]]
//! name = "office"
//! addresses = ["10.8.0.2/24"]
//! dns = ["10.8.0.1"]
//! search = ["corp.example"]
//! mtu = 1420
//!
//! [[peer]]                 # belongs to the profile above it
//! public_key = "xTIB…="
//! endpoint = "vpn.example.com:51820"
//! allowed_ips = ["0.0.0.0/0", "::/0"]
//! keepalive = 25
//! preshared = true         # the keyring holds a preshared key for it
//! ```
//!
//! Reading never fails and never panics: a profile with a value that does not fit is left out
//! and counted (the file is then backed up before Patina rewrites it). Written with mode 600 into
//! a folder with mode 700, atomically.

use std::collections::HashSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use super::{conf, Cidr, Peer, Profile, MAX_ENDPOINT_CHARS, MAX_LIST, MAX_NAME_CHARS, MAX_PEERS};
use crate::config::{self, Line, Value};
use crate::formats::{self, Check, Kind as Format};

/// The largest file read.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
/// The most profiles kept.
pub const MAX_PROFILES: usize = 64;

/// The comment lines at the top of the file as Patina writes it.
const HEADER: &str =
    "# Patina VPN profiles (Settings → VPN). The keys are in the keyring, never here.\n\
# A tunnel starts only when you choose \"VPN for this pane\".\n";

/// `vpn.toml` next to the config file (`$XDG_CONFIG_HOME/patina/`).
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name("vpn.toml")
}

/// Whether `name` can name a profile: 1 to 32 letters, digits, spaces and `_ . + = -`, not
/// starting or ending with a space.
pub fn name_ok(name: &str) -> bool {
    let count = name.chars().count();
    (1..=MAX_NAME_CHARS).contains(&count)
        && name.trim() == name
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " _.+=-".contains(c))
}

/// The result of reading the file text.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub profiles: Vec<Profile>,
    /// Profiles, lines or keys that could not be used.
    pub dropped: usize,
    /// The format version, when it is newer than this Patina's.
    pub newer: Option<i64>,
}

/// A profile while it is read; `bad` once anything in it did not fit.
struct Draft {
    profile: Profile,
    bad: bool,
}

/// Reads the text of `vpn.toml`.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut draft: Option<Draft> = None;
    // false after an unknown table: its keys are skipped.
    let mut known = true;
    let mut top = true;
    let mut names = HashSet::new();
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
            Some(Line::TableArray(name)) if name == "profile" => {
                finish(&mut draft, &mut parsed, &mut names);
                draft = Some(Draft {
                    profile: Profile::default(),
                    bad: false,
                });
                (known, top) = (true, false);
            }
            Some(Line::TableArray(name)) if name == "peer" => {
                top = false;
                known = true;
                match draft.as_mut() {
                    Some(d) if d.profile.peers.len() < MAX_PEERS => d.profile.peers.push(Peer {
                        public_key: String::new(),
                        endpoint: String::new(),
                        allowed_ips: Vec::new(),
                        keepalive: None,
                        preshared: false,
                    }),
                    Some(d) => d.bad = true,
                    None => {
                        known = false;
                        parsed.dropped += 1;
                    }
                }
            }
            Some(Line::Table(_) | Line::TableArray(_)) => {
                finish(&mut draft, &mut parsed, &mut names);
                (known, top) = (false, false);
                parsed.dropped += 1;
            }
            Some(Line::Pair(key, value)) if top => {
                if key == "version" {
                    if let Value::Int(v) = value {
                        if let Check::Newer(v) = formats::check(Format::Vpn, v) {
                            parsed.newer = Some(v);
                        }
                    }
                } else {
                    parsed.dropped += 1;
                }
            }
            Some(Line::Pair(key, value)) => {
                if let (true, Some(d)) = (known, draft.as_mut()) {
                    let fits = match d.profile.peers.last_mut() {
                        Some(peer) => peer_pair(peer, &key, value),
                        None => profile_pair(&mut d.profile, &key, value),
                    };
                    d.bad |= !fits;
                }
            }
            // A broken line inside a profile may have been one of its routes: the profile is
            // left out rather than used without it.
            None | Some(Line::ArrayStart(..)) => match draft.as_mut() {
                Some(d) if known => d.bad = true,
                _ => parsed.dropped += 1,
            },
        }
    }
    finish(&mut draft, &mut parsed, &mut names);
    parsed
}

/// Puts a finished profile into `parsed` if it is complete and its name is free.
fn finish(draft: &mut Option<Draft>, parsed: &mut Parsed, names: &mut HashSet<String>) {
    let Some(d) = draft.take() else {
        return;
    };
    let p = &d.profile;
    let complete = name_ok(&p.name)
        && !p.peers.is_empty()
        && p.peers.iter().all(|peer| {
            super::key_from_base64(&peer.public_key).is_some()
                && conf::endpoint_ok(&peer.endpoint)
                && !peer.allowed_ips.is_empty()
        });
    if d.bad || !complete || parsed.profiles.len() >= MAX_PROFILES || !names.insert(p.name.clone())
    {
        parsed.dropped += 1;
        return;
    }
    parsed.profiles.push(d.profile);
}

/// The networks of an array, if every item is one and there are not too many.
fn cidrs(value: Value) -> Option<Vec<Cidr>> {
    match value {
        Value::Array(items) if items.len() <= MAX_LIST => {
            items.iter().map(|item| Cidr::parse(item)).collect()
        }
        _ => None,
    }
}

fn profile_pair(profile: &mut Profile, key: &str, value: Value) -> bool {
    match (key, value) {
        ("name", Value::Str(name)) if name_ok(&name) => profile.name = name,
        ("addresses", value) => match cidrs(value) {
            Some(list) => profile.addresses = list,
            None => return false,
        },
        ("dns", Value::Array(items)) if items.len() <= MAX_LIST => {
            match items
                .iter()
                .map(|item| item.parse::<IpAddr>().ok())
                .collect()
            {
                Some(list) => profile.dns = list,
                None => return false,
            }
        }
        ("search", Value::Array(items))
            if items.len() <= MAX_LIST && items.iter().all(|item| conf::domain_ok(item)) =>
        {
            profile.search = items;
        }
        ("mtu", Value::Int(mtu)) if (576..=9000).contains(&mtu) => profile.mtu = Some(mtu as u16),
        _ => return false,
    }
    true
}

fn peer_pair(peer: &mut Peer, key: &str, value: Value) -> bool {
    match (key, value) {
        ("public_key", Value::Str(key)) if super::key_from_base64(&key).is_some() => {
            peer.public_key = key;
        }
        ("endpoint", Value::Str(endpoint))
            if endpoint.chars().count() <= MAX_ENDPOINT_CHARS && conf::endpoint_ok(&endpoint) =>
        {
            peer.endpoint = endpoint;
        }
        ("allowed_ips", value) => match cidrs(value) {
            Some(list) => peer.allowed_ips = list,
            None => return false,
        },
        ("keepalive", Value::Int(seconds)) if (1..=65535).contains(&seconds) => {
            peer.keepalive = Some(seconds as u16);
        }
        ("preshared", Value::Bool(on)) => peer.preshared = on,
        _ => return false,
    }
    true
}

/// The file text for `profiles` (at most [`MAX_PROFILES`]).
pub fn serialize(profiles: &[Profile]) -> String {
    let strings =
        |items: &mut dyn Iterator<Item = String>| config::array(&items.collect::<Vec<_>>());
    let mut out = formats::header_with_version(HEADER, Format::Vpn);
    for p in profiles.iter().take(MAX_PROFILES) {
        out.push_str("\n[[profile]]\n");
        out.push_str(&format!("name = {}\n", config::quote(&p.name)));
        out.push_str(&format!(
            "addresses = {}\n",
            strings(&mut p.addresses.iter().map(Cidr::to_string))
        ));
        out.push_str(&format!(
            "dns = {}\n",
            strings(&mut p.dns.iter().map(IpAddr::to_string))
        ));
        out.push_str(&format!(
            "search = {}\n",
            strings(&mut p.search.iter().cloned())
        ));
        if let Some(mtu) = p.mtu {
            out.push_str(&format!("mtu = {mtu}\n"));
        }
        for peer in &p.peers {
            out.push_str("\n[[peer]]\n");
            out.push_str(&format!(
                "public_key = {}\n",
                config::quote(&peer.public_key)
            ));
            out.push_str(&format!("endpoint = {}\n", config::quote(&peer.endpoint)));
            out.push_str(&format!(
                "allowed_ips = {}\n",
                strings(&mut peer.allowed_ips.iter().map(Cidr::to_string))
            ));
            if let Some(seconds) = peer.keepalive {
                out.push_str(&format!("keepalive = {seconds}\n"));
            }
            out.push_str(&format!("preshared = {}\n", peer.preshared));
        }
    }
    out
}

/// Reads the profiles at `path`: `Ok(None)` when there is no file.
pub fn load(path: &Path) -> std::io::Result<Option<Parsed>> {
    Ok(config::read_bounded(path, MAX_FILE_BYTES)?.map(|text| parse(&text)))
}

/// Saves `profiles` atomically (600 in a 700 folder). A file with content Patina could not keep
/// is copied to `vpn.toml.bak` first.
pub fn save(path: &Path, profiles: &[Profile]) -> Result<config::Saved, config::SaveError> {
    let text = serialize(profiles);
    config::save_protected(
        path,
        Format::Vpn,
        &mut config::Backups::new(),
        MAX_FILE_BYTES,
        |old| {
            let parsed = parse(old);
            parsed.dropped > 0 || parsed.newer.is_some()
        },
        |file| std::io::Write::write_all(file, text.as_bytes()),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::test_dir::TempDir;

    const PUB: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";

    pub(crate) fn sample() -> Profile {
        Profile {
            name: "office".into(),
            addresses: vec![Cidr::parse("10.8.0.2/24").unwrap()],
            dns: vec!["10.8.0.1".parse().unwrap()],
            search: vec!["corp.example".into()],
            mtu: Some(1380),
            peers: vec![Peer {
                public_key: PUB.into(),
                endpoint: "vpn.example.com:51820".into(),
                allowed_ips: vec![
                    Cidr::parse("0.0.0.0/0").unwrap(),
                    Cidr::parse("::/0").unwrap(),
                ],
                keepalive: Some(25),
                preshared: true,
            }],
        }
    }

    #[test]
    fn profiles_go_through_the_file() {
        let second = Profile {
            name: "lab net".into(),
            mtu: None,
            ..sample()
        };
        let text = serialize(&[sample(), second.clone()]);
        assert!(text.starts_with("# Patina VPN profiles"));
        assert!(text.contains("version = 1\n"));
        let parsed = parse(&text);
        assert_eq!(parsed.profiles, [sample(), second]);
        assert_eq!((parsed.dropped, parsed.newer), (0, None));
    }

    #[test]
    fn broken_profiles_are_left_out_and_counted() {
        let good = serialize(&[sample()]);
        for (bad, what) in [
            (good.replace("10.8.0.2/24", "10.8.0.2/99"), "address"),
            (good.replace(PUB, "nokey"), "key"),
            (good.replace("vpn.example.com:51820", "nohost"), "endpoint"),
            (good.replace("mtu = 1380", "mtu = 1"), "mtu"),
            (good.replace("keepalive = 25", "keepalive = \"x\""), "kind"),
            (good.replace("name = \"office\"", "name = \" x\""), "name"),
            (
                good.replace("allowed_ips = [", "allowed_ips = [\"bad\", "),
                "route",
            ),
            (good.replace("[[peer]]", "[[nothing]]"), "no peer"),
        ] {
            let parsed = parse(&bad);
            assert!(parsed.profiles.is_empty(), "{what}");
            assert!(parsed.dropped > 0, "{what}");
        }
        // The same name twice: the second one goes.
        let twice = format!("{good}{}", good.replace("version = 1\n", ""));
        let parsed = parse(&twice);
        assert_eq!(parsed.profiles.len(), 1);
        assert_eq!(parsed.dropped, 1);
        // A newer format is noticed.
        assert_eq!(
            parse(&good.replace("version = 1", "version = 7")).newer,
            Some(7)
        );
    }

    #[test]
    fn the_file_is_private() {
        let dir = TempDir::new();
        let path = path_beside(&dir.path().join("patina").join("config.toml"));
        save(&path, &[sample()]).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(load(&path).unwrap().unwrap().profiles, [sample()]);
        assert_eq!(load(&dir.path().join("none.toml")).unwrap(), None);
    }

    #[test]
    fn names_are_checked() {
        for good in ["office", "Büro 2", "a.b+c=d_e-f", &"x".repeat(32)] {
            assert!(name_ok(good), "{good}");
        }
        for bad in ["", " a", "a ", "a/b", "a\nb", &"x".repeat(33), "$(x)"] {
            assert!(!name_ok(bad), "{bad}");
        }
    }
}
