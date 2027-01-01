// SPDX-License-Identifier: GPL-3.0-or-later
//! The host lists, notes and connection types of 2.x as the inventory keeps them: the same
//! functions the settings, the transfer and the team library used on `hosts.toml`, now over
//! `inventory.json` (a list is a group, a note and a connection type are facts of a host).
//!
//! Each call opens the file, changes it and saves it, so the running app finds the change by
//! its modification time (`InventoryApp::refresh`). What goes into a file (`load_file`, the
//! export, the team library) is only what the file holds; what a dialog shows (`load`, `saved`)
//! and what a change recognises its hosts by also has the groups and hosts of `~/.ssh/config`
//! (a `# patina: group` comment makes a list there).

use crate::hosts::lists::{HostConnection, HostList, HostNote, HostsFile};
use crate::inventory_app::InventoryApp;
use crate::inventory_import::Roots;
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

/// The hosts and users of the host lists.
pub fn listed_names(lists: &[HostList]) -> (Vec<String>, Vec<String>) {
    let mut hosts = Vec::new();
    let mut users = Vec::new();
    for list in lists {
        if let crate::hosts::lists::ListUser::Other(user) = &list.user {
            users.push(user.clone());
        }
        for entry in &list.hosts {
            hosts.push(entry.host.clone());
            users.extend(entry.user.clone());
        }
    }
    (hosts, users)
}

/// The host and user names of the saved lists and the aliases and users of `~/.ssh/config`
/// (read here, never with `ssh -G`): presentation mode masks them, and so does the report.
pub fn stored_names() -> (Vec<String>, Vec<String>) {
    names_of(&saved(), &crate::hosts::ssh_config::SshConfigSource::new())
}

fn names_of(
    lists: &[HostList],
    ssh: &crate::hosts::ssh_config::SshConfigSource,
) -> (Vec<String>, Vec<String>) {
    let (mut hosts, mut users) = listed_names(lists);
    let named = ssh.names();
    hosts.extend(named.hosts);
    users.extend(named.users);
    (hosts, users)
}

/// Tests: the names of an ssh config given by `source` (and no saved lists).
#[cfg(test)]
pub fn names_of_for_test(
    source: &crate::hosts::ssh_config::SshConfigSource,
) -> (Vec<String>, Vec<String>) {
    names_of(&[], source)
}

fn open(path: &Path) -> Result<InventoryApp, String> {
    open_with(path, None)
}

fn open_with(path: &Path, roots: Option<Roots>) -> Result<InventoryApp, String> {
    let app = InventoryApp::open(Some(path.to_owned()), roots);
    match app.store_error() {
        Some(reason) => Err(crate::hosts::read_error(path, reason)),
        None => Ok(app),
    }
}

/// Reads all lists as a dialog shows them: those of the file and the groups the ssh
/// configuration names. A missing file means no stored lists.
pub fn load(path: &Path) -> Result<Vec<HostList>, String> {
    load_with(path, Roots::real())
}

/// [`load`] with the ssh configuration in `roots` (`None`: not read).
pub fn load_with(path: &Path, roots: Option<Roots>) -> Result<Vec<HostList>, String> {
    open_with(path, roots).map(|app| app.host_lists().to_vec())
}

/// Reads the lists, the notes and the connection types. A missing file holds nothing.
pub fn load_file(path: &Path) -> Result<HostsFile, String> {
    let app = open(path)?;
    Ok(HostsFile {
        lists: app.host_lists().to_vec(),
        notes: app.notes(),
        connections: app.connections(),
        details: app.details(),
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
    // The hosts of the ssh configuration are known, so a list that names one does not make a
    // typed-in host of the same name.
    let mut app = open_with(path, Roots::real())?;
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

/// The host info entries of the file; `None` when the file cannot be read for sure (it is
/// never written over then).
pub fn load_info(path: &Path) -> Option<Vec<crate::host_info::Entry>> {
    let app = InventoryApp::open(Some(path.to_owned()), None);
    if app.store_error().is_some() {
        return None;
    }
    let (entries, dropped) = app.info();
    (dropped == 0).then_some(entries)
}

/// Replaces the host info entries.
pub fn save_info(path: &Path, entries: &[crate::host_info::Entry]) -> Saved {
    change(path, |app| app.set_info(entries))
}

/// Tests write their lists as 2.x wrote them (`hosts.toml` text); a text that does not read is
/// written as it is, so the tests of a broken file keep one.
#[cfg(test)]
pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    match crate::hosts::lists::parse_file(text) {
        Ok(file) => save(path, &crate::hosts::lists::kept(file)).map(|_| ()),
        Err(_) => std::fs::write(path, text).map_err(|e| e.to_string()),
    }
}
