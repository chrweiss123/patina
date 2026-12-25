// SPDX-License-Identifier: GPL-3.0-or-later
//! SSH tunnels in the running application: the file `tunnels.toml` (read at start, saved after
//! a change on the settings page, read again after a hand edit) and the hosts the settings page
//! offers.

use std::path::{Path, PathBuf};

use iced::Task;

use crate::i18n::{fill, tr};
use crate::tunnels::file as tunnel_file;
use crate::{config, picker, settings_tunnels, settings_ui, updater, App, Message};

/// Reads `tunnels.toml` next to the config file (none without one: tests) into `settings` at
/// start; what is wrong with it becomes `notices`. The path to save to and watch.
pub(crate) fn load_at_start(
    config_path: Option<&Path>,
    settings: &mut config::Settings,
    notices: &mut Vec<String>,
) -> Option<PathBuf> {
    let path = config_path.map(tunnel_file::path_beside)?;
    match tunnel_file::reload_from(&path) {
        tunnel_file::Reload::Loaded(loaded) => {
            if let Some(line) = &loaded.log {
                log::warn!("{line}");
            }
            settings.tunnels = loaded.set;
            notices.extend(loaded.notices);
        }
        tunnel_file::Reload::Unusable(notice) => notices.push(notice),
        tunnel_file::Reload::Missing => {}
    }
    Some(path)
}

impl App {
    /// Writes `tunnels.toml`, like `save_rules` does for the rules.
    pub(crate) fn save_tunnels(&mut self) {
        let Some(path) = self.tunnels_file.path.clone() else {
            return;
        };
        if self.skip_save_if_edited(config::SavedFile::Tunnels) {
            return;
        }
        let omitted = tunnel_file::serialize_capped(&self.settings.tunnels).1;
        match tunnel_file::save(
            &path,
            &self.settings.tunnels,
            &mut self.tunnels_file.backups,
        ) {
            Ok(saved) => {
                self.tunnels_file.mark_saved();
                if omitted > 0 {
                    log::warn!("the tunnels file is full: {omitted} tunnel(s) were not written");
                    self.add_notice(fill(
                        tr("The tunnels file is full: {count} tunnels were not saved."),
                        &[("count", &omitted.to_string())],
                    ));
                }
                if let Some(notice) = saved.notice(config::SavedFile::Tunnels) {
                    self.add_notice(notice);
                }
            }
            Err(err) => {
                log::warn!("tunnels could not be saved: {}", err.log_reason());
                self.add_notice(err.notice(config::SavedFile::Tunnels));
            }
        }
    }

    /// Re-reads `tunnels.toml` if it was changed by someone else (hand edits). Running tunnels
    /// are not touched: a change applies when a tunnel is started again.
    pub(crate) fn reload_tunnels(&mut self) {
        let Some(path) = self.tunnels_file.take_change() else {
            return;
        };
        match tunnel_file::reload_from(&path) {
            // Deleted: the tunnels stay until the next save recreates the file.
            tunnel_file::Reload::Missing => {}
            tunnel_file::Reload::Unusable(notice) => self.add_notice(notice),
            tunnel_file::Reload::Loaded(loaded) => {
                if let Some(line) = &loaded.log {
                    log::warn!("{line}");
                }
                for notice in loaded.notices {
                    self.add_notice(notice);
                }
                if loaded.set != self.settings.tunnels {
                    self.settings.tunnels = loaded.set;
                    self.dialog_reload();
                }
            }
        }
    }

    /// The hand edit of `tunnels.toml` that a save found (see `skip_save_if_edited`).
    pub(crate) fn tunnels_edited_on_disk(&mut self) {
        log::info!(
            "the tunnels file changed on disk before a save; it is reloaded and the save is skipped"
        );
        self.reload_tunnels();
        self.add_notice(
            tr("The tunnels file was changed on disk and has been reloaded. Please repeat your change.")
                .to_owned(),
        );
    }

    /// Loads the ssh hosts of `~/.ssh/config` and the host lists for the Tunnels page, once
    /// each time the page is opened (in the background; never in tests).
    pub(crate) fn tunnel_hosts_task(&mut self) -> Task<Message> {
        let wanted = self
            .settings_dialog
            .as_mut()
            .is_some_and(|dialog| dialog.tunnels.take_hosts_wanted());
        if !wanted || cfg!(test) {
            return Task::none();
        }
        let config::Hosts {
            ssh_config, lists, ..
        } = self.settings.hosts;
        Task::perform(
            updater::blocking(move || {
                settings_tunnels::ssh_hosts(
                    picker::load(ssh_config, lists, false, false, Vec::new()).0,
                )
            }),
            |result| {
                Message::Settings(settings_ui::Message::Tunnels(settings_tunnels::Msg::Hosts(
                    result.unwrap_or_default(),
                )))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use crate::test_dir::TempDir;
    use crate::tunnels::file as tunnel_file;
    use crate::{test_env, Message};

    const EXAMPLE: &str = include_str!("../fuzz/corpus/tunnels_toml/basic-seed");

    #[test]
    fn the_file_is_read_at_start_saved_after_a_change_and_reloaded_after_a_hand_edit() {
        let dir = TempDir::new();
        let config_file = dir.0.join("patina").join("config.toml");
        std::fs::create_dir_all(config_file.parent().unwrap()).unwrap();
        let file = tunnel_file::path_beside(&config_file);
        std::fs::write(&file, EXAMPLE).unwrap();
        let mut app = test_env::app_with_config(&dir.0);
        assert_eq!(app.tunnels_file.path.as_deref(), Some(file.as_path()));
        assert_eq!(app.settings.tunnels.list.len(), 3);
        assert_eq!(app.settings.tunnels.list[0].name, "Postgres prod");
        // A change from the settings page is written, private.
        let mut settings = app.settings.clone();
        settings.tunnels.list[1].listen = 1081;
        let _ = app.update(Message::settings_changed(settings));
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("listen = 1081"), "{written}");
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // Nothing of it in the config file.
        assert!(!config_file.exists());
        // Our own write is not read again as an outside change.
        let before = app.settings.clone();
        app.reload_tunnels();
        assert_eq!(app.settings, before);
        // A hand edit is read again by the poll.
        std::fs::write(
            &file,
            "[[tunnel]]\nname = \"By hand\"\nkind = \"socks\"\nhost = \"h\"\nlisten = 1080\n",
        )
        .unwrap();
        app.tunnels_file.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.settings.tunnels.list.len(), 1);
        assert_eq!(app.settings.tunnels.list[0].name, "By hand");
        // A broken file keeps the tunnels and says so.
        std::fs::write(&file, "nonsense\n").unwrap();
        app.tunnels_file.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.settings.tunnels.list[0].name, "By hand");
        assert!(
            app.notices.iter().any(|n| n.contains("tunnels file")),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn the_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("tunnel_app.rs"));
    }
}
