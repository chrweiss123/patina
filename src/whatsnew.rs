// SPDX-License-Identifier: GPL-3.0-or-later
//! "What's new": a resizable window over the app with the highlights of a version as cards
//! (a short text, an icon and a button that tries the feature), the full list of changes below
//! them and the earlier versions to page through. Shown once after an update (when the setting
//! allows) and on request from the command palette.
//!
//! * the rule for showing it at start ([`on_start`]) and the file that remembers the
//!   last version it was shown for (`last-seen-version` in the state folder, mode 600;
//!   not in the config file, which the user edits);
//! * the window's state, its keys and its view.
//!
//! The highlights are data (`whatsnew_data.rs`, English and German). The list of changes comes
//! from `CHANGELOG.md` (see `changelog.rs`) and is English only.

use crate::present_view::span;
use std::io::Write;
use std::path::Path;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{
    column, container, mouse_area, responsive, rich_text, row, scrollable, space, stack, Id,
};
use iced::{Alignment, Element, Length, Point, Size};

use crate::changelog::{self, Release, Style};
use crate::focus::{self, Scope, Spec};
use crate::fonts;
use crate::i18n::{self, tr};
use crate::overlay::{self, Place};
use crate::settings_ui::{self, Drag};
use crate::theme::{self, dim};
use crate::ui::{self, Hue, Kind};
use crate::whatsnew_data::{self, Action, Highlight, Notes};

pub use crate::updater::RELEASES_URL;

/// The remembered version, in the state folder.
pub const FILE_NAME: &str = "last-seen-version";
/// More than this is not a version.
const MAX_FILE_BYTES: u64 = 64;

// ---------------------------------------------------------------------------
// The remembered version
// ---------------------------------------------------------------------------

/// The version stored in `dir`, if there is a readable one. Anything odd (too long,
/// not a version, no file) means `None`.
pub fn read_last_seen(dir: &Path) -> Option<String> {
    let text = crate::config::read_bounded(&dir.join(FILE_NAME), MAX_FILE_BYTES).ok()??;
    let version = text.trim();
    (changelog::core_version(version).is_some()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')))
    .then(|| version.to_owned())
}

/// Stores `version` in the state folder `dir` (created with mode 700 if missing; a symbolic link
/// there is refused): written to a temporary file with mode 600, then renamed over the old one.
pub fn write_last_seen(dir: &Path, version: &str) -> std::io::Result<()> {
    crate::logging::write_state_file(&dir.join(FILE_NAME), true, |out| {
        out.write_all(format!("{version}\n").as_bytes())
    })
}

/// `releases` plus a stand-in for every version that has highlights but no changelog entry.
fn with_highlights(releases: &[Release]) -> Vec<Release> {
    let mut all = releases.to_vec();
    for notes in whatsnew_data::NOTES {
        if !all.iter().any(|r| r.version == notes.version) {
            all.push(Release {
                version: notes.version.to_owned(),
                date: notes.date.map(str::to_owned),
                sections: vec![changelog::Section {
                    kind: "Highlights".to_owned(),
                    items: vec![notes.title.to_owned()],
                }],
            });
        }
    }
    all
}

/// What start-up does about the card, without touching any file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartDecision {
    /// The releases to show (empty: no card).
    pub show: Vec<Release>,
    /// Whether the current version is to be remembered.
    pub remember: bool,
}

/// The rule for the card at start.
///
/// * A remembered version exists: show what is newer than it (nothing if it is the
///   current one), then remember the current version.
/// * Nothing remembered, but Patina has been used before (a config or session file
///   exists: an update from a version that did not remember it): show the current
///   version's notes once.
/// * Nothing remembered and nothing else either (the very first start): nothing is
///   new, show nothing; remember the version.
///
/// The version is remembered when the card is *shown* (not when it is dismissed), so
/// a card is never shown twice even if Patina is closed with it open.
pub fn decide(
    last_seen: Option<&str>,
    used_before: bool,
    current: &str,
    releases: &[Release],
) -> StartDecision {
    let remember = last_seen != Some(current);
    // A version with highlights counts even before its CHANGELOG entry is there.
    let releases = &with_highlights(releases);
    let show = match last_seen {
        Some(seen) => changelog::entries_since_in(releases, Some(seen), current),
        None if used_before => changelog::entries_since_in(releases, None, current),
        None => Vec::new(),
    };
    StartDecision { show, remember }
}

/// The start-up check: reads the remembered version from `dir`, decides and writes.
/// Without a folder nothing can be remembered, so nothing is shown. A failure to
/// write is logged and the card is shown anyway.
pub fn on_start(
    dir: Option<&Path>,
    used_before: bool,
    current: &str,
    releases: &[Release],
    wanted: bool,
) -> Vec<Release> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    let decision = decide(
        read_last_seen(dir).as_deref(),
        used_before,
        current,
        releases,
    );
    if decision.remember {
        if let Err(err) = write_last_seen(dir, current) {
            log::warn!(
                "could not remember the version for \"What's new\": {}",
                err.kind()
            );
        }
    }
    // The version is remembered either way: switching the setting on later shows the next update only.
    if wanted {
        decision.show
    } else {
        Vec::new()
    }
}

// ---------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------

/// `(year, month, day)` of a `YYYY-MM-DD` text.
pub fn iso_date(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim().split('-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, m, d): (u32, u32, u32) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then_some((y, m, d))
}

const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_DE: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];

/// "31. Dezember 2026" / "December 31, 2026"; a text that is no date is shown as it is.
pub fn long_date(text: &str, language: i18n::Lang) -> String {
    let Some((y, m, d)) = iso_date(text) else {
        return text.to_owned();
    };
    let at = (m - 1) as usize;
    match language {
        i18n::Lang::De => format!("{d}. {} {y}", MONTHS_DE[at]),
        i18n::Lang::En => format!("{} {d}, {y}", MONTHS_EN[at]),
    }
}

