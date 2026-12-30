// SPDX-License-Identifier: GPL-3.0-or-later
//! Export and import of the settings in the application (see `transfer/`): the "Export &
//! Import" settings page asks (`settings_transfer::Request`), the files are read and written on
//! a background thread, and the page shows the result.
//!
//! An import first checks that it still does what the preview showed (if the state of this
//! device changed since the file was loaded, it stops and the preview is made again), saves
//! what it is about to change as an export file in Patina's state folder (the newest five are
//! kept), then merges against the state as it is at that moment. The color
//! scheme files and `hosts.toml` are written by the background task; the settings, snippets and
//! layouts come back to the application and take the way of every settings change
//! (`Message::SettingsChanged`: limits, protected saves, applying).
//!
//! Plugins are never installed by the import itself: each one that is new or differs goes
//! through the install review on the Plugins page, one after another; there the rights the other
//! device granted are ticked and confirmed once with Install.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;

use crate::i18n::{count_text, fill, tr};
use crate::plugin_app::FromImport;
use crate::settings_transfer::{Exported, Request, Snapshot};
use crate::transfer::files::{self, Applied, Loaded};
use crate::transfer::imported::PluginImport;
use crate::transfer::merge::Current;
use crate::transfer::{Area, Mode};
use crate::{hosts, settings_ui, updater};
use crate::{App, Message};

#[derive(Clone)]
pub(crate) enum Msg {
    /// An export was written (where, and what was left out), or why not.
    Exported(Arc<Result<Exported, String>>),
    /// An export file was read for the import, or why it cannot be used.
    Loaded(Result<Arc<Loaded>, String>),
    /// An import is done, or why it was stopped.
    Imported(Arc<Result<Applied, String>>),
    /// An import changed nothing: the state of this device changed since the file was loaded.
    /// The state as it is now, for a new preview.
    Changed(Arc<Current>),
    /// A file was dropped on the window.
    Dropped(PathBuf),
}

/// What the application knows of the export and import.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// The export and import as the Export & Import page shows them.
    pub(crate) page: Snapshot,
    /// `hosts.toml` (`None` in tests).
    pub(crate) hosts: Option<PathBuf>,
    /// Where the backups before an import go (`None` in tests: no import).
    pub(crate) backups: Option<PathBuf>,
    /// Imported plugins waiting for the install review, in the order of the file (a later
    /// import's after them), each with the export file it comes from (shown in its review).
    pub(crate) plugin_queue: VecDeque<(PluginImport, PathBuf)>,
    /// The imported plugin whose review is open (or being read, or being installed).
    pub(crate) reviewing: Option<String>,
}

impl State {
    /// The real files.
    pub(crate) fn new() -> Self {
        Self {
            hosts: crate::inventory_lists::default_path(),
            backups: crate::logging::state_dir().map(|dir| dir.join("backups")),
            ..Self::default()
        }
    }
}

/// Gathers the areas and writes the export file (on a background thread).
fn export(
    areas: &BTreeSet<Area>,
    sources: &files::Sources,
    path: &Path,
) -> Result<Exported, String> {
    let notices = files::export(areas, sources, path, crate::clock::now_secs())?;
    log::info!("settings exported ({} areas)", areas.len());
    Ok(Exported {
        path: files::shown(path),
        notices,
    })
}

/// The message of a finished import (on a background thread).
fn import_done(result: Result<files::Outcome, String>) -> Message {
    let msg = match result {
        Ok(files::Outcome::Applied(applied)) => Msg::Imported(Arc::new(Ok(*applied))),
        Ok(files::Outcome::Changed(current)) => Msg::Changed(Arc::new(*current)),
        Err(error) => Msg::Imported(Arc::new(Err(error))),
    };
    Message::Transfer(msg)
}

/// "Settings & shortcuts, Snippets".
fn area_names(areas: &[Area]) -> String {
    let names: Vec<&str> = areas.iter().map(|area| area.label()).collect();
    names.join(", ")
}

impl App {
    pub(crate) fn transfer_message(&mut self, message: Msg) -> Task<Message> {
        let task = match message {
            Msg::Exported(result) => {
                if let Err(error) = &*result {
                    log::warn!("export failed: {error}");
                }
                self.transfer.page.exporting = false;
                self.transfer.page.exported = Some((*result).clone());
                Task::none()
            }
            Msg::Loaded(result) => {
                self.transfer.page.loading = false;
                self.transfer.page.loaded = Some(result);
                Task::none()
            }
            Msg::Imported(result) => self.transfer_imported(&result),
            Msg::Changed(current) => self.transfer_changed(&current),
            Msg::Dropped(path) => self.transfer_dropped(path),
        };
        self.transfer_page_refresh();
        task
    }

    /// Does what the "Export & Import" settings page asks for.
    pub(crate) fn transfer_request(&mut self, request: Request) -> Task<Message> {
        let task = match request {
            Request::Export { areas, path } => self.transfer_export(areas, path),
            Request::Load(path) => self.transfer_load(path),
            Request::Import(choices) => self.transfer_import(choices),
            Request::Cancel => {
                if !self.transfer.page.importing {
                    self.transfer.page.loaded = None;
                }
                Task::none()
            }
        };
        self.transfer_page_refresh();
        task
    }

    /// Where the areas of this device are: the settings as they are applied, the files next to
    /// the config file, the data folder of the plugins.
    pub(crate) fn transfer_sources(&self) -> files::Sources {
        files::Sources {
            settings: self.settings.clone(),
            hosts: self.transfer.hosts.clone(),
            selections: self.selections.path.clone(),
            themes: self.themes_dir.path.clone(),
            data: self.plugins.data_dir.clone(),
            vpn: self.vpn_file(),
        }
    }

