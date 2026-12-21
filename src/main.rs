//! Schlankes Terminal mit Split-Panes.

mod session;

use alacritty_terminal::event::Event;
use iced::futures::channel::mpsc::{self, UnboundedSender};
use iced::futures::StreamExt;
use iced::widget::{container, text};
use iced::{font, Element, Font, Length, Task, Theme};

use session::{sanitize_title, GridSize, PaneId, Session};

const APP_TITLE: &str = "Terminal";

fn main() -> iced::Result {
    iced::application(App::new, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .run()
}

struct App {
    session: Option<Session>,
    title: String,
}

#[derive(Debug, Clone)]
enum Message {
    /// Ereignis aus einer Sitzung.
    Term(PaneId, TermEvent),
}

/// Die für die GUI relevanten Ereignisse des Terminal-Kerns.
#[derive(Debug, Clone)]
enum TermEvent {
    Wakeup,
    Title(String),
    ResetTitle,
    PtyWrite(String),
    Exit,
}

impl App {
    fn new() -> (Self, Task<Message>) {
        let (tx, rx): (UnboundedSender<(PaneId, Event)>, _) = mpsc::unbounded();
        let size = GridSize { columns: 80, lines: 24 };
        let session = match Session::new(1, None, size, (8, 16), tx) {
            Ok(session) => Some(session),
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
                Event::Exit | Event::ChildExit(_) => TermEvent::Exit,
                _ => return None,
            };
            Some(Message::Term(id, event))
        });
        let app = Self { session, title: APP_TITLE.to_owned() };
        (app, Task::stream(events))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let Message::Term(_id, event) = message;
        match event {
            TermEvent::Wakeup => {}
            // Titel nur als reiner Text, bereinigt und gekürzt.
            TermEvent::Title(title) => self.title = sanitize_title(&title),
            TermEvent::ResetTitle => self.title = APP_TITLE.to_owned(),
            TermEvent::PtyWrite(text) => {
                if let Some(session) = &self.session {
                    session.write(text.into_bytes());
                }
            }
            TermEvent::Exit => return iced::exit(),
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        // Vorläufige Textansicht; die Rasterdarstellung folgt in Etappe 3.
        let content = self.session.as_ref().map(Session::visible_text).unwrap_or_default();
        let mono = Font { family: font::Family::Monospace, ..Font::DEFAULT };
        container(text(content).font(mono))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn theme(&self) -> Theme {
        Theme::Dark
    }
}
