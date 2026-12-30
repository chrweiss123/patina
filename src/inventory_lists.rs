// SPDX-License-Identifier: GPL-3.0-or-later
//! The host lists, notes and connection types of 2.x as the inventory keeps them: the same
//! functions the settings, the transfer and the team library used on `hosts.toml`, now over
//! `inventory.json` (a list is a group, a note and a connection type are facts of a host).
//!
//! Each call opens the file, changes it and saves it, so the running app finds the change by
//! its modification time (`InventoryApp::refresh`). The ssh configuration is not read here:
//! a list only names its hosts.

use crate::hosts::lists::{HostConnection, HostList, HostNote, HostsFile};
use crate::inventory_app::InventoryApp;
use std::path::{Path, PathBuf};

/// The real file. In tests: `None`.
pub fn default_path() -> Option<PathBuf> {
    crate::hosts::files::config_file(crate::inventory_store::FILE)
}

/// The saved lists of the real file (an unreadable file: none; in tests: none).
pub fn saved() -> Vec<HostList> {
    default_path()
        .and_then(|path| load(&path).ok())
        .unwrap_or_default()
}

fn open(path: &Path) -> Result<InventoryApp, String> {
    let app = InventoryApp::open(Some(path.to_owned()), None);
    match app.store_error() {
        Some(reason) => Err(crate::hosts::read_error(path, reason)),
        None => Ok(app),
    }
}

/// Reads all lists. A missing file means no lists.
pub fn load(path: &Path) -> Result<Vec<HostList>, String> {
    load_file(path).map(|file| file.lists)
}

/// Reads the lists, the notes and the connection types. A missing file holds nothing.
pub fn load_file(path: &Path) -> Result<HostsFile, String> {
    let app = open(path)?;
    Ok(HostsFile {
        lists: app.host_lists().to_vec(),
        notes: app.notes(),
        connections: app.connections(),
    })
}

/// What a change reports: a notice when the old file was backed up first.
type Saved = Result<Option<String>, String>;

fn backed_up(path: &Path, app: &InventoryApp) -> Option<String> {
    app.took_backup().then(|| {
        crate::i18n::fill(
            crate::i18n::tr("The inventory had entries Patina could not keep; the previous version was saved as {path}."),
            &[(
                "path",
                &crate::hosts::printable(&path.with_extension("json.bak").display().to_string()),
            )],
        )
    })
}

fn change(path: &Path, apply: impl FnOnce(&mut InventoryApp) -> Result<(), String>) -> Saved {
    let mut app = open(path)?;
    apply(&mut app)?;
    Ok(backed_up(path, &app))
}

/// Makes `file` the lists, notes and connection types.
pub fn save(path: &Path, file: &HostsFile) -> Saved {
    change(path, |app| app.apply_hosts_file(file))
}

/// Adds a list, or replaces the one with the same name.
pub fn add_list(path: &Path, list: HostList) -> Saved {
    change(path, |app| app.put_list(list, None, false))
}

/// [`add_list`] for a place that does not show "Only on this device": a list it replaces keeps
/// that mark.
pub fn add_list_keeping_mark(path: &Path, list: HostList) -> Saved {
    change(path, |app| app.put_list(list, None, true))
}

/// Removes the list with this name, if there is one.
pub fn remove_list(path: &Path, name: &str) -> Saved {
    change(path, |app| {
        if app.host_lists().iter().any(|list| list.name == name) {
            app.remove_list(name)
        } else {
            Ok(())
        }
    })
}

/// Replaces all notes; the lists stay.
pub fn set_notes(path: &Path, notes: Vec<HostNote>) -> Saved {
    change(path, |app| app.set_notes(notes))
}

/// Replaces all connection types; lists and notes stay.
pub fn set_connections(path: &Path, connections: Vec<HostConnection>) -> Saved {
    change(path, |app| app.set_connections(connections))
}
