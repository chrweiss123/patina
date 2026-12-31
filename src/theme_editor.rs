// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Theme" page of the settings: edit a custom color scheme on top of the design tokens,
//! with a live preview, contrast warnings, and save, duplicate, delete, import and export of the
//! theme files (`themes/*.toml`, see `themefile.rs`; the file format is unchanged).
//!
//! * [`Draft`] is a theme file read leniently and written back: the nine colours of the editor
//!   are set or unset, every other line the file had is kept.
//! * [`State`] is the page: the list, the draft, typed text, the files in the themes folder. It
//!   writes only below that folder (atomic, mode 600) and to the export path the user typed.
//! * While a draft is open its colours are the active tokens of the whole interface
//!   ([`State::preview_look`], set by the app when it draws), so the preview is the real blocks.
//!   The tokens keep every text readable whatever is typed; the warnings say what was pulled.
//!
//! Import is strict: the file must parse without a single problem (a low contrast only warns),
//! is at most 32 KB, a regular file and no link; what is saved is rewritten from the parsed
//! values, so nothing else of the file survives.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use iced::widget::{column, container, row, space};
use iced::{Alignment, Color, Element, Length};

use crate::config::{self, Line, Value};
use crate::focus::{self, Spec};
use crate::i18n::{fill, tr};
use crate::present_view::text_input;
use crate::schemes::{self, contrast_ratio, CustomDef, Scheme};
use crate::settings_ui::Message;
use crate::themefile::{self, Kind as Problem};
use crate::ui::{self, Hue, Kind, Severity};

/// The colours the editor offers: the key in the file and its English label.
pub const KEYS: [(&str, &str); 9] = [
    ("window", "Window"),
    ("card", "Card"),
    ("text", "Text"),
    ("line", "Border"),
    ("accent", "Accent"),
    ("success", "Success"),
    ("warning", "Warning"),
    ("danger", "Danger"),
    ("info", "Info"),
];

/// The longest name of a theme (the file format's own limit).
const MAX_NAME: usize = 40;

// ---------------------------------------------------------------------------
// The draft
// ---------------------------------------------------------------------------

/// A theme file as the editor holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub name: String,
    pub light: bool,
    /// The built-in scheme it starts from (`extends`).
    pub extends: Option<String>,
    colors: Vec<(String, Value)>,
    terminal: Vec<(String, Value)>,
}

impl Draft {
    /// A new theme that starts as `base`.
    pub fn from_base(base: Scheme, name: &str) -> Self {
        Self {
            name: name.to_owned(),
            light: base.light(),
            extends: Some(base.id().to_owned()),
            colors: Vec::new(),
            terminal: Vec::new(),
        }
    }

    /// Reads a theme file's text; lines the editor does not offer stay as they are. `None`: no name.
    pub fn from_text(text: &str) -> Option<Self> {
        let mut draft = Self {
            name: String::new(),
            light: false,
            extends: None,
            colors: Vec::new(),
            terminal: Vec::new(),
        };
        let mut table = String::new();
        let mut named = false;
        let mut light_set = false;
        config::each_line(text, |_, line, _| match line {
            Some(Line::Table(name)) => table = name,
            Some(Line::Pair(key, value)) => match (table.as_str(), key.as_str(), value) {
                ("", "name", Value::Str(name)) => {
                    draft.name = name;
                    named = true;
                }
                ("", "light", Value::Bool(light)) => {
                    draft.light = light;
                    light_set = true;
                }
                ("", "extends", Value::Str(id)) => draft.extends = Some(id),
                ("colors", _, value) => draft.colors.push((key, value)),
                ("terminal", _, value) => draft.terminal.push((key, value)),
                _ => {}
            },
            _ => {}
        });
        if !light_set {
            draft.light = draft
                .extends
                .as_deref()
                .and_then(|id| schemes::BUILT_IN.iter().find(|s| s.id() == id))
                .is_some_and(|s| s.light());
        }
        named.then_some(draft)
    }

    /// The file's text.
    pub fn to_toml(&self) -> String {
        let q = |text: &str| config::value_text(&Value::Str(text.to_owned()));
        let mut out = format!("name = {}\nlight = {}\n", q(&self.name), self.light);
        if let Some(base) = &self.extends {
            out.push_str(&format!("extends = {}\n", q(base)));
        }
        for (table, pairs) in [("colors", &self.colors), ("terminal", &self.terminal)] {
            if !pairs.is_empty() {
                out.push_str(&format!("\n[{table}]\n"));
                for (key, value) in pairs {
                    out.push_str(&format!("{key} = {}\n", config::value_text(value)));
                }
            }
        }
        out
    }

    /// Sets a colour to `#rrggbb`.
    pub fn set(&mut self, key: &str, rgb: [u8; 3]) {
        let value = Value::Str(crate::accent::hex(rgb));
        match self.colors.iter_mut().find(|(k, _)| k == key) {
            Some(pair) => pair.1 = value,
            None => self.colors.push((key.to_owned(), value)),
        }
    }

    /// Back to what the base scheme has.
    pub fn unset(&mut self, key: &str) {
        self.colors.retain(|(k, _)| k != key);
    }

    pub fn is_set(&self, key: &str) -> bool {
        self.colors.iter().any(|(k, _)| k == key)
    }

    /// What the file makes of the draft, if it parses.
    pub fn def(&self) -> Option<CustomDef> {
        themefile::parse("draft", &self.to_toml()).def
    }
}

/// `#rrggbb` (and `#rrggbbaa`: the alpha is dropped) as bytes.
fn rgb_of(text: &str) -> Option<[u8; 3]> {
    let color = themefile::parse_hex(text)?;
    let b = |v: f32| (v * 255.0).round() as u8;
    Some([b(color.r), b(color.g), b(color.b)])
}

fn to_rgb(c: Color) -> [u8; 3] {
    let b = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    [b(c.r), b(c.g), b(c.b)]
}

