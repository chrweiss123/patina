// SPDX-License-Identifier: GPL-3.0-or-later
//! Export and import of the settings in the application (see `transfer/`): the "Export &
//! Import" settings page asks (`settings_transfer::Request`), the files are read and written on
//! a background thread, and the page shows the result.
//!
//! An import first saves what it is about to change as an export file in Patina's state folder
//! (the newest five are kept), then merges against the state as it is at that moment. The color
//! scheme files and `hosts.toml` are written by the background task; the settings, snippets and
//! layouts come back to the application and take the way of every settings change
//! (`Message::SettingsChanged`: limits, protected saves, applying).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;

use crate::i18n::{fill, tr};
use crate::settings_transfer::{Exported, Request, Snapshot};
use crate::transfer::files::{self, Applied, Loaded};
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
    /// A file was dropped on the window.
    Dropped(PathBuf),
}

/// What the application knows of the export and import.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// An export is being written.
    pub(crate) exporting: bool,
    /// The last export, or why it failed.
    pub(crate) exported: Option<Result<Exported, String>>,
    /// An export file is being read.
    pub(crate) loading: bool,
    /// The file read for the import, or why it cannot be used.
    pub(crate) loaded: Option<Result<Arc<Loaded>, String>>,
    /// An import is running.
    pub(crate) importing: bool,
    /// What the last import did, or why it was stopped.
    pub(crate) imported: Option<Vec<String>>,
    /// `hosts.toml` (`None` in tests).
    pub(crate) hosts: Option<PathBuf>,
    /// Where the backups before an import go (`None` in tests: no import).
    pub(crate) backups: Option<PathBuf>,
}

impl State {
    /// The real files.
    pub(crate) fn new() -> Self {
        Self {
            hosts: hosts::lists::default_path(),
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
                self.transfer.exporting = false;
                self.transfer.exported = Some((*result).clone());
                Task::none()
            }
            Msg::Loaded(result) => {
                self.transfer.loading = false;
                self.transfer.loaded = Some(result);
                Task::none()
            }
            Msg::Imported(result) => self.transfer_imported(&result),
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
                if !self.transfer.importing {
                    self.transfer.loaded = None;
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
            themes: self.themes_dir.clone(),
            data: self.plugins.data_dir.clone(),
        }
    }

    fn transfer_export(&mut self, areas: BTreeSet<Area>, path: PathBuf) -> Task<Message> {
        if self.transfer.exporting || areas.is_empty() {
            return Task::none();
        }
        self.transfer.exporting = true;
        self.transfer.exported = None;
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
        if self.transfer.loading || self.transfer.importing {
            return Task::none();
        }
        self.transfer.loading = true;
        self.transfer.loaded = None;
        self.transfer.imported = None;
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
        let Some(Ok(loaded)) = &self.transfer.loaded else {
            return Task::none();
        };
        if self.transfer.importing || choices.is_empty() {
            return Task::none();
        }
        let loaded = Arc::clone(loaded);
        self.transfer.importing = true;
        self.transfer.imported = None;
        // The settings as they are now, not as they were when the file was loaded.
        let sources = self.transfer_sources();
        let backups = self.transfer.backups.clone();
        Task::perform(
            updater::blocking(move || {
                files::apply(
                    &loaded.imported,
                    &choices,
                    &sources,
                    backups.as_deref(),
                    crate::clock::now_secs(),
                )
            }),
            |result| {
                Message::Transfer(Msg::Imported(Arc::new(
                    result.and_then(std::convert::identity),
                )))
            },
        )
    }