/// `YYYY-MM-DD` as `DD.MM.YYYY` (German) or unchanged (English).
fn short_date(text: &str, language: i18n::Lang) -> String {
    match (iso_date(text), language) {
        (Some((y, m, d)), i18n::Lang::De) => format!("{d:02}.{m:02}.{y}"),
        _ => text.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Close,
    /// The list was scrolled; carries the height of its visible part.
    Scrolled(f32),
    /// Show this entry of the version list.
    Select(usize),
    /// One version older (`1`) or newer (`-1`).
    Step(i32),
    /// The button of this highlight card of the shown version.
    Try(usize),
    /// The switch "show after updates".
    Auto(bool),
    /// The link to all releases.
    Releases,
    /// An edge or the corner of the window was pressed (or the mouse moved or was released
    /// during such a drag: the position in the app window and its size).
    DragStart(Drag),
    DragMove(Point, Size),
    DragEnd,
}

/// What a key does while the window is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCommand {
    Close,
    /// Lines (negative: up).
    Line(i32),
    /// Pages (negative: up).
    Page(i32),
    Home,
    End,
    /// Older (`1`, left arrow) or newer (`-1`, right arrow) version.
    Version(i32),
}

/// The window's keys: Esc and Enter close it, the arrow keys, Page Up/Down, Home and End
/// scroll, left and right page through the versions. Anything else is left to the focus ring
/// (Tab, Space).
pub fn key_command(key: &Key, modifiers: Modifiers) -> Option<KeyCommand> {
    if modifiers.control() || modifiers.alt() || modifiers.logo() {
        return None;
    }
    let Key::Named(named) = key else { return None };
    Some(match named {
        Named::Escape | Named::Enter => KeyCommand::Close,
        Named::ArrowUp => KeyCommand::Line(-1),
        Named::ArrowDown => KeyCommand::Line(1),
        Named::ArrowLeft => KeyCommand::Version(1),
        Named::ArrowRight => KeyCommand::Version(-1),
        Named::PageUp => KeyCommand::Page(-1),
        Named::PageDown => KeyCommand::Page(1),
        Named::Home => KeyCommand::Home,
        Named::End => KeyCommand::End,
        _ => return None,
    })
}

/// One version of the list: its highlights and its list of changes, either may be missing.
#[derive(Clone, Debug)]
pub struct Entry {
    pub version: String,
    pub date: Option<String>,
    pub release: Option<Release>,
    pub notes: Option<&'static Notes>,
}

/// The versions to page through, newest first: final releases up to `current` that have
/// highlights or changelog entries (`current` itself always counts).
pub fn entries(all: &[Release], current: &str) -> Vec<Entry> {
    let Some(current_core) = changelog::core_version(current) else {
        return Vec::new();
    };
    let mut found: Vec<((u64, u64, u64), Entry)> = Vec::new();
    let mut add = |version: &str, date: Option<&str>, release: Option<&Release>, notes| {
        let Some(core) = changelog::core_version(version) else {
            return;
        };
        let pre = version.contains(['-', '+']) && version != current;
        if pre || core > current_core {
            return;
        }
        if let Some((_, entry)) = found.iter_mut().find(|(c, _)| *c == core) {
            entry.release = entry.release.take().or_else(|| release.cloned());
            entry.notes = entry.notes.or(notes);
            entry.date = entry.date.take().or_else(|| date.map(str::to_owned));
            return;
        }
        found.push((
            core,
            Entry {
                version: version.trim_start_matches('v').to_owned(),
                date: date.map(str::to_owned),
                release: release.cloned(),
                notes,
            },
        ));
    };
    for release in all.iter().filter(|r| r.item_count() > 0) {
        add(
            &release.version,
            release.date.as_deref(),
            Some(release),
            whatsnew_data::notes_of(release.version.trim_start_matches('v')),
        );
    }
    for notes in whatsnew_data::NOTES {
        add(notes.version, notes.date, None, Some(notes));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, entry)| entry).collect()
}

/// The open window.
#[derive(Debug)]
pub struct State {
    entries: Vec<Entry>,
    selected: usize,
    /// The running version (marked "New" in the list).
    current: String,
    /// The setting "show after updates", as the switch shows it.
    auto: bool,
    pub scroll_id: Id,
    /// Height of the visible part of the page, once known.
    viewport: Option<f32>,
    /// The ring over the buttons, the switch and the links.
    pub focus: focus::Ring,
    /// The size the user gave the window at its edges (logical pixels); `None`: the preferred one.
    pub size: Option<Size>,
    /// A drag at an edge in progress.
    dragging: Option<Dragging>,
}

/// A drag in progress: what it resizes, the size it started from and the first cursor position.
#[derive(Clone, Copy, Debug)]
struct Dragging {
    kind: Drag,
    start: Option<Size>,
    from: Option<Point>,
}

/// The smallest window (design pixels) a drag leaves; a smaller app window makes it smaller still.
const MIN_SIZE: Size = Size::new(480.0, 360.0);

/// The size of the window in an app window of size `window`: the size the user gave it (`stored`)
/// or the preferred one (most of the app window, at most 1120 x 800), never smaller than
/// [`MIN_SIZE`] and never larger than the app window minus a margin.
pub fn panel_size(window: Size, stored: Option<Size>) -> Size {
    let margin = dim::scaled(24.0).min(window.width / 12.0);
    let room = Size::new(
        (window.width - 2.0 * margin).max(0.0),
        (window.height - 2.0 * margin).max(0.0),
    );
    let (width, height) = match stored {
        Some(size) => (size.width, size.height),
        None => (dim::scaled(1120.0), dim::scaled(800.0)),
    };
    Size::new(
        width.max(dim::scaled(MIN_SIZE.width)).min(room.width),
        height.max(dim::scaled(MIN_SIZE.height)).min(room.height),
    )
}

