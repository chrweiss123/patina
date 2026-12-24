// SPDX-License-Identifier: GPL-3.0-or-later
//! The broadcast menu at the broadcast button (Ctrl+Shift+B): how to start a broadcast while
//! the tab has none, and its members (checked = they receive input) while it has one.
//!
//! It works like the menu of profiles (see `profile_menu.rs`): Up and Down move the highlight
//! (wrapping, over the headings), Home and End jump, Enter and Space choose, Escape closes, a
//! click outside closes. A choice closes the menu, except a member's check box. The row the
//! menu opens on is what the button did before it had a menu: start a broadcast for the tab
//! (or its group), or stop the running one. The logic is pure (`rows`, `State`, `key`);
//! `overlay` only draws it.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, mouse_area, opaque, responsive, row, text};
use iced::{Element, Length, Padding, Point, Size};

use crate::broadcast::RingId;
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::overlay::{self, CardKind};
use crate::profile_menu::{self, MAX_ROWS};
use crate::session::PaneId;
use crate::theme::{self, dim};

/// What a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// A new broadcast over all panes of the tab.
    AllInTab,
    /// A new broadcast over all panes of the tab's group (all its tabs).
    AllInGroup,
    /// The card that chooses panes from all windows: for a new broadcast, or for the running
    /// one (pre-checked with its members).
    Pick,
    /// Click mode: choose the panes right in the windows (for a new broadcast, or the running
    /// one with its members chosen).
    Click,
    /// Exclude the member from the broadcast or include it again (the menu stays open).
    Toggle(PaneId),
    /// End the broadcast, in every tab and window.
    Stop,
    /// Start a broadcast over the panes saved selection `n` (in the order of the saved
    /// selections) takes in.
    Apply(usize),
    /// Save the running broadcast as a selection (hosts and patterns).
    Save,
    /// Copy the host names of the receiving members, one per line.
    CopyHosts,
    /// The saved selections in the settings.
    Manage,
    /// Put the command of the broadcast history entry with this number into the input line
    /// (never sends it).
    Recall(u64),
    /// The result card of the last comparison of outputs.
    ShowResult,
}

/// Most saved selections the menu lists (the palette has them all).
pub const MAX_SAVED_ROWS: usize = 8;

/// A saved selection, as its row shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub label: String,
    /// How many open panes it takes in.
    pub detail: String,
    /// One of them is live.
    pub live: bool,
}

/// Most commands of the broadcast history the menu lists (the palette has them all).
pub const MAX_RECENT_ROWS: usize = 5;

/// A command of the broadcast history, as its row shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recent {
    pub label: String,
    /// When, and to how many hosts.
    pub detail: String,
    /// The entry's number (see `broadcast_history::Entry::seq`).
    pub seq: u64,
}

/// A member of the running broadcast, as its row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub pane: PaneId,
    /// Host or name of the pane.
    pub label: String,
    /// Where it is: its tab, with the window when there are several.
    pub detail: String,
    pub live: bool,
    pub excluded: bool,
}

/// What the rows are made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// Panes of the tab.
    pub tab_panes: usize,
    /// Panes of the tab's group (`None`: the tab is in no group).
    pub group_panes: Option<usize>,
    /// The members of the broadcast the tab shows (`None`: it has none).
    pub members: Option<Vec<Member>>,
    /// The saved selections (offered while the tab has no broadcast).
    pub saved: Vec<Saved>,
    /// The newest commands of the broadcast history.
    pub recent: Vec<Recent>,
    /// The broadcast has a comparison of outputs to show.
    pub result: bool,
}

/// A row of the menu: a heading (no choice) or something to choose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    /// At the right, in the weak colour.
    pub detail: String,
    /// The LIVE tag (a member on a live host).
    pub live: bool,
    /// A check box (members): `Some(true)` checked.
    pub checked: Option<bool>,
    /// `None`: a heading, which the highlight skips.
    pub choice: Option<Choice>,
}

