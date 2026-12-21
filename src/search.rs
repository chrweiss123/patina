// SPDX-License-Identifier: GPL-3.0-or-later
//! Suche im Terminalinhalt einschließlich Scrollback: Treffer, Zustand der
//! Suchleiste und deren Darstellung.
//!
//! Gesucht wird ausschließlich als literaler Text über die Zellen des Rasters
//! (kein regulärer Ausdruck), damit Eingaben nichts auslösen können und die
//! Laufzeit beschränkt bleibt.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Grid, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::Rgb;
use iced::widget::{button, container, row, text, text_input};
use iced::{Border, Color, Element, Length};

/// Längste Suchanfrage in Zeichen (begrenzt den Aufwand pro Zeile).
pub const MAX_QUERY_CHARS: usize = 128;
/// Mehr Treffer werden nicht gesammelt.
pub const MAX_MATCHES: usize = 10_000;

// Später durch die Konstanten aus colors.rs ersetzen (SEARCH_MATCH, SEARCH_MATCH_ACTIVE).
/// Hintergrund der übrigen Treffer: gedämpftes Grünspan.
const SEARCH_MATCH: Rgb = Rgb { r: 0x2c, g: 0x5a, b: 0x50 };
/// Hintergrund des aktuellen Treffers: Kupfer.
const SEARCH_MATCH_ACTIVE: Rgb = Rgb { r: 0xb8, g: 0x73, b: 0x33 };
/// Textfarbe auf dem aktuellen Treffer (dunkel, gut lesbar auf Kupfer).
const SEARCH_MATCH_ACTIVE_TEXT: Rgb = Rgb { r: 0x14, g: 0x11, b: 0x10 };

/// Ein Treffer: Zeile (Rasterkoordinate, Verlauf ist negativ) und Spaltenbereich (einschließlich).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub line: i32,
    pub start: usize,
    pub end: usize,
}

/// Art der Hervorhebung einer Zelle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchKind {
    Normal,
    Active,
}

/// Farben (Vordergrund, Hintergrund) einer Trefferzelle.
pub fn match_colors(kind: MatchKind, fg: Rgb) -> (Rgb, Rgb) {
    match kind {
        MatchKind::Normal => (fg, SEARCH_MATCH),
        MatchKind::Active => (SEARCH_MATCH_ACTIVE_TEXT, SEARCH_MATCH_ACTIVE),
    }
}

/// Eine darstellbare Zelle einer Zeile (ohne Platzhalter breiter Zeichen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowCell {
    pub c: char,
    /// Erste Spalte der Zelle.
    pub col: usize,
    /// Belegte Spalten (2 bei breiten Zeichen).
    pub width: usize,
}

/// Die Zellen einer Rasterzeile; Leerzellen werden zu Leerzeichen.
pub fn row_cells(grid: &Grid<Cell>, line: i32) -> Vec<RowCell> {
    let row = &grid[Line(line)];
    let mut cells = Vec::with_capacity(grid.columns());
    for col in 0..grid.columns() {
        let cell = &row[Column(col)];
        if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let c = if cell.c == '\0' { ' ' } else { cell.c };
        let width = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
        cells.push(RowCell { c, col, width });
    }
    cells
}

