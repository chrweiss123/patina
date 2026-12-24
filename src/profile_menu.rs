// SPDX-License-Identifier: GPL-3.0-or-later
//! The small menu at the "+" button: one row per profile (a choice opens a new tab with it),
//! then one row per saved layout (a choice opens its tabs).
//!
//! The menu is a card like the context menu. The keyboard works like there: Up and
//! Down move the highlight (wrapping), Home and End jump, Enter and Space choose, Escape
//! closes. With more than [`MAX_ROWS`] rows the card shows a window of them with a scroll
//! bar at its right edge; the mouse wheel moves the window, the highlight takes it along.
//! The logic is pure (`State`, `key`, `scroll`); `overlay` only draws it.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, mouse_area, opaque, responsive, row, text};
use iced::{Element, Length, Padding, Point, Size};

use crate::icons::{self, Glyph};
use crate::layouts::{self, Layouts};
use crate::overlay::{self, CardKind};
use crate::profiles::{self, Profiles};
use crate::theme::{self, dim};

/// Most rows shown at once; with more rows a window of them is shown.
pub const MAX_ROWS: usize = 12;

/// A row of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The profile's name (the built-in one: [`profiles::BUILTIN_NAME`]) or the layout's.
    pub name: String,
    /// What the row shows as the name.
    pub label: String,
    /// The program the profile starts, briefly (empty: the user's shell); for a layout its
    /// number of tabs.
    pub detail: String,
    /// New tabs use this profile.
    pub is_default: bool,
    /// The row is a saved layout, not a profile.
    pub layout: bool,
}

impl Item {
    /// What choosing the row does.
    fn choice(&self) -> Message {
        if self.layout {
            Message::OpenLayout(self.name.clone())
        } else {
            Message::Choose(self.name.clone())
        }
    }
}

/// What the menu sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A click outside the menu.
    Close,
    /// Open a tab with the profile of this name.
    Choose(String),
    /// Open the saved layout of this name.
    OpenLayout(String),
    /// The mouse wheel over the menu: rows to move the window by (down is positive).
    Scroll(i32),
}

/// The open menu.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// Top-left corner, in window coordinates (moved into the window when drawn).
    pub position: Point,
    pub items: Vec<Item>,
    /// The row the keyboard is on.
    pub highlight: Option<usize>,
    /// The first row shown (see [`visible`]).
    pub first: usize,
}

impl State {
    pub fn new(position: Point, profiles: &Profiles) -> Self {
        Self {
            position,
            items: items(profiles),
            highlight: None,
            first: 0,
        }
    }

    /// The menu with a row per saved layout after the profiles.
    pub fn with_layouts(mut self, layouts: &Layouts) -> Self {
        self.items.extend(
            layouts
                .list
                .iter()
                .take(layouts::MAX_LAYOUTS)
                .map(|layout| Item {
                    name: layout.name.clone(),
                    label: crate::palette_entries::plain(&layout.name),
                    detail: layouts::tabs_text(layout.tabs.len()),
                    is_default: false,
                    layout: true,
                }),
        );
        self
    }
}

/// The program of a profile for the second column: the file name of the shell.
fn summary(shell: &str) -> String {
    let shell = shell.trim();
    std::path::Path::new(shell)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(shell)
        .chars()
        .take(24)
        .collect()
}

/// The rows: the built-in profile first, then the stored ones in their order.
pub fn items(profiles: &Profiles) -> Vec<Item> {
    let default = profiles.default_name();
    let mut items = vec![Item {
        name: profiles::BUILTIN_NAME.to_owned(),
        label: profiles::builtin_label().to_owned(),
        detail: String::new(),
        is_default: default == profiles::BUILTIN_NAME,
        layout: false,
    }];
    items.extend(profiles.list.iter().map(|profile| Item {
        name: profile.name.clone(),
        label: profile.name.clone(),
        detail: summary(&profile.shell),
        is_default: profile.name == default,
        layout: false,
    }));
    items
}