impl Row {
    fn choice(label: &str, detail: String, choice: Choice) -> Self {
        Self {
            label: label.to_owned(),
            detail,
            live: false,
            checked: None,
            choice: Some(choice),
        }
    }

    fn heading(label: String) -> Self {
        Self {
            label,
            detail: String::new(),
            live: false,
            checked: None,
            choice: None,
        }
    }
}

/// "1 pane", "3 panes".
fn panes_text(count: usize) -> String {
    if count == 1 {
        tr("1 pane").to_owned()
    } else {
        fill(tr("{count} panes"), &[("count", &count.to_string())])
    }
}

/// The rows for `context`.
pub fn rows(context: &Context) -> Vec<Row> {
    let Some(members) = &context.members else {
        let mut rows = vec![Row::choice(
            tr("To all panes in this tab"),
            panes_text(context.tab_panes),
            Choice::AllInTab,
        )];
        if let Some(count) = context.group_panes {
            rows.push(Row::choice(
                tr("To all panes of the group"),
                panes_text(count),
                Choice::AllInGroup,
            ));
        }
        rows.push(Row::choice(
            tr("Choose panes…"),
            String::new(),
            Choice::Pick,
        ));
        rows.push(Row::choice(
            tr("Click panes in the window…"),
            String::new(),
            Choice::Click,
        ));
        saved_rows(&context.saved, &mut rows);
        recent_rows(&context.recent, &mut rows);
        return rows;
    };
    let receiving = members.iter().filter(|member| !member.excluded).count();
    let mut rows = vec![Row::heading(fill(
        tr("Broadcast to {n} of {total} panes"),
        &[
            ("n", &receiving.to_string()),
            ("total", &members.len().to_string()),
        ],
    ))];
    rows.extend(members.iter().map(|member| Row {
        label: member.label.clone(),
        detail: member.detail.clone(),
        live: member.live,
        checked: Some(!member.excluded),
        choice: Some(Choice::Toggle(member.pane)),
    }));
    rows.push(Row::choice(
        tr("Add more panes…"),
        String::new(),
        Choice::Pick,
    ));
    rows.push(Row::choice(
        tr("Click panes…"),
        String::new(),
        Choice::Click,
    ));
    rows.push(Row::choice(
        tr("Save selection…"),
        String::new(),
        Choice::Save,
    ));
    rows.push(Row::choice(
        tr("Copy host names"),
        String::new(),
        Choice::CopyHosts,
    ));
    if context.result {
        rows.push(Row::choice(
            tr("Show last result"),
            String::new(),
            Choice::ShowResult,
        ));
    }
    recent_rows(&context.recent, &mut rows);
    rows.push(Row::choice(
        tr("Stop broadcast"),
        String::new(),
        Choice::Stop,
    ));
    rows
}

/// The block of saved selections: a heading, the first [`MAX_SAVED_ROWS`], a note for the rest
/// and "Manage selections…" (nothing without a saved selection).
fn saved_rows(saved: &[Saved], rows: &mut Vec<Row>) {
    if saved.is_empty() {
        return;
    }
    rows.push(Row::heading(tr("Saved selections").to_owned()));
    rows.extend(
        saved
            .iter()
            .take(MAX_SAVED_ROWS)
            .enumerate()
            .map(|(index, saved)| Row {
                label: saved.label.clone(),
                detail: saved.detail.clone(),
                live: saved.live,
                checked: None,
                choice: Some(Choice::Apply(index)),
            }),
    );
    if saved.len() > MAX_SAVED_ROWS {
        rows.push(Row::heading(fill(
            tr("{count} more in the palette"),
            &[("count", &(saved.len() - MAX_SAVED_ROWS).to_string())],
        )));
    }
    rows.push(Row::choice(
        tr("Manage selections…"),
        String::new(),
        Choice::Manage,
    ));
}