    fn transfer_export(&mut self, areas: BTreeSet<Area>, path: PathBuf) -> Task<Message> {
        if self.transfer.page.exporting || areas.is_empty() {
            return Task::none();
        }
        self.transfer.page.exporting = true;
        self.transfer.page.exported = None;
        let sources = self.transfer_sources();
        Task::perform(
            updater::blocking(move || export(&areas, &sources, &path)),
            |result| {
                Message::Transfer(Msg::Exported(Arc::new(
                    result.and_then(std::convert::identity),
                )))
            },
        )
    }

    fn transfer_load(&mut self, path: PathBuf) -> Task<Message> {
        if self.transfer.page.loading || self.transfer.page.importing {
            return Task::none();
        }
        self.transfer.page.loading = true;
        self.transfer.page.loaded = None;
        self.transfer.page.imported = None;
        let sources = self.transfer_sources();
        Task::perform(
            updater::blocking(move || files::load(&path, &sources)),
            |result| {
                Message::Transfer(Msg::Loaded(
                    result.and_then(std::convert::identity).map(Arc::new),
                ))
            },
        )
    }

    fn transfer_import(&mut self, choices: BTreeMap<Area, Mode>) -> Task<Message> {
        let Some(Ok(loaded)) = &self.transfer.page.loaded else {
            return Task::none();
        };
        if self.transfer.page.importing || choices.is_empty() {
            return Task::none();
        }
        let loaded = Arc::clone(loaded);
        self.transfer.page.importing = true;
        self.transfer.page.imported = None;
        // The settings as they are now, not as they were when the file was loaded: if the
        // import would do something else with them than the preview showed, it stops.
        let sources = self.transfer_sources();
        let backups = self.transfer.backups.clone();
        Task::perform(
            updater::blocking(move || {
                files::apply_loaded(
                    &loaded,
                    &choices,
                    &sources,
                    backups.as_deref(),
                    crate::clock::now_secs(),
                )
            }),
            |result| import_done(result.and_then(std::convert::identity)),
        )
    }

    /// An import stopped before it changed anything: the state of this device changed since the
    /// file was loaded. The preview is made again from the state as it is now (the chosen areas
    /// and modes stay); "Import" then does what it shows.
    fn transfer_changed(&mut self, current: &Current) -> Task<Message> {
        self.transfer.page.importing = false;
        log::info!("import stopped: the state changed since the file was loaded");
        if let Some(Ok(loaded)) = &mut self.transfer.page.loaded {
            Arc::make_mut(loaded).current = current.clone();
        }
        let notice = tr("Something changed since the file was loaded; nothing was imported. Check the preview and import again.");
        self.transfer.page.imported = Some(vec![notice.to_owned()]);
        Task::none()
    }

    /// An import is done: the application takes over what it changed.
    fn transfer_imported(&mut self, result: &Result<Applied, String>) -> Task<Message> {
        self.transfer.page.importing = false;
        let applied = match result {
            Ok(applied) => applied,
            Err(error) => {
                log::warn!("import stopped: {error}");
                self.transfer.page.imported = Some(vec![error.clone()]);
                return Task::none();
            }
        };
        log::info!(
            "settings imported ({} areas, {} notices)",
            applied.areas.len(),
            applied.notices.len()
        );
        let source = match self.transfer.page.loaded.take() {
            Some(Ok(loaded)) => loaded.path.clone(),
            _ => PathBuf::new(),
        };
        // A color scheme the settings name may be new.
        if applied.themes {
            self.reload_themes();
        }
        let mut task = Task::none();
        if let Some(settings) = &applied.settings {
            task = self.update_message(Message::settings_changed(settings.clone()));
            self.dialog_reload();
        }
        if let Some(file) = &applied.hosts {
            self.set_host_notes(&hosts::lists::Notes::new(&file.notes));
        }
        if applied.selections.is_some() {
            self.reload_selections();
        }
        let mut gone_keys = 0;
        if let Some(profiles) = &applied.vpn {
            let (gone, forget) = self.vpn_take_profiles(profiles);
            gone_keys = gone;
            task = Task::batch([task, forget]);
        }
        let areas = area_names(&applied.areas);
        // Only plugins: nothing was backed up, there is no state to go back to.
        let summary = match &applied.backup {
            Some(backup) => fill(
                tr("Imported: {areas}. The previous state was saved as {path}; import that file with “Replace” to go back."),
                &[("areas", &areas), ("path", &files::shown(backup))],
            ),
            None => fill(tr("Imported: {areas}."), &[("areas", &areas)]),
        };
        let mut lines = vec![summary];
        // The backup never holds what belongs to this device; the copy of config.toml does.
        if let Some(copy) = &applied.config_copy {
            lines.push(fill(
                tr("The whole config.toml, with the settings of this device and the environment variables of the profiles, was saved as {path}."),
                &[("path", &files::shown(copy))],
            ));
        }
        lines.extend(applied.notices.iter().cloned());
        if gone_keys > 0 {
            lines.push(count_text(
                gone_keys,
                "The keys of 1 VPN profile that is no longer there are removed from the keyring.",
                "The keys of {count} VPN profiles that are no longer there are removed from the keyring.",
            ));
        }
        for line in &lines {
            self.add_notice(line.clone());
        }
        self.transfer.page.imported = Some(lines);
        if applied.plugins.is_empty() {
            return task;
        }
        log::info!(
            "import: {} plugins go to the install review",
            applied.plugins.len()
        );
        let review = self.transfer_review_plugins(applied.plugins.clone(), source);
        Task::batch([task, review])
    }

