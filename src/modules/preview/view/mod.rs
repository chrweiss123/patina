// SPDX-License-Identifier: GPL-3.0-or-later
//! The content of a preview pane: a header (kind, path, host, size and the buttons), the body
//! and a footer (encoding, lines, notices). Self-contained iced code: [`State`] holds what the
//! pane shows, [`State::update`] answers [`Msg`] values with a task and an [`Event`] for the
//! owner (open a link through the link checks, load again), and the owner loads files with
//! [`load`] (a thread; the answer is [`Msg::Loaded`]).
//!
//! The body of text, logs, JSON, YAML, CSV and hex is a list of equally high rows of which
//! only those near the visible part are built, so a file of 100 000 lines scrolls as fast as
//! a short one. Markdown is a column of blocks (it is cut at [`super::MD_LINES`] lines), an
//! image one picture. Every text goes through `present_view`, so presentation mode masks
//! host names and paths.

mod md;
pub mod rows;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use iced::widget::{
    button, column, container, image as picture, mouse_area, rich_text, row, scrollable, space,
    text as plain_text,
};
use iced::{Background, Border, Element, Length, Padding, Task};
use patina_tokens::Tokens;

use super::source::{self, Loaded};
use super::{Body, Document, Kind, Refusal};
use crate::fonts::TERMINAL_FONT;
use crate::i18n::{fill, tr};
use crate::modules::files::browser::Fs;
use crate::present_view::text;
use crate::shell::style::{
    chip, color, muted, outline_button, outline_icon_button, with_alpha, Tone,
};
use crate::ui::Name;
use rows::Flat;

/// How often a following log is looked at (the owner runs one timer for all panes).
pub const TICK: std::time::Duration = std::time::Duration::from_secs(2);
/// Search hits kept.
const MAX_HITS: usize = 10_000;
/// Images of a Markdown file loaded, and the most bytes of one.
pub const MAX_MD_IMAGES: usize = 16;
pub const MAX_MD_IMAGE_BYTES: usize = 2 << 20;
/// The advance of the terminal font, as a share of its size.
const CELL: f32 = 0.6;

/// What the user can change (module settings `preview.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub max_bytes: usize,
    pub follow: bool,
    pub wrap: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            max_bytes: super::MAX_BYTES,
            follow: false,
            wrap: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Rendered,
    Source,
}

enum Phase {
    Loading,
    Failed(String),
    Ready,
}

/// The answer of a load: the document, or why not.
#[derive(Clone, Debug)]
pub struct Reply(Arc<Result<Answer, String>>);

impl Reply {
    /// An answer that says why nothing was read.
    pub fn failed(why: String) -> Self {
        Reply(Arc::new(Err(why)))
    }
}

#[derive(Debug)]
pub enum Answer {
    Doc(Box<Document>, source::Stamp, bool),
    /// The size did not change since the last load (follow mode): nothing to do.
    Same,
}

#[derive(Clone, Debug)]
pub enum Msg {
    Loaded(Reply),
    Image(String, Arc<Option<crate::graphics::decode::Rgba>>),
    Reload,
    Tick,
    Scrolled(f32, f32, f32),
    Press(usize),
    Enter(usize),
    Release,
    Fold(usize),
    FoldAll(bool),
    ToggleMode,
    ToggleWrap,
    ToggleFollow,
    ToggleFit,
    SearchOpen,
    SearchInput(String),
    Step(bool),
    SearchClose,
    Copy,
    /// A link: its visible text and its target.
    Link(String, String),
    EditPath,
    PathInput(String),
    PathSubmit,
    PathCancel,
}

impl Msg {
    /// Whether only the user can cause it (so it may give the pane the keyboard); an answer, a
    /// timer tick or a scroll position never does.
    pub fn by_user(&self) -> bool {
        !matches!(
            self,
            Msg::Loaded(_) | Msg::Image(..) | Msg::Tick | Msg::Scrolled(..)
        )
    }
}

/// What the owner of the pane has to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// Load again (a button or the follow timer).
    Reload {
        quiet: bool,
    },
    /// A link was clicked: it goes through the link checks (`links.rs`), never straight out.
    OpenLink {
        text: String,
        url: String,
    },
    /// The user typed another path in the header.
    Open(String),
    /// Markdown images to load next to the file (relative paths).
    LoadImages(Vec<String>),
}

struct Search {
    query: String,
    hits: Vec<usize>,
    at: usize,
}

pub struct State {
    pub id: u64,
    pub path: String,
    /// The host the file is on (`None`: this computer).
    pub host: Option<String>,
    pub settings: Settings,
    phase: Phase,
    doc: Option<Arc<Document>>,
    size: Option<u64>,
    stamp: Option<source::Stamp>,
    tail: bool,
    mode: Mode,
    flat: Option<Flat>,
    closed: HashSet<usize>,
    visible: Vec<usize>,
    widths: Vec<usize>,
    wrapped: Vec<(u32, u32)>,
    wrap_cols: usize,
    scroll: (f32, f32, f32),
    width: f32,
    sel: Option<(usize, usize)>,
    dragging: bool,
    search: Option<Search>,
    /// The path field of the header while it is edited.
    edit: Option<String>,
    follow: bool,
    fit: bool,
    handle: Option<iced::widget::image::Handle>,
    images: HashMap<String, Option<iced::widget::image::Handle>>,
}

fn pitch(t: &Tokens) -> f32 {
    (t.font.mono_size * t.font.line_height).round()
}

fn cell(t: &Tokens) -> f32 {
    t.font.mono_size * CELL
}

impl State {
    pub fn new(id: u64, path: &str, host: Option<&str>, settings: Settings) -> Self {
        State {
            id,
            path: path.to_owned(),
            host: host.map(str::to_owned),
            settings,
            phase: Phase::Loading,
            doc: None,
            size: None,
            stamp: None,
            tail: false,
            mode: Mode::Rendered,
            flat: None,
            closed: HashSet::new(),
            visible: Vec::new(),
            widths: Vec::new(),
            wrapped: Vec::new(),
            wrap_cols: 0,
            scroll: (0.0, 0.0, 0.0),
            width: 0.0,
            sel: None,
            dragging: false,
            search: None,
            edit: path.is_empty().then(String::new),
            follow: settings.follow,
            fit: true,
            handle: None,
            images: HashMap::new(),
        }
    }

