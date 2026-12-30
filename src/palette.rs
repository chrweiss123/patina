// SPDX-License-Identifier: GPL-3.0-or-later
//! The command palette (Ctrl+Shift+P by default): one modal card with a search
//! field and a list of everything that can be run — actions, settings pages,
//! open tabs and saved host lists (see `palette_entries`).
//!
//! This module holds the palette's state and its pure rules (ranking, the
//! "recently used" order, moving the selection, scrolling) and the view. The app
//! opens it, passes keys and clicks to it and carries out the chosen entry's
//! [`Command`] after closing the palette, so an entry that opens another overlay works.

use crate::present_view::{span, text, text_input};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, responsive, rich_text, row, scrollable};
use iced::{Element, Length, Padding, Size};

use crate::fonts;
use crate::i18n::tr;
use crate::icons::{self, Glyph};
use crate::overlay::{self, CardKind, Place};
use crate::palette_entries::PaletteEntry;
use crate::palette_match;
use crate::picker;
use crate::settings_keys;
use crate::theme::{self, dim, PillKind};

/// Most rows visible at once; the list scrolls beyond.
pub const MAX_VISIBLE_ROWS: usize = 9;
/// Fewest rows kept visible in a small window.
const MIN_VISIBLE_ROWS: usize = 3;
/// Most rows listed (the best matches).
pub const MAX_ROWS: usize = 300;
/// Entries remembered as recently used.
pub const MRU_CAP: usize = 8;
/// Distance of the card from the top edge in design pixels.
const TOP: f32 = 72.0;
/// Room besides the list rows: search field, lines, footer, list padding (design pixels).
const CHROME: f32 = 150.0;

/// Messages of the palette's widgets.
#[derive(Clone, Debug)]
pub enum Msg {
    /// Text of the search field changed.
    Query(String),
    /// Click on a row (index into the shown rows).
    Click(usize),
    /// The list was scrolled to this offset.
    Scrolled(f32),
    /// A click beside the card.
    Close,
}

/// What a key does in the palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCommand {
    /// One row up or down; wraps around at the ends.
    Step(isize),
    /// A page up or down; stops at the ends.
    Page(isize),
    First,
    Last,
    Run,
    Close,
}

/// The palette's keys. Everything else belongs to the search field.
pub fn key_command(key: &Key, modifiers: Modifiers) -> Option<KeyCommand> {
    if modifiers.control() || modifiers.alt() {
        return None;
    }
    let Key::Named(named) = key else {
        return None;
    };
    Some(match named {
        Named::ArrowUp => KeyCommand::Step(-1),
        Named::ArrowDown => KeyCommand::Step(1),
        Named::Tab if modifiers.shift() => KeyCommand::Step(-1),
        Named::Tab => KeyCommand::Step(1),
        Named::PageUp => KeyCommand::Page(-1),
        Named::PageDown => KeyCommand::Page(1),
        Named::Home => KeyCommand::First,
        Named::End => KeyCommand::Last,
        Named::Enter => KeyCommand::Run,
        Named::Escape => KeyCommand::Close,
        _ => return None,
    })
}

/// The entries run most recently, newest first (kept in memory while Patina runs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mru(Vec<String>);

impl Mru {
    pub fn touch(&mut self, id: &str) {
        self.0.retain(|known| known != id);
        self.0.insert(0, id.to_owned());
        self.0.truncate(MRU_CAP);
    }

    #[cfg(test)]
    pub fn ids(&self) -> &[String] {
        &self.0
    }

    fn rank(&self, id: &str) -> Option<usize> {
        self.0.iter().position(|known| known == id)
    }
}

/// One shown row: an entry and the letters of its title to highlight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Index into the palette's entries.
    pub entry: usize,
    /// Character positions in the title that matched the query.
    pub highlight: Vec<usize>,
    /// Shown first because it was run recently (empty query only).
    pub recent: bool,
}

/// How many rows fit into a window of this size (3 to 9).
pub fn visible_rows(window: Size) -> usize {
    let room = window.height - dim::scaled(TOP + CHROME);
    ((room / picker::row_height()).floor().max(0.0) as usize)
        .clamp(MIN_VISIBLE_ROWS, MAX_VISIBLE_ROWS)
}

/// The open palette.
#[derive(Debug)]
pub struct State {
    /// Identifiers of the search field and the list (focus, scrolling).
    pub input_id: iced::widget::Id,
    pub list_id: iced::widget::Id,
    pub query: String,
    entries: Vec<PaletteEntry>,
    mru: Mru,
    rows: Vec<Row>,
    /// Index of the selected row.
    pub selected: usize,
    /// Scroll offset of the list.
    offset: f32,
    /// Rows that fit into the window.
    visible: usize,
    /// Only entries of this kind are offered (see `open_with_kind`).
    only: Option<crate::palette_entries::Kind>,
}

