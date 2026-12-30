// SPDX-License-Identifier: GPL-3.0-or-later
//! Workspaces in the running application (see `workspaces.rs`): the file `workspaces.toml`
//! (read at start, saved after a change, read again after a hand edit) and the active workspace.
//!
//! Switching never closes anything: the workspace's layout opens next to the tabs there are (as
//! "Open layout" does, host panes disconnected) and its hosts fill the "Open hosts" dialog, which
//! connects only when the user presses "Open". The active workspace belongs to the whole
//! application and lives only while Patina runs: it limits the snippets the palette offers and
//! gives new local shells its variables (`workspace_env`, passed to the process, never through a
//! shell).

use std::path::{Path, PathBuf};

use iced::Task;

use crate::cleantext::same_name;
use crate::hosts::lists::{HostList, ListHost, ListUser};
use crate::i18n::{count_text, fill, tr};
use crate::workspaces::{self, Workspace};
use crate::{config, hostdialog, hosts, layouts, settings_ui, settings_workspaces, App, Message};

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
                    let old = std::mem::replace(&mut self.settings.workspaces, loaded.workspaces);
                    self.follow_active_workspace(&old);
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

/// The active workspace: switching, leaving, saving one and what it changes.
impl App {
    /// Ctrl+Shift+Alt+W: the palette with the workspaces alone. Without any there is nothing to
    /// choose, so the settings page where the first one is made opens instead.
    pub(crate) fn open_workspace_picker(&mut self) -> Task<Message> {
        if self.settings.workspaces.list.is_empty() {
            self.w.menu = None;
            self.open_settings();
            return self
                .settings_message(settings_ui::Message::Select(settings_ui::Category::Layouts));
        }
        self.open_palette(Some(crate::palette_entries::Kind::Workspace))
    }

    /// The active workspace, if it still exists.
    pub(crate) fn active_workspace(&self) -> Option<&Workspace> {
        self.workspace
            .as_deref()
            .and_then(|name| self.settings.workspaces.get(name))
    }

    /// The variables new local shells get from the active workspace (checked when they were read
    /// or edited, see `profiles::check_env`).
    pub(crate) fn workspace_env(&self) -> Vec<(String, String)> {
        self.active_workspace()
            .map(|space| space.env.clone())
            .unwrap_or_default()
    }

    /// Makes `name` the active workspace and opens its layout and its hosts (see the module).
    pub(crate) fn switch_workspace(&mut self, name: &str) -> Task<Message> {
        let Some(space) = self.settings.workspaces.get(name).cloned() else {
            self.add_notice(fill(
                tr("The workspace “{name}” no longer exists."),
                &[("name", &crate::palette_entries::plain(name))],
            ));
            return Task::none();
        };
        self.workspace = Some(space.name.clone());
        log::info!("a workspace was switched to");
        let mut tasks = Vec::new();
        if !space.layout.is_empty() {
            tasks.push(self.open_layout(&space.layout));
        }
        let lists = crate::inventory_lists::saved();
        for name in &space.host_lists {
            if !lists.iter().any(|list| same_name(&list.name, name)) {
                self.add_notice(fill(
                    tr("The host list “{name}” no longer exists."),
                    &[("name", &crate::palette_entries::plain(name))],
                ));
            }
        }
        let hosts = workspace_hosts(&space, &lists, hosts::launch::own_user());
        if !hosts.is_empty() {
            tasks.push(self.open_workspace_hosts(&space.name, hosts));
        }
        self.add_notice(fill(
            tr("Workspace “{name}” is active."),
            &[("name", &crate::palette_entries::plain(&space.name))],
        ));
        Task::batch(tasks)
    }

    /// The "Open hosts" dialog filled with the workspace's hosts; they open when the user presses
    /// "Open", with the usual checks.
    fn open_workspace_hosts(&mut self, name: &str, hosts: Vec<ListHost>) -> Task<Message> {
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.input_line_focused = false;
        crate::focus::clear(crate::focus::Scope::HostDialog);
        let list = HostList {
            name: name.to_owned(),
            user: ListUser::Unset,
            hosts,
            device_only: false,
        };
        let dialog = hostdialog::State::with_list(crate::saved_list_names(), &list);
        let focus = iced::widget::operation::focus(dialog.editor_id.clone());
        self.w.host_dialog = Some(dialog);
        focus
    }