    pub fn scroll_id(&self) -> iced::widget::Id {
        iced::widget::Id::from(format!("preview-{}", self.id))
    }

    pub fn path_id(&self) -> iced::widget::Id {
        iced::widget::Id::from(format!("preview-path-{}", self.id))
    }

    /// Shows another file: nothing of the old one stays.
    pub fn open(&mut self, path: &str, host: Option<&str>) {
        *self = State::new(self.id, path, host, self.settings);
    }

    pub fn is_searching(&self) -> bool {
        self.search.is_some()
    }

    pub fn wraps(&self) -> bool {
        self.settings.wrap
    }

    pub fn is_editing_path(&self) -> bool {
        self.edit.is_some()
    }

    fn input_id(&self) -> iced::widget::Id {
        iced::widget::Id::from(format!("preview-search-{}", self.id))
    }

    pub fn document(&self) -> Option<&Document> {
        self.doc.as_deref()
    }

    /// Whether the follow timer should run (a log that follows its end).
    pub fn wants_ticks(&self) -> bool {
        self.follow && matches!(self.phase, Phase::Ready) && self.tail_kind()
    }

    fn tail_kind(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.kind == Kind::Log)
    }

    /// The size, time and inode of the file shown last (the follow timer asks the host only
    /// whether they changed).
    pub fn known_stamp(&self) -> Option<source::Stamp> {
        self.stamp
    }

    /// Says why nothing is shown.
    pub fn fail(&mut self, why: String) {
        self.phase = Phase::Failed(why);
    }

    pub fn start_loading(&mut self) {
        if self.doc.is_none() {
            self.phase = Phase::Loading;
        }
    }

    // ---- model ----

    fn rows_mode(&self) -> bool {
        match self.doc.as_deref() {
            Some(d) => match &d.body {
                Body::Image(_) | Body::Refused(_) => false,
                Body::Markdown(_) => self.mode == Mode::Source,
                _ => true,
            },
            None => false,
        }
    }

    fn lines_shown(&self) -> bool {
        self.doc.as_deref().is_some_and(|d| match &d.body {
            Body::Tree { .. } => self.mode == Mode::Source,
            Body::Table(_) => self.mode == Mode::Source,
            Body::Markdown(_) => self.mode == Mode::Source,
            Body::Text => true,
            _ => false,
        })
    }

    pub fn row_count(&self) -> usize {
        let Some(d) = self.doc.as_deref() else {
            return 0;
        };
        if self.lines_shown() {
            return if self.wrap_active() {
                self.wrapped.len()
            } else {
                d.lines.len()
            };
        }
        match &d.body {
            Body::Tree { .. } => self.visible.len(),
            Body::Table(t) => t.rows.len(),
            _ => 0,
        }
    }

    fn wrap_active(&self) -> bool {
        self.settings.wrap && self.lines_shown()
    }

    /// The text of row `i` (what search looks at and copy puts on the clipboard).
    pub fn row_text(&self, i: usize) -> String {
        let Some(d) = self.doc.as_deref() else {
            return String::new();
        };
        if self.lines_shown() {
            if self.wrap_active() {
                return match self.wrapped.get(i) {
                    Some(&(l, at)) => {
                        rows::chars_of(&d.lines[l as usize], at as usize, self.wrap_cols)
                    }
                    None => String::new(),
                };
            }
            return d.lines.get(i).cloned().unwrap_or_default();
        }
        match &d.body {
            Body::Tree { .. } => self
                .flat
                .as_ref()
                .zip(self.visible.get(i))
                .map(|(f, &n)| f.text(n))
                .unwrap_or_default(),
            Body::Table(t) => t.rows.get(i).map(|r| r.join("\t")).unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn rebuild(&mut self) {
        self.sel = None;
        self.search = None;
        self.flat = None;
        self.visible.clear();
        self.widths.clear();
        self.wrapped.clear();
        let Some(d) = self.doc.clone() else { return };
        match &d.body {
            Body::Tree { value, .. } => {
                let flat = Flat::build(value);
                self.closed = flat.default_closed();
                self.visible = flat.visible(&self.closed);
                self.flat = Some(flat);
            }
            Body::Table(t) => self.widths = rows::column_widths(&t.rows, t.columns),
            Body::Image(rgba) => {
                self.handle = Some(iced::widget::image::Handle::from_rgba(
                    rgba.width,
                    rgba.height,
                    rgba.pixels.clone(),
                ));
            }
            _ => {}
        }
        self.rewrap();
    }

    fn rewrap(&mut self) {
        self.wrapped.clear();
        if !(self.settings.wrap && self.lines_shown()) {
            return;
        }
        let Some(d) = self.doc.as_deref() else { return };
        let t = crate::tokens_iced::tokens();
        let room = (self.width - 2.0 * t.space.l - self.gutter(d, t)).max(80.0);
        self.wrap_cols = (room / cell(t)).floor() as usize;
        self.wrapped = rows::wrap(&d.lines, self.wrap_cols);
    }

    fn gutter(&self, d: &Document, t: &Tokens) -> f32 {
        if self.lines_shown() && d.kind != Kind::Binary {
            let digits = d.lines.len().max(1).to_string().len() as f32;
            digits * cell(t) + t.space.l
        } else {
            0.0
        }
    }

    /// The window width of the body (from the shell's layout); wrapping follows it.
    pub fn set_width(&mut self, width: f32) {
        if (width - self.width).abs() >= 1.0 {
            self.width = width;
            if self.settings.wrap {
                self.rewrap();
            }
        }
    }

    // ---- update ----

    pub fn update(&mut self, msg: Msg) -> (Task<Msg>, Event) {
        let none = Task::none();
        match msg {
            Msg::Loaded(reply) => match &*reply.0 {
                Err(e) => {
                    self.phase = Phase::Failed(e.clone());
                    (none, Event::None)
                }
                Ok(Answer::Same) => (none, Event::None),
                Ok(Answer::Doc(doc, stamp, tail)) => {
                    let first = self.doc.is_none();
                    let keep = (self.scroll.1, self.follow);
                    self.size = stamp.size;
                    self.stamp = Some(*stamp);
                    self.tail = *tail;
                    self.doc = Some(Arc::new((**doc).clone()));
                    self.phase = Phase::Ready;
                    let search = self.search.take().map(|s| s.query);
                    self.rebuild();
                    if let Some(q) = search {
                        self.set_query(q);
                    }
                    let mut tasks = Vec::new();
                    // a log that follows shows its end, a reload keeps the place
                    if self.tail_kind() && (first || keep.1) {
                        tasks.push(self.scroll_to_end());
                    } else if !first {
                        tasks.push(self.scroll_y(keep.0));
                    }
                    let want = self.wanted_images();
                    let event = if want.is_empty() {
                        Event::None
                    } else {
                        Event::LoadImages(want)
                    };
                    (Task::batch(tasks), event)
                }
            },
            Msg::Image(path, rgba) => {
                let handle = (*rgba).as_ref().map(|i| {
                    iced::widget::image::Handle::from_rgba(i.width, i.height, i.pixels.clone())
                });
                self.images.insert(path, handle);
                (none, Event::None)
            }
            Msg::Reload => (none, Event::Reload { quiet: false }),
            Msg::Tick => (none, Event::Reload { quiet: true }),
            Msg::Scrolled(x, y, h) => {
                self.scroll = (x, y, h);
                (none, Event::None)
            }
            Msg::Press(i) => {
                self.sel = Some((i, i));
                self.dragging = true;
                (none, Event::None)
            }
            Msg::Enter(i) => {
                if let (true, Some((a, _))) = (self.dragging, self.sel) {
                    self.sel = Some((a, i));
                }
                (none, Event::None)
            }
            Msg::Release => {
                self.dragging = false;
                (none, Event::None)
            }
            Msg::Fold(node) => {
                if !self.closed.remove(&node) {
                    self.closed.insert(node);
                }
                self.refold();
                (none, Event::None)
            }
            Msg::FoldAll(open) => {
                if let Some(f) = &self.flat {
                    self.closed = if open { HashSet::new() } else { f.containers() };
                }
                self.refold();
                (none, Event::None)
            }
            Msg::ToggleMode => {
                self.mode = match self.mode {
                    Mode::Rendered => Mode::Source,
                    Mode::Source => Mode::Rendered,
                };
                self.sel = None;
                self.search = None;
                self.rewrap();
                (self.scroll_y(0.0), Event::None)
            }
            Msg::ToggleWrap => {
                self.settings.wrap = !self.settings.wrap;
                self.sel = None;
                self.rewrap();
                (none, Event::None)
            }
            Msg::ToggleFollow => {
                self.follow = !self.follow;
                (none, Event::None)
            }
            Msg::ToggleFit => {
                self.fit = !self.fit;
                (none, Event::None)
            }
            Msg::SearchOpen => {
                // Markdown is searched in its source
                if matches!(
                    self.doc.as_deref().map(|d| &d.body),
                    Some(Body::Markdown(_))
                ) && self.mode == Mode::Rendered
                {
                    self.mode = Mode::Source;
                }
                if self.rows_mode() {
                    self.search.get_or_insert(Search {
                        query: String::new(),
                        hits: Vec::new(),
                        at: 0,
                    });
                    return (iced::widget::operation::focus(self.input_id()), Event::None);
                }
                (none, Event::None)
            }
            Msg::SearchInput(q) => {
                self.set_query(q);
                (self.show_hit(), Event::None)
            }
            Msg::Step(forward) => {
                if let Some(s) = &mut self.search {
                    if !s.hits.is_empty() {
                        let n = s.hits.len();
                        s.at = if forward {
                            (s.at + 1) % n
                        } else {
                            (s.at + n - 1) % n
                        };
                    }
                }
                (self.show_hit(), Event::None)
            }
            Msg::SearchClose => {
                self.search = None;
                self.sel = None;
                (none, Event::None)
            }
            Msg::Copy => (self.copy(), Event::None),
            Msg::Link(text, url) => (none, Event::OpenLink { text, url }),
            Msg::EditPath => {
                self.edit = Some(self.path.clone());
                (iced::widget::operation::focus(self.path_id()), Event::None)
            }
            Msg::PathInput(p) => {
                if p.len() <= 4096 {
                    self.edit = Some(p);
                }
                (none, Event::None)
            }
            Msg::PathSubmit => match self.edit.take().filter(|p| !p.trim().is_empty()) {
                Some(p) => (none, Event::Open(p.trim().to_owned())),
                None => {
                    self.edit = self.path.is_empty().then(String::new);
                    (none, Event::None)
                }
            },
            Msg::PathCancel => {
                self.edit = self.path.is_empty().then(String::new);
                (none, Event::None)
            }
        }
    }

    fn refold(&mut self) {
        if let Some(f) = &self.flat {
            self.visible = f.visible(&self.closed);
        }
        self.sel = None;
        self.search = None;
    }

    fn set_query(&mut self, query: String) {
        let hits = rows::find(self.row_count(), |i| self.row_text(i), &query, MAX_HITS);
        self.search = Some(Search { query, hits, at: 0 });
    }

    fn show_hit(&self) -> Task<Msg> {
        match self.search.as_ref().and_then(|s| s.hits.get(s.at)) {
            Some(&row) => {
                let t = crate::tokens_iced::tokens();
                let top = row as f32 * pitch(t);
                let (_, y, h) = self.scroll;
                let h = if h > 0.0 { h } else { 600.0 };
                if top < y || top > y + h - 2.0 * pitch(t) {
                    self.scroll_y((top - h / 3.0).max(0.0))
                } else {
                    Task::none()
                }
            }
            None => Task::none(),
        }
    }

    fn scroll_y(&self, y: f32) -> Task<Msg> {
        iced::widget::operation::scroll_to(
            self.scroll_id(),
            iced::widget::operation::AbsoluteOffset {
                x: self.scroll.0,
                y,
            },
        )
    }

    fn scroll_to_end(&self) -> Task<Msg> {
        iced::widget::operation::snap_to(
            self.scroll_id(),
            iced::widget::operation::RelativeOffset { x: 0.0, y: 1.0 },
        )
    }

    /// The selected rows, else (nothing selected) the whole document, as text.
    pub fn selected_text(&self) -> Option<String> {
        match self.sel {
            Some((a, b)) => Some(
                (a.min(b)..=a.max(b))
                    .map(|i| self.row_text(i))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            None => self.doc.as_deref().map(|d| d.lines.join("\n")),
        }
    }

    fn copy(&self) -> Task<Msg> {
        match self.selected_text() {
            Some(text) => iced::clipboard::write(text),
            None => Task::none(),
        }
    }

    /// Keys for the focused pane; `None`: not ours.
    pub fn key(&self, key: &iced::keyboard::Key, mods: iced::keyboard::Modifiers) -> Option<Msg> {
        use iced::keyboard::key::Named;
        use iced::keyboard::Key;
        match key.as_ref() {
            Key::Character("f") if mods.command() => Some(Msg::SearchOpen),
            Key::Character("c") if mods.command() => Some(Msg::Copy),
            Key::Character("r") if mods.command() => Some(Msg::Reload),
            Key::Named(Named::Escape) if self.edit.is_some() => Some(Msg::PathCancel),
            Key::Named(Named::F3) => Some(Msg::Step(!mods.shift())),
            Key::Named(Named::Enter) if self.search.is_some() => Some(Msg::Step(!mods.shift())),
            Key::Named(Named::Escape) if self.search.is_some() => Some(Msg::SearchClose),
            _ => None,
        }
    }

    /// Scrolling keys: the owner calls this for keys it did not use otherwise.
    pub fn scroll_key(&self, key: &iced::keyboard::Key) -> Task<Msg> {
        use iced::keyboard::key::Named;
        let t = crate::tokens_iced::tokens();
        let (_, y, h) = self.scroll;
        let line = pitch(t);
        let page = (h - line).max(line);
        let to = match key.as_ref() {
            iced::keyboard::Key::Named(Named::ArrowDown) => y + line,
            iced::keyboard::Key::Named(Named::ArrowUp) => y - line,
            iced::keyboard::Key::Named(Named::PageDown) => y + page,
            iced::keyboard::Key::Named(Named::PageUp) => y - page,
            iced::keyboard::Key::Named(Named::Home) => 0.0,
            iced::keyboard::Key::Named(Named::End) => {
                return self.scroll_to_end();
            }
            _ => return Task::none(),
        };
        self.scroll_y(to.max(0.0))
    }

    fn wanted_images(&self) -> Vec<String> {
        match self.doc.as_deref().map(|d| &d.body) {
            Some(Body::Markdown(md)) => md
                .image_paths()
                .into_iter()
                .take(MAX_MD_IMAGES)
                .filter(|p| !self.images.contains_key(p))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Reads the file in a thread. `known`: the stamp of the last load; with `Some`, a file whose
/// size, time and inode did not change answers [`Answer::Same`] (the follow timer's cheap check).
pub fn load(fs: Fs, path: String, settings: Settings, known: Option<source::Stamp>) -> Task<Msg> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(answer(&fs, &path, settings, known));
    });
    Task::future(async move {
        match rx.await {
            Ok(reply) => Msg::Loaded(reply),
            Err(_) => Msg::Loaded(Reply(Arc::new(Err(
                tr("The file could not be read.").to_owned()
            )))),
        }
    })
}

/// [`load`] without the thread.
pub fn answer(fs: &Fs, path: &str, settings: Settings, known: Option<source::Stamp>) -> Reply {
    Reply(Arc::new(read(fs, path, settings, known)))
}

fn read(
    fs: &Fs,
    path: &str,
    settings: Settings,
    known: Option<source::Stamp>,
) -> Result<Answer, String> {
    if let Some(known) = known {
        if source::stamp_of(fs, path, true)? == known {
            return Ok(Answer::Same);
        }
    }
    let tail = super::kind_of_name(path) == Kind::Log;
    let Loaded {
        bytes,
        stamp,
        truncated,
        tail,
        ..
    } = source::load(fs, path, tail, true, settings.max_bytes)?;
    let name = path.to_owned();
    let doc = super::parse(&name, &bytes, truncated);
    Ok(Answer::Doc(Box::new(doc), stamp, tail))
}

/// Loads the images a Markdown file names, next to it (never through a link, only PNG, small).
pub fn load_images(fs: Fs, dir: String, paths: Vec<String>) -> Task<Msg> {
    let tasks = paths.into_iter().map(|p| {
        let (tx, rx) = iced::futures::channel::oneshot::channel();
        let (fs, full) = (fs.clone(), format!("{}/{p}", dir.trim_end_matches('/')));
        let dir = dir.clone();
        std::thread::spawn(move || {
            let _ = tx.send(image_of(&fs, &dir, &full));
        });
        Task::future(async move { Msg::Image(p, Arc::new(rx.await.ok().flatten())) })
    });
    Task::batch(tasks)
}

/// Whether `full` is still inside `dir` once every link on the way is resolved (a folder that is
/// a link to somewhere else does not lead out). A remote host resolves the path itself and
/// Patina cannot see the links on the way, so no image is ever read from a remote host.
fn stays_inside(fs: &Fs, dir: &str, full: &str) -> bool {
    match fs {
        Fs::Local => match (std::fs::canonicalize(dir), std::fs::canonicalize(full)) {
            (Ok(dir), Ok(full)) => full.starts_with(dir),
            _ => false,
        },
        Fs::Remote(_) => false,
    }
}

fn image_of(fs: &Fs, dir: &str, full: &str) -> Option<crate::graphics::decode::Rgba> {
    if !stays_inside(fs, dir, full) {
        return None;
    }
    let loaded = source::load(fs, full, false, false, MAX_MD_IMAGE_BYTES).ok()?;
    if loaded.truncated {
        return None;
    }
    match super::parse(full, &loaded.bytes, false).body {
        Body::Image(rgba) => Some(rgba),
        _ => None,
    }
}

// ---- drawing ----

fn mono_font(bold: bool) -> iced::Font {
    iced::Font {
        weight: if bold {
            iced::font::Weight::Bold
        } else {
            iced::font::Weight::Normal
        },
        ..TERMINAL_FONT
    }
}

fn tone_color(t: &Tokens, tone: rows::Tone) -> iced::Color {
    color(match tone {
        rows::Tone::Text => t.color.text,
        rows::Tone::Str => t.color.success,
        rows::Tone::Num => t.color.orange,
        rows::Tone::Word => t.color.purple,
        rows::Tone::Muted => t.color.text_muted,
    })
}

impl State {
    pub fn kind_label(&self) -> String {
        match self.doc.as_deref().map(|d| d.kind) {
            Some(Kind::Markdown) => "Markdown",
            Some(Kind::Json) => "JSON",
            Some(Kind::Yaml) => "YAML",
            Some(Kind::Csv) => "CSV",
            Some(Kind::Tsv) => "TSV",
            Some(Kind::Log) => "Log",
            Some(Kind::Image) => "Image",
            Some(Kind::Binary) => return tr("Binary").to_owned(),
            Some(Kind::Text) => return tr("Text").to_owned(),
            None => return tr("Preview").to_owned(),
        }
        .to_owned()
    }

    /// Header fields from the left: kind, host, path, size.
    pub fn header_left<'a>(&'a self, t: &Tokens) -> Vec<Element<'a, Msg>> {
        let mut v: Vec<Element<'a, Msg>> = vec![chip(t, self.kind_label(), Tone::Accent)];
        if let Some(host) = &self.host {
            v.push(chip(t, host.clone(), Tone::Info));
        }
        v.push(self.path_field(t));
        if let Some(size) = self.size {
            v.push(muted(
                t,
                crate::modules::case::evidence_list::size_text(size),
            ));
        }
        v
    }

    fn path_field<'a>(&'a self, t: &Tokens) -> Element<'a, Msg> {
        match &self.edit {
            Some(p) => crate::present_view::text_input(tr("Path of a file"), p)
                .id(self.path_id())
                .on_input(Msg::PathInput)
                .on_submit(Msg::PathSubmit)
                .size(t.font.small)
                .padding(Padding::from([2.0, t.space.s]))
                .width(Length::Fixed(360.0))
                .into(),
            None => mouse_area(muted(t, self.path.clone()))
                .on_press(Msg::EditPath)
                .interaction(iced::mouse::Interaction::Text)
                .into(),
        }
    }

    /// Header buttons from the right (the last in the list is the right-most).
    pub fn header_right<'a>(&'a self, t: &Tokens) -> Vec<Element<'a, Msg>> {
        let mut v: Vec<Element<'a, Msg>> = Vec::new();
        let Some(d) = self.doc.as_deref() else {
            return vec![outline_button(t, tr("Reload"), Msg::Reload)];
        };
        match &d.body {
            Body::Markdown(_) | Body::Tree { .. } | Body::Table(_) => {
                let label = if self.mode == Mode::Rendered {
                    tr("Source")
                } else {
                    tr("Rendered")
                };
                v.push(outline_button(t, label, Msg::ToggleMode));
            }
            _ => {}
        }
        if matches!(d.body, Body::Tree { .. }) && self.mode == Mode::Rendered {
            v.push(outline_button(t, tr("Expand all"), Msg::FoldAll(true)));
            v.push(outline_button(t, tr("Collapse all"), Msg::FoldAll(false)));
        }
        if self.lines_shown() && d.kind != Kind::Binary {
            let label = if self.settings.wrap {
                tr("No wrap")
            } else {
                tr("Wrap")
            };
            v.push(outline_button(t, label, Msg::ToggleWrap));
        }
        if d.kind == Kind::Log {
            let label = if self.follow {
                tr("Following")
            } else {
                tr("Follow")
            };
            v.push(outline_button(t, label, Msg::ToggleFollow));
        }
        if matches!(d.body, Body::Image(_)) {
            let label = if self.fit {
                tr("Actual size")
            } else {
                tr("Fit")
            };
            v.push(outline_button(t, label, Msg::ToggleFit));
        }
        if self.rows_mode() || matches!(d.body, Body::Markdown(_)) {
            v.push(outline_button(t, tr("Search"), Msg::SearchOpen));
        }
        if !matches!(d.body, Body::Image(_) | Body::Refused(_)) {
            v.push(outline_button(t, tr("Copy"), Msg::Copy));
        }
        v.push(outline_button(t, tr("Reload"), Msg::Reload));
        v
    }

    /// Footer items from the left (encoding, lines) and from the right (notices).
    pub fn footer<'a>(&'a self, t: &Tokens) -> (Vec<Element<'a, Msg>>, Vec<Element<'a, Msg>>) {
        let Some(d) = self.doc.as_deref() else {
            return (Vec::new(), Vec::new());
        };
        let mut left: Vec<Element<'a, Msg>> = Vec::new();
        let mut right: Vec<Element<'a, Msg>> = Vec::new();
        match &d.body {
            Body::Image(i) => left.push(muted(
                t,
                fill(
                    tr("{w} × {h} px"),
                    &[("w", &i.width.to_string()), ("h", &i.height.to_string())],
                ),
            )),
            Body::Refused(_) => {}
            _ => {
                let enc = match (d.utf16, d.lossy) {
                    (true, true) => tr("UTF-16 (lossy)"),
                    (true, false) => tr("UTF-16"),
                    (false, true) => tr("UTF-8 (lossy)"),
                    (false, false) => tr("UTF-8"),
                };
                if d.kind != Kind::Binary {
                    left.push(muted(t, enc));
                }
                let n = match &d.body {
                    Body::Table(tb) => fill(tr("{n} rows"), &[("n", &tb.rows.len().to_string())]),
                    Body::Tree { .. } if self.mode == Mode::Rendered => fill(
                        tr("{n} values"),
                        &[(
                            "n",
                            &self.flat.as_ref().map_or(0, |f| f.nodes.len()).to_string(),
                        )],
                    ),
                    _ => fill(tr("{n} lines"), &[("n", &d.lines.len().to_string())]),
                };
                if d.kind == Kind::Binary {
                    return (
                        left,
                        vec![chip(
                            t,
                            fill(
                                tr("Binary file: the first {n} bytes as hex."),
                                &[("n", &d.bytes.min(super::HEX_BYTES).to_string())],
                            ),
                            Tone::Yellow,
                        )],
                    );
                }
                left.push(muted(t, n));
            }
        }
        let mut notes: Vec<String> = Vec::new();
        if d.truncated {
            notes.push(if self.tail {
                tr("Showing the end of the file.").to_owned()
            } else {
                fill(
                    tr("Only the first {size} are shown."),
                    &[(
                        "size",
                        &crate::modules::case::evidence_list::size_text(d.bytes as u64),
                    )],
                )
            });
        }
        if d.more_lines {
            notes.push(tr("More lines than the limit are not shown.").to_owned());
        }
        if d.cut_lines > 0 {
            notes.push(fill(
                tr("{n} long lines were cut."),
                &[("n", &d.cut_lines.to_string())],
            ));
        }
        if d.cut && !matches!(d.body, Body::Image(_)) {
            notes.push(tr("Parts of the file are not shown (limit).").to_owned());
        }
        if let Some(p) = &d.problem {
            notes.push(problem_text(d.kind, p.line, p.why));
        }
        if let Body::Tree {
            more_documents: true,
            ..
        } = &d.body
        {
            notes.push(tr("Only the first document is shown.").to_owned());
        }
        for n in notes {
            right.push(chip(t, n, Tone::Yellow));
        }
        (left, right)
    }

    /// The whole pane: frame (header, footer, focus ring) around the body. `wrap` makes the
    /// owner's message of ours; `sink` is the shell's.
    pub fn framed<'a, M: Clone + 'a>(
        &'a self,
        t: &Tokens,
        pane: patina_ids::PaneId,
        focused: bool,
        sink: crate::shell::split::Sink<'a, M>,
        wrap: impl Fn(Msg) -> M + Clone + 'a,
        extra_right: Vec<Element<'a, M>>,
    ) -> Element<'a, M> {
        let map = |v: Vec<Element<'a, Msg>>| -> Vec<Element<'a, M>> {
            v.into_iter().map(|e| e.map(wrap.clone())).collect()
        };
        let (footer_left, footer_right) = self.footer(t);
        crate::shell::pane_frame::pane_frame(
            t,
            crate::shell::pane_frame::Frame {
                pane,
                focused,
                left: map(self.header_left(t)),
                right: map(self.header_right(t))
                    .into_iter()
                    .chain(extra_right)
                    .collect(),
                more: false,
                body: self.body(t).map(wrap.clone()),
                footer_left: map(footer_left),
                footer_right: map(footer_right),
            },
            sink,
        )
    }

    /// The body: what the file shows.
    pub fn body<'a>(&'a self, t: &Tokens) -> Element<'a, Msg> {
        let centred = |s: String, c: iced::Color| -> Element<'a, Msg> {
            container(text(s).size(t.font.ui_size).color(c))
                .center(Length::Fill)
                .into()
        };
        let Some(d) = self.doc.as_deref() else {
            return match &self.phase {
                Phase::Failed(e) => centred(e.clone(), color(t.color.red_text)),
                _ if self.path.is_empty() => centred(
                    tr("Type the path of a file above and press Enter.").to_owned(),
                    color(t.color.text_muted),
                ),
                _ => centred(tr("Loading…").to_owned(), color(t.color.text_muted)),
            };
        };
        let inner: Element<'a, Msg> = match &d.body {
            Body::Refused(r) => centred(refusal_text(*r), color(t.color.text_muted)),
            Body::Image(i) => self.image_view(t, i),
            Body::Markdown(m) if self.mode == Mode::Rendered => md::view(self, m, t),
            _ => self.list(t, d),
        };
        let bar = self.search_bar(t);
        let body = match bar {
            Some(bar) => column![bar, inner].into(),
            None => inner,
        };
        mouse_area(body).on_release(Msg::Release).into()
    }

    fn image_view<'a>(&'a self, t: &Tokens, i: &crate::graphics::decode::Rgba) -> Element<'a, Msg> {
        let Some(h) = self.handle.clone() else {
            return space::vertical().into();
        };
        // Presentation mode: a picture can show as much as any text.
        if crate::present_view::generation().is_some() {
            return container(
                text(tr(crate::graphics::paint::HIDDEN_LABEL).to_owned())
                    .size(t.font.ui_size)
                    .color(color(t.color.text_muted)),
            )
            .center(Length::Fill)
            .into();
        }
        if self.fit {
            container(picture(h).content_fit(iced::ContentFit::ScaleDown))
                .padding(t.space.l)
                .center(Length::Fill)
                .into()
        } else {
            scrollable(
                picture(h)
                    .width(Length::Fixed(i.width as f32))
                    .height(Length::Fixed(i.height as f32)),
            )
            .direction(scrollable::Direction::Both {
                vertical: crate::theme::scrollbar(),
                horizontal: crate::theme::scrollbar(),
            })
            .style(crate::theme::scrollbar_style)
            .into()
        }
    }

    fn search_bar<'a>(&'a self, t: &Tokens) -> Option<Element<'a, Msg>> {
        let s = self.search.as_ref()?;
        let count = if s.query.trim().is_empty() {
            String::new()
        } else if s.hits.is_empty() {
            tr("No match").to_owned()
        } else {
            format!("{} / {}", s.at + 1, s.hits.len())
        };
        let input = crate::present_view::text_input(tr("Search"), &s.query)
            .id(self.input_id())
            .on_input(Msg::SearchInput)
            .on_submit(Msg::Step(true))
            .size(t.font.ui_size)
            .padding(Padding::from([t.space.s, t.space.m]));
        let (fill_c, line) = (color(t.color.pane_header), color(t.color.border));
        Some(
            container(
                row![
                    input,
                    muted(t, count),
                    outline_icon_button(t, Name::ChevronUp, tr("Previous match"), Msg::Step(false)),
                    outline_icon_button(t, Name::ChevronDown, tr("Next match"), Msg::Step(true)),
                    outline_icon_button(t, Name::Close, tr("Close search"), Msg::SearchClose),
                ]
                .spacing(t.space.s)
                .align_y(iced::Alignment::Center),
            )
            .padding(Padding::from([t.space.s, t.space.m]))
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(fill_c)),
                border: Border {
                    color: line,
                    width: 0.0,
                    radius: 0.0.into(),
                },
                ..container::Style::default()
            })
            .into(),
        )
    }

    /// The rows near the visible part between two spacers, in a scrollable of their own.
    fn list<'a>(&'a self, t: &Tokens, d: &'a Document) -> Element<'a, Msg> {
        let count = self.row_count();
        let p = pitch(t);
        let (_, y, h) = self.scroll;
        let h = if h > 0.0 { h } else { 900.0 };
        let first = ((y / p).floor() as usize).saturating_sub(20).min(count);
        let last = (((y + h) / p).ceil() as usize + 20).min(count).max(first);
        let gutter = self.gutter(d, t);
        let width = self.content_width(d, t, gutter);
        let hits: HashSet<usize> = self
            .search
            .as_ref()
            .map(|s| {
                s.hits
                    .iter()
                    .copied()
                    .filter(|&i| i >= first && i < last)
                    .collect()
            })
            .unwrap_or_default();
        let current = self.search.as_ref().and_then(|s| s.hits.get(s.at)).copied();
        let sel = self.sel.map(|(a, b)| (a.min(b), a.max(b)));
        let mut rows: Vec<Element<'a, Msg>> = Vec::with_capacity(last - first + 2);
        rows.push(
            space::vertical()
                .height(Length::Fixed(first as f32 * p))
                .into(),
        );
        for i in first..last {
            let selected = sel.is_some_and(|(a, b)| (a..=b).contains(&i));
            let zebra = matches!(d.body, Body::Table(_)) && self.mode == Mode::Rendered;
            let bg = if current == Some(i) {
                Some(with_alpha(t.color.yellow, 0.45))
            } else if hits.contains(&i) {
                Some(with_alpha(t.color.yellow, 0.2))
            } else if selected {
                Some(color(t.color.selected))
            } else if zebra && i == 0 {
                Some(color(t.color.pane_header))
            } else if zebra && i % 2 == 0 {
                Some(with_alpha(t.color.surface_raised, 0.35))
            } else {
                None
            };
            let inner = self.row(t, d, i, gutter);
            let cell = container(inner)
                .width(width)
                .height(Length::Fixed(p))
                .padding(Padding::from([0.0, t.space.l]))
                .align_y(iced::alignment::Vertical::Center)
                .style(move |_| container::Style {
                    background: bg.map(Background::Color),
                    ..container::Style::default()
                });
            rows.push(
                mouse_area(cell)
                    .on_press(Msg::Press(i))
                    .on_enter(Msg::Enter(i))
                    .into(),
            );
        }
        rows.push(
            space::vertical()
                .height(Length::Fixed((count - last) as f32 * p))
                .into(),
        );
        scrollable(column(rows).padding(Padding::from([t.space.s, 0.0])))
            .id(self.scroll_id())
            .direction(scrollable::Direction::Both {
                vertical: crate::theme::scrollbar(),
                horizontal: crate::theme::scrollbar(),
            })
            .on_scroll(|v| {
                let o = v.absolute_offset();
                Msg::Scrolled(o.x, o.y, v.bounds().height)
            })
            .style(crate::theme::scrollbar_style)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn content_width(&self, d: &Document, t: &Tokens, gutter: f32) -> Length {
        if self.wrap_active() {
            return Length::Fill;
        }
        let chars = match &d.body {
            Body::Table(tb) if self.mode == Mode::Rendered => {
                self.widths.iter().map(|w| w + 2).sum::<usize>()
                    + tb.columns.saturating_sub(self.widths.len())
            }
            Body::Tree { .. } if self.mode == Mode::Rendered => {
                self.flat.as_ref().map_or(80, |f| {
                    f.nodes
                        .iter()
                        .take(5000)
                        .map(|n| {
                            n.depth * 2
                                + n.key.as_ref().map_or(0, |k| k.chars().count() + 2)
                                + n.value.chars().count().min(200)
                        })
                        .max()
                        .unwrap_or(80)
                })
            }
            _ => d.lines.iter().map(|l| l.chars().count()).max().unwrap_or(0),
        };
        Length::Fixed((chars as f32 * cell(t) + gutter + 2.0 * t.space.l).max(self.width))
    }

    fn row<'a>(&'a self, t: &Tokens, d: &'a Document, i: usize, gutter: f32) -> Element<'a, Msg> {
        let size = t.font.mono_size;
        let mono = |s: String, c: iced::Color, bold: bool| -> Element<'a, Msg> {
            text(s)
                .font(mono_font(bold))
                .size(size)
                .color(c)
                .wrapping(plain_text::Wrapping::None)
                .into()
        };
        if self.lines_shown() {
            let (line, first, numbered) = if self.wrap_active() {
                let (l, at) = self.wrapped.get(i).copied().unwrap_or((0, 0));
                (l as usize, at as usize, at == 0)
            } else {
                (i, 0, true)
            };
            let raw = d.lines.get(line).map_or("", String::as_str);
            let shown = if first > 0 || self.wrap_active() {
                rows::chars_of(raw, first, self.wrap_cols)
            } else {
                raw.to_owned()
            };
            let no: Element<'a, Msg> = if d.kind == Kind::Binary {
                space::horizontal().width(Length::Fixed(0.0)).into()
            } else {
                container(mono(
                    if numbered {
                        (line + 1).to_string()
                    } else {
                        String::new()
                    },
                    color(t.color.text_muted),
                    false,
                ))
                .width(Length::Fixed(gutter))
                .align_x(iced::alignment::Horizontal::Right)
                .padding(Padding {
                    right: t.space.m,
                    ..Padding::ZERO
                })
                .into()
            };
            let body: Element<'a, Msg> = if d.kind == Kind::Log {
                log_line(t, &shown)
            } else {
                mono(shown, color(t.color.text), false)
            };
            return row![no, body].into();
        }
        match &d.body {
            Body::Tree { .. } => {
                let (Some(f), Some(&n)) = (self.flat.as_ref(), self.visible.get(i)) else {
                    return space::horizontal().into();
                };
                let node = &f.nodes[n];
                let indent = Length::Fixed(node.depth as f32 * 2.0 * cell(t));
                // The fold arrow and the leaf dot take the same width, so the keys line up.
                let side = t.font.mono_size;
                let arrow: Element<'a, Msg> = if node.container && node.end > n + 1 {
                    let open = !self.closed.contains(&n);
                    let name = if open {
                        Name::ChevronDown
                    } else {
                        Name::ChevronRight
                    };
                    button(crate::ui::icon::sized(
                        name,
                        side,
                        color(t.color.text_muted),
                    ))
                    .padding(0)
                    .style(|_, _| button::Style::default())
                    .on_press(Msg::Fold(n))
                    .into()
                } else {
                    container(mono("·".to_owned(), color(t.color.border_strong), false))
                        .center_x(Length::Fixed(side))
                        .into()
                };
                let mut r = row![space::horizontal().width(indent), arrow].spacing(t.space.s);
                if let Some(k) = &node.key {
                    r = r.push(mono(format!("{k}:"), color(t.color.info), false));
                }
                r.push(mono(node.value.clone(), tone_color(t, node.tone), false))
                    .into()
            }
            Body::Table(tb) => {
                let header = i == 0;
                let mut r = row![].spacing(0);
                let empty = String::new();
                for (c, w) in self.widths.iter().enumerate() {
                    let cell_text = tb.rows[i].get(c).unwrap_or(&empty);
                    let shown = fit(cell_text, *w);
                    r = r.push(
                        container(mono(
                            shown,
                            if header {
                                color(t.color.accent_text)
                            } else {
                                color(t.color.text)
                            },
                            header,
                        ))
                        .width(Length::Fixed((*w + 2) as f32 * cell(t))),
                    );
                }
                r.into()
            }
            _ => space::horizontal().into(),
        }
    }
}