impl State {
    pub fn new(entries: Vec<PaletteEntry>, mru: &Mru, visible: usize) -> Self {
        let mut state = Self {
            input_id: iced::widget::Id::unique(),
            list_id: iced::widget::Id::unique(),
            query: String::new(),
            entries,
            mru: mru.clone(),
            rows: Vec::new(),
            selected: 0,
            offset: 0.0,
            visible: visible.clamp(MIN_VISIBLE_ROWS, MAX_VISIBLE_ROWS),
            only: None,
        };
        state.refilter();
        state
    }

    /// A palette that offers only the entries of one kind (the snippets, for "Snippets…"); the
    /// search, the keys and the recent list work as always, just on this shorter list.
    pub fn open_with_kind(
        entries: Vec<PaletteEntry>,
        mru: &Mru,
        visible: usize,
        kind: crate::palette_entries::Kind,
    ) -> Self {
        let mut state = Self::new(
            entries
                .into_iter()
                .filter(|entry| entry.kind == kind)
                .collect(),
            mru,
            visible,
        );
        state.only = Some(kind);
        state
    }

    /// The kind it was opened for (`open_with_kind`), if any.
    pub fn only(&self) -> Option<crate::palette_entries::Kind> {
        self.only
    }

    /// New entries for the open palette (the snippets for other panes shown or hidden): the
    /// kind it was opened for and the query stay, the selection starts at the top.
    pub fn replace_entries(&mut self, entries: Vec<PaletteEntry>) {
        self.entries = match self.only {
            Some(kind) => entries
                .into_iter()
                .filter(|entry| entry.kind == kind)
                .collect(),
            None => entries,
        };
        self.refilter();
        self.selected = 0;
        self.offset = 0.0;
    }

    #[cfg(test)]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The entry shown in row `index`.
    pub fn entry_at(&self, index: usize) -> Option<&PaletteEntry> {
        self.rows
            .get(index)
            .and_then(|row| self.entries.get(row.entry))
    }

    #[cfg(test)]
    pub fn selected_entry(&self) -> Option<&PaletteEntry> {
        self.entry_at(self.selected)
    }

    /// New query: the list is ranked again and the selection and scrolling start at the top.
    pub fn set_query(&mut self, query: String) {
        if query == self.query {
            return;
        }
        self.query = query;
        self.refilter();
        self.selected = 0;
        self.offset = 0.0;
    }

    pub fn set_visible(&mut self, visible: usize) {
        self.visible = visible.clamp(MIN_VISIBLE_ROWS, MAX_VISIBLE_ROWS);
    }

    /// Rows of the list that are on screen at once.
    fn shown_rows(&self) -> usize {
        self.rows.len().min(self.visible)
    }

    fn refilter(&mut self) {
        self.rows = if self.query.trim().is_empty() {
            self.unfiltered()
        } else {
            self.ranked()
        };
    }

    /// Without a query: the recently used entries first (newest first), then all the others in
    /// the order the entries were built (grouped by kind).
    fn unfiltered(&self) -> Vec<Row> {
        let mut recent: Vec<(usize, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| self.mru.rank(&entry.id).map(|rank| (rank, index)))
            .collect();
        recent.sort_unstable();
        let mut rows: Vec<Row> = recent
            .iter()
            .map(|(_, entry)| Row {
                entry: *entry,
                highlight: Vec::new(),
                recent: true,
            })
            .collect();
        rows.extend(
            (0..self.entries.len())
                .filter(|index| !recent.iter().any(|(_, entry)| entry == index))
                .map(|entry| Row {
                    entry,
                    highlight: Vec::new(),
                    recent: false,
                }),
        );
        rows.truncate(MAX_ROWS);
        rows
    }

    /// With a query: the matches, best first; equal scores keep the built order. Entries run
    /// recently get a small head start.
    fn ranked(&self) -> Vec<Row> {
        let mut found: Vec<(i32, usize, Vec<usize>)> = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let Some(found_match) =
                palette_match::best_match(&self.query, &entry.title, &entry.secondary_texts())
            else {
                continue;
            };
            let recent = self
                .mru
                .rank(&entry.id)
                .map_or(0, |rank| 2 * (MRU_CAP - rank) as i32);
            found.push((found_match.score + recent, index, found_match.positions));
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        found.truncate(MAX_ROWS);
        found
            .into_iter()
            .map(|(_, entry, highlight)| Row {
                entry,
                highlight,
                recent: false,
            })
            .collect()
    }

    /// Moves the selection by `delta` rows. `wrap`: past an end it continues at the
    /// other one; otherwise it stops there.
    pub fn move_selection(&mut self, delta: isize, wrap: bool) {
        let count = self.rows.len();
        if count == 0 {
            self.selected = 0;
            return;
        }
        let target = self.selected as isize + delta;
        self.selected = if wrap {
            target.rem_euclid(count as isize) as usize
        } else {
            target.clamp(0, count as isize - 1) as usize
        };
    }