    /// The workspaces changed (from `old`): the active one follows a rename (the same place in
    /// a list of the same length, a name `old` did not have) and ends when it is gone, so a
    /// workspace that gets its name later does not become active unasked.
    pub(crate) fn follow_active_workspace(&mut self, old: &workspaces::Workspaces) {
        let Some(name) = self.workspace.as_deref() else {
            return;
        };
        let new = &self.settings.workspaces;
        if new.get(name).is_some() {
            return;
        }
        self.workspace = old
            .list
            .iter()
            .position(|space| same_name(&space.name, name))
            .filter(|_| old.list.len() == new.list.len())
            .and_then(|index| new.list.get(index))
            .filter(|space| old.get(&space.name).is_none())
            .map(|space| space.name.clone());
    }

    /// No workspace is active any more.
    pub(crate) fn leave_workspace(&mut self) -> Task<Message> {
        if self.workspace.take().is_some() {
            self.add_notice(
                tr("No workspace is active: all snippets are offered, new shells get no workspace variables.")
                    .to_owned(),
            );
        }
        Task::none()
    }

    /// "Save current as workspace…": the tabs of the window become a layout and a new workspace
    /// opens it; the hosts, snippets and variables of the active workspace come along. The
    /// settings then show it, with the cursor in its name.
    pub(crate) fn save_as_workspace(&mut self) -> Task<Message> {
        let mut settings = self.settings.clone();
        if settings.workspaces.list.len() >= workspaces::MAX_WORKSPACES {
            self.add_notice(workspaces::full_text());
            return Task::none();
        }
        let name = settings.workspaces.free_name(tr("Workspace"));
        let snapshot = self.window_snapshot();
        let added = layouts::SavedLayout::from_tabs(name.clone(), snapshot.active, &snapshot.tabs)
            .and_then(|layout| settings.layouts.add(layout));
        let layout = match added {
            Ok(index) => index,
            Err(problem) => {
                self.add_notice(problem.message());
                return Task::none();
            }
        };
        // The saved tabs are the layout's tabs now (see `save_as_layout`).
        self.mark_layout_tabs(0, settings.layouts.list[layout].id);
        let space = Workspace {
            name,
            layout: settings.layouts.list[layout].name.clone(),
            ..self.active_workspace().cloned().unwrap_or_default()
        };
        let Some(index) = settings.workspaces.add(space) else {
            return Task::none();
        };
        let saved = self.update_message(Message::settings_changed(settings));
        self.open_settings();
        let page =
            self.settings_message(settings_ui::Message::Select(settings_ui::Category::Layouts));
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.workspaces.select(index, &self.settings);
        }
        let field = iced::widget::Id::from(settings_workspaces::NAME_FIELD);
        let focus = iced::widget::operation::focus(field.clone()).chain(Task::done(
            Message::Settings(settings_ui::Message::FieldFocused(field)),
        ));
        Task::batch([saved, page, focus])
    }
}

