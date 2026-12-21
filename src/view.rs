// SPDX-License-Identifier: GPL-3.0-or-later
//! Rendering of the terminal grid as an iced canvas: backgrounds, text,
//! cursor, selection and the mouse wheel (scrollback or forwarding to programs).

use std::sync::Arc;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{CursorShape, Rgb};
use iced::advanced::graphics::text::{font_system, Paragraph};
use iced::advanced::text::{Paragraph as _, Text as CoreText};
use iced::alignment::Vertical;
use iced::font::{Style, Weight};
use iced::keyboard;
use iced::mouse::{self, ScrollDelta};
use iced::widget::canvas::{self, Action, Cache, Event, Frame, Geometry, Program, Text};
use iced::widget::text::{Alignment, LineHeight, Shaping, Wrapping};
use iced::{Font, Pixels, Point, Rectangle, Renderer, Size, Theme};
use std::time::{Duration, Instant};

use crate::boxdraw;
use crate::colors::{self, dimmed, rgb_for_index, to_iced};
use crate::theme;
use crate::links;
use crate::menu;
use crate::search::{self, Highlight};
use crate::session::{Listener, PaneId};

/// Line height as a multiple of the font size.
const LINE_HEIGHT_FACTOR: f32 = 1.3;
/// Lines per mouse wheel notch.
const WHEEL_LINES: f32 = 3.0;
/// Longest interval between clicks for double and triple clicks.
const MULTI_CLICK_INTERVAL: Duration = Duration::from_millis(400);
/// Thickness of underlines and the beam cursor in pixels.
const LINE_THICKNESS: f32 = 1.5;

/// The default terminal font (bundled; see `fonts`).
pub const DEFAULT_FONT: Font = crate::fonts::TERMINAL_FONT;

/// Size of a grid cell in pixels together with its font and font size.
#[derive(Clone, Copy, Debug)]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    /// Family the text is drawn with (weight and style are set per cell).
    pub font: Font,
}

/// Loads the bundled fonts into the font system (once); they must be known before
/// the UI starts, otherwise a fallback font is measured.
fn load_bundled_fonts() {
    static FONTS_LOADED: std::sync::Once = std::sync::Once::new();
    FONTS_LOADED.call_once(|| {
        let mut fonts = font_system().write().expect("font system not poisoned");
        for bytes in crate::fonts::FONT_FILES {
            fonts.load_font(std::borrow::Cow::Borrowed(bytes));
        }
    });
}

/// Whether a font family with exactly this name is installed (or bundled).
fn family_installed(name: &str) -> bool {
    load_bundled_fonts();
    let mut fonts = font_system().write().expect("font system not poisoned");
    let found = fonts.raw().db().faces().any(|face| face.families.iter().any(|(family, _)| family == name));
    found
}

/// Maximum number of distinct family names kept for the lifetime of the program.
const MAX_INTERNED_FAMILIES: usize = 32;

type Interned = std::collections::HashMap<String, &'static str>;

/// `Font::with_name` needs a `'static` name. Names are leaked once and reused; the
/// number is bounded, so cycling through fonts cannot grow memory without limit.
/// `None` once the limit is reached for a new name.
fn intern_family(name: &str) -> Option<&'static str> {
    static NAMES: std::sync::Mutex<Option<Interned>> = std::sync::Mutex::new(None);
    let mut guard = NAMES.lock().ok()?;
    intern_in(guard.get_or_insert_with(Interned::new), name)
}

fn intern_in(names: &mut Interned, name: &str) -> Option<&'static str> {
    if let Some(known) = names.get(name) {
        return Some(known);
    }
    if names.len() >= MAX_INTERNED_FAMILIES {
        return None;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    names.insert(name.to_owned(), leaked);
    Some(leaked)
}

/// Measures the bundled font's cell size at `font_size`.
pub fn measure_cell(font_size: f32) -> CellMetrics {
    measure_font(DEFAULT_FONT, font_size).expect("bundled font can be measured")
}