/// `s` cut to `w` characters, with `…` when it was longer.
fn fit(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(w.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// A log line with addresses, hashes, URLs, timestamps and error words coloured as in the
/// terminal (`loghl`).
fn log_line<'a>(t: &Tokens, line: &str) -> Element<'a, Msg> {
    use crate::loghl::Kind as K;
    // masked as a whole, so that what presentation mode hides is not cut by a coloured part
    let line = crate::present_view::shown(line);
    let chars: Vec<char> = line.chars().collect();
    let found = crate::loghl::detect::find(&chars);
    let mut spans: Vec<iced::widget::text::Span<'a, (), iced::Font>> = Vec::new();
    let mut at = 0;
    let piece = |s: String| crate::present_view::span(s);
    for f in found {
        if f.range.start > at {
            spans.push(piece(chars[at..f.range.start].iter().collect()));
        }
        let c = match f.kind {
            K::Url => t.color.accent,
            K::Timestamp => t.color.text_muted,
            K::Ip => t.color.info,
            K::Hash => t.color.purple,
            K::Error => t.color.red,
        };
        spans.push(piece(chars[f.range.clone()].iter().collect()).color(color(c)));
        at = f.range.end;
    }
    if at < chars.len() {
        spans.push(piece(chars[at..].iter().collect()));
    }
    rich_text(spans)
        .font(TERMINAL_FONT)
        .size(t.font.mono_size)
        .color(color(t.color.text))
        .wrapping(plain_text::Wrapping::None)
        .into()
}

fn refusal_text(r: Refusal) -> String {
    match r {
        Refusal::Format(f) => fill(
            tr("{format} images are not shown: only PNG images can be shown."),
            &[("format", f)],
        ),
        Refusal::TooBig => fill(
            tr("The image is too large to show (at most {side} × {side} pixels)."),
            &[("side", &super::IMAGE_SIDE.to_string())],
        ),
        Refusal::Broken => tr("The image is damaged or cut off.").to_owned(),
    }
}

fn problem_text(kind: Kind, line: usize, why: super::tree::Why) -> String {
    use super::tree::Why;
    let what = match kind {
        Kind::Json => "JSON",
        Kind::Yaml => "YAML",
        _ => "",
    };
    let line = line.to_string();
    let reason = match why {
        Why::Syntax => tr("{what} is not valid (line {line}); shown as text."),
        Why::TooDeep => tr("{what} is nested too deeply (line {line}); shown as text."),
        Why::TooMany => tr("{what} has too many values (line {line}); shown as text."),
        Why::YamlReference => {
            tr("YAML anchors, aliases and tags are not followed (line {line}); shown as text.")
        }
        Why::YamlFeature => tr(
            "This YAML uses a feature that is not shown as a tree (line {line}); shown as text.",
        ),
    };
    fill(reason, &[("what", what), ("line", &line)])
}

#[cfg(test)]
pub(crate) mod shots;
#[cfg(test)]
mod tests;
