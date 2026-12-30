// SPDX-License-Identifier: GPL-3.0-or-later
//! A component imports only what its rights open. The host decides the same when it loads the
//! plugin (`WasmGuest::load`); this is that check run offline, without instantiating or running
//! anything, for `patina --plugin-tool verify` and the install review.
//!
//! The interfaces a component may import are those the rights of its manifest open
//! (`Iface::of_right`): `store` needs `store`, `net` needs `net.fetch`, `docks` needs any
//! `dock.*` right, and so on. An import Patina does not offer at all (WASI, say) fails with the
//! import named.

use patina_ids::Right;
use patina_plugin_host::{Allowed, LoadError};

use super::manifest::Manifest;

/// The interfaces the manifest's rights open.
pub fn allowed(m: &Manifest) -> Allowed {
    let rights: Vec<Right> = m.rights.iter().map(|r| Right(r.id.clone())).collect();
    Allowed::from_rights(&rights)
}

/// Checks the component against the rights of `m`: size, a valid component of the world
/// `plugin`, every import allowed.
pub fn check(bytes: &[u8], m: &Manifest) -> Result<(), String> {
    check_within(bytes, m, patina_plugin_host::limits::COMPILE_LIMIT)
}

/// [`check`] with the time the host gives a compile (a component that needs longer is refused).
pub fn check_within(bytes: &[u8], m: &Manifest, limit: std::time::Duration) -> Result<(), String> {
    patina_plugin_host::check_bounded(bytes.to_vec(), allowed(m), limit).map_err(|e| match e {
        LoadError::Import {
            import,
            right: Some(family),
        } => {
            let iface = patina_plugin_host::Iface::of_import(&import);
            let opening: Vec<&str> = super::manifest::RIGHTS
                .iter()
                .copied()
                .filter(|r| iface.is_some() && patina_plugin_host::Iface::of_right(&Right((*r).to_owned())) == iface)
                .collect();
            format!(
                "the component imports {import}, which needs the right {} (family \"{family}\"); add it to [[rights]] in plugin.toml or remove the use",
                opening.join(" or ")
            )
        }
        other => other.to_string(),
    })
}

/// The Lua files of a script package must be text a script host can read: not compiled bytecode
/// (the host never loads that) and no NUL byte. A full syntax check needs the interpreter of
/// the Lua host; until it is wired the tool runs [`lua_precheck`] only.
pub fn lua_precheck(name: &str, source: &[u8]) -> Result<(), String> {
    if source.first() == Some(&0x1b) {
        return Err(format!(
            "{name} is compiled Lua; only source code is accepted"
        ));
    }
    if source.contains(&0) {
        return Err(format!("{name} contains a NUL byte"));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