/// Measures the cell size of an installed font family (`None`: the bundled font).
/// `None` as a result if the family is not installed, cannot be kept, or measures
/// to nonsense; the caller then falls back to the bundled font.
pub fn measure_family(family: Option<&str>, font_size: f32) -> Option<CellMetrics> {
    let Some(name) = family else {
        return Some(measure_cell(font_size));
    };
    if !family_installed(name) {
        return None;
    }
    measure_font(Font::with_name(intern_family(name)?), font_size)
}

/// Measures the cell size (width from 100 characters, more precise than one).
fn measure_font(font: Font, font_size: f32) -> Option<CellMetrics> {
    const SAMPLES: usize = 100;
    load_bundled_fonts();
    let sample = "M".repeat(SAMPLES);
    let paragraph = Paragraph::with_text(CoreText {
        content: sample.as_str(),
        bounds: Size::INFINITE,
        size: Pixels(font_size),
        line_height: LineHeight::default(),
        font,
        align_x: Alignment::Left,
        align_y: Vertical::Top,
        shaping: Shaping::Basic,
        wrapping: Wrapping::None,
    });
    let width = paragraph.min_bounds().width / SAMPLES as f32;
    if !width.is_finite() || width <= 0.0 {
        return None;
    }
    Some(CellMetrics { width, height: (font_size * LINE_HEIGHT_FACTOR).round(), font_size, font })
}

/// Messages from the view to the application.
#[derive(Debug, Clone)]
pub enum ViewEvent {
    /// The canvas has a new size.
    Resized(Size),
    /// Move the scrollback (positive = into the history).
    Scroll(i32),
    /// Send bytes to the shell (mouse wheel for programs in mouse mode).
    Write(Vec<u8>),
    /// Selection with the mouse.
    Select(Selecting),
    /// Middle click: paste the primary selection.
    PastePrimary,
    /// Ctrl+click on a URL.
    OpenLink(String),
    /// Right click: open the context menu at this window position.
    ContextMenu { position: Point },
}

/// Steps of a mouse selection.
#[derive(Debug, Clone)]
pub enum Selecting {
    Start { kind: SelectionType, point: GridPoint, side: Side },
    Update { point: GridPoint, side: Side },
    End,
}

/// Canvas for a terminal.
pub struct TerminalView<'a> {
    /// The pane shown. iced may hand this canvas the state of another tab's pane
    /// (pane grids of all tabs start with the same handles), so the state remembers it.
    pub pane: PaneId,
    pub term: &'a Arc<FairMutex<Term<Listener>>>,
    pub cache: &'a Cache,
    pub metrics: CellMetrics,
    pub focused: bool,
    /// Blink phase: `false` hides the cursor of the focused pane (see `terminal_settings`).
    pub cursor_visible: bool,
    /// Search matches to highlight.
    pub highlight: Highlight<'a>,
    /// The pane is left out of a broadcast: darker background, dimmed text.
    pub excluded: bool,
}

#[derive(Default)]
pub struct ViewState {
    /// Pane this state belongs to (`None`: not used yet).
    pane: Option<PaneId>,
    size: Size,
    dragging: bool,
    /// Cell and half of the last reported selection position (saves redraws).
    drag_cell: Option<(GridPoint, Side)>,
    /// Time, grid cell and count of the last click (for double/triple click).
    last_click: Option<(Instant, GridPoint, u8)>,
    /// Fractions of lines from scrolling that have not been applied yet.
    wheel_remainder: f32,
    /// Ctrl is held (URLs are then highlighted and clickable).
    ctrl: bool,
    /// Whether Shift is held (Shift+right click opens the menu even in mouse mode).
    shift: bool,
}

