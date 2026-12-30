// SPDX-License-Identifier: GPL-3.0-or-later
//! Feeds what the enabled modules add into the command registry, the keymap and the settings
//! schema, so that switching a module on or off changes all three together.

use crate::active::ActiveContributions;
use patina_commands::{BindError, Keymap, Registry, RegistryError, Source};
use patina_ids::{CommandId, ModuleId, PluginId};
use patina_settings::{Schema, SchemaError};
use std::collections::BTreeSet;
use std::fmt;

/// What [`apply_commands`] could not take over (the rest is applied).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyError {
    Command(RegistryError),
    Binding(CommandId, BindError),
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApplyError::Command(e) => e.fmt(f),
            ApplyError::Binding(c, e) => write!(f, "binding of \"{c}\": {e}"),
        }
    }
}
impl std::error::Error for ApplyError {}

/// The plugin a module id names: `plugin.alarm-list` is the plugin `alarm-list`.
fn plugin_of(owner: &ModuleId) -> Option<PluginId> {
    owner
        .as_str()
        .strip_prefix("plugin.")
        .map(|p| PluginId(p.to_owned()))
}

/// Makes `registry` and `keymap` show exactly what `active` says.
///
/// * Commands: those of an active owner are registered anew (so a changed manifest takes
///   effect); every other owner known to the registry is switched off, which keeps its commands
///   known (a caller learns "switched off", not "unknown") but neither offered nor run.
/// * Bindings: all default and plugin bindings of the keymap are replaced by the active ones. A
///   module's binding is a default; a plugin module's becomes a plugin binding. The user's own
///   bindings stay, so a user's choice survives a module being switched off and on.
///
/// The keymap and the registry are therefore owned by this function: register nothing by hand
/// next to it. Problems (a reserved chord, a full registry) do not stop the rest; they are
/// returned and the result is applied as far as it goes.
pub fn apply_commands(
    active: &ActiveContributions,
    registry: &mut Registry,
    keymap: &mut Keymap,
) -> Result<(), Vec<ApplyError>> {
    let mut errors = Vec::new();
    let owners: BTreeSet<&ModuleId> = active.commands.iter().map(|c| &c.owner).collect();
    for owner in registry.owners() {
        if !owners.contains(&owner) {
            registry.set_owner_enabled(&owner, false);
        }
    }
    for owner in &owners {
        registry.remove_owner(owner);
    }
    for c in &active.commands {
        if let Err(e) = registry.register(c.value.clone()) {
            errors.push(ApplyError::Command(e));
        }
    }
    keymap.prune(|_| false);
    for o in &active.bindings {
        let mut b = o.value.clone();
        if let Some(p) = plugin_of(&o.owner) {
            b.source = Source::Plugin(p);
        }
        if let Err(e) = keymap.add(b.clone()) {
            errors.push(ApplyError::Binding(b.command, e));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// The settings schema of the enabled modules. All sections are checked together (a key used by
/// two modules is an error); on an error no schema is returned.
pub fn schema_of(active: &ActiveContributions) -> Result<Schema, Vec<SchemaError>> {
    active
        .settings
        .iter()
        .fold(Schema::builder(), |b, s| b.section(s.value.clone()))
        .build()
}
