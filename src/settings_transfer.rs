// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Export & Import" page of the settings dialog: the areas to export and the file to write
//! them to; an export file to import, with a preview of what each area would change, merged or
//! replaced.
//!
//! The page never touches files. It shows a [`Snapshot`] the application keeps up to date
//! (`transfer_app.rs`), and what the user decides leaves as a [`Request`] through
//! `settings_ui::Outcome::Transfer`. The preview is computed here (pure, see
//! `transfer::preview`) whenever a mode changes. The areas are the entries of `transfer::AREAS`:
//! a new area gets its rows here by itself.

use crate::present_view::text;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::widget::{column, row};
use iced::{Alignment, Element, Length};

use crate::hosts::lists;
use crate::i18n::{count_text, fill, tr};
use crate::overlay;
use crate::settings_pages::{
    button_of, error_hint, field_button, muted, page, path_row, section, setting, switch_with,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind, PillKind};
use crate::transfer::bundle::EXTENSION;
use crate::transfer::files::{self, Loaded};
use crate::transfer::preview::{self, AreaPreview, ChangeKind};
use crate::transfer::{Area, Mode};

/// The id of the export path field.
pub const EXPORT_FIELD: &str = "transfer-export-path";
/// The id of the import path field.
pub const IMPORT_FIELD: &str = "transfer-import-path";

/// What the user wants done; the application does it (`App::transfer_request`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Write these areas to a new export file at `path` (absolute, with its ending).
    Export {
        areas: BTreeSet<Area>,
        path: PathBuf,
    },
    /// Read this export file for the import.
    Load(PathBuf),
    /// Import these areas of the loaded file, each as chosen.
    Import(BTreeMap<Area, Mode>),
    /// Forget the loaded file.
    Cancel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// The switch of an area to export.
    ExportArea(Area, bool),
    /// Text typed into the export path field.
    ExportPath(String),
    /// "Export" (or Enter in the path field).
    Export,
    /// Text typed into the import path field.
    ImportPath(String),
    /// "Load" (or Enter in the import path field).
    Load,
    /// The switch of an area of the loaded file.
    ImportArea(Area, bool),
    /// "Merge" or "Replace" for an area.
    Mode(Area, Mode),
    /// "Show changes" / "Hide changes" of an area.
    Details(Area),
    Import,
    Cancel,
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
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// An export is being written.
    pub exporting: bool,
    /// The last export, or why it failed.
    pub exported: Option<Result<Exported, String>>,
    /// An export file is being read.
    pub loading: bool,
    /// The file read for the import, or why it cannot be used.
    pub loaded: Option<Result<Arc<Loaded>, String>>,
    /// An import is running.
    pub importing: bool,
    /// What the last import did (translated lines), or why it was stopped.
    pub imported: Option<Vec<String>>,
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
    /// The text of the import path field.
    pub import_path: String,
    /// Why "Load" did nothing (no usable path).
    pub import_error: Option<String>,
    /// Areas of the loaded file switched off for the import.
    pub import_off: BTreeSet<Area>,
    /// How each area is imported (`Merge` if not chosen).
    pub modes: BTreeMap<Area, Mode>,
    /// Areas whose changes are listed.
    pub details: BTreeSet<Area>,
    /// The preview of the loaded file with the chosen modes.
    pub previews: Vec<AreaPreview>,
    pub data: Snapshot,
}

/// The same loaded file (or none, or the same error). A file whose state of this device was read
/// again (an import found it changed) is still the same file.
fn same_file(
    a: &Option<Result<Arc<Loaded>, String>>,
    b: &Option<Result<Arc<Loaded>, String>>,
) -> bool {
    match (a, b) {
        (Some(Ok(a)), Some(Ok(b))) => {
            Arc::ptr_eq(a, b) || (a.path == b.path && a.imported == b.imported)
        }
        (Some(Err(a)), Some(Err(b))) => a == b,
        (None, None) => true,
        _ => false,
    }
}

