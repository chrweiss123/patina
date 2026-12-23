// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Export & Import" page of the settings dialog: the areas to export and the file to write
//! them to.
//!
//! The page never touches the export file itself. It shows a [`Snapshot`] the application keeps
//! up to date (`transfer_app.rs`), and what the user decides leaves as a [`Request`] through
//! `settings_ui::Outcome::Transfer`. The areas are the entries of `transfer::AREAS`: a new area
//! gets its row here by itself.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use iced::widget::{column, row, text_input};
use iced::{Alignment, Element, Length};

use crate::focus::{self, Spec};
use crate::hosts::lists;
use crate::i18n::{fill, tr};
use crate::overlay;
use crate::settings_pages::{error_hint, muted, page, section, setting, switch_with};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};
use crate::transfer::bundle::EXTENSION;
use crate::transfer::{files, Area};

/// The id of the export path field.
pub const EXPORT_FIELD: &str = "transfer-export-path";

/// What the user wants done; the application does it (`App::transfer_request`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Write these areas to a new export file at `path` (absolute, with its ending).
    Export {
        areas: BTreeSet<Area>,
        path: PathBuf,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// The switch of an area to export.
    ExportArea(Area, bool),
    /// Text typed into the export path field.
    ExportPath(String),
    /// "Export" (or Enter in the path field).
    Export,
}

/// A finished export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exported {
    /// The file (shown).
    pub path: String,
    /// What was left out (translated).
    pub notices: Vec<String>,
}

/// What the page shows, filled in by the application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// An export is being written.
    pub exporting: bool,
    /// The last export, or why it failed.
    pub exported: Option<Result<Exported, String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Areas switched off for the export (all are on at first).
    pub export_off: BTreeSet<Area>,
    /// The text of the export path field.
    pub export_path: String,
    /// Why "Export" did nothing (no usable path).
    pub path_error: Option<String>,
    /// Host lists marked "Only on this device" (read when the page opens).
    pub device_only: usize,
    pub data: Snapshot,
}

impl State {
    /// The page is shown: the suggested file name if nothing is typed, and how many host lists
    /// stay on this device (`hosts_file`: `hosts.toml`, `None` in tests).
    pub fn open(&mut self, hosts_file: Option<&Path>) {
        if self.export_path.trim().is_empty() {
            self.export_path = files::suggested_path(crate::clock::now_secs());
        }
        self.path_error = None;
        self.device_only = hosts_file
            .and_then(|path| lists::load_file(path).ok())
            .map_or(0, |file| {
                file.lists.iter().filter(|list| list.device_only).count()
            });
    }

    /// The application's view of the export changed.
    pub fn set_data(&mut self, data: Snapshot) {
        self.data = data;
    }

    /// The areas switched on for the export, in their order.
    pub fn export_areas(&self) -> BTreeSet<Area> {
        Area::ALL
            .into_iter()
            .filter(|area| !self.export_off.contains(area))
            .collect()
    }

    /// Whether "Export" may be pressed.
    pub fn may_export(&self) -> bool {
        !self.data.exporting && !self.export_areas().is_empty()
    }

    /// Handles a page message; returns what the application has to do, if anything.
    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::ExportArea(area, on) => {
                if on {
                    self.export_off.remove(&area);
                } else {
                    self.export_off.insert(area);
                }
                None
            }
            Msg::ExportPath(text) => {
                self.export_path = text;
                self.path_error = None;
                None
            }
            Msg::Export => {
                if !self.may_export() {
                    return None;
                }
                let home = std::env::var_os("HOME").map(PathBuf::from);
                match files::export_path(&self.export_path, home.as_deref()) {
                    Ok(path) => {
                        self.path_error = None;
                        // The field shows the file that is written (with its ending).
                        let typed = self.export_path.trim();
                        if Path::new(typed).extension() != path.extension() {
                            self.export_path = format!("{typed}.{EXTENSION}");
                        }
                        Some(Request::Export {
                            areas: self.export_areas(),
                            path,
                        })
                    }
                    Err(error) => {
                        self.path_error = Some(error);
                        None
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn msg(msg: Msg) -> Message {
    Message::Transfer(msg)
}

/// Line height of a text input as a multiple of its font size (iced's default).
const INPUT_LINE_HEIGHT: f32 = 1.3;

/// Vertical padding of a path field, so that it is exactly as high as the button next to it.
fn path_field_padding_y() -> f32 {
    ((dim::control_height() - dim::font_ui() * INPUT_LINE_HEIGHT) / 2.0).max(0.0)
}

/// A path field with its button, as on the Plugins page.
fn path_row<'a>(
    id: &'static str,
    value: &str,
    on_input: impl Fn(String) -> Msg + 'a,
    submit: Option<Msg>,
    label: &str,
) -> Element<'a, Message> {
    let mut input = text_input("~/patina-export.patina-export", value)
        .id(id)
        .on_input(move |text| msg(on_input(text)))
        .size(dim::font_ui())
        .padding([path_field_padding_y(), dim::space_l()])
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button_large()));
    if let Some(submit) = submit.clone() {
        input = input.on_submit(msg(submit));
    }
    let input = focus::control(input, Spec::text(id.into()), dim::radius_button_large());
    let on_press = submit.map(msg);
    let button = focus::control(
        overlay::action(label.to_owned(), ButtonKind::Primary, on_press.clone()),
        Spec::press(on_press),
        dim::radius_button_large(),
    );
    row![input, button]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into()
}