/// Vereinheitlicht Groß-/Kleinschreibung für den Vergleich.
fn fold(c: char, case_sensitive: bool) -> char {
    if case_sensitive {
        c
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

/// Alle Treffer von `query` im ganzen Raster (Verlauf und Bildschirm), sortiert und
/// überlappungsfrei. Zweiter Wert: `true`, wenn bei [`MAX_MATCHES`] abgebrochen wurde.
pub fn find_all<T>(term: &Term<T>, query: &str, case_sensitive: bool) -> (Vec<Match>, bool) {
    let needle: Vec<char> =
        query.chars().take(MAX_QUERY_CHARS).map(|c| fold(c, case_sensitive)).collect();
    let mut found = Vec::new();
    if needle.is_empty() {
        return (found, false);
    }
    let grid = term.grid();
    for line in grid.topmost_line().0..=grid.bottommost_line().0 {
        let cells = row_cells(grid, line);
        let used = cells.iter().rposition(|cell| cell.c != ' ').map_or(0, |i| i + 1);
        let hay: Vec<char> = cells[..used].iter().map(|cell| fold(cell.c, case_sensitive)).collect();
        let mut i = 0;
        while i + needle.len() <= hay.len() {
            if hay[i..i + needle.len()] == needle[..] {
                let (first, last) = (cells[i], cells[i + needle.len() - 1]);
                if found.len() >= MAX_MATCHES {
                    return (found, true);
                }
                found.push(Match { line, start: first.col, end: last.col + last.width - 1 });
                i += needle.len();
            } else {
                i += 1;
            }
        }
    }
    (found, false)
}

/// Scrollt so, dass der Treffer sichtbar ist (mittig, falls er es noch nicht war).
pub fn reveal<T: EventListener>(term: &mut Term<T>, found: &Match) {
    let offset = term.grid().display_offset() as i32;
    let screen = term.screen_lines() as i32;
    let row = found.line + offset;
    if (0..screen).contains(&row) {
        return;
    }
    let history = term.history_size() as i32;
    let target = (screen / 2 - found.line).clamp(0, history);
    term.scroll_display(Scroll::Delta(target - offset));
}

/// Zustand der Suchleiste eines Panes.
pub struct SearchState {
    /// Kennung des Eingabefelds (für den Fokus).
    pub id: iced::widget::Id,
    pub query: String,
    pub case_sensitive: bool,
    pub matches: Vec<Match>,
    /// Index des aktuellen Treffers in `matches`.
    pub current: Option<usize>,
    /// Wegen Obergrenze unvollständig.
    truncated: bool,
    /// Scroll-Position beim Öffnen; wird beim Schließen wiederhergestellt.
    saved_offset: usize,
}

impl SearchState {
    pub fn new(saved_offset: usize) -> Self {
        Self {
            id: iced::widget::Id::unique(),
            query: String::new(),
            case_sensitive: false,
            matches: Vec::new(),
            current: None,
            truncated: false,
            saved_offset,
        }
    }

    /// Neue Eingabe: sucht neu und springt zum ersten Treffer ab der sichtbaren Oberkante.
    pub fn set_query<T: EventListener>(&mut self, query: &str, term: &mut Term<T>) {
        self.query = query.chars().take(MAX_QUERY_CHARS).collect();
        self.recompute(term);
        let top = -(term.grid().display_offset() as i32);
        self.current = if self.matches.is_empty() {
            None
        } else {
            // Erster Treffer ab der Oberkante, sonst der letzte (jüngste) davor.
            Some(self.matches.iter().position(|m| m.line >= top).unwrap_or(self.matches.len() - 1))
        };
        self.reveal_current(term);
    }

    /// Schaltet die Beachtung der Groß-/Kleinschreibung um und sucht neu.
    pub fn toggle_case<T: EventListener>(&mut self, term: &mut Term<T>) {
        self.case_sensitive = !self.case_sensitive;
        let query = self.query.clone();
        self.set_query(&query, term);
    }

    /// Springt zum nächsten (`forward`) bzw. vorigen Treffer; am Ende geht es von vorn weiter.
    pub fn step<T: EventListener>(&mut self, forward: bool, term: &mut Term<T>) {
        let count = self.matches.len();
        if count == 0 {
            return;
        }
        self.current = Some(match (self.current, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(i), true) => (i + 1) % count,
            (Some(i), false) => (i + count - 1) % count,
        });
        self.reveal_current(term);
    }

    /// Aktualisiert die Treffer nach neuer Ausgabe; der aktuelle Treffer bleibt, wenn möglich.
    pub fn refresh<T>(&mut self, term: &Term<T>) {
        let previous = self.current.and_then(|i| self.matches.get(i).copied());
        let fallback = self.current.unwrap_or(0);
        self.recompute(term);
        let count = self.matches.len();
        self.current = (count > 0).then(|| {
            previous
                .and_then(|old| self.matches.iter().position(|m| *m == old))
                .unwrap_or_else(|| fallback.min(count - 1))
        });
    }

    /// Stellt die Scroll-Position von vor der Suche wieder her.
    pub fn restore_position<T: EventListener>(&self, term: &mut Term<T>) {
        let offset = term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(self.saved_offset as i32 - offset));
    }

    fn recompute<T>(&mut self, term: &Term<T>) {
        (self.matches, self.truncated) = find_all(term, &self.query, self.case_sensitive);
    }

    fn reveal_current<T: EventListener>(&self, term: &mut Term<T>) {
        if let Some(found) = self.current.and_then(|i| self.matches.get(i)) {
            reveal(term, found);
        }
    }

    /// Anzeige „3/17“, „keine Treffer“ oder leer bei leerer Eingabe.
    pub fn counter(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        match self.current {
            None => "keine Treffer".to_owned(),
            Some(i) => format!("{}/{}{}", i + 1, self.matches.len(), if self.truncated { "+" } else { "" }),
        }
    }

    pub fn highlight(&self) -> Highlight<'_> {
        Highlight { matches: &self.matches, current: self.current }
    }
}