fn recent_rows(recent: &[Recent], rows: &mut Vec<Row>) {
    if recent.is_empty() {
        return;
    }
    rows.push(Row::heading(tr("Recent commands").to_owned()));
    rows.extend(recent.iter().take(MAX_RECENT_ROWS).map(|recent| Row {
        label: recent.label.clone(),
        detail: recent.detail.clone(),
        live: false,
        checked: None,
        choice: Some(Choice::Recall(recent.seq)),
    }));
}

/// The row the menu opens on: what the button did before it opened a menu. Without a
/// broadcast that is starting one for the group (in a group tab) or the tab; with one,
/// stopping it.
pub fn default_row(rows: &[Row]) -> Option<usize> {
    let find = |wanted: Choice| rows.iter().position(|row| row.choice == Some(wanted));
    find(Choice::Stop)
        .or_else(|| find(Choice::AllInGroup))
        .or_else(|| find(Choice::AllInTab))
}

/// What the menu sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A click outside the menu.
    Close,
    Choose(Choice),
    /// The mouse wheel over the menu: rows to move the window by (down is positive).
    Scroll(i32),
}

/// The open menu.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// Top-left corner, in window coordinates (moved into the window when drawn).
    pub position: Point,
    pub rows: Vec<Row>,
    /// The row the keyboard is on.
    pub highlight: Option<usize>,
    /// The first row shown (see `profile_menu::visible`).
    pub first: usize,
    /// The broadcast the menu shows (`None`: the tab has none).
    pub ring: Option<RingId>,
}

impl State {
    /// The menu at `position` for `context`, on its default row.
    pub fn new(position: Point, context: &Context, ring: Option<RingId>) -> Self {
        let rows = rows(context);
        let mut state = Self {
            position,
            highlight: default_row(&rows),
            rows,
            first: 0,
            ring,
        };
        state.follow_highlight();
        state
    }

    /// New rows for a changed broadcast (a member was excluded): the highlight stays on its
    /// row.
    pub fn refresh(&mut self, context: &Context) {
        self.rows = rows(context);
        if self.highlight.is_some_and(|index| index >= self.rows.len()) {
            self.highlight = default_row(&self.rows);
        }
        self.first = self.first.min(self.rows.len().saturating_sub(MAX_ROWS));
        self.follow_highlight();
    }

    /// The window of shown rows takes the highlight along (with the heading right above it).
    fn follow_highlight(&mut self) {
        let Some(highlight) = self.highlight else {
            return;
        };
        let mut top = highlight;
        while top > 0
            && self
                .rows
                .get(top - 1)
                .is_some_and(|row| row.choice.is_none())
        {
            top -= 1;
        }
        if top < self.first {
            self.first = top;
        } else if highlight >= self.first + MAX_ROWS {
            self.first = highlight + 1 - MAX_ROWS;
        }
    }

    /// The next row to choose from `from` in the direction `delta` (wrapping, over headings).
    fn step(&self, from: Option<usize>, delta: isize) -> Option<usize> {
        let count = self.rows.len() as isize;
        if count == 0 {
            return None;
        }
        let start = match (from, delta > 0) {
            (Some(index), _) => index as isize,
            (None, true) => -1,
            (None, false) => count,
        };
        (1..=count)
            .map(|step| (start + delta.signum() * step).rem_euclid(count) as usize)
            .find(|&index| self.rows[index].choice.is_some())
    }
}

/// What a key does to the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Not a key of the menu: it closes (as for the context menu).
    Other,
    /// Moved the highlight; the menu stays.
    Moved,
    /// Enter or Space on a row.
    Choose(Choice),
    /// Escape.
    Close,
}