/// The colour of `key` in `def` as written (a translucent one over the card, as it is drawn).
pub fn raw_color(def: &CustomDef, key: &str) -> Color {
    let core = crate::tokens_iced::for_mode(crate::tokens_iced::mode_of(def.light));
    let k = &core.color;
    let rgb = |c: patina_tokens::Rgba| crate::tokens_iced::color(c);
    let t = &def.tokens;
    let s = &def.semantic;
    let card = crate::theme::over(t.card, crate::theme::over(t.window, Color::BLACK));
    let flat = |c: Color| crate::theme::over(c, card);
    match key {
        "window" => crate::theme::over(t.window, Color::BLACK),
        "card" => card,
        "text" => flat(t.text),
        "line" => flat(t.line),
        "accent" => flat(t.verdigris),
        "success" => flat(s.success.unwrap_or_else(|| rgb(k.success))),
        "warning" => flat(s.warning.unwrap_or_else(|| rgb(k.yellow))),
        "danger" => flat(s.danger.unwrap_or(t.live_text)),
        _ => flat(s.info.unwrap_or(t.info_text)),
    }
}

/// A pair whose chosen colours do not reach the ratio, and what the tokens show instead.
#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub what: &'static str,
    pub ratio: f32,
    pub needs: f32,
    pub shown: [u8; 3],
}

/// The pairs of the draft that fall short of WCAG AA as chosen. The interface shows the
/// adjusted colour (`shown`), so nothing becomes unreadable; the warning says what changed.
pub fn warnings(def: &CustomDef) -> Vec<Warning> {
    let window = raw_color(def, "window");
    let card = raw_color(def, "card");
    let grounds = [card, window];
    let mut out = Vec::new();
    let mut check = |what: &'static str, fg: Color, ground: Color, needs: f32| {
        let ratio = contrast_ratio(fg, ground);
        if ratio < needs {
            out.push(Warning {
                what,
                ratio,
                needs,
                shown: to_rgb(ui::tokens::readable(fg, &grounds, needs)),
            });
        }
    };
    let text = raw_color(def, "text");
    check("Text on the window", text, window, ui::tokens::AA_TEXT);
    check("Text on cards", text, card, ui::tokens::AA_TEXT);
    check(
        "Accent on cards",
        raw_color(def, "accent"),
        card,
        ui::tokens::AA_UI,
    );
    for (what, key) in [
        ("Success on cards", "success"),
        ("Warning on cards", "warning"),
        ("Danger on cards", "danger"),
        ("Info on cards", "info"),
    ] {
        check(what, raw_color(def, key), card, ui::tokens::AA_TEXT);
    }
    out
}

/// The tokens of the draft for the preview; the user's accent setting is not applied (the
/// draft's own accent is what is edited).
pub fn look_of(def: &CustomDef) -> ui::Look {
    ui::resolve_def(
        &def.tokens,
        def.light,
        def.semantic,
        None,
        ui::reduce_motion(),
    )
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// A file stem from a name: lower-case letters and digits, other runs become one `-`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    let out: String = out.chars().take(MAX_NAME - 3).collect();
    if out.is_empty() {
        "theme".to_owned()
    } else {
        out
    }
}

/// `stem`, or `stem-2`, `stem-3`... until `taken` does not have it.
fn free_stem(stem: &str, taken: &[String]) -> String {
    let has = |s: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(s));
    if !has(stem) {
        return stem.to_owned();
    }
    (2..)
        .map(|n| format!("{stem}-{n}"))
        .find(|s| !has(s))
        .unwrap_or_else(|| stem.to_owned())
}

/// The stems of all `.toml` files in `dir`, loaded or not.
fn file_stems(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            name.strip_suffix(".toml").map(str::to_owned)
        })
        .collect()
}

/// `name`, or `name (2)`, `name (3)`... that no scheme has (any case).
fn free_name(name: &str, taken: &[String]) -> String {
    let has = |s: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(s));
    if !has(name) {
        return name.to_owned();
    }
    (2..)
        .map(|n| format!("{name} ({n})"))
        .find(|s| !has(s))
        .unwrap_or_else(|| name.to_owned())
}

/// The names of all schemes (built in and custom), for a free name.
fn scheme_names() -> Vec<String> {
    schemes::all().iter().map(|s| s.name().to_owned()).collect()
}

/// The stems of the custom schemes that are loaded.
fn custom_stems() -> Vec<String> {
    schemes::custom()
        .iter()
        .filter_map(|s| s.id().strip_prefix(schemes::CUSTOM_PREFIX))
        .map(str::to_owned)
        .collect()
}

/// A usable name: trimmed, 1 to 40 characters, nothing that hides or reorders text.
fn clean_name(name: &str) -> Option<String> {
    let name = name.trim();
    let count = name.chars().count();
    ((1..=MAX_NAME).contains(&count) && !name.chars().any(crate::cleantext::is_hidden))
        .then(|| name.to_owned())
}

/// Why a file cannot be imported (translated), or the draft and the text to store.
fn import_text(text: &str) -> Result<Draft, String> {
    let draft = Draft::from_text(text).ok_or_else(|| Problem::MissingName.reason())?;
    let parsed = themefile::parse("import", text);
    // A low contrast only warns (the tokens pull the colours); anything else is refused.
    let problems: Vec<&Problem> = parsed
        .problems
        .iter()
        .filter(|p| !matches!(p, Problem::LowContrast(_)))
        .collect();
    if let Some(first) = problems.first() {
        return Err(fill(
            tr("The file is not a valid theme: it {reason}."),
            &[("reason", &first.reason())],
        ));
    }
    if parsed.def.is_none() {
        return Err(tr("The file is not a valid theme.").to_owned());
    }
    Ok(draft)
}

/// The text of a theme file in `dir`, within the size limit, no link.
fn read_file(path: &Path) -> Result<String, String> {
    themefile::read_theme(path)
        .map_err(|kind| fill(tr("The file {reason}."), &[("reason", &kind.reason())]))
}

fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    config::write_atomic_as(path, true, |file| file.write_all(text.as_bytes()))
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// Start a new theme from this built-in scheme.
    New(&'static str),
    Edit(String),
    Duplicate(String),
    /// Ask, then really delete.
    Delete(String),
    ConfirmDelete(String),
    CancelDelete,
    /// Make the theme the color scheme.
    Use(String),
    Name(String),
    Light(bool),
    /// Text typed into a color field.
    Color(&'static str, String),
    ResetColor(&'static str),
    Save,
    CloseEditor,
    ImportPath(String),
    Import,
    ExportPath(String),
    Export(String),
    /// A control of the preview (does nothing).
    Noop,
}

/// What the app has to do after a change of the files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read the themes folder now; make `select` (a file stem) the color scheme.
    Reload { select: Option<String> },
}

#[derive(Debug, Default)]
pub struct State {
    /// The themes folder (`None`: no config folder, nothing can be saved).
    pub dir: Option<PathBuf>,
    draft: Option<Draft>,
    /// The file of the draft (`None`: a new theme).
    editing: Option<String>,
    /// What was typed into the color fields and is no color (yet).
    typed: BTreeMap<&'static str, String>,
    confirm_delete: Option<String>,
    status: Option<(Severity, String)>,
    import_path: String,
    export_path: String,
}

impl State {
    pub fn open(&mut self, dir: Option<PathBuf>) {
        self.dir = dir;
        self.status = None;
        self.confirm_delete = None;
    }

    #[cfg(test)]
    pub fn draft(&self) -> Option<&Draft> {
        self.draft.as_ref()
    }

    /// The tokens of the open draft; the app uses them for the interface while the page is shown.
    pub fn preview_look(&self) -> Option<ui::Look> {
        self.draft.as_ref()?.def().as_ref().map(look_of)
    }

    fn path_of(&self, stem: &str) -> Option<PathBuf> {
        themefile::stem_ok(stem)
            .then(|| {
                self.dir
                    .as_ref()
                    .map(|dir| dir.join(format!("{stem}.toml")))
            })
            .flatten()
    }

    fn fail(&mut self, text: String) {
        self.status = Some((Severity::Error, text));
    }

    fn done(&mut self, text: String) {
        self.status = Some((Severity::Success, text));
    }

    fn load(&self, stem: &str) -> Result<Draft, String> {
        let path = self
            .path_of(stem)
            .ok_or_else(|| tr("There is no folder for color schemes.").to_owned())?;
        let text = read_file(&path)?;
        Draft::from_text(&text).ok_or_else(|| Problem::MissingName.reason())
    }

    /// Writes `draft` as a new file or over `stem`; the stem it was written to.
    fn store(&mut self, draft: &Draft, stem: Option<&str>) -> Result<String, String> {
        let name = clean_name(&draft.name)
            .ok_or_else(|| tr("The name must have 1 to 40 characters.").to_owned())?;
        let dir = self
            .dir
            .clone()
            .ok_or_else(|| tr("There is no folder for color schemes.").to_owned())?;
        let stems = custom_stems();
        // The name must be free (the loader refuses a duplicate): not another theme's, not a built-in's.
        let own = stem.and_then(|s| schemes::find(&format!("{}{s}", schemes::CUSTOM_PREFIX)));
        let clash = schemes::all()
            .iter()
            .any(|s| Some(*s) != own && s.name().eq_ignore_ascii_case(&name));
        if clash {
            return Err(tr("Another color scheme already has this name.").to_owned());
        }
        let stem = match stem {
            Some(stem) => stem.to_owned(),
            None => {
                if stems.len() >= themefile::MAX_THEMES {
                    return Err(fill(
                        tr("There can be at most {limit} color schemes of your own."),
                        &[("limit", &themefile::MAX_THEMES.to_string())],
                    ));
                }
                // Also the files that did not load (broken, a duplicate name): a new theme
                // never replaces a file of the user's.
                let mut taken = stems;
                taken.extend(file_stems(&dir));
                free_stem(&slug(&name), &taken)
            }
        };
        let mut draft = draft.clone();
        draft.name = name;
        let text = draft.to_toml();
        let parsed = themefile::parse(&stem, &text);
        if parsed.def.is_none() {
            return Err(tr("The theme could not be saved.").to_owned());
        }
        write_file(&dir.join(format!("{stem}.toml")), &text).map_err(|err| {
            log::warn!("theme could not be written: {:?}", err.kind());
            tr("The theme could not be saved.").to_owned()
        })?;
        Ok(stem)
    }

    pub fn update(&mut self, msg: Msg, applied: &str) -> Option<Request> {
        match msg {
            Msg::Noop => {}
            Msg::New(base) => {
                if let Some(base) = schemes::BUILT_IN.iter().find(|s| s.id() == base) {
                    let name = free_name(tr("My theme"), &scheme_names());
                    self.draft = Some(Draft::from_base(*base, &name));
                    self.editing = None;
                    self.typed.clear();
                    self.status = None;
                }
            }
            Msg::Edit(stem) => match self.load(&stem) {
                Ok(draft) => {
                    self.draft = Some(draft);
                    self.editing = Some(stem);
                    self.typed.clear();
                    self.status = None;
                }
                Err(why) => self.fail(why),
            },
            Msg::Duplicate(stem) => match self.load(&stem) {
                Ok(mut draft) => {
                    draft.name = free_name(&draft.name, &scheme_names());
                    match self.store(&draft, None) {
                        Ok(_) => {
                            self.done(fill(
                                tr("Duplicated as “{name}”."),
                                &[("name", &draft.name)],
                            ));
                            return Some(Request::Reload { select: None });
                        }
                        Err(why) => self.fail(why),
                    }
                }
                Err(why) => self.fail(why),
            },
            Msg::Delete(stem) => self.confirm_delete = Some(stem),
            Msg::CancelDelete => self.confirm_delete = None,
            Msg::ConfirmDelete(stem) => {
                self.confirm_delete = None;
                let path = self.path_of(&stem)?;
                match std::fs::remove_file(&path) {
                    Ok(()) => {
                        if self.editing.as_deref() == Some(stem.as_str()) {
                            self.draft = None;
                            self.editing = None;
                        }
                        self.done(tr("Deleted.").to_owned());
                        return Some(Request::Reload { select: None });
                    }
                    Err(err) => {
                        log::warn!("theme could not be deleted: {:?}", err.kind());
                        self.fail(tr("The theme could not be deleted.").to_owned());
                    }
                }
            }
            Msg::Use(stem) => {
                return Some(Request::Reload { select: Some(stem) });
            }
            Msg::Name(name) => {
                if let Some(draft) = &mut self.draft {
                    draft.name = name.chars().take(MAX_NAME).collect();
                }
            }
            Msg::Light(light) => {
                if let Some(draft) = &mut self.draft {
                    draft.light = light;
                }
            }
            Msg::Color(key, text) => {
                if let Some(draft) = &mut self.draft {
                    match rgb_of(&text) {
                        Some(rgb) if text.trim().len() == 7 => {
                            draft.set(key, rgb);
                            self.typed.remove(key);
                        }
                        _ => {
                            self.typed.insert(key, text);
                        }
                    }
                }
            }
            Msg::ResetColor(key) => {
                if let Some(draft) = &mut self.draft {
                    draft.unset(key);
                    self.typed.remove(key);
                }
            }
            Msg::Save => {
                let draft = self.draft.clone()?;
                let editing = self.editing.clone();
                match self.store(&draft, editing.as_deref()) {
                    Ok(stem) => {
                        self.editing = Some(stem.clone());
                        self.done(tr("Saved and applied.").to_owned());
                        return Some(Request::Reload { select: Some(stem) });
                    }
                    Err(why) => self.fail(why),
                }
            }
            Msg::CloseEditor => {
                self.draft = None;
                self.editing = None;
                self.typed.clear();
            }
            Msg::ImportPath(path) => self.import_path = path,
            Msg::Import => {
                let path = PathBuf::from(self.import_path.trim());
                if !path.is_absolute() {
                    self.fail(tr("Enter the full path of the file.").to_owned());
                    return None;
                }
                let imported = read_file(&path).and_then(|text| import_text(&text));
                match imported {
                    Ok(mut draft) => {
                        draft.name = free_name(
                            &clean_name(&draft.name).unwrap_or_else(|| tr("My theme").to_owned()),
                            &scheme_names(),
                        );
                        match self.store(&draft, None) {
                            Ok(_) => {
                                self.done(fill(
                                    tr("Imported as “{name}”."),
                                    &[("name", &draft.name)],
                                ));
                                self.import_path.clear();
                                return Some(Request::Reload { select: None });
                            }
                            Err(why) => self.fail(why),
                        }
                    }
                    Err(why) => self.fail(why),
                }
            }
            Msg::ExportPath(path) => self.export_path = path,
            Msg::Export(stem) => {
                let path = PathBuf::from(self.export_path.trim());
                if !path.is_absolute() {
                    self.fail(tr("Enter the full path of the file.").to_owned());
                    return None;
                }
                let source = self.path_of(&stem).map(|p| read_file(&p));
                let text = match source {
                    Some(Ok(text)) => text,
                    Some(Err(why)) => {
                        self.fail(why);
                        return None;
                    }
                    None => return None,
                };
                // Never over an existing file or a link; the file is a plain copy of the theme.
                let written = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .and_then(|mut file| file.write_all(text.as_bytes()));
                match written {
                    Ok(()) => self.done(fill(
                        tr("Exported to {path}."),
                        &[("path", &path.display().to_string())],
                    )),
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                        self.fail(tr("A file with this name exists already.").to_owned());
                    }
                    Err(err) => {
                        log::warn!("theme could not be exported: {:?}", err.kind());
                        self.fail(tr("The file could not be written.").to_owned());
                    }
                }
            }
        }
        let _ = applied;
        None
    }
}