impl ViewState {
    /// Claims the state for `pane` and returns the size to report, if it is new.
    /// State left over from another pane is reset, so its size is reported again
    /// and its clicks and drags do not carry over; the modifiers stay, they are
    /// the keyboard's and not the pane's.
    fn track(&mut self, pane: PaneId, size: Size) -> Option<Size> {
        if self.pane != Some(pane) {
            *self = ViewState { pane: Some(pane), ctrl: self.ctrl, shift: self.shift, ..ViewState::default() };
        }
        if size != self.size && size.width >= 1.0 && size.height >= 1.0 {
            self.size = size;
            return Some(size);
        }
        None
    }
}

impl Program<ViewEvent> for TerminalView<'_> {
    type State = ViewState;

    fn update(
        &self,
        state: &mut ViewState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<ViewEvent>> {
        if let Some(size) = state.track(self.pane, bounds.size()) {
            return Some(Action::publish(ViewEvent::Resized(size)));
        }

        if let Event::Keyboard(keyboard_event) = event {
            let modifiers = match keyboard_event {
                keyboard::Event::ModifiersChanged(modifiers) => *modifiers,
                keyboard::Event::KeyPressed { modifiers, .. }
                | keyboard::Event::KeyReleased { modifiers, .. } => *modifiers,
            };
            state.shift = modifiers.shift();
            if state.ctrl != modifiers.control() {
                state.ctrl = modifiers.control();
                return Some(Action::request_redraw());
            }
            return None;
        }
        let Event::Mouse(mouse_event) = event else {
            return None;
        };
        match mouse_event {
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let position = cursor.position_in(bounds)?;
                // Ctrl+click on a URL opens it and does not start a selection.
                if state.ctrl {
                    if let Some(link) = self.link_under(position) {
                        return Some(Action::publish(ViewEvent::OpenLink(link.url)).and_capture());
                    }
                }
                let (point, side) = self.grid_position(position);
                let count = match state.last_click {
                    Some((at, last, count))
                        if at.elapsed() < MULTI_CLICK_INTERVAL && last == point =>
                    {
                        count % 3 + 1
                    }
                    _ => 1,
                };
                state.last_click = Some((Instant::now(), point, count));
                state.dragging = true;
                state.drag_cell = Some((point, side));
                let kind = match count {
                    1 => SelectionType::Simple,
                    2 => SelectionType::Semantic,
                    _ => SelectionType::Lines,
                };
                // The selection only becomes visible by dragging (or multi-click).
                return Some(
                    Action::publish(ViewEvent::Select(Selecting::Start { kind, point, side }))
                        .and_capture(),
                );
            }
            mouse::Event::CursorMoved { .. } if state.dragging => {
                // Keep dragging outside the canvas too; the position is clamped.
                let absolute = cursor.position()?;
                let position = Point::new(absolute.x - bounds.x, absolute.y - bounds.y);
                let cell = self.grid_position(position);
                if state.drag_cell == Some(cell) {
                    return None;
                }
                state.drag_cell = Some(cell);
                let (point, side) = cell;
                return Some(Action::publish(ViewEvent::Select(Selecting::Update { point, side })));
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) if state.dragging => {
                state.dragging = false;
                return Some(Action::publish(ViewEvent::Select(Selecting::End)));
            }
            mouse::Event::CursorMoved { .. } if state.ctrl => {
                // Keep the underline of the URL under the pointer up to date.
                return Some(Action::request_redraw());
            }
            mouse::Event::ButtonPressed(mouse::Button::Middle) if cursor.is_over(bounds) => {
                return Some(Action::publish(ViewEvent::PastePrimary).and_capture());
            }
            mouse::Event::ButtonPressed(mouse::Button::Right) if cursor.is_over(bounds) => {
                // Programs in mouse mode receive the right click themselves; Patina does not
                // report mouse clicks to programs yet, so nothing happens there without Shift.
                let mode = *self.term.lock().mode();
                if menu::opens_on_right_click(mode, state.shift) {
                    let position = cursor.position()?;
                    return Some(Action::publish(ViewEvent::ContextMenu { position }).and_capture());
                }
                return None;
            }
            _ => {}
        }

        let mouse::Event::WheelScrolled { delta } = mouse_event else {
            return None;
        };
        let position = cursor.position_in(bounds)?;
        let lines = match *delta {
            ScrollDelta::Lines { y, .. } => y * WHEEL_LINES,
            ScrollDelta::Pixels { y, .. } => y / self.metrics.height,
        };
        state.wheel_remainder += lines;
        let steps = state.wheel_remainder.trunc();
        state.wheel_remainder -= steps;
        if steps == 0.0 {
            return None;
        }

        let (mode, columns, lines) = {
            let term = self.term.lock();
            (*term.mode(), term.columns(), term.screen_lines())
        };
        let up = steps > 0.0;
        let count = steps.abs() as usize;
        let message = if mode.intersects(TermMode::MOUSE_MODE) {
            let (column, row) = report_cell(position, self.metrics, columns, lines);
            let report = mouse_wheel_report(up, column, row, mode.contains(TermMode::SGR_MOUSE));
            ViewEvent::Write(report.repeat(count))
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            // Alternate screen (less, vim): the mouse wheel becomes arrow keys.
            let arrow: &[u8] = match (up, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            ViewEvent::Write(arrow.repeat(count))
        } else {
            ViewEvent::Scroll(steps as i32)
        };
        Some(Action::publish(message).and_capture())
    }

    fn draw(
        &self,
        state: &ViewState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let geometry = self.cache.draw(renderer, bounds.size(), |frame| {
            let term = self.term.lock();
            paint(frame, &term, self.metrics, self.focused, self.cursor_visible, self.highlight, self.excluded);
        });
        let mut geometries = vec![geometry];
        // The underline lives in its own layer and does not need the cache.
        if state.ctrl {
            if let Some(link) = cursor.position_in(bounds).and_then(|p| self.link_under(p)) {
                let (offset, columns, lines) = {
                    let term = self.term.lock();
                    (term.grid().display_offset() as i32, term.columns(), term.screen_lines() as i32)
                };
                let mut frame = Frame::new(renderer, bounds.size());
                // A URL on a soft-wrapped line covers several rows; the visible ones get underlined.
                for (line, first, last) in link.rows(columns) {
                    let row = line + offset;
                    if !(0..lines).contains(&row) {
                        continue;
                    }
                    let x = first as f32 * self.metrics.width;
                    let width = (last - first + 1) as f32 * self.metrics.width;
                    let y = (row as f32 + 1.0) * self.metrics.height - LINE_THICKNESS - 1.0;
                    frame.fill_rectangle(Point::new(x, y), Size::new(width, LINE_THICKNESS), theme::tokens().link);
                }
                geometries.push(frame.into_geometry());
            }
        }
        geometries
    }

    fn mouse_interaction(
        &self,
        state: &ViewState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.ctrl && cursor.position_in(bounds).is_some_and(|p| self.link_under(p).is_some()) {
            mouse::Interaction::Pointer
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::default()
        }
    }
}

