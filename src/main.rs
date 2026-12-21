// SPDX-License-Identifier: GPL-3.0-or-later
//! Patina – schlankes Terminal mit Split-Panes.

mod boxdraw;
mod colors;
mod keys;
mod links;
mod menu;
mod search;
mod session;
mod titlebar;
mod updater;
mod view;

use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::tty::Shell;
use alacritty_terminal::vte::ansi::Rgb;
use iced::futures::channel::mpsc::{self, UnboundedSender};
use iced::futures::StreamExt;
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::widget::canvas::{Cache, Canvas};
use iced::widget::{button, column, container, keyed, row, stack, text};
use iced::widget::pane_grid::{self, Axis, Direction, PaneGrid};
use iced::{Border, Color, Element, Length, Size, Subscription, Task, Theme};

use colors::to_iced;
use session::{sanitize_title, GridSize, PaneId, Session};
use search::{SearchMsg, SearchState};
use titlebar::{Bar, TabId, TabLabel};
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
/// Größter Abstand zweier Klicks auf die Kopfleiste für einen Doppelklick.
const DOUBLE_CLICK_INTERVAL: Duration = Duration::from_millis(400);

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
    // Token der Startbenachrichtigung nicht an Kindprozesse weitergeben.
    session::clear_startup_env();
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
            // Die Kopfleiste (titlebar.rs) ersetzt die Fensterdekoration.
            decorations: false,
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
    /// Zuletzt gemeldete Größe der Zeichenfläche in Pixeln (für das Zoomen, auch in unsichtbaren Tabs).
    area: Size,
    /// Suchleiste, solange sie offen ist.
    search: Option<SearchState>,
}

/// Ein Tab mit eigenen Split-Panes.
struct Tab {
    id: TabId,
    panes: pane_grid::State<Pane>,
    focus: pane_grid::Pane,
}

struct App {
    tabs: Vec<Tab>,
    /// Index des sichtbaren Tabs in `tabs`.
    active: usize,
    /// Pane-IDs sind über alle Tabs hinweg eindeutig.
    next_id: PaneId,
    next_tab_id: TabId,
    /// Kanal, über den alle Sitzungen ihre Ereignisse melden.
    tx: UnboundedSender<(PaneId, Event)>,
    /// Feste Shell für neue Panes (nur Tests); sonst `$SHELL`.
    shell: Option<Shell>,
    metrics: CellMetrics,
    /// Stand der Update-Anzeige.
    update: UpdateState,
    /// Version, für die der Nutzer „Später“ gewählt hat (bis zum nächsten Start).
    update_dismissed: Option<String>,
    /// Geöffnetes Kontextmenü (Rechtsklick), sonst `None`.
    menu: Option<menu::State>,
    /// Tab unter dem Mauszeiger.
    hovered_tab: Option<TabId>,
    /// Tab, der gerade mit der Maus verschoben wird.
    dragging_tab: Option<TabId>,
    window_width: f32,
    maximized: bool,
    /// Zeitpunkt des letzten Drucks auf die freie Kopfleiste (Doppelklick).
    last_bar_press: Option<Instant>,
    logo: titlebar::Logo,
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
    /// Meldung des Kontextmenüs.
    Menu(menu::Message),
    /// Ereignis der Kopfleiste.
    Title(titlebar::Event),
    /// Die linke Maustaste wurde losgelassen, während ein Tab gezogen wurde.
    TabDragEnd,
    /// Neue Fenstergröße.
    WindowResized(Size),
    /// Ist das Fenster maximiert?
    Maximized(bool),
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
    /// Strg+Umschalt+A: alles markieren.
    SelectAll,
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
    /// Strg+Umschalt+T: neuer Tab.
    NewTab,
    /// Strg+Bild↑/↓: vorheriger bzw. nächster Tab (zyklisch).
    SwitchTab(isize),
    /// Strg+Umschalt+Bild↑/↓: aktiven Tab nach links bzw. rechts verschieben.
    MoveTab(isize),
}

/// Schritt beim Ändern der Schriftgröße.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zoom {
    In,
    Out,
    Reset,
}

