//! Schlankes Terminal mit Split-Panes.

mod boxdraw;
mod colors;
mod session;
mod view;

use std::sync::Arc;

use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::vte::ansi::Rgb;
use iced::futures::channel::mpsc::{self, UnboundedSender};
use iced::futures::StreamExt;
use iced::widget::canvas::{Cache, Canvas};
use iced::{Element, Length, Size, Task, Theme};

use session::{sanitize_title, GridSize, PaneId, Session};
use view::{measure_cell, CellMetrics, TerminalView, ViewEvent};

const APP_TITLE: &str = "Terminal";
const INITIAL_SIZE: Size = Size::new(960.0, 600.0);
/// Kleinste Rastergröße, die an die Shell gemeldet wird.
const MIN_COLUMNS: usize = 2;
const MIN_LINES: usize = 1;

fn main() -> iced::Result {
    iced::application(App::new, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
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
        let metrics = measure_cell();
        let (tx, rx): (UnboundedSender<(PaneId, Event)>, _) = mpsc::unbounded();
        let size = grid_size(INITIAL_SIZE, metrics);
        let cell = (metrics.width as u16, metrics.height as u16);
        let pane = match Session::new(1, None, size, cell, tx) {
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
