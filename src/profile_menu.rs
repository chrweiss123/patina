// SPDX-License-Identifier: GPL-3.0-or-later
//! The small menu at the "+" button: one row per profile (a choice opens a new tab with it),
//! then one row per saved layout (a choice opens its tabs).
//!
//! The menu is a card like the context menu. The keyboard works like there: Up and
//! Down move the highlight (wrapping), Home and End jump, Enter and Space choose, Escape
//! closes. The logic is pure (`State`, `key`); `overlay` only draws it.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, mouse_area, opaque, responsive, row, text};
use iced::{Element, Length, Padding, Point, Size};

use crate::icons::{self, Glyph};
use crate::layouts::{self, Layouts};
use crate::overlay::{self, CardKind};
use crate::profiles::{self, Profiles};
use crate::theme::{self, dim};

/// Most rows shown at once; with more rows the ones around the highlight are shown.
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
}

/// The open menu.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// Top-left corner, in window coordinates (moved into the window when drawn).
    pub position: Point,
    pub items: Vec<Item>,
    /// The row the keyboard is on.
    pub highlight: Option<usize>,
}

impl State {
    pub fn new(position: Point, profiles: &Profiles) -> Self {
        Self {
            position,
            items: items(profiles),
            highlight: None,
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
    match key {
        Key::Named(Named::Escape) => Step::Close,
        Key::Named(Named::ArrowDown) => {
            state.highlight = Some(state.highlight.map_or(0, |index| (index + 1) % count));
            Step::Moved
        }
        Key::Named(Named::ArrowUp) => {
            state.highlight = Some(
                state
                    .highlight
                    .map_or(count - 1, |index| (index + count - 1) % count),
            );
            Step::Moved
        }
        Key::Named(Named::Home) => {
            state.highlight = Some(0);
            Step::Moved
        }
        Key::Named(Named::End) => {
            state.highlight = Some(count - 1);
            Step::Moved
        }
        Key::Named(Named::Enter | Named::Space) => {
            match state.highlight.and_then(|index| state.items.get(index)) {
                Some(item) if item.layout => Step::OpenLayout(item.name.clone()),
                Some(item) => Step::Choose(item.name.clone()),
                None => Step::Other,
            }
        }
        _ => Step::Other,
    }
}

/// The rows to show: all of them, or `MAX_ROWS` around the highlight.
pub fn visible(count: usize, highlight: Option<usize>) -> std::ops::Range<usize> {
    if count <= MAX_ROWS {
        return 0..count;
    }
    let first = highlight
        .unwrap_or(0)
        .saturating_sub(MAX_ROWS - 1)
        .min(count - MAX_ROWS);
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
        let rows = visible(state.items.len(), state.highlight);
        let height = rows.len() as f32 * dim::menu_row_height() + 2.0 * padding();
        let x = state.position.x.min(window.width - width()).max(0.0);
        let y = state.position.y.min(window.height - height).max(0.0);
        let list =
            column(rows.map(|index| row_of(&state.items[index], state.highlight == Some(index))))
                .spacing(0);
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
        mouse_area(positioned)
            .on_press(Message::Close)
            .on_right_press(Message::Close)
            .into()
    })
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
    fn long_lists_show_a_window_around_the_highlight() {
        assert_eq!(visible(3, None), 0..3);
        assert_eq!(visible(MAX_ROWS, Some(5)), 0..MAX_ROWS);
        assert_eq!(visible(30, None), 0..MAX_ROWS);
        assert_eq!(visible(30, Some(5)), 0..MAX_ROWS);
        let range = visible(30, Some(20));
        assert!(range.contains(&20) && range.len() == MAX_ROWS);
        assert_eq!(visible(30, Some(29)), 18..30);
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
                    for highlight in [None, Some(0), Some(39)] {
                        let mut state = State::new(Point::new(10.0, 40.0), &profiles(&names));
                        state.highlight = highlight;
                        let _ = overlay(&state, 1.0);
                    }
                });
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
    }
}