    /// The imported plugins go to the install review one after another, on the Plugins page.
    /// While plugins of an earlier import are still reviewed, these wait behind them.
    fn transfer_review_plugins(
        &mut self,
        plugins: Vec<PluginImport>,
        source: PathBuf,
    ) -> Task<Message> {
        if self.plugins.data_dir.is_none() {
            return Task::none();
        }
        let busy = self.transfer.reviewing.is_some() || !self.transfer.plugin_queue.is_empty();
        self.transfer
            .plugin_queue
            .extend(plugins.into_iter().map(|plugin| (plugin, source.clone())));
        self.open_settings();
        let shown =
            self.settings_message(settings_ui::Message::Select(settings_ui::Category::Plugins));
        let next = if busy {
            // The open review counts the new ones among those waiting.
            let waiting = self.transfer.plugin_queue.len();
            if let Some(from) = &mut self.plugins.imported {
                from.waiting = waiting;
            }
            Task::none()
        } else {
            self.transfer_next_plugin()
        };
        self.plugin_page_refresh();
        Task::batch([shown, next])
    }

    /// Reads the next imported plugin for its review (none left: the queue is done).
    fn transfer_next_plugin(&mut self) -> Task<Message> {
        let Some((plugin, source)) = self.transfer.plugin_queue.pop_front() else {
            self.transfer.reviewing = None;
            if self.plugins.review.is_none() {
                self.plugins.imported = None;
            }
            return Task::none();
        };
        self.transfer.reviewing = Some(plugin.name);
        let from = FromImport {
            granted: plugin.granted,
            hosts: plugin.hosts,
            reads: plugin.reads,
            waiting: self.transfer.plugin_queue.len(),
        };
        self.plugin_inspect_bytes(plugin.archive, source, from)
    }

    /// The install review may have ended: the plugin was installed (or could not be), the review
    /// was put aside, or the plugin could not be read (`error`). While imported plugins wait, the
    /// next one goes to the review. (A plugin file opened meanwhile took the place of the
    /// imported plugin under review: that one is left out, with a notice.)
    pub(crate) fn transfer_review_ended(&mut self, error: Option<&str>) -> Task<Message> {
        if self.plugins.review.is_some() || self.plugins.inspecting {
            return Task::none();
        }
        let Some(name) = self.transfer.reviewing.take() else {
            return Task::none();
        };
        if self.plugins.imported.is_none() {
            // The error, if any, is that of the plugin file that replaced the review.
            log::info!("import: plugin {name} left out, a plugin file was opened instead");
            self.add_notice(fill(
                tr("The plugin {name} from the import was left out: another plugin file was opened for review."),
                &[("name", &name)],
            ));
        } else if let Some(error) = error {
            log::warn!("import: plugin {name} not installed: {error}");
            self.add_notice(fill(
                tr("The plugin {name} cannot be imported: {error}"),
                &[("name", &name), ("error", error)],
            ));
        }
        self.transfer_next_plugin()
    }