/// The hosts a workspace puts into the "Open hosts" dialog: its own entries, then those of the
/// host lists it names (each with its login: its own user, else the list's), each host once.
/// A list that is gone adds nothing.
fn workspace_hosts(space: &Workspace, lists: &[HostList], own: Option<&str>) -> Vec<ListHost> {
    let mut out: Vec<ListHost> = space
        .hosts
        .iter()
        .map(|entry| ListHost::from_entry(entry))
        .collect();
    for name in &space.host_lists {
        let Some(list) = lists.iter().find(|list| same_name(&list.name, name)) else {
            continue;
        };
        for host in &list.hosts {
            out.push(ListHost {
                host: host.host.clone(),
                user: host.login(&list.user, own).map(str::to_owned),
            });
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|host| seen.insert(host.entry().to_lowercase()));
    out.truncate(workspaces::MAX_ITEMS * 4);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layouts::{SavedLayout, SavedTab};
    use crate::palette_entries::Command;
    use crate::session_state::testing::Layout as Tree;
    use crate::session_state::TabOptions;
    use crate::snippets::Snippet;
    use crate::test_dir::TempDir;
    use crate::test_env;

    fn snippet(name: &str) -> Snippet {
        Snippet {
            name: name.to_owned(),
            description: String::new(),
            text: "echo".into(),
            enter: false,
            scope: Default::default(),
        }
    }

    fn snippet_names(app: &App) -> Vec<String> {
        app.palette_snapshot()
            .snippets
            .into_iter()
            .map(|snippet| snippet.name)
            .collect()
    }

    #[test]
    fn switching_keeps_the_tabs_opens_the_layout_asks_for_the_hosts_and_can_be_left() {
        let dir = TempDir::new();
        let mut app = test_env::app_with_config(&dir.0);
        let cwd = dir.0.to_str().unwrap().to_owned();
        let mut settings = app.settings.clone();
        settings.layouts.list.push(SavedLayout::new(
            "Ops".into(),
            0,
            vec![SavedTab {
                options: TabOptions {
                    name: Some("ops".into()),
                    ..TabOptions::default()
                },
                page: crate::session_state::testing::page(
                    Tree::Pane {
                        cwd: Some(cwd),
                        name: None,
                        launch: None,
                        excluded: false,
                        profile: None,
                        agent: None,
                        plugin_view: None,
                    },
                    0,
                ),
            }],
        ));
        settings.snippets.list = vec![snippet("Disk"), snippet("Other")];
        settings.workspaces.list.push(Workspace {
            name: "Lab".into(),
            layout: "Ops".into(),
            hosts: vec!["web1".into(), "root@db".into()],
            snippets: vec!["disk".into()],
            env: vec![("WS_STAGE".into(), "lab".into())],
            ..Workspace::default()
        });
        let _ = app.update(Message::settings_changed(settings));
        // Saved to workspaces.toml next to the config file.
        let file = dir.0.join("patina").join("workspaces.toml");
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("env = [\n    \"WS_STAGE=lab\",\n]"));
        assert!(app.workspace_env().is_empty());
        assert_eq!(snippet_names(&app), ["Disk", "Other"]);

        let _ = app.run_palette_command(Command::SwitchWorkspace("lab".into()));
        assert_eq!(app.workspace.as_deref(), Some("Lab"));
        // The tab there was stays; the layout's tab joins it and is shown.
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.w.active, 1);
        assert_eq!(app.w.tabs[1].name.as_deref(), Some("ops"));
        // The hosts wait in the dialog: nothing connects before "Open".
        assert!(app.w.host_dialog.is_some(), "the hosts dialog");
        assert_eq!(app.workspace_env(), [("WS_STAGE".into(), "lab".into())]);
        assert_eq!(snippet_names(&app), ["Disk"]);
        let snapshot = app.palette_snapshot();
        assert_eq!(snapshot.workspaces.active.as_deref(), Some("Lab"));

        let _ = app.run_palette_command(Command::LeaveWorkspace);
        assert_eq!(app.workspace, None);
        assert!(app.workspace_env().is_empty());
        assert_eq!(snippet_names(&app), ["Disk", "Other"]);
        assert_eq!(app.w.tabs.len(), 2, "leaving closes nothing");

        // A workspace that is gone says so and changes nothing.
        let _ = app.run_palette_command(Command::SwitchWorkspace("Gone".into()));
        assert_eq!(app.workspace, None);
        assert!(app.notices.iter().any(|notice| notice.contains("Gone")));

        // "Save current as workspace…": a layout of the window and a workspace that opens it,
        // shown in the settings.
        app.w.host_dialog = None;
        let _ = app.run_palette_command(Command::SaveAsWorkspace);
        let list = &app.settings.workspaces.list;
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].name, "Workspace");
        assert_eq!(list[1].layout, "Workspace");
        let layout = app.settings.layouts.get("Workspace").expect("its layout");
        assert_eq!(layout.tabs.len(), 2);
        let dialog = app.settings_dialog.as_ref().expect("the settings");
        assert_eq!(dialog.category, settings_ui::Category::Layouts);
        assert_eq!(dialog.workspaces.selected, Some(1));
    }

    /// A workspace that is renamed stays active; one that is deleted ends, so another that
    /// gets its name later does not become active (with its variables) unasked.
    #[test]
    fn the_active_workspace_follows_a_rename_and_ends_when_deleted() {
        let mut app = test_env::app();
        let lab = Workspace {
            name: "Lab".into(),
            env: vec![("WS_STAGE".into(), "lab".into())],
            ..Workspace::default()
        };
        let mut settings = app.settings.clone();
        settings.workspaces.list = vec![lab.clone()];
        let _ = app.update(Message::settings_changed(settings));
        let _ = app.run_palette_command(Command::SwitchWorkspace("Lab".into()));
        assert_eq!(app.workspace_env(), [("WS_STAGE".into(), "lab".into())]);

        let mut settings = app.settings.clone();
        settings.workspaces.list[0].name = "Lab old".into();
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(app.workspace.as_deref(), Some("Lab old"));
        assert_eq!(app.workspace_env(), [("WS_STAGE".into(), "lab".into())]);

        let mut settings = app.settings.clone();
        settings.workspaces.list.clear();
        let _ = app.update(Message::settings_changed(settings));
        let mut settings = app.settings.clone();
        settings.workspaces.list.push(Workspace {
            name: "Lab old".into(),
            env: vec![("WS_STAGE".into(), "prod".into())],
            ..Workspace::default()
        });
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(app.workspace, None);
        assert!(app.workspace_env().is_empty());
    }

    /// A host list the workspace names that is gone is said, like a layout that is gone.
    #[test]
    fn switching_names_a_host_list_that_is_gone() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let mut app = test_env::app();
        app.settings.workspaces.list.push(Workspace {
            name: "Lab".into(),
            host_lists: vec!["Gone list".into()],
            ..Workspace::default()
        });
        let _ = app.run_palette_command(Command::SwitchWorkspace("Lab".into()));
        assert_eq!(app.workspace.as_deref(), Some("Lab"));
        assert!(
            app.notices
                .iter()
                .any(|notice| notice == "The host list “Gone list” no longer exists."),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn the_shortcut_opens_the_workspaces_or_the_page_to_make_one() {
        let mut app = test_env::app();
        let _ = app.run_action(crate::keymap::Action::SwitchWorkspace);
        let dialog = app.settings_dialog.as_ref().expect("the settings");
        assert_eq!(dialog.category, settings_ui::Category::Layouts);
        app.settings.workspaces.list.push(Workspace {
            name: "Lab".into(),
            ..Workspace::default()
        });
        let _ = app.run_action(crate::keymap::Action::SwitchWorkspace);
        assert!(app.w.palette.is_some());
    }

    #[test]
    fn the_hosts_come_from_the_entries_and_the_named_lists_once() {
        let lists = vec![
            HostList {
                name: "Lab".into(),
                user: ListUser::Own,
                hosts: vec!["web1".into(), "admin@db".into()],
                device_only: false,
            },
            HostList {
                name: "Other".into(),
                user: ListUser::Other("ops".into()),
                hosts: vec!["x".into()],
                device_only: false,
            },
        ];
        let space = Workspace {
            name: "W".into(),
            hosts: vec!["tester@web1".into(), "gw".into()],
            host_lists: vec!["lab".into(), "Gone".into()],
            ..Workspace::default()
        };
        let entries: Vec<String> = workspace_hosts(&space, &lists, Some("tester"))
            .iter()
            .map(ListHost::entry)
            .collect();
        assert_eq!(entries, ["tester@web1", "gw", "admin@db"]);
    }
}
