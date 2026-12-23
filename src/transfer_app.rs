// SPDX-License-Identifier: GPL-3.0-or-later
//! Export and import of the settings in the application (see `transfer/`): the "Export &
//! Import" settings page asks (`settings_transfer::Request`), the files are gathered and written
//! on a background thread, and the page shows the result.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Task;

use crate::settings_transfer::{Exported, Request, Snapshot};
use crate::transfer::{files, Area};
use crate::{hosts, settings_ui, updater};
use crate::{App, Message};

#[derive(Clone)]
pub(crate) enum Msg {
    /// An export was written (where, and what was left out), or why not.
    Exported(Arc<Result<Exported, String>>),
}

/// What the application knows of the export and import.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// An export is being written.
    pub(crate) exporting: bool,
    /// The last export, or why it failed.
    pub(crate) exported: Option<Result<Exported, String>>,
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

impl App {
    pub(crate) fn transfer_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Exported(result) => {
                if let Err(error) = &*result {
                    log::warn!("export failed: {error}");
                }
                self.transfer.exporting = false;
                self.transfer.exported = Some((*result).clone());
            }
        }
        self.transfer_page_refresh();
        Task::none()
    }

    /// Does what the "Export & Import" settings page asks for.
    pub(crate) fn transfer_request(&mut self, request: Request) -> Task<Message> {
        let task = match request {
            Request::Export { areas, path } => self.transfer_export(areas, path),
        };
        self.transfer_page_refresh();
        task
    }

    /// Where the areas of this device are: the settings as they are applied, the files next to
    /// the config file, the data folder of the plugins.
    pub(crate) fn transfer_sources(&self) -> files::Sources {
        files::Sources {
            settings: self.settings.clone(),
            hosts: hosts::lists::default_path(),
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

    /// What the Export & Import page shows, if the settings dialog is open on it.
    pub(crate) fn transfer_page_refresh(&mut self) {
        let Some(dialog) = &mut self.settings_dialog else {
            return;
        };
        if dialog.category != settings_ui::Category::Transfer {
            return;
        }
        dialog.transfer.set_data(Snapshot {
            exporting: self.transfer.exporting,
            exported: self.transfer.exported.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_transfer;
    use crate::settings_ui::Message as UiMessage;
    use crate::test_dir::TempDir;

    fn app() -> App {
        App::with_shell(Some(crate::test_env::shell())).0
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
        let _ = app.update(Message::Settings(UiMessage::Transfer(
            settings_transfer::Msg::ExportPath(path.display().to_string()),
        )));
        let _ = app.update(Message::Settings(UiMessage::Transfer(
            settings_transfer::Msg::Export,
        )));
        assert!(app.transfer.exporting);
        let page = &app.settings_dialog.as_ref().unwrap().transfer;
        assert!(page.data.exporting && !page.may_export());
        // A second export waits for the first.
        let _ = app.transfer_request(Request::Export {
            areas: Area::ALL.into_iter().collect(),
            path: dir.0.join("other.patina-export"),
        });
        // The background work, as the task runs it.
        let file = dir.0.join("mine.patina-export");
        let result = export(
            &app.settings_dialog
                .as_ref()
                .unwrap()
                .transfer
                .export_areas(),
            &app.transfer_sources(),
            &file,
        );
        assert!(result.is_ok(), "{result:?}");
        let _ = app.update(Message::Transfer(Msg::Exported(Arc::new(result))));
        assert!(!app.transfer.exporting);
        let page = &app.settings_dialog.as_ref().unwrap().transfer;
        assert!(
            matches!(&page.data.exported, Some(Ok(done)) if done.path.contains("mine.patina-export"))
        );
        assert!(page.may_export());
        assert!(file.exists() && !dir.0.join("other.patina-export").exists());
        let read = crate::transfer::bundle::read(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(read.meta.areas.len(), Area::ALL.len());
        // A failure shows on the page.
        let _ = app.update(Message::Transfer(Msg::Exported(Arc::new(Err(
            "no room".into()
        )))));
        let page = &app.settings_dialog.as_ref().unwrap().transfer;
        assert_eq!(page.data.exported, Some(Err("no room".into())));
    }
}
