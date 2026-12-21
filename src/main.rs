//! Schlankes Terminal mit Split-Panes.

mod boxdraw;
mod colors;
mod keys;
mod session;
mod view;

use std::sync::Arc;

use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::tty::Shell;
use alacritty_terminal::vte::ansi::Rgb;
use iced::futures::channel::mpsc::{self, UnboundedSender};
use iced::futures::StreamExt;
use iced::widget::canvas::{Cache, Canvas};
use iced::keyboard::{self, Key, Modifiers};
use iced::{Element, Length, Size, Subscription, Task, Theme};

use session::{sanitize_title, GridSize, PaneId, Session};
use view::{measure_cell, CellMetrics, Selecting, TerminalView, ViewEvent};

const APP_TITLE: &str = "Terminal";
const INITIAL_SIZE: Size = Size::new(960.0, 600.0);
/// Kleinste Rastergröße, die an die Shell gemeldet wird.
const MIN_COLUMNS: usize = 2;
const MIN_LINES: usize = 1;

fn main() -> iced::Result {
    iced::application(App::new, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .window_size(INITIAL_SIZE)
        .run()
}

/// Ein Terminal samt Zeichenzwischenspeicher.
struct Pane {
    session: Session,
    cache: Cache,
}

struct App {
    pane: Option<Pane>,
    metrics: CellMetrics,
    title: String,
}

#[derive(Clone)]
enum Message {
    /// Ereignis aus einer Sitzung.
    Term(#[allow(dead_code)] PaneId, TermEvent),
    /// Meldung einer Ansicht.
    View(#[allow(dead_code)] PaneId, ViewEvent),
    /// Tastaturereignis des Fensters.
    Key(keyboard::Event),
    /// Text aus dem Clipboard (oder der Primary-Selection) zum Einfügen.
    Paste(Option<String>),
}

/// Fest eingebaute Tastenkürzel des Terminals.
enum Shortcut {
    Copy,
    Paste,
}

fn shortcut(key: &Key, modifiers: Modifiers) -> Option<Shortcut> {
    if !(modifiers.control() && modifiers.shift()) || modifiers.alt() {
        return None;
    }
    let Key::Character(character) = key else {
        return None;
    };
    match character.to_lowercase().as_str() {
        "c" => Some(Shortcut::Copy),
        "v" => Some(Shortcut::Paste),
        _ => None,
    }
}

/// Die für die GUI relevanten Ereignisse des Terminal-Kerns.
#[derive(Clone)]
enum TermEvent {
    Wakeup,
    Title(String),
    ResetTitle,
    PtyWrite(String),
    ColorRequest(usize, Arc<dyn Fn(Rgb) -> String + Send + Sync>),
    TextAreaSizeRequest(Arc<dyn Fn(WindowSize) -> String + Send + Sync>),
    Exit,
}

impl App {
    fn new() -> (Self, Task<Message>) {
        Self::with_shell(None)
    }

    /// Startet mit einer bestimmten Shell (`None`: `$SHELL`).
    fn with_shell(shell: Option<Shell>) -> (Self, Task<Message>) {
        let metrics = measure_cell();
        let (tx, rx): (UnboundedSender<(PaneId, Event)>, _) = mpsc::unbounded();
        let size = grid_size(INITIAL_SIZE, metrics);
        let cell = (metrics.width as u16, metrics.height as u16);
        let pane = match Session::new(1, shell, size, cell, tx) {
            Ok(session) => Some(Pane { session, cache: Cache::new() }),
            Err(err) => {
                eprintln!("Shell konnte nicht gestartet werden: {err}");
                None
            }
        };
        let events = rx.filter_map(|(id, event)| async move {
            let event = match event {
                Event::Wakeup => TermEvent::Wakeup,
                Event::Title(title) => TermEvent::Title(title),
                Event::ResetTitle => TermEvent::ResetTitle,
                Event::PtyWrite(text) => TermEvent::PtyWrite(text),
                Event::ColorRequest(index, format) => TermEvent::ColorRequest(index, format),
                Event::TextAreaSizeRequest(format) => TermEvent::TextAreaSizeRequest(format),
                Event::Exit | Event::ChildExit(_) => TermEvent::Exit,
                _ => return None,
            };
            Some(Message::Term(id, event))
        });
        let app = Self { pane, metrics, title: APP_TITLE.to_owned() };
        (app, Task::stream(events))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let Some(pane) = &mut self.pane else {
            return Task::none();
        };
        match message {
            Message::Term(_, event) => match event {
                TermEvent::Wakeup => {
                    pane.session.wakeup_handled();
                    pane.cache.clear();
                }
                // Titel nur als reiner Text, bereinigt und gekürzt.
                TermEvent::Title(title) => self.title = sanitize_title(&title),
                TermEvent::ResetTitle => self.title = APP_TITLE.to_owned(),
                TermEvent::PtyWrite(text) => pane.session.write(text.into_bytes()),
                TermEvent::ColorRequest(index, format) => {
                    let color = colors::rgb_for_index(index, pane.session.term.lock().colors());
                    pane.session.write(format(color).into_bytes());
                }
                TermEvent::TextAreaSizeRequest(format) => {
                    pane.session.write(format(pane.session.window_size()).into_bytes());
                }
                TermEvent::Exit => return iced::exit(),
            },
            Message::Key(keyboard::Event::KeyPressed { key, modifiers, text, .. }) => {
                match shortcut(&key, modifiers) {
                    Some(Shortcut::Copy) => {
                        return match pane.session.selection_text() {
                            Some(text) => iced::clipboard::write(text),
                            None => Task::none(),
                        };
                    }
                    Some(Shortcut::Paste) => return iced::clipboard::read().map(Message::Paste),
                    None => {}
                }
                let mode = pane.session.mode();
                if let Some(bytes) = keys::encode(&key, modifiers, text.as_deref(), mode) {
                    pane.session.clear_selection();
                    pane.session.scroll_to_bottom();
                    pane.session.write(bytes);
                    pane.cache.clear();
                }
            }
            Message::Key(_) => {}
            Message::Paste(Some(text)) => {
                let bytes = keys::prepare_paste(&text, pane.session.mode());
                pane.session.scroll_to_bottom();
                pane.session.write(bytes);
                pane.cache.clear();
            }
            Message::Paste(None) => {}
            Message::View(_, event) => match event {
                ViewEvent::Resized(size) => {
                    let grid = grid_size(size, self.metrics);
                    let current = pane.session.window_size();
                    if (grid.columns, grid.lines)
                        != (usize::from(current.num_cols), usize::from(current.num_lines))
                    {
                        let cell = (self.metrics.width as u16, self.metrics.height as u16);
                        pane.session.resize(grid, cell);
                    }
                    pane.cache.clear();
                }
                ViewEvent::Scroll(lines) => {
                    pane.session.scroll(lines);
                    pane.cache.clear();
                }
                ViewEvent::Write(bytes) => pane.session.write(bytes),
                ViewEvent::Select(step) => match step {
                    Selecting::Start { kind, point, side } => {
                        pane.session.start_selection(kind, point, side);
                        pane.cache.clear();
                    }
                    Selecting::Update { point, side } => {
                        pane.session.update_selection(point, side);
                        pane.cache.clear();
                    }
                    Selecting::End => match pane.session.selection_text() {
                        // Markierter Text landet wie üblich in der Primary-Selection.
                        Some(text) => return iced::clipboard::write_primary(text),
                        // Einfacher Klick ohne Ziehen: Markierung aufheben.
                        None => {
                            pane.session.clear_selection();
                            pane.cache.clear();
                        }
                    },
                },
                ViewEvent::PastePrimary => {
                    return iced::clipboard::read_primary().map(Message::Paste);
                }
            },
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let Some(pane) = &self.pane else {
            return iced::widget::text("Shell konnte nicht gestartet werden.").into();
        };
        let view = TerminalView {
            term: &pane.session.term,
            cache: &pane.cache,
            metrics: self.metrics,
            focused: true,
        };
        Element::from(Canvas::new(view).width(Length::Fill).height(Length::Fill))
            .map(|event| Message::View(1, event))
    }

    fn subscription(&self) -> Subscription<Message> {
        keyboard::listen().map(Message::Key)
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn theme(&self) -> Theme {
        Theme::Dark
    }
}

/// Rasterzellen, die in eine Fläche passen.
fn grid_size(area: Size, metrics: CellMetrics) -> GridSize {
    GridSize {
        columns: ((area.width / metrics.width) as usize).max(MIN_COLUMNS),
        lines: ((area.height / metrics.height) as usize).max(MIN_LINES),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use alacritty_terminal::index::{Column, Line, Point, Side};
    use alacritty_terminal::selection::SelectionType;
    use iced::keyboard::key::{Named, NativeCode, Physical};
    use iced::keyboard::Location;

    use super::*;

    fn app() -> App {
        let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
        App::with_shell(Some(shell)).0
    }

    fn press(key: Key, modifiers: Modifiers, text: Option<&str>) -> Message {
        Message::Key(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: Location::Standard,
            modifiers,
            text: text.map(Into::into),
            repeat: false,
        })
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            let s = c.to_string();
            let _ = app.update(press(Key::Character(s.as_str().into()), Modifiers::empty(), Some(&s)));
        }
    }

    fn enter(app: &mut App) {
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::empty(), None));
    }

    fn screen(app: &App) -> String {
        app.pane.as_ref().unwrap().session.visible_text()
    }

    /// Eine Zeile mit der Ausgabe `output` (Zeilen mit dem getippten Befehl zählen nicht).
    fn has_output(app: &App, output: &str) -> bool {
        screen(app).lines().any(|l| l.ends_with(output) && !l.contains("echo"))
    }

    fn wait_for(app: &App, needle: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if has_output(app, needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn typed_keys_reach_the_shell() {
        let mut app = app();
        type_text(&mut app, "echo ab-$((6*7))");
        enter(&mut app);
        assert!(wait_for(&app, "ab-42"), "{}", screen(&app));
    }

    #[test]
    fn ctrl_c_interrupts_a_running_command() {
        let mut app = app();
        type_text(&mut app, "sleep 30");
        enter(&mut app);
        std::thread::sleep(Duration::from_millis(300));
        let _ = app.update(press(Key::Character("c".into()), Modifiers::CTRL, Some("\u{3}")));
        type_text(&mut app, "echo danach-ok");
        enter(&mut app);
        assert!(wait_for(&app, "danach-ok"), "{}", screen(&app));
    }

    #[test]
    fn paste_sends_all_lines() {
        let mut app = app();
        let _ = app.update(Message::Paste(Some("echo p-eins\necho p-zwei\n".to_owned())));
        assert!(wait_for(&app, "p-zwei"), "{}", screen(&app));
        assert!(has_output(&app, "p-eins"), "{}", screen(&app));
    }

    #[test]
    fn double_click_selects_a_word_and_copy_finds_it() {
        let mut app = app();
        type_text(&mut app, "echo wort-xyz");
        enter(&mut app);
        assert!(wait_for(&app, "wort-xyz"));
        let row = screen(&app).lines().position(|l| l == "wort-xyz").unwrap();

        let point = Point::new(Line(row as i32), Column(2));
        let _ = app.update(Message::View(
            1,
            ViewEvent::Select(Selecting::Start { kind: SelectionType::Semantic, point, side: Side::Left }),
        ));
        let session = &app.pane.as_ref().unwrap().session;
        assert_eq!(session.selection_text().as_deref(), Some("wort-xyz"));

        // Tippen hebt die Markierung auf.
        type_text(&mut app, "x");
        assert_eq!(app.pane.as_ref().unwrap().session.selection_text(), None);
    }
}