/// What a key does to the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Not a key of the menu: it closes (as for the context menu).
    Other,
    /// Moved the highlight; the menu stays.
    Moved,
    /// Enter or Space on a profile.
    Choose(String),
    /// Enter or Space on a layout.
    OpenLayout(String),
    /// Escape.
    Close,
}

/// Feeds a key to the menu.
pub fn key(state: &mut State, key: &Key, modifiers: Modifiers) -> Step {
    if modifiers.control() || modifiers.alt() || modifiers.logo() {
        return Step::Other;
    }
    let count = state.items.len();
    if count == 0 {
        return if matches!(key, Key::Named(Named::Escape)) {
            Step::Close
        } else {
            Step::Other
        };
    }
    let highlight = match key {
        Key::Named(Named::Escape) => return Step::Close,
        Key::Named(Named::ArrowDown) => state.highlight.map_or(0, |index| (index + 1) % count),
        Key::Named(Named::ArrowUp) => state
            .highlight
            .map_or(count - 1, |index| (index + count - 1) % count),
        Key::Named(Named::Home) => 0,
        Key::Named(Named::End) => count - 1,
        Key::Named(Named::Enter | Named::Space) => {
            return match state.highlight.and_then(|index| state.items.get(index)) {
                Some(item) if item.layout => Step::OpenLayout(item.name.clone()),
                Some(item) => Step::Choose(item.name.clone()),
                None => Step::Other,
            };
        }
        _ => return Step::Other,
    };
    state.highlight = Some(highlight);
    state.first = follow(state.first, highlight, highlight);
    Step::Moved
}

/// Moves the window of shown rows by `rows` (the mouse wheel), within the list.
pub fn scroll(state: &mut State, rows: i32) {
    state.first = scroll_first(state.first, state.items.len(), rows);
}

/// The first shown row when the window of `MAX_ROWS` rows that starts at `first` follows the
/// highlighted row `highlight`: rows from `top` on (`top` <= `highlight`, a heading above it)
/// come into view.
pub(crate) fn follow(first: usize, top: usize, highlight: usize) -> usize {
    if top < first {
        top
    } else if highlight >= first + MAX_ROWS {
        highlight + 1 - MAX_ROWS
    } else {
        first
    }
}

/// The first shown row after moving the window of `MAX_ROWS` rows that starts at `first` by
/// `rows` (the mouse wheel) within a list of `count` rows.
pub(crate) fn scroll_first(first: usize, count: usize, rows: i32) -> usize {
    let last = count.saturating_sub(MAX_ROWS);
    let first = i64::try_from(first).unwrap_or(i64::MAX) + i64::from(rows);
    usize::try_from(first.max(0)).unwrap_or(0).min(last)
}

/// Rows for a wheel movement: a line is a row, pixels count in rows (at least one).
pub fn wheel_rows(delta: iced::mouse::ScrollDelta) -> i32 {
    let y = match delta {
        iced::mouse::ScrollDelta::Lines { y, .. } => y,
        iced::mouse::ScrollDelta::Pixels { y, .. } => y / dim::menu_row_height(),
    };
    // Turning the wheel away (positive) shows the rows above.
    if y > 0.0 {
        -(y.ceil().min(f32::from(i16::MAX)) as i32)
    } else if y < 0.0 {
        (-y).ceil().min(f32::from(i16::MAX)) as i32
    } else {
        0
    }
}

/// The rows to show: all of them, or `MAX_ROWS` from `first` on.
pub fn visible(count: usize, first: usize) -> std::ops::Range<usize> {
    if count <= MAX_ROWS {
        return 0..count;
    }
    let first = first.min(count - MAX_ROWS);
    first..first + MAX_ROWS
}

fn width() -> f32 {
    dim::menu_width().max(dim::scaled(240.0))
}

fn padding() -> f32 {
    dim::space_s()
}