    /// An export file dropped on the window: the settings open on Export & Import and read it.
    /// Other files are ignored.
    fn transfer_dropped(&mut self, path: PathBuf) -> Task<Message> {
        if !files::is_export_file(&path) {
            return Task::none();
        }
        self.open_settings();
        let shown = self.settings_message(settings_ui::Message::Select(
            settings_ui::Category::Transfer,
        ));
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.transfer.set_import_path(&path);
        }
        Task::batch([shown, self.transfer_load(path)])
    }

    /// What the Export & Import page shows, if the settings dialog is open on it.
    pub(crate) fn transfer_page_refresh(&mut self) {
        let Some(dialog) = &mut self.settings_dialog else {
            return;
        };
        if dialog.category != settings_ui::Category::Transfer {
            return;
        }
        dialog.transfer.set_data(self.transfer.page.clone());
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::plugin::{fixtures, install, Right};
    use crate::plugin_app;
    use crate::settings_plugins::{self, Msg as PluginMsg};
    use crate::settings_transfer::{self, Msg as PageMsg};
    use crate::settings_ui::Message as UiMessage;
    use crate::test_dir::TempDir;
    use crate::transfer::imported::plugin_hash;
    use crate::transfer::merge::tests::{current, imported};

    use crate::test_env::app;

    fn page(app: &App) -> &settings_transfer::State {
        &app.settings_dialog.as_ref().expect("the dialog").transfer
    }

    fn send(app: &mut App, msg: PageMsg) {
        let _ = app.update(Message::Settings(UiMessage::Transfer(msg)));
    }

    #[test]
    fn the_page_asks_and_shows_the_result() {
        let mut app = app();
        app.open_settings();
        let _ = app.update(Message::Settings(UiMessage::Select(
            settings_ui::Category::Transfer,
        )));
        let dir = TempDir::new();
        let path = dir.0.join("mine");
        send(&mut app, PageMsg::ExportPath(path.display().to_string()));
        send(&mut app, PageMsg::Export);
        assert!(app.transfer.page.exporting);
        assert!(page(&app).data.exporting && !page(&app).may_export());
        // A second export waits for the first.
        let _ = app.transfer_request(Request::Export {
            areas: Area::ALL.into_iter().collect(),
            path: dir.0.join("other.patina-export"),
        });
        // The background work, as the task runs it.
        let file = dir.0.join("mine.patina-export");
        let result = export(&page(&app).export_areas(), &app.transfer_sources(), &file);
        assert!(result.is_ok(), "{result:?}");
        let _ = app.update(Message::Transfer(Msg::Exported(Arc::new(result))));
        assert!(!app.transfer.page.exporting);
        assert!(matches!(
            &page(&app).data.exported,
            Some(Ok(done)) if done.path.contains("mine.patina-export")
        ));
        assert!(page(&app).may_export());
        assert!(file.exists() && !dir.0.join("other.patina-export").exists());
        let read = crate::transfer::bundle::read(&fs::read(&file).unwrap()).unwrap();
        // There are no tunnels, workspaces and VPN profiles here: their areas are left out, in
        // the format 0.11 reads.
        assert_eq!(read.meta.areas.len(), Area::ALL.len() - 3);
        assert!(!read.meta.areas.contains(&Area::Tunnels));
        assert!(!read.meta.areas.contains(&Area::Workspaces));
        assert_eq!(read.meta.format, 2);
        // A failure shows on the page.
        let _ = app.update(Message::Transfer(Msg::Exported(Arc::new(Err(
            "no room".into()
        )))));
        assert_eq!(page(&app).data.exported, Some(Err("no room".into())));
    }

    /// An export file of another device: other snippets and a host list.
    fn other_device(dir: &Path) -> PathBuf {
        let mut sources = files::Sources {
            settings: crate::config::Settings::default(),
            hosts: Some(dir.join("other-hosts.toml")),
            selections: None,
            themes: None,
            data: None,
            vpn: None,
        };
        sources
            .settings
            .snippets
            .list
            .push(crate::snippets::Snippet {
                name: "Uptime".into(),
                text: "uptime".into(),
                ..crate::snippets::Snippet::default()
            });
        crate::inventory_lists::write_text(
            &dir.join("other-hosts.toml"),
            "[[list]]\nname = \"web\"\nhosts = [\"web1\"]\n\n[[note]]\nhost = \"web1\"\ntext = \"front\"\n",
        )
        .unwrap();
        let path = dir.join("other.patina-export");
        let areas = [Area::Snippets, Area::Hosts].into_iter().collect();
        files::export(&areas, &sources, &path, 1).unwrap();
        path
    }

    #[test]
    fn an_import_is_backed_up_previewed_and_applied() {
        let dir = TempDir::new();
        let mut app = app();
        app.transfer.hosts = Some(dir.0.join("hosts.toml"));
        app.transfer.backups = Some(dir.0.join("backups"));
        let file = other_device(&dir.0);
        app.open_settings();
        let _ = app.update(Message::Settings(UiMessage::Select(
            settings_ui::Category::Transfer,
        )));
        send(&mut app, PageMsg::ImportPath(file.display().to_string()));
        send(&mut app, PageMsg::Load);
        assert!(app.transfer.page.loading);
        // The background work, as the task runs it.
        let loaded = files::load(&file, &app.transfer_sources()).map(Arc::new);
        let _ = app.update(Message::Transfer(Msg::Loaded(loaded)));
        assert!(!app.transfer.page.loading);
        let previews = &page(&app).previews;
        assert_eq!(previews.len(), 2);
        assert!(previews.iter().all(|preview| preview.problem.is_none()));
        assert!(page(&app).may_import());
        send(&mut app, PageMsg::Mode(Area::Snippets, Mode::Replace));
        send(&mut app, PageMsg::Import);
        assert!(app.transfer.page.importing);
        let Some(Ok(loaded)) = app.transfer.page.loaded.clone() else {
            panic!("loaded");
        };
        let applied = files::apply(
            &loaded.imported,
            &page(&app).import_choices(),
            &app.transfer_sources(),
            app.transfer.backups.as_deref(),
            1_766_500_000,
        );
        let backup = applied.as_ref().unwrap().backup.clone().expect("a backup");
        let _ = app.update(Message::Transfer(Msg::Imported(Arc::new(applied))));
        assert!(!app.transfer.page.importing && app.transfer.page.loaded.is_none());
        // The snippets were replaced.
        let names: Vec<&str> = app
            .settings
            .snippets
            .list
            .iter()
            .map(|snippet| snippet.name.as_str())
            .collect();
        assert_eq!(names, ["Uptime"]);
        // The host lists were written, their notes show.
        let hosts = crate::inventory_lists::load_file(&dir.0.join("hosts.toml")).unwrap();
        assert_eq!(hosts.lists[0].name, "web");
        assert_eq!(app.host_notes.get("web1"), Some("front"));
        // The backup holds what was there before and reads back.
        assert!(backup.starts_with(dir.0.join("backups")));
        let read = crate::transfer::bundle::read(&fs::read(&backup).unwrap()).unwrap();
        assert_eq!(
            read.meta.areas,
            [Area::Snippets, Area::Hosts]
                .into_iter()
                .collect::<BTreeSet<_>>()
        );
        let lines = page(&app).data.imported.clone().unwrap();
        assert!(lines[0].contains("before-import-"), "{lines:?}");
    }

    #[test]
    fn an_import_without_a_backup_changes_nothing() {
        let dir = TempDir::new();
        let mut app = app();
        app.transfer.hosts = Some(dir.0.join("hosts.toml"));
        app.transfer.backups = None;
        let file = other_device(&dir.0);
        let loaded = files::load(&file, &app.transfer_sources()).unwrap();
        let choices = [(Area::Snippets, Mode::Replace), (Area::Hosts, Mode::Merge)]
            .into_iter()
            .collect();
        let before = app.settings.clone();
        let result = files::apply(&loaded.imported, &choices, &app.transfer_sources(), None, 1);
        assert!(result.is_err());
        let _ = app.update(Message::Transfer(Msg::Imported(Arc::new(result))));
        assert_eq!(app.settings, before);
        assert!(app
            .transfer
            .page
            .imported
            .as_ref()
            .is_some_and(|lines| lines.len() == 1));
        assert!(!dir.0.join("hosts.toml").exists());
    }

    #[test]
    fn an_import_stops_when_the_preview_is_out_of_date() {
        let dir = TempDir::new();
        let mut app = app();
        app.transfer.hosts = Some(dir.0.join("hosts.toml"));
        app.transfer.backups = Some(dir.0.join("backups"));
        let file = other_device(&dir.0);
        app.open_settings();
        let _ = app.update(Message::Settings(UiMessage::Select(
            settings_ui::Category::Transfer,
        )));
        send(&mut app, PageMsg::ImportPath(file.display().to_string()));
        send(&mut app, PageMsg::Load);
        let loaded = files::load(&file, &app.transfer_sources()).map(Arc::new);
        let _ = app.update(Message::Transfer(Msg::Loaded(loaded)));
        send(&mut app, PageMsg::ImportArea(Area::Hosts, false));
        // A snippet is added while the preview is shown.
        app.settings.snippets.list.push(crate::snippets::Snippet {
            name: "Disk".into(),
            text: "df -h".into(),
            ..crate::snippets::Snippet::default()
        });
        let before = app.settings.clone();
        send(&mut app, PageMsg::Import);
        assert!(app.transfer.page.importing);
        // The background work, as the task runs it: nothing is changed.
        let Some(Ok(loaded)) = app.transfer.page.loaded.clone() else {
            panic!("loaded");
        };
        let choices = page(&app).import_choices();
        let result = files::apply_loaded(
            &loaded,
            &choices,
            &app.transfer_sources(),
            app.transfer.backups.as_deref(),
            1_766_500_000,
        );
        assert!(matches!(result, Ok(files::Outcome::Changed(_))));
        let _ = app.update(import_done(result));
        assert!(!app.transfer.page.importing);
        assert_eq!(app.settings, before);
        assert!(!dir.0.join("backups").exists());
        let lines = page(&app).data.imported.clone().unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("Check the preview"), "{lines:?}");
        // The preview is made from the state as it is now, with the same choices.
        let Some(Ok(refreshed)) = app.transfer.page.loaded.clone() else {
            panic!("still loaded");
        };
        assert_eq!(refreshed.current.settings, app.settings);
        assert_eq!(page(&app).import_choices(), choices);
        assert_eq!(
            page(&app).previews,
            crate::transfer::preview::preview(
                &refreshed.imported,
                &refreshed.current,
                &page(&app).modes
            )
        );
        // A second "Import" does what that preview shows.
        send(&mut app, PageMsg::Import);
        let shown =
            crate::transfer::merge::merge(&refreshed.imported, &refreshed.current, &choices);
        let result = files::apply_loaded(
            &refreshed,
            &choices,
            &app.transfer_sources(),
            app.transfer.backups.as_deref(),
            1_766_500_001,
        );
        assert!(matches!(result, Ok(files::Outcome::Applied(_))));
        let _ = app.update(import_done(result));
        assert!(app.transfer.page.loaded.is_none());
        let names = |list: &[crate::snippets::Snippet]| -> Vec<String> {
            list.iter().map(|snippet| snippet.name.clone()).collect()
        };
        let expected = shown.settings.expect("the snippets");
        assert_eq!(
            names(&app.settings.snippets.list),
            names(&expected.snippets.list)
        );
        assert!(names(&app.settings.snippets.list).contains(&"Disk".to_owned()));
        assert!(names(&app.settings.snippets.list).contains(&"Uptime".to_owned()));
        assert!(!dir.0.join("hosts.toml").exists());
    }

    /// A plugin of an export file (unsigned), asking for `rights`; the other device granted
    /// `granted`.
    fn plugin_import(name: &str, rights: &[&str], granted: &[Right]) -> PluginImport {
        let manifest = fixtures::manifest(name, rights, &[]);
        PluginImport {
            name: name.into(),
            archive: fixtures::unsigned(&manifest, fixtures::WASM),
            version: "1.0.0".into(),
            signed: false,
            granted: granted.iter().copied().collect(),
            hosts: BTreeSet::new(),
            reads: BTreeSet::new(),
            hash: plugin_hash(&manifest, fixtures::WASM),
        }
    }

    /// An app whose import of `file` (with these plugins) is done.
    fn imported_plugins(app: &mut App, file: &Path, plugins: Vec<PluginImport>) {
        app.transfer.page.loaded = Some(Ok(Arc::new(Loaded {
            imported: imported(),
            current: current(),
            source: files::shown(file),
            path: file.to_owned(),
        })));
        app.transfer.page.importing = true;
        let applied = Applied {
            settings: None,
            hosts: None,
            selections: None,
            themes: false,
            plugins,
            areas: vec![Area::Plugins],
            // Only plugins: nothing to back up.
            backup: None,
            config_copy: None,
            notices: Vec::new(),
            vpn: None,
        };
        let _ = app.update(Message::Transfer(Msg::Imported(Arc::new(Ok(applied)))));
    }

    /// An import that removes VPN profiles: the app takes the new list and says that the keys
    /// of the profiles that are gone leave the keyring (`vpn_app.rs` tests the removal).
    #[test]
    fn an_import_that_removes_vpn_profiles_says_their_keys_go() {
        let mut app = app();
        let profile = |name: &str| crate::vpn::Profile {
            name: name.to_owned(),
            ..crate::vpn::file::tests::sample()
        };
        app.vpn.profiles = vec![profile("office"), profile("lab"), profile("home")];
        app.transfer.page.importing = true;
        let applied = Applied {
            settings: None,
            hosts: None,
            selections: None,
            themes: false,
            plugins: Vec::new(),
            areas: vec![Area::Vpn],
            backup: None,
            config_copy: None,
            notices: Vec::new(),
            vpn: Some(vec![profile("office")]),
        };
        let _ = app.update(Message::Transfer(Msg::Imported(Arc::new(Ok(applied)))));
        assert_eq!(app.vpn.profiles, [profile("office")]);
        let lines = app.transfer.page.imported.clone().unwrap_or_default();
        assert!(
            lines.iter().any(|line| line
                == "The keys of 2 VPN profiles that are no longer there are removed from the keyring."),
            "{lines:?}"
        );
    }

    /// The background work of the review, as the task runs it (the module is not compiled).
    fn reviewed(app: &mut App, plugin: &PluginImport, file: &Path) {
        let data = app.plugins.data_dir.clone().expect("a data folder");
        let review = install::inspect_bytes(&plugin.archive, file, &data);
        assert!(review.is_ok(), "{review:?}");
        answer(app, review);
    }

    /// The answer of the review started last.
    fn answer(app: &mut App, review: Result<install::Review, String>) {
        let generation = app.plugins.review_generation;
        let _ = app.update(Message::Plugin(plugin_app::Msg::Reviewed(
            generation,
            Arc::new(review),
        )));
    }

    fn plugin_page(app: &App) -> &settings_plugins::State {
        &app.settings_dialog.as_ref().expect("the dialog").plugins
    }

    fn rights(list: &[Right]) -> BTreeSet<Right> {
        list.iter().copied().collect()
    }

    #[test]
    fn imported_plugins_are_reviewed_one_after_another() {
        let dir = TempDir::new();
        let data = dir.0.join("plugins");
        let file = dir.0.join("other.patina-export");
        let mut app = app();
        app.plugins.data_dir = Some(data.clone());
        // Putting aside a review that is not of an import changes nothing here.
        let _ = app.plugin_request(settings_plugins::Request::CancelReview);
        assert!(app.transfer.reviewing.is_none());
        let alpha = plugin_import(
            "alpha",
            &["palette", "hosts", "screen.read"],
            &[Right::Palette, Right::ScreenRead],
        );
        let beta = plugin_import("beta", &["snippets", "status"], &[Right::Snippets]);
        imported_plugins(&mut app, &file, vec![alpha.clone(), beta.clone()]);
        // Nothing was backed up: the summary names no file to go back with.
        let lines = app.transfer.page.imported.clone().expect("the summary");
        assert_eq!(
            lines[0],
            fill(
                tr("Imported: {areas}."),
                &[("areas", Area::Plugins.label())]
            )
        );
        assert!(
            !lines.iter().any(|line| line.contains("before-import-")),
            "{lines:?}"
        );
        // The settings show the Plugins page; the first plugin is read for its review.
        let dialog = app.settings_dialog.as_ref().expect("the dialog");
        assert_eq!(dialog.category, settings_ui::Category::Plugins);
        assert!(app.plugins.inspecting && plugin_page(&app).data.inspecting);
        assert_eq!(app.transfer.reviewing.as_deref(), Some("alpha"));
        assert_eq!(app.transfer.plugin_queue.len(), 1);
        assert!(app.transfer.page.loaded.is_none());
        reviewed(&mut app, &alpha, &file);
        // The review is the one confirmation: what the other device granted is ticked.
        assert_eq!(
            app.plugin_review_defaults(),
            rights(&[Right::Palette, Right::ScreenRead])
        );
        let info = plugin_page(&app).data.review.clone().expect("the review");
        let from = info.imported.clone().expect("from the import");
        assert_eq!(from.waiting, 1);
        // The page names what the other device allowed, reading the screen included.
        assert_eq!(from.granted, rights(&[Right::Palette, Right::ScreenRead]));
        assert!(info.source.contains("other.patina-export"), "{info:?}");
        assert_eq!(
            *plugin_page(&app).review_rights(),
            rights(&[Right::Palette, Right::ScreenRead])
        );
        let _ = settings_plugins::view(plugin_page(&app), &app.settings);
        // Put aside: the next plugin is read.
        let _ = app.update(Message::Settings(UiMessage::Plugins(
            PluginMsg::ReviewCancel,
        )));
        assert!(app.plugins.review.is_none() && app.plugins.inspecting);
        assert_eq!(app.transfer.reviewing.as_deref(), Some("beta"));
        assert!(app.transfer.plugin_queue.is_empty());
        reviewed(&mut app, &beta, &file);
        assert_eq!(app.plugin_review_defaults(), rights(&[Right::Snippets]));
        assert_eq!(
            app.plugin_snapshot()
                .review
                .and_then(|info| info.imported)
                .map(|from| from.waiting),
            Some(0)
        );
        // It is installed as imported.
        assert_eq!(
            app.plugins.review.as_ref().map(|review| &review.origin),
            Some(&install::Origin::Import)
        );
        // Unsigned: nothing is installed before the box is ticked and "Install" pressed.
        assert!(!plugin_page(&app).may_install());
        let _ = app.update(Message::Settings(UiMessage::Plugins(
            PluginMsg::ReviewInstall,
        )));
        assert!(app.plugins.review.is_some());
        let _ = app.update(Message::Settings(UiMessage::Plugins(
            PluginMsg::ReviewTrust(true),
        )));
        let _ = app.update(Message::Settings(UiMessage::Plugins(
            PluginMsg::ReviewInstall,
        )));
        assert!(app.plugins.review.is_none());
        // Installing is still running: the queue waits for it.
        assert_eq!(app.transfer.reviewing.as_deref(), Some("beta"));
        assert!(install::list(&data).0.is_empty());
        let _ = app.update(Message::Plugin(plugin_app::Msg::Changed(Arc::new(Ok(
            "beta".into(),
        )))));
        assert!(app.transfer.reviewing.is_none() && app.plugins.imported.is_none());
        assert!(!app.plugins.inspecting);
    }

    #[test]
    fn servers_and_channels_of_an_imported_plugin_are_ticked_as_approved_there() {
        let dir = TempDir::new();
        let file = dir.0.join("other.patina-export");
        let mut app = app();
        app.plugins.data_dir = Some(dir.0.join("plugins"));
        let manifest = "api = 2\nname = \"both\"\nversion = \"1.0.0\"\nauthor = \"Test\"\n\
                        description = \"Both.\"\nrights = [\"network\", \"channel.read\", \"status\"]\n\
                        reads = [\"feed.alarms\", \"other.data\"]\n\n\
                        [network]\nhosts = [\"alarms.example.com\", \"other.example\"]\n";
        let plugin = PluginImport {
            name: "both".into(),
            archive: fixtures::unsigned(manifest, fixtures::WASM),
            version: "1.0.0".into(),
            signed: false,
            granted: rights(&[Right::Network, Right::ChannelRead, Right::Status]),
            hosts: ["alarms.example.com".to_owned()].into(),
            reads: ["feed.alarms".to_owned()].into(),
            hash: plugin_hash(manifest, fixtures::WASM),
        };
        imported_plugins(&mut app, &file, vec![plugin.clone()]);
        reviewed(&mut app, &plugin, &file);
        // Of the servers and channels, those approved there are ticked.
        assert_eq!(
            app.plugin_review_default_hosts(),
            ["alarms.example.com".to_owned()].into()
        );
        assert_eq!(
            app.plugin_review_default_reads(),
            ["feed.alarms".to_owned()].into()
        );
        let info = plugin_page(&app).data.review.clone().expect("the review");
        let from = info.imported.clone().expect("from the import");
        assert_eq!(from.hosts, plugin.hosts);
        assert_eq!(from.reads, plugin.reads);
        assert_eq!(
            settings_plugins::approved_there(&info.hosts, &from.hosts, "{names}").as_deref(),
            Some("alarms.example.com")
        );
        let _ = settings_plugins::view(plugin_page(&app), &app.settings);
        // A plugin file opened instead has no suggestions.
        app.plugins.imported = None;
        assert_eq!(app.plugin_review_default_reads().len(), 2);
    }

    #[test]
    fn an_imported_plugin_that_cannot_be_read_or_installed_is_reported() {
        let dir = TempDir::new();
        let file = dir.0.join("other.patina-export");
        let mut app = app();
        app.plugins.data_dir = Some(dir.0.join("plugins"));
        let plugins = vec![
            plugin_import("alpha", &["palette"], &[]),
            plugin_import("beta", &["palette"], &[]),
            plugin_import("gamma", &["palette"], &[]),
        ];
        imported_plugins(&mut app, &file, plugins.clone());
        answer(&mut app, Err("broken module".into()));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.contains("alpha") && notice.contains("broken module")));
        assert_eq!(app.transfer.reviewing.as_deref(), Some("beta"));
        // Nothing the other device granted: nothing is on, not even the harmless right.
        reviewed(&mut app, &plugins[1], &file);
        assert!(app.plugin_review_defaults().is_empty());
        let _ = app.plugin_install(
            rights(&[Right::Palette]),
            BTreeSet::new(),
            BTreeSet::new(),
            true,
        );
        let _ = app.update(Message::Plugin(plugin_app::Msg::Changed(Arc::new(Err(
            "disk full".into(),
        )))));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.contains("beta") && notice.contains("disk full")));
        assert_eq!(app.transfer.reviewing.as_deref(), Some("gamma"));
    }

    #[test]
    fn a_plugin_file_opened_meanwhile_takes_the_place_of_the_imported_plugin() {
        let dir = TempDir::new();
        let file = dir.0.join("other.patina-export");
        let mut app = app();
        app.plugins.data_dir = Some(dir.0.join("plugins"));
        let plugins = vec![
            plugin_import("alpha", &["palette"], &[]),
            plugin_import("beta", &["palette"], &[]),
        ];
        imported_plugins(&mut app, &file, plugins.clone());
        reviewed(&mut app, &plugins[0], &file);
        assert!(app.plugins.imported.is_some());
        // A plugin file opened now replaces the review of the imported plugin.
        let _ = app.plugin_request(settings_plugins::Request::Inspect(
            dir.0.join("mine.patina-plugin"),
        ));
        assert!(app.plugins.inspecting && app.plugins.imported.is_none());
        // Its error is not reported as the imported plugin's; the next imported plugin follows,
        // and a notice says that the imported one was left out.
        answer(&mut app, Err("not a plugin file".into()));
        assert!(!app
            .notices
            .iter()
            .any(|notice| notice.contains("not a plugin file")));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.contains("alpha") && notice.contains("left out")));
        assert_eq!(app.transfer.reviewing.as_deref(), Some("beta"));
        assert!(app.plugins.inspecting && app.plugins.imported.is_some());
    }

    #[test]
    fn the_answer_of_a_replaced_review_is_dropped() {
        let dir = TempDir::new();
        let file = dir.0.join("other.patina-export");
        let mut app = app();
        let data = dir.0.join("plugins");
        app.plugins.data_dir = Some(data.clone());
        let alpha = plugin_import("alpha", &["palette", "hosts"], &[Right::Palette]);
        imported_plugins(&mut app, &file, vec![alpha.clone()]);
        let first = app.plugins.review_generation;
        assert!(app.plugins.inspecting && app.plugins.imported.is_some());
        // While the imported plugin is still read, a plugin file is opened.
        let _ = app.plugin_request(settings_plugins::Request::Inspect(
            dir.0.join("mine.patina-plugin"),
        ));
        assert_ne!(app.plugins.review_generation, first);
        // The imported plugin's answer comes first: it is not shown as a plain review.
        let review = install::inspect_bytes(&alpha.archive, &file, &data);
        assert!(review.is_ok(), "{review:?}");
        let _ = app.update(Message::Plugin(plugin_app::Msg::Reviewed(
            first,
            Arc::new(review),
        )));
        assert!(app.plugins.review.is_none() && app.plugins.inspecting);
        assert_eq!(app.transfer.reviewing.as_deref(), Some("alpha"));
        // The plugin file's answer decides; once it is put aside, the import goes on (nothing
        // waits any more) and says that alpha was left out.
        let mine = plugin_import("mine", &["palette"], &[]);
        let review =
            install::inspect_bytes(&mine.archive, &dir.0.join("mine.patina-plugin"), &data);
        answer(&mut app, review);
        let shown = app
            .plugins
            .review
            .as_ref()
            .expect("the plugin file's review");
        assert_eq!(shown.manifest.name, "mine");
        assert!(app.plugins.imported.is_none());
        let _ = app.plugin_request(settings_plugins::Request::CancelReview);
        assert!(app.transfer.reviewing.is_none());
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.contains("alpha") && notice.contains("left out")));
    }

    #[test]
    fn a_second_import_waits_behind_the_review_of_the_first() {
        let dir = TempDir::new();
        let first = dir.0.join("first.patina-export");
        let second = dir.0.join("second.patina-export");
        let mut app = app();
        app.plugins.data_dir = Some(dir.0.join("plugins"));
        let alpha = plugin_import("alpha", &["palette"], &[]);
        let beta = plugin_import("beta", &["palette"], &[]);
        let gamma = plugin_import("gamma", &["palette"], &[]);
        imported_plugins(&mut app, &first, vec![alpha.clone(), beta.clone()]);
        reviewed(&mut app, &alpha, &first);
        // A second file is imported while alpha's review is open: the review stays, and the
        // new plugin waits behind beta.
        imported_plugins(&mut app, &second, vec![gamma.clone()]);
        assert_eq!(app.transfer.reviewing.as_deref(), Some("alpha"));
        let shown = app.plugins.review.as_ref().expect("alpha's review");
        assert_eq!(shown.manifest.name, "alpha");
        assert_eq!(app.transfer.plugin_queue.len(), 2);
        assert_eq!(
            app.plugins.imported.as_ref().map(|from| from.waiting),
            Some(2)
        );
        assert!(!app.notices.iter().any(|notice| notice.contains("left out")));
        // Put aside: beta follows, then gamma, each from its own file.
        let _ = app.plugin_request(settings_plugins::Request::CancelReview);
        assert_eq!(app.transfer.reviewing.as_deref(), Some("beta"));
        assert_eq!(app.transfer.plugin_queue[0].1, second);
        reviewed(&mut app, &beta, &first);
        let _ = app.plugin_request(settings_plugins::Request::CancelReview);
        assert_eq!(app.transfer.reviewing.as_deref(), Some("gamma"));
        assert!(app.transfer.plugin_queue.is_empty());
        reviewed(&mut app, &gamma, &second);
        let _ = app.plugin_request(settings_plugins::Request::CancelReview);
        assert!(app.transfer.reviewing.is_none());
    }

    #[test]
    fn without_a_plugins_folder_no_plugin_is_reviewed() {
        let dir = TempDir::new();
        let mut app = app();
        app.plugins.data_dir = None;
        let file = dir.0.join("other.patina-export");
        imported_plugins(
            &mut app,
            &file,
            vec![plugin_import("alpha", &["palette"], &[])],
        );
        assert!(app.transfer.reviewing.is_none() && app.transfer.plugin_queue.is_empty());
        assert!(!app.plugins.inspecting);
        assert!(app.settings_dialog.is_none());
        assert!(app.transfer.page.imported.is_some());
    }

    #[test]
    fn a_dropped_export_file_opens_the_page_and_is_read() {
        let mut app = app();
        let _ = app.update(Message::Transfer(Msg::Dropped("/x/notes.txt".into())));
        assert!(app.settings_dialog.is_none());
        let _ = app.update(Message::Transfer(Msg::Dropped(
            "/x/backup.patina-export".into(),
        )));
        let dialog = app.settings_dialog.as_ref().expect("the dialog opens");
        assert_eq!(dialog.category, settings_ui::Category::Transfer);
        assert_eq!(dialog.transfer.import_path, "/x/backup.patina-export");
        assert!(app.transfer.page.loading);
    }
}
