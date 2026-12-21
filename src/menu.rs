// SPDX-License-Identifier: GPL-3.0-or-later
//! Kontextmenü (Rechtsklick) im Terminal-Pane: Einträge, Zustand, Positionierung
//! am Fensterrand und Darstellung als Overlay über der Hauptansicht.

use alacritty_terminal::term::TermMode;
use crate::colors::{self, to_iced};
use iced::widget::{button, column, container, mouse_area, opaque, responsive, row, space, text};
use iced::{Background, Border, Color, Element, Length, Padding, Point, Size};

// Farben aus dem Patina-Schema (colors.rs).
fn menu_background() -> Color {
    to_iced(colors::SURFACE)
}
fn menu_border() -> Color {
    to_iced(colors::BORDER_INACTIVE)
}
fn menu_hover() -> Color {
    to_iced(colors::SURFACE_HOVER)
}
fn menu_text() -> Color {
    to_iced(colors::FOREGROUND)
}
fn menu_text_muted() -> Color {
    to_iced(colors::TEXT_MUTED)
}
/// Ausgegraute Einträge: gedämpfter als der normale gedämpfte Text.
const MENU_TEXT_DISABLED: Color = Color::from_rgb8(0x6b, 0x64, 0x5b);

const MENU_WIDTH: f32 = 280.0;
const ITEM_HEIGHT: f32 = 28.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
/// Innenabstand des Menürahmens.
const MENU_PADDING: f32 = 4.0;
const TEXT_SIZE: f32 = 14.0;

/// Aktionen, die das Menü auslösen kann.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Copy,
    Paste,
    SelectAll,
    SplitBelow,
    SplitBeside,
    ClosePane,
}

/// Meldungen des Menüs an die Anwendung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    /// Klick außerhalb des Menüs.
    Close,
    Choose(Action),
}

/// Ein Menüeintrag mit Beschriftung und angezeigtem Tastenkürzel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub action: Action,
    pub label: &'static str,
    pub shortcut: &'static str,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Entry(Entry),
    Separator,
}

/// Zustand des geöffneten Menüs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    /// Mausposition beim Öffnen (Fensterkoordinaten).
    pub position: Point,
    /// „Kopieren“ ist nur bei vorhandener Auswahl möglich (Stand beim Öffnen).
    pub can_copy: bool,
}

/// Die Einträge des Menüs in Anzeigereihenfolge.
pub fn items(can_copy: bool) -> Vec<Item> {
    let entry = |action, label, shortcut, enabled| Item::Entry(Entry { action, label, shortcut, enabled });
    vec![
        entry(Action::Copy, "Kopieren", "Strg+Umschalt+C", can_copy),
        entry(Action::Paste, "Einfügen", "Strg+Umschalt+V", true),
        entry(Action::SelectAll, "Alles markieren", "Strg+Umschalt+A", true),
        Item::Separator,
        entry(Action::SplitBelow, "Darunter teilen", "Strg+Umschalt+O", true),
        entry(Action::SplitBeside, "Daneben teilen", "Strg+Umschalt+E", true),
        Item::Separator,
        entry(Action::ClosePane, "Pane schließen", "Strg+Umschalt+W", true),
    ]
}

/// Ob ein Rechtsklick das Menü öffnet: Programme mit Mausmodus bekommen den
/// Rechtsklick selbst, mit gehaltener Umschalttaste öffnet das Menü trotzdem.
/// (Patina meldet Mausklicks noch nicht an Programme; im Mausmodus ohne
/// Umschalttaste passiert deshalb vorerst nichts.)
pub fn opens_on_right_click(mode: TermMode, shift: bool) -> bool {
    shift || !mode.intersects(TermMode::MOUSE_MODE)
}

/// Größe des Menüs in Pixeln (feste Breite, Höhe aus den Einträgen).
pub fn menu_size(items: &[Item]) -> Size {
    let content: f32 = items
        .iter()
        .map(|item| match item {
            Item::Entry(_) => ITEM_HEIGHT,
            Item::Separator => SEPARATOR_HEIGHT,
        })
        .sum();
    Size::new(MENU_WIDTH, content + 2.0 * MENU_PADDING)
}

/// Linke obere Ecke des Menüs: an der Mausposition, aber so verschoben,
/// dass es vollständig im Fenster liegt (ist das Fenster zu klein: am Rand 0).
pub fn place(position: Point, menu: Size, window: Size) -> Point {
    let x = position.x.min(window.width - menu.width).max(0.0);
    let y = position.y.min(window.height - menu.height).max(0.0);
    Point::new(x, y)
}

/// Das Menü als Overlay über dem ganzen Fenster; ein Klick daneben schließt es.
pub fn overlay<'a>(state: State) -> Element<'a, Message> {
    responsive(move |window| {
        let items = items(state.can_copy);
        let origin = place(state.position, menu_size(&items), window);
        let positioned = container(opaque(menu_widget(&items)))
            .padding(Padding { top: origin.y, left: origin.x, right: 0.0, bottom: 0.0 })
            .width(Length::Fill)
            .height(Length::Fill);
        mouse_area(positioned).on_press(Message::Close).on_right_press(Message::Close).into()
    })
    .into()
}

