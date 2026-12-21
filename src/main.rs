// SPDX-License-Identifier: GPL-3.0-or-later
//! Patina – schlankes Terminal mit Split-Panes.

mod boxdraw;
mod colors;
mod keys;
mod links;
mod search;
mod session;
mod updater;
mod view;

use std::sync::Arc;

use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::tty::Shell;
use alacritty_terminal::vte::ansi::Rgb;
use iced::futures::channel::mpsc::{self, UnboundedSender};
use iced::futures::StreamExt;
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::widget::canvas::{Cache, Canvas};
use iced::widget::{button, column, container, row, stack, text};
use iced::widget::pane_grid::{self, Axis, Direction, PaneGrid};
use iced::{Border, Color, Element, Length, Size, Subscription, Task, Theme};

use colors::to_iced;
use session::{sanitize_title, GridSize, PaneId, Session};
use search::{SearchMsg, SearchState};
use view::{
    measure_cell, CellMetrics, Selecting, TerminalView, ViewEvent, DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MIN_FONT_SIZE,
};

const APP_TITLE: &str = "Patina";
/// Fenster-Icon (256 px), fest eingebettet.
const WINDOW_ICON_PNG: &[u8] = include_bytes!("../assets/logo/png/patina-icon-256.png");
const INITIAL_SIZE: Size = Size::new(960.0, 600.0);
/// Kleinste Rastergröße, die an die Shell gemeldet wird.
const MIN_COLUMNS: usize = 2;
const MIN_LINES: usize = 1;
/// Abstand zwischen Panes in Pixeln (hier sitzt der ziehbare Trenner).
const PANE_SPACING: f32 = 4.0;
/// Zusätzlicher Greifbereich um einen Trenner in Pixeln.
const SPLIT_GRAB_MARGIN: f32 = 4.0;
/// Kleinste Pane-Größe in Pixeln beim Ziehen eines Trenners.
const MIN_PANE_SIZE: f32 = 60.0;

/// Dekodiert das eingebettete Icon. Unter Wayland zeigt der Desktop das Icon über den
/// Eintrag der `.desktop`-Datei (App-ID); das Fenster-Icon wirkt dort, wo es unterstützt wird (X11).
fn window_icon() -> Option<iced::window::Icon> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(WINDOW_ICON_PNG)).read_info().ok()?;
    let (color, depth) = reader.output_color_type();
    if color != png::ColorType::Rgba || depth != png::BitDepth::Eight {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    iced::window::icon::from_rgba(pixels, info.width, info.height).ok()
}