/// Treffer zum Einfärben beim Zeichnen.
#[derive(Clone, Copy)]
pub struct Highlight<'a> {
    pub matches: &'a [Match],
    pub current: Option<usize>,
}

impl<'a> Highlight<'a> {
    pub const NONE: Highlight<'static> = Highlight { matches: &[], current: None };

    /// Läufer über die Treffer der sichtbaren Zeilen `top..=bottom` (Rasterkoordinaten).
    pub fn visible(&self, top: i32, bottom: i32) -> MatchCursor<'a> {
        let first = self.matches.partition_point(|m| m.line < top);
        let last = self.matches.partition_point(|m| m.line <= bottom);
        MatchCursor { matches: &self.matches[first..last], base: first, current: self.current, next: 0 }
    }
}

/// Fragt zeilenweise (aufsteigend) ab, ob eine Zelle in einem Treffer liegt.
pub struct MatchCursor<'a> {
    matches: &'a [Match],
    base: usize,
    current: Option<usize>,
    next: usize,
}

impl MatchCursor<'_> {
    /// Muss mit aufsteigenden Zellen (Zeile, dann Spalte) aufgerufen werden.
    pub fn kind_at(&mut self, line: i32, col: usize) -> Option<MatchKind> {
        while let Some(m) = self.matches.get(self.next) {
            if m.line < line || (m.line == line && m.end < col) {
                self.next += 1;
            } else {
                break;
            }
        }
        let m = self.matches.get(self.next)?;
        if m.line == line && m.start <= col {
            Some(if self.current == Some(self.base + self.next) { MatchKind::Active } else { MatchKind::Normal })
        } else {
            None
        }
    }
}

/// Meldungen der Suchleiste.
#[derive(Clone, Debug)]
pub enum SearchMsg {
    Input(String),
    Next,
    Prev,
    ToggleCase,
    Close,
}