/// Feeds a key to the menu.
pub fn key(state: &mut State, key: &Key, modifiers: Modifiers) -> Step {
    if modifiers.control() || modifiers.alt() || modifiers.logo() {
        return Step::Other;
    }
    let highlight = match key {
        Key::Named(Named::Escape) => return Step::Close,
        Key::Named(Named::ArrowDown) => state.step(state.highlight, 1),
        Key::Named(Named::ArrowUp) => state.step(state.highlight, -1),
        Key::Named(Named::Home) => state.step(None, 1),
        Key::Named(Named::End) => state.step(None, -1),
        Key::Named(Named::Enter | Named::Space) => {
            return match state
                .highlight
                .and_then(|index| state.rows.get(index))
                .and_then(|row| row.choice)
            {
                Some(choice) => Step::Choose(choice),
                None => Step::Other,
            };
        }
        _ => return Step::Other,
    };
    if highlight.is_none() {
        return Step::Other;
    }
    state.highlight = highlight;
    state.follow_highlight();
    Step::Moved
}

/// Moves the window of shown rows by `rows` (the mouse wheel), within the list.
pub fn scroll(state: &mut State, rows: i32) {
    let last = state.rows.len().saturating_sub(MAX_ROWS);
    let first = i64::try_from(state.first).unwrap_or(i64::MAX) + i64::from(rows);
    state.first = usize::try_from(first.max(0)).unwrap_or(0).min(last);
}

fn width() -> f32 {
    dim::menu_width().max(dim::scaled(340.0))
}

fn padding() -> f32 {
    dim::space_s()
}