impl State {
    /// The page is shown: the suggested file name if nothing is typed, and how many host lists
    /// stay on this device (`hosts_file`: `hosts.toml`, `None` in tests).
    pub fn open(&mut self, hosts_file: Option<&Path>) {
        if self.export_path.trim().is_empty() {
            self.export_path = files::suggested_path(crate::clock::now_secs());
        }
        self.path_error = None;
        self.import_error = None;
        self.device_only = hosts_file
            .and_then(|path| lists::load_file(path).ok())
            .map_or(0, |file| {
                file.lists.iter().filter(|list| list.device_only).count()
            });
    }

    /// A file dropped on the window goes into the import path field.
    pub fn set_import_path(&mut self, path: &Path) {
        self.import_path = path.display().to_string();
        self.import_error = None;
    }

    /// The application's view of the export and import changed. Another loaded file starts
    /// with every area on, merged. The same file with the state of this device read again keeps
    /// the choices; its preview is made again.
    pub fn set_data(&mut self, data: Snapshot) {
        let other = !same_file(&self.data.loaded, &data.loaded);
        let read_again = match (&self.data.loaded, &data.loaded) {
            (Some(Ok(a)), Some(Ok(b))) => !Arc::ptr_eq(a, b) && a.current != b.current,
            _ => false,
        };
        self.data = data;
        if other {
            self.import_off.clear();
            self.modes.clear();
            self.details.clear();
        }
        if other || read_again {
            self.refresh_preview();
        }
    }

    /// The loaded file, if it can be imported.
    pub fn loaded(&self) -> Option<&Loaded> {
        match &self.data.loaded {
            Some(Ok(loaded)) => Some(loaded),
            _ => None,
        }
    }

    fn refresh_preview(&mut self) {
        self.previews = match self.loaded() {
            Some(loaded) => preview::preview(&loaded.imported, &loaded.current, &self.modes),
            None => Vec::new(),
        };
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

    /// The areas of the loaded file to import, with their mode: those switched on that can be
    /// imported.
    pub fn import_choices(&self) -> BTreeMap<Area, Mode> {
        self.previews
            .iter()
            .filter(|preview| preview.problem.is_none() && !self.import_off.contains(&preview.area))
            .map(|preview| (preview.area, preview.area.mode_in(&self.modes)))
            .collect()
    }

    /// Whether "Import" may be pressed.
    pub fn may_import(&self) -> bool {
        !self.data.importing
            && !self.data.loading
            && self.loaded().is_some()
            && !self.import_choices().is_empty()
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
            Msg::ImportPath(text) => {
                self.import_path = text;
                self.import_error = None;
                None
            }
            Msg::Load => {
                if self.data.loading || self.data.importing {
                    return None;
                }
                let home = std::env::var_os("HOME").map(PathBuf::from);
                match crate::profiles::typed_path(&self.import_path, home.as_deref()) {
                    Some(path) => {
                        self.import_error = None;
                        Some(Request::Load(path))
                    }
                    None => {
                        self.import_error =
                            Some(tr("Enter a full path (or one starting with ~/).").to_owned());
                        None
                    }
                }
            }
            Msg::ImportArea(area, on) => {
                if on {
                    self.import_off.remove(&area);
                } else {
                    self.import_off.insert(area);
                }
                None
            }
            Msg::Mode(area, mode) => {
                if area.replace_allowed()
                    && self.modes.get(&area).copied().unwrap_or_default() != mode
                {
                    self.modes.insert(area, mode);
                    // Only this area's preview changes.
                    if let Some(loaded) = self.loaded() {
                        let fresh =
                            preview::area_preview(&loaded.imported, &loaded.current, area, mode);
                        if let Some(slot) = self.previews.iter_mut().find(|p| p.area == area) {
                            *slot = fresh;
                        }
                    }
                }
                None
            }
            Msg::Details(area) => {
                if !self.details.remove(&area) {
                    self.details.insert(area);
                }
                None
            }
            Msg::Import => self
                .may_import()
                .then(|| Request::Import(self.import_choices())),
            Msg::Cancel => Some(Request::Cancel),
        }
    }
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn msg(msg: Msg) -> Message {
    Message::Transfer(msg)
}

/// The placeholder of both path fields.
const PATH_PLACEHOLDER: &str = "~/patina-export.patina-export";

/// A path field with its button; Enter does what the button does (`submit`; `None`: off).
fn file_row<'a>(
    id: &'static str,
    value: &str,
    on_input: impl Fn(String) -> Msg + 'a,
    submit: Option<Msg>,
    label: &str,
    kind: ButtonKind,
) -> Element<'a, Message> {
    let submit = submit.map(msg);
    path_row(
        id,
        PATH_PLACEHOLDER,
        value,
        move |text| msg(on_input(text)),
        submit.clone(),
        field_button(label, kind, submit),
    )
}

