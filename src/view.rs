// SPDX-License-Identifier: GPL-3.0-or-later
//! Darstellung des Terminal-Rasters als iced-Canvas: Hintergründe, Text,
//! Cursor, Auswahl sowie Mausrad (Scrollback bzw. Weitergabe an Programme).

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
use crate::links;
use crate::menu;
use crate::search::{self, Highlight};
use crate::session::Listener;

/// Standard-Schriftgröße in logischen Pixeln.
pub const DEFAULT_FONT_SIZE: f32 = 14.0;
/// Grenzen und Schrittweite der Schriftgröße beim Zoomen.
pub const MIN_FONT_SIZE: f32 = 8.0;
pub const MAX_FONT_SIZE: f32 = 32.0;
/// Zeilenhöhe als Vielfaches der Schriftgröße.
const LINE_HEIGHT_FACTOR: f32 = 1.3;
/// Zeilen pro Mausrad-Raste.
const WHEEL_LINES: f32 = 3.0;
/// Größter Abstand zwischen Klicks für Doppel- und Dreifachklick.
const MULTI_CLICK_INTERVAL: Duration = Duration::from_millis(400);
/// Dicke von Unterstreichung und Strich-/Beam-Cursor in Pixeln.
const LINE_THICKNESS: f32 = 1.5;

/// Mitgelieferte Schrift (siehe `assets/fonts`), damit Darstellung und Zellmaße überall gleich sind.
pub const FONT_FILES: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/DejaVuSansMono.ttf"),
    include_bytes!("../assets/fonts/DejaVuSansMono-Bold.ttf"),
    include_bytes!("../assets/fonts/DejaVuSansMono-Oblique.ttf"),
    include_bytes!("../assets/fonts/DejaVuSansMono-BoldOblique.ttf"),
];
const FONT: Font = Font::with_name("DejaVu Sans Mono");

/// Größe einer Rasterzelle in Pixeln samt der zugehörigen Schriftgröße.
#[derive(Clone, Copy, Debug)]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
}

/// Misst die Zellgröße der Schrift (Breite aus 100 Zeichen, genauer als eins).
pub fn measure_cell(font_size: f32) -> CellMetrics {
    const SAMPLES: usize = 100;
    // Die Schrift muss schon vor dem Start der Oberfläche bekannt sein, sonst wird
    // mit einer Ersatzschrift gemessen. Einmal laden genügt.
    static FONTS_LOADED: std::sync::Once = std::sync::Once::new();
    FONTS_LOADED.call_once(|| {
        let mut fonts = font_system().write().expect("Schriftsystem nicht gesperrt");
        for bytes in FONT_FILES {
            fonts.load_font(std::borrow::Cow::Borrowed(bytes));
        }
    });
    let sample = "M".repeat(SAMPLES);
    let paragraph = Paragraph::with_text(CoreText {
        content: sample.as_str(),
        bounds: Size::INFINITE,
        size: Pixels(font_size),
        line_height: LineHeight::default(),
        font: FONT,
        align_x: Alignment::Left,
        align_y: Vertical::Top,
        shaping: Shaping::Basic,
        wrapping: Wrapping::None,
    });
    CellMetrics {
        width: paragraph.min_bounds().width / SAMPLES as f32,
        height: (font_size * LINE_HEIGHT_FACTOR).round(),
        font_size,
    }
}

/// Meldungen der Ansicht an die Anwendung.
#[derive(Debug, Clone)]
pub enum ViewEvent {
    /// Die Zeichenfläche hat eine neue Größe.
    Resized(Size),
    /// Scrollback verschieben (positiv = in den Verlauf).
    Scroll(i32),
    /// Bytes an die Shell senden (Mausrad für Programme mit Mausmodus).
    Write(Vec<u8>),
    /// Auswahl mit der Maus.
    Select(Selecting),
    /// Mittelklick: Primary-Selection einfügen.
    PastePrimary,
    /// Strg+Klick auf eine Adresse.
    OpenLink(String),
    /// Rechtsklick: Kontextmenü an dieser Fensterposition öffnen.
    ContextMenu { position: Point },
}

/// Schritte einer Mausauswahl.
#[derive(Debug, Clone)]
pub enum Selecting {
    Start { kind: SelectionType, point: GridPoint, side: Side },
    Update { point: GridPoint, side: Side },
    End,
}

