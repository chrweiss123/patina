// SPDX-License-Identifier: GPL-3.0-or-later
//! Eine Terminal-Sitzung: PTY mit Shell plus VT-Zustand (alacritty_terminal).

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use alacritty_terminal::event::{Event, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::tty::{self, Options, Shell};
use iced::futures::channel::mpsc::UnboundedSender;

/// Kennung eines Panes; ordnet Ereignisse der richtigen Sitzung zu.
pub type PaneId = u64;

/// Maximale Länge eines Fenstertitels in Zeichen.
const MAX_TITLE_CHARS: usize = 128;

/// Zeilen im Scrollback.
const SCROLLBACK_LINES: usize = 10_000;

/// Reicht Ereignisse des Terminal-Kerns an die GUI weiter.
#[derive(Clone)]
pub struct Listener {
    id: PaneId,
    tx: UnboundedSender<(PaneId, Event)>,
    /// Ein Wakeup ist unterwegs und noch nicht von der GUI verarbeitet.
    wakeup_pending: Arc<AtomicBool>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            // Sicherheit: Programme dürfen das Clipboard weder lesen noch schreiben.
            Event::ClipboardStore(..) | Event::ClipboardLoad(..) => {}
            // Wakeups zusammenfassen: bei viel Ausgabe genügt ein Neuzeichnen pro Durchlauf.
            Event::Wakeup => {
                if !self.wakeup_pending.swap(true, Ordering::AcqRel) {
                    let _ = self.tx.unbounded_send((self.id, Event::Wakeup));
                }
            }
            other => {
                // Schlägt nur fehl, wenn die GUI schon beendet ist.
                let _ = self.tx.unbounded_send((self.id, other));
            }
        }
    }
}

/// Größe des Rasters in Zellen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub columns: usize,
    pub lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

/// Eine laufende Shell samt Terminal-Zustand.
pub struct Session {
    pub term: Arc<FairMutex<Term<Listener>>>,
    notifier: Notifier,
    child_pid: u32,
    wakeup_pending: Arc<AtomicBool>,
    window_size: WindowSize,
}

impl Session {
    /// Startet eine Shell im PTY, optional in einem Arbeitsverzeichnis. Ohne `shell`
    /// wird `$SHELL` verwendet (Rückfall: Shell aus der Benutzerdatenbank).
    pub fn new(
        id: PaneId,
        shell: Option<Shell>,
        working_directory: Option<PathBuf>,
        size: GridSize,
        cell: (u16, u16),
        tx: UnboundedSender<(PaneId, Event)>,
    ) -> io::Result<Self> {
        let config = Config {
            scrolling_history: SCROLLBACK_LINES,
            // Sicherheit: OSC 52 (Clipboard-Zugriff durch Programme) aus.
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let wakeup_pending = Arc::new(AtomicBool::new(false));
        let listener = Listener { id, tx, wakeup_pending: wakeup_pending.clone() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));

        let env = HashMap::from([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ]);
        let options = Options { shell, env, working_directory, ..Options::default() };
        let window_size = window_size(size, cell);
        let pty = tty::new(&options, window_size, id)?;
        let child_pid = pty.child().id();

        let event_loop = EventLoop::new(term.clone(), listener, pty, false, false)?;
        let notifier = Notifier(event_loop.channel());
        // Der Thread endet mit Msg::Shutdown (siehe Drop) bzw. beim Ende der Shell.
        event_loop.spawn();

        Ok(Self { term, notifier, child_pid, wakeup_pending, window_size })
    }

    /// Schickt Bytes (Tastatureingabe, Einfügen) an die Shell.
    pub fn write(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) {
        self.notifier.notify(bytes);
    }

    /// Meldet eine neue Größe an Terminal-Zustand und PTY.
    pub fn resize(&mut self, size: GridSize, cell: (u16, u16)) {
        self.window_size = window_size(size, cell);
        self.term.lock().resize(size);
        self.notifier.on_resize(self.window_size);
    }

    /// Aktuelles Arbeitsverzeichnis der Shell (für neue Panes), falls ermittelbar.
    pub fn working_directory(&self) -> Option<PathBuf> {
        std::fs::read_link(format!("/proc/{}/cwd", self.child_pid)).ok()
    }