pub fn view(state: &State) -> Element<'_, Message> {
    page(vec![export_section(state), import_section(state)])
}

/// The Export page's hint below "Host lists & notes".
fn device_only_hint(count: usize) -> String {
    count_text(
        count,
        "1 list marked “Only on this device” is left out.",
        "{count} lists marked “Only on this device” are left out.",
    )
}

fn export_section(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = Area::ALL
        .into_iter()
        .map(|area| {
            let hint = (area == Area::Hosts && state.device_only > 0)
                .then(|| device_only_hint(state.device_only));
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
        tr("Never exported: the session, histories, secrets, host lists marked “Only on this device” and settings of this device (font size, interface size, blur, software rendering, log level, recording folder, dropdown screen, meter hardware, VPN names, profile environment variables).")
            .to_owned(),
    )];
    let (label, submit) = if state.data.exporting {
        (tr("Exporting…"), None)
    } else {
        (tr("Export"), state.may_export().then_some(Msg::Export))
    };
    file.push(file_row(
        EXPORT_FIELD,
        &state.export_path,
        Msg::ExportPath,
        submit,
        label,
        ButtonKind::Primary,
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

/// "2025-12-23 14:05" in local time.
fn local_time(unix: u64) -> String {
    let (year, month, day, hour, minute, _) =
        crate::clock::civil_at(unix, crate::clock::local_offset(unix));
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

fn import_section(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    let (label, submit) = if state.data.loading {
        (tr("Checking…"), None)
    } else {
        (tr("Load"), (!state.data.importing).then_some(Msg::Load))
    };
    let mut file: Vec<Element<'_, Message>> = vec![file_row(
        IMPORT_FIELD,
        &state.import_path,
        Msg::ImportPath,
        submit,
        label,
        ButtonKind::Secondary,
    )];
    file.push(muted(
        tr("Or drop a .patina-export file on the window (X11 only). Nothing changes before you import.")
            .to_owned(),
    ));
    match (&state.import_error, &state.data.loaded) {
        (Some(error), _) | (None, Some(Err(error))) => file.push(error_hint(error.clone())),
        _ => {}
    }
    if let Some(lines) = &state.data.imported {
        for line in lines {
            file.push(muted(line.clone()));
        }
    }
    rows.push(column(file).spacing(dim::space_m()).into());
    if let Some(loaded) = state.loaded() {
        let meta = &loaded.imported.meta;
        rows.push(muted(fill(
            tr("{file}: from Patina {version}, exported {date}"),
            &[
                ("file", &loaded.source),
                ("version", &meta.patina),
                ("date", &local_time(meta.created)),
            ],
        )));
        for preview in &state.previews {
            rows.push(area_rows(state, preview));
        }
        let import = if state.data.importing {
            button_of(tr("Importing…"), ButtonKind::Primary, None)
        } else {
            button_of(
                tr("Import"),
                ButtonKind::Primary,
                state.may_import().then_some(msg(Msg::Import)),
            )
        };
        let cancel = button_of(
            tr("Cancel"),
            ButtonKind::Secondary,
            (!state.data.importing).then_some(msg(Msg::Cancel)),
        );
        rows.push(
            row![import, cancel]
                .spacing(dim::space_m())
                .align_y(Alignment::Center)
                .into(),
        );
    }
    section(Some(tr("Import")), rows)
}

/// One area of the loaded file: its switch and mode, the summary, the notices and (shown on
/// request) the changes.
fn area_rows<'a>(state: &'a State, preview: &'a AreaPreview) -> Element<'a, Message> {
    let area = preview.area;
    let Some(problem) = &preview.problem else {
        let on = !state.import_off.contains(&area);
        let mut controls: Vec<Element<'a, Message>> = Vec::new();
        // Visible without "Show changes": how many changes are worth a second look.
        if preview.sensitive > 0 {
            let label = fill(
                tr("{count} to check"),
                &[("count", &preview.sensitive.to_string())],
            );
            controls.push(overlay::pill(&label, PillKind::Live));
        }
        if area.replace_allowed() {
            let mode = state.modes.get(&area).copied().unwrap_or_default();
            for (value, label) in [(Mode::Merge, tr("Merge")), (Mode::Replace, tr("Replace"))] {
                let kind = if value == mode {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                };
                controls.push(button_of(label, kind, Some(msg(Msg::Mode(area, value)))));
            }
        }
        controls.push(switch_with(on, move |on| msg(Msg::ImportArea(area, on))));
        let mut lines: Vec<Element<'a, Message>> = vec![setting(
            area.label().to_owned(),
            Some(preview.summary()),
            row(controls)
                .spacing(dim::space_s())
                .align_y(Alignment::Center)
                .into(),
        )];
        for notice in &preview.notices {
            lines.push(muted(notice.clone()));
        }
        if !preview.changes.is_empty() {
            let shown = state.details.contains(&area);
            let label = if shown {
                tr("Hide changes")
            } else {
                tr("Show changes")
            };
            lines.push(button_of(
                label,
                ButtonKind::Ghost,
                Some(msg(Msg::Details(area))),
            ));
            if shown {
                lines.push(changes(preview));
            }
        }
        return column(lines).spacing(dim::space_s()).into();
    };
    column![
        setting(
            area.label().to_owned(),
            None,
            overlay::pill(tr("Unusable"), PillKind::Neutral)
        ),
        error_hint(fill(
            tr("Cannot be imported: {reason}"),
            &[("reason", problem)],
        )),
    ]
    .spacing(dim::space_s())
    .into()
}

