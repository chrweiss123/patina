// SPDX-License-Identifier: GPL-3.0-or-later
//! Context menu (right click) in the terminal pane: entries, state, positioning
//! at the window edge and rendering as an overlay above the main view.

use alacritty_terminal::term::TermMode;
use crate::colors::{self, to_iced};
use crate::i18n::tr;
use crate::keymap::{Action, Keymap};
use crate::session::PaneId;
use iced::widget::{button, column, container, mouse_area, opaque, responsive, row, space, text};
use iced::{Background, Border, Color, Element, Length, Padding, Point, Size};

// Colors from the Patina scheme (colors.rs).
fn menu_background() -> Color {
    to_iced(colors::palette().surface)
}
fn menu_border() -> Color {
    to_iced(colors::palette().border_inactive)
}
fn menu_hover() -> Color {
    to_iced(colors::palette().surface_hover)
}
fn menu_text() -> Color {
    to_iced(colors::palette().foreground)
}
fn menu_text_muted() -> Color {
    to_iced(colors::palette().text_muted)
}
/// Disabled entries: more muted than the normal muted text.
fn menu_text_disabled() -> Color {
    to_iced(colors::palette().text_disabled)
}

const MENU_WIDTH: f32 = 280.0;
const ITEM_HEIGHT: f32 = 28.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
/// Inner padding of the menu frame.
const MENU_PADDING: f32 = 4.0;
const TEXT_SIZE: f32 = 14.0;

/// Messages from the menu to the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    /// Click outside the menu.
    Close,
    Choose(Action),
    /// Exclude the pane from broadcast or include it again.
    ToggleBroadcastPane(PaneId),
}

/// A menu entry with a label and the displayed shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub action: Action,
    pub label: &'static str,
    pub shortcut: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Entry(Entry),
    Separator,
}

/// State of the open menu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    /// Mouse position when opened (window coordinates).
    pub position: Point,
    /// "Copy" is only possible with a selection (state when opened).
    pub can_copy: bool,
    /// The clicked pane and whether it is excluded, while its tab broadcasts.
    pub broadcast: Option<(PaneId, bool)>,
}

/// An entry that is not an app action (no shortcut), shown after the regular items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extra {
    pub label: &'static str,
    pub message: Message,
}

/// The extra entries for the menu's state: "Exclude from broadcast" or
/// "Include in broadcast" while the pane's tab broadcasts.
pub fn extras(state: &State) -> Vec<Extra> {
    match state.broadcast {
        Some((pane, excluded)) => vec![Extra {
            label: if excluded { "Include in broadcast" } else { "Exclude from broadcast" },
            message: Message::ToggleBroadcastPane(pane),
        }],
        None => Vec::new(),
    }
}

/// Height of the extra entries including the separator before them.
fn extras_height(extras: &[Extra]) -> f32 {
    if extras.is_empty() { 0.0 } else { SEPARATOR_HEIGHT + extras.len() as f32 * ITEM_HEIGHT }
}

/// The menu entries in display order; the shortcut texts come from the keymap.
pub fn items(can_copy: bool, keymap: &Keymap) -> Vec<Item> {
    let entry = |action: Action, label, enabled| {
        Item::Entry(Entry { action, label, shortcut: keymap.shortcut_label(action), enabled })
    };
    vec![
        entry(Action::Copy, "Copy", can_copy),
        entry(Action::Paste, "Paste", true),
        entry(Action::SelectAll, "Select all", true),
        entry(Action::Search, "Search", true),
        Item::Separator,
        entry(Action::SplitBelow, "Split below", true),
        entry(Action::SplitBeside, "Split beside", true),
        Item::Separator,
        entry(Action::RenamePane, "Rename pane", true),
        entry(Action::ClosePane, "Close pane", true),
        Item::Separator,
        entry(Action::OpenHostList, "Open host list…", true),
        entry(Action::OpenSettings, "Settings", true),
    ]
}

/// Whether a right click opens the menu: programs in mouse mode receive the
/// right click themselves; with Shift held the menu opens anyway.
/// (Patina does not report mouse clicks to programs yet, so nothing happens
/// in mouse mode without Shift for now.)
pub fn opens_on_right_click(mode: TermMode, shift: bool) -> bool {
    shift || !mode.intersects(TermMode::MOUSE_MODE)
}

/// Size of the menu in pixels (fixed width, height from the entries).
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

/// Top-left corner of the menu: at the mouse position, but shifted so it lies
/// fully inside the window (if the window is too small: 0 at the edge).
pub fn place(position: Point, menu: Size, window: Size) -> Point {
    let x = position.x.min(window.width - menu.width).max(0.0);
    let y = position.y.min(window.height - menu.height).max(0.0);
    Point::new(x, y)
}

/// The menu as an overlay over the whole window; a click outside closes it.
pub fn overlay<'a>(state: State, keymap: &Keymap) -> Element<'a, Message> {
    let items = items(state.can_copy, keymap);
    let extras = extras(&state);
    responsive(move |window| {
        let mut size = menu_size(&items);
        size.height += extras_height(&extras);
        let origin = place(state.position, size, window);
        let positioned = container(opaque(menu_widget(&items, &extras)))
            .padding(Padding { top: origin.y, left: origin.x, right: 0.0, bottom: 0.0 })
            .width(Length::Fill)
            .height(Length::Fill);
        mouse_area(positioned).on_press(Message::Close).on_right_press(Message::Close).into()
    })
    .into()
}