    /// Aktuelle Größe in Zellen und Pixeln.
    pub fn window_size(&self) -> WindowSize {
        self.window_size
    }

    /// Die GUI hat das letzte Wakeup verarbeitet; das nächste darf wieder gemeldet werden.
    pub fn wakeup_handled(&self) {
        self.wakeup_pending.store(false, Ordering::Release);
    }

    /// Scrollt die Ansicht (positiv = in den Verlauf, negativ = Richtung Ende).
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// Springt ans Ende (aktuelle Ausgabe).
    pub fn scroll_to_bottom(&self) {
        self.term.lock().scroll_display(Scroll::Bottom);
    }

    /// Aktuelle Terminal-Modi (Maus, Cursor-Tasten, Einfügemodus …).
    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// Beginnt eine Auswahl.
    pub fn start_selection(&self, kind: SelectionType, point: Point, side: Side) {
        self.term.lock().selection = Some(Selection::new(kind, point, side));
    }

    /// Zieht das Ende der laufenden Auswahl.
    pub fn update_selection(&self, point: Point, side: Side) {
        if let Some(selection) = &mut self.term.lock().selection {
            selection.update(point, side);
        }
    }

    /// Markiert den gesamten Inhalt: vom Anfang des Scrollbacks bis zum Ende des Bildschirms.
    pub fn select_all(&self) {
        let mut term = self.term.lock();
        let start = Point::new(term.topmost_line(), Column(0));
        let end = Point::new(term.bottommost_line(), term.last_column());
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        term.selection = Some(selection);
    }

    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    /// Ausgewählter Text, `None` bei leerer Auswahl.
    pub fn selection_text(&self) -> Option<String> {
        self.term.lock().selection_to_string().filter(|text| !text.is_empty())
    }

    /// Sichtbarer Inhalt als Text (eine Zeile pro Rasterzeile, ohne Leerraum am Ende).
    #[cfg(test)]
    pub fn visible_text(&self) -> String {
        use alacritty_terminal::index::{Column, Line};
        use alacritty_terminal::term::cell::Flags;

        let term = self.term.lock();
        let grid = term.grid();
        let mut out = String::new();
        let offset = grid.display_offset() as i32;
        for line in 0..grid.screen_lines() {
            let row = &grid[Line(line as i32 - offset)];
            let mut text = String::new();
            for col in 0..grid.columns() {
                let cell = &row[Column(col)];
                if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    text.push(cell.c);
                }
            }
            out.push_str(text.trim_end());
            out.push('\n');
        }
        out
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}

/// Umgebungsvariablen der Startbenachrichtigung (X11 bzw. Wayland, xdg-activation).
const STARTUP_ENV: [&str; 2] = ["DESKTOP_STARTUP_ID", "XDG_ACTIVATION_TOKEN"];

/// Entfernt die Variablen der Startbenachrichtigung aus der eigenen Umgebung. Sie
/// gelten nur für das Fenster von Patina; Shells und Hilfsprogramme (`xdg-open`,
/// `pkexec`) dürfen sie nicht erben, sonst würden sie das Token missbrauchen.
/// Muss vor dem Start weiterer Threads aufgerufen werden.
pub fn clear_startup_env() {
    for name in STARTUP_ENV {
        std::env::remove_var(name);
    }
}

fn window_size(size: GridSize, cell: (u16, u16)) -> WindowSize {
    WindowSize {
        num_lines: size.lines as u16,
        num_cols: size.columns as u16,
        cell_width: cell.0,
        cell_height: cell.1,
    }
}

