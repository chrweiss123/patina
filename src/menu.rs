// SPDX-License-Identifier: GPL-3.0-or-later
//! Context menu (right click) in the terminal pane: entries, state, positioning
//! at the window edge and rendering as an overlay above the main view.

use crate::blocks::BlockId;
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
pub(crate) fn separator_height() -> f32 {
    2.0 * dim::space_xs() + dim::border_width()
}
/// Inner padding of the menu card.
pub(crate) fn menu_padding() -> f32 {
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
    /// Start or stop recording the output of the pane.
    ToggleRecording(PaneId),
    /// Something to do with a command block.
    Block(BlockOp, BlockRef),
    /// "Copy as Markdown": the pane's selection as a Markdown code block.
    CopyMarkdown(PaneId),
    /// "Save scrollback to a file" for the pane.
    SaveScrollback(PaneId),
    /// "Open scrollback in a new pane" for the pane.
    ViewScrollback(PaneId),
    /// "Toggle bookmark" in the pane: on this grid line (`None`: where its shortcut puts it).
    ToggleBookmark(PaneId, Option<i32>),
    /// "SSH tunnels…": the list of the tunnels (over the pane's host, if it has any).
    Tunnels(PaneId),
}

/// The entries for a pane's scrollback (saving, opening, bookmarks); only while no full-screen
/// program has its screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scrollback {
    pub pane: PaneId,
    /// A viewer for "Open scrollback in a new pane" exists (`$EDITOR` or `less`).
    pub viewer: bool,
    /// The grid line that was clicked: a bookmark goes there (`None`: the keyboard opened the
    /// menu, the bookmark goes where its shortcut puts it).
    pub line: Option<i32>,
}

/// What the menu can do with a command block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockOp {
    CopyCommand,
    CopyOutput,
    SelectOutput,
    /// Command and output without the prompt ("Copy without prompts").
    CopyBlock,
    /// Command and output as a Markdown code block ("Copy as Markdown").
    CopyMarkdown,
    /// The output into a new file in the recording folder.
    SaveOutput,
    /// The command into the shell's command line again (never followed by Enter).
    RunAgain,
    /// A new rule prefilled from the block (Settings → Rules).
    CreateRule,
}

/// The copy entries the extras add (see `extras.rs`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CopyExtras {
    /// "Copy as Markdown" for the selection and the block.
    pub markdown: bool,
    /// "Copy command and output" for the block.
    pub whole_block: bool,
}

/// A finished command block in a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockRef {
    pub pane: PaneId,
    pub block: BlockId,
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
    /// Where it was opened (window coordinates): the mouse, or the text cursor for the keyboard.
    pub position: Point,
    /// "Copy" is only possible with a selection that is not only blank (state when opened).
    pub can_copy: bool,
    /// The clicked pane and whether it is excluded, while its tab broadcasts.
    pub broadcast: Option<(PaneId, bool)>,
    /// The clicked pane, if it can be recorded, and whether it is being recorded.
    pub recording: Option<(PaneId, bool)>,
    /// The finished command block under the pointer.
    pub block: Option<BlockRef>,
    /// Only the block's entries (the menu of its exit marker), not the usual ones.
    pub block_only: bool,
    /// The clicked pane and the copy entries the extras add.
    pub copy_extras: Option<(PaneId, CopyExtras)>,
    /// The block's command can go into the shell's command line now ("Run again").
    pub rerun: bool,
    /// The block has output in the grid: its output entries are offered.
    pub block_output: bool,
    /// The scrollback entries of the clicked pane (see [`Scrollback`]); left out over a block.
    pub scrollback: Option<Scrollback>,
    /// The clicked pane, while SSH tunnels are set up and allowed ("SSH tunnels…").
    pub tunnels: Option<PaneId>,
}

/// An entry that is not an app action (no shortcut), shown after the regular items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extra {
    pub label: &'static str,
    pub glyph: Glyph,
    pub message: Message,
}