impl TerminalView<'_> {
    /// URL under a position in the canvas.
    fn link_under(&self, position: Point) -> Option<links::Link> {
        let term = self.term.lock();
        let offset = term.grid().display_offset() as i32;
        let column = (position.x / self.metrics.width).floor();
        let row = (position.y / self.metrics.height).floor();
        if column < 0.0 || row < 0.0 || column as usize >= term.columns() || row as usize >= term.screen_lines() {
            return None;
        }
        links::link_at(&term, row as i32 - offset, column as usize)
    }

    /// Grid cell and cell half for a position in the canvas.
    /// Positions outside are clamped to the edge.
    fn grid_position(&self, position: Point) -> (GridPoint, Side) {
        let term = self.term.lock();
        let columns = term.columns();
        let lines = term.screen_lines();
        let offset = term.grid().display_offset() as i32;
        let (width, height) = (self.metrics.width, self.metrics.height);

        let column = ((position.x / width).floor().max(0.0) as usize).min(columns - 1);
        let row = ((position.y / height).floor().max(0.0) as usize).min(lines - 1);
        let side = if position.x >= columns as f32 * width {
            Side::Right
        } else if position.x < 0.0 || position.x.rem_euclid(width) < width / 2.0 {
            Side::Left
        } else {
            Side::Right
        };
        (GridPoint::new(Line(row as i32 - offset), Column(column)), side)
    }
}