/// Macht einen von einem Programm gesetzten Titel unschädlich:
/// Steuerzeichen werden entfernt, die Länge wird begrenzt.
pub fn sanitize_title(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn title_without_control_characters() {
        assert_eq!(sanitize_title("a\x1b[31mb\nc\u{7}d"), "a[31mbcd");
    }

    #[test]
    fn title_is_truncated() {
        let long = "x".repeat(1000);
        assert_eq!(sanitize_title(&long).chars().count(), MAX_TITLE_CHARS);
    }

    /// Wartet, bis der sichtbare Text `needle` enthält (höchstens 5 Sekunden).
    fn wait_for(session: &Session, needle: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if session.visible_text().contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn shell_runs_commands_and_gets_resized() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize { columns: 80, lines: 24 };
        let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
        let mut session = Session::new(1, Some(shell), None, size, (8, 16), tx).unwrap();

        // Ergebnis einer Rechnung kommt nur von der laufenden Shell, nicht vom Echo.
        session.write(b"echo hallo-$((6*7))\n".as_slice());
        assert!(wait_for(&session, "hallo-42"), "{}", session.visible_text());

        session.resize(GridSize { columns: 40, lines: 10 }, (8, 16));
        session.write(b"stty size\n".as_slice());
        assert!(wait_for(&session, "10 40"), "{}", session.visible_text());
    }

    #[test]
    fn startup_env_is_not_passed_to_the_shell() {
        for name in STARTUP_ENV {
            std::env::set_var(name, "geheim");
        }
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize { columns: 80, lines: 24 };
        let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
        let session = Session::new(5, Some(shell), None, size, (8, 16), tx).unwrap();
        session.write(b"echo a=${XDG_ACTIVATION_TOKEN:-leer} b=${DESKTOP_STARTUP_ID:-leer}\n".as_slice());
        assert!(wait_for(&session, "a=leer b=leer"), "{}", session.visible_text());

        // Auch die eigene Umgebung wird bereinigt.
        clear_startup_env();
        assert!(STARTUP_ENV.iter().all(|name| std::env::var_os(name).is_none()));
    }

    #[test]
    fn starts_in_the_given_directory() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize { columns: 80, lines: 24 };
        let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
        let session = Session::new(4, Some(shell), Some(PathBuf::from("/usr")), size, (8, 16), tx).unwrap();
        // Die Shell braucht einen Moment, bis sie ihr Verzeichnis gesetzt hat.
        let end = Instant::now() + Duration::from_secs(5);
        while session.working_directory() != Some(PathBuf::from("/usr")) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(session.working_directory(), Some(PathBuf::from("/usr")));
    }

    #[test]
    fn osc52_does_not_reach_the_gui() {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize { columns: 80, lines: 24 };
        let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
        let session = Session::new(2, Some(shell), None, size, (8, 16), tx).unwrap();

        // OSC 52 setzt "aGFsbG8=" (hallo) ins Clipboard; danach eine Marke.
        session.write(b"printf '\\033]52;c;aGFsbG8=\\007marke-ok\\n'\n".as_slice());
        assert!(wait_for(&session, "marke-ok"));
        while let Ok((_, event)) = rx.try_recv() {
            assert!(!matches!(event, Event::ClipboardStore(..) | Event::ClipboardLoad(..)));
        }
    }

    #[test]
    fn scrollback_shows_older_lines() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize { columns: 40, lines: 5 };
        let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
        let session = Session::new(3, Some(shell), None, size, (8, 16), tx).unwrap();

        session.write(b"seq 1 100; echo fertig\n".as_slice());
        assert!(wait_for(&session, "fertig\n$"));
        assert!(!session.visible_text().contains("\n50\n"));

        // 50 Zeilen zurück: Zeile 50 (Verlauf) muss sichtbar werden, das Ende nicht mehr.
        session.scroll(50);
        let text = session.visible_text();
        assert!(!text.contains("fertig"), "{text}");
        assert!(text.lines().any(|l| l.trim().parse::<u32>().is_ok_and(|n| (40..60).contains(&n))), "{text}");

        session.scroll(-1000);
        assert!(session.visible_text().contains("fertig"));
    }

    #[test]
    fn select_all_covers_scrollback_and_screen() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize { columns: 40, lines: 5 };
        let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
        let session = Session::new(5, Some(shell), None, size, (8, 16), tx).unwrap();

        assert_eq!(session.selection_text(), None);
        session.write(b"seq 1 30; echo fertig\n".as_slice());
        assert!(wait_for(&session, "fertig\n$"));

        session.select_all();
        let text = session.selection_text().expect("Auswahl vorhanden");
        // Zeilen aus dem Scrollback (nicht mehr sichtbar) und vom Bildschirm sind dabei.
        assert!(!session.visible_text().contains("\n2\n"));
        for needle in ["\n2\n", "\n15\n", "\n30\n", "fertig"] {
            assert!(text.contains(needle), "{needle:?} fehlt in {text:?}");
        }
        session.clear_selection();
        assert_eq!(session.selection_text(), None);
    }
}