/// The extra entries for the menu's state: the command block's ones, and "Exclude
/// from broadcast" or "Include in broadcast" while the pane's tab broadcasts.
pub fn extras(state: &State) -> Vec<Extra> {
    let mut extras = Vec::new();
    let copy = state.copy_extras.map(|(_, copy)| copy).unwrap_or_default();
    if let Some(block) = state.block {
        for (label, glyph, op, shown) in [
            ("Copy command", Glyph::Copy, BlockOp::CopyCommand, true),
            (
                "Copy output",
                Glyph::Copy,
                BlockOp::CopyOutput,
                state.block_output,
            ),
            (
                "Copy command and output",
                Glyph::Copy,
                BlockOp::CopyBlock,
                copy.whole_block,
            ),
            ("Copy as Markdown", Glyph::Copy, BlockOp::CopyMarkdown, true),
            (
                "Select output",
                Glyph::SelectAll,
                BlockOp::SelectOutput,
                state.block_output,
            ),
            (
                "Save output to file",
                Glyph::Disk,
                BlockOp::SaveOutput,
                state.block_output,
            ),
            ("Run again", Glyph::Prompt, BlockOp::RunAgain, state.rerun),
            (
                "Create rule from this block",
                Glyph::Rule,
                BlockOp::CreateRule,
                true,
            ),
        ] {
            if shown {
                extras.push(Extra {
                    label,
                    glyph,
                    message: Message::Block(op, block),
                });
            }
        }
    }
    // The selection as Markdown (the block's own entry, always there, says "Copy as Markdown"
    // too, so only one of them is offered: the block's wins under the pointer).
    if let Some((pane, copy)) = state.copy_extras {
        if copy.markdown && state.can_copy && !state.block_only && state.block.is_none() {
            extras.push(Extra {
                label: "Copy as Markdown",
                glyph: Glyph::Copy,
                message: Message::CopyMarkdown(pane),
            });
        }
    }
    if let (Some((pane, excluded)), false) = (state.broadcast, state.block_only) {
        extras.push(Extra {
            label: if excluded {
                "Include in broadcast"
            } else {
                "Exclude from broadcast"
            },
            glyph: Glyph::Broadcast,
            message: Message::ToggleBroadcastPane(pane),
        });
    }
    if let (Some((pane, active)), false) = (state.recording, state.block_only) {
        extras.push(Extra {
            label: if active {
                "Stop recording"
            } else {
                "Record output"
            },
            glyph: Glyph::List,
            message: Message::ToggleRecording(pane),
        });
    }
    // Over a command block its entries take their place (the menu stays short enough).
    if let (Some(scrollback), None) = (state.scrollback, state.block) {
        let pane = scrollback.pane;
        extras.push(Extra {
            label: "Save scrollback to a file",
            glyph: Glyph::Disk,
            message: Message::SaveScrollback(pane),
        });
        if scrollback.viewer {
            extras.push(Extra {
                label: "Open scrollback in a new pane",
                glyph: Glyph::List,
                message: Message::ViewScrollback(pane),
            });
        }
        extras.push(Extra {
            label: "Toggle bookmark",
            glyph: Glyph::Pin,
            message: Message::ToggleBookmark(pane, scrollback.line),
        });
    }
    if let (Some(pane), false) = (state.tunnels, state.block_only) {
        extras.push(Extra {
            label: "SSH tunnels…",
            glyph: Glyph::Tunnel,
            message: Message::Tunnels(pane),
        });
    }
    extras
}

/// The regular entries of the menu (none in the menu of a block's exit marker).
fn state_items(state: &State, keymap: &Keymap) -> Vec<Item> {
    if state.block_only {
        Vec::new()
    } else {
        items(state.can_copy, keymap)
    }
}

/// Height of the extra entries including the separator before them (if entries come before).
fn extras_height(extras: &[Extra], after_items: bool) -> f32 {
    if extras.is_empty() {
        return 0.0;
    }
    let separator = if after_items { separator_height() } else { 0.0 };
    separator + extras.len() as f32 * item_height()
}