/// Cell for a mouse report (column and row start at 1). The canvas can be up to
/// a cell larger than the grid, so the position is clamped to the grid.
fn report_cell(position: Point, metrics: CellMetrics, columns: usize, lines: usize) -> (usize, usize) {
    let cell = |at: f32, size: f32, count: usize| ((at / size).floor().max(0.0) as usize).min(count.max(1) - 1) + 1;
    (cell(position.x, metrics.width, columns), cell(position.y, metrics.height, lines))
}

/// Whether the cursor at this screen row and column lies inside the grid.
fn cursor_on_screen(row: i32, col: usize, lines: usize, columns: usize) -> bool {
    (0..lines as i32).contains(&row) && col < columns
}

/// Whether the cursor (on a wide character: two cells) covers this cell.
fn cursor_covers(cursor: (i32, usize), wide: bool, row: i32, col: usize) -> bool {
    row == cursor.0 && (col == cursor.1 || (wide && col == cursor.1 + 1))
}

/// Mouse wheel report for programs in mouse mode (column and row start at 1).
fn mouse_wheel_report(up: bool, column: usize, row: usize, sgr: bool) -> Vec<u8> {
    let button = if up { 64 } else { 65 };
    if sgr {
        format!("\x1b[<{button};{column};{row}M").into_bytes()
    } else {
        // Classic format: values offset by 32, at most one byte.
        let byte = |v: usize| (32 + v).min(255) as u8;
        vec![0x1b, b'[', b'M', byte(button), byte(column), byte(row)]
    }
}