/// The size after a drag of `kind` by `delta`. The window stays centred, so an edge that follows
/// the mouse grows it by twice what the mouse moved.
fn dragged(kind: Drag, start: Size, delta: iced::Vector, window: Size) -> Size {
    let Drag::Resize { right, bottom } = kind else {
        return start;
    };
    let by = |on: bool, by: f32| if on { 2.0 * by } else { 0.0 };
    panel_size(
        window,
        Some(Size::new(
            start.width + by(right, delta.x),
            start.height + by(bottom, delta.y),
        )),
    )
}

/// Pixels per arrow key press, at 100 % interface size.
const LINE_STEP: f32 = 40.0;

impl State {
    /// The window for the running version `current`, with `all` the releases of the changelog.
    pub fn open(all: &[Release], current: &str, auto: bool) -> Self {
        let entries = entries(all, current);
        let selected = entries
            .iter()
            .position(|e| changelog::core_version(&e.version) == changelog::core_version(current))
            .unwrap_or(0);
        Self {
            entries,
            selected,
            current: current.to_owned(),
            auto,
            scroll_id: Id::unique(),
            viewport: None,
            focus: focus::Ring::default(),
            size: None,
            dragging: None,
        }
    }

    /// An edge is pressed: the drag starts from the current size.
    pub fn drag_start(&mut self, kind: Drag) {
        self.dragging = Some(Dragging {
            kind,
            start: self.size,
            from: None,
        });
    }

    /// The mouse moved during a drag, in an app window of size `window`.
    pub fn drag_move(&mut self, at: Point, window: Size) {
        let Some(drag) = &mut self.dragging else {
            return;
        };
        // The press carries no position: the first move is the anchor.
        match drag.from {
            None => drag.from = Some(at),
            Some(from) => {
                let start = panel_size(window, drag.start);
                self.size = Some(dragged(drag.kind, start, at - from, window));
            }
        }
    }

    pub fn drag_end(&mut self) {
        self.dragging = None;
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn shown(&self) -> Option<&Entry> {
        self.entries.get(self.selected)
    }

    pub fn set_auto(&mut self, on: bool) {
        self.auto = on;
    }

    /// Shows the entry at `index` (out of range: no change); true if the page changed.
    pub fn select(&mut self, index: usize) -> bool {
        if index >= self.entries.len() || index == self.selected {
            return false;
        }
        self.selected = index;
        // The ring is on a control of the page that is gone.
        self.focus.reset();
        true
    }

    /// One version older (`delta` 1) or newer (-1); true if the page changed.
    pub fn step(&mut self, delta: i32) -> bool {
        let last = self.entries.len().saturating_sub(1) as i64;
        let to = (self.selected as i64 + i64::from(delta)).clamp(0, last);
        self.select(to as usize)
    }

    /// What the button of highlight `index` of the shown version does.
    pub fn action(&self, index: usize) -> Option<Action> {
        let notes = self.shown()?.notes?;
        notes.highlights.get(index).map(|h| h.action)
    }

    pub fn set_viewport(&mut self, height: f32) {
        self.viewport = Some(height);
    }

    /// How far a scroll command moves (pixels, negative: up); `None` for Home and End.
    pub fn scroll_amount(&self, command: KeyCommand) -> Option<f32> {
        match command {
            KeyCommand::Line(lines) => Some(lines as f32 * dim::scaled(LINE_STEP)),
            // A page is a little less than the visible part, so one line of context stays.
            KeyCommand::Page(pages) => Some(
                pages as f32
                    * (self.viewport.unwrap_or(dim::scaled(300.0)) - dim::scaled(LINE_STEP))
                        .max(dim::scaled(LINE_STEP)),
            ),
            _ => None,
        }
    }
}

/// The section heading in the current language (headings of the Keep a Changelog
/// kinds are translated, others shown as written).
fn kind_label(kind: &str) -> String {
    match kind {
        "Highlights" => tr("Highlights").to_owned(),
        "Added" => tr("Added").to_owned(),
        "Changed" => tr("Changed").to_owned(),
        "Deprecated" => tr("Deprecated").to_owned(),
        "Removed" => tr("Removed").to_owned(),
        "Fixed" => tr("Fixed").to_owned(),
        "Security" => tr("Security").to_owned(),
        "Known limitations" => tr("Known limitations").to_owned(),
        other => other.to_owned(),
    }
}

/// One entry of the list of changes: a bullet and the text with its bold and code runs.
fn item_view<'a>(item: &str) -> Element<'a, Msg> {
    let look = ui::tokens();
    let c = &look.c;
    let spans: Vec<iced::widget::text::Span<'a, (), iced::Font>> = changelog::inline_runs(item)
        .into_iter()
        .map(|(run, style)| match style {
            Style::Plain => span(run).color(c.muted),
            Style::Bold => span(run).color(c.text).font(fonts::UI_SEMIBOLD),
            Style::Code => span(run)
                .color(c.text)
                .font(fonts::TERMINAL_FONT)
                .size(look.font.small),
        })
        .collect();
    let body = rich_text::<(), Msg, iced::Theme, iced::Renderer>(spans)
        .size(look.font.body)
        .width(Length::Fill);
    row![
        ui::label("•", look.font.body, c.accent.text).width(Length::Fixed(look.space.xl)),
        body
    ]
    .into()
}

fn changes_view<'a>(release: &Release) -> Element<'a, Msg> {
    let look = ui::tokens();
    let mut content = column![ui::label(
        tr("All changes in this version"),
        look.font.heading,
        look.c.text
    )
    .font(fonts::UI_SEMIBOLD)]
    .spacing(look.space.l);
    for section in &release.sections {
        let mut block = column![].spacing(look.space.s);
        if !section.kind.is_empty() {
            block = block.push(
                ui::label(
                    kind_label(&section.kind).to_uppercase(),
                    look.font.small,
                    look.c.muted,
                )
                .font(fonts::UI_MEDIUM),
            );
        }
        block = block
            .push(column(section.items.iter().map(|item| item_view(item))).spacing(look.space.xs));
        content = content.push(block);
    }
    content.into()
}

/// A highlight card: icon, title, text and the button that tries the feature.
fn card_view<'a>(index: usize, h: &Highlight) -> Element<'a, Msg> {
    let look = ui::tokens();
    let c = &look.c;
    let tone = h.hue.tone(&look);
    let tile = container(ui::icon(h.icon, 20.0, tone.text))
        .padding(look.space.s)
        .style(ui::style::boxed(tone.soft, tone.soft, 0.0, look.radius.l));
    let head = row![
        tile,
        ui::label(tr(h.title), look.font.heading, c.text)
            .font(fonts::UI_SEMIBOLD)
            .width(Length::Fill)
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center);
    let message = Msg::Try(index);
    let button = focus::control(
        ui::button_of(tr(h.button), Kind::Primary).on_press(message.clone()),
        Spec::press(Some(message)),
        look.radius.l,
    );
    container(
        column![
            head,
            ui::label(tr(h.text), look.font.body, c.muted),
            row![button]
        ]
        .spacing(look.space.m),
    )
    .padding(look.space.xl)
    .width(Length::Fill)
    .style(ui::style::boxed(c.card, c.border, 1.0, look.radius.xl))
    .into()
}

/// The cards in rows of `columns`; a short last row leaves room.
fn grid<'a>(cards: Vec<Element<'a, Msg>>, columns: usize, gap: f32) -> Element<'a, Msg> {
    let mut rows = column![].spacing(gap);
    let mut it = cards.into_iter().peekable();
    while it.peek().is_some() {
        let mut line = row![].spacing(gap);
        for _ in 0..columns {
            line = line.push(it.next().unwrap_or_else(|| space::horizontal().into()));
        }
        rows = rows.push(line);
    }
    rows.into()
}