/// The menu entries in display order; the shortcut texts come from the keymap.
pub fn items(can_copy: bool, keymap: &Keymap) -> Vec<Item> {
    let entry = |action: Action, label, enabled| {
        Item::Entry(Entry {
            action,
            label,
            shortcut: keymap.shortcut_label(action),
            enabled,
        })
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
        entry(Action::OpenSnippets, "Snippets…", true),
        entry(Action::OpenSettings, "Settings", true),
    ]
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

/// Size of the menu for `state`: its entries and the extra entries after them.
pub fn size(state: &State, keymap: &Keymap) -> Size {
    size_of(&state_items(state, keymap), &extras(state))
}

/// The size of a card with `items` and `extras`.
fn size_of(items: &[Item], extras: &[Extra]) -> Size {
    let mut size = menu_size(items);
    size.height += extras_height(extras, !items.is_empty());
    size
}

/// Top-left corner of the menu: at the mouse position, but shifted so it lies fully inside
/// the window with `gap` to its right and bottom edge (if the window is too small: 0 at the
/// edge).
fn place(position: Point, menu: Size, window: Size, gap: f32) -> Point {
    let x = position.x.min(window.width - menu.width - gap).max(0.0);
    let y = position.y.min(window.height - menu.height - gap).max(0.0);
    Point::new(x, y)
}

/// A menu `card` of `size` as a layer over the whole window, at `position` but shifted to lie
/// inside the window (`gap` to its right and bottom edge, see `place`); a click outside the
/// card sends `close`.
pub(crate) fn anchored<'a, M: Clone + 'a>(
    position: Point,
    size: Size,
    gap: f32,
    close: M,
    card: impl Fn() -> Element<'a, M> + 'a,
) -> Element<'a, M> {
    responsive(move |window| {
        let origin = place(position, size, window, gap);
        let positioned = container(opaque(card()))
            .padding(Padding {
                top: origin.y,
                left: origin.x,
                right: 0.0,
                bottom: 0.0,
            })
            .width(Length::Fill)
            .height(Length::Fill);
        // Not `None` outside the card: the window below sees no pointer, so no tooltip of
        // its buttons opens over the menu.
        mouse_area(positioned)
            .on_press(close.clone())
            .on_right_press(close.clone())
            .interaction(iced::mouse::Interaction::Idle)
            .into()
    })
    .into()
}

/// The thin line between groups of menu rows.
pub(crate) fn separator<'a, M: 'a>() -> Element<'a, M> {
    container(overlay::divider())
        .padding([dim::space_xs(), dim::space_s()])
        .height(Length::Fixed(separator_height()))
        .into()
}

/// Gap between a shifted menu and the window's right or bottom edge.
fn edge_gap() -> f32 {
    dim::space_s()
}

/// What each selectable row sends, in display order (separators do not count); `None` for a
/// disabled entry. The keyboard highlight is an index into this list.
pub fn choices(state: &State, keymap: &Keymap) -> Vec<Option<Message>> {
    let entries = state_items(state, keymap)
        .into_iter()
        .filter_map(|item| match item {
            Item::Entry(entry) => Some(entry.enabled.then_some(Message::Choose(entry.action))),
            Item::Separator => None,
        });
    entries
        .chain(extras(state).into_iter().map(|extra| Some(extra.message)))
        .collect()
}

/// Where the highlight goes after a key: `delta` rows down (negative: up), wrapping and
/// skipping disabled rows; from no highlight a step down starts at the first row and a step
/// up at the last. `None` if no row can be chosen.
pub fn step_highlight<T>(
    choices: &[Option<T>],
    current: Option<usize>,
    delta: isize,
) -> Option<usize> {
    let count = choices.len() as isize;
    if count == 0 {
        return None;
    }
    let start = match (current, delta > 0) {
        (Some(current), _) => current as isize,
        (None, true) => -1,
        (None, false) => count,
    };
    (1..=count)
        .map(|step| (start + delta.signum() * step).rem_euclid(count) as usize)
        .find(|&index| choices[index].is_some())
}

/// The first or last row that can be chosen (Home and End).
pub fn edge_highlight<T>(choices: &[Option<T>], last: bool) -> Option<usize> {
    let mut indices = (0..choices.len()).filter(|&index| choices[index].is_some());
    if last {
        indices.next_back()
    } else {
        indices.next()
    }
}

/// The menu as an overlay over the whole window; a click outside closes it.
/// `anim` is the appearance progress of the card (0..1); `highlight` the row the keyboard is on.
pub fn overlay<'a>(
    state: State,
    keymap: &Keymap,
    anim: f32,
    highlight: Option<usize>,
) -> Element<'a, Message> {
    let items = state_items(&state, keymap);
    let extras = extras(&state);
    let size = size_of(&items, &extras);
    anchored(
        state.position,
        size,
        edge_gap(),
        Message::Close,
        move || menu_widget(&items, &extras, size, anim, highlight),
    )
}