// ---------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------

fn m(msg: Msg) -> Message {
    Message::Theme(msg)
}

fn press(button: iced::widget::Button<'_, Message>, msg: Msg, radius: f32) -> Element<'_, Message> {
    focus::control(
        button.on_press(m(msg.clone())),
        Spec::press(Some(m(msg))),
        radius,
    )
}

fn field<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> Msg + 'a,
    width: Length,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let widget_id: iced::widget::Id = id.into();
    focus::control(
        text_input(placeholder, value)
            .id(widget_id.clone())
            .on_input(move |t| m(on_input(t)))
            .size(look.font.body)
            .padding(look.space.s)
            .width(width),
        Spec::text(widget_id),
        look.radius.m,
    )
}

fn dot<'a>(c: Color) -> Element<'a, Message> {
    let look = ui::tokens();
    let size = look.font.body * 1.4;
    container(column![])
        .width(size)
        .height(size)
        .style(ui::style::boxed(
            c,
            look.c.border_strong,
            1.0,
            look.radius.s,
        ))
        .into()
}

impl State {
    /// The whole page. `settings` tells which scheme is in use and the user's accent.
    pub fn view<'a>(&'a self, settings: &config::Settings) -> Element<'a, Message> {
        let look = ui::tokens();
        let mut page = column![].spacing(look.space.xl).width(Length::Fill);
        if let Some((severity, text)) = &self.status {
            page = page.push(ui::Notice::new(*severity, text.clone()));
        }
        page = page.push(self.list_card(settings));
        if let Some(draft) = &self.draft {
            page = page.push(self.editor_card(draft, settings));
            page = page.push(preview_card());
        }
        page = page.push(self.files_card());
        page.into()
    }

    fn list_card<'a>(&'a self, settings: &config::Settings) -> Element<'a, Message> {
        let look = ui::tokens();
        let c = &look.c;
        let in_use = settings.appearance.scheme.id().to_ascii_lowercase();
        let mut list = column![].spacing(look.space.s);
        let custom = schemes::custom();
        if custom.is_empty() {
            list = list.push(
                ui::EmptyState::new(ui::Name::Palette, tr("No themes of your own yet"))
                    .hint(tr("Start from a color scheme below, or import a file.")),
            );
        }
        for scheme in custom {
            let Some(stem) = scheme.id().strip_prefix(schemes::CUSTOM_PREFIX) else {
                continue;
            };
            let stem = stem.to_owned();
            let mut head =
                row![ui::label(scheme.name(), look.font.body, c.text)
                    .font(crate::fonts::UI_SEMIBOLD)]
                .spacing(look.space.m)
                .align_y(Alignment::Center);
            head = head.push(ui::badge(
                if scheme.light() {
                    tr("Light")
                } else {
                    tr("Dark")
                },
                Hue::Neutral,
            ));
            if scheme.id().eq_ignore_ascii_case(&in_use) {
                head = head.push(ui::badge(tr("In use"), Hue::Accent));
            }
            let mut actions = row![space::horizontal()]
                .spacing(look.space.s)
                .align_y(Alignment::Center);
            if self.confirm_delete.as_deref() == Some(stem.as_str()) {
                actions = actions
                    .push(ui::label(
                        tr("Delete this theme?"),
                        look.font.body,
                        c.danger.text,
                    ))
                    .push(press(
                        ui::button_of(tr("Cancel"), Kind::Secondary),
                        Msg::CancelDelete,
                        look.radius.l,
                    ))
                    .push(press(
                        ui::button_of(tr("Delete"), Kind::Danger),
                        Msg::ConfirmDelete(stem.clone()),
                        look.radius.l,
                    ));
            } else {
                actions = actions
                    .push(press(
                        ui::button_of(tr("Use"), Kind::Secondary),
                        Msg::Use(stem.clone()),
                        look.radius.l,
                    ))
                    .push(press(
                        ui::button_of(tr("Edit"), Kind::Secondary),
                        Msg::Edit(stem.clone()),
                        look.radius.l,
                    ))
                    .push(press(
                        ui::button_of(tr("Duplicate"), Kind::Ghost),
                        Msg::Duplicate(stem.clone()),
                        look.radius.l,
                    ))
                    .push(press(
                        ui::button_of(tr("Delete"), Kind::Ghost),
                        Msg::Delete(stem.clone()),
                        look.radius.l,
                    ));
            }
            list = list.push(
                container(
                    row![head, actions]
                        .spacing(look.space.l)
                        .align_y(Alignment::Center),
                )
                .padding([look.space.s, look.space.m])
                .width(Length::Fill)
                .style(ui::style::boxed(c.inset, c.border, 1.0, look.radius.l)),
            );
        }
        let mut bases = row![].spacing(look.space.s).align_y(Alignment::Center);
        for base in schemes::BUILT_IN {
            bases = bases.push(press(
                ui::button_of(base.name(), Kind::Secondary),
                Msg::New(base.id()),
                look.radius.l,
            ));
        }
        let new = column![
            ui::label(tr("New theme, starting from:"), look.font.body, c.muted),
            iced::widget::scrollable(bases).direction(
                iced::widget::scrollable::Direction::Horizontal(
                    iced::widget::scrollable::Scrollbar::new()
                        .width(4)
                        .scroller_width(4)
                )
            ),
        ]
        .spacing(look.space.s);
        ui::Card::new(column![list, new].spacing(look.space.l))
            .title(tr("Your themes"))
            .subtitle(tr(
                "Color schemes you made. Built-in schemes are chosen under Appearance.",
            ))
            .into()
    }

    fn editor_card<'a>(
        &'a self,
        draft: &'a Draft,
        settings: &config::Settings,
    ) -> Element<'a, Message> {
        let look = ui::tokens();
        let c = &look.c;
        let def = draft.def();
        let mut body = column![].spacing(look.space.l);
        body = body.push(
            row![
                field(
                    "theme-name",
                    tr("Name"),
                    &draft.name,
                    Msg::Name,
                    Length::Fill
                ),
                ui::toggle_labeled(tr("Light scheme"), draft.light, false, |on| m(Msg::Light(
                    on
                ))),
            ]
            .spacing(look.space.l)
            .align_y(Alignment::Center),
        );
        if !settings.appearance.accent.is_empty() {
            body = body.push(ui::Notice::new(
                Severity::Info,
                tr("Your accent color setting replaces the accent of every scheme. The preview shows the accent of this theme."),
            ));
        }
        if let Some(def) = &def {
            for (key, label) in KEYS {
                let raw = raw_color(def, key);
                let shown = self
                    .typed
                    .get(key)
                    .cloned()
                    .unwrap_or_else(|| crate::accent::hex(to_rgb(raw)));
                let bad = self.typed.contains_key(key);
                let mut line = row![
                    dot(raw),
                    ui::label(tr(label), look.font.body, c.text)
                        .width(Length::Fixed(look.font.body * 7.0)),
                    field(
                        key_id(key),
                        "#rrggbb",
                        &shown,
                        move |t| Msg::Color(key, t),
                        Length::Fixed(look.font.body * 9.0)
                    ),
                ]
                .spacing(look.space.m)
                .align_y(Alignment::Center);
                if draft.is_set(key) {
                    line = line.push(focus::control(
                        ui::link(tr("Reset"), m(Msg::ResetColor(key))),
                        Spec::press(Some(m(Msg::ResetColor(key)))),
                        look.radius.s,
                    ));
                } else {
                    line = line.push(ui::label(tr("from the base"), look.font.small, c.muted));
                }
                if bad {
                    line = line.push(ui::label(
                        tr("not a color (#rrggbb)"),
                        look.font.small,
                        c.danger.text,
                    ));
                }
                body = body.push(line);
            }
            let warns = warnings(def);
            if warns.is_empty() {
                body = body.push(ui::Notice::new(
                    Severity::Success,
                    tr("Every pair reaches WCAG AA (4.5:1 for text, 3:1 for the accent)."),
                ));
            } else {
                let mut lines = column![].spacing(look.space.xs);
                for w in &warns {
                    lines = lines.push(ui::label(
                        fill(
                            tr("{what}: {ratio}:1, needs {needs}:1. Shown as {shown}."),
                            &[
                                ("what", tr(w.what)),
                                ("ratio", &format!("{:.1}", w.ratio)),
                                ("needs", &format!("{:.1}", w.needs)),
                                ("shown", &crate::accent::hex(w.shown)),
                            ],
                        ),
                        look.font.body,
                        c.text,
                    ));
                }
                body = body.push(ui::Notice::new(
                    Severity::Warning,
                    tr("These pairs are below WCAG AA as chosen. Patina adjusts them automatically, so the text stays readable."),
                ));
                body = body.push(lines);
            }
        }
        let buttons = row![
            space::horizontal(),
            press(
                ui::button_of(tr("Close editor"), Kind::Secondary),
                Msg::CloseEditor,
                look.radius.l
            ),
            press(
                ui::button_of(tr("Save and use"), Kind::Primary),
                Msg::Save,
                look.radius.l
            ),
        ]
        .spacing(look.space.m);
        body = body.push(buttons);
        ui::Card::new(body)
            .title(if self.editing.is_some() {
                tr("Edit theme")
            } else {
                tr("New theme")
            })
            .subtitle(tr(
                "The whole window shows your changes while you edit. Save to keep them.",
            ))
            .into()
    }

    fn files_card(&self) -> Element<'_, Message> {
        let look = ui::tokens();
        let c = &look.c;
        let stem = self.editing.clone();
        let import = row![
            field(
                "theme-import",
                tr("Full path of a theme file"),
                &self.import_path,
                Msg::ImportPath,
                Length::Fill
            ),
            press(
                ui::button_of(tr("Import"), Kind::Secondary),
                Msg::Import,
                look.radius.l
            ),
        ]
        .spacing(look.space.m)
        .align_y(Alignment::Center);
        let mut export = row![field(
            "theme-export",
            tr("Full path of the new file"),
            &self.export_path,
            Msg::ExportPath,
            Length::Fill
        )]
        .spacing(look.space.m)
        .align_y(Alignment::Center);
        export = export.push(match stem {
            Some(stem) => press(
                ui::button_of(tr("Export this theme"), Kind::Secondary),
                Msg::Export(stem),
                look.radius.l,
            ),
            None => ui::button_of(tr("Export this theme"), Kind::Secondary).into(),
        });
        let hint = ui::label(
            tr("A theme is a small text file. Import checks it strictly and never runs anything; export never overwrites a file."),
            look.font.small,
            c.muted,
        );
        ui::Card::new(column![import, export, hint].spacing(look.space.m))
            .title(tr("Import and export"))
            .into()
    }
}

