// SPDX-License-Identifier: GPL-3.0-or-later
//! Export and import of the settings in the application (see `transfer/`): the "Export &
//! Import" settings page asks (`settings_transfer::Request`), the files are read and written on
//! a background thread, and the page shows the result.
//!
//! An import first checks that it still does what the preview showed (if the state of this
//! device changed since the file was loaded, it stops and the preview is made again), saves
//! what it is about to change as an export file in Patina's state folder (the newest five are
//! kept), then merges against the state as it is at that moment. The color
//! scheme files and the inventory are written by the background task; the settings, snippets and
//! layouts come back to the application and take the way of every settings change
//! (`Message::SettingsChanged`: limits, protected saves, applying).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;

use crate::i18n::{count_text, fill, tr};
use crate::settings_transfer::{Exported, Request, Snapshot};
use crate::transfer::files::{self, Applied, Loaded};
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
    /// `inventory.json` (`None` in tests).
    pub(crate) hosts: Option<PathBuf>,
    /// Where the backups before an import go (`None` in tests: no import).
    pub(crate) backups: Option<PathBuf>,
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
    /// the config file.
    pub(crate) fn transfer_sources(&self) -> files::Sources {
        files::Sources {
            settings: self.settings.clone(),
            hosts: self.transfer.hosts.clone(),
            selections: self.selections.path.clone(),
            themes: self.themes_dir.path.clone(),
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
        self.transfer.page.loaded = None;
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
        // Nothing chosen: nothing was backed up, there is no state to go back to.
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
        task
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
    use crate::settings_transfer::{self, Msg as PageMsg};
    use crate::settings_ui::Message as UiMessage;
    use crate::test_dir::TempDir;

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
