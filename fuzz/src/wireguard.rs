// SPDX-License-Identifier: GPL-3.0-or-later
//! WireGuard `.conf` files (the import of the pane VPN): strict and bounded; what it reads stays
//! within the limits, goes through `vpn.toml` and the helper's argument unchanged, and its keys
//! go through the keyring text unchanged and never into the profile file.

use crate::vpn::{self, conf, file, ns};

/// A `.conf` file: parse; if it is accepted, write its profile, read it back, and the same for
/// the helper's setup argument and the keyring text.
pub fn wireguard_conf(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut imported = match conf::parse(text) {
        Ok(imported) => imported,
        Err(error) => {
            let _ = error.text();
            return;
        }
    };
    let profile = &mut imported.profile;
    assert!(!profile.peers.is_empty() && profile.peers.len() <= vpn::MAX_PEERS);
    assert!(profile.addresses.len() <= vpn::MAX_LIST);
    for peer in &profile.peers {
        assert!(vpn::key_from_base64(&peer.public_key).is_some());
        assert!(conf::endpoint_ok(&peer.endpoint));
        assert!(!peer.allowed_ips.is_empty() && peer.allowed_ips.len() <= vpn::MAX_LIST);
    }
    assert_eq!(imported.secrets.preshared.len(), profile.peers.len());
    profile.name = "fuzz".to_owned();
    let written = file::serialize(std::slice::from_ref(profile));
    for key in std::iter::once(&imported.secrets.private_key)
        .chain(imported.secrets.preshared.iter().flatten())
    {
        let text = vpn::key_to_base64(key);
        // A secret key that equals a peer's public key is in the file as that public key.
        if profile.peers.iter().all(|peer| peer.public_key != text) {
            assert!(!written.contains(&text));
        }
    }
    let again = file::parse(&written);
    assert_eq!(again.dropped, 0, "{written}");
    assert_eq!(again.profiles, [profile.clone()]);
    let setup = ns::Setup::of(profile);
    assert_eq!(ns::Setup::from_arg(&setup.to_arg()), Some(setup));
    let keys = imported.secrets.to_text();
    assert_eq!(
        vpn::Secrets::from_text(&keys, profile.peers.len()),
        Some(imported.secrets.clone())
    );
}