/// The card of `items` and `extras`; `size` is `size_of` them.
fn menu_widget<'a>(
    items: &[Item],
    extras: &[Extra],
    size: Size,
    anim: f32,
    highlight: Option<usize>,
) -> Element<'a, Message> {
    let mut row_index = 0;
    let mut rows: Vec<Element<'a, Message>> = items
        .iter()
        .map(|item| match item {
            Item::Entry(entry) => {
                row_index += 1;
                entry_widget(entry.clone(), highlight == Some(row_index - 1))
            }
            Item::Separator => separator(),
        })
        .collect();
    if !extras.is_empty() {
        if !items.is_empty() {
            rows.push(separator());
        }
        for extra in extras {
            row_index += 1;
            rows.push(extra_widget(extra, highlight == Some(row_index - 1)));
        }
    }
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
        Action::OpenSnippets => Glyph::Snippet,
        Action::OpenSettings => Glyph::Gear,
        _ => Glyph::Broadcast,
    }
}

/// One row of a menu (also of the tab menu): icon, label, the shortcut at the right in the
/// weak colour. A dangerous one is drawn in the warning colour; a disabled one is muted.
pub(crate) fn row_widget<'a, M: Clone + 'a>(
    glyph: Glyph,
    label: &'static str,
    shortcut: &str,
    enabled: bool,
    danger: bool,
    highlighted: bool,
    on_press: Option<M>,
) -> Element<'a, M> {
    row_widget_text(
        glyph,
        tr(label).to_owned(),
        shortcut,
        enabled,
        danger,
        highlighted,
        on_press,
    )
}

/// Like `row_widget`, with a label that is translated already (or made up at run time).
pub(crate) fn row_widget_text<'a, M: Clone + 'a>(
    glyph: Glyph,
    label: String,
    shortcut: &str,
    enabled: bool,
    danger: bool,
    highlighted: bool,
    on_press: Option<M>,
) -> Element<'a, M> {
    let t = theme::tokens();
    let (text_color, icon_color, shortcut_color) = match (enabled, danger) {
        (false, _) => (t.text_weak, t.text_weak, t.text_weak),
        (true, true) => (t.live_text, t.live_text, t.text_weak),
        (true, false) => (t.text, t.text_tertiary, t.text_weak),
    };
    let mut content = row![
        icons::icon(glyph, icon_color, dim::scaled(15.0)),
        text(label)
            .size(dim::font_ui())
            .color(text_color)
            .width(Length::Fill)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    if !shortcut.is_empty() {
        content = content.push(
            text(shortcut.to_owned())
                .size(dim::font_caption())
                .color(shortcut_color)
                .wrapping(text::Wrapping::None),
        );
    }
    // Without `on_press` the button is disabled and does not react to the mouse.
    button(container(content).center_y(Length::Fill))
        .on_press_maybe(on_press)
        .width(Length::Fill)
        .height(Length::Fixed(item_height()))
        .padding([0.0, dim::scaled(10.0)])
        .style(overlay::row_style(highlighted, dim::radius_button()))
        .into()
}

fn entry_widget<'a>(entry: Entry, highlighted: bool) -> Element<'a, Message> {
    let danger = entry.action == Action::ClosePane;
    let on_press = entry.enabled.then_some(Message::Choose(entry.action));
    row_widget(
        glyph(entry.action),
        entry.label,
        &entry.shortcut,
        entry.enabled,
        danger,
        highlighted,
        on_press,
    )
}

