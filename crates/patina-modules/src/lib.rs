// SPDX-License-Identifier: GPL-3.0-or-later
//! Module manifests, the registry and switching modules on and off.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
//! A module is a manifest (who it is, what it needs, what it adds at the dock points) and,
//! in the app, an implementation of [`Module`]. The [`Registry`] knows which modules are on and
//! merges the contributions of those; switching reports what changed as an [`ActiveDiff`].
#![forbid(unsafe_code)]

mod registry;
mod rights_adapter;

pub use patina_docks::{ActiveContributions, ActiveDiff, ContribKey, Contributions, DockPoint};
pub use registry::{ModuleError, Registry, RightCheck, Switched};
pub use rights_adapter::{dock_rights, subject_of, EngineRights};

use patina_ids::{ModuleId, MsgRef};
use serde::{Deserialize, Serialize};

/// Where a module comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Part of Patina. Its id is a plain word (`ai`, `files`).
    Builtin,
    /// An installed plugin. Its id is `plugin.<id>`; it adds only what its granted rights allow.
    Plugin,
}

/// Who a module is and what it adds.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleManifest {
    pub id: ModuleId,
    pub title: MsgRef,
    pub summary: MsgRef,
    /// On after a fresh start. Ignored for plugins: a plugin is always switched on by the user.
    pub default_on: bool,
    pub contributes: Contributions,
    /// Modules that must be on while this one is on.
    pub needs: Vec<ModuleId>,
    pub kind: Kind,
}

/// What the app gives a module to reach its services. The app implements it; the modules crate
/// is pure and knows no service.
pub trait ModuleHost {}

/// The code of a module, in the app. The registry never calls it: the app runs the hooks for the
/// modules named in [`Switched::switched`], in that order.
pub trait Module {
    fn manifest(&self) -> ModuleManifest;
    /// Start background work, register what the manifest cannot say as data.
    fn on_enable(&mut self, host: &mut dyn ModuleHost);
    /// Stop background work. Stored data stays.
    fn on_disable(&mut self, host: &mut dyn ModuleHost);
}