pub fn view(state: &State) -> Element<'_, Message> {
    page(vec![export_section(state)])
}

fn export_section(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = Area::ALL
        .into_iter()
        .map(|area| {
            let hint = (area == Area::Hosts && state.device_only > 0).then(|| {
                fill(
                    tr("{count} lists marked “Only on this device” are left out."),
                    &[("count", &state.device_only.to_string())],
                )
            });
            setting(
                area.label().to_owned(),
                hint,
                switch_with(!state.export_off.contains(&area), move |on| {
                    msg(Msg::ExportArea(area, on))
                }),
            )
        })
        .collect();
    let mut file: Vec<Element<'_, Message>> = vec![muted(
        tr("Never exported: the session, histories, secrets, host lists marked “Only on this device” and settings of this device (font size, interface size, blur, log level, recording folder, dropdown screen, meter hardware, profile environment variables).")
            .to_owned(),
    )];
    let (label, submit) = if state.data.exporting {
        (tr("Exporting…"), None)
    } else {
        (tr("Export"), state.may_export().then_some(Msg::Export))
    };
    file.push(path_row(
        EXPORT_FIELD,
        &state.export_path,
        Msg::ExportPath,
        submit,
        label,
    ));
    match (&state.path_error, &state.data.exported) {
        (Some(error), _) | (None, Some(Err(error))) => file.push(error_hint(error.clone())),
        (None, Some(Ok(exported))) => {
            file.push(muted(fill(
                tr("Exported to {path}."),
                &[("path", &exported.path)],
            )));
            for notice in &exported.notices {
                file.push(muted(notice.clone()));
            }
        }
        (None, None) => {}
    }
    rows.push(column(file).spacing(dim::space_m()).into());
    section(Some(tr("Export")), rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    #[test]
    fn areas_and_path() {
        let mut state = State::default();
        state.open(None);
        assert!(state.export_path.starts_with("~/patina-export-"));
        assert_eq!(state.export_areas().len(), Area::ALL.len());
        assert_eq!(state.update(Msg::ExportArea(Area::Plugins, false)), None);
        assert!(!state.export_areas().contains(&Area::Plugins));
        // A relative path is refused with a reason.
        state.update(Msg::ExportPath("backup".into()));
        assert_eq!(state.update(Msg::Export), None);
        assert!(state.path_error.is_some());
        state.update(Msg::ExportPath("/tmp/backup".into()));
        assert!(state.path_error.is_none());
        let Some(Request::Export { areas, path }) = state.update(Msg::Export) else {
            panic!("an export");
        };
        assert_eq!(path, PathBuf::from("/tmp/backup.patina-export"));
        assert_eq!(state.export_path, "/tmp/backup.patina-export");
        assert_eq!(areas.len(), Area::ALL.len() - 1);
        // Nothing chosen, or an export running: no export.
        state.data.exporting = true;
        assert_eq!(state.update(Msg::Export), None);
        state.data.exporting = false;
        for area in Area::ALL {
            state.update(Msg::ExportArea(area, false));
        }
        assert!(!state.may_export());
        assert_eq!(state.update(Msg::Export), None);
    }

    #[test]
    fn device_only_lists_are_counted() {
        let dir = TempDir::new();
        let path = dir.0.join("hosts.toml");
        std::fs::write(
            &path,
            "[[list]]\nname = \"a\"\nhosts = [\"h\"]\n\n[[list]]\nname = \"b\"\ndevice_only = true\nhosts = [\"p\"]\n",
        )
        .unwrap();
        let mut state = State::default();
        state.open(Some(&path));
        assert_eq!(state.device_only, 1);
        state.open(Some(&dir.0.join("missing.toml")));
        assert_eq!(state.device_only, 0);
    }

    #[test]
    fn the_page_builds_in_every_state() {
        let mut state = State::default();
        state.open(None);
        state.device_only = 2;
        let _ = view(&state);
        state.data.exporting = true;
        let _ = view(&state);
        state.data = Snapshot {
            exporting: false,
            exported: Some(Ok(Exported {
                path: "/tmp/a.patina-export".into(),
                notices: vec!["left out".into()],
            })),
        };
        let _ = view(&state);
        state.data.exported = Some(Err("failed".into()));
        let _ = view(&state);
    }

    #[test]
    fn every_text_is_translated() {
        use crate::i18n::tests::{has_german, join_call_lines};
        for source in [
            include_str!("settings_transfer.rs"),
            include_str!("transfer_app.rs"),
            include_str!("transfer/files.rs"),
        ] {
            let source = join_call_lines(source);
            for part in source.split("tr(\"").skip(1) {
                let key = &part[..part.find('"').expect("closing quote")];
                assert!(has_german(key), "missing German text: {key}");
            }
        }
    }
}