/// The menu as a layer over the whole window; a click outside closes it.
pub fn overlay(state: &State, anim: f32) -> Element<'_, Message> {
    responsive(move |window: Size| {
        let count = state.rows.len();
        let shown_rows = profile_menu::visible(count, state.first);
        let shown = shown_rows.len();
        let height = shown as f32 * dim::menu_row_height() + 2.0 * padding();
        let x = state.position.x.min(window.width - width()).max(0.0);
        let y = state.position.y.min(window.height - height).max(0.0);
        let first = shown_rows.start;
        let list = column(
            shown_rows.map(|index| row_of(&state.rows[index], state.highlight == Some(index))),
        )
        .spacing(0)
        .width(Length::Fill);
        let list: Element<'_, Message> = if shown < count {
            row![list, profile_menu::scroll_bar(first, shown, count)]
                .spacing(dim::space_xxs())
                .into()
        } else {
            list.into()
        };
        let list =
            mouse_area(list).on_scroll(|delta| Message::Scroll(profile_menu::wheel_rows(delta)));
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

/// The check box of a member: a check mark in a filled box, or an empty box.
fn check_box<'a>(checked: bool) -> Element<'a, Message> {
    let t = theme::tokens();
    let side = dim::scaled(15.0);
    let mark: Element<'a, Message> = if checked {
        icons::icon(Glyph::Check, t.copper_text_strong, dim::scaled(11.0))
    } else {
        iced::widget::Space::new().into()
    };
    container(mark)
        .center(Length::Fixed(side))
        .style(move |_| container::Style {
            background: checked.then_some(iced::Background::Color(t.copper_soft)),
            border: iced::Border {
                color: if checked {
                    t.copper_border
                } else {
                    t.text_weak
                },
                width: dim::border_width(),
                radius: dim::radius_small().min(dim::scaled(4.0)).into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// One row: a heading in the weak colour, or a button with the broadcast icon (a check box
/// for a member), the label, the LIVE tag and the detail at the right.
fn row_of(row: &Row, highlighted: bool) -> Element<'_, Message> {
    let t = theme::tokens();
    let Some(choice) = row.choice else {
        return container(
            text(row.label.as_str())
                .size(dim::font_caption())
                .font(crate::fonts::UI_SEMIBOLD)
                .color(t.text_weak)
                .wrapping(text::Wrapping::None),
        )
        .padding([0.0, dim::scaled(10.0)])
        .center_y(Length::Fixed(dim::menu_row_height()))
        .width(Length::Fill)
        .into();
    };
    let mark = match row.checked {
        Some(checked) => check_box(checked),
        None => {
            let color = if choice == Choice::Stop {
                t.live_text
            } else {
                t.copper_text
            };
            icons::icon(Glyph::Broadcast, color, dim::scaled(15.0))
        }
    };
    let label_color = if row.checked == Some(false) {
        t.text_tertiary
    } else {
        t.text
    };
    let mut content = row![
        mark,
        text(row.label.as_str())
            .size(dim::font_ui())
            .color(label_color)
            .width(Length::Fill)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    if row.live {
        content = content.push(crate::guard::live_tag());
    }
    if !row.detail.is_empty() {
        content = content.push(
            text(row.detail.as_str())
                .size(dim::font_caption())
                .color(t.text_weak)
                .wrapping(text::Wrapping::None),
        );
    }
    button(container(content).center_y(Length::Fill))
        .on_press(Message::Choose(choice))
        .width(Length::Fill)
        .height(Length::Fixed(dim::menu_row_height()))
        .padding([0.0, dim::scaled(10.0)])
        .style(overlay::row_style(highlighted, dim::radius_button()))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(state: &mut State, named: Named) -> Step {
        key(state, &Key::Named(named), Modifiers::empty())
    }

    fn member(pane: PaneId, excluded: bool) -> Member {
        Member {
            pane,
            label: format!("web0{pane}"),
            detail: "web (1/2)".into(),
            live: pane == 2,
            excluded,
        }
    }

    fn choices(rows: &[Row]) -> Vec<Option<Choice>> {
        rows.iter().map(|row| row.choice).collect()
    }

    #[test]
    fn without_a_broadcast_the_menu_starts_one_for_the_tab_or_the_group() {
        let plain = Context {
            tab_panes: 3,
            ..Context::default()
        };
        let built = rows(&plain);
        assert_eq!(
            choices(&built),
            [
                Some(Choice::AllInTab),
                Some(Choice::Pick),
                Some(Choice::Click)
            ]
        );
        assert_eq!(built[1].label, "Choose panes…");
        assert_eq!(built[0].label, "To all panes in this tab");
        assert_eq!(built[0].detail, "3 panes");
        assert_eq!(default_row(&built), Some(0));
        let grouped = Context {
            tab_panes: 1,
            group_panes: Some(13),
            members: None,
            ..Context::default()
        };
        let built = rows(&grouped);
        assert_eq!(
            choices(&built),
            [
                Some(Choice::AllInTab),
                Some(Choice::AllInGroup),
                Some(Choice::Pick),
                Some(Choice::Click)
            ]
        );
        assert_eq!(built[0].detail, "1 pane");
        assert_eq!(built[1].detail, "13 panes");
        // Enter on the row the menu opens on does what the button did before: the group.
        let mut state = State::new(Point::ORIGIN, &grouped, None);
        assert_eq!(state.highlight, Some(1));
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::Choose(Choice::AllInGroup)
        );
    }

    #[test]
    fn with_a_broadcast_the_members_have_check_boxes_and_stop_is_the_default() {
        let context = Context {
            tab_panes: 2,
            group_panes: None,
            members: Some(vec![member(1, false), member(2, true), member(3, false)]),
            ..Context::default()
        };
        let built = rows(&context);
        assert_eq!(
            choices(&built),
            [
                None,
                Some(Choice::Toggle(1)),
                Some(Choice::Toggle(2)),
                Some(Choice::Toggle(3)),
                Some(Choice::Pick),
                Some(Choice::Click),
                Some(Choice::Save),
                Some(Choice::CopyHosts),
                Some(Choice::Stop)
            ]
        );
        assert_eq!(built[4].label, "Add more panes…");
        assert_eq!(built[6].label, "Save selection…");
        assert_eq!(built[7].label, "Copy host names");
        assert_eq!(built[0].label, "Broadcast to 2 of 3 panes");
        assert_eq!(
            built[1..4]
                .iter()
                .map(|row| row.checked)
                .collect::<Vec<_>>(),
            [Some(true), Some(false), Some(true)]
        );
        assert!(built[2].live && !built[1].live);
        let mut state = State::new(Point::ORIGIN, &context, Some(RingId(4)));
        assert_eq!(state.highlight, Some(8));
        assert_eq!(press(&mut state, Named::Enter), Step::Choose(Choice::Stop));
        // The keys skip the heading, wrapping in both directions.
        assert_eq!(press(&mut state, Named::Home), Step::Moved);
        assert_eq!(state.highlight, Some(1));
        assert_eq!(press(&mut state, Named::ArrowUp), Step::Moved);
        assert_eq!(state.highlight, Some(8), "wraps over the heading");
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(state.highlight, Some(1));
        assert_eq!(
            press(&mut state, Named::Space),
            Step::Choose(Choice::Toggle(1))
        );
        assert_eq!(press(&mut state, Named::End), Step::Moved);
        assert_eq!(state.highlight, Some(8));
        // After a toggle the highlight stays on the member's row.
        state.highlight = Some(2);
        let mut changed = context.clone();
        if let Some(members) = &mut changed.members {
            members[1].excluded = false;
        }
        state.refresh(&changed);
        assert_eq!(state.highlight, Some(2));
        assert_eq!(state.rows[0].label, "Broadcast to 3 of 3 panes");
        assert_eq!(state.rows[2].checked, Some(true));
        // Escape closes; other keys and shortcuts are not the menu's.
        assert_eq!(press(&mut state, Named::Escape), Step::Close);
        assert_eq!(press(&mut state, Named::Tab), Step::Other);
        assert_eq!(
            key(&mut state, &Key::Named(Named::ArrowDown), Modifiers::CTRL),
            Step::Other
        );
        // A highlight on a heading (none to choose) is no choice.
        state.highlight = Some(0);
        assert_eq!(press(&mut state, Named::Enter), Step::Other);
    }

    #[test]
    fn many_members_show_a_window_that_follows_the_highlight() {
        let members: Vec<Member> = (1..=40).map(|pane| member(pane, false)).collect();
        let context = Context {
            tab_panes: 12,
            group_panes: Some(40),
            members: Some(members),
            ..Context::default()
        };
        let mut state = State::new(Point::new(500.0, 40.0), &context, Some(RingId(1)));
        assert_eq!(state.rows.len(), 46);
        // It opens on "Stop broadcast", at the end: the window shows it.
        assert!(profile_menu::visible(46, state.first).contains(&45));
        // Home goes to the first member, and the window shows the heading above it too.
        assert_eq!(press(&mut state, Named::Home), Step::Moved);
        assert_eq!((state.highlight, state.first), (Some(1), 0));
        scroll(&mut state, 100);
        assert_eq!(state.first, 46 - MAX_ROWS);
        scroll(&mut state, -100);
        assert_eq!(state.first, 0);
        let _ = crate::view::measure_cell(14.0);
        let _ = overlay(&state, 1.0);
        state.highlight = None;
        let _ = overlay(&state, 0.5);
        let off = State::new(Point::ORIGIN, &Context::default(), None);
        let _ = overlay(&off, 1.0);
    }

    #[test]
    fn saved_selections_are_offered_without_a_broadcast() {
        let saved = |count: usize| Context {
            tab_panes: 2,
            saved: (0..count)
                .map(|i| Saved {
                    label: format!("sel{i}"),
                    detail: "2 open panes".into(),
                    live: i == 1,
                })
                .collect(),
            ..Context::default()
        };
        let built = rows(&saved(2));
        assert_eq!(
            choices(&built),
            [
                Some(Choice::AllInTab),
                Some(Choice::Pick),
                Some(Choice::Click),
                None,
                Some(Choice::Apply(0)),
                Some(Choice::Apply(1)),
                Some(Choice::Manage)
            ]
        );
        assert_eq!(built[3].label, "Saved selections");
        assert!(built[5].live && !built[4].live);
        assert_eq!(built[4].detail, "2 open panes");
        // Beyond eight the palette has them.
        let built = rows(&saved(11));
        assert_eq!(built.len(), 3 + 1 + MAX_SAVED_ROWS + 1 + 1);
        assert_eq!(built[12].label, "3 more in the palette");
        assert_eq!(built[12].choice, None);
        assert_eq!(default_row(&built), Some(0), "still the tab");
        // With a broadcast: no saved selections, but "Save selection…".
        let mut on = saved(2);
        on.members = Some(vec![member(1, false)]);
        let built = rows(&on);
        assert!(!built
            .iter()
            .any(|row| matches!(row.choice, Some(Choice::Apply(_)))));
        assert!(built.iter().any(|row| row.choice == Some(Choice::Save)));
        assert!(!rows(&saved(2))
            .iter()
            .any(|row| row.choice == Some(Choice::CopyHosts)));
    }

    #[test]
    fn recent_commands_are_offered_with_and_without_a_broadcast() {
        let recent: Vec<Recent> = (0..7)
            .map(|seq| Recent {
                label: format!("cmd{seq}"),
                detail: "19:49 · 6 hosts".into(),
                seq,
            })
            .collect();
        let off = Context {
            tab_panes: 2,
            recent: recent.clone(),
            ..Context::default()
        };
        let built = rows(&off);
        assert_eq!(built.len(), 3 + 1 + MAX_RECENT_ROWS);
        assert_eq!(built[3].label, "Recent commands");
        assert_eq!(built[3].choice, None);
        assert_eq!(built[4].choice, Some(Choice::Recall(0)));
        assert_eq!(built[4].detail, "19:49 · 6 hosts");
        assert_eq!(built[8].choice, Some(Choice::Recall(4)));
        assert_eq!(default_row(&built), Some(0));
        // With a broadcast they come before "Stop broadcast", which stays the default.
        let on = Context {
            members: Some(vec![member(1, false)]),
            ..off
        };
        let built = rows(&on);
        let stop = built.len() - 1;
        assert_eq!(built[stop].choice, Some(Choice::Stop));
        assert_eq!(built[stop - 1].choice, Some(Choice::Recall(4)));
        assert_eq!(built[stop - 6].label, "Recent commands");
        assert_eq!(default_row(&built), Some(stop));
        // A comparison to show: "Show last result" after "Save selection…".
        let with_result = Context {
            result: true,
            recent: Vec::new(),
            ..on.clone()
        };
        let built = rows(&with_result);
        let save = built
            .iter()
            .position(|row| row.choice == Some(Choice::Save))
            .unwrap();
        assert_eq!(built[save + 1].choice, Some(Choice::CopyHosts));
        assert_eq!(built[save + 2].choice, Some(Choice::ShowResult));
        assert_eq!(built[save + 2].label, "Show last result");
        assert!(!rows(&Context {
            result: true,
            ..Context::default()
        })
        .iter()
        .any(|row| row.choice == Some(Choice::ShowResult)));
        // An empty history: no heading.
        assert!(!rows(&Context::default())
            .iter()
            .any(|row| row.label == "Recent commands"));
    }

    #[test]
    fn its_texts_have_german_translations() {
        for source in [
            include_str!("broadcast_menu.rs"),
            include_str!("broadcast_app.rs"),
            include_str!("broadcast_pick.rs"),
            include_str!("broadcast_filter.rs"),
            include_str!("broadcast_saved.rs"),
            include_str!("broadcast_save.rs"),
            include_str!("settings_selections.rs"),
            include_str!("broadcast_history.rs"),
            include_str!("broadcast.rs"),
            include_str!("compare_app.rs"),
            include_str!("compare_card.rs"),
            include_str!("compare.rs"),
        ] {
            let source = crate::i18n::tests::join_call_lines(source);
            for part in source.split("tr(\"").skip(1) {
                let key = &part[..part.find('"').expect("closing quote")];
                assert!(
                    crate::i18n::tests::has_german(key),
                    "missing German text: {key}"
                );
            }
        }
    }
}