/// Draws the visible terminal content.
fn paint(
    frame: &mut Frame,
    term: &Term<Listener>,
    metrics: CellMetrics,
    focused: bool,
    cursor_visible: bool,
    highlight: Highlight<'_>,
    excluded: bool,
) {
    let content = term.renderable_content();
    let overrides = content.colors;
    let default_bg = rgb_for_index(257, overrides);
    let offset = content.display_offset as i32;
    let cursor = content.cursor;
    let cursor_row = cursor.point.line.0 + offset;
    let cursor_col = cursor.point.column.0;
    // A wide character (CJK, emoji) takes two cells; the cursor covers both.
    let cursor_wide = term.grid()[cursor.point].flags.contains(Flags::WIDE_CHAR);
    // In the "off" phase of blinking the focused pane shows no cursor at all.
    let blink_hidden = focused && !cursor_visible;
    let block_cursor = focused && !blink_hidden && cursor.shape == CursorShape::Block;

    let base = if excluded { theme::tokens().pane_excluded } else { to_iced(default_bg) };
    frame.fill_rectangle(Point::ORIGIN, frame.size(), base);

    let mut marks = highlight.visible(-offset, term.screen_lines() as i32 - 1 - offset);
    let mut painter = RowPainter::new(metrics, default_bg);
    for indexed in content.display_iter {
        let row = indexed.point.line.0 + offset;
        if row < 0 {
            continue;
        }
        if painter.row != row {
            painter.finish_row(frame);
            painter.row = row;
        }
        let cell = &indexed.cell;
        let col = indexed.point.column.0;
        let flags = cell.flags;

        let mut fg = colors::resolve(cell.fg, overrides);
        let mut bg = colors::resolve(cell.bg, overrides);
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if flags.contains(Flags::DIM) || excluded {
            fg = dimmed(fg);
        }
        if content.selection.is_some_and(|s| s.contains(indexed.point)) {
            bg = colors::palette().selection;
        }
        if let Some(kind) = marks.kind_at(indexed.point.line.0, col) {
            (fg, bg) = search::match_colors(kind, fg);
        }
        if block_cursor && cursor_covers((cursor_row, cursor_col), cursor_wide, row, col) {
            fg = default_bg;
            bg = rgb_for_index(258, overrides);
        }
        if flags.contains(Flags::HIDDEN) {
            fg = bg;
        }

        painter.push_background(frame, col, bg);

        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let style = TextStyle {
            fg,
            bold: flags.intersects(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
        };
        let extra = cell.zerowidth();
        match cell.c {
            ' ' | '\0' => painter.push_space(),
            c if c.is_ascii_graphic() && extra.is_none() => painter.push_char(frame, col, c, style),
            c if painter.draw_box(frame, col, c, fg) => {}
            c => {
                let mut text = String::from(c);
                text.extend(extra.into_iter().flatten());
                painter.draw_text(frame, col, text, style, Shaping::Advanced);
            }
        }
        if flags.intersects(Flags::ALL_UNDERLINES) {
            painter.line(frame, col, metrics.height - LINE_THICKNESS - 1.0, fg);
        }
        if flags.contains(Flags::STRIKEOUT) {
            painter.line(frame, col, metrics.height / 2.0, fg);
        }
    }
    painter.finish_row(frame);

    // Cursor shapes that do not color the cell (the focused block is handled above).
    // The canvas can be up to a cell larger than the grid: no cursor in that strip
    // when the cursor row is scrolled out of view.
    let on_screen = cursor_on_screen(cursor_row, cursor_col, term.screen_lines(), term.columns());
    if on_screen && !blink_hidden && cursor.shape != CursorShape::Hidden {
        let color = to_iced(rgb_for_index(258, overrides));
        let origin = Point::new(cursor_col as f32 * metrics.width, cursor_row as f32 * metrics.height);
        let cells = if cursor_wide { 2.0 } else { 1.0 };
        let cell = Size::new(cells * metrics.width, metrics.height);
        match cursor.shape {
            CursorShape::Block if focused => {}
            CursorShape::Block | CursorShape::HollowBlock => {
                let path = canvas::Path::rectangle(origin, cell);
                frame.stroke(&path, canvas::Stroke::default().with_color(color).with_width(1.0));
            }
            CursorShape::Underline => {
                let at = Point::new(origin.x, origin.y + metrics.height - LINE_THICKNESS);
                frame.fill_rectangle(at, Size::new(cell.width, LINE_THICKNESS), color);
            }
            CursorShape::Beam => {
                frame.fill_rectangle(origin, Size::new(LINE_THICKNESS, metrics.height), color);
            }
            CursorShape::Hidden => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct TextStyle {
    fg: Rgb,
    bold: bool,
    italic: bool,
}

struct TextRun {
    start_col: usize,
    text: String,
    style: TextStyle,
}

/// Collects the cells of a row into background and text runs, so only a few
/// draw commands are needed.
struct RowPainter {
    metrics: CellMetrics,
    default_bg: Rgb,
    row: i32,
    /// (first column, count, color) of the open background run.
    background: Option<(usize, usize, Rgb)>,
    run: Option<TextRun>,
}

impl RowPainter {
    fn new(metrics: CellMetrics, default_bg: Rgb) -> Self {
        Self { metrics, default_bg, row: -1, background: None, run: None }
    }

    fn y(&self) -> f32 {
        self.row as f32 * self.metrics.height
    }

    fn push_background(&mut self, frame: &mut Frame, col: usize, bg: Rgb) {
        if let Some((start, len, color)) = &mut self.background {
            if *color == bg && *start + *len == col {
                *len += 1;
                return;
            }
        }
        self.flush_background(frame);
        if bg != self.default_bg {
            self.background = Some((col, 1, bg));
        }
    }

    fn flush_background(&mut self, frame: &mut Frame) {
        if let Some((start, len, color)) = self.background.take() {
            let at = Point::new(start as f32 * self.metrics.width, self.y());
            // Overlap slightly so no hairlines appear between cells.
            let size = Size::new(len as f32 * self.metrics.width + 0.5, self.metrics.height);
            frame.fill_rectangle(at, size, to_iced(color));
        }
    }

    /// Spaces stay in the run so words are not drawn individually.
    fn push_space(&mut self) {
        if let Some(run) = &mut self.run {
            run.text.push(' ');
        }
    }

    fn push_char(&mut self, frame: &mut Frame, col: usize, c: char, style: TextStyle) {
        if self.run.as_ref().is_some_and(|run| run.style != style) {
            self.flush_run(frame);
        }
        self.run
            .get_or_insert_with(|| TextRun { start_col: col, text: String::new(), style })
            .text
            .push(c);
    }

    fn flush_run(&mut self, frame: &mut Frame) {
        if let Some(run) = self.run.take() {
            let text = run.text.trim_end().to_owned();
            if !text.is_empty() {
                self.draw_text(frame, run.start_col, text, run.style, Shaping::Basic);
            }
        }
    }

    /// Draws text starting at a column; an open run is flushed first.
    fn draw_text(
        &mut self,
        frame: &mut Frame,
        col: usize,
        content: String,
        style: TextStyle,
        shaping: Shaping,
    ) {
        self.flush_run(frame);
        let font = Font {
            weight: if style.bold { Weight::Bold } else { Weight::Normal },
            style: if style.italic { Style::Oblique } else { Style::Normal },
            ..self.metrics.font
        };
        frame.fill_text(Text {
            content,
            position: Point::new(col as f32 * self.metrics.width, self.y()),
            max_width: f32::INFINITY,
            color: to_iced(style.fg),
            size: Pixels(self.metrics.font_size),
            line_height: LineHeight::Absolute(Pixels(self.metrics.height)),
            font,
            align_x: Alignment::Left,
            align_y: Vertical::Top,
            shaping,
        });
    }

    /// Draws box-drawing and block characters itself; `false` if `c` is neither.
    fn draw_box(&mut self, frame: &mut Frame, col: usize, c: char, fg: Rgb) -> bool {
        if !('\u{2500}'..='\u{259f}').contains(&c) {
            return false;
        }
        // An open text run must not continue across this character.
        self.flush_run(frame);
        let (x, y) = (col as f32 * self.metrics.width, self.y());
        boxdraw::draw(frame, c, x, y, self.metrics.width, self.metrics.height, to_iced(fg))
    }

    /// Horizontal line across a cell (underline, strikethrough).
    fn line(&self, frame: &mut Frame, col: usize, dy: f32, color: Rgb) {
        let at = Point::new(col as f32 * self.metrics.width, self.y() + dy);
        frame.fill_rectangle(at, Size::new(self.metrics.width, LINE_THICKNESS), to_iced(color));
    }

    fn finish_row(&mut self, frame: &mut Frame) {
        self.flush_background(frame);
        self.flush_run(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_report_formats() {
        assert_eq!(mouse_wheel_report(true, 5, 7, true), b"\x1b[<64;5;7M".to_vec());
        assert_eq!(mouse_wheel_report(false, 5, 7, false), vec![0x1b, b'[', b'M', 97, 37, 39]);
    }

    fn metrics() -> CellMetrics {
        CellMetrics { width: 10.0, height: 20.0, font_size: 14.0, font: DEFAULT_FONT }
    }

    #[test]
    fn mouse_reports_stay_inside_the_grid() {
        let m = metrics();
        assert_eq!(report_cell(Point::new(0.0, 0.0), m, 80, 24), (1, 1));
        assert_eq!(report_cell(Point::new(45.0, 61.0), m, 80, 24), (5, 4));
        // The strip right of and below the grid belongs to the last column and row.
        assert_eq!(report_cell(Point::new(805.0, 485.0), m, 80, 24), (80, 24));
        assert_eq!(report_cell(Point::new(5000.0, 5000.0), m, 80, 24), (80, 24));
        assert_eq!(report_cell(Point::new(-3.0, -3.0), m, 80, 24), (1, 1));
    }

    #[test]
    fn cursor_outside_the_grid_is_not_drawn() {
        assert!(cursor_on_screen(0, 0, 24, 80));
        assert!(cursor_on_screen(23, 79, 24, 80));
        assert!(!cursor_on_screen(24, 0, 24, 80), "leftover strip below the grid");
        assert!(!cursor_on_screen(-1, 0, 24, 80), "scrolled out at the top");
        assert!(!cursor_on_screen(5, 80, 24, 80));
    }

    #[test]
    fn cursor_on_a_wide_character_covers_both_cells() {
        let term = crate::search::tests::term_with(3, 10, "a\u{4e2d}\x1b[1;2H");
        let point = term.renderable_content().cursor.point;
        assert_eq!(point.column.0, 1);
        assert!(term.grid()[point].flags.contains(Flags::WIDE_CHAR));
        assert!(cursor_covers((0, 1), true, 0, 1));
        assert!(cursor_covers((0, 1), true, 0, 2));
        assert!(!cursor_covers((0, 1), false, 0, 2));
        assert!(!cursor_covers((0, 1), true, 1, 2));
        // Cursor placed on the spacer half: alacritty moves it onto the character.
        let term = crate::search::tests::term_with(3, 10, "a\u{4e2d}\x1b[1;3H");
        assert_eq!(term.renderable_content().cursor.point.column.0, 1);
    }

    #[test]
    fn view_state_from_another_pane_is_reset() {
        let size = Size::new(800.0, 480.0);
        let mut state = ViewState::default();
        assert_eq!(state.track(1, size), Some(size));
        assert_eq!(state.track(1, size), None);
        state.dragging = true;
        state.last_click = Some((Instant::now(), GridPoint::new(Line(0), Column(0)), 1));
        state.ctrl = true;
        // Same size, but another pane (another tab reusing the widget tree).
        assert_eq!(state.track(2, size), Some(size));
        assert!(!state.dragging && state.last_click.is_none());
        assert!(state.ctrl, "modifiers belong to the keyboard");
        // Too small: no report, but the pane is claimed.
        let mut state = ViewState::default();
        assert_eq!(state.track(3, Size::new(0.0, 0.0)), None);
        assert_eq!(state.track(3, size), Some(size));
    }

    #[test]
    fn interned_family_names_are_reused_and_bounded() {
        let mut names = Interned::new();
        let first = intern_in(&mut names, "Family 0").unwrap();
        assert!(std::ptr::eq(first, intern_in(&mut names, "Family 0").unwrap()), "same name, same string");
        for n in 1..MAX_INTERNED_FAMILIES {
            assert!(intern_in(&mut names, &format!("Family {n}")).is_some());
        }
        assert!(intern_in(&mut names, "One too many").is_none());
        assert!(intern_in(&mut names, "Family 0").is_some(), "known names keep working");
    }

    #[test]
    fn unknown_families_do_not_measure() {
        assert!(measure_family(Some("No Such Family 4711"), 14.0).is_none());
        let default = measure_family(None, 14.0).unwrap();
        assert!(default.width > 0.0 && default.height > 0.0);
        let named = measure_family(Some("JetBrains Mono"), 14.0).unwrap();
        assert_eq!(named.width, default.width);
        // DejaVu Sans Mono stays selectable by name and has its own cell width.
        let dejavu = measure_family(Some("DejaVu Sans Mono"), 14.0).unwrap();
        assert!(dejavu.width > default.width, "DejaVu {} vs JetBrains Mono {}", dejavu.width, default.width);
    }
}