/// A thin line between the parts of the window.
fn rule<'a>(vertical: bool) -> Element<'a, Msg> {
    let look = ui::tokens();
    let mut line = container(space::horizontal()).style(ui::style::boxed(
        look.c.divider,
        look.c.divider,
        0.0,
        0.0,
    ));
    line = if vertical {
        line.width(1).height(Length::Fill)
    } else {
        line.width(Length::Fill).height(1)
    };
    line.into()
}

impl State {
    fn sidebar(&self) -> Element<'_, Msg> {
        let look = ui::tokens();
        let c = &look.c;
        let language = i18n::language();
        let mut list = column![].spacing(look.space.xxs);
        for (i, entry) in self.entries.iter().enumerate() {
            let selected = i == self.selected;
            let mut top = row![ui::label(&entry.version, look.font.body, c.text)
                .font(fonts::UI_SEMIBOLD)
                .width(Length::Fill)]
            .align_y(Alignment::Center);
            if changelog::core_version(&entry.version) == changelog::core_version(&self.current) {
                top = top.push(ui::badge(tr("New"), Hue::Accent));
            }
            let mut body = column![top].spacing(look.space.xxs);
            if let Some(date) = &entry.date {
                body = body.push(ui::label(
                    short_date(date, language),
                    look.font.small,
                    c.muted,
                ));
            }
            let (fill_color, edge) = if selected {
                (c.accent.soft, c.accent.soft)
            } else {
                (iced::Color::TRANSPARENT, iced::Color::TRANSPARENT)
            };
            list = list.push(
                iced::widget::button(body)
                    .padding([look.space.s, look.space.m])
                    .width(Length::Fill)
                    .style(move |_, status| {
                        let hot = matches!(status, iced::widget::button::Status::Hovered);
                        let look = ui::tokens();
                        iced::widget::button::Style {
                            background: Some(
                                if hot && !selected {
                                    look.c.raised
                                } else {
                                    fill_color
                                }
                                .into(),
                            ),
                            text_color: look.c.text,
                            border: iced::Border {
                                color: edge,
                                width: 0.0,
                                radius: look.radius.l.into(),
                            },
                            shadow: iced::Shadow::default(),
                            snap: false,
                        }
                    })
                    .on_press(Msg::Select(i)),
            );
        }
        let content = column![
            ui::label(tr("Versions").to_uppercase(), look.font.small, c.muted)
                .font(fonts::UI_MEDIUM),
            scrollable(container(list).padding(iced::Padding {
                right: look.space.s,
                ..iced::Padding::ZERO
            }))
            .direction(theme::scroll_vertical())
            .height(Length::Fill)
        ]
        .spacing(look.space.m);
        container(content)
            .padding(look.space.l)
            .width(Length::Fixed(dim::scaled(230.0)))
            .height(Length::Fill)
            .style(ui::style::boxed(c.card, c.card, 0.0, 0.0))
            .into()
    }

    /// Previous/next version and the position, for a window too narrow for the list.
    fn stepper(&self) -> Element<'_, Msg> {
        let look = ui::tokens();
        let older = (self.selected + 1 < self.entries.len()).then_some(Msg::Step(1));
        let newer = (self.selected > 0).then_some(Msg::Step(-1));
        let shown = self.shown().map_or(String::new(), |e| e.version.clone());
        row![
            ui::icon_button(
                ui::Name::ChevronLeft,
                tr("Older version"),
                Kind::Secondary,
                older
            ),
            ui::label(
                format!("{shown}  ({}/{})", self.selected + 1, self.entries.len()),
                look.font.body,
                look.c.text,
            )
            .width(Length::Fill)
            .align_x(Alignment::Center),
            ui::icon_button(
                ui::Name::ChevronRight,
                tr("Newer version"),
                Kind::Secondary,
                newer
            ),
        ]
        .align_y(Alignment::Center)
        .into()
    }

    /// The page of the shown version.
    fn page(&self, width: f32) -> Element<'_, Msg> {
        let look = ui::tokens();
        let c = &look.c;
        let language = i18n::language();
        let Some(entry) = self.shown() else {
            return ui::EmptyState::new(ui::Name::Info, tr("No notes for this version")).into();
        };
        let mut meta = format!("Patina {}", entry.version);
        if let Some(date) = &entry.date {
            meta = format!("{meta} · {}", long_date(date, language));
        }
        let mut page = column![ui::label(meta, look.font.body, c.muted)].spacing(look.space.s);
        if let Some(notes) = entry.notes {
            page = page
                .push(ui::label(tr(notes.title), look.font.title, c.text).font(fonts::UI_SEMIBOLD))
                .push(ui::label(tr(notes.intro), look.font.body, c.muted));
            let columns = if width >= dim::scaled(620.0) { 2 } else { 1 };
            let cards = notes
                .highlights
                .iter()
                .enumerate()
                .map(|(i, h)| card_view(i, h))
                .collect();
            page = page.push(container(grid(cards, columns, look.space.l)).padding(
                iced::Padding {
                    top: look.space.m,
                    ..iced::Padding::ZERO
                },
            ));
        }
        if let Some(release) = &entry.release {
            page = page.push(container(changes_view(release)).padding(iced::Padding {
                top: look.space.xl,
                ..iced::Padding::ZERO
            }));
            if language != i18n::Lang::En {
                page = page.push(ui::label(
                    tr("The release notes are in English."),
                    look.font.small,
                    c.muted,
                ));
            }
        } else if entry.notes.is_none() {
            page = page.push(ui::label(
                tr("No notes for this version"),
                look.font.body,
                c.muted,
            ));
        }
        page.into()
    }

    fn panel(&self, width: f32, height: f32, anim: f32, shown: Option<usize>) -> Element<'_, Msg> {
        let look = ui::tokens();
        let c = &look.c;
        let wide = width >= dim::scaled(700.0);
        let list_width = if wide { dim::scaled(230.0) } else { 0.0 };
        // The controls register in the order of the Tab key: the cards, then the footer.
        let content = focus::scoped(Scope::WhatsNew, shown, || {
            let page_width = width - list_width - 2.0 * look.space.xxl;
            let mut main = column![].spacing(look.space.l);
            if !wide {
                main = main.push(self.stepper());
            }
            main = main.push(self.page(page_width));
            let scroll = scrollable(
                container(main)
                    .padding(iced::Padding {
                        right: look.space.l,
                        ..iced::Padding::ZERO
                    })
                    .width(Length::Fill),
            )
            .direction(theme::scroll_vertical())
            .id(self.scroll_id.clone())
            .on_scroll(|viewport| Msg::Scrolled(viewport.bounds().height))
            .height(Length::Fill);
            let main = container(scroll)
                .padding([look.space.xl, look.space.xxl])
                .width(Length::Fill)
                .height(Length::Fill);
            let body: Element<'_, Msg> = if wide {
                row![self.sidebar(), rule(true), main].into()
            } else {
                main.into()
            };

            let reg = focus::register_with_id(Spec::press(Some(Msg::Auto(!self.auto))));
            let auto = ui::toggle_labeled(
                tr("Show automatically after updates"),
                self.auto,
                reg.focused,
                Msg::Auto,
            );
            let releases = focus::control(
                ui::link_out(tr("All changes on GitHub"), Msg::Releases),
                Spec::press(Some(Msg::Releases)),
                look.radius.s,
            );
            let close = focus::control(
                ui::button_of(tr("Close"), Kind::Secondary).on_press(Msg::Close),
                Spec::press(Some(Msg::Close)),
                look.radius.l,
            );
            // A narrow window gets two lines, so the buttons keep their size.
            let footer: Element<'_, Msg> = if wide {
                row![auto, space::horizontal(), releases, close]
                    .spacing(look.space.l)
                    .align_y(Alignment::Center)
                    .into()
            } else {
                column![
                    auto,
                    row![releases, space::horizontal(), close].align_y(Alignment::Center)
                ]
                .spacing(look.space.s)
                .into()
            };
            let footer = container(footer).padding([look.space.m, look.space.xxl]);
            let header = container(
                row![
                    ui::label(tr("What's new"), look.font.heading, c.text)
                        .font(fonts::UI_SEMIBOLD)
                        .width(Length::Fill),
                    ui::icon_button(ui::Name::Close, tr("Close"), Kind::Ghost, Some(Msg::Close)),
                ]
                .align_y(Alignment::Center),
            )
            .padding([look.space.m, look.space.xxl]);
            column![header, rule(false), body, rule(false), footer]
        });
        let style = ui::style::boxed(c.window, c.border_strong, 1.0, look.radius.xl);
        let card = container(content)
            .width(Length::Fixed(width))
            .height(Length::Fixed(height))
            .style(move |theme| overlay::faded(style(theme), anim));
        container(stack![card, settings_ui::resize_edges(Msg::DragStart)])
            .width(Length::Fixed(width))
            .height(Length::Fixed(height))
            .into()
    }

    /// The modal window over the whole app: it takes most of the room (or the size the user gave
    /// it at its edges) and follows the size of the app window.
    pub fn view(&self, anim: f32, shown: Option<usize>) -> Element<'_, Msg> {
        responsive(move |window| {
            let size = panel_size(window, self.size);
            let layer = overlay::modal(
                self.panel(size.width, size.height, anim, shown),
                Place::Center,
                Some(Msg::Close),
                anim,
            );
            // Always there (the tree keeps its shape); it only listens during a drag, so the
            // mouse does not rebuild the window on every move.
            let area = mouse_area(layer);
            match self.dragging {
                Some(drag) => area
                    .on_move(move |at| Msg::DragMove(at, window))
                    .on_release(Msg::DragEnd)
                    .on_exit(Msg::DragEnd)
                    .interaction(drag.kind.interaction())
                    .into(),
                None => area.into(),
            }
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn releases() -> Vec<Release> {
        changelog::parse("## [0.6.0] - 2026-12-22\n### Added\n- six\n## [0.5.1] - 2026-12-21\n### Added\n- five\n## [0.4.0]\n### Fixed\n- four\n")
    }

    fn versions(releases: &[Release]) -> Vec<&str> {
        releases
            .iter()
            .map(|release| release.version.as_str())
            .collect()
    }

    fn temp_dir(tag: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::missing(tag)
    }

    #[test]
    fn the_rule_for_the_card_at_start() {
        let releases = releases();
        // Remembered and older: everything since.
        let decision = decide(Some("0.4.0"), true, "0.6.0", &releases);
        assert_eq!(versions(&decision.show), ["0.6.0", "0.5.1"]);
        assert!(decision.remember);
        // Remembered and the same: nothing, nothing to write.
        assert_eq!(
            decide(Some("0.6.0"), true, "0.6.0", &releases),
            StartDecision {
                show: Vec::new(),
                remember: false
            }
        );
        // Nothing remembered but used before (an update from an older Patina): the current notes.
        let decision = decide(None, true, "0.6.0", &releases);
        assert_eq!(versions(&decision.show), ["0.6.0"]);
        assert!(decision.remember);
        // The very first start: nothing is new.
        assert_eq!(
            decide(None, false, "0.6.0", &releases),
            StartDecision {
                show: Vec::new(),
                remember: true
            }
        );
        // A downgrade shows nothing but is remembered.
        assert_eq!(
            decide(Some("0.7.0"), true, "0.6.0", &releases),
            StartDecision {
                show: Vec::new(),
                remember: true
            }
        );
        // A remembered version that exists beats "used before": no current-only fallback.
        assert!(decide(Some("0.6.0"), false, "0.6.0", &releases)
            .show
            .is_empty());
    }

    #[test]
    fn the_remembered_version_is_a_private_file_and_survives_a_round_trip() {
        let dir = temp_dir("roundtrip");
        // The folder is created with mode 700, the file has mode 600.
        write_last_seen(&dir, "0.5.1").unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(FILE_NAME)), 0o600);
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.5.1"));
        write_last_seen(&dir, "0.6.0").unwrap();
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0"));
        assert_eq!(mode(&dir.join(FILE_NAME)), 0o600);
        // Nothing else is left in the folder.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // A looser file is made private again by the next write.
        std::fs::set_permissions(dir.join(FILE_NAME), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        write_last_seen(&dir, "0.6.0").unwrap();
        assert_eq!(mode(&dir.join(FILE_NAME)), 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_remembered_version_counts_as_none() {
        let dir = temp_dir("broken");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_last_seen(&dir), None, "no file");
        for content in [
            "",
            "\n",
            "garbage",
            "0.6",
            "0.6.0\n0.7.0",
            "0.6.0; rm -rf",
            "\u{0}0.6.0",
            &"9".repeat(500),
        ] {
            std::fs::write(dir.join(FILE_NAME), content).unwrap();
            assert_eq!(read_last_seen(&dir), None, "{content:?}");
        }
        std::fs::write(dir.join(FILE_NAME), [0xffu8, 0xfe, 0x00]).unwrap();
        assert_eq!(read_last_seen(&dir), None, "not text");
        std::fs::write(dir.join(FILE_NAME), "  0.6.0-rc1 \n").unwrap();
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0-rc1"));
        // A symbolic link in place of the temporary file is not followed.
        let target = dir.join("target");
        std::fs::write(&target, "keep").unwrap();
        let tmp = crate::config::next_temp_path(&dir.join(FILE_NAME));
        std::os::unix::fs::symlink(&target, &tmp).unwrap();
        write_last_seen(&dir, "0.6.0").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn on_start_reads_decides_and_writes() {
        let releases = releases();
        let dir = temp_dir("on-start");
        // First start ever: no card, the version is remembered.
        assert!(on_start(Some(&dir), false, "0.6.0", &releases, true).is_empty());
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0"));
        // Same version again: no card.
        assert!(on_start(Some(&dir), true, "0.6.0", &releases, true).is_empty());
        // An older version was remembered: the card, once.
        write_last_seen(&dir, "0.5.1").unwrap();
        assert_eq!(
            versions(&on_start(Some(&dir), true, "0.6.0", &releases, true)),
            ["0.6.0"]
        );
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0"));
        assert!(
            on_start(Some(&dir), true, "0.6.0", &releases, true).is_empty(),
            "shown once"
        );
        // An update from a version that did not remember anything.
        std::fs::remove_file(dir.join(FILE_NAME)).unwrap();
        assert_eq!(
            versions(&on_start(Some(&dir), true, "0.6.0", &releases, true)),
            ["0.6.0"]
        );
        // No folder: nothing can be remembered, nothing is shown.
        assert!(on_start(None, true, "0.6.0", &releases, true).is_empty());
        // A folder that cannot be written: the card is shown anyway, nothing panics.
        let blocked = dir.join(FILE_NAME).join("inside");
        assert_eq!(
            versions(&on_start(Some(&blocked), true, "0.6.0", &releases, true)),
            ["0.6.0"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_of_the_card() {
        let none = Modifiers::empty();
        let key = |named: Named| key_command(&Key::Named(named), none);
        assert_eq!(key(Named::Escape), Some(KeyCommand::Close));
        assert_eq!(key(Named::Enter), Some(KeyCommand::Close));
        assert_eq!(key(Named::ArrowUp), Some(KeyCommand::Line(-1)));
        assert_eq!(key(Named::ArrowDown), Some(KeyCommand::Line(1)));
        assert_eq!(key(Named::ArrowLeft), Some(KeyCommand::Version(1)));
        assert_eq!(key(Named::ArrowRight), Some(KeyCommand::Version(-1)));
        assert_eq!(key(Named::PageUp), Some(KeyCommand::Page(-1)));
        assert_eq!(key(Named::PageDown), Some(KeyCommand::Page(1)));
        assert_eq!(key(Named::Home), Some(KeyCommand::Home));
        assert_eq!(key(Named::End), Some(KeyCommand::End));
        assert_eq!(key(Named::Tab), None, "Tab belongs to the focus ring");
        assert_eq!(key(Named::Space), None);
        assert_eq!(
            key_command(&Key::Named(Named::ArrowDown), Modifiers::CTRL),
            None
        );
        assert_eq!(key_command(&Key::Character("a".into()), none), None);
    }

    #[test]
    fn scroll_steps_scale_with_the_page() {
        let mut state = State::open(&releases(), "0.6.0", true);
        assert_eq!(
            state.scroll_amount(KeyCommand::Line(1)),
            Some(dim::scaled(40.0))
        );
        assert_eq!(
            state.scroll_amount(KeyCommand::Line(-1)),
            Some(-dim::scaled(40.0))
        );
        assert_eq!(state.scroll_amount(KeyCommand::Home), None);
        let unknown = state.scroll_amount(KeyCommand::Page(1)).unwrap();
        assert!(unknown > 0.0);
        state.set_viewport(500.0);
        assert_eq!(
            state.scroll_amount(KeyCommand::Page(1)),
            Some(500.0 - dim::scaled(40.0))
        );
        assert_eq!(
            state.scroll_amount(KeyCommand::Page(-1)),
            Some(-(500.0 - dim::scaled(40.0)))
        );
        // A tiny viewport still moves.
        state.set_viewport(1.0);
        assert!(state.scroll_amount(KeyCommand::Page(1)).unwrap() >= dim::scaled(40.0));
    }

    #[test]
    fn the_window_builds_in_every_scheme_at_other_scales_and_in_german() {
        use crate::colors::{self, Scheme};
        let cases = crate::schemes::all_cases();
        for (scheme, percent) in cases {
            colors::set_scheme(scheme);
            theme::dim::set_ui_scale(percent);
            for language in [i18n::Lang::En, i18n::Lang::De] {
                i18n::set_language(language);
                for current in ["3.1.0", "3.0.0", "2.0.0"] {
                    let mut state = State::open(&changelog::embedded(), current, true);
                    for index in 0..state.entries().len().min(4) {
                        state.select(index);
                        let _ = state.view(1.0, None);
                        let _ = state.view(0.4, Some(0));
                    }
                }
                let _ = State::open(&[], "3.1.0", false).view(1.0, None);
                let _ = State::open(&[], "x", false).view(1.0, None);
            }
        }
        i18n::set_language(i18n::Lang::En);
        colors::set_scheme(Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }

    #[test]
    fn german_entries_exist() {
        i18n::set_language(i18n::Lang::De);
        assert_eq!(tr("What's new"), "Neuigkeiten");
        assert_eq!(kind_label("Added"), "Hinzugefügt");
        assert_eq!(kind_label("Fixed"), "Behoben");
        assert_eq!(kind_label("Highlights"), "Das Wichtigste");
        assert_eq!(kind_label("Known limitations"), "Bekannte Einschränkungen");
        assert_eq!(kind_label("Custom"), "Custom");
        i18n::set_language(i18n::Lang::En);
        assert_eq!(kind_label("Added"), "Added");
    }

    fn two() -> Vec<Release> {
        changelog::parse("## [3.0.0] - 2026-12-31\n### Added\n- a\n## [2.5.0] - 2026-12-30\n### Added\n- b\n## [2.5.0-rc.1]\n### Added\n- c\n## [2.0.0]\n### Fixed\n- d\n")
    }

    #[test]
    fn the_version_list_is_newest_first_final_only_and_merges_highlights() {
        let list = entries(&two(), "3.1.0");
        let versions: Vec<&str> = list.iter().map(|e| e.version.as_str()).collect();
        assert_eq!(versions, ["3.1.0", "3.0.0", "2.5.0", "2.0.0"]);
        // 3.1.0 has highlights only, 2.5.0 a list of changes only, 3.0.0 has both.
        assert!(list[0].notes.is_some() && list[0].release.is_none());
        assert!(list[1].notes.is_some() && list[1].release.is_some());
        assert!(list[2].notes.is_none() && list[2].release.is_some());
        // Nothing newer than the running version, no development builds.
        let versions: Vec<String> = entries(&two(), "3.0.0")
            .into_iter()
            .map(|e| e.version)
            .collect();
        assert_eq!(versions, ["3.0.0", "2.5.0", "2.0.0"]);
        assert!(entries(&two(), "garbage").is_empty());
    }

    #[test]
    fn the_window_opens_on_the_running_version_and_pages() {
        let mut state = State::open(&two(), "3.0.0", true);
        assert_eq!(state.shown().map(|e| e.version.as_str()), Some("3.0.0"));
        assert!(state.step(1));
        assert_eq!(state.shown().map(|e| e.version.as_str()), Some("2.5.0"));
        assert!(state.step(1) && !state.step(1), "stops at the oldest");
        assert!(
            state.step(-1) && state.step(-1) && !state.step(-1),
            "stops at the newest"
        );
        assert!(
            !state.select(99) && !state.select(0),
            "no change, no new page"
        );
        assert!(state.select(2));
        // Another page: the ring starts over.
        state.focus = focus::Ring::starting_at(3);
        state.select(1);
        assert_eq!(state.focus.current(), None);
        // An empty list pages nowhere.
        let mut none = State::open(&[], "x", true);
        assert!(!none.step(1) && none.shown().is_none() && none.action(0).is_none());
    }

    #[test]
    fn a_button_runs_its_action() {
        let state = State::open(&[], "3.1.0", true);
        let notes = whatsnew_data::notes_of("3.1.0").unwrap();
        for (i, h) in notes.highlights.iter().enumerate() {
            assert_eq!(state.action(i), Some(h.action));
        }
        assert_eq!(state.action(notes.highlights.len()), None);
    }

    #[test]
    fn dates_read_in_both_languages() {
        assert_eq!(iso_date("2026-12-31"), Some((2026, 12, 31)));
        for bad in [
            "",
            "2026-13-01",
            "2026-12",
            "26-12-31",
            "2026-12-31-1",
            "2026-1-3",
            "x-y-z",
        ] {
            assert_eq!(iso_date(bad), None, "{bad}");
        }
        assert_eq!(long_date("2026-12-31", i18n::Lang::De), "31. Dezember 2026");
        assert_eq!(long_date("2026-03-05", i18n::Lang::En), "March 5, 2026");
        assert_eq!(long_date("soon", i18n::Lang::En), "soon");
        assert_eq!(short_date("2026-12-31", i18n::Lang::De), "31.12.2026");
        assert_eq!(short_date("2026-12-31", i18n::Lang::En), "2026-12-31");
    }

    #[test]
    fn a_version_with_highlights_counts_before_its_changelog_entry() {
        // 3.1.0 has highlights in the program but no entry in this changelog.
        let decision = decide(Some("3.0.0"), true, "3.1.0", &two());
        assert_eq!(versions(&decision.show), ["3.1.0"]);
        // The first start shows nothing.
        assert!(decide(None, false, "3.1.0", &two()).show.is_empty());
    }

    #[test]
    fn the_size_is_the_preferred_one_until_the_user_gives_another_within_the_limits() {
        let window = Size::new(1400.0, 900.0);
        assert_eq!(panel_size(window, None), Size::new(1120.0, 800.0));
        let given = Some(Size::new(900.0, 500.0));
        assert_eq!(panel_size(window, given), Size::new(900.0, 500.0));
        // Too small: the minimum; too large: the app window minus the margin.
        assert_eq!(panel_size(window, Some(Size::new(10.0, 10.0))), MIN_SIZE);
        assert_eq!(
            panel_size(window, Some(Size::new(9999.0, 9999.0))),
            Size::new(1352.0, 852.0)
        );
        // A smaller app window makes even a given size smaller, and a tiny one the room.
        assert_eq!(
            panel_size(Size::new(700.0, 500.0), given),
            Size::new(652.0, 452.0)
        );
        assert_eq!(panel_size(Size::ZERO, given), Size::ZERO);
    }

    #[test]
    fn a_drag_at_the_edges_resizes_around_the_centre_and_is_clamped() {
        let window = Size::new(1400.0, 900.0);
        let mut state = State::open(&two(), "1.1.0", true);
        let drag = |state: &mut State, kind, by: (f32, f32)| {
            state.drag_start(kind);
            let from = Point::new(100.0, 100.0);
            state.drag_move(from, window);
            state.drag_move(Point::new(from.x + by.0, from.y + by.1), window);
            state.drag_end();
        };
        let corner = Drag::Resize {
            right: true,
            bottom: true,
        };
        // The anchor alone changes nothing; the edge follows the mouse (twice the move).
        state.drag_start(corner);
        state.drag_move(Point::new(5.0, 5.0), window);
        assert_eq!(state.size, None);
        state.drag_end();
        drag(&mut state, corner, (-100.0, -60.0));
        assert_eq!(state.size, Some(Size::new(920.0, 680.0)));
        // Only the right edge: the height stays.
        let right = Drag::Resize {
            right: true,
            bottom: false,
        };
        drag(&mut state, right, (-50.0, 999.0));
        assert_eq!(state.size, Some(Size::new(820.0, 680.0)));
        // Far too small and far too large.
        drag(&mut state, corner, (-5000.0, -5000.0));
        assert_eq!(state.size, Some(MIN_SIZE));
        drag(&mut state, corner, (5000.0, 5000.0));
        assert_eq!(state.size, Some(Size::new(1352.0, 852.0)));
        // A move without a drag, and the move drag of the settings panel, change nothing.
        let before = state.size;
        state.drag_move(Point::new(1.0, 1.0), window);
        state.drag_move(Point::new(300.0, 300.0), window);
        state.drag_start(Drag::Move);
        state.drag_move(Point::new(1.0, 1.0), window);
        state.drag_move(Point::new(300.0, 300.0), window);
        assert_eq!(state.size, before);
    }

    #[test]
    fn the_setting_keeps_the_window_from_opening_but_the_version_is_remembered() {
        let dir = temp_dir("not-wanted");
        write_last_seen(&dir, "3.0.0").unwrap();
        assert!(on_start(Some(&dir), true, "3.1.0", &two(), false).is_empty());
        assert_eq!(read_last_seen(&dir).as_deref(), Some("3.1.0"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