fn key_id(key: &str) -> &'static str {
    match key {
        "window" => "theme-color-window",
        "card" => "theme-color-card",
        "text" => "theme-color-text",
        "line" => "theme-color-line",
        "accent" => "theme-color-accent",
        "success" => "theme-color-success",
        "warning" => "theme-color-warning",
        "danger" => "theme-color-danger",
        _ => "theme-color-info",
    }
}

/// Some of every block, drawn with the active tokens (the draft's, while it is open).
fn preview_card<'a>() -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let noop = || m(Msg::Noop);
    let buttons = row![
        ui::button_of(tr("Primary button"), Kind::Primary).on_press(noop()),
        ui::button_of(tr("Secondary button"), Kind::Secondary).on_press(noop()),
        ui::button_of(tr("Danger"), Kind::Danger).on_press(noop()),
        ui::button_of(tr("Ghost button"), Kind::Ghost).on_press(noop()),
        ui::link(tr("A link"), noop()),
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center);
    let controls = row![
        ui::toggle_labeled(tr("On"), true, false, |_| m(Msg::Noop)),
        ui::toggle_labeled(tr("Off"), false, false, |_| m(Msg::Noop)),
        ui::Segmented::new(
            vec![
                (0, tr("Off").to_owned()),
                (1, tr("Ask").to_owned()),
                (2, tr("On").to_owned())
            ],
            1,
            |_| m(Msg::Noop),
        ),
    ]
    .spacing(look.space.xl)
    .align_y(Alignment::Center);
    let badges = row![
        ui::badge(tr("Neutral"), Hue::Neutral),
        ui::badge(tr("Accent"), Hue::Accent),
        ui::badge(tr("Success"), Hue::Success),
        ui::badge(tr("Warning"), Hue::Warning),
        ui::badge(tr("Danger"), Hue::Danger),
        ui::badge(tr("Info"), Hue::Info),
        ui::badge(tr("Touch"), Hue::Purple),
    ]
    .spacing(look.space.s);
    let notices = column![
        ui::Notice::new(Severity::Info, tr("A note with some information.")),
        ui::Notice::new(Severity::Success, tr("Something worked.")),
        ui::Notice::new(Severity::Warning, tr("Something needs a look.")),
        ui::Notice::new(Severity::Error, tr("Something went wrong.")),
    ]
    .spacing(look.space.s);
    let sample = container(
        column![
            ui::label(tr("Card title"), look.font.heading, c.text).font(crate::fonts::UI_SEMIBOLD),
            ui::label(
                tr("Body text on a card, and a quieter line below it."),
                look.font.body,
                c.text
            ),
            ui::label(
                tr("Muted text: hints, units, secondary lines."),
                look.font.body,
                c.muted
            ),
        ]
        .spacing(look.space.xs),
    )
    .padding(look.space.l)
    .width(Length::Fill)
    .style(ui::style::boxed(c.inset, c.border, 1.0, look.radius.l));
    ui::Card::new(column![sample, buttons, controls, badges, notices].spacing(look.space.l))
        .title(tr("Preview"))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::sub(tag)
    }

    fn state(dir: &Path) -> State {
        let mut state = State::default();
        state.open(Some(dir.to_path_buf()));
        state
    }

    fn reload(dir: &Path) {
        schemes::set_custom(themefile::load_dir(dir).schemes);
    }

    #[test]
    fn a_draft_writes_a_file_the_loader_reads_back() {
        let mut draft = Draft::from_base(Scheme::Graphite, "Test \"Q\"");
        draft.set("accent", [0x10, 0x20, 0x30]);
        draft.set("danger", [0xff, 0x00, 0x00]);
        draft.set("success", [0x00, 0xff, 0x00]);
        let text = draft.to_toml();
        let parsed = themefile::parse("t", &text);
        assert!(
            parsed
                .problems
                .iter()
                .all(|p| matches!(p, Problem::LowContrast(_))),
            "{:?}",
            parsed.problems
        );
        let def = parsed.def.unwrap();
        assert_eq!(def.name, "Test \"Q\"");
        assert_eq!(to_rgb(def.tokens.verdigris), [0x10, 0x20, 0x30]);
        assert_eq!(def.semantic.success.map(to_rgb), Some([0, 255, 0]));
        assert_eq!(def.semantic.danger.map(to_rgb), Some([255, 0, 0]));
        assert_eq!(Draft::from_text(&text), Some(draft.clone()));
        draft.unset("accent");
        assert!(!draft.is_set("accent") && draft.is_set("danger"));
    }

    #[test]
    fn lines_the_editor_does_not_offer_are_kept() {
        let text = "name = \"Mine\"\nextends = \"paper\"\n[colors]\nlink = \"#112233\"\ntext = \"#000000\"\n[terminal]\nforeground = \"#101010\"\nansi = [\"#000000\", \"#000001\", \"#000002\", \"#000003\", \"#000004\", \"#000005\", \"#000006\", \"#000007\", \"#000008\", \"#000009\", \"#00000a\", \"#00000b\", \"#00000c\", \"#00000d\", \"#00000e\", \"#00000f\"]\n";
        let mut draft = Draft::from_text(text).unwrap();
        assert!(draft.light, "light follows the base");
        draft.set("window", [1, 2, 3]);
        let back = draft.to_toml();
        assert!(back.contains("link = \"#112233\""), "{back}");
        assert!(
            back.contains("foreground = \"#101010\"") && back.contains("\"#00000f\""),
            "{back}"
        );
        let def = themefile::parse("m", &back).def.unwrap();
        assert_eq!(to_rgb(def.tokens.window), [1, 2, 3]);
        assert!(Draft::from_text("light = true\n").is_none(), "no name");
    }

    #[test]
    fn warnings_name_the_pairs_and_the_tokens_make_them_readable() {
        let mut draft = Draft::from_base(Scheme::PatinaDark, "W");
        assert!(warnings(&draft.def().unwrap()).is_empty());
        // Text almost the color of the card.
        let card = raw_color(&draft.def().unwrap(), "card");
        draft.set("text", to_rgb(card));
        let def = draft.def().unwrap();
        let warns = warnings(&def);
        assert!(
            warns
                .iter()
                .any(|w| w.what == "Text on cards" && w.ratio < 1.5),
            "{warns:?}"
        );
        for w in &warns {
            assert!(w.ratio < w.needs);
        }
        // Whatever is chosen, the tokens the interface uses stay readable.
        let look = look_of(&def);
        for pair in look.pairs() {
            assert!(
                contrast_ratio(pair.fg, pair.bg) >= pair.min,
                "{}",
                pair.name
            );
        }
        // A semantic colour of the draft reaches the tokens.
        draft.set("success", [0xff, 0x00, 0xff]);
        let tone = look_of(&draft.def().unwrap()).c.success;
        assert_ne!(
            tone.solid,
            look_of(&Draft::from_base(Scheme::PatinaDark, "x").def().unwrap())
                .c
                .success
                .solid
        );
    }

    #[test]
    fn names_stems_and_free_names() {
        assert_eq!(slug("My Theme!"), "my-theme");
        assert_eq!(slug("  --  "), "theme");
        assert_eq!(slug("Ünïcode"), "n-code");
        assert!(themefile::stem_ok(&slug(&"x".repeat(100))));
        assert_eq!(free_stem("a", &["a".into(), "A-2".into()]), "a-3");
        assert_eq!(free_name("Paper", &["paper".into()]), "Paper (2)");
        assert_eq!(clean_name("  x  ").as_deref(), Some("x"));
        assert_eq!(clean_name(""), None);
        assert_eq!(clean_name(&"y".repeat(41)), None);
        assert_eq!(clean_name("a\u{202e}b"), None);
    }

    #[test]
    fn save_duplicate_use_and_delete_work_on_the_files() {
        let d = dir("save");
        std::fs::create_dir_all(&*d).unwrap();
        let mut s = state(&d);
        assert_eq!(s.update(Msg::New("graphite"), "x"), None);
        assert_eq!(s.draft().unwrap().name, "My theme");
        s.update(Msg::Name("Plum Night".into()), "x");
        s.update(Msg::Color("accent", "#a05090".into()), "x");
        assert!(s.draft().unwrap().is_set("accent"));
        assert_eq!(
            s.update(Msg::Save, "x"),
            Some(Request::Reload {
                select: Some("plum-night".into())
            })
        );
        let file = d.join("plum-night.toml");
        assert!(file.exists());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        reload(&d);
        assert_eq!(schemes::custom().len(), 1);
        // The same name is refused for a second theme.
        s.update(Msg::CloseEditor, "x");
        s.update(Msg::New("graphite"), "x");
        s.update(Msg::Name("plum night".into()), "x");
        assert_eq!(s.update(Msg::Save, "x"), None);
        assert!(matches!(s.status, Some((Severity::Error, _))));
        // Duplicate gets a free name; delete asks first.
        assert!(s.update(Msg::Duplicate("plum-night".into()), "x").is_some());
        reload(&d);
        assert_eq!(schemes::custom().len(), 2);
        let names: Vec<&str> = schemes::custom().iter().map(|s| s.name()).collect();
        assert!(names.contains(&"Plum Night (2)"), "{names:?}");
        s.update(Msg::Delete("plum-night".into()), "x");
        assert!(file.exists(), "asked, not yet deleted");
        assert!(s
            .update(Msg::ConfirmDelete("plum-night".into()), "x")
            .is_some());
        assert!(!file.exists());
        // A stem that is no stem touches nothing.
        assert_eq!(s.update(Msg::ConfirmDelete("../x".into()), "x"), None);
        schemes::set_custom(Vec::new());
    }

    #[test]
    fn a_new_theme_never_replaces_a_file_that_did_not_load() {
        let d = dir("unloaded");
        std::fs::create_dir_all(&*d).unwrap();
        // A hand-edited file that is broken: the loader skips it, the user still wants it.
        let broken = d.join("plum-night.toml");
        std::fs::write(&broken, "# unfinished\nlight = true\n").unwrap();
        reload(&d);
        assert!(schemes::custom().is_empty());
        let mut s = state(&d);
        s.update(Msg::New("graphite"), "x");
        s.update(Msg::Name("Plum Night".into()), "x");
        assert!(s.update(Msg::Save, "x").is_some());
        assert_eq!(
            std::fs::read_to_string(&broken).unwrap(),
            "# unfinished\nlight = true\n"
        );
        assert!(d.join("plum-night-2.toml").exists());
        schemes::set_custom(Vec::new());
    }

    #[test]
    fn import_is_strict_and_export_never_overwrites() {
        let d = dir("import");
        let themes = d.join("themes");
        std::fs::create_dir_all(&themes).unwrap();
        let mut s = state(&themes);
        let good = d.join("good.toml");
        std::fs::write(
            &good,
            "name = \"Imported\"\nlight = false\n[colors]\naccent = \"#336699\"\n",
        )
        .unwrap();
        s.update(Msg::ImportPath(good.display().to_string()), "x");
        assert!(s.update(Msg::Import, "x").is_some());
        assert!(themes.join("imported.toml").exists());
        reload(&themes);
        // Importing it again: the name is taken, it gets "(2)".
        s.update(Msg::ImportPath(good.display().to_string()), "x");
        assert!(s.update(Msg::Import, "x").is_some());
        reload(&themes);
        let names: Vec<&str> = schemes::custom().iter().map(|s| s.name()).collect();
        assert!(names.contains(&"Imported (2)"), "{names:?}");
        // Refused: unknown key, bad color, no name, too large, link, relative path, not text.
        let mut bad = vec![
            (
                "unknown",
                "name = \"X\"\n[colors]\nbogus = \"#000000\"\n".to_owned(),
            ),
            (
                "color",
                "name = \"X\"\n[colors]\naccent = \"red\"\n".to_owned(),
            ),
            ("noname", "light = true\n".to_owned()),
            ("code", "name = \"X\"\nrun = \"rm -rf /\"\n".to_owned()),
            ("section", "name = \"X\"\n[exec]\ncmd = \"x\"\n".to_owned()),
            ("big", format!("name = \"X\"\n# {}\n", "a".repeat(40_000))),
        ];
        bad.push(("utf8", "name = \"X\"\n".to_owned()));
        for (tag, text) in &bad {
            let path = d.join(format!("{tag}.toml"));
            std::fs::write(&path, text).unwrap();
            if *tag == "utf8" {
                std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
            }
            s.update(Msg::ImportPath(path.display().to_string()), "x");
            let before = std::fs::read_dir(&themes).unwrap().count();
            assert_eq!(s.update(Msg::Import, "x"), None, "{tag}");
            assert!(matches!(s.status, Some((Severity::Error, _))), "{tag}");
            assert_eq!(std::fs::read_dir(&themes).unwrap().count(), before, "{tag}");
        }
        let link = d.join("link.toml");
        std::os::unix::fs::symlink(&good, &link).unwrap();
        s.update(Msg::ImportPath(link.display().to_string()), "x");
        assert_eq!(s.update(Msg::Import, "x"), None);
        s.update(Msg::ImportPath("relative.toml".into()), "x");
        assert_eq!(s.update(Msg::Import, "x"), None);
        // Export: a copy, never over a file.
        let out = d.join("out.toml");
        s.update(Msg::ExportPath(out.display().to_string()), "x");
        assert_eq!(s.update(Msg::Export("imported".into()), "x"), None);
        assert!(std::fs::read_to_string(&out).unwrap().contains("Imported"));
        assert_eq!(s.update(Msg::Export("imported".into()), "x"), None);
        assert!(
            matches!(s.status, Some((Severity::Error, _))),
            "exists already"
        );
        std::fs::write(&out, "keep").unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep");
        schemes::set_custom(Vec::new());
    }

    #[test]
    fn the_page_builds_in_every_scheme_scale_and_language() {
        use crate::{colors, i18n};
        let d = dir("view");
        std::fs::create_dir_all(&*d).unwrap();
        let settings = config::Settings::default();
        for (scheme, percent) in schemes::scale_cases() {
            colors::set_scheme(scheme);
            crate::theme::dim::set_ui_scale(percent);
            for language in [i18n::Lang::En, i18n::Lang::De] {
                i18n::set_language(language);
                let mut s = state(&d);
                let _ = s.view(&settings);
                s.update(Msg::New("paper"), "x");
                s.update(Msg::Color("text", "#12".into()), "x");
                let _ = s.view(&settings);
                s.update(Msg::Color("text", "#ffffff".into()), "x");
                s.update(Msg::Color("card", "#ffffff".into()), "x");
                let _ = s.view(&settings);
                assert!(s.preview_look().is_some());
            }
        }
        i18n::set_language(i18n::Lang::En);
        colors::set_scheme(Scheme::PatinaDark);
        crate::theme::dim::set_ui_scale(100);
    }
}