fn shortcut(key: &Key, modifiers: Modifiers) -> Option<Shortcut> {
    // Strg+Bild↑/↓ gehört den Tabs und darf nie bei der Shell ankommen.
    if modifiers.control() && !modifiers.alt() {
        if let Key::Named(named @ (Named::PageUp | Named::PageDown)) = key {
            let step = if matches!(named, Named::PageUp) { -1 } else { 1 };
            return Some(if modifiers.shift() { Shortcut::MoveTab(step) } else { Shortcut::SwitchTab(step) });
        }
    }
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
        "a" => Some(Shortcut::SelectAll),
        "o" => Some(Shortcut::SplitBelow),
        "e" => Some(Shortcut::SplitBeside),
        "w" => Some(Shortcut::Close),
        "t" => Some(Shortcut::NewTab),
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
            tabs: vec![Tab { id: 1, panes, focus }],
            active: 0,
            next_id: 2,
            next_tab_id: 2,
            tx,
            shell,
            metrics,
            update: UpdateState::Idle,
            update_dismissed: None,
            menu: None,
            hovered_tab: None,
            dragging_tab: None,
            window_width: INITIAL_SIZE.width,
            maximized: false,
            last_bar_press: None,
            logo: titlebar::Logo::load(),
            modifiers: Modifiers::empty(),
        };
        (app, Task::stream(events))
    }

    /// Der sichtbare Tab.
    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    /// Pane im sichtbaren Tab.
    #[allow(dead_code)] // Schnittstelle für Funktionen, die ein Pane per ID ansprechen
    fn pane_handle(&self, id: PaneId) -> Option<pane_grid::Pane> {
        self.tab().panes.iter().find(|(_, pane)| pane.id == id).map(|(handle, _)| *handle)
    }

    /// Tab-Index und Pane in beliebigem Tab (auch unsichtbaren).
    fn locate(&self, id: PaneId) -> Option<(usize, pane_grid::Pane)> {
        self.tabs.iter().enumerate().find_map(|(index, tab)| {
            tab.panes.iter().find(|(_, pane)| pane.id == id).map(|(handle, _)| (index, *handle))
        })
    }

    fn tab_index(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    fn focused(&self) -> &Pane {
        let tab = self.tab();
        tab.panes.get(tab.focus).expect("fokussiertes Pane existiert")
    }

    fn focused_mut(&mut self) -> &mut Pane {
        let tab = self.tab_mut();
        tab.panes.get_mut(tab.focus).expect("fokussiertes Pane existiert")
    }

    /// Setzt den Fokus im sichtbaren Tab; Cursor-Darstellung beider Panes wird neu gezeichnet.
    fn set_focus(&mut self, handle: pane_grid::Pane) {
        let tab = self.tab_mut();
        if handle == tab.focus {
            return;
        }
        for h in [tab.focus, handle] {
            if let Some(pane) = tab.panes.get(h) {
                pane.cache.clear();
            }
        }
        tab.focus = handle;
    }

    /// Startet eine neue Sitzung mit frischer Pane-ID.
    fn spawn_pane(&mut self, size: GridSize, cwd: Option<std::path::PathBuf>) -> Option<Pane> {
        let id = self.next_id;
        match Session::new(id, self.shell.clone(), cwd, size, cell_pixels(self.metrics), self.tx.clone()) {
            Ok(session) => {
                self.next_id += 1;
                Some(Pane::new(id, session))
            }
            Err(err) => {
                eprintln!("Neue Shell konnte nicht gestartet werden: {err}");
                None
            }
        }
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
        let Some(pane) = self.spawn_pane(size, cwd) else {
            return;
        };
        let tab = self.tab_mut();
        let focus = tab.focus;
        if let Some((handle, _)) = tab.panes.split(axis, focus, pane) {
            self.set_focus(handle);
        }
    }

    /// Schließt ein Pane im sichtbaren Tab; das letzte Pane schließt den Tab.
    fn close_pane(&mut self, handle: pane_grid::Pane) -> Task<Message> {
        self.close_pane_at(self.active, handle)
    }

    /// Schließt ein Pane in einem beliebigen Tab. Das letzte Pane schließt den Tab,
    /// der letzte Tab das Fenster.
    fn close_pane_at(&mut self, index: usize, handle: pane_grid::Pane) -> Task<Message> {
        let tab = &mut self.tabs[index];
        if tab.panes.len() <= 1 {
            return self.close_tab(index);
        }
        if let Some((_closed, sibling)) = tab.panes.close(handle) {
            if handle == tab.focus {
                tab.focus = sibling;
                if let Some(pane) = tab.panes.get(sibling) {
                    pane.cache.clear();
                }
            }
        }
        Task::none()
    }

    /// Öffnet einen Tab mit einer Shell im Arbeitsverzeichnis des aktiven Panes.
    fn new_tab(&mut self) {
        let focused = self.focused();
        let current = focused.session.window_size();
        let size = GridSize {
            columns: usize::from(current.num_cols).max(MIN_COLUMNS),
            lines: usize::from(current.num_lines).max(MIN_LINES),
        };
        let cwd = focused.session.working_directory();
        let Some(pane) = self.spawn_pane(size, cwd) else {
            return;
        };
        let (panes, focus) = pane_grid::State::new(pane);
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(Tab { id, panes, focus });
        self.select_tab(self.tabs.len() - 1);
    }

    fn select_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = index;
        // Die Zeichenflächen des Tabs werden neu aufgebaut.
        for (_, pane) in self.tabs[index].panes.iter() {
            pane.cache.clear();
        }
    }

    /// Wechselt zyklisch um `delta` Tabs.
    fn step_tab(&mut self, delta: isize) {
        let count = self.tabs.len() as isize;
        self.select_tab((self.active as isize + delta).rem_euclid(count) as usize);
    }

    /// Verschiebt den Tab von `from` nach `to`; der aktive Tab bleibt derselbe.
    fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let active_id = self.tab().id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.tab_index(active_id).unwrap_or(0);
    }

    /// Verschiebt den aktiven Tab um `delta` Plätze (ohne Umbruch am Rand).
    fn move_active_tab(&mut self, delta: isize) {
        if let Some(target) = self.active.checked_add_signed(delta) {
            self.move_tab(self.active, target);
        }
    }

    /// Schließt einen Tab samt seiner Shells; der letzte Tab schließt das Fenster.
    fn close_tab(&mut self, index: usize) -> Task<Message> {
        if self.tabs.len() <= 1 {
            return iced::exit();
        }
        let closed = self.tabs.remove(index);
        if self.hovered_tab == Some(closed.id) {
            self.hovered_tab = None;
        }
        if self.dragging_tab == Some(closed.id) {
            self.dragging_tab = None;
        }
        if index < self.active {
            self.active -= 1;
        } else {
            self.active = self.active.min(self.tabs.len() - 1);
            self.select_tab(self.active);
        }
        Task::none()
    }

    /// Titel eines Tabs: Titel des aktiven Panes, sonst `None`.
    fn tab_title(tab: &Tab) -> Option<&str> {
        let title = tab.panes.get(tab.focus).map(|pane| pane.title.as_str())?;
        (!title.is_empty()).then_some(title)
    }

    /// Fensterkommandos gehen an das (einzige) Fenster der Anwendung.
    fn window_task(task: impl Fn(iced::window::Id) -> Task<Message> + Send + 'static) -> Task<Message> {
        iced::window::oldest().and_then(task)
    }

    fn update_title(&mut self, event: titlebar::Event) -> Task<Message> {
        use titlebar::Event as Bar;
        match event {
            Bar::SelectTab(id) => {
                if let Some(index) = self.tab_index(id) {
                    self.select_tab(index);
                    self.dragging_tab = Some(id);
                }
            }
            Bar::CloseTab(id) => {
                if let Some(index) = self.tab_index(id) {
                    return self.close_tab(index);
                }
            }
            Bar::HoverTab(hovered) => {
                self.hovered_tab = hovered;
                // Beim Ziehen springt der Tab an die Stelle, über die er gezogen wird.
                if let (Some(dragged), Some(over)) = (self.dragging_tab, hovered) {
                    if let (Some(from), Some(to)) = (self.tab_index(dragged), self.tab_index(over)) {
                        self.move_tab(from, to);
                    }
                }
            }
            Bar::NewTab => self.new_tab(),
            Bar::BarPress => {
                let now = Instant::now();
                let double = self.last_bar_press.is_some_and(|last| now.duration_since(last) < DOUBLE_CLICK_INTERVAL);
                self.last_bar_press = (!double).then_some(now);
                return Self::window_task(move |id| {
                    if double { iced::window::toggle_maximize(id) } else { iced::window::drag(id) }
                });
            }
            Bar::Minimize => return Self::window_task(|id| iced::window::minimize(id, true)),
            Bar::ToggleMaximize => return Self::window_task(iced::window::toggle_maximize),
            Bar::CloseWindow => return iced::exit(),
            Bar::Resize(direction) => return Self::window_task(move |id| iced::window::drag_resize(id, direction)),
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
                // Ereignisse erreichen Panes in allen Tabs, auch in unsichtbaren.
                let Some((index, handle)) = self.locate(id) else {
                    return Task::none();
                };
                if matches!(event, TermEvent::Exit) {
                    return self.close_pane_at(index, handle);
                }
                let Some(pane) = self.tabs[index].panes.get_mut(handle) else {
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
                // Ein offenes Kontextmenü schließt zuerst (Escape schließt nur das Menü).
                if self.menu.take().is_some() {
                    return Task::none();
                }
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
            Message::GridResized(event) => self.tab_mut().panes.resize(event.split, event.ratio),
            Message::Title(event) => return self.update_title(event),
            Message::TabDragEnd => self.dragging_tab = None,
            Message::WindowResized(size) => {
                self.window_width = size.width;
                return Self::window_task(|id| iced::window::is_maximized(id).map(Message::Maximized));
            }
            Message::Maximized(maximized) => self.maximized = maximized,
            Message::Menu(message) => return self.menu_message(message),
        }
        Task::none()
    }

    /// Kopiert die Auswahl des fokussierten Panes ins Clipboard (ohne Auswahl: nichts).
    fn copy_selection(&self) -> Task<Message> {
        match self.focused().session.selection_text() {
            Some(text) => iced::clipboard::write(text),
            None => Task::none(),
        }
    }

    /// Markiert den gesamten Inhalt des fokussierten Panes samt Scrollback.
    fn select_all(&self) {
        let pane = self.focused();
        pane.session.select_all();
        pane.cache.clear();
    }

    /// Führt die Wahl im Kontextmenü aus und schließt das Menü.
    fn menu_message(&mut self, message: menu::Message) -> Task<Message> {
        self.menu = None;
        let menu::Message::Choose(action) = message else {
            return Task::none();
        };
        match action {
            menu::Action::Copy => return self.copy_selection(),
            menu::Action::Paste => return iced::clipboard::read().map(Message::Paste),
            menu::Action::SelectAll => self.select_all(),
            menu::Action::SplitBelow => self.split_focused(Axis::Horizontal),
            menu::Action::SplitBeside => self.split_focused(Axis::Vertical),
            menu::Action::ClosePane => return self.close_pane(self.tab().focus),
        }
        Task::none()
    }

    fn key_pressed(&mut self, key: &Key, modifiers: Modifiers, text: Option<&str>) -> Task<Message> {
        // Eine Taste schließt das offene Kontextmenü (Escape nur das Menü); reine Umschalttasten nicht.
        let is_modifier = matches!(
            key,
            Key::Named(Named::Shift | Named::Control | Named::Alt | Named::AltGraph | Named::Super)
        );
        if !is_modifier && self.menu.take().is_some() && matches!(key, Key::Named(Named::Escape)) {
            return Task::none();
        }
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
            Some(Shortcut::Copy) => return self.copy_selection(),
            Some(Shortcut::Paste) => return iced::clipboard::read().map(Message::Paste),
            Some(Shortcut::SelectAll) => {
                self.select_all();
                return Task::none();
            }
            Some(Shortcut::SplitBelow) => {
                self.split_focused(Axis::Horizontal);
                return Task::none();
            }
            Some(Shortcut::SplitBeside) => {
                self.split_focused(Axis::Vertical);
                return Task::none();
            }
            Some(Shortcut::Close) => return self.close_pane(self.tab().focus),
            Some(Shortcut::Focus(direction)) => {
                let tab = self.tab();
                if let Some(next) = tab.panes.adjacent(tab.focus, direction) {
                    self.set_focus(next);
                }
                return Task::none();
            }
            Some(Shortcut::NewTab) => {
                self.new_tab();
                return Task::none();
            }
            Some(Shortcut::SwitchTab(delta)) => {
                self.step_tab(delta);
                return Task::none();
            }
            Some(Shortcut::MoveTab(delta)) => {
                self.move_active_tab(delta);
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

    /// Ändert die Schriftgröße des Fensters und passt alle Panes aller Tabs an die neue Zellgröße an.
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
        // Auch unsichtbare Tabs: deren Zeichenflächen melden keine neue Größe.
        for tab in &mut self.tabs {
            for (_, pane) in tab.panes.iter_mut() {
                pane.apply_metrics(old, metrics);
            }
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
        let Some((index, handle)) = self.locate(id) else {
            return Task::none();
        };
        // Alt+C wird vom Eingabefeld zuerst als Zeichen „c“ eingetragen; das gilt nicht als Eingabe.
        let alt_held = self.modifiers.alt();
        let Some(pane) = self.tabs[index].panes.get_mut(handle) else {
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
        let Some((index, handle)) = self.locate(id) else {
            return Task::none();
        };
        // Ein Klick, Mittelklick oder Rechtsklick in ein Pane gibt ihm den Fokus.
        if index == self.active
            && matches!(
                event,
                ViewEvent::Select(Selecting::Start { .. })
                    | ViewEvent::PastePrimary
                    | ViewEvent::ContextMenu { .. }
                    | ViewEvent::OpenLink(_)
            )
        {
            self.set_focus(handle);
        }
        let metrics = self.metrics;
        let Some(pane) = self.tabs[index].panes.get_mut(handle) else {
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
            ViewEvent::ContextMenu { position } => {
                let can_copy = pane.session.selection_text().is_some();
                self.menu = Some(menu::State { position, can_copy });
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let tab = self.tab();
        let single = tab.panes.len() == 1;
        let grid = PaneGrid::new(&tab.panes, |handle, pane, _maximized| {
            let focused = handle == tab.focus;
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
            hovered_split: pane_grid::Line { color: to_iced(colors::ACCENT), width: PANE_SPACING },
            picked_split: pane_grid::Line { color: to_iced(colors::ACCENT_LIGHT), width: PANE_SPACING },
        });
        // Der Schlüssel (Tab-ID) gibt jedem Tab eigenen Widget-Zustand; so meldet die
        // Zeichenfläche nach einem Wechsel ihre Größe neu und die Shell wird angepasst.
        let grid = keyed::Column::with_children([(tab.id, Element::from(grid))]).width(Length::Fill).height(Length::Fill);
        let body: Element<'_, Message> = match self.update_banner() {
            Some(banner) => column![banner, grid].into(),
            None => grid.into(),
        };
        let labels: Vec<TabLabel> = self
            .tabs
            .iter()
            .map(|tab| TabLabel { id: tab.id, title: Self::tab_title(tab).unwrap_or(&fallback_title()).to_owned() })
            .collect();
        let bar = titlebar::view(&Bar {
            tabs: &labels,
            active: tab.id,
            hovered: self.hovered_tab,
            dragging: self.dragging_tab,
            window_width: self.window_width,
            maximized: self.maximized,
        }, &self.logo)
        .map(Message::Title);
        let edges = titlebar::resize_edges(!self.maximized).map(Message::Title);
        let mut layers: Vec<Element<'_, Message>> = vec![column![bar, body].into(), edges];
        // Das Kontextmenü liegt über der ganzen Fensteransicht (Mausposition = Fensterkoordinaten).
        if let Some(state) = self.menu {
            layers.push(menu::overlay(state).map(Message::Menu));
        }
        stack(layers).into()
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
                    background: Some(iced::Background::Color(to_iced(colors::BANNER))),
                    text_color: Some(to_iced(colors::FOREGROUND)),
                    border: Border { color: to_iced(colors::ACCENT), width: 1.0, radius: 0.0.into() },
                    ..container::Style::default()
                })
                .into(),
        )
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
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
            iced::window::resize_events().map(|(_, size)| Message::WindowResized(size)),
        ];
        // Das Loslassen kann überall im Fenster geschehen, nicht nur über dem Tab.
        if self.dragging_tab.is_some() {
            subscriptions.push(iced::event::listen_with(|event, _status, _window| {
                matches!(event, iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)))
                    .then_some(Message::TabDragEnd)
            }));
        }
        Subscription::batch(subscriptions)
    }

    /// Fenstertitel: Titel des aktiven Tabs (Titel der Shell im fokussierten Pane).
    fn title(&self) -> String {
        Self::tab_title(self.tab()).unwrap_or(APP_TITLE).to_owned()
    }

    fn theme(&self) -> Theme {
        Theme::custom(
            "Patina",
            iced::theme::Palette {
                background: to_iced(colors::BACKGROUND),
                text: to_iced(colors::FOREGROUND),
                primary: to_iced(colors::ACCENT),
                success: to_iced(colors::ACCENT_LIGHT),
                warning: to_iced(colors::COPPER),
                danger: to_iced(colors::DANGER),
            },
        )
    }
}