fn menu_widget<'a>(items: &[Item], extras: &[Extra]) -> Element<'a, Message> {
    let separator = || -> Element<'a, Message> {
        container(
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
        .into()
    };
    let mut rows: Vec<Element<'a, Message>> = items
        .iter()
        .map(|item| match item {
            Item::Entry(entry) => entry_widget(entry.clone()),
            Item::Separator => separator(),
        })
        .collect();
    if !extras.is_empty() {
        rows.push(separator());
        rows.extend(extras.iter().map(extra_widget));
    }
    let mut size = menu_size(items);
    size.height += extras_height(extras);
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
    let shortcut_color = if entry.enabled { menu_text_muted() } else { menu_text_disabled() };
    let content = row![
        text(tr(entry.label)).size(TEXT_SIZE),
        space::horizontal(),
        text(entry.shortcut.clone()).size(TEXT_SIZE - 1.0).color(shortcut_color),
    ]
    .align_y(iced::Alignment::Center);
    // Without `on_press` the button is disabled and does not react to the mouse.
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

fn extra_widget<'a>(extra: &Extra) -> Element<'a, Message> {
    container(
        button(text(tr(extra.label)).size(TEXT_SIZE))
            .on_press(extra.message)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([0, 10])
            .style(|_theme, status| entry_style(status)),
    )
    .height(Length::Fixed(ITEM_HEIGHT))
    .into()
}

fn entry_style(status: button::Status) -> button::Style {
    let (background, text_color) = match status {
        button::Status::Active => (Color::TRANSPARENT, menu_text()),
        button::Status::Hovered | button::Status::Pressed => (menu_hover(), menu_text()),
        button::Status::Disabled => (Color::TRANSPARENT, menu_text_disabled()),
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
                Item::Entry(e) if e.action == action => Some(e.clone()),
                _ => None,
            })
            .expect("entry exists")
    }

    #[test]
    fn copy_is_enabled_only_with_a_selection() {
        assert!(!entry(&items(false, &Keymap::default()), Action::Copy).enabled);
        assert!(entry(&items(true, &Keymap::default()), Action::Copy).enabled);
        // All other entries are always available.
        for action in [
            Action::Paste,
            Action::SelectAll,
            Action::Search,
            Action::SplitBelow,
            Action::SplitBeside,
            Action::RenamePane,
            Action::ClosePane,
            Action::OpenHostList,
            Action::OpenSettings,
        ] {
            assert!(entry(&items(false, &Keymap::default()), action).enabled);
        }
    }

    #[test]
    fn entries_follow_the_specified_order_with_shortcuts() {
        let shape: Vec<_> = items(true, &Keymap::default())
            .iter()
            .map(|item| match item {
                Item::Entry(e) => format!("{} [{}]", e.label, e.shortcut),
                Item::Separator => "-".to_owned(),
            })
            .collect();
        assert_eq!(
            shape,
            [
                "Copy [Ctrl+Shift+C]",
                "Paste [Ctrl+Shift+V]",
                "Select all [Ctrl+Shift+A]",
                "Search [Ctrl+Shift+F]",
                "-",
                "Split below [Ctrl+Shift+O]",
                "Split beside [Ctrl+Shift+E]",
                "-",
                "Rename pane [Ctrl+Shift+R]",
                "Close pane [Ctrl+Shift+W]",
                "-",
                "Open host list… [Ctrl+Shift+L]",
                "Settings [Ctrl+Comma]",
            ]
        );
    }

    #[test]
    fn shortcut_labels_follow_the_keymap() {
        let mut keymap = Keymap::default();
        keymap.set(Action::Copy, crate::keymap::Chord::parse("ctrl+alt+k").unwrap()).unwrap();
        assert_eq!(entry(&items(true, &keymap), Action::Copy).shortcut, "Ctrl+Alt+K");
        assert_eq!(entry(&items(true, &keymap), Action::Paste).shortcut, "Ctrl+Shift+V");
    }

    #[test]
    fn menu_size_adds_items_separators_and_padding() {
        let size = menu_size(&items(true, &Keymap::default()));
        assert_eq!(size.width, MENU_WIDTH);
        assert_eq!(size.height, 10.0 * ITEM_HEIGHT + 3.0 * SEPARATOR_HEIGHT + 2.0 * MENU_PADDING);
    }

    #[test]
    fn broadcast_entry_follows_the_pane_state() {
        let state = |broadcast| State { position: Point::ORIGIN, can_copy: false, broadcast };
        assert!(extras(&state(None)).is_empty());
        let exclude = extras(&state(Some((7, false))));
        assert_eq!(exclude, [Extra { label: "Exclude from broadcast", message: Message::ToggleBroadcastPane(7) }]);
        let include = extras(&state(Some((7, true))));
        assert_eq!(include[0].label, "Include in broadcast");
        assert_eq!(extras_height(&include), SEPARATOR_HEIGHT + ITEM_HEIGHT);
        assert_eq!(extras_height(&[]), 0.0);
    }

    #[test]
    fn menu_stays_inside_the_window() {
        let menu = Size::new(280.0, 200.0);
        let window = Size::new(960.0, 600.0);
        // Enough room: exactly at the mouse position.
        assert_eq!(place(Point::new(100.0, 50.0), menu, window), Point::new(100.0, 50.0));
        // Too close to the right or bottom: shifted left or up.
        assert_eq!(place(Point::new(900.0, 50.0), menu, window), Point::new(680.0, 50.0));
        assert_eq!(place(Point::new(100.0, 550.0), menu, window), Point::new(100.0, 400.0));
        assert_eq!(place(Point::new(959.0, 599.0), menu, window), Point::new(680.0, 400.0));
        // Window too small: never negative coordinates.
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
        // Other modes (e.g. alternate screen) change nothing.
        assert!(opens_on_right_click(TermMode::ALT_SCREEN | TermMode::SGR_MOUSE, false));
    }
}