fn extra_widget<'a>(extra: &Extra, highlighted: bool) -> Element<'a, Message> {
    row_widget(
        extra.glyph,
        extra.label,
        "",
        true,
        false,
        highlighted,
        Some(extra.message),
    )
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

    fn state(can_copy: bool) -> State {
        State {
            position: Point::new(0.0, 0.0),
            can_copy,
            broadcast: None,
            recording: None,
            block: None,
            block_only: false,
            copy_extras: None,
            rerun: false,
            block_output: false,
            tunnels: None,
            scrollback: None,
        }
    }

    #[test]
    fn the_highlight_walks_the_enabled_rows_and_wraps() {
        let keymap = Keymap::default();
        let choices = choices(&state(false), &keymap);
        assert_eq!(choices.len(), 11, "all entries, separators do not count");
        assert!(choices[0].is_none(), "Copy is disabled without a selection");
        // Down from nothing: the first row that can be chosen; up from nothing: the last.
        assert_eq!(step_highlight(&choices, None, 1), Some(1));
        assert_eq!(step_highlight(&choices, None, -1), Some(10));
        assert_eq!(
            step_highlight(&choices, Some(10), 1),
            Some(1),
            "wraps past the disabled first row"
        );
        assert_eq!(step_highlight(&choices, Some(1), -1), Some(10));
        assert_eq!(step_highlight(&choices, Some(3), 1), Some(4));
        assert_eq!(edge_highlight(&choices, false), Some(1));
        assert_eq!(edge_highlight(&choices, true), Some(10));
        // With a selection Copy is the first row.
        let with_copy = super::choices(&state(true), &keymap);
        assert_eq!(step_highlight(&with_copy, None, 1), Some(0));
        assert_eq!(with_copy[0], Some(Message::Choose(Action::Copy)));
        assert_eq!(step_highlight::<Message>(&[], None, 1), None);
        assert_eq!(step_highlight::<Message>(&[None, None], Some(0), 1), None);
    }

    #[test]
    fn choices_include_the_extra_entries_after_the_regular_ones() {
        let keymap = Keymap::default();
        let mut state = state(true);
        state.broadcast = Some((7, false));
        let choices = choices(&state, &keymap);
        assert_eq!(choices.len(), 12);
        assert_eq!(choices[11], Some(Message::ToggleBroadcastPane(7)));
        state.block_only = true;
        assert_eq!(
            super::choices(&state, &keymap).len(),
            0,
            "the marker menu has only its block entries"
        );
    }

    #[test]
    fn the_menu_builds_with_a_highlight() {
        let keymap = Keymap::default();
        for highlight in [None, Some(0), Some(3), Some(9)] {
            let _ = overlay(state(false), &keymap, 1.0, highlight);
            let items = items(true, &keymap);
            let _ = menu_widget(&items, &[], size_of(&items, &[]), 1.0, highlight);
        }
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
            Action::OpenSnippets,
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
                "Snippets… [Ctrl+Shift+S]",
                "Settings [Ctrl+Comma]",
            ]
        );
    }

    #[test]
    fn shortcut_labels_follow_the_keymap() {
        let mut keymap = Keymap::default();
        keymap
            .set(
                Action::Copy,
                crate::keymap::Chord::parse("ctrl+alt+k").unwrap(),
            )
            .unwrap();
        assert_eq!(
            entry(&items(true, &keymap), Action::Copy).shortcut,
            "Ctrl+Alt+K"
        );
        assert_eq!(
            entry(&items(true, &keymap), Action::Paste).shortcut,
            "Ctrl+Shift+V"
        );
    }

    #[test]
    fn menu_size_adds_items_separators_and_padding() {
        let size = menu_size(&items(true, &Keymap::default()));
        assert_eq!(size.width, menu_width());
        assert_eq!(
            size.height,
            11.0 * item_height() + 3.0 * separator_height() + 2.0 * menu_padding()
        );
    }

    #[test]
    fn broadcast_entry_follows_the_pane_state() {
        let state = |broadcast| State {
            position: Point::ORIGIN,
            can_copy: false,
            broadcast,
            recording: None,
            block: None,
            block_only: false,
            copy_extras: None,
            rerun: false,
            block_output: false,
            tunnels: None,
            scrollback: None,
        };
        assert!(extras(&state(None)).is_empty());
        let exclude = extras(&state(Some((7, false))));
        assert_eq!(
            exclude,
            [Extra {
                label: "Exclude from broadcast",
                glyph: Glyph::Broadcast,
                message: Message::ToggleBroadcastPane(7)
            }]
        );
        let include = extras(&state(Some((7, true))));
        assert_eq!(include[0].label, "Include in broadcast");
        assert_eq!(
            extras_height(&include, true),
            separator_height() + item_height()
        );
        assert_eq!(extras_height(&[], true), 0.0);
    }

    #[test]
    fn recording_entry_starts_or_stops_and_comes_last() {
        let state = |recording, broadcast| State {
            position: Point::ORIGIN,
            can_copy: false,
            broadcast,
            recording,
            block: None,
            block_only: false,
            copy_extras: None,
            rerun: false,
            block_output: false,
            tunnels: None,
            scrollback: None,
        };
        assert!(
            extras(&state(None, None)).is_empty(),
            "a pane without a process cannot be recorded"
        );
        let start = extras(&state(Some((4, false)), None));
        assert_eq!(
            start,
            [Extra {
                label: "Record output",
                glyph: Glyph::List,
                message: Message::ToggleRecording(4)
            }]
        );
        let stop = extras(&state(Some((4, true)), Some((4, false))));
        let labels: Vec<_> = stop.iter().map(|extra| extra.label).collect();
        assert_eq!(labels, ["Exclude from broadcast", "Stop recording"]);
        assert_eq!(stop[1].message, Message::ToggleRecording(4));
        // The marker menu of a command block has no recording entry.
        let target = BlockRef { pane: 4, block: 1 };
        let block_menu = State {
            block: Some(target),
            block_only: true,
            copy_extras: None,
            ..state(Some((4, false)), None)
        };
        assert!(extras(&block_menu)
            .iter()
            .all(|extra| !extra.label.contains("ecord")));
        // Both labels are translated.
        for label in ["Record output", "Stop recording"] {
            assert_ne!(crate::i18n::tr_in(crate::i18n::Lang::De, label), label);
        }
    }

    #[test]
    fn block_entries_come_before_the_broadcast_entry() {
        let target = BlockRef { pane: 3, block: 11 };
        let state = State {
            position: Point::ORIGIN,
            can_copy: false,
            broadcast: Some((3, false)),
            recording: None,
            block: Some(target),
            block_only: false,
            copy_extras: None,
            rerun: false,
            block_output: true,
            tunnels: None,
            scrollback: None,
        };
        let labels: Vec<_> = extras(&state).iter().map(|extra| extra.label).collect();
        assert_eq!(
            labels,
            [
                "Copy command",
                "Copy output",
                "Copy as Markdown",
                "Select output",
                "Save output to file",
                "Create rule from this block",
                "Exclude from broadcast"
            ]
        );
        assert_eq!(
            extras(&state)[1].message,
            Message::Block(BlockOp::CopyOutput, target)
        );
        assert_eq!(
            extras(&state)[3].message,
            Message::Block(BlockOp::SelectOutput, target)
        );
        assert_eq!(
            extras(&state)[4].message,
            Message::Block(BlockOp::SaveOutput, target)
        );
        assert_eq!(
            extras(&state)[0].message,
            Message::Block(BlockOp::CopyCommand, target)
        );
    }

    #[test]
    fn the_exit_marker_menu_has_only_the_block_entries() {
        let target = BlockRef { pane: 3, block: 11 };
        let state = State {
            position: Point::ORIGIN,
            can_copy: true,
            broadcast: Some((3, false)),
            recording: None,
            block: Some(target),
            block_only: true,
            copy_extras: None,
            rerun: false,
            block_output: true,
            tunnels: None,
            scrollback: None,
        };
        assert!(state_items(&state, &Keymap::default()).is_empty());
        let labels: Vec<_> = extras(&state).iter().map(|extra| extra.label).collect();
        assert_eq!(
            labels,
            [
                "Copy command",
                "Copy output",
                "Copy as Markdown",
                "Select output",
                "Save output to file",
                "Create rule from this block"
            ]
        );
        // No separator without entries before it.
        assert_eq!(extras_height(&extras(&state), false), 6.0 * item_height());
        // "Run again" while the block's pane can take the command.
        let rerun = extras(&State {
            rerun: true,
            ..state
        });
        assert_eq!(
            rerun.get(rerun.len() - 2),
            Some(&Extra {
                label: "Run again",
                glyph: Glyph::Prompt,
                message: Message::Block(BlockOp::RunAgain, target)
            })
        );
        assert_eq!(
            rerun.last(),
            Some(&Extra {
                label: "Create rule from this block",
                glyph: Glyph::Rule,
                message: Message::Block(BlockOp::CreateRule, target)
            })
        );
        let full = State {
            block_only: false,
            copy_extras: None,
            ..state
        };
        assert_eq!(
            state_items(&full, &Keymap::default()).len(),
            items(true, &Keymap::default()).len()
        );
    }

    #[test]
    fn a_block_without_output_offers_no_output_entries() {
        let target = BlockRef { pane: 3, block: 11 };
        let state = State {
            block: Some(target),
            block_only: true,
            block_output: false,
            ..state(false)
        };
        let labels: Vec<_> = extras(&state).iter().map(|extra| extra.label).collect();
        assert_eq!(
            labels,
            [
                "Copy command",
                "Copy as Markdown",
                "Create rule from this block"
            ]
        );
    }

    #[test]
    fn the_scrollback_entries_follow_the_pane() {
        let scrollback = Scrollback {
            pane: 5,
            viewer: true,
            line: Some(-3),
        };
        let state = State {
            tunnels: None,
            scrollback: Some(scrollback),
            ..state(false)
        };
        assert_eq!(
            extras(&state),
            [
                Extra {
                    label: "Save scrollback to a file",
                    glyph: Glyph::Disk,
                    message: Message::SaveScrollback(5)
                },
                Extra {
                    label: "Open scrollback in a new pane",
                    glyph: Glyph::List,
                    message: Message::ViewScrollback(5)
                },
                Extra {
                    label: "Toggle bookmark",
                    glyph: Glyph::Pin,
                    message: Message::ToggleBookmark(5, Some(-3))
                },
            ]
        );
        // Without a viewer the scrollback cannot be opened; they come after the recording.
        let state = State {
            tunnels: None,
            scrollback: Some(Scrollback {
                viewer: false,
                line: None,
                ..scrollback
            }),
            recording: Some((5, false)),
            ..state
        };
        let labels: Vec<_> = extras(&state).iter().map(|extra| extra.label).collect();
        assert_eq!(
            labels,
            [
                "Record output",
                "Save scrollback to a file",
                "Toggle bookmark"
            ]
        );
        assert_eq!(
            extras(&state).last().map(|extra| extra.message),
            Some(Message::ToggleBookmark(5, None))
        );
        // Not over a command block (its entries are there), nor in its exit marker's menu.
        for block_only in [false, true] {
            let over_block = State {
                block: Some(BlockRef { pane: 5, block: 1 }),
                block_only,
                ..state
            };
            assert!(extras(&over_block).iter().all(|extra| !matches!(
                extra.message,
                Message::SaveScrollback(_)
                    | Message::ViewScrollback(_)
                    | Message::ToggleBookmark(..)
            )));
        }
        for label in [
            "Save scrollback to a file",
            "Open scrollback in a new pane",
            "Toggle bookmark",
        ] {
            assert_ne!(crate::i18n::tr_in(crate::i18n::Lang::De, label), label);
        }
    }

    #[test]
    fn menu_stays_inside_the_window() {
        let menu = Size::new(280.0, 200.0);
        let window = Size::new(960.0, 600.0);
        // Enough room: exactly at the mouse position.
        assert_eq!(
            place(Point::new(100.0, 50.0), menu, window, edge_gap()),
            Point::new(100.0, 50.0)
        );
        // Too close to the right or bottom: shifted left or up, a small gap to the edge.
        let gap = edge_gap();
        assert!(gap > 0.0);
        assert_eq!(
            place(Point::new(900.0, 50.0), menu, window, edge_gap()),
            Point::new(680.0 - gap, 50.0)
        );
        assert_eq!(
            place(Point::new(100.0, 550.0), menu, window, edge_gap()),
            Point::new(100.0, 400.0 - gap)
        );
        assert_eq!(
            place(Point::new(959.0, 599.0), menu, window, edge_gap()),
            Point::new(680.0 - gap, 400.0 - gap)
        );
        // Window too small: never negative coordinates.
        assert_eq!(
            place(
                Point::new(10.0, 10.0),
                menu,
                Size::new(100.0, 100.0),
                edge_gap()
            ),
            Point::new(0.0, 0.0)
        );
    }
}