/// Die Suchleiste (wird oben rechts im Pane eingeblendet).
pub fn bar(state: &SearchState) -> Element<'_, SearchMsg> {
    let small = |label: &'static str| text(label).size(13);
    let case_button = button(small("Aa"))
        .padding([2, 6])
        .on_press(SearchMsg::ToggleCase)
        .style(if state.case_sensitive { button::primary } else { button::secondary });
    let counter = text(state.counter()).size(13).width(Length::Shrink);
    let content = row![
        text_input("Suchen …", &state.query)
            .id(state.id.clone())
            .on_input(SearchMsg::Input)
            .size(13)
            .padding([3, 6])
            .width(Length::Fixed(190.0)),
        case_button,
        counter,
        button(small("↑")).padding([2, 6]).on_press(SearchMsg::Prev).style(button::secondary),
        button(small("↓")).padding([2, 6]).on_press(SearchMsg::Next).style(button::secondary),
        button(small("×")).padding([2, 6]).on_press(SearchMsg::Close).style(button::secondary),
    ]
    .spacing(4)
    .align_y(iced::Alignment::Center);
    container(content)
        .padding(4)
        .style(|_theme| container::Style {
            background: Some(iced::Background::Color(Color::from_rgb8(0x1e, 0x1b, 0x19))),
            border: Border { color: Color::from_rgb8(0x4f, 0xa2, 0x8e), width: 1.0, radius: 4.0.into() },
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
pub(crate) mod tests {
    use alacritty_terminal::event::{Event, EventListener};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use super::*;

    #[derive(Clone)]
    pub(crate) struct Quiet;
    impl EventListener for Quiet {
        fn send_event(&self, _event: Event) {}
    }

    pub(crate) struct Size(usize, usize);
    impl Dimensions for Size {
        fn total_lines(&self) -> usize {
            self.0
        }
        fn screen_lines(&self) -> usize {
            self.0
        }
        fn columns(&self) -> usize {
            self.1
        }
    }

    /// Terminal mit `lines` Zeilen und Verlauf; `input` wird wie Shell-Ausgabe verarbeitet.
    pub(crate) fn term_with(lines: usize, columns: usize, input: &str) -> Term<Quiet> {
        let config = Config { scrolling_history: 100, ..Config::default() };
        let mut term = Term::new(config, &Size(lines, columns), Quiet);
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(&mut term, input.as_bytes());
        term
    }

    #[test]
    fn finds_literal_matches_ignoring_case_by_default() {
        let term = term_with(5, 30, "Hallo Welt\r\nhallo hallo\r\n");
        let (found, truncated) = find_all(&term, "HALLO", false);
        assert!(!truncated);
        assert_eq!(
            found,
            vec![
                Match { line: 0, start: 0, end: 4 },
                Match { line: 1, start: 0, end: 4 },
                Match { line: 1, start: 6, end: 10 },
            ]
        );
        let (exact, _) = find_all(&term, "Hallo", true);
        assert_eq!(exact, vec![Match { line: 0, start: 0, end: 4 }]);
    }

    #[test]
    fn regex_characters_are_literal() {
        let term = term_with(3, 30, "a.b a+b axb (x)\r\n");
        assert_eq!(find_all(&term, "a.b", false).0.len(), 1);
        assert_eq!(find_all(&term, ".*", false).0.len(), 0);
        assert_eq!(find_all(&term, "(x)", false).0.len(), 1);
        assert_eq!(find_all(&term, "(", false).0.len(), 1);
        assert_eq!(find_all(&term, "[", false).0.len(), 0);
        assert_eq!(find_all(&term, "", false).0.len(), 0);
    }

    #[test]
    fn matches_do_not_overlap() {
        let term = term_with(3, 30, "aaaa\r\n");
        assert_eq!(find_all(&term, "aa", false).0.len(), 2);
    }

    #[test]
    fn wide_characters_cover_both_columns() {
        let term = term_with(3, 30, "x日本y\r\n");
        let (found, _) = find_all(&term, "本y", false);
        assert_eq!(found, vec![Match { line: 0, start: 3, end: 5 }]);
    }

    #[test]
    fn searches_scrollback_and_scrolls_to_matches() {
        let input: String = (1..=30).map(|n| format!("zeile {n}\r\n")).collect();
        let mut term = term_with(5, 30, &input);
        let (found, _) = find_all(&term, "zeile 3", true);
        // „zeile 3“ und „zeile 30“ – letztere liegt im Bildschirm, erstere im Verlauf.
        assert_eq!(found.len(), 2);
        assert!(found[0].line < 0);

        let mut state = SearchState::new(0);
        state.set_query("zeile 3", &mut term);
        assert_eq!(state.counter(), "2/2");
        assert_eq!(term.grid().display_offset(), 0);

        // Zurück zum Treffer im Verlauf: Ansicht scrollt dorthin.
        state.step(false, &mut term);
        assert_eq!(state.counter(), "1/2");
        let offset = term.grid().display_offset() as i32;
        assert!((0..5).contains(&(found[0].line + offset)), "Treffer sichtbar");

        // Weiter springt zum zweiten, Umlauf zurück zum ersten.
        state.step(true, &mut term);
        assert_eq!(state.counter(), "2/2");
        state.step(true, &mut term);
        assert_eq!(state.counter(), "1/2");

        // Schließen stellt die Ausgangsposition wieder her.
        state.restore_position(&mut term);
        assert_eq!(term.grid().display_offset(), 0);
    }

    #[test]
    fn counter_texts() {
        let mut term = term_with(3, 20, "abc\r\n");
        let mut state = SearchState::new(0);
        assert_eq!(state.counter(), "");
        state.set_query("zzz", &mut term);
        assert_eq!(state.counter(), "keine Treffer");
        state.set_query("B", &mut term);
        assert_eq!(state.counter(), "1/1");
        state.toggle_case(&mut term);
        assert_eq!(state.counter(), "keine Treffer");
    }

    #[test]
    fn cursor_marks_cells_in_order() {
        let term = term_with(3, 20, "ab ab\r\nab\r\n");
        let (matches, _) = find_all(&term, "ab", false);
        let highlight = Highlight { matches: &matches, current: Some(1) };
        let mut cursor = highlight.visible(0, 2);
        let mut kinds = Vec::new();
        for line in 0..3 {
            for col in 0..6 {
                kinds.push((line, col, cursor.kind_at(line, col)));
            }
        }
        let marked: Vec<_> = kinds.into_iter().filter_map(|(l, c, k)| k.map(|k| (l, c, k))).collect();
        assert_eq!(
            marked,
            vec![
                (0, 0, MatchKind::Normal),
                (0, 1, MatchKind::Normal),
                (0, 3, MatchKind::Active),
                (0, 4, MatchKind::Active),
                (1, 0, MatchKind::Normal),
                (1, 1, MatchKind::Normal),
            ]
        );
    }

    #[test]
    fn long_queries_are_truncated() {
        let mut term = term_with(3, 20, "abc\r\n");
        let mut state = SearchState::new(0);
        state.set_query(&"a".repeat(MAX_QUERY_CHARS * 3), &mut term);
        assert_eq!(state.query.chars().count(), MAX_QUERY_CHARS);
    }
}