/// The menu as a layer over the whole window; a click outside closes it.
pub fn overlay<'a>(state: &'a State, anim: f32) -> Element<'a, Message> {
    responsive(move |window: Size| {
        let count = state.items.len();
        let rows = visible(count, state.first);
        let shown = rows.len();
        let height = shown as f32 * dim::menu_row_height() + 2.0 * padding();
        let x = state.position.x.min(window.width - width()).max(0.0);
        let y = state.position.y.min(window.height - height).max(0.0);
        let first = rows.start;
        let list =
            column(rows.map(|index| row_of(&state.items[index], state.highlight == Some(index))))
                .spacing(0)
                .width(Length::Fill);
        let list: Element<'_, Message> = if shown < count {
            row![list, scroll_bar(first, shown, count)]
                .spacing(dim::space_xxs())
                .into()
        } else {
            list.into()
        };
        let list = mouse_area(list).on_scroll(|delta| Message::Scroll(wheel_rows(delta)));
        let card = overlay::card(list, CardKind::Menu, anim)
            .padding(padding())
            .width(Length::Fixed(width()))
            .height(Length::Fixed(height));
        let positioned = container(opaque(card))
            .padding(Padding {
                top: y,
                left: x,
                right: 0.0,
                bottom: 0.0,
            })
            .width(Length::Fill)
            .height(Length::Fill);
        // Not `None` outside the card: no tooltip of the window below opens over the menu.
        mouse_area(positioned)
            .on_press(Message::Close)
            .on_right_press(Message::Close)
            .interaction(iced::mouse::Interaction::Idle)
            .into()
    })
    .into()
}

/// A thin bar at the right edge that shows which part of the list is in view (the hint that
/// there are more rows).
pub(crate) fn scroll_bar<'a, M: 'a>(first: usize, shown: usize, count: usize) -> Element<'a, M> {
    let t = theme::tokens();
    let track = shown as f32 * dim::menu_row_height();
    let count = count.max(1) as f32;
    let thumb = (track * shown as f32 / count)
        .max(dim::scaled(16.0))
        .min(track);
    let top = ((track - thumb) * first as f32 / (count - shown as f32).max(1.0)).max(0.0);
    let width = dim::scaled(3.0);
    let thumb_color = t.text_weak;
    column![
        iced::widget::Space::new().height(Length::Fixed(top)),
        container(iced::widget::Space::new())
            .width(Length::Fixed(width))
            .height(Length::Fixed(thumb))
            .style(move |_| container::Style {
                background: Some(iced::Background::Color(thumb_color)),
                border: iced::Border {
                    radius: (width / 2.0).into(),
                    ..iced::Border::default()
                },
                ..container::Style::default()
            }),
    ]
    .width(Length::Fixed(width))
    .height(Length::Fixed(track))
    .into()
}

