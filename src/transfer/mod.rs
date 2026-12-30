// SPDX-License-Identifier: GPL-3.0-or-later
//! Export and import of the settings: one `.patina-export` file (see [`bundle`]) holds the native
//! files of the areas the user chose; an import shows what would change and merges or replaces
//! each area.
//!
//! Never exported: the session, the histories, secrets (plugin tokens live in the keyring only),
//! the remembered plugin keys, host lists marked "Only on this device" (and the notes of hosts
//! that only they hold, also in saved broadcast selections) and the settings of this device
//! (`config::DEVICE_KEYS`).
//!
//! Adding an area: a variant of [`Area`] and its
//! entry in [`AREAS`] (id, label, member file and size limit, whether "Replace" is offered). An
//! area that is one file then travels in the export file and through its checks on its own; what
//! is left is its own code to collect, compare, merge and write it back, one `match` arm per area
//! in the modules that do so.

pub mod bundle;
pub mod files;
pub mod imported;
pub mod merge;
pub mod preview;

use std::collections::BTreeMap;

use crate::i18n::tr;

/// A part of the settings that is exported and imported as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Area {
    Settings,
    Snippets,
    Rules,
    Layouts,
    Hosts,
    Selections,
    Themes,
    Plugins,
    Tunnels,
    Workspaces,
    /// The WireGuard profiles of the pane VPN, never their keys (those stay in the keyring).
    Vpn,
}

/// How an import treats an area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Entries of the file are added or replace those with the same name; others stay.
    #[default]
    Merge,
    /// The area becomes what the file holds (with the exceptions each area names).
    Replace,
}

/// What the page and the export file know about an area.
pub struct AreaInfo {
    pub area: Area,
    /// Its name in the export file (`areas = [...]`).
    pub id: &'static str,
    /// The English label (shown through `tr`).
    pub label: &'static str,
    /// For an area that is one file: its member name and size limit in bytes. `None`: several
    /// members (color schemes, plugins).
    pub file: Option<(&'static str, u64)>,
    /// Whether "Replace" is offered (an import never removes a plugin).
    pub replace: bool,
}

/// Every area, in the order of `Area`, of the page and of the export file.
pub static AREAS: [AreaInfo; 11] = [
    AreaInfo {
        area: Area::Settings,
        id: "settings",
        label: "Settings & shortcuts",
        file: Some(("config.toml", crate::config::MAX_FILE_BYTES)),
        replace: true,
    },
    AreaInfo {
        area: Area::Snippets,
        id: "snippets",
        label: "Snippets",
        file: Some(("snippets.toml", crate::snippets::MAX_FILE_BYTES)),
        replace: true,
    },
    AreaInfo {
        area: Area::Rules,
        id: "rules",
        label: "Rules",
        file: Some(("rules.toml", crate::rules::MAX_FILE_BYTES)),
        replace: true,
    },
    AreaInfo {
        area: Area::Layouts,
        id: "layouts",
        label: "Layouts",
        file: Some(("layouts.toml", crate::layouts::MAX_FILE_BYTES)),
        replace: true,
    },
    AreaInfo {
        area: Area::Hosts,
        id: "hosts",
        label: "Host lists & notes",
        file: Some(("hosts.toml", crate::hosts::lists::MAX_FILE_BYTES)),
        replace: true,
    },
    AreaInfo {
        area: Area::Selections,
        id: "selections",
        label: "Saved broadcast selections",
        file: Some((
            crate::modules::broadcast::saved::FILE_NAME,
            crate::modules::broadcast::saved::MAX_FILE_BYTES,
        )),
        replace: true,
    },
    AreaInfo {
        area: Area::Themes,
        id: "themes",
        label: "Own color schemes",
        file: None,
        replace: true,
    },
    AreaInfo {
        area: Area::Plugins,
        id: "plugins",
        label: "Plugins and their rights",
        file: None,
        replace: false,
    },
    AreaInfo {
        area: Area::Tunnels,
        id: "tunnels",
        label: "SSH tunnels",
        file: Some(("tunnels.toml", crate::tunnels::MAX_FILE_BYTES)),
        replace: true,
    },
    AreaInfo {
        area: Area::Workspaces,
        id: "workspaces",
        label: "Workspaces",
        file: Some(("workspaces.toml", crate::workspaces::MAX_FILE_BYTES)),
        replace: true,
    },
    AreaInfo {
        area: Area::Vpn,
        id: "vpn",
        label: "VPN profiles (without keys)",
        file: Some(("vpn.toml", crate::vpn::file::MAX_FILE_BYTES)),
        replace: true,
    },
];

impl Area {
    pub const ALL: [Area; 11] = [
        Area::Settings,
        Area::Snippets,
        Area::Rules,
        Area::Layouts,
        Area::Hosts,
        Area::Selections,
        Area::Themes,
        Area::Plugins,
        Area::Tunnels,
        Area::Workspaces,
        Area::Vpn,
    ];

    pub fn info(self) -> &'static AreaInfo {
        &AREAS[self as usize]
    }

    pub fn id(self) -> &'static str {
        self.info().id
    }

    pub fn from_id(id: &str) -> Option<Area> {
        AREAS
            .iter()
            .find(|info| info.id == id)
            .map(|info| info.area)
    }

    /// The label, translated.
    pub fn label(self) -> &'static str {
        tr(self.info().label)
    }

    pub fn replace_allowed(self) -> bool {
        self.info().replace
    }

    /// The mode chosen for this area in `modes` (`Merge` if none is chosen), always `Merge` for
    /// an area without "Replace".
    pub fn mode_in(self, modes: &BTreeMap<Area, Mode>) -> Mode {
        if self.replace_allowed() {
            modes.get(&self).copied().unwrap_or_default()
        } else {
            Mode::Merge
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_follows_the_enum() {
        for (index, area) in Area::ALL.into_iter().enumerate() {
            assert_eq!(area as usize, index);
            assert_eq!(AREAS[index].area, area);
            assert_eq!(Area::from_id(area.id()), Some(area));
            assert!(
                crate::i18n::tests::has_german(area.info().label),
                "missing German text: {}",
                area.info().label
            );
        }
        assert_eq!(Area::from_id("session"), None);
        assert!(!Area::Plugins.replace_allowed() && Area::Themes.replace_allowed());
        let modes: BTreeMap<Area, Mode> = [
            (Area::Plugins, Mode::Replace),
            (Area::Themes, Mode::Replace),
        ]
        .into();
        assert_eq!(Area::Plugins.mode_in(&modes), Mode::Merge);
        assert_eq!(Area::Themes.mode_in(&modes), Mode::Replace);
        assert_eq!(Area::Snippets.mode_in(&modes), Mode::Merge);
        let mut ids: Vec<&str> = AREAS.iter().map(|info| info.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), AREAS.len(), "ids are unique");
    }
}