    /// Carries out a navigation key; `Run` and `Close` are the app's.
    pub fn navigate(&mut self, command: KeyCommand) {
        let page = self.shown_rows().saturating_sub(1).max(1) as isize;
        match command {
            KeyCommand::Step(delta) => self.move_selection(delta, true),
            KeyCommand::Page(pages) => self.move_selection(pages * page, false),
            KeyCommand::First => self.selected = 0,
            KeyCommand::Last => self.selected = self.rows.len().saturating_sub(1),
            KeyCommand::Run | KeyCommand::Close => {}
        }
    }

    pub fn scrolled(&mut self, offset: f32) {
        self.offset = offset;
    }

    /// The range of rows the list builds: the visible ones with a screenful of margin on both sides
    /// (a fast scroll never shows an unbuilt row).
    fn built_rows(&self) -> (usize, usize) {
        let pitch = picker::row_height();
        let first_visible = (self.offset.max(0.0) / pitch).floor() as usize;
        let margin = self.visible.max(MIN_VISIBLE_ROWS);
        let first = first_visible.saturating_sub(margin).min(self.rows.len());
        let end = (first_visible + self.visible + margin)
            .min(self.rows.len())
            .max(first);
        (first, end)
    }

    /// The scroll offset that brings the selected row into view, if it is not.
    pub fn scroll_target(&self) -> Option<f32> {
        if self.rows.is_empty() {
            return None;
        }
        let pitch = picker::row_height();
        let height = self.shown_rows() as f32 * pitch;
        let top = self.selected as f32 * pitch;
        if top < self.offset {
            Some(top)
        } else if top + pitch > self.offset + height {
            Some((top + pitch - height).max(0.0))
        } else {
            None
        }
    }
}

/// The title as styled runs: matched letters in verdigris and medium weight; a dimmed entry
/// in the weakest text colour.
fn title_spans<'a>(
    title: &str,
    highlight: &[usize],
    dimmed: bool,
) -> Vec<iced::widget::text::Span<'a, (), iced::Font>> {
    let t = theme::tokens();
    let mut runs: Vec<(String, bool)> = Vec::new();
    for (index, c) in crate::present_view::shown(title).chars().enumerate() {
        let hit = highlight.binary_search(&index).is_ok();
        match runs.last_mut() {
            Some((run, flag)) if *flag == hit => run.push(c),
            _ => runs.push((c.to_string(), hit)),
        }
    }
    runs.into_iter()
        .map(|(run, hit)| {
            if hit {
                span(run).color(t.verdigris_text).font(fonts::UI_SEMIBOLD)
            } else if dimmed {
                span(run).color(t.text_weak)
            } else {
                span(run).color(t.text)
            }
        })
        .collect()
}

impl State {
    fn row_view(&self, index: usize, item: &Row) -> Element<'_, Msg> {
        let t = theme::tokens();
        let Some(entry) = self.entries.get(item.entry) else {
            return container(text("")).into();
        };
        let title = rich_text::<(), Msg, iced::Theme, iced::Renderer>(title_spans(
            &entry.title,
            &item.highlight,
            entry.dimmed,
        ))
        .size(dim::font_ui());
        let mut line = iced::widget::row![title]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        if let Some(hint) = &entry.hint {
            line = line.push(
                text(hint.as_str())
                    .size(dim::font_small())
                    .color(t.text_weak),
            );
        }
        line = line.push(iced::widget::space::horizontal());
        let tag = if item.recent {
            Some(tr("Recent"))
        } else {
            entry.kind.tag()
        };
        if let Some(tag) = tag {
            line = line.push(overlay::tag(tag, PillKind::Neutral));
        }
        if let Some(shortcut) = &entry.shortcut {
            let caps = row(settings_keys::key_parts(shortcut)
                .into_iter()
                .map(|part| settings_keys::key_cap(part, false)))
            .spacing(dim::space_xs());
            line = line.push(caps);
        }
        let entry_button = button(container(line).center_y(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fixed(dim::list_row_height()))
            .padding([0.0, dim::scaled(10.0)])
            .on_press(Msg::Click(index))
            .style(overlay::row_style(
                index == self.selected,
                dim::radius_button_large(),
            ));
        // The pitch of the rows (`picker::row_height()`) includes the gap below each.
        container(entry_button)
            .padding(Padding {
                bottom: picker::row_gap(),
                ..Padding::ZERO
            })
            .into()
    }

