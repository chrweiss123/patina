// SPDX-License-Identifier: GPL-3.0-or-later
//! The relays and paths of remote access: `relays.toml` (read, write, read again), the typed
//! listen addresses of the direct path, and the invitation lines of `patina-relay` as the user
//! pastes them and as the system policy presets them (`preset_relays = ["name=<line>"]`).

use std::net::{IpAddr, SocketAddr};

use crate::config::Value;
use crate::remote::paths::page::parse_addresses;
use crate::remote::paths::policy::RemoteRules;
use crate::remote::paths::relays::{
    self, DeviceRoute, Invite, Mode, Paths, Relay, RelayFingerprint,
};
use patina_relay::client::{normalize_fingerprint, Invitation, InviteMode};

fn utf8(data: &[u8]) -> Option<&str> {
    std::str::from_utf8(data).ok()
}

/// Whether `ip` means "every interface", also in its IPv4-mapped form (`::ffff:0.0.0.0`).
fn unspecified(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_unspecified(),
        IpAddr::V6(v6) => {
            v6.is_unspecified() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_unspecified())
        }
    }
}

/// An address the direct path may listen on or dial: concrete, with a port.
fn check_concrete(addr: &SocketAddr) {
    assert!(!unspecified(addr.ip()), "unspecified address kept: {addr}");
    assert_ne!(addr.port(), 0, "address without a port kept: {addr}");
    assert!(relays::listen_ok(addr), "{addr}");
}

/// A pinned relay identity: 16 groups of four lowercase hex digits, read back the same.
fn check_fingerprint(fp: &RelayFingerprint) {
    let text = fp.as_str();
    assert_eq!(text.len(), 64 + 15, "{text}");
    assert!(text.split(':').all(|g| g.len() == 4
        && g.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))));
    assert_eq!(RelayFingerprint::parse(text).as_ref(), Some(fp));
}

/// A relay Patina keeps: every field usable, an IPv6 host a real address.
fn check_relay(relay: &Relay) {
    assert!(relay.valid(), "{relay:?}");
    check_fingerprint(&relay.fingerprint);
    if relay.host.contains(':') {
        assert!(
            relay.host.parse::<std::net::Ipv6Addr>().is_ok(),
            "{relay:?}"
        );
    }
}

/// `relays.toml`: parse, check what was kept, write, parse again. Each line is also read as
/// the typed listen field of the settings page.
pub fn relays_toml(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let parsed = relays::parse(text);
    let paths = &parsed.paths;
    assert!(paths.relays.len() <= relays::MAX_RELAYS);
    assert!(paths.devices.len() <= relays::MAX_DEVICES);
    assert!(paths.direct.listen.len() <= relays::MAX_LISTEN);
    for (i, relay) in paths.relays.iter().enumerate() {
        check_relay(relay);
        assert!(
            paths.relays[..i].iter().all(|r| r.name != relay.name),
            "relay name twice: {}",
            relay.name
        );
    }
    for (i, device) in paths.devices.iter().enumerate() {
        assert_eq!(device.device.len(), 64, "{device:?}");
        assert_eq!(
            relays::device_key(&device.device),
            Some(device.device.clone())
        );
        assert!(paths.devices[..i].iter().all(|d| d.device != device.device));
        for (j, name) in device.relays.iter().enumerate() {
            assert!(
                paths.relay(name).is_some(),
                "route to an unknown relay: {name}"
            );
            assert!(!device.relays[..j].contains(name), "relay twice: {name}");
        }
        if let Some(direct) = &device.direct {
            check_concrete(direct);
        }
    }
    for addr in &paths.direct.listen {
        check_concrete(addr);
    }
    let _ = paths.relays_for(paths.devices.first().map_or("", |d| d.device.as_str()));

    // What Patina writes reads back the same, with nothing dropped.
    let written = relays::serialize(paths);
    assert!(written.len() as u64 <= relays::MAX_FILE_BYTES);
    let again = relays::parse(&written);
    assert_eq!(again.dropped, 0, "{written}");
    assert_eq!(again.newer, None);
    assert_eq!(&again.paths, paths, "{written}");
    assert_eq!(relays::serialize(&again.paths), written);

    // The listen field: the page refuses what `listen_ok` refuses.
    for line in text.lines() {
        if let Ok(list) = parse_addresses(line) {
            for addr in list.iter().filter(|a| relays::listen_ok(a)) {
                check_concrete(addr);
            }
        }
    }
}

fn mode_key(mode: &InviteMode) -> &'static str {
    match mode {
        InviteMode::Tls => "tls",
        InviteMode::Wss => "wss",
        InviteMode::Proxy => "proxy",
    }
}

/// The line of an invitation in one form (brackets around an IPv6 host, the port given). The
/// code comes before the fingerprint: a trailing space of it would go with the trim.
fn line_of(inv: &Invitation) -> String {
    let host = if inv.host.contains(':') {
        format!("[{}]", inv.host)
    } else {
        inv.host.clone()
    };
    format!(
        "patina-relay://{host}:{}{}?mode={}&code={}&fp={}",
        inv.port,
        inv.path,
        mode_key(&inv.mode),
        inv.code.as_str(),
        inv.fingerprint
    )
}

/// An invitation line (the whole input), then every line as an entry of `preset_relays`.
pub fn relay_invite(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    if let Some(inv) = Invitation::parse(text) {
        assert_ne!(inv.port, 0);
        assert!(!inv.host.is_empty());
        // An IPv6 host only in brackets: `::1:7443` could be an address or one with a port.
        if inv.host.contains(':') {
            assert!(text.contains(&format!("[{}]", inv.host)), "{text:?}");
        }
        assert!(inv.path.starts_with('/'), "{inv:?}");
        assert_eq!(inv.fingerprint.len(), 64 + 15);
        assert_eq!(
            normalize_fingerprint(&inv.fingerprint).as_ref(),
            Some(&inv.fingerprint)
        );
        assert!(patina_relay::codes::invite_hash(&inv.code).is_some());
        assert!(text.contains(&format!("mode={}", mode_key(&inv.mode))));
        assert_eq!(Invitation::parse(&line_of(&inv)), Some(inv));
    }
    if let Some(invite) = relays::parse_invite(text) {
        check_invite(&invite);
    }

    // The policy: `name=<line without code>`, all lines or none.
    let items: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut rules = RemoteRules::strictest();
    rules.enabled = true;
    if rules.apply("preset_relays", Value::Array(items)) {
        for relay in &rules.preset {
            check_relay(relay);
            // A preset relay is allowed even where the list of allowed relays is empty.
            assert_eq!(rules.check_relay(relay), Ok(()));
            assert!(rules.is_preset(&relay.name));
        }
        let _ = rules.summary();
    } else {
        assert!(rules.preset.is_empty());
    }
}

/// What an accepted invitation becomes: a relay that `relays.toml` keeps unchanged.
fn check_invite(invite: &Invite) {
    let relay = Relay {
        name: "invited".into(),
        host: invite.host.clone(),
        port: invite.port,
        mode: invite.mode,
        path: invite.path.clone(),
        fingerprint: invite.fingerprint.clone(),
    };
    check_relay(&relay);
    assert!(Mode::ALL.contains(&invite.mode));
    let paths = Paths {
        relays: vec![relay],
        devices: vec![DeviceRoute {
            device: "1".repeat(64),
            relays: vec!["invited".into()],
            direct: None,
        }],
        ..Paths::default()
    };
    let parsed = relays::parse(&relays::serialize(&paths));
    assert_eq!(parsed.dropped, 0);
    assert_eq!(parsed.paths, paths);
}