fn menu_widget<'a>(items: &[Item]) -> Element<'a, Message> {
    let rows = items.iter().map(|item| match item {
        Item::Entry(entry) => entry_widget(*entry),
        Item::Separator => container(
            container(space::horizontal())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(|_theme| container::Style {
                    background: Some(Background::Color(menu_border())),
                    ..container::Style::default()
                }),
        )
        .padding([4, 6])
        .height(Length::Fixed(SEPARATOR_HEIGHT))
        .into(),
    });
    let size = menu_size(items);
    container(column(rows).spacing(0))
        .padding(MENU_PADDING)
        .width(Length::Fixed(size.width))
        .height(Length::Fixed(size.height))
        .style(|_theme| container::Style {
            background: Some(Background::Color(menu_background())),
            border: Border { color: menu_border(), width: 1.0, radius: 4.0.into() },
            ..container::Style::default()
        })
        .into()
}

fn entry_widget<'a>(entry: Entry) -> Element<'a, Message> {
    let shortcut_color = if entry.enabled { menu_text_muted() } else { MENU_TEXT_DISABLED };
    let content = row![
        text(entry.label).size(TEXT_SIZE),
        space::horizontal(),
        text(entry.shortcut).size(TEXT_SIZE - 1.0).color(shortcut_color),
    ]
    .align_y(iced::Alignment::Center);
    // Ohne `on_press` ist der Knopf deaktiviert und reagiert nicht auf die Maus.
    let on_press = entry.enabled.then_some(Message::Choose(entry.action));
    let slot = container(
        button(content)
            .on_press_maybe(on_press)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([0, 10])
            .style(|_theme, status| entry_style(status)),
    )
    .height(Length::Fixed(ITEM_HEIGHT));
    slot.into()
}

fn entry_style(status: button::Status) -> button::Style {
    let (background, text_color) = match status {
        button::Status::Active => (Color::TRANSPARENT, menu_text()),
        button::Status::Hovered | button::Status::Pressed => (menu_hover(), menu_text()),
        button::Status::Disabled => (Color::TRANSPARENT, MENU_TEXT_DISABLED),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border { radius: 3.0.into(), ..Border::default() },
        ..button::Style::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(items: &[Item], action: Action) -> Entry {
        items
            .iter()
            .find_map(|item| match item {
                Item::Entry(e) if e.action == action => Some(*e),
                _ => None,
            })
            .expect("Eintrag vorhanden")
    }

    #[test]
    fn copy_is_enabled_only_with_a_selection() {
        assert!(!entry(&items(false), Action::Copy).enabled);
        assert!(entry(&items(true), Action::Copy).enabled);
        // Alle anderen Einträge sind immer verfügbar.
        for action in [Action::Paste, Action::SelectAll, Action::SplitBelow, Action::SplitBeside, Action::ClosePane] {
            assert!(entry(&items(false), action).enabled);
        }
    }

    #[test]
    fn entries_follow_the_specified_order_with_shortcuts() {
        let shape: Vec<_> = items(true)
            .iter()
            .map(|item| match item {
                Item::Entry(e) => format!("{} [{}]", e.label, e.shortcut),
                Item::Separator => "-".to_owned(),
            })
            .collect();
        assert_eq!(
            shape,
            [
                "Kopieren [Strg+Umschalt+C]",
                "Einfügen [Strg+Umschalt+V]",
                "Alles markieren [Strg+Umschalt+A]",
                "-",
                "Darunter teilen [Strg+Umschalt+O]",
                "Daneben teilen [Strg+Umschalt+E]",
                "-",
                "Pane schließen [Strg+Umschalt+W]",
            ]
        );
    }

    #[test]
    fn menu_size_adds_items_separators_and_padding() {
        let size = menu_size(&items(true));
        assert_eq!(size.width, MENU_WIDTH);
        assert_eq!(size.height, 6.0 * ITEM_HEIGHT + 2.0 * SEPARATOR_HEIGHT + 2.0 * MENU_PADDING);
    }

    #[test]
    fn menu_stays_inside_the_window() {
        let menu = Size::new(280.0, 200.0);
        let window = Size::new(960.0, 600.0);
        // Genug Platz: genau an der Mausposition.
        assert_eq!(place(Point::new(100.0, 50.0), menu, window), Point::new(100.0, 50.0));
        // Rechts bzw. unten zu knapp: nach links bzw. oben verschoben.
        assert_eq!(place(Point::new(900.0, 50.0), menu, window), Point::new(680.0, 50.0));
        assert_eq!(place(Point::new(100.0, 550.0), menu, window), Point::new(100.0, 400.0));
        assert_eq!(place(Point::new(959.0, 599.0), menu, window), Point::new(680.0, 400.0));
        // Zu kleines Fenster: nie negative Koordinaten.
        assert_eq!(place(Point::new(10.0, 10.0), menu, Size::new(100.0, 100.0)), Point::new(0.0, 0.0));
    }

    #[test]
    fn mouse_mode_needs_shift_to_open_the_menu() {
        let plain = TermMode::empty();
        assert!(opens_on_right_click(plain, false));
        assert!(opens_on_right_click(plain, true));
        for mode in [TermMode::MOUSE_REPORT_CLICK, TermMode::MOUSE_DRAG, TermMode::MOUSE_MOTION] {
            assert!(!opens_on_right_click(mode, false), "{mode:?}");
            assert!(opens_on_right_click(mode, true), "{mode:?}");
        }
        // Andere Modi (z. B. Alternativbildschirm) ändern nichts.
        assert!(opens_on_right_click(TermMode::ALT_SCREEN | TermMode::SGR_MOUSE, false));
    }
}