    fn header(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let placeholder = if self.only == Some(crate::palette_entries::Kind::Shortcut) {
            tr("Search shortcuts")
        } else {
            tr("Search commands, settings and tabs")
        };
        let search = text_input(placeholder, &self.query)
            .id(self.input_id.clone())
            .on_input(Msg::Query)
            .size(dim::font_heading())
            .padding(0)
            .width(Length::Fill)
            .style(overlay::bare_input_style);
        let line = row![
            icons::icon(Glyph::Search, t.verdigris_text, dim::scaled(18.0)),
            search
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        container(line)
            .padding([dim::scaled(14.0), dim::space_xl()])
            .width(Length::Fill)
            .into()
    }

    fn list(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let pitch = picker::row_height();
        if self.rows.is_empty() {
            let empty = container(
                text(tr("No results"))
                    .size(dim::font_ui())
                    .color(t.text_tertiary),
            )
            .padding(dim::space_xl());
            return container(empty)
                .height(Length::Fixed(2.0 * pitch))
                .width(Length::Fill)
                .into();
        }
        // Only the rows near the visible part are built; spacers of the same height stand in for the
        // rest (every redraw of the window rebuilds this list, up to 200 rows with styled titles).
        let (first, end) = self.built_rows();
        let spacer = |rows: usize| {
            iced::widget::space::vertical().height(Length::Fixed(rows as f32 * pitch))
        };
        let rows = column![spacer(first)]
            .extend(
                self.rows
                    .iter()
                    .enumerate()
                    .skip(first)
                    .take(end - first)
                    .map(|(index, item)| self.row_view(index, item)),
            )
            .push(spacer(self.rows.len() - end));
        scrollable(
            container(rows)
                .padding(Padding {
                    right: dim::space_l(),
                    ..Padding::ZERO
                })
                .width(Length::Fill),
        )
        .direction(theme::scroll_vertical())
        .id(self.list_id.clone())
        .on_scroll(|viewport| Msg::Scrolled(viewport.absolute_offset().y))
        .height(Length::Fixed(self.shown_rows() as f32 * pitch))
        .into()
    }

    fn panel(&self, width: f32, anim: f32) -> Element<'_, Msg> {
        let hints = row![
            overlay::key_hint("↑↓", tr("move")),
            overlay::key_hint("Enter", tr("run")),
            overlay::key_hint("Esc", tr("close"))
        ]
        .spacing(dim::scaled(14.0));
        let footer = container(hints)
            .padding([dim::scaled(10.0), dim::space_xl()])
            .width(Length::Fill)
            .style(overlay::footer_style(CardKind::Panel.radius()));
        let list = container(self.list()).padding([dim::space_s(), dim::space_m()]);
        let content = column![
            self.header(),
            overlay::divider(),
            list,
            overlay::divider(),
            footer
        ];
        overlay::card(content, CardKind::Panel, anim)
            .width(Length::Fixed(width))
            .into()
    }