fn main() -> iced::Result {
    // `--version` für Paket-Rauchtests und Fehlerberichte; startet kein Fenster.
    if matches!(std::env::args().nth(1).as_deref(), Some("--version" | "-V")) {
        println!("patina {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut app = iced::application(App::new, App::update, App::view);
    for font in view::FONT_FILES {
        app = app.font(font);
    }
    app
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .window(iced::window::Settings {
            size: INITIAL_SIZE,
            icon: window_icon(),
            platform_specific: iced::window::settings::PlatformSpecific {
                application_id: "io.github.chrweiss123.Patina".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        })
        .run()
}

/// Ein Terminal samt Zeichenzwischenspeicher.
struct Pane {
    id: PaneId,
    session: Session,
    cache: Cache,
    /// Von der Shell gesetzter Titel (bereinigt); leer = Standardtitel.
    title: String,
    /// Zuletzt gemeldete Größe der Zeichenfläche in Pixeln (für das Zoomen).
    area: Size,
    /// Suchleiste, solange sie offen ist.
    search: Option<SearchState>,
}

struct App {
    panes: pane_grid::State<Pane>,
    focus: pane_grid::Pane,
    next_id: PaneId,
    /// Kanal, über den alle Sitzungen ihre Ereignisse melden.
    tx: UnboundedSender<(PaneId, Event)>,
    /// Feste Shell für neue Panes (nur Tests); sonst `$SHELL`.
    shell: Option<Shell>,
    metrics: CellMetrics,
    /// Stand der Update-Anzeige.
    update: UpdateState,
    /// Version, für die der Nutzer „Später“ gewählt hat (bis zum nächsten Start).
    update_dismissed: Option<String>,
    /// Zuletzt bekannter Modifikatorzustand der Tastatur.
    modifiers: Modifiers,
}

/// Was der Update-Balken gerade zeigt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum UpdateState {
    #[default]
    Idle,
    /// Neue Version gefunden; wartet auf die Entscheidung des Nutzers.
    Available(updater::Available),
    /// Lädt, prüft und installiert.
    Installing(updater::Available),
    /// Fertig; wirkt nach einem Neustart.
    Installed(String),
    Failed(String),
}

#[derive(Clone)]
enum Message {
    /// Der Updater meldet eine neuere Version.
    UpdateFound(updater::Available),
    /// „Jetzt aktualisieren“.
    UpdateAccept,
    /// „Später“ bzw. „Schließen“.
    UpdateDismiss,
    /// Ergebnis der Installation (Version bzw. Fehlertext).
    UpdateFinished(Result<String, String>),
    /// Ereignis aus einer Sitzung.
    Term(PaneId, TermEvent),
    /// Meldung einer Ansicht.
    View(PaneId, ViewEvent),
    /// Tastaturereignis des Fensters.
    Key(keyboard::Event),
    /// Text aus dem Clipboard (oder der Primary-Selection) zum Einfügen.
    Paste(Option<String>),
    /// Ein Trenner wurde mit der Maus gezogen.
    GridResized(pane_grid::ResizeEvent),
    /// Eingabe in der Suchleiste eines Panes.
    Search(PaneId, SearchMsg),
    /// Escape und Alt+C, die das Eingabefeld der Suchleiste schon verarbeitet hat.
    SearchKey(keyboard::Event),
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

/// Fest eingebaute Tastenkürzel des Terminals.
enum Shortcut {
    Copy,
    Paste,
    /// Strg+Umschalt+O: darunter teilen.
    SplitBelow,
    /// Strg+Umschalt+E: daneben teilen.
    SplitBeside,
    /// Strg+Umschalt+W: Pane schließen.
    Close,
    /// Alt+Pfeil: Fokus verschieben.
    Focus(Direction),
    /// Strg+Umschalt+F: Suchleiste öffnen.
    Search,
    /// Strg+Plus/Minus/0: Schriftgröße.
    Zoom(Zoom),
}

/// Schritt beim Ändern der Schriftgröße.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zoom {
    In,
    Out,
    Reset,
}

fn shortcut(key: &Key, modifiers: Modifiers) -> Option<Shortcut> {
    if modifiers.alt() && !modifiers.control() && !modifiers.shift() {
        let Key::Named(named) = key else {
            return None;
        };
        return match named {
            Named::ArrowLeft => Some(Shortcut::Focus(Direction::Left)),
            Named::ArrowRight => Some(Shortcut::Focus(Direction::Right)),
            Named::ArrowUp => Some(Shortcut::Focus(Direction::Up)),
            Named::ArrowDown => Some(Shortcut::Focus(Direction::Down)),
            _ => None,
        };
    }
    // Zoom: „+“ ist auf der deutschen Tastatur eine eigene Taste (auch Ziffernblock);
    // „=“ bzw. Umschalt+„=“ deckt andere Layouts ab.
    if modifiers.control() && !modifiers.alt() {
        if let Key::Character(character) = key {
            match character.as_str() {
                "+" | "=" => return Some(Shortcut::Zoom(Zoom::In)),
                "-" | "_" => return Some(Shortcut::Zoom(Zoom::Out)),
                "0" => return Some(Shortcut::Zoom(Zoom::Reset)),
                _ => {}
            }
        }
    }
    if !(modifiers.control() && modifiers.shift()) || modifiers.alt() {
        return None;
    }
    let Key::Character(character) = key else {
        return None;
    };
    match character.to_lowercase().as_str() {
        "f" => Some(Shortcut::Search),
        "c" => Some(Shortcut::Copy),
        "v" => Some(Shortcut::Paste),
        "o" => Some(Shortcut::SplitBelow),
        "e" => Some(Shortcut::SplitBeside),
        "w" => Some(Shortcut::Close),
        _ => None,
    }
}

impl App {
    fn new() -> (Self, Task<Message>) {
        Self::with_shell(None)
    }

    /// Startet mit einer bestimmten Shell (`None`: `$SHELL`).
    fn with_shell(shell: Option<Shell>) -> (Self, Task<Message>) {
        let metrics = measure_cell(DEFAULT_FONT_SIZE);
        let (tx, rx) = mpsc::unbounded();
        let size = grid_size(INITIAL_SIZE, metrics);
        let session = match Session::new(1, shell.clone(), None, size, cell_pixels(metrics), tx.clone()) {
            Ok(session) => session,
            Err(err) => {
                eprintln!("Shell konnte nicht gestartet werden: {err}");
                std::process::exit(1);
            }
        };
        let (panes, focus) = pane_grid::State::new(Pane::new(1, session));
        let events = rx.filter_map(|(id, event): (PaneId, Event)| async move {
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
        let app = Self {
            panes,
            focus,
            next_id: 2,
            tx,
            shell,
            metrics,
            update: UpdateState::Idle,
            update_dismissed: None,
            modifiers: Modifiers::empty(),
        };
        (app, Task::stream(events))
    }

    fn pane_handle(&self, id: PaneId) -> Option<pane_grid::Pane> {
        self.panes.iter().find(|(_, pane)| pane.id == id).map(|(handle, _)| *handle)
    }

    fn focused(&self) -> &Pane {
        self.panes.get(self.focus).expect("fokussiertes Pane existiert")
    }

    fn focused_mut(&mut self) -> &mut Pane {
        self.panes.get_mut(self.focus).expect("fokussiertes Pane existiert")
    }

    /// Setzt den Fokus; Cursor-Darstellung beider Panes wird neu gezeichnet.
    fn set_focus(&mut self, handle: pane_grid::Pane) {
        if handle == self.focus {
            return;
        }
        for h in [self.focus, handle] {
            if let Some(pane) = self.panes.get(h) {
                pane.cache.clear();
            }
        }
        self.focus = handle;
    }

    /// Teilt das fokussierte Pane; die neue Shell startet im selben Verzeichnis.
    fn split_focused(&mut self, axis: Axis) {
        let focused = self.focused();
        let current = focused.session.window_size();
        let (columns, lines) = (usize::from(current.num_cols), usize::from(current.num_lines));
        let size = match axis {
            Axis::Horizontal => GridSize { columns, lines: (lines / 2).max(MIN_LINES) },
            Axis::Vertical => GridSize { columns: (columns / 2).max(MIN_COLUMNS), lines },
        };
        let cwd = focused.session.working_directory();
        let id = self.next_id;
        let session = Session::new(
            id,
            self.shell.clone(),
            cwd,
            size,
            cell_pixels(self.metrics),
            self.tx.clone(),
        );
        match session {
            Ok(session) => {
                if let Some((handle, _)) = self.panes.split(axis, self.focus, Pane::new(id, session)) {
                    self.next_id += 1;
                    self.set_focus(handle);
                }
            }
            Err(err) => eprintln!("Neue Shell konnte nicht gestartet werden: {err}"),
        }
    }

    /// Schließt ein Pane; das letzte Pane beendet das Programm.
    fn close_pane(&mut self, handle: pane_grid::Pane) -> Task<Message> {
        if self.panes.len() <= 1 {
            return iced::exit();
        }
        if let Some((_closed, sibling)) = self.panes.close(handle) {
            if handle == self.focus {
                self.focus = sibling;
                if let Some(pane) = self.panes.get(sibling) {
                    pane.cache.clear();
                }
            }
        }
        Task::none()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::UpdateFound(available) => {
                // Nur anzeigen, wenn gerade nichts anderes läuft und nicht „Später“ gewählt wurde.
                if self.update == UpdateState::Idle && self.update_dismissed.as_ref() != Some(&available.version) {
                    self.update = UpdateState::Available(available);
                }
                return Task::none();
            }
            Message::UpdateAccept => {
                let UpdateState::Available(available) = self.update.clone() else {
                    return Task::none();
                };
                if !available.installable() {
                    return Task::none();
                }
                self.update = UpdateState::Installing(available.clone());
                return Task::perform(
                    async move {
                        let version = available.version.clone();
                        updater::blocking(move || updater::install(&available))
                            .await
                            .and_then(|result| result)
                            .map(|()| version)
                    },
                    Message::UpdateFinished,
                );
            }
            Message::UpdateDismiss => {
                // Beim Installieren ist kein Abbruch möglich; sonst Balken schließen.
                match &self.update {
                    UpdateState::Installing(_) => {}
                    UpdateState::Available(available) => {
                        self.update_dismissed = Some(available.version.clone());
                        self.update = UpdateState::Idle;
                    }
                    _ => self.update = UpdateState::Idle,
                }
                return Task::none();
            }
            Message::UpdateFinished(result) => {
                self.update = match result {
                    Ok(version) => UpdateState::Installed(version),
                    Err(error) => UpdateState::Failed(error),
                };
                return Task::none();
            }
            Message::Term(id, event) => {
                let Some(handle) = self.pane_handle(id) else {
                    return Task::none();
                };
                if matches!(event, TermEvent::Exit) {
                    return self.close_pane(handle);
                }
                let Some(pane) = self.panes.get_mut(handle) else {
                    return Task::none();
                };
                match event {
                    TermEvent::Wakeup => {
                        pane.session.wakeup_handled();
                        // Neue Ausgabe: Treffer der offenen Suche nachziehen.
                        if let Some(search) = &mut pane.search {
                            search.refresh(&pane.session.term.lock());
                        }
                        pane.cache.clear();
                    }
                    // Titel nur als reiner Text, bereinigt und gekürzt.
                    TermEvent::Title(title) => pane.title = sanitize_title(&title),
                    TermEvent::ResetTitle => pane.title.clear(),
                    TermEvent::PtyWrite(text) => pane.session.write(text.into_bytes()),
                    TermEvent::ColorRequest(index, format) => {
                        let color = colors::rgb_for_index(index, pane.session.term.lock().colors());
                        pane.session.write(format(color).into_bytes());
                    }
                    TermEvent::TextAreaSizeRequest(format) => {
                        pane.session.write(format(pane.session.window_size()).into_bytes());
                    }
                    TermEvent::Exit => {}
                }
            }
            Message::View(id, event) => return self.update_view(id, event),
            Message::Key(keyboard::Event::KeyPressed { key, modifiers, text, .. }) => {
                self.modifiers = modifiers;
                return self.key_pressed(&key, modifiers, text.as_deref());
            }
            Message::Key(keyboard::Event::KeyReleased { modifiers, .. })
            | Message::Key(keyboard::Event::ModifiersChanged(modifiers)) => self.modifiers = modifiers,
            Message::SearchKey(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                self.modifiers = modifiers;
                if self.focused().search.is_some() {
                    return self.search_key(&key, modifiers).unwrap_or_else(Task::none);
                }
            }
            Message::SearchKey(_) => {}
            Message::Search(id, msg) => return self.update_search(id, msg),
            Message::Paste(Some(text)) => {
                let pane = self.focused();
                let bytes = keys::prepare_paste(&text, pane.session.mode());
                pane.session.scroll_to_bottom();
                pane.session.write(bytes);
                pane.cache.clear();
            }
            Message::Paste(None) => {}
            Message::GridResized(event) => self.panes.resize(event.split, event.ratio),
        }
        Task::none()
    }

    fn key_pressed(&mut self, key: &Key, modifiers: Modifiers, text: Option<&str>) -> Task<Message> {
        let searching = self.focused().search.is_some();
        if searching {
            if let Some(task) = self.search_key(key, modifiers) {
                return task;
            }
        }
        match shortcut(key, modifiers) {
            Some(Shortcut::Search) => return self.open_search(),
            Some(Shortcut::Zoom(step)) => {
                self.zoom(step);
                return Task::none();
            }
            // Bei offener Suchleiste landet nichts in der Shell.
            Some(Shortcut::Paste) if searching => return Task::none(),
            Some(Shortcut::Copy) => {
                return match self.focused().session.selection_text() {
                    Some(text) => iced::clipboard::write(text),
                    None => Task::none(),
                };
            }
            Some(Shortcut::Paste) => return iced::clipboard::read().map(Message::Paste),
            Some(Shortcut::SplitBelow) => {
                self.split_focused(Axis::Horizontal);
                return Task::none();
            }
            Some(Shortcut::SplitBeside) => {
                self.split_focused(Axis::Vertical);
                return Task::none();
            }
            Some(Shortcut::Close) => return self.close_pane(self.focus),
            Some(Shortcut::Focus(direction)) => {
                if let Some(next) = self.panes.adjacent(self.focus, direction) {
                    self.set_focus(next);
                }
                return Task::none();
            }
            None => {}
        }
        if searching {
            return Task::none();
        }
        let pane = self.focused();
        if let Some(bytes) = keys::encode(key, modifiers, text, pane.session.mode()) {
            pane.session.clear_selection();
            pane.session.scroll_to_bottom();
            pane.session.write(bytes);
            pane.cache.clear();
        }
        Task::none()
    }

    /// Ändert die Schriftgröße des Fensters und passt alle Panes an die neue Zellgröße an.
    fn zoom(&mut self, step: Zoom) {
        let current = self.metrics.font_size;
        let target = match step {
            Zoom::In => current + 1.0,
            Zoom::Out => current - 1.0,
            Zoom::Reset => DEFAULT_FONT_SIZE,
        }
        .clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if target == current {
            return;
        }
        let old = self.metrics;
        self.metrics = measure_cell(target);
        let metrics = self.metrics;
        for (_, pane) in self.panes.iter_mut() {
            pane.apply_metrics(old, metrics);
        }
    }

    /// Öffnet die Suchleiste im fokussierten Pane (bzw. setzt den Fokus wieder ins Eingabefeld).
    fn open_search(&mut self) -> Task<Message> {
        let pane = self.focused_mut();
        let search = pane.search.get_or_insert_with(|| {
            SearchState::new(pane.session.term.lock().grid().display_offset())
        });
        iced::widget::operation::focus(search.id.clone())
    }

    /// Tasten der Suchleiste; `None`, wenn die Taste nicht dazugehört.
    fn search_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        let id = self.focused().id;
        let msg = match key {
            Key::Named(Named::Escape) => SearchMsg::Close,
            Key::Named(Named::Enter) if modifiers.shift() => SearchMsg::Prev,
            Key::Named(Named::Enter) => SearchMsg::Next,
            Key::Character(c)
                if modifiers.alt() && !modifiers.control() && !modifiers.shift() && c.eq_ignore_ascii_case("c") =>
            {
                SearchMsg::ToggleCase
            }
            _ => return None,
        };
        Some(self.update_search(id, msg))
    }

    fn update_search(&mut self, id: PaneId, msg: SearchMsg) -> Task<Message> {
        let Some(handle) = self.pane_handle(id) else {
            return Task::none();
        };
        // Alt+C wird vom Eingabefeld zuerst als Zeichen „c“ eingetragen; das gilt nicht als Eingabe.
        let alt_held = self.modifiers.alt();
        let Some(pane) = self.panes.get_mut(handle) else {
            return Task::none();
        };
        let Some(search) = &mut pane.search else {
            return Task::none();
        };
        let mut term = pane.session.term.lock();
        match msg {
            SearchMsg::Input(query) => {
                if !alt_held {
                    search.set_query(&query, &mut term);
                }
            }
            SearchMsg::Next => search.step(true, &mut term),
            SearchMsg::Prev => search.step(false, &mut term),
            SearchMsg::ToggleCase => search.toggle_case(&mut term),
            SearchMsg::Close => {
                search.restore_position(&mut term);
                drop(term);
                pane.search = None;
            }
        }
        pane.cache.clear();
        Task::none()
    }

    fn update_view(&mut self, id: PaneId, event: ViewEvent) -> Task<Message> {
        let Some(handle) = self.pane_handle(id) else {
            return Task::none();
        };
        // Ein Klick oder Mittelklick in ein Pane gibt ihm den Fokus.
        if matches!(
            event,
            ViewEvent::Select(Selecting::Start { .. }) | ViewEvent::PastePrimary | ViewEvent::OpenLink(_)
        ) {
            self.set_focus(handle);
        }
        let metrics = self.metrics;
        let Some(pane) = self.panes.get_mut(handle) else {
            return Task::none();
        };
        match event {
            ViewEvent::Resized(size) => {
                pane.area = size;
                let grid = grid_size(size, metrics);
                let current = pane.session.window_size();
                if (grid.columns, grid.lines)
                    != (usize::from(current.num_cols), usize::from(current.num_lines))
                {
                    pane.session.resize(grid, cell_pixels(metrics));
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
                    // Die Eingaben gehören weiter der Suchleiste, nicht der Shell.
                    if let Some(search) = &pane.search {
                        return iced::widget::operation::focus(search.id.clone());
                    }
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
            ViewEvent::PastePrimary => return iced::clipboard::read_primary().map(Message::Paste),
            ViewEvent::OpenLink(url) => {
                if let Err(err) = links::open(&url) {
                    eprintln!("Adresse konnte nicht geöffnet werden: {err}");
                }
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let single = self.panes.len() == 1;
        let grid = PaneGrid::new(&self.panes, |handle, pane, _maximized| {
            let focused = handle == self.focus;
            let terminal = TerminalView {
                term: &pane.session.term,
                cache: &pane.cache,
                metrics: self.metrics,
                focused,
                highlight: pane.search.as_ref().map_or(search::Highlight::NONE, SearchState::highlight),
            };
            let id = pane.id;
            let canvas = Element::from(Canvas::new(terminal).width(Length::Fill).height(Length::Fill))
                .map(move |event| Message::View(id, event));
            // Ein Pixel Innenabstand, damit der Rahmen nicht vom Canvas überdeckt wird.
            let body = container(canvas)
                .padding(1)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_theme| container::Style {
                    border: Border {
                        // Der Fokus-Rahmen erscheint erst, wenn es mehrere Panes gibt.
                        color: if single { Color::TRANSPARENT } else { pane_border(focused) },
                        width: 1.0,
                        radius: 0.0.into(),
                    },
                    ..container::Style::default()
                });
            let content: Element<'_, Message> = match &pane.search {
                Some(search) => {
                    let bar = Element::from(search::bar(search)).map(move |msg| Message::Search(id, msg));
                    let overlay = container(bar)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .padding(6)
                        .align_x(iced::alignment::Horizontal::Right)
                        .align_y(iced::alignment::Vertical::Top);
                    stack![body, overlay].into()
                }
                None => body.into(),
            };
            pane_grid::Content::new(content)
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .spacing(PANE_SPACING)
        .min_size(MIN_PANE_SIZE)
        .on_resize(SPLIT_GRAB_MARGIN, Message::GridResized)
        .style(|_theme| pane_grid::Style {
            hovered_region: pane_grid::Highlight {
                background: iced::Background::Color(Color::TRANSPARENT),
                border: Border::default(),
            },
            hovered_split: pane_grid::Line { color: pane_border(true), width: PANE_SPACING },
            picked_split: pane_grid::Line { color: pane_border(true), width: PANE_SPACING },
        });
        match self.update_banner() {
            Some(banner) => column![banner, grid].into(),
            None => grid.into(),
        }
    }

    /// Dezenter Hinweis oben im Fenster, solange es etwas zum Update zu sagen gibt.
    fn update_banner(&self) -> Option<Element<'_, Message>> {
        let action = |label: &'static str, message: Message| button(text(label).size(14)).on_press(message).padding([2, 10]);
        let (message, buttons): (String, Vec<Element<'_, Message>>) = match &self.update {
            UpdateState::Idle => return None,
            UpdateState::Available(a) if a.installable() => (
                format!("Patina {} ist verfügbar.", a.version),
                vec![
                    action("Jetzt aktualisieren", Message::UpdateAccept).into(),
                    action("Später", Message::UpdateDismiss).into(),
                ],
            ),
            UpdateState::Available(a) => (
                format!("Patina {} ist verfügbar. {}", a.version, a.manual_hint()),
                vec![action("Später", Message::UpdateDismiss).into()],
            ),
            UpdateState::Installing(a) => (format!("Lade und prüfe Patina {} …", a.version), vec![]),
            UpdateState::Installed(version) => (
                format!("Patina {version} ist installiert. Starte Patina neu, um sie zu nutzen."),
                vec![action("Schließen", Message::UpdateDismiss).into()],
            ),
            UpdateState::Failed(error) => (
                format!("Aktualisierung fehlgeschlagen: {error}"),
                vec![action("Schließen", Message::UpdateDismiss).into()],
            ),
        };
        let content = row![text(message).size(14).width(Length::Fill)]
            .extend(buttons)
            .spacing(8)
            .align_y(iced::Alignment::Center);
        Some(
            container(content)
                .padding([4, 8])
                .width(Length::Fill)
                .style(|_theme| container::Style {
                    background: Some(iced::Background::Color(Color::from_rgb8(0x1e, 0x2a, 0x26))),
                    text_color: Some(to_iced(colors::FOREGROUND)),
                    border: Border { color: pane_border(true), width: 1.0, radius: 0.0.into() },
                    ..container::Style::default()
                })
                .into(),
        )
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            // Escape und Alt+C verarbeitet das Eingabefeld der Suchleiste zuerst; sie
            // gelten trotzdem für die Suche. Alles andere kommt nur, wenn es unbehandelt blieb.
            iced::event::listen_with(|event, status, _window| match event {
                iced::Event::Keyboard(event) if status == iced::event::Status::Captured => {
                    Some(Message::SearchKey(event))
                }
                iced::Event::Keyboard(event) => Some(Message::Key(event)),
                _ => None,
            }),
            updater::subscription().map(Message::UpdateFound),
        ])
    }

    /// Fenstertitel: Titel der Shell im fokussierten Pane.
    fn title(&self) -> String {
        let title = &self.focused().title;
        if title.is_empty() { APP_TITLE.to_owned() } else { title.clone() }
    }

    fn theme(&self) -> Theme {
        Theme::custom(
            "Patina",
            iced::theme::Palette {
                background: to_iced(colors::BACKGROUND),
                text: to_iced(colors::FOREGROUND),
                primary: pane_border(true),
                success: to_iced(colors::FOREGROUND),
                warning: to_iced(colors::FOREGROUND),
                danger: to_iced(colors::FOREGROUND),
            },
        )
    }
}

impl Pane {
    fn new(id: PaneId, session: Session) -> Self {
        Self { id, session, cache: Cache::new(), title: String::new(), area: Size::ZERO, search: None }
    }

    /// Passt das Raster an eine geänderte Zellgröße (Zoom) an und meldet es der Shell.
    fn apply_metrics(&mut self, old: CellMetrics, new: CellMetrics) {
        let current = self.session.window_size();
        let area = if self.area.width >= 1.0 && self.area.height >= 1.0 {
            self.area
        } else {
            Size::new(
                f32::from(current.num_cols) * old.width,
                f32::from(current.num_lines) * old.height,
            )
        };
        self.session.resize(grid_size(area, new), cell_pixels(new));
        self.cache.clear();
    }
}

/// Rahmenfarbe eines Panes: Akzent bei Fokus, sonst dezent.
fn pane_border(focused: bool) -> Color {
    if focused {
        Color::from_rgb8(0x5f, 0x8f, 0xd7)
    } else {
        Color::from_rgb8(0x3a, 0x3a, 0x3e)
    }
}

/// Zellgröße in ganzen Pixeln für die PTY-Größenmeldung.
fn cell_pixels(metrics: CellMetrics) -> (u16, u16) {
    (metrics.width as u16, metrics.height as u16)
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
    use iced::keyboard::key::{NativeCode, Physical};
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

    fn chord(app: &mut App, letter: &str) {
        let _ = app.update(press(
            Key::Character(letter.into()),
            Modifiers::CTRL | Modifiers::SHIFT,
            None,
        ));
    }

    fn alt_arrow(app: &mut App, named: Named) {
        let _ = app.update(press(Key::Named(named), Modifiers::ALT, None));
    }

    fn screen(app: &App) -> String {
        app.focused().session.visible_text()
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

    fn offer(kind: updater::InstallKind, with_asset: bool) -> updater::Available {
        updater::Available {
            tag: "v9.9.9".into(),
            version: "9.9.9".into(),
            kind,
            asset: with_asset.then(|| updater::Asset {
                name: "patina_9.9.9_amd64.deb".into(),
                url: "https://example.invalid/p".into(),
                signature_url: "https://example.invalid/p.minisig".into(),
            }),
        }
    }

    #[test]
    fn update_banner_follows_the_users_choice() {
        let mut app = app();
        assert!(app.update_banner().is_none());

        // Angebot erscheint; „Später“ blendet es aus und merkt sich die Version.
        let deb = offer(updater::InstallKind::Deb, true);
        let _ = app.update(Message::UpdateFound(deb.clone()));
        assert_eq!(app.update, UpdateState::Available(deb.clone()));
        assert!(app.update_banner().is_some());
        let _ = app.update(Message::UpdateDismiss);
        assert_eq!(app.update, UpdateState::Idle);
        // Die tägliche Prüfung zeigt dieselbe Version nicht erneut an.
        let _ = app.update(Message::UpdateFound(deb));
        assert_eq!(app.update, UpdateState::Idle);

        // Ohne Selbst-Update (z. B. Arch) gibt es nur den Hinweis; „Aktualisieren“ tut nichts.
        let arch = offer(updater::InstallKind::Arch, false);
        app.update_dismissed = None;
        let _ = app.update(Message::UpdateFound(arch.clone()));
        let _ = app.update(Message::UpdateAccept);
        assert_eq!(app.update, UpdateState::Available(arch));
        let _ = app.update(Message::UpdateDismiss);

        // Während der Installation ist „Schließen“ wirkungslos; das Ergebnis ersetzt den Zustand.
        app.update = UpdateState::Installing(offer(updater::InstallKind::Deb, true));
        let _ = app.update(Message::UpdateDismiss);
        assert!(matches!(app.update, UpdateState::Installing(_)));
        let _ = app.update(Message::UpdateFinished(Err("kaputt".into())));
        assert_eq!(app.update, UpdateState::Failed("kaputt".into()));
        let _ = app.update(Message::UpdateDismiss);
        assert_eq!(app.update, UpdateState::Idle);
        let _ = app.update(Message::UpdateFinished(Ok("9.9.9".into())));
        assert_eq!(app.update, UpdateState::Installed("9.9.9".into()));
    }

    #[test]
    fn embedded_window_icon_decodes() {
        assert!(window_icon().is_some());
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
    fn double_click_selects_a_word_and_typing_clears_it() {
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
        assert_eq!(app.focused().session.selection_text().as_deref(), Some("wort-xyz"));

        type_text(&mut app, "x");
        assert_eq!(app.focused().session.selection_text(), None);
    }

    #[test]
    fn split_focus_and_close() {
        let mut app = app();
        let first = app.focus;
        type_text(&mut app, "echo erstes");
        enter(&mut app);
        assert!(wait_for(&app, "erstes"));

        // Strg+Umschalt+O: darunter teilen, Fokus wandert ins neue Pane.
        chord(&mut app, "O");
        assert_eq!(app.panes.len(), 2);
        let second = app.focus;
        assert_ne!(first, second);
        type_text(&mut app, "echo zweites");
        enter(&mut app);
        assert!(wait_for(&app, "zweites"));
        assert!(!screen(&app).contains("erstes"), "neues Pane hat eigenen Bildschirm");

        // Alt+Pfeil hoch/runter wechselt den Fokus; in Richtung Rand passiert nichts.
        alt_arrow(&mut app, Named::ArrowUp);
        assert_eq!(app.focus, first);
        alt_arrow(&mut app, Named::ArrowUp);
        assert_eq!(app.focus, first);
        alt_arrow(&mut app, Named::ArrowLeft);
        assert_eq!(app.focus, first);
        alt_arrow(&mut app, Named::ArrowDown);
        assert_eq!(app.focus, second);

        // Strg+Umschalt+E teilt daneben; links/rechts wechseln den Fokus.
        chord(&mut app, "E");
        assert_eq!(app.panes.len(), 3);
        let third = app.focus;
        alt_arrow(&mut app, Named::ArrowLeft);
        assert_eq!(app.focus, second);
        alt_arrow(&mut app, Named::ArrowRight);
        assert_eq!(app.focus, third);

        // Strg+Umschalt+W schließt das fokussierte Pane, der Fokus geht an den Nachbarn.
        chord(&mut app, "W");
        assert_eq!(app.panes.len(), 2);
        assert_eq!(app.focus, second);
    }

    #[test]
    fn exit_in_the_shell_closes_only_that_pane() {
        let mut app = app();
        chord(&mut app, "E");
        assert_eq!(app.panes.len(), 2);
        let closed = app.focused().id;
        let _ = app.update(Message::Term(closed, TermEvent::Exit));
        assert_eq!(app.panes.len(), 1);
        assert_ne!(app.focused().id, closed);
        // Ein weiteres Ereignis des schon geschlossenen Panes wird ignoriert.
        let _ = app.update(Message::Term(closed, TermEvent::Exit));
        assert_eq!(app.panes.len(), 1);
    }

    fn ctrl(app: &mut App, character: &str, shift: bool) {
        let modifiers = if shift { Modifiers::CTRL | Modifiers::SHIFT } else { Modifiers::CTRL };
        let _ = app.update(press(Key::Character(character.into()), modifiers, None));
    }

    #[test]
    fn zoom_changes_font_size_within_limits() {
        let mut app = app();
        let start = app.metrics;
        assert_eq!(start.font_size, DEFAULT_FONT_SIZE);

        // „+“ (eigene Taste), „=“ und Umschalt+„=“ vergrößern; „-“ verkleinert.
        ctrl(&mut app, "+", false);
        assert_eq!(app.metrics.font_size, 15.0);
        assert!(app.metrics.width > start.width && app.metrics.height > start.height);
        ctrl(&mut app, "=", false);
        ctrl(&mut app, "+", true);
        assert_eq!(app.metrics.font_size, 17.0);
        ctrl(&mut app, "-", false);
        assert_eq!(app.metrics.font_size, 16.0);

        // Strg+0 stellt den Standard wieder her.
        ctrl(&mut app, "0", false);
        assert_eq!(app.metrics.font_size, DEFAULT_FONT_SIZE);

        // Grenzen 8 und 32.
        for _ in 0..40 {
            ctrl(&mut app, "-", false);
        }
        assert_eq!(app.metrics.font_size, MIN_FONT_SIZE);
        for _ in 0..40 {
            ctrl(&mut app, "+", false);
        }
        assert_eq!(app.metrics.font_size, MAX_FONT_SIZE);
    }

    #[test]
    fn zoom_resizes_the_grid_and_the_shell() {
        let mut app = app();
        // Fläche wie vom Fenster gemeldet; das Raster folgt der Zellgröße.
        let _ = app.update(Message::View(1, ViewEvent::Resized(Size::new(800.0, 400.0))));
        let before = app.focused().session.window_size();
        ctrl(&mut app, "+", false);
        ctrl(&mut app, "+", false);
        ctrl(&mut app, "+", false);
        let after = app.focused().session.window_size();
        assert!(after.num_cols < before.num_cols && after.num_lines < before.num_lines);
        assert_eq!(usize::from(after.num_cols), grid_size(Size::new(800.0, 400.0), app.metrics).columns);

        // Die Shell erfährt die neue Größe.
        type_text(&mut app, "stty size");
        enter(&mut app);
        let expected = format!("{} {}", after.num_lines, after.num_cols);
        assert!(wait_for(&app, &expected), "{}", screen(&app));
    }

    #[test]
    fn search_bar_captures_keys_and_restores_the_view() {
        let mut app = app();
        type_text(&mut app, "seq 1 80; echo ende");
        enter(&mut app);
        assert!(wait_for(&app, "ende"));

        chord(&mut app, "F");
        assert!(app.focused().search.is_some());

        // Eingaben gehen nicht an die Shell, auch keine Pfeiltasten oder Enter.
        let _ = app.update(press(Key::Named(Named::ArrowUp), Modifiers::empty(), None));
        let _ = app.update(press(Key::Character("x".into()), Modifiers::empty(), Some("x")));
        let id = app.focused().id;
        let _ = app.update(Message::Search(id, SearchMsg::Input("7".into())));
        {
            let search = app.focused().search.as_ref().unwrap();
            // 7, 17, 27 … 77 sowie 70–79 in den ausgegebenen Zahlen.
            assert!(search.matches.len() > 10, "{}", search.matches.len());
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(!screen(&app).contains("xx"), "{}", screen(&app));

        // Enter / Umschalt+Enter wandern durch die Treffer.
        let first = app.focused().search.as_ref().unwrap().current;
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::empty(), None));
        let second = app.focused().search.as_ref().unwrap().current;
        assert_ne!(first, second);
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::SHIFT, None));
        assert_eq!(app.focused().search.as_ref().unwrap().current, first);

        // Alt+C schaltet die Groß-/Kleinschreibung um.
        assert!(!app.focused().search.as_ref().unwrap().case_sensitive);
        let _ = app.update(press(Key::Character("c".into()), Modifiers::ALT, None));
        assert!(app.focused().search.as_ref().unwrap().case_sensitive);

        // Escape schließt die Leiste und stellt die Position wieder her.
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.focused().search.is_none());
        assert_eq!(app.focused().session.term.lock().grid().display_offset(), 0);

        // Danach erreichen Eingaben die Shell wieder.
        type_text(&mut app, "echo zurueck");
        enter(&mut app);
        assert!(wait_for(&app, "zurueck"), "{}", screen(&app));
    }

    #[test]
    fn click_focuses_a_pane() {
        let mut app = app();
        let first = app.focus;
        let first_id = app.focused().id;
        chord(&mut app, "E");
        assert_ne!(app.focus, first);
        let point = Point::new(Line(0), Column(0));
        let _ = app.update(Message::View(
            first_id,
            ViewEvent::Select(Selecting::Start { kind: SelectionType::Simple, point, side: Side::Left }),
        ));
        assert_eq!(app.focus, first);
    }
}