/// One row: a check mark for the default profile (a split mark for a layout), the name, the
/// program (the number of tabs) at the right in the weak colour.
fn row_of(item: &Item, highlighted: bool) -> Element<'_, Message> {
    let t = theme::tokens();
    let mark: Element<'_, Message> = if item.layout {
        icons::icon(Glyph::SplitBeside, t.text_weak, dim::scaled(15.0))
    } else if item.is_default {
        icons::icon(Glyph::Check, t.verdigris_text, dim::scaled(15.0))
    } else {
        container(text(""))
            .width(Length::Fixed(dim::scaled(15.0)))
            .into()
    };
    let mut content = row![
        mark,
        text(item.label.as_str())
            .size(dim::font_ui())
            .color(t.text)
            .width(Length::Fill)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    if !item.detail.is_empty() {
        content = content.push(
            text(item.detail.as_str())
                .size(dim::font_caption())
                .color(t.text_weak)
                .wrapping(text::Wrapping::None),
        );
    }
    button(container(content).center_y(Length::Fill))
        .on_press(item.choice())
        .width(Length::Fill)
        .height(Length::Fixed(dim::menu_row_height()))
        .padding([0.0, dim::scaled(10.0)])
        .style(overlay::row_style(highlighted, dim::radius_button()))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::Profile;

    fn profiles(names: &[&str]) -> Profiles {
        Profiles {
            list: names
                .iter()
                .map(|name| Profile {
                    name: (*name).to_owned(),
                    shell: "/usr/bin/zsh".into(),
                    ..Profile::default()
                })
                .collect(),
            default: String::new(),
        }
    }

    fn press(state: &mut State, named: Named) -> Step {
        key(state, &Key::Named(named), Modifiers::empty())
    }

    #[test]
    fn the_built_in_profile_comes_first_and_the_default_is_marked() {
        let mut list = profiles(&["Work", "Play"]);
        let built = items(&list);
        assert_eq!(
            built
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            ["Default", "Work", "Play"]
        );
        assert!(built[0].is_default && !built[1].is_default && !built[2].is_default);
        assert_eq!(built[1].detail, "zsh");
        assert_eq!(built[0].detail, "");
        list.set_default(Some(1));
        let built = items(&list);
        assert!(!built[0].is_default && !built[1].is_default && built[2].is_default);
        // A default that does not exist means the built-in profile.
        list.default = "Gone".into();
        assert!(items(&list)[0].is_default);
    }

    #[test]
    fn the_keyboard_walks_the_rows_wraps_and_chooses() {
        let mut state = State::new(Point::ORIGIN, &profiles(&["Work", "Play"]));
        assert_eq!(state.highlight, None);
        // Enter with nothing highlighted is not a choice (the menu closes like for any other key).
        assert_eq!(press(&mut state, Named::Enter), Step::Other);
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(state.highlight, Some(0));
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(state.highlight, Some(2));
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(state.highlight, Some(0), "wraps");
        assert_eq!(press(&mut state, Named::ArrowUp), Step::Moved);
        assert_eq!(state.highlight, Some(2), "wraps backwards");
        assert_eq!(press(&mut state, Named::Home), Step::Moved);
        assert_eq!(state.highlight, Some(0));
        assert_eq!(press(&mut state, Named::End), Step::Moved);
        assert_eq!(state.highlight, Some(2));
        assert_eq!(press(&mut state, Named::Enter), Step::Choose("Play".into()));
        assert_eq!(press(&mut state, Named::Space), Step::Choose("Play".into()));
        assert_eq!(press(&mut state, Named::Home), Step::Moved);
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::Choose("Default".into())
        );
        assert_eq!(press(&mut state, Named::Escape), Step::Close);
        assert_eq!(press(&mut state, Named::Tab), Step::Other);
        // Up from nothing starts at the last row.
        let mut state = State::new(Point::ORIGIN, &profiles(&["Work"]));
        assert_eq!(press(&mut state, Named::ArrowUp), Step::Moved);
        assert_eq!(state.highlight, Some(1));
        // Shortcuts with Ctrl, Alt or Super are not the menu's.
        assert_eq!(
            key(&mut state, &Key::Named(Named::ArrowDown), Modifiers::CTRL),
            Step::Other
        );
    }

    #[test]
    fn layouts_follow_the_profiles_and_open_by_name() {
        use crate::layouts::{SavedLayout, SavedTab};
        use crate::session_state::Layout as Tree;
        use crate::session_state::TabOptions;
        let pane = Tree::Pane {
            cwd: None,
            name: None,
            launch: None,
            excluded: false,
            profile: None,
        };
        let layout = |name: &str, tabs: usize| SavedLayout {
            windows: Vec::new(),
            shown: Vec::new(),
            id: crate::layouts::LayoutId::fresh(),
            name: name.to_owned(),
            active: 0,
            tabs: vec![
                SavedTab {
                    options: TabOptions::default(),
                    focus: 0,
                    tree: pane.clone(),
                };
                tabs
            ],
        };
        let layouts = Layouts {
            list: vec![layout("Ops", 2), layout("Work", 1)],
            start: String::new(),
        };
        let mut state = State::new(Point::ORIGIN, &profiles(&["Work"])).with_layouts(&layouts);
        let shown: Vec<_> = state
            .items
            .iter()
            .map(|item| (item.name.as_str(), item.layout, item.detail.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Default", false, ""),
                ("Work", false, "zsh"),
                ("Ops", true, "2 tabs"),
                ("Work", true, "1 tab")
            ]
        );
        // A layout with the name of a profile is still the layout.
        assert_eq!(press(&mut state, Named::End), Step::Moved);
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::OpenLayout("Work".into())
        );
        assert_eq!(state.items[3].choice(), Message::OpenLayout("Work".into()));
        assert_eq!(state.items[1].choice(), Message::Choose("Work".into()));
        assert_eq!(press(&mut state, Named::ArrowUp), Step::Moved);
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::OpenLayout("Ops".into())
        );
        assert_eq!(press(&mut state, Named::ArrowUp), Step::Moved);
        assert_eq!(press(&mut state, Named::Enter), Step::Choose("Work".into()));
        // Without layouts the menu is the profiles alone.
        let plain = State::new(Point::ORIGIN, &profiles(&[])).with_layouts(&Layouts::default());
        assert_eq!(plain.items.len(), 1);
        let _ = crate::view::measure_cell(14.0);
        let _ = overlay(&state, 1.0);
    }

    #[test]
    fn long_lists_show_a_window_that_the_highlight_and_the_wheel_move() {
        assert_eq!(visible(3, 0), 0..3);
        assert_eq!(visible(MAX_ROWS, 5), 0..MAX_ROWS);
        assert_eq!(visible(30, 0), 0..MAX_ROWS);
        assert_eq!(visible(30, 29), 18..30, "never past the end");
        let names: Vec<String> = (0..29).map(|n| format!("P{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut state = State::new(Point::ORIGIN, &profiles(&names));
        assert_eq!(state.items.len(), 30);
        // The keyboard takes the window along.
        assert_eq!(press(&mut state, Named::End), Step::Moved);
        assert_eq!(visible(30, state.first), 18..30);
        assert_eq!(press(&mut state, Named::Home), Step::Moved);
        assert_eq!(visible(30, state.first), 0..MAX_ROWS);
        let range = (0..20).fold(0..0, |_, _| {
            press(&mut state, Named::ArrowDown);
            visible(30, state.first)
        });
        assert!(range.contains(&19) && range.len() == MAX_ROWS);
        // The wheel reaches every row without keys, and stops at the ends.
        state.first = 0;
        scroll(&mut state, 5);
        assert_eq!(state.first, 5);
        scroll(&mut state, 100);
        assert_eq!(visible(30, state.first), 18..30);
        scroll(&mut state, -100);
        assert_eq!(state.first, 0);
        // Turning the wheel down shows the rows below.
        use iced::mouse::ScrollDelta;
        assert_eq!(wheel_rows(ScrollDelta::Lines { x: 0.0, y: -1.0 }), 1);
        assert_eq!(wheel_rows(ScrollDelta::Lines { x: 0.0, y: 2.0 }), -2);
        assert_eq!(wheel_rows(ScrollDelta::Lines { x: 3.0, y: 0.0 }), 0);
        assert_eq!(wheel_rows(ScrollDelta::Pixels { x: 0.0, y: -1.0 }), 1);
        assert_eq!(
            wheel_rows(ScrollDelta::Lines {
                x: 0.0,
                y: f32::NAN
            }),
            0
        );
        // A short list does not scroll.
        let mut short = State::new(Point::ORIGIN, &profiles(&["Work"]));
        scroll(&mut short, 3);
        assert_eq!(short.first, 0);
    }

    #[test]
    fn the_menu_builds_in_every_scheme_and_scales() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let many: Vec<String> = (0..40).map(|n| format!("Profile {n}")).collect();
        let names: Vec<&str> = many.iter().map(String::as_str).collect();
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            for scale in [70, 200] {
                theme::dim::with_ui_scale(scale, || {
                    for (highlight, first) in [(None, 0), (Some(0), 0), (Some(39), 29)] {
                        let mut state = State::new(Point::new(10.0, 40.0), &profiles(&names));
                        state.highlight = highlight;
                        state.first = first;
                        let _ = overlay(&state, 1.0);
                    }
                });
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
    }
}
