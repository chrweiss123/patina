// SPDX-License-Identifier: GPL-3.0-or-later
//! Context menu (right click) in the terminal pane: entries, state, positioning
//! at the window edge and rendering as an overlay above the main view.

use alacritty_terminal::term::TermMode;
use crate::i18n::tr;
use crate::icons::{self, Glyph};
use crate::keymap::{Action, Keymap};
use crate::overlay::{self, CardKind};
use crate::session::PaneId;
use crate::theme::{self, dim};
use iced::widget::{button, column, container, mouse_area, opaque, responsive, row, text};
use iced::{Element, Length, Padding, Point, Size};

/// Width of the menu.
fn menu_width() -> f32 {
    dim::menu_width()
}
/// Height of an entry row.
fn item_height() -> f32 {
    dim::menu_row_height()
}
/// A separator: 1 px line with 4 px above and below.
fn separator_height() -> f32 {
    2.0 * dim::space_xs() + dim::border_width()
}
/// Inner padding of the menu card.
fn menu_padding() -> f32 {
    dim::space_s()
}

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
    if extras.is_empty() { 0.0 } else { separator_height() + extras.len() as f32 * item_height() }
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
            Item::Entry(_) => item_height(),
            Item::Separator => separator_height(),
        })
        .sum();
    Size::new(menu_width(), content + 2.0 * menu_padding())
}

/// Top-left corner of the menu: at the mouse position, but shifted so it lies
/// fully inside the window (if the window is too small: 0 at the edge).
pub fn place(position: Point, menu: Size, window: Size) -> Point {
    let x = position.x.min(window.width - menu.width).max(0.0);
    let y = position.y.min(window.height - menu.height).max(0.0);
    Point::new(x, y)
}

/// The menu as an overlay over the whole window; a click outside closes it.
/// `anim` is the appearance progress of the card (0..1).
pub fn overlay<'a>(state: State, keymap: &Keymap, anim: f32) -> Element<'a, Message> {
    let items = items(state.can_copy, keymap);
    let extras = extras(&state);
    responsive(move |window| {
        let mut size = menu_size(&items);
        size.height += extras_height(&extras);
        let origin = place(state.position, size, window);
        let positioned = container(opaque(menu_widget(&items, &extras, anim)))
            .padding(Padding { top: origin.y, left: origin.x, right: 0.0, bottom: 0.0 })
            .width(Length::Fill)
            .height(Length::Fill);
        mouse_area(positioned).on_press(Message::Close).on_right_press(Message::Close).into()
    })
    .into()
}

fn menu_widget<'a>(items: &[Item], extras: &[Extra], anim: f32) -> Element<'a, Message> {
    let separator = || -> Element<'a, Message> {
        container(overlay::divider()).padding([dim::space_xs(), dim::space_s()]).height(Length::Fixed(separator_height())).into()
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
    overlay::card(column(rows).spacing(0), CardKind::Menu, anim)
        .padding(menu_padding())
        .width(Length::Fixed(size.width))
        .height(Length::Fixed(size.height))
        .into()
}

/// The icon of an entry.
fn glyph(action: Action) -> Glyph {
    match action {
        Action::Copy => Glyph::Copy,
        Action::Paste => Glyph::Paste,
        Action::SelectAll => Glyph::SelectAll,
        Action::Search => Glyph::Search,
        Action::SplitBeside => Glyph::SplitBeside,
        Action::SplitBelow => Glyph::SplitBelow,
        Action::RenamePane => Glyph::Pencil,
        Action::ClosePane => Glyph::Close,
        Action::OpenHostList => Glyph::List,
        Action::OpenSettings => Glyph::Gear,
        _ => Glyph::Broadcast,
    }
}

/// One row: icon, label, the shortcut at the right in the weak colour. "Close pane"
/// is drawn in the warning colour; a disabled entry is muted and inert.
fn row_widget<'a>(glyph: Glyph, label: &'static str, shortcut: &str, enabled: bool, danger: bool, on_press: Option<Message>) -> Element<'a, Message> {
    let t = theme::tokens();
    let (text_color, icon_color, shortcut_color) = match (enabled, danger) {
        (false, _) => (t.text_weak, t.text_weak, t.text_weak),
        (true, true) => (t.live_text, t.live_text, t.text_weak),
        (true, false) => (t.text, t.text_tertiary, t.text_weak),
    };
    let mut content = row![
        icons::icon(glyph, icon_color, dim::scaled(15.0)),
        text(tr(label)).size(dim::font_ui()).color(text_color).width(Length::Fill),
    ]
    .spacing(dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    if !shortcut.is_empty() {
        content = content.push(text(shortcut.to_owned()).size(dim::font_caption()).color(shortcut_color));
    }
    // Without `on_press` the button is disabled and does not react to the mouse.
    button(container(content).center_y(Length::Fill))
        .on_press_maybe(on_press)
        .width(Length::Fill)
        .height(Length::Fixed(item_height()))
        .padding([0.0, dim::scaled(10.0)])
        .style(overlay::row_style(false, dim::radius_button()))
        .into()
}

fn entry_widget<'a>(entry: Entry) -> Element<'a, Message> {
    let danger = entry.action == Action::ClosePane;
    let on_press = entry.enabled.then_some(Message::Choose(entry.action));
    row_widget(glyph(entry.action), entry.label, &entry.shortcut, entry.enabled, danger, on_press)
}

fn extra_widget<'a>(extra: &Extra) -> Element<'a, Message> {
    row_widget(Glyph::Broadcast, extra.label, "", true, false, Some(extra.message))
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
        assert_eq!(size.width, menu_width());
        assert_eq!(size.height, 10.0 * item_height() + 3.0 * separator_height() + 2.0 * menu_padding());
    }

    #[test]
    fn broadcast_entry_follows_the_pane_state() {
        let state = |broadcast| State { position: Point::ORIGIN, can_copy: false, broadcast };
        assert!(extras(&state(None)).is_empty());
        let exclude = extras(&state(Some((7, false))));
        assert_eq!(exclude, [Extra { label: "Exclude from broadcast", message: Message::ToggleBroadcastPane(7) }]);
        let include = extras(&state(Some((7, true))));
        assert_eq!(include[0].label, "Include in broadcast");
        assert_eq!(extras_height(&include), separator_height() + item_height());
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