    /// The modal palette over the whole window.
    pub fn view(&self, anim: f32) -> Element<'_, Msg> {
        responsive(move |window| {
            let width = dim::picker_width().min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
            overlay::modal(
                self.panel(width, anim),
                Place::Top(TOP),
                Some(Msg::Close),
                anim,
            )
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{Action, Keymap};
    use crate::palette_entries::{self, Command, ListInfo, Snapshot, TabInfo};
    use crate::settings_ui::Category;

    fn entries() -> Vec<PaletteEntry> {
        let keymap = Keymap::default();
        palette_entries::build(&Snapshot {
            keymap: &keymap,
            comfort: Default::default(),
            agents: Vec::new(),
            tabs: vec![
                TabInfo {
                    id: 1,
                    title: "bash".into(),
                    detail: None,
                    active: true,
                },
                TabInfo {
                    id: 2,
                    title: "web01".into(),
                    detail: Some("web01".into()),
                    active: false,
                },
            ],
            lists: vec![ListInfo {
                name: "DNS live".into(),
                hosts: 3,
            }],
            can_jump_prompts: true,
            has_selection: true,
            several_panes: true,
            maximised: false,
            bars: false,
            recording: Some(false),
            profiles: Vec::new(),
            snippets: Vec::new(),
            show_hidden_snippets: false,
            plugin_commands: Vec::new(),
            copy_markdown: false,
            copy_whole_block: false,
            can_jump_failed: false,
            block_table: false,
            automatic: false,
            block: None,
            pane_zoomed: false,
            broadcast: palette_entries::BroadcastState::default(),
            saved_selections: Vec::new(),
            broadcast_history: Vec::new(),
            tunnels: Vec::new(),
            vpn_profiles: Vec::new(),
            vpn_off: None,
            tmux: None,
            editor_history: None,
            shared_connection: None,
            host_docs: false,
            ssh_host: None,
            modules: Default::default(),
            watch: None,
            remote_devices: Vec::new(),
            several_windows: false,
            layouts: Vec::new(),
            workspaces: Default::default(),
            scheme: Default::default(),
            tab: Default::default(),
        })
    }

    fn state() -> State {
        State::new(entries(), &Mru::default(), MAX_VISIBLE_ROWS)
    }

    fn command(state: &State, index: usize) -> Command {
        state.entry_at(index).expect("a row").command.clone()
    }

    fn titles(state: &State) -> Vec<String> {
        (0..state.rows().len())
            .filter_map(|index| state.entry_at(index))
            .map(|entry| entry.title.clone())
            .collect()
    }

    #[test]
    fn without_a_query_everything_is_listed_grouped_by_kind() {
        let state = state();
        assert_eq!(state.rows().len(), entries().len());
        assert!(state
            .rows()
            .iter()
            .all(|row| !row.recent && row.highlight.is_empty()));
        let kinds: Vec<_> = (0..state.rows().len())
            .map(|index| state.entry_at(index).unwrap().kind)
            .collect();
        let mut sorted = kinds.clone();
        sorted.sort();
        assert_eq!(kinds, sorted);
        assert_eq!(command(&state, 0), Command::Action(Action::NewTab));
    }

    #[test]
    fn recently_used_entries_come_first_newest_first_and_only_once() {
        let mut mru = Mru::default();
        mru.touch("cmd:edit.paste");
        mru.touch("settings:Appearance");
        mru.touch("cmd:edit.paste");
        assert_eq!(mru.ids(), ["cmd:edit.paste", "settings:Appearance"]);
        let state = State::new(entries(), &mru, MAX_VISIBLE_ROWS);
        assert_eq!(command(&state, 0), Command::Action(Action::Paste));
        assert_eq!(
            command(&state, 1),
            Command::SettingsPage(Category::Appearance)
        );
        assert!(state.rows()[0].recent && state.rows()[1].recent && !state.rows()[2].recent);
        assert_eq!(state.rows().len(), entries().len(), "no entry twice");
        assert_eq!(
            state
                .rows()
                .iter()
                .filter(|row| state.entries[row.entry].id == "cmd:edit.paste")
                .count(),
            1
        );
        // Ids of entries that no longer exist are ignored.
        mru.touch("tab:99");
        let state = State::new(entries(), &mru, MAX_VISIBLE_ROWS);
        assert_eq!(state.rows().iter().filter(|row| row.recent).count(), 2);
    }

    #[test]
    fn the_memory_is_short() {
        let mut mru = Mru::default();
        for n in 0..20 {
            mru.touch(&format!("a{n}"));
        }
        assert_eq!(mru.ids().len(), MRU_CAP);
        assert_eq!(mru.ids()[0], "a19");
        mru.touch("a15");
        assert_eq!(mru.ids()[0], "a15");
        assert_eq!(mru.ids().len(), MRU_CAP);
    }

    #[test]
    fn a_query_ranks_the_best_match_first_and_highlights_it() {
        let mut state = state();
        state.set_query("new tab".into());
        assert_eq!(command(&state, 0), Command::Action(Action::NewTab));
        assert_eq!(state.rows()[0].highlight, [0, 1, 2, 4, 5, 6]);
        state.set_query("appear".into());
        assert_eq!(
            command(&state, 0),
            Command::SettingsPage(Category::Appearance)
        );
        state.set_query("dns".into());
        assert_eq!(command(&state, 0), Command::OpenHostList("DNS live".into()));
        // A tab is found by its title and its host.
        state.set_query("web01".into());
        assert_eq!(command(&state, 0), Command::SwitchTab(2));
        // Typing starts at the top again.
        state.move_selection(1, true);
        state.set_query("new".into());
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn titles_are_searchable_in_both_languages() {
        let mut state = state();
        // The titles are English here; the German ones are the alternative text.
        state.set_query("kopieren".into());
        assert_eq!(command(&state, 0), Command::Action(Action::Copy));
        assert!(
            state.rows()[0].highlight.is_empty(),
            "a match in the other language is not highlighted"
        );
        state.set_query("einstellungen darstellung".into());
        assert_eq!(
            command(&state, 0),
            Command::SettingsPage(Category::Appearance)
        );
    }

    #[test]
    fn no_match_is_an_empty_list() {
        let mut state = state();
        state.set_query("zzzzqq".into());
        assert!(state.rows().is_empty());
        assert!(state.selected_entry().is_none());
        state.navigate(KeyCommand::Step(1));
        state.navigate(KeyCommand::Last);
        state.navigate(KeyCommand::Page(1));
        assert_eq!(state.selected, 0);
        assert_eq!(state.scroll_target(), None);
        // Clearing the query brings everything back.
        state.set_query(String::new());
        assert_eq!(state.rows().len(), entries().len());
    }

    #[test]
    fn recent_entries_rank_a_little_higher_for_equal_matches() {
        let mut mru = Mru::default();
        // "Previous tab" and "Next tab" match "tab" about equally; the recent one wins the tie-ish.
        mru.touch("cmd:tab.prev");
        let mut state = State::new(entries(), &mru, MAX_VISIBLE_ROWS);
        state.set_query("tab".into());
        let first = titles(&state)
            .into_iter()
            .position(|title| title == "Previous tab")
            .unwrap();
        let second = titles(&state)
            .into_iter()
            .position(|title| title == "Next tab")
            .unwrap();
        assert!(first < second);
    }

    #[test]
    fn steps_wrap_pages_and_ends_clamp() {
        let mut state = state();
        let last = state.rows().len() - 1;
        state.navigate(KeyCommand::Step(-1));
        assert_eq!(state.selected, last, "up from the top wraps to the end");
        state.navigate(KeyCommand::Step(1));
        assert_eq!(state.selected, 0, "down from the end wraps to the top");
        state.navigate(KeyCommand::Step(1));
        assert_eq!(state.selected, 1);
        state.navigate(KeyCommand::Page(1));
        assert_eq!(state.selected, 1 + (MAX_VISIBLE_ROWS - 1));
        state.navigate(KeyCommand::Page(-1));
        assert_eq!(state.selected, 1);
        state.navigate(KeyCommand::Page(-1));
        assert_eq!(state.selected, 0, "a page up stops at the top");
        state.navigate(KeyCommand::Last);
        assert_eq!(state.selected, last);
        state.navigate(KeyCommand::Page(1));
        assert_eq!(state.selected, last, "a page down stops at the end");
        state.navigate(KeyCommand::First);
        assert_eq!(state.selected, 0);
        // With few matches a step wraps within them.
        state.set_query("zoom".into());
        let count = state.rows().len();
        assert!(count >= 3);
        state.navigate(KeyCommand::Step(-1));
        assert_eq!(state.selected, count - 1);
    }

    #[test]
    fn keys() {
        let none = Modifiers::empty();
        let key = |named| key_command(&Key::Named(named), none);
        assert_eq!(key(Named::ArrowDown), Some(KeyCommand::Step(1)));
        assert_eq!(key(Named::ArrowUp), Some(KeyCommand::Step(-1)));
        assert_eq!(key(Named::PageDown), Some(KeyCommand::Page(1)));
        assert_eq!(key(Named::PageUp), Some(KeyCommand::Page(-1)));
        assert_eq!(key(Named::Home), Some(KeyCommand::First));
        assert_eq!(key(Named::End), Some(KeyCommand::Last));
        assert_eq!(key(Named::Enter), Some(KeyCommand::Run));
        assert_eq!(key(Named::Escape), Some(KeyCommand::Close));
        assert_eq!(key(Named::Tab), Some(KeyCommand::Step(1)));
        assert_eq!(
            key_command(&Key::Named(Named::Tab), Modifiers::SHIFT),
            Some(KeyCommand::Step(-1))
        );
        // Typing, editing keys and chords are not the palette's.
        assert_eq!(key(Named::Backspace), None);
        assert_eq!(key(Named::Space), None);
        assert_eq!(key(Named::ArrowLeft), None);
        assert_eq!(key_command(&Key::Character("a".into()), none), None);
        assert_eq!(
            key_command(&Key::Named(Named::ArrowDown), Modifiers::CTRL),
            None
        );
        assert_eq!(key_command(&Key::Named(Named::Enter), Modifiers::ALT), None);
    }

    #[test]
    fn scrolling_keeps_the_selection_visible() {
        let mut state = state();
        let pitch = picker::row_height();
        assert_eq!(state.scroll_target(), None);
        state.move_selection(8, false);
        assert_eq!(
            state.scroll_target(),
            None,
            "the ninth row is still visible"
        );
        state.move_selection(1, false);
        assert_eq!(state.scroll_target(), Some(pitch));
        state.scrolled(5.0 * pitch);
        state.selected = 2;
        assert_eq!(
            state.scroll_target(),
            Some(2.0 * pitch),
            "scrolled past the selection: back up to it"
        );
        state.selected = 0;
        state.scrolled(0.0);
        // Wrapping to the end scrolls to the bottom.
        state.navigate(KeyCommand::Step(-1));
        let last = state.rows().len() as f32;
        assert_eq!(
            state.scroll_target(),
            Some(last * pitch - MAX_VISIBLE_ROWS as f32 * pitch)
        );
        // A smaller window shows fewer rows.
        state.set_visible(3);
        state.selected = 3;
        state.scrolled(0.0);
        assert_eq!(state.scroll_target(), Some(pitch));
    }

    #[test]
    fn only_rows_near_the_visible_part_are_built() {
        let many: Vec<PaletteEntry> = (0..200)
            .map(|n| PaletteEntry {
                dimmed: false,
                id: format!("action:{n}"),
                kind: crate::palette_entries::Kind::Action,
                title: format!("Entry {n}"),
                alt_title: None,
                hint: None,
                shortcut: None,
                command: Command::SettingsPage(Category::Appearance),
            })
            .collect();
        let mut state = State::new(many, &Mru::default(), MAX_VISIBLE_ROWS);
        assert_eq!(state.rows.len(), 200);
        let (first, end) = state.built_rows();
        assert_eq!(first, 0);
        assert!(
            (MAX_VISIBLE_ROWS..=2 * MAX_VISIBLE_ROWS + MIN_VISIBLE_ROWS).contains(&end),
            "{end}"
        );
        // At the end the last row is built, and not everything before it.
        state.navigate(KeyCommand::Last);
        let target = state
            .scroll_target()
            .expect("the last row is below the visible part");
        state.scrolled(target);
        let (first, end) = state.built_rows();
        assert_eq!(end, 200);
        assert!(first > 100 && 200 - first < 3 * MAX_VISIBLE_ROWS, "{first}");
        assert!(first <= state.selected && state.selected < end);
        // Every position of the list builds without leaving the selected row out.
        for step in 0..200 {
            state.selected = step;
            if let Some(target) = state.scroll_target() {
                state.scrolled(target);
            }
            let (first, end) = state.built_rows();
            assert!(
                first <= step && step < end,
                "row {step} is built ({first}..{end})"
            );
        }
        let _ = state.view(1.0);
    }

    #[test]
    fn visible_rows_follow_the_window_height() {
        assert_eq!(visible_rows(Size::new(960.0, 600.0)), MAX_VISIBLE_ROWS);
        assert_eq!(visible_rows(Size::new(960.0, 1600.0)), MAX_VISIBLE_ROWS);
        assert_eq!(visible_rows(Size::new(640.0, 360.0)), MIN_VISIBLE_ROWS);
        assert_eq!(visible_rows(Size::new(640.0, 0.0)), MIN_VISIBLE_ROWS);
        assert!(visible_rows(Size::new(640.0, 480.0)) >= MIN_VISIBLE_ROWS);
    }

    #[test]
    fn rows_are_capped() {
        let many: Vec<PaletteEntry> = (0..MAX_ROWS + 50)
            .map(|n| PaletteEntry {
                dimmed: false,
                id: format!("x:{n}"),
                kind: crate::palette_entries::Kind::Action,
                title: format!("Entry {n}"),
                alt_title: None,
                hint: None,
                shortcut: None,
                command: Command::SwitchTab(n as u64),
            })
            .collect();
        let mut state = State::new(many, &Mru::default(), MAX_VISIBLE_ROWS);
        assert_eq!(state.rows().len(), MAX_ROWS);
        state.set_query("entry".into());
        assert_eq!(state.rows().len(), MAX_ROWS);
    }

    #[test]
    fn title_runs_add_up_and_mark_the_matches() {
        let runs = title_spans("New tab", &[0, 1, 2, 5], false);
        let joined: String = runs.iter().map(|span| span.text.to_string()).collect();
        assert_eq!(joined, "New tab");
        assert_eq!(runs.len(), 4);
        assert!(runs[0].font.is_some() && runs[1].font.is_none() && runs[2].font.is_some());
        assert_eq!(title_spans("", &[], false).len(), 0);
        // Positions past the end do no harm.
        assert_eq!(title_spans("ab", &[7], false).len(), 1);
    }

    #[test]
    fn the_view_builds_in_every_scheme_and_at_other_scales() {
        use crate::colors::{self, Scheme};
        let cases = crate::schemes::all_cases();
        for (scheme, percent) in cases {
            colors::set_scheme(scheme);
            theme::dim::set_ui_scale(percent);
            let mut state = state();
            let _ = state.view(1.0);
            let _ = state.view(0.4);
            state.set_query("new".into());
            let _ = state.view(1.0);
            state.set_query("zzzzqq".into());
            let _ = state.view(1.0);
        }
        colors::set_scheme(Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }

    fn with_snippets() -> Vec<PaletteEntry> {
        let keymap = Keymap::default();
        palette_entries::build(&Snapshot {
            keymap: &keymap,
            comfort: Default::default(),
            agents: Vec::new(),
            tabs: vec![TabInfo {
                id: 1,
                title: "bash".into(),
                detail: None,
                active: true,
            }],
            lists: vec![ListInfo {
                name: "DNS live".into(),
                hosts: 3,
            }],
            can_jump_prompts: true,
            has_selection: true,
            several_panes: true,
            maximised: false,
            bars: false,
            recording: Some(false),
            profiles: Vec::new(),
            snippets: vec![
                palette_entries::SnippetInfo {
                    name: "Disk usage".into(),
                    hint: "df -h".into(),
                    ..Default::default()
                },
                palette_entries::SnippetInfo {
                    name: "Copy to host".into(),
                    hint: "scp {{file}}".into(),
                    ..Default::default()
                },
                palette_entries::SnippetInfo {
                    name: "Restart service".into(),
                    hint: String::new(),
                    ..Default::default()
                },
            ],
            show_hidden_snippets: false,
            plugin_commands: Vec::new(),
            copy_markdown: false,
            copy_whole_block: false,
            can_jump_failed: false,
            block_table: false,
            automatic: false,
            block: None,
            pane_zoomed: false,
            broadcast: palette_entries::BroadcastState::default(),
            saved_selections: Vec::new(),
            broadcast_history: Vec::new(),
            tunnels: Vec::new(),
            vpn_profiles: Vec::new(),
            vpn_off: None,
            tmux: None,
            editor_history: None,
            shared_connection: None,
            host_docs: false,
            ssh_host: None,
            modules: Default::default(),
            watch: None,
            remote_devices: Vec::new(),
            several_windows: false,
            layouts: Vec::new(),
            workspaces: Default::default(),
            scheme: Default::default(),
            tab: Default::default(),
        })
    }

    #[test]
    fn new_entries_keep_the_kind_and_the_query() {
        use crate::palette_entries::Kind;
        let mut state = State::open_with_kind(
            with_snippets(),
            &Mru::default(),
            MAX_VISIBLE_ROWS,
            Kind::Snippet,
        );
        state.set_query("disk".into());
        state.selected = 0;
        let mut entries = with_snippets();
        for entry in &mut entries {
            entry.dimmed = entry.kind == Kind::Snippet;
        }
        state.replace_entries(entries);
        assert_eq!(state.query, "disk");
        assert_eq!(state.selected, 0);
        let entry = state.selected_entry().expect("a match");
        assert_eq!((entry.title.as_str(), entry.dimmed), ("Disk usage", true));
        state.set_query(String::new());
        assert!((0..state.rows().len()).all(|i| state.entry_at(i).unwrap().kind == Kind::Snippet));
        // A palette with every kind keeps every kind.
        let mut all = State::new(with_snippets(), &Mru::default(), MAX_VISIBLE_ROWS);
        let count = all.rows().len();
        all.replace_entries(with_snippets());
        assert_eq!(all.rows().len(), count);
        // Rows of dimmed entries build.
        let _ = state.view(1.0);
    }

    #[test]
    fn the_snippet_palette_offers_only_snippets_and_searches_them() {
        use crate::palette_entries::Kind;
        let mut state = State::open_with_kind(
            with_snippets(),
            &Mru::default(),
            MAX_VISIBLE_ROWS,
            Kind::Snippet,
        );
        assert_eq!(
            titles(&state),
            ["Disk usage", "Copy to host", "Restart service"],
            "no actions, tabs or settings"
        );
        assert_eq!(
            command(&state, 0),
            Command::InsertSnippet("Disk usage".into())
        );
        // The query searches within them, also by hint.
        state.set_query("copy".into());
        assert_eq!(
            command(&state, 0),
            Command::InsertSnippet("Copy to host".into())
        );
        state.set_query("df".into());
        assert_eq!(
            command(&state, 0),
            Command::InsertSnippet("Disk usage".into())
        );
        // What is no snippet is not found, however well it matches.
        state.set_query("settings".into());
        assert!(titles(&state).is_empty());
        state.set_query("tab".into());
        assert!(titles(&state).iter().all(|title| !title.contains("bash")));
        // Recently used snippets come first without a query.
        let mut mru = Mru::default();
        mru.touch("snippet:Restart service");
        let state = State::open_with_kind(with_snippets(), &mru, MAX_VISIBLE_ROWS, Kind::Snippet);
        assert_eq!(titles(&state)[0], "Restart service");
        // The normal palette lists them among everything else.
        let all = State::new(with_snippets(), &Mru::default(), MAX_VISIBLE_ROWS);
        assert!(titles(&all).iter().any(|title| title == "Disk usage") && titles(&all).len() > 10);
        // No snippets: an empty list, not a crash.
        let none =
            State::open_with_kind(Vec::new(), &Mru::default(), MAX_VISIBLE_ROWS, Kind::Snippet);
        assert!(titles(&none).is_empty());
    }

    #[test]
    fn german_entries_exist() {
        use crate::i18n::{set_language, Lang};
        set_language(Lang::De);
        assert_eq!(tr("No results"), "Keine Ergebnisse");
        assert_eq!(tr("Recent"), "Zuletzt");
        assert_eq!(tr("Command palette"), "Befehlspalette");
        let keymap = Keymap::default();
        let built = palette_entries::build(&Snapshot {
            keymap: &keymap,
            comfort: Default::default(),
            agents: Vec::new(),
            tabs: Vec::new(),
            lists: vec![ListInfo {
                name: "L".into(),
                hosts: 2,
            }],
            can_jump_prompts: false,
            has_selection: false,
            several_panes: false,
            maximised: false,
            bars: false,
            recording: Some(false),
            profiles: Vec::new(),
            snippets: Vec::new(),
            show_hidden_snippets: false,
            plugin_commands: Vec::new(),
            copy_markdown: false,
            copy_whole_block: false,
            can_jump_failed: false,
            block_table: false,
            automatic: false,
            block: None,
            pane_zoomed: false,
            broadcast: palette_entries::BroadcastState::default(),
            saved_selections: Vec::new(),
            broadcast_history: Vec::new(),
            tunnels: Vec::new(),
            vpn_profiles: Vec::new(),
            vpn_off: None,
            tmux: None,
            editor_history: None,
            shared_connection: None,
            host_docs: false,
            ssh_host: None,
            modules: Default::default(),
            watch: None,
            remote_devices: Vec::new(),
            several_windows: false,
            layouts: Vec::new(),
            workspaces: Default::default(),
            scheme: Default::default(),
            tab: Default::default(),
        });
        let page = built
            .iter()
            .find(|entry| entry.command == Command::SettingsPage(Category::Appearance))
            .unwrap();
        assert_eq!(page.title, "Einstellungen: Darstellung");
        assert_eq!(page.alt_title.as_deref(), Some("Settings: Appearance"));
        let list = built
            .iter()
            .find(|entry| entry.kind == crate::palette_entries::Kind::HostList)
            .unwrap();
        assert_eq!(list.title, "Hostliste öffnen: L");
        set_language(Lang::En);
    }
}