/// Zeichenfläche für ein Terminal.
pub struct TerminalView<'a> {
    pub term: &'a Arc<FairMutex<Term<Listener>>>,
    pub cache: &'a Cache,
    pub metrics: CellMetrics,
    pub focused: bool,
    /// Treffer der Suche zum Einfärben.
    pub highlight: Highlight<'a>,
}

#[derive(Default)]
pub struct ViewState {
    size: Size,
    dragging: bool,
    /// Zelle und Hälfte der letzten gemeldeten Auswahlposition (spart Neuzeichnen).
    drag_cell: Option<(GridPoint, Side)>,
    /// Zeitpunkt, Rasterzelle und Anzahl des letzten Klicks (für Doppel-/Dreifachklick).
    last_click: Option<(Instant, GridPoint, u8)>,
    /// Noch nicht ausgewertete Bruchteile von Zeilen beim Scrollen.
    wheel_remainder: f32,
    /// Strg ist gedrückt (Adressen werden dann hervorgehoben und lassen sich anklicken).
    ctrl: bool,
    /// Ob die Umschalttaste gehalten wird (Shift+Rechtsklick öffnet das Menü auch im Mausmodus).
    shift: bool,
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
        if bounds.size() != state.size && bounds.width >= 1.0 && bounds.height >= 1.0 {
            state.size = bounds.size();
            return Some(Action::publish(ViewEvent::Resized(state.size)));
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
                // Strg+Klick auf eine Adresse öffnet sie und startet keine Auswahl.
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
                // Auswahl wird erst durch Ziehen (oder Mehrfachklick) sichtbar.
                return Some(
                    Action::publish(ViewEvent::Select(Selecting::Start { kind, point, side }))
                        .and_capture(),
                );
            }
            mouse::Event::CursorMoved { .. } if state.dragging => {
                // Auch außerhalb der Fläche weiterziehen; die Position wird eingeklemmt.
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
                // Unterstreichung der Adresse unter dem Zeiger nachführen.
                return Some(Action::request_redraw());
            }
            mouse::Event::ButtonPressed(mouse::Button::Middle) if cursor.is_over(bounds) => {
                return Some(Action::publish(ViewEvent::PastePrimary).and_capture());
            }
            mouse::Event::ButtonPressed(mouse::Button::Right) if cursor.is_over(bounds) => {
                // Programme mit Mausmodus bekommen den Rechtsklick selbst; Patina meldet
                // Mausklicks noch nicht an Programme, daher passiert dort ohne Umschalttaste nichts.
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

        let mode = *self.term.lock().mode();
        let up = steps > 0.0;
        let count = steps.abs() as usize;
        let message = if mode.intersects(TermMode::MOUSE_MODE) {
            let column = (position.x / self.metrics.width) as usize + 1;
            let row = (position.y / self.metrics.height) as usize + 1;
            let report = mouse_wheel_report(up, column, row, mode.contains(TermMode::SGR_MOUSE));
            ViewEvent::Write(report.repeat(count))
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            // Alternativbildschirm (less, vim): Mausrad wird zu Pfeiltasten.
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
            paint(frame, &term, self.metrics, self.focused, self.highlight);
        });
        let mut geometries = vec![geometry];
        // Die Unterstreichung liegt in einer eigenen Ebene und braucht den Zwischenspeicher nicht.
        if state.ctrl {
            if let Some((row, link)) = cursor.position_in(bounds).and_then(|p| self.link_row_under(p)) {
                let mut frame = Frame::new(renderer, bounds.size());
                let x = link.start as f32 * self.metrics.width;
                let width = (link.end - link.start + 1) as f32 * self.metrics.width;
                let y = (row as f32 + 1.0) * self.metrics.height - LINE_THICKNESS - 1.0;
                frame.fill_rectangle(Point::new(x, y), Size::new(width, LINE_THICKNESS), to_iced(colors::ACCENT_PALE));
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
    /// Adresse unter einer Position in der Zeichenfläche samt Bildschirmzeile.
    fn link_row_under(&self, position: Point) -> Option<(i32, links::Link)> {
        let term = self.term.lock();
        let offset = term.grid().display_offset() as i32;
        let column = (position.x / self.metrics.width).floor();
        let row = (position.y / self.metrics.height).floor();
        if column < 0.0 || row < 0.0 || column as usize >= term.columns() || row as usize >= term.screen_lines() {
            return None;
        }
        let link = links::link_at(&term, row as i32 - offset, column as usize)?;
        Some((row as i32, link))
    }

    fn link_under(&self, position: Point) -> Option<links::Link> {
        self.link_row_under(position).map(|(_, link)| link)
    }

    /// Rasterzelle und Zellhälfte zu einer Position in der Zeichenfläche.
    /// Positionen außerhalb werden auf den Rand geklemmt.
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

/// Mausrad-Meldung für Programme mit Mausmodus (Spalte und Zeile ab 1).
fn mouse_wheel_report(up: bool, column: usize, row: usize, sgr: bool) -> Vec<u8> {
    let button = if up { 64 } else { 65 };
    if sgr {
        format!("\x1b[<{button};{column};{row}M").into_bytes()
    } else {
        // Klassisches Format: Werte um 32 verschoben, höchstens ein Byte.
        let byte = |v: usize| (32 + v).min(255) as u8;
        vec![0x1b, b'[', b'M', byte(button), byte(column), byte(row)]
    }
}

/// Zeichnet den sichtbaren Terminalinhalt.
fn paint(
    frame: &mut Frame,
    term: &Term<Listener>,
    metrics: CellMetrics,
    focused: bool,
    highlight: Highlight<'_>,
) {
    let content = term.renderable_content();
    let overrides = content.colors;
    let default_bg = rgb_for_index(257, overrides);
    let offset = content.display_offset as i32;
    let cursor = content.cursor;
    let cursor_row = cursor.point.line.0 + offset;
    let cursor_col = cursor.point.column.0;
    let block_cursor = focused && cursor.shape == CursorShape::Block;

    frame.fill_rectangle(Point::ORIGIN, frame.size(), to_iced(default_bg));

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
        if flags.contains(Flags::DIM) {
            fg = dimmed(fg);
        }
        if content.selection.is_some_and(|s| s.contains(indexed.point)) {
            bg = colors::SELECTION;
        }
        if let Some(kind) = marks.kind_at(indexed.point.line.0, col) {
            (fg, bg) = search::match_colors(kind, fg);
        }
        if block_cursor && row == cursor_row && col == cursor_col {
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

    // Cursor-Formen, die nicht die Zelle einfärben (Block bei Fokus ist oben erledigt).
    let on_screen = cursor_row >= 0 && (cursor_row as f32) * metrics.height < frame.height();
    if on_screen && cursor.shape != CursorShape::Hidden {
        let color = to_iced(rgb_for_index(258, overrides));
        let origin = Point::new(cursor_col as f32 * metrics.width, cursor_row as f32 * metrics.height);
        let cell = Size::new(metrics.width, metrics.height);
        match cursor.shape {
            CursorShape::Block if focused => {}
            CursorShape::Block | CursorShape::HollowBlock => {
                let path = canvas::Path::rectangle(origin, cell);
                frame.stroke(&path, canvas::Stroke::default().with_color(color).with_width(1.0));
            }
            CursorShape::Underline => {
                let at = Point::new(origin.x, origin.y + metrics.height - LINE_THICKNESS);
                frame.fill_rectangle(at, Size::new(metrics.width, LINE_THICKNESS), color);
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

/// Sammelt Zellen einer Zeile zu Hintergrund- und Textläufen, damit nur wenige
/// Zeichenbefehle nötig sind.
struct RowPainter {
    metrics: CellMetrics,
    default_bg: Rgb,
    row: i32,
    /// (erste Spalte, Anzahl, Farbe) des offenen Hintergrundlaufs.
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
            // Etwas überlappen, damit zwischen Zellen keine Haarlinien entstehen.
            let size = Size::new(len as f32 * self.metrics.width + 0.5, self.metrics.height);
            frame.fill_rectangle(at, size, to_iced(color));
        }
    }

    /// Leerzeichen bleiben im Lauf, damit Wörter nicht einzeln gezeichnet werden.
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

    /// Zeichnet Text ab einer Spalte; vorher wird ein offener Lauf abgeschlossen.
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
            ..FONT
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

    /// Zeichnet Rahmen- und Blockzeichen selbst; `false`, wenn `c` keines ist.
    fn draw_box(&mut self, frame: &mut Frame, col: usize, c: char, fg: Rgb) -> bool {
        if !('\u{2500}'..='\u{259f}').contains(&c) {
            return false;
        }
        // Ein offener Textlauf darf nicht über das Zeichen hinweg weiterlaufen.
        self.flush_run(frame);
        let (x, y) = (col as f32 * self.metrics.width, self.y());
        boxdraw::draw(frame, c, x, y, self.metrics.width, self.metrics.height, to_iced(fg))
    }

    /// Waagerechte Linie über eine Zelle (Unterstreichung, Durchstreichung).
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
}
