// SPDX-License-Identifier: GPL-3.0-or-later
//! Workspaces in the running application (see `workspaces.rs`): the file `workspaces.toml`
//! (read at start, saved after a change, read again after a hand edit) and the active workspace.

use std::path::{Path, PathBuf};

use crate::i18n::{count_text, tr};
use crate::workspaces;
use crate::{config, App};

/// Reads `workspaces.toml` next to the config file (none without one: tests) into `settings` at
/// start; what is wrong with it becomes `notices`. The path to save to and watch.
pub(crate) fn load_at_start(
    config_path: Option<&Path>,
    settings: &mut config::Settings,
    notices: &mut Vec<String>,
) -> Option<PathBuf> {
    let path = config_path.map(workspaces::path_beside)?;
    match workspaces::reload_from(&path) {
        workspaces::Reload::Loaded(loaded) => {
            if let Some(line) = &loaded.log {
                log::warn!("{line}");
            }
            settings.workspaces = loaded.workspaces;
            notices.extend(loaded.notices);
        }
        workspaces::Reload::Unusable(notice) => notices.push(notice),
        workspaces::Reload::Missing => {}
    }
    Some(path)
}

/// The file.
impl App {
    /// Writes `workspaces.toml`, like `save_tunnels` does for the tunnels.
    pub(crate) fn save_workspaces(&mut self) {
        let Some(path) = self.workspaces_file.path.clone() else {
            return;
        };
        if self.skip_save_if_edited(config::SavedFile::Workspaces) {
            return;
        }
        match workspaces::save(
            &path,
            &self.settings.workspaces,
            &mut self.workspaces_file.backups,
        ) {
            Ok((saved, omitted)) => {
                self.workspaces_file.mark_saved();
                if omitted > 0 {
                    log::warn!(
                        "the workspaces file is full: {omitted} workspace(s) were not written"
                    );
                    self.add_notice(count_text(
                        omitted,
                        "The workspaces file is full: 1 workspace was not saved.",
                        "The workspaces file is full: {count} workspaces were not saved.",
                    ));
                }
                if let Some(notice) = saved.notice(config::SavedFile::Workspaces) {
                    self.add_notice(notice);
                }
            }
            Err(err) => {
                log::warn!("workspaces could not be saved: {}", err.log_reason());
                self.add_notice(err.notice(config::SavedFile::Workspaces));
            }
        }
    }

    /// Re-reads `workspaces.toml` if it was changed by someone else (hand edits).
    pub(crate) fn reload_workspaces(&mut self) {
        let Some(path) = self.workspaces_file.take_change() else {
            return;
        };
        match workspaces::reload_from(&path) {
            // Deleted: the workspaces stay until the next save recreates the file.
            workspaces::Reload::Missing => {}
            workspaces::Reload::Unusable(notice) => self.add_notice(notice),
            workspaces::Reload::Loaded(loaded) => {
                if let Some(line) = &loaded.log {
                    log::warn!("{line}");
                }
                for notice in loaded.notices {
                    self.add_notice(notice);
                }
                if loaded.workspaces != self.settings.workspaces {
                    self.settings.workspaces = loaded.workspaces;
                    self.dialog_reload();
                }
            }
        }
    }

    /// The hand edit of `workspaces.toml` that a save found (see `skip_save_if_edited`).
    pub(crate) fn workspaces_edited_on_disk(&mut self) {
        log::info!(
            "the workspaces file changed on disk before a save; it is reloaded and the save is skipped"
        );
        self.reload_workspaces();
        self.add_notice(
            tr("The workspaces file was changed on disk and has been reloaded. Please repeat your change.")
                .to_owned(),
        );
    }
}