    /// An import is done: the application takes over what it changed.
    fn transfer_imported(&mut self, result: &Result<Applied, String>) -> Task<Message> {
        self.transfer.importing = false;
        let applied = match result {
            Ok(applied) => applied,
            Err(error) => {
                log::warn!("import stopped: {error}");
                self.transfer.imported = Some(vec![error.clone()]);
                return Task::none();
            }
        };
        log::info!(
            "settings imported ({} areas, {} notices)",
            applied.areas.len(),
            applied.notices.len()
        );
        self.transfer.loaded = None;
        // A color scheme the settings name may be new.
        if applied.themes {
            self.reload_themes();
        }
        let mut task = Task::none();
        if let Some(settings) = &applied.settings {
            task = self.update_message(Message::settings_changed(settings.clone()));
            if let Some(dialog) = &mut self.settings_dialog {
                dialog.settings_reloaded(&self.settings);
            }
        }
        if let Some(file) = &applied.hosts {
            self.set_host_notes(&hosts::lists::Notes::new(&file.notes));
        }
        if !applied.plugins.is_empty() {
            log::info!(
                "import: {} plugins wait for the install review",
                applied.plugins.len()
            );
        }
        let summary = fill(
            tr("Imported: {areas}. The previous state was saved as {path}; import that file with “Replace” to go back."),
            &[
                ("areas", &area_names(&applied.areas)),
                ("path", &files::shown(&applied.backup)),
            ],
        );
        let mut lines = vec![summary.clone()];
        lines.extend(applied.notices.iter().cloned());
        self.add_notice(summary);
        for notice in &applied.notices {
            self.add_notice(notice.clone());
        }
        self.transfer.imported = Some(lines);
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
        let state = &self.transfer;
        dialog.transfer.set_data(Snapshot {
            exporting: state.exporting,
            exported: state.exported.clone(),
            loading: state.loading,
            loaded: state.loaded.clone(),
            importing: state.importing,
            imported: state.imported.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::settings_transfer::{self, Msg as PageMsg};
    use crate::settings_ui::Message as UiMessage;
    use crate::test_dir::TempDir;

    fn app() -> App {
        App::with_shell(Some(crate::test_env::shell())).0
    }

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
        assert!(app.transfer.exporting);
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
        assert!(!app.transfer.exporting);
        assert!(matches!(
            &page(&app).data.exported,
            Some(Ok(done)) if done.path.contains("mine.patina-export")
        ));
        assert!(page(&app).may_export());
        assert!(file.exists() && !dir.0.join("other.patina-export").exists());
        let read = crate::transfer::bundle::read(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(read.meta.areas.len(), Area::ALL.len());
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
            themes: None,
            data: None,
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
        fs::write(
            dir.join("other-hosts.toml"),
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
        assert!(app.transfer.loading);
        // The background work, as the task runs it.
        let loaded = files::load(&file, &app.transfer_sources()).map(Arc::new);
        let _ = app.update(Message::Transfer(Msg::Loaded(loaded)));
        assert!(!app.transfer.loading);
        let previews = &page(&app).previews;
        assert_eq!(previews.len(), 2);
        assert!(previews.iter().all(|preview| preview.problem.is_none()));
        assert!(page(&app).may_import());
        send(&mut app, PageMsg::Mode(Area::Snippets, Mode::Replace));
        send(&mut app, PageMsg::Import);
        assert!(app.transfer.importing);
        let Some(Ok(loaded)) = app.transfer.loaded.clone() else {
            panic!("loaded");
        };
        let applied = files::apply(
            &loaded.imported,
            &page(&app).import_choices(),
            &app.transfer_sources(),
            app.transfer.backups.as_deref(),
            1_766_500_000,
        );
        let backup = applied.as_ref().unwrap().backup.clone();
        let _ = app.update(Message::Transfer(Msg::Imported(Arc::new(applied))));
        assert!(!app.transfer.importing && app.transfer.loaded.is_none());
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
        let hosts = hosts::lists::load_file(&dir.0.join("hosts.toml")).unwrap();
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
            .imported
            .as_ref()
            .is_some_and(|lines| lines.len() == 1));
        assert!(!dir.0.join("hosts.toml").exists());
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
        assert!(app.transfer.loading);
    }
}