impl Pane {
    fn new(id: PaneId, session: Session) -> Self {
        Self { id, session, cache: Cache::new(), title: String::new(), area: Size::ZERO, search: None }
    }

    /// Passt das Raster an eine geänderte Zellgröße (Zoom) an und meldet es der Shell.
    /// Ohne bekannte Fläche (nie sichtbar gewesen) dient die bisherige Rastergröße als Fläche.
    fn apply_metrics(&mut self, old: CellMetrics, new: CellMetrics) {
        let current = self.session.window_size();
        let area = if self.area.width >= 1.0 && self.area.height >= 1.0 {
            self.area
        } else {
            Size::new(f32::from(current.num_cols) * old.width, f32::from(current.num_lines) * old.height)
        };
        self.session.resize(grid_size(area, new), cell_pixels(new));
        self.cache.clear();
    }
}

/// Rahmenfarbe eines Panes: Grünspan bei Fokus, sonst dezent.
fn pane_border(focused: bool) -> Color {
    to_iced(if focused { colors::ACCENT } else { colors::BORDER_INACTIVE })
}

/// Tab-Titel, solange die Shell keinen gesetzt hat: Name der Shell aus `$SHELL`.
fn fallback_title() -> String {
    std::env::var("SHELL")
        .ok()
        .and_then(|path| path.rsplit('/').next().map(str::to_owned))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| APP_TITLE.to_owned())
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
        let first = app.tab().focus;
        type_text(&mut app, "echo erstes");
        enter(&mut app);
        assert!(wait_for(&app, "erstes"));

        // Strg+Umschalt+O: darunter teilen, Fokus wandert ins neue Pane.
        chord(&mut app, "O");
        assert_eq!(app.tab().panes.len(), 2);
        let second = app.tab().focus;
        assert_ne!(first, second);
        type_text(&mut app, "echo zweites");
        enter(&mut app);
        assert!(wait_for(&app, "zweites"));
        assert!(!screen(&app).contains("erstes"), "neues Pane hat eigenen Bildschirm");

        // Alt+Pfeil hoch/runter wechselt den Fokus; in Richtung Rand passiert nichts.
        alt_arrow(&mut app, Named::ArrowUp);
        assert_eq!(app.tab().focus, first);
        alt_arrow(&mut app, Named::ArrowUp);
        assert_eq!(app.tab().focus, first);
        alt_arrow(&mut app, Named::ArrowLeft);
        assert_eq!(app.tab().focus, first);
        alt_arrow(&mut app, Named::ArrowDown);
        assert_eq!(app.tab().focus, second);

        // Strg+Umschalt+E teilt daneben; links/rechts wechseln den Fokus.
        chord(&mut app, "E");
        assert_eq!(app.tab().panes.len(), 3);
        let third = app.tab().focus;
        alt_arrow(&mut app, Named::ArrowLeft);
        assert_eq!(app.tab().focus, second);
        alt_arrow(&mut app, Named::ArrowRight);
        assert_eq!(app.tab().focus, third);

        // Strg+Umschalt+W schließt das fokussierte Pane, der Fokus geht an den Nachbarn.
        chord(&mut app, "W");
        assert_eq!(app.tab().panes.len(), 2);
        assert_eq!(app.tab().focus, second);
    }

    #[test]
    fn exit_in_the_shell_closes_only_that_pane() {
        let mut app = app();
        chord(&mut app, "E");
        assert_eq!(app.tab().panes.len(), 2);
        let closed = app.focused().id;
        let _ = app.update(Message::Term(closed, TermEvent::Exit));
        assert_eq!(app.tab().panes.len(), 1);
        assert_ne!(app.focused().id, closed);
        // Ein weiteres Ereignis des schon geschlossenen Panes wird ignoriert.
        let _ = app.update(Message::Term(closed, TermEvent::Exit));
        assert_eq!(app.tab().panes.len(), 1);
    }

    #[test]
    fn click_focuses_a_pane() {
        let mut app = app();
        let first = app.tab().focus;
        let first_id = app.focused().id;
        chord(&mut app, "E");
        assert_ne!(app.tab().focus, first);
        let point = Point::new(Line(0), Column(0));
        let _ = app.update(Message::View(
            first_id,
            ViewEvent::Select(Selecting::Start { kind: SelectionType::Simple, point, side: Side::Left }),
        ));
        assert_eq!(app.tab().focus, first);
    }

    fn named_key(app: &mut App, named: Named, modifiers: Modifiers) {
        let _ = app.update(press(Key::Named(named), modifiers, None));
    }

    fn tab_ids(app: &App) -> Vec<TabId> {
        app.tabs.iter().map(|tab| tab.id).collect()
    }

    fn set_title(app: &mut App, pane: PaneId, title: &str) {
        let _ = app.update(Message::Term(pane, TermEvent::Title(title.to_owned())));
    }

    #[test]
    fn new_tab_opens_in_the_working_directory_of_the_active_pane() {
        let mut app = app();
        type_text(&mut app, "cd /usr");
        enter(&mut app);
        let end = Instant::now() + Duration::from_secs(5);
        while app.focused().session.working_directory() != Some("/usr".into()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        chord(&mut app, "T");
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active, 1);
        assert_ne!(app.tabs[0].id, app.tabs[1].id);
        let end = Instant::now() + Duration::from_secs(5);
        while app.focused().session.working_directory() != Some("/usr".into()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(app.focused().session.working_directory(), Some("/usr".into()));
        // Pane-IDs sind über Tabs hinweg eindeutig.
        assert_ne!(app.tabs[0].panes.iter().next().unwrap().1.id, app.focused().id);
    }

    #[test]
    fn ctrl_page_keys_switch_tabs_cyclically_and_stay_away_from_the_shell() {
        assert!(matches!(shortcut(&Key::Named(Named::PageUp), Modifiers::CTRL), Some(Shortcut::SwitchTab(-1))));
        assert!(matches!(shortcut(&Key::Named(Named::PageDown), Modifiers::CTRL), Some(Shortcut::SwitchTab(1))));
        assert!(shortcut(&Key::Named(Named::PageUp), Modifiers::empty()).is_none());

        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        assert_eq!(app.active, 2);
        named_key(&mut app, Named::PageDown, Modifiers::CTRL);
        assert_eq!(app.active, 0, "nach dem letzten Tab folgt der erste");
        named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        assert_eq!(app.active, 2, "vor dem ersten Tab liegt der letzte");
        named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        assert_eq!(app.active, 1);

        // Es wurde nichts an die Shell geschickt: eine Marke ist die erste Ausgabe.
        type_text(&mut app, "echo marke-$((1+1))");
        enter(&mut app);
        assert!(wait_for(&app, "marke-2"), "{}", screen(&app));
        assert!(!screen(&app).contains("[5~") && !screen(&app).contains("[6~"), "{}", screen(&app));
    }

    #[test]
    fn ctrl_shift_page_keys_move_the_active_tab() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        let moved = app.tab().id;
        assert_eq!(moved, ids[2]);

        let both = Modifiers::CTRL | Modifiers::SHIFT;
        named_key(&mut app, Named::PageUp, both);
        assert_eq!(tab_ids(&app), vec![ids[0], ids[2], ids[1]]);
        assert_eq!(app.tab().id, moved, "der verschobene Tab bleibt aktiv");
        named_key(&mut app, Named::PageUp, both);
        named_key(&mut app, Named::PageUp, both);
        assert_eq!(tab_ids(&app), vec![ids[2], ids[0], ids[1]], "am Rand kein Umbruch");
        assert_eq!(app.active, 0);
        named_key(&mut app, Named::PageDown, both);
        assert_eq!(tab_ids(&app), vec![ids[0], ids[2], ids[1]]);
        assert_eq!(app.active, 1);
    }

    #[test]
    fn tabs_can_be_reordered_with_the_mouse() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);

        // Tab 0 packen und über Tab 2 ziehen: er wandert an dessen Stelle.
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(ids[0])));
        assert_eq!(app.active, 0);
        let _ = app.update(Message::Title(titlebar::Event::HoverTab(Some(ids[1]))));
        assert_eq!(tab_ids(&app), vec![ids[1], ids[0], ids[2]]);
        let _ = app.update(Message::Title(titlebar::Event::HoverTab(Some(ids[2]))));
        assert_eq!(tab_ids(&app), vec![ids[1], ids[2], ids[0]]);
        assert_eq!(app.tab().id, ids[0]);

        // Nach dem Loslassen bewirkt der Zeiger über anderen Tabs nichts mehr.
        let _ = app.update(Message::TabDragEnd);
        let _ = app.update(Message::Title(titlebar::Event::HoverTab(Some(ids[1]))));
        assert_eq!(tab_ids(&app), vec![ids[1], ids[2], ids[0]]);
    }

    #[test]
    fn closing_tabs_keeps_a_sensible_active_tab() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);

        // Mittelklick bzw. „×“ auf einen Tab vor dem aktiven: aktiver Tab bleibt derselbe.
        let _ = app.update(Message::Title(titlebar::Event::CloseTab(ids[0])));
        assert_eq!(tab_ids(&app), vec![ids[1], ids[2]]);
        assert_eq!(app.tab().id, ids[2]);

        // Der aktive Tab ganz rechts schließt: der Nachbar links wird aktiv.
        let _ = app.update(Message::Title(titlebar::Event::CloseTab(ids[2])));
        assert_eq!(tab_ids(&app), vec![ids[1]]);
        assert_eq!(app.active, 0);

        // Ein unbekannter Tab ist egal; der letzte Tab bleibt bis zum Beenden bestehen.
        let _ = app.update(Message::Title(titlebar::Event::CloseTab(999)));
        assert_eq!(app.tabs.len(), 1);
    }

    #[test]
    fn closing_the_last_pane_closes_the_tab() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "E");
        assert_eq!(app.tab().panes.len(), 2);
        // Strg+Umschalt+W: erst das Pane, dann (letztes Pane) der Tab.
        chord(&mut app, "W");
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tab().panes.len(), 1);
        chord(&mut app, "W");
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.active, 0);
    }

    #[test]
    fn exit_in_an_inactive_tab_closes_its_pane_or_tab() {
        let mut app = app();
        let first_tab = app.tab().id;
        chord(&mut app, "E");
        let split_ids: Vec<PaneId> = app.tabs[0].panes.iter().map(|(_, p)| p.id).collect();
        chord(&mut app, "T");
        assert_eq!(app.active, 1);

        // Ein Pane des ersten (unsichtbaren) Tabs endet: nur dieses Pane verschwindet.
        let _ = app.update(Message::Term(split_ids[0], TermEvent::Exit));
        assert_eq!(app.tabs[0].panes.len(), 1);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tab().panes.len(), 1);

        // Das letzte Pane des unsichtbaren Tabs endet: der Tab verschwindet, der aktive bleibt.
        let active_pane = app.focused().id;
        let _ = app.update(Message::Term(split_ids[1], TermEvent::Exit));
        assert_eq!(app.tabs.len(), 1);
        assert_ne!(app.tab().id, first_tab);
        assert_eq!(app.focused().id, active_pane);
        assert_eq!(app.active, 0);
    }

    #[test]
    fn tab_title_follows_the_focused_pane_of_that_tab() {
        let mut app = app();
        let first_pane = app.focused().id;
        chord(&mut app, "T");
        let second_pane = app.focused().id;
        assert_eq!(App::tab_title(&app.tabs[1]), None);
        assert_eq!(app.title(), APP_TITLE);

        // Der Titel eines Panes im unsichtbaren Tab erreicht diesen Tab, nicht den Fenstertitel.
        set_title(&mut app, first_pane, "erster");
        assert_eq!(App::tab_title(&app.tabs[0]), Some("erster"));
        assert_eq!(app.title(), APP_TITLE);
        set_title(&mut app, second_pane, "zweiter\x1b[31m");
        assert_eq!(app.title(), "zweiter[31m");

        // Nach einem Wechsel gilt der Titel des neuen Tabs für das Fenster.
        named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        assert_eq!(app.title(), "erster");

        // Im geteilten Tab zählt das fokussierte Pane.
        chord(&mut app, "E");
        let inner = app.focused().id;
        assert_ne!(inner, first_pane);
        assert_eq!(app.title(), APP_TITLE);
        set_title(&mut app, inner, "innen");
        assert_eq!(app.title(), "innen");
        let _ = app.update(Message::Term(inner, TermEvent::ResetTitle));
        assert_eq!(App::tab_title(app.tab()), None);
    }

    #[test]
    fn view_events_reach_panes_of_inactive_tabs() {
        let mut app = app();
        let first_pane = app.focused().id;
        chord(&mut app, "T");
        let before = app.tab().id;
        let point = Point::new(Line(0), Column(0));
        let _ = app.update(Message::View(
            first_pane,
            ViewEvent::Select(Selecting::Start { kind: SelectionType::Simple, point, side: Side::Left }),
        ));
        // Ein Klick aus einem unsichtbaren Tab wechselt weder Tab noch Fokus.
        assert_eq!(app.tab().id, before);
    }

    #[test]
    fn context_menu_opens_focuses_and_dispatches() {
        let mut app = app();
        let first = app.tab().focus;
        let first_id = app.focused().id;
        chord(&mut app, "E");
        assert_ne!(app.tab().focus, first);

        // Rechtsklick fokussiert das Pane darunter und öffnet das Menü; ohne Auswahl ist Kopieren aus.
        let position = iced::Point::new(10.0, 20.0);
        let _ = app.update(Message::View(first_id, ViewEvent::ContextMenu { position }));
        assert_eq!(app.tab().focus, first);
        assert_eq!(app.menu, Some(menu::State { position, can_copy: false }));

        // „Alles markieren“ schließt das Menü und markiert; danach ist Kopieren verfügbar.
        let _ = app.update(Message::Menu(menu::Message::Choose(menu::Action::SelectAll)));
        assert!(app.menu.is_none());
        assert!(app.focused().session.selection_text().is_some());
        let _ = app.update(Message::View(first_id, ViewEvent::ContextMenu { position }));
        assert_eq!(app.menu.map(|m| m.can_copy), Some(true));

        // Escape schließt nur das Menü; Klick daneben ebenso.
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.menu.is_none());
        let _ = app.update(Message::View(first_id, ViewEvent::ContextMenu { position }));
        let _ = app.update(Message::Menu(menu::Message::Close));
        assert!(app.menu.is_none());

        // Teilen und Schließen laufen über dieselben Aktionen wie die Tastenkürzel.
        let _ = app.update(Message::Menu(menu::Message::Choose(menu::Action::SplitBelow)));
        assert_eq!(app.tab().panes.len(), 3);
        let _ = app.update(Message::Menu(menu::Message::Choose(menu::Action::ClosePane)));
        assert_eq!(app.tab().panes.len(), 2);
    }

    #[test]
    fn select_all_shortcut_marks_everything() {
        let mut app = app();
        type_text(&mut app, "echo alles-da");
        enter(&mut app);
        assert!(wait_for(&app, "alles-da"));
        chord(&mut app, "A");
        let text = app.focused().session.selection_text().expect("Auswahl");
        assert!(text.contains("alles-da"), "{text:?}");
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
        let id = app.focused().id;
        let _ = app.update(Message::View(id, ViewEvent::Resized(Size::new(800.0, 400.0))));
        let before = app.focused().session.window_size();
        for _ in 0..3 {
            ctrl(&mut app, "+", false);
        }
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
    fn zoom_reaches_panes_of_all_tabs() {
        let mut app = app();
        let first = app.focused().id;
        let _ = app.update(Message::View(first, ViewEvent::Resized(Size::new(800.0, 400.0))));
        chord(&mut app, "T");
        let second = app.focused().id;
        let _ = app.update(Message::View(second, ViewEvent::Resized(Size::new(800.0, 400.0))));
        chord(&mut app, "E");
        assert_eq!(app.tabs.len(), 2);
        // Zurück zum ersten Tab; der zweite ist nun unsichtbar und meldet nichts mehr.
        let _ = app.update(press(Key::Named(Named::PageUp), Modifiers::CTRL, None));
        assert_eq!(app.active, 0);

        for _ in 0..4 {
            ctrl(&mut app, "+", false);
        }
        let expected = grid_size(Size::new(800.0, 400.0), app.metrics);
        let hidden = &app.tabs[1];
        for (_, pane) in hidden.panes.iter() {
            let size = pane.session.window_size();
            assert_eq!(f32::from(size.cell_width), app.metrics.width.trunc());
            assert_eq!(usize::from(size.cell_height), app.metrics.height as usize);
            if pane.id == second {
                assert_eq!((usize::from(size.num_cols), usize::from(size.num_lines)), (expected.columns, expected.lines));
            }
        }
        let visible = app.focused().session.window_size();
        assert_eq!(usize::from(visible.num_cols), expected.columns);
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
    fn search_works_together_with_menu_and_tab_shortcuts() {
        let mut app = app();
        chord(&mut app, "F");
        let id = app.focused().id;
        assert!(app.focused().search.is_some());

        // Escape schließt zuerst das Kontextmenü, erst das zweite die Suchleiste.
        let _ = app.update(Message::View(id, ViewEvent::ContextMenu { position: iced::Point::new(10.0, 10.0) }));
        assert!(app.menu.is_some());
        let _ = app.update(Message::SearchKey(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            physical_key: iced::keyboard::key::Physical::Unidentified(iced::keyboard::key::NativeCode::Unidentified),
            location: iced::keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        }));
        assert!(app.menu.is_none());
        assert!(app.focused().search.is_some());

        // Tab-Kürzel funktionieren trotz offener Suche; der neue Tab hat keine Suchleiste.
        chord(&mut app, "T");
        assert_eq!(app.tabs.len(), 2);
        assert!(app.focused().search.is_none());
        let _ = app.update(press(Key::Named(Named::PageUp), Modifiers::CTRL, None));
        assert!(app.focused().search.is_some());
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.focused().search.is_none());
    }
}