/// The listed changes of an area, one per line.
fn changes(preview: &AreaPreview) -> Element<'_, Message> {
    let mut lines: Vec<Element<'_, Message>> = preview
        .changes
        .iter()
        .map(|change| {
            let mark = match change.kind {
                ChangeKind::Added => "+",
                ChangeKind::Changed => "~",
                ChangeKind::Removed => "−",
            };
            let line = match &change.detail {
                Some(detail) => format!("{mark} {}: {detail}", change.label),
                None => format!("{mark} {}", change.label),
            };
            let mut parts: Vec<Element<'_, Message>> = vec![text(line)
                .size(dim::font_small())
                .width(Length::Fill)
                .into()];
            if change.sensitive {
                parts.push(overlay::pill(tr("Check"), PillKind::Live));
            }
            row(parts)
                .spacing(dim::space_s())
                .align_y(Alignment::Center)
                .into()
        })
        .collect();
    if preview.more > 0 {
        lines.push(muted(fill(
            tr("and {count} more"),
            &[("count", &preview.more.to_string())],
        )));
    }
    column(lines).spacing(dim::space_xxs()).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use crate::transfer::merge::tests::{current, imported};

    #[test]
    fn singular_texts_for_one() {
        assert_eq!(
            device_only_hint(1),
            "1 list marked “Only on this device” is left out."
        );
        assert_eq!(
            device_only_hint(2),
            "2 lists marked “Only on this device” are left out."
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = device_only_hint(1);
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(
            german,
            "1 als „Nur auf diesem Gerät“ markierte Liste wird ausgelassen."
        );
    }

    fn loaded() -> Arc<Loaded> {
        Arc::new(Loaded {
            imported: imported(),
            current: current(),
            source: "/tmp/a.patina-export".into(),
            path: "/tmp/a.patina-export".into(),
        })
    }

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
    fn a_loaded_file_is_previewed_and_imported_as_chosen() {
        let mut state = State::default();
        // A path is needed to load.
        assert_eq!(state.update(Msg::Load), None);
        assert!(state.import_error.is_some());
        state.update(Msg::ImportPath("/tmp/a.patina-export".into()));
        assert_eq!(
            state.update(Msg::Load),
            Some(Request::Load("/tmp/a.patina-export".into()))
        );
        assert!(!state.may_import());
        state.set_data(Snapshot {
            loaded: Some(Ok(loaded())),
            ..Snapshot::default()
        });
        assert_eq!(state.previews.len(), Area::ALL.len());
        let all = state.import_choices();
        assert_eq!(all.len(), Area::ALL.len());
        assert!(all.values().all(|mode| *mode == Mode::Merge));
        // Replace changes the preview of that area only; Plugins have no Replace.
        let before = state.previews.clone();
        state.update(Msg::Mode(Area::Snippets, Mode::Replace));
        state.update(Msg::Mode(Area::Plugins, Mode::Replace));
        let index = |area| Area::ALL.iter().position(|known| *known == area).unwrap();
        assert_ne!(
            state.previews[index(Area::Snippets)],
            before[index(Area::Snippets)]
        );
        assert_eq!(
            state.previews[index(Area::Hosts)],
            before[index(Area::Hosts)]
        );
        state.update(Msg::ImportArea(Area::Hosts, false));
        let Some(Request::Import(choices)) = state.update(Msg::Import) else {
            panic!("an import");
        };
        assert_eq!(choices.get(&Area::Snippets), Some(&Mode::Replace));
        assert_eq!(choices.get(&Area::Plugins), Some(&Mode::Merge));
        assert!(!choices.contains_key(&Area::Hosts));
        // The same file again keeps the choices; another one starts fresh.
        let same = state.data.clone();
        state.set_data(same);
        assert_eq!(state.modes.get(&Area::Snippets), Some(&Mode::Replace));
        // The same file with the state of this device read again (an import found it changed)
        // keeps the choices too; the preview is made from that state.
        let shown = state.previews.clone();
        let mut read_again = (*loaded()).clone();
        read_again.current.settings.snippets.list.clear();
        state.set_data(Snapshot {
            loaded: Some(Ok(Arc::new(read_again.clone()))),
            ..Snapshot::default()
        });
        assert_eq!(state.modes.get(&Area::Snippets), Some(&Mode::Replace));
        assert!(state.import_off.contains(&Area::Hosts));
        assert_ne!(state.previews, shown);
        assert_eq!(
            state.previews,
            preview::preview(&read_again.imported, &read_again.current, &state.modes)
        );
        let mut another = (*loaded()).clone();
        another.path = "/tmp/b.patina-export".into();
        state.set_data(Snapshot {
            loaded: Some(Ok(Arc::new(another))),
            ..Snapshot::default()
        });
        assert!(state.modes.is_empty() && state.import_off.is_empty());
        // An area with a problem is not imported.
        let mut broken = (*loaded()).clone();
        broken
            .imported
            .problems
            .insert(Area::Hosts, "broken".into());
        state.set_data(Snapshot {
            loaded: Some(Ok(Arc::new(broken))),
            ..Snapshot::default()
        });
        assert!(!state.import_choices().contains_key(&Area::Hosts));
        // Nothing while an import runs.
        state.data.importing = true;
        assert_eq!(state.update(Msg::Import), None);
        assert_eq!(state.update(Msg::Load), None);
        assert_eq!(state.update(Msg::Cancel), Some(Request::Cancel));
    }

    #[test]
    fn the_page_builds_in_every_state() {
        let mut state = State::default();
        state.open(None);
        state.device_only = 2;
        let _ = view(&state);
        state.data.exporting = true;
        state.data.loading = true;
        let _ = view(&state);
        state.data = Snapshot {
            exported: Some(Ok(Exported {
                path: "/tmp/a.patina-export".into(),
                notices: vec!["left out".into()],
            })),
            loaded: Some(Err("not an export".into())),
            ..Snapshot::default()
        };
        let _ = view(&state);
        state.data.exported = Some(Err("failed".into()));
        let mut broken = (*loaded()).clone();
        broken
            .imported
            .problems
            .insert(Area::Hosts, "broken".into());
        state.set_data(Snapshot {
            loaded: Some(Ok(Arc::new(broken))),
            imported: Some(vec!["done".into()]),
            ..Snapshot::default()
        });
        for area in Area::ALL {
            state.update(Msg::Details(area));
        }
        let _ = view(&state);
        state.data.importing = true;
        let _ = view(&state);
    }

    #[test]
    fn every_text_is_translated() {
        use crate::i18n::tests::assert_translated;
        for source in [
            include_str!("settings_transfer.rs"),
            include_str!("transfer_app.rs"),
            include_str!("transfer/files.rs"),
        ] {
            assert_translated(source);
        }
    }
}
