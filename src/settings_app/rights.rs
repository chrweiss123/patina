// SPDX-License-Identifier: GPL-3.0-or-later
//! Which items a policy pins. The rights service (patina-rights, wired by another strand) will
//! decide; until it lands the 2.x system policy answers for the rights the table names.

use crate::policy::{self, Locked};

/// Whether the policy pins the item whose lock is `right`.
pub fn locked(right: &str) -> bool {
    let which = match right {
        "settings.pin.check-updates" => Locked::CheckUpdates,
        "settings.pin.persistent-sessions" => Locked::PersistentSessions,
        "settings.pin.editor-history" => Locked::EditorHistory,
        "settings.pin.clipboard-history" => Locked::ClipboardHistory,
        "settings.pin.recording" => Locked::Recording,
        "settings.pin.connection-sharing" => Locked::ConnectionSharing,
        "settings.pin.connection-state" => Locked::ConnectionState,
        "settings.pin.plugins" => Locked::Plugins,
        _ => return false,
    };
    policy::current().locked(which)
}
