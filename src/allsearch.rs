// SPDX-License-Identifier: GPL-3.0-or-later
//! Search in all panes (Ctrl+Shift+G or the palette): one card with a search field and the
//! matches of every pane of every window, grouped by pane, with their line; Enter jumps there
//! and opens that pane's search on the match.
//!
//! The search runs on a worker thread, a moment after the last key (`DEBOUNCE`); it locks one
//! pane at a time, for one scan, as the pane's own search does, and stops early when the query
//! changed meanwhile. The matches are bounded (`MAX_PER_PANE`, `MAX_TOTAL`), only kept while
//! the card is open and never logged.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{
    button, column, container, responsive, rich_text, row, scrollable, span, text, text_input,
};
use iced::{Element, Length, Padding, Size, Task};

use crate::fonts;
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::keymap::Action;
use crate::overlay::{self, CardKind, Place};
use crate::palette::KeyCommand;
use crate::picker;
use crate::search::{self, Spot};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind};
use crate::tip;
use crate::Message;

/// Fewest characters searched for (one letter would match nearly every line).
pub const MIN_QUERY_CHARS: usize = 2;
/// Most matches listed of one pane.
pub const MAX_PER_PANE: usize = 500;
/// Most matches listed in all.
pub const MAX_TOTAL: usize = 2000;
/// Longest text shown of a match's line.
pub const PREVIEW_CHARS: usize = 120;
/// How long after the last key the search starts.
pub const DEBOUNCE: Duration = Duration::from_millis(150);
/// Distance of the card from the top edge in design pixels.
const TOP: f32 = 72.0;
/// Width of the line numbers in the list (design pixels).
const LINE_WIDTH: f32 = 56.0;

/// A pane to search, with what names it in the list.
pub struct Target<T> {
    pub pane: PaneId,
    /// "Window 2 · 3: tab · pane" (window and tab number only where there are several; cleaned,
    /// one line).
    pub label: String,
    pub term: Arc<FairMutex<Term<T>>>,
}

/// One match.
#[derive(Clone, Debug)]
pub struct Hit {
    /// Counted from 1 at the top of the pane's scrollback, when it was found.
    pub line: usize,
    /// The text around it (see `search::preview`) and where the match is in it (characters).
    pub preview: String,
    pub range: Range<usize>,
    pub spot: Spot,
}

/// The matches of one pane.
#[derive(Clone, Debug)]
pub struct Group {
    pub pane: PaneId,
    pub label: String,
    pub hits: Vec<Hit>,
}

/// The matches of one search.
#[derive(Clone, Debug, Default)]
pub struct Results {
    pub generation: u64,
    pub groups: Vec<Group>,
    pub total: usize,
    /// Not every match is listed (a limit was reached).
    pub truncated: bool,
}

/// Searches `targets` one after the other; `None` once `latest` is no longer `generation`
/// (the query changed: these results are not wanted any more).
pub fn search<T>(
    targets: Vec<Target<T>>,
    query: &str,
    case_sensitive: bool,
    generation: u64,
    latest: &AtomicU64,
) -> Option<Results> {
    let mut results = Results {
        generation,
        ..Results::default()
    };
    for target in targets {
        if latest.load(Ordering::Relaxed) != generation {
            return None;
        }
        let left = MAX_TOTAL - results.total;
        if left == 0 {
            results.truncated = true;
            break;
        }
        let limit = MAX_PER_PANE.min(left);
        // Locked for this pane's scan only.
        let term = target.term.lock();
        let (found, more) = search::find_limited(&term, query, case_sensitive, limit);
        results.truncated |= more;
        let top = term.grid().topmost_line().0;
        let hits: Vec<Hit> = found
            .into_iter()
            .map(|found| {
                let (preview, range) = search::preview(&term, &found, PREVIEW_CHARS);
                Hit {
                    line: usize::try_from(found.start.line - top + 1).unwrap_or(1),
                    preview,
                    range,
                    spot: Spot::take(&term, found),
                }
            })
            .collect();
        drop(term);
        if hits.is_empty() {
            continue;
        }
        results.total += hits.len();
        results.groups.push(Group {
            pane: target.pane,
            label: target.label,
            hits,
        });
    }
    Some(results)
}

/// A row of the list: the name of a pane, or one of its matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Pane(usize),
    Hit(usize, usize),
}

/// Messages of the card's widgets.
#[derive(Clone, Debug)]
pub enum Msg {
    Query(String),
    ToggleCase,
    /// A match was clicked (index into the rows).
    Click(usize),
    Scrolled(f32),
    /// A click beside the card.
    Close,
}

/// The open card.
pub struct State {
    pub input_id: iced::widget::Id,
    pub list_id: iced::widget::Id,
    pub query: String,
    pub case_sensitive: bool,
    /// Counts the queries; a search whose number is not the latest is dropped.
    pub generation: Arc<AtomicU64>,
    pub results: Option<Arc<Results>>,
    rows: Vec<Row>,
    /// Index into `rows` (always a match, when there is one).
    pub selected: usize,
    offset: f32,
    visible: usize,
}

impl State {
    pub fn new(visible: usize) -> Self {
        Self {
            input_id: iced::widget::Id::unique(),
            list_id: iced::widget::Id::unique(),
            query: String::new(),
            case_sensitive: false,
            generation: Arc::new(AtomicU64::new(0)),
            results: None,
            rows: Vec::new(),
            selected: 0,
            offset: 0.0,
            visible,
        }
    }

    pub fn set_visible(&mut self, visible: usize) {
        self.visible = visible;
    }

    /// Whether the query is long enough to search.
    pub fn searchable(&self) -> bool {
        self.query.trim().chars().count() >= MIN_QUERY_CHARS
    }

    /// New text in the field (or another case): the number of the search to start after the
    /// pause, `None` if there is nothing to search (the list empties).
    pub fn set_query(&mut self, query: &str) -> Option<u64> {
        self.query = query.chars().take(search::MAX_QUERY_CHARS).collect();
        self.restart()
    }

    pub fn toggle_case(&mut self) -> Option<u64> {
        self.case_sensitive = !self.case_sensitive;
        self.restart()
    }

    fn restart(&mut self) -> Option<u64> {
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        if !self.searchable() {
            self.results = None;
            self.rows.clear();
            self.selected = 0;
            return None;
        }
        Some(generation)
    }

    /// Whether the search `generation` is the one wanted now.
    pub fn wanted(&self, generation: u64) -> bool {
        self.searchable() && self.generation.load(Ordering::Relaxed) == generation
    }

    /// Whether a search is still running for the text in the field.
    pub fn searching(&self) -> bool {
        self.searchable()
            && self
                .results
                .as_ref()
                .is_none_or(|results| !self.wanted(results.generation))
    }

    /// The results of a search; kept only if it is the latest one.
    pub fn done(&mut self, results: Arc<Results>) {
        if !self.wanted(results.generation) {
            return;
        }
        self.rows = results
            .groups
            .iter()
            .enumerate()
            .flat_map(|(group, found)| {
                std::iter::once(Row::Pane(group))
                    .chain((0..found.hits.len()).map(move |hit| Row::Hit(group, hit)))
            })
            .collect();
        self.results = Some(results);
        self.selected = self.first_hit().unwrap_or(0);
        self.offset = 0.0;
    }

    #[cfg(test)]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    fn first_hit(&self) -> Option<usize> {
        self.rows.iter().position(|row| matches!(row, Row::Hit(..)))
    }

    /// The match of row `index` with its pane.
    pub fn hit_at(&self, index: usize) -> Option<(&Group, &Hit)> {
        let Row::Hit(group, hit) = *self.rows.get(index)? else {
            return None;
        };
        let group = self.results.as_ref()?.groups.get(group)?;
        Some((group, group.hits.get(hit)?))
    }

    /// Moves the selection by `delta` matches (the pane rows are skipped). `wrap`: past an end
    /// it continues at the other one.
    pub fn move_selection(&mut self, delta: isize, wrap: bool) {
        let hits: Vec<usize> = (0..self.rows.len())
            .filter(|index| matches!(self.rows[*index], Row::Hit(..)))
            .collect();
        if hits.is_empty() {
            return;
        }
        let at = hits
            .iter()
            .position(|index| *index == self.selected)
            .unwrap_or(0) as isize;
        let count = hits.len() as isize;
        let target = if wrap {
            (at + delta).rem_euclid(count)
        } else {
            (at + delta).clamp(0, count - 1)
        };
        self.selected = hits[target as usize];
    }

    pub fn navigate(&mut self, command: KeyCommand) {
        let page = self.visible.saturating_sub(1).max(1) as isize;
        match command {
            KeyCommand::Step(delta) => self.move_selection(delta, true),
            KeyCommand::Page(pages) => self.move_selection(pages * page, false),
            KeyCommand::First => self.move_selection(isize::MIN / 2, false),
            KeyCommand::Last => self.move_selection(isize::MAX / 2, false),
            KeyCommand::Run | KeyCommand::Close => {}
        }
    }

    pub fn scrolled(&mut self, offset: f32) {
        self.offset = offset;
    }

    fn shown_rows(&self) -> usize {
        self.rows.len().min(self.visible).max(1)
    }

    /// The scroll offset that brings the selected row (and the pane row above a first match)
    /// into view, if it is not.
    pub fn scroll_target(&self) -> Option<f32> {
        if self.rows.is_empty() {
            return None;
        }
        let pitch = picker::row_height();
        let height = self.shown_rows() as f32 * pitch;
        let top = self.selected.saturating_sub(1) as f32 * pitch;
        let bottom = (self.selected + 1) as f32 * pitch;
        if top < self.offset {
            Some(top)
        } else if bottom > self.offset + height {
            Some((bottom - height).max(0.0))
        } else {
            None
        }
    }

    /// The text under the field.
    fn status(&self) -> String {
        if !self.searchable() {
            return fill(
                tr("Type at least {count} characters"),
                &[("count", &MIN_QUERY_CHARS.to_string())],
            );
        }
        if self.searching() {
            return tr("Searching…").to_owned();
        }
        let Some(results) = &self.results else {
            return String::new();
        };
        if results.total == 0 {
            return tr("No matches").to_owned();
        }
        let template = match (results.total, results.groups.len()) {
            (1, _) => tr("One match"),
            (_, 1) => tr("{count} matches in one pane"),
            _ => tr("{count} matches in {panes} panes"),
        };
        let text = fill(
            template,
            &[
                ("count", &results.total.to_string()),
                ("panes", &results.groups.len().to_string()),
            ],
        );
        if results.truncated {
            format!("{text} · {}", tr("more are not listed"))
        } else {
            text
        }
    }

    fn header(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let search = text_input(tr("Search in all panes…"), &self.query)
            .id(self.input_id.clone())
            .on_input(Msg::Query)
            .size(dim::font_heading())
            .padding(0)
            .width(Length::Fill)
            .style(overlay::bare_input_style);
        let case = button(
            container(text("Aa").size(dim::font_small()).font(fonts::UI_SEMIBOLD))
                .center_y(Length::Fill),
        )
        .padding([0.0, dim::space_m()])
        .height(Length::Fixed(dim::scaled(30.0)))
        .on_press(Msg::ToggleCase)
        .style(theme::button_style_with_radius(
            if self.case_sensitive {
                ButtonKind::Soft
            } else {
                ButtonKind::Ghost
            },
            dim::scaled(7.0),
        ));
        let line = row![
            icons::icon(Glyph::Search, t.verdigris_text, dim::scaled(18.0)),
            search,
            tip::tip(
                case,
                tip::with_key("Match case", "Alt+C"),
                tip::Position::Bottom
            ),
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        let status = text(self.status())
            .size(dim::font_small())
            .color(t.text_tertiary);
        container(column![line, status].spacing(dim::space_xs()))
            .padding([dim::scaled(12.0), dim::space_xl()])
            .width(Length::Fill)
            .into()
    }

    fn row_view(&self, index: usize, item: Row) -> Element<'_, Msg> {
        let t = theme::tokens();
        let Some(results) = &self.results else {
            return container(text("")).into();
        };
        let pitch_padding = Padding {
            bottom: picker::row_gap(),
            ..Padding::ZERO
        };
        match item {
            Row::Pane(group) => {
                let label = results
                    .groups
                    .get(group)
                    .map_or("", |group| group.label.as_str());
                let label = container(
                    text(label)
                        .size(dim::font_small())
                        .font(fonts::UI_MEDIUM)
                        .color(t.text_secondary)
                        .wrapping(iced::widget::text::Wrapping::None),
                )
                .padding([0.0, dim::scaled(10.0)])
                .center_y(Length::Fixed(dim::list_row_height()))
                .width(Length::Fill);
                container(label).padding(pitch_padding).into()
            }
            Row::Hit(group, hit) => {
                let Some(hit) = results.groups.get(group).and_then(|g| g.hits.get(hit)) else {
                    return container(text("")).into();
                };
                let chars: Vec<char> = hit.preview.chars().collect();
                let part = |range: Range<usize>| -> String {
                    chars[range.start.min(chars.len())..range.end.min(chars.len())]
                        .iter()
                        .collect()
                };
                let spans = vec![
                    span(part(0..hit.range.start)).color(t.text),
                    span(part(hit.range.clone())).color(t.verdigris_text),
                    span(part(hit.range.end..chars.len())).color(t.text),
                ];
                let preview = rich_text::<(), Msg, iced::Theme, iced::Renderer>(spans)
                    .size(dim::font_ui())
                    .font(fonts::TERMINAL_FONT)
                    .wrapping(iced::widget::text::Wrapping::None);
                let line = row![
                    container(
                        text(hit.line.to_string())
                            .size(dim::font_small())
                            .color(t.text_tertiary)
                    )
                    .width(Length::Fixed(dim::scaled(LINE_WIDTH))),
                    container(preview).width(Length::Fill).clip(true),
                ]
                .spacing(dim::space_m())
                .align_y(iced::Alignment::Center);
                let entry = button(container(line).center_y(Length::Fill))
                    .width(Length::Fill)
                    .height(Length::Fixed(dim::list_row_height()))
                    .padding([0.0, dim::scaled(10.0)])
                    .on_press(Msg::Click(index))
                    .style(overlay::row_style(
                        index == self.selected,
                        dim::radius_button_large(),
                    ));
                container(entry).padding(pitch_padding).into()
            }
        }
    }

    fn list(&self) -> Element<'_, Msg> {
        let pitch = picker::row_height();
        if self.rows.is_empty() {
            return iced::widget::space::vertical()
                .height(Length::Fixed(pitch))
                .into();
        }
        // Only the rows near the visible part are built (thousands of matches stay cheap).
        let first_visible = (self.offset.max(0.0) / pitch).floor() as usize;
        let margin = self.visible.max(3);
        let first = first_visible.saturating_sub(margin).min(self.rows.len());
        let end = (first_visible + self.visible + margin)
            .min(self.rows.len())
            .max(first);
        let spacer = |rows: usize| {
            iced::widget::space::vertical().height(Length::Fixed(rows as f32 * pitch))
        };
        let rows = column![spacer(first)]
            .extend(
                self.rows[first..end]
                    .iter()
                    .enumerate()
                    .map(|(offset, item)| self.row_view(first + offset, *item)),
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
            overlay::key_hint("Enter", tr("go to")),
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

    /// The modal card over the whole window.
    pub fn view(&self, anim: f32) -> Element<'_, Msg> {
        responsive(move |window| {
            let width =
                (dim::picker_width() * 1.3).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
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

/// Longest name of a pane in the list, in characters.
const LABEL_CHARS: usize = 80;

/// The card in the app: opening, typing, the search on a worker thread and the jump.
impl crate::App {
    /// Opens the card (or closes it, when it is open).
    pub(crate) fn toggle_all_search(&mut self) -> Task<Message> {
        if self.w.all_search.take().is_some() {
            return self.focus_search();
        }
        self.w.palette = None;
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.tab_menu = None;
        let visible =
            crate::palette::visible_rows(Size::new(self.w.window_width, self.w.window_height));
        let state = State::new(visible);
        let input = state.input_id.clone();
        self.w.all_search = Some(state);
        iced::widget::operation::focus(input)
    }

    /// Keys while the card is open; none of them reaches a shell. `captured`: the search field
    /// has already handled the key (typed text, Escape).
    pub(crate) fn all_search_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
        captured: bool,
    ) -> Task<Message> {
        let action = self.keymap.action_for(key, modifiers, text);
        let Some(state) = self.w.all_search.as_mut() else {
            return Task::none();
        };
        if is_case_key(key, modifiers) {
            let next = state.toggle_case();
            return self.all_search_later(next);
        }
        if let Some(command) = crate::palette::key_command(key, modifiers) {
            match command {
                KeyCommand::Run => {
                    let selected = state.selected;
                    return self.all_search_jump(selected);
                }
                KeyCommand::Close => {
                    self.w.all_search = None;
                    return self.focus_search();
                }
                navigation => state.navigate(navigation),
            }
            return self.all_search_scroll();
        }
        match action {
            Some(Action::SearchAllPanes) => {
                self.w.all_search = None;
                self.focus_search()
            }
            Some(action @ (Action::ZoomIn | Action::ZoomOut | Action::ZoomReset)) => {
                self.run_action(action)
            }
            // Typing while the field has lost the focus (after a click elsewhere): back into it.
            _ if !captured && !matches!(key, Key::Named(_)) => {
                iced::widget::operation::focus(state.input_id.clone())
            }
            _ => Task::none(),
        }
    }

    pub(crate) fn all_search_message(&mut self, message: Msg) -> Task<Message> {
        // The field first enters Alt+C as the character "c"; that does not count as input.
        let alt_held = self.modifiers.alt();
        let Some(state) = self.w.all_search.as_mut() else {
            return Task::none();
        };
        match message {
            Msg::Query(query) => {
                if alt_held {
                    return Task::none();
                }
                let next = state.set_query(&query);
                state.scrolled(0.0);
                let list = state.list_id.clone();
                return Task::batch([
                    iced::widget::operation::scroll_to(
                        list,
                        iced::widget::operation::AbsoluteOffset { x: 0.0, y: 0.0 },
                    ),
                    self.all_search_later(next),
                ]);
            }
            Msg::ToggleCase => {
                let next = state.toggle_case();
                let input = state.input_id.clone();
                return Task::batch([
                    self.all_search_later(next),
                    iced::widget::operation::focus(input),
                ]);
            }
            Msg::Click(index) => return self.all_search_jump(index),
            Msg::Scrolled(offset) => state.scrolled(offset),
            Msg::Close => {
                self.w.all_search = None;
                return self.focus_search();
            }
        }
        Task::none()
    }

    /// Starts the search `generation` after the pause (if it is still wanted then).
    fn all_search_later(&self, generation: Option<u64>) -> Task<Message> {
        let Some(generation) = generation else {
            return Task::none();
        };
        let key = self.w.key;
        Task::perform(
            crate::updater::blocking(|| std::thread::sleep(DEBOUNCE)),
            move |_| Message::For(key, Box::new(Message::AllSearchRun(generation))),
        )
    }

    /// The pause is over: searches all panes on a worker thread.
    pub(crate) fn all_search_run(&mut self, generation: u64) -> Task<Message> {
        let Some(state) = &self.w.all_search else {
            return Task::none();
        };
        if !state.wanted(generation) {
            return Task::none();
        }
        let (query, case_sensitive) = (state.query.clone(), state.case_sensitive);
        let latest = Arc::clone(&state.generation);
        let targets = self.all_search_targets();
        let key = self.w.key;
        Task::perform(
            crate::updater::blocking(move || {
                search(targets, &query, case_sensitive, generation, &latest)
            }),
            move |results| {
                Message::For(
                    key,
                    Box::new(Message::AllSearchDone(results.ok().flatten().map(Arc::new))),
                )
            },
        )
    }

    pub(crate) fn all_search_done(&mut self, results: Option<Arc<Results>>) {
        if let (Some(state), Some(results)) = (self.w.all_search.as_mut(), results) {
            state.done(results);
        }
    }

    /// Every pane of every window (the hidden dropdown's too), those of this window first.
    pub(crate) fn all_search_targets(&self) -> Vec<Target<crate::session::Listener>> {
        let shown = self.shown_keys();
        let numbered = shown.len() > 1;
        let mut keys = self.window_keys();
        keys.sort_by_key(|key| *key != self.w.key);
        let mut targets = Vec::new();
        for key in keys {
            let Some(win) = self.win(key) else {
                continue;
            };
            let window = if win.dropdown {
                Some(tr("Dropdown").to_owned())
            } else if numbered {
                shown.iter().position(|shown| *shown == key).map(|index| {
                    fill(
                        tr("Window {number}"),
                        &[("number", &(index + 1).to_string())],
                    )
                })
            } else {
                None
            };
            let tabs = win.tabs.len();
            for (number, tab) in win.tabs.iter().enumerate() {
                let tab_label = if tabs > 1 {
                    format!(
                        "{}: {}",
                        number + 1,
                        Self::tab_label(tab, self.settings.extras.tab_name_from_host)
                    )
                } else {
                    Self::tab_label(tab, self.settings.extras.tab_name_from_host)
                };
                let several = tab.panes.len() > 1;
                for (_, pane) in tab.panes.iter() {
                    let mut parts: Vec<String> = window.iter().cloned().collect();
                    parts.push(tab_label.clone());
                    if several {
                        parts.push(
                            pane.name
                                .clone()
                                .or_else(|| pane.host.clone())
                                .filter(|name| !name.is_empty())
                                .or_else(|| (!pane.title.is_empty()).then(|| pane.title.clone()))
                                .unwrap_or_else(|| format!("#{}", pane.id)),
                        );
                    }
                    let label = crate::urlhost::truncate_middle(
                        &crate::cleantext::one_line(&parts.join(" · ")),
                        LABEL_CHARS,
                    );
                    targets.push(Target {
                        pane: pane.id,
                        label,
                        term: Arc::clone(&pane.session.term),
                    });
                }
            }
        }
        targets
    }

    /// Scrolls the list so that the selected match is visible.
    fn all_search_scroll(&mut self) -> Task<Message> {
        let Some(state) = self.w.all_search.as_mut() else {
            return Task::none();
        };
        let Some(offset) = state.scroll_target() else {
            return Task::none();
        };
        state.scrolled(offset);
        iced::widget::operation::scroll_to(
            state.list_id.clone(),
            iced::widget::operation::AbsoluteOffset { x: 0.0, y: offset },
        )
    }

    /// Goes to the match in row `index`: its window, tab and pane, whose search opens on it.
    pub(crate) fn all_search_jump(&mut self, index: usize) -> Task<Message> {
        let Some(state) = self.w.all_search.as_ref() else {
            return Task::none();
        };
        let Some((group, hit)) = state.hit_at(index) else {
            // Nothing there (no matches yet): the card stays open.
            return Task::none();
        };
        let (pane, query, case_sensitive, spot) = (
            group.pane,
            state.query.clone(),
            state.case_sensitive,
            hit.spot.clone(),
        );
        self.w.all_search = None;
        let from = self.w.key;
        let Some(owner) = self.owner_of(pane) else {
            self.add_notice(tr("The pane of this match is closed.").to_owned());
            return self.focus_search();
        };
        let mut tasks = Vec::new();
        if owner != from {
            if self.win(owner).is_some_and(crate::Win::hidden) {
                tasks.push(self.show_dropdown(owner, None));
            } else {
                self.make_acting(owner);
                if let Some(id) = self.w.window {
                    if crate::startup::on_wayland() {
                        // Wayland gives the focus to another window only with a token of the
                        // desktop: the window asks for attention instead.
                        tasks.push(iced::window::request_user_attention(
                            id,
                            Some(iced::window::UserAttention::Informational),
                        ));
                        self.add_notice(tr("The match is in another Patina window.").to_owned());
                    } else {
                        tasks.push(iced::window::gain_focus(id));
                        self.focus_new_window(owner);
                    }
                }
            }
        }
        let Some((tab, handle)) = self.locate(pane) else {
            self.make_acting(from);
            return Task::batch(tasks);
        };
        if tab != self.w.active {
            self.select_tab(tab);
            self.tab_shown();
        }
        self.set_focus(handle);
        self.finish_tab_rename(true);
        self.w.input_line_focused = false;
        if self.focused().rename.is_some() {
            self.cancel_rename(pane);
        }
        let pane = self.focused_mut();
        let mut term = pane.session.term.lock();
        let search = pane
            .search
            .get_or_insert_with(|| crate::search::SearchState::new(term.grid().display_offset()));
        search.open_at(&query, case_sensitive, &spot, &mut term);
        let field = search.id.clone();
        drop(term);
        pane.cache.clear();
        tasks.push(iced::widget::operation::focus(field));
        if owner != from {
            // The update ends in the window it began in; this one's strip shows the tab now.
            tasks.push(self.scroll_active_tab_into_view());
            self.make_acting(from);
        }
        Task::batch(tasks)
    }
}

/// Alt+C: the case toggle (the field takes every other typed key).
pub fn is_case_key(key: &Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("c"))
        && modifiers.alt()
        && !modifiers.control()
        && !modifiers.shift()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::{term_with, Quiet};

    fn target(pane: PaneId, text: &str) -> Target<Quiet> {
        Target {
            pane,
            label: format!("pane {pane}"),
            term: Arc::new(FairMutex::new(term_with(5, 40, text))),
        }
    }

    #[test]
    fn every_pane_is_searched_with_lines_and_previews() {
        let latest = AtomicU64::new(7);
        let results = search(
            vec![
                target(1, "nothing here\r\n"),
                target(2, "first\r\nan error here\r\nERROR again\r\n"),
            ],
            "error",
            false,
            7,
            &latest,
        )
        .unwrap();
        assert_eq!(results.total, 2);
        assert_eq!(
            results.groups.len(),
            1,
            "panes without matches are left out"
        );
        let group = &results.groups[0];
        assert_eq!(group.pane, 2);
        assert_eq!(group.hits[0].line, 2);
        assert_eq!(group.hits[0].preview, "an error here");
        assert_eq!(group.hits[0].range, 3..8);
        assert_eq!(group.hits[1].line, 3);
        assert!(!results.truncated);
        // Case sensitive.
        let exact = search(
            vec![target(3, "ERROR error\r\n")],
            "ERROR",
            true,
            7,
            &latest,
        )
        .unwrap();
        assert_eq!(exact.total, 1);
    }

    #[test]
    fn a_search_that_is_no_longer_wanted_stops() {
        let latest = AtomicU64::new(8);
        assert!(search(vec![target(1, "abc\r\n")], "ab", false, 7, &latest).is_none());
    }

    #[test]
    fn the_matches_are_bounded_per_pane_and_in_all() {
        let latest = AtomicU64::new(1);
        let many = "ab ".repeat(13);
        let pane = |id| Target {
            pane: id,
            label: String::new(),
            term: Arc::new(FairMutex::new(term_with(
                5,
                40,
                &format!("{many}\r\n").repeat(60),
            ))),
        };
        let results = search((1..=6).map(pane).collect(), "ab", false, 1, &latest).unwrap();
        assert!(results.truncated);
        assert_eq!(results.groups[0].hits.len(), MAX_PER_PANE);
        assert_eq!(results.total, MAX_TOTAL);
        assert_eq!(results.groups.len(), MAX_TOTAL / MAX_PER_PANE);
    }

    fn results(generation: u64, hits: &[usize]) -> Arc<Results> {
        let term = term_with(3, 20, "xx\r\n");
        let found = search::find_all(&term, "xx", false).0[0];
        let hit = Hit {
            line: 1,
            preview: "xx".into(),
            range: 0..2,
            spot: Spot::take(&term, found),
        };
        Arc::new(Results {
            generation,
            groups: hits
                .iter()
                .enumerate()
                .map(|(index, &count)| Group {
                    pane: index as PaneId,
                    label: String::new(),
                    hits: vec![hit.clone(); count],
                })
                .collect(),
            total: hits.iter().sum(),
            ..Results::default()
        })
    }

    #[test]
    fn short_queries_search_nothing_and_old_results_are_dropped() {
        let mut state = State::new(9);
        assert_eq!(state.set_query("a"), None);
        assert!(!state.searching());
        let first = state.set_query("ab").unwrap();
        assert!(state.searching());
        let second = state.set_query("abc").unwrap();
        state.done(results(first, &[1]));
        assert!(state.results.is_none(), "an old search is dropped");
        state.done(results(second, &[2, 1]));
        assert!(!state.searching());
        assert_eq!(
            state.rows(),
            [
                Row::Pane(0),
                Row::Hit(0, 0),
                Row::Hit(0, 1),
                Row::Pane(1),
                Row::Hit(1, 0)
            ]
        );
        assert_eq!(state.selected, 1);
        assert!(state.status().contains('3'));
        let next = state.toggle_case().unwrap();
        assert!(state.case_sensitive && next > second);
    }

    #[test]
    fn the_selection_moves_over_matches_only() {
        let mut state = State::new(9);
        let generation = state.set_query("xx").unwrap();
        state.done(results(generation, &[2, 1]));
        state.move_selection(1, true);
        assert_eq!(state.selected, 2);
        state.move_selection(1, true);
        assert_eq!(state.selected, 4, "the pane row is skipped");
        state.move_selection(1, true);
        assert_eq!(state.selected, 1, "wraps around");
        state.navigate(KeyCommand::Last);
        assert_eq!(state.selected, 4);
        state.navigate(KeyCommand::First);
        assert_eq!(state.selected, 1);
        assert!(state.hit_at(0).is_none() && state.hit_at(4).is_some());
    }

    mod app {
        use super::super::*;
        use crate::keymap::Action;
        use crate::windows::WinKey;
        use crate::App;
        use alacritty_terminal::tty::Shell;
        use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

        fn app() -> App {
            let shell = Shell::new("/bin/sh".to_owned(), Vec::new());
            let mut app = App::with_shell(Some(shell)).0;
            app.w.window = Some(iced::window::Id::unique());
            app
        }

        /// Puts `text` into the screen of pane `id` as if its program wrote it.
        fn write(app: &App, id: PaneId, text: &str) {
            let pane = app.any_pane(id).expect("pane");
            let mut term = pane.session.term.lock();
            let mut parser: Processor<StdSyncHandler> = Processor::new();
            parser.advance(&mut *term, text.as_bytes());
        }

        fn focused_pane(app: &App) -> PaneId {
            app.focused().id
        }

        /// Types `query` into the open card of the acting window and runs its search at once
        /// (as the worker would after the pause), answering through the window's key.
        fn query(app: &mut App, query: &str) {
            let key = app.w.key;
            let _ = app.update(Message::For(
                key,
                Box::new(Message::AllSearch(Msg::Query(query.into()))),
            ));
            let state = app.win(key).unwrap().all_search.as_ref().unwrap();
            let generation = state.generation.load(Ordering::Relaxed);
            let latest = Arc::clone(&state.generation);
            let (text, case) = (state.query.clone(), state.case_sensitive);
            let targets = app.all_search_targets();
            let results = search(targets, &text, case, generation, &latest);
            let _ = app.update(Message::For(
                key,
                Box::new(Message::AllSearchDone(results.map(Arc::new))),
            ));
        }

        fn row_of(app: &App, key: WinKey, pane: PaneId) -> usize {
            let state = app.win(key).unwrap().all_search.as_ref().unwrap();
            (0..state.rows().len())
                .find(|index| {
                    state
                        .hit_at(*index)
                        .is_some_and(|(group, _)| group.pane == pane)
                })
                .expect("a match of that pane")
        }

        #[test]
        fn every_window_and_the_hidden_dropdown_are_searched_and_a_match_is_opened() {
            let mut app = app();
            let first = app.w.key;
            let one = focused_pane(&app);
            write(&app, one, "zq-alpha in the first window\r\n");
            let _ = app.run_action(Action::NewTab);
            let other_tab = focused_pane(&app);
            write(&app, other_tab, "zq-alpha in a second tab\r\n");
            app.select_tab(0);
            let _ = app.open_window(None);
            let second = app.current;
            assert_ne!(second, first);
            let two = app.win(second).unwrap().focused().id;
            write(&app, two, "nothing\r\nzq-alpha in window two\r\n");
            let tab = app.fresh_tab(None).unwrap();
            let dropdown = app.add_hidden_dropdown(vec![tab], 0);
            let three = app.win(dropdown).unwrap().focused().id;
            write(&app, three, "zq-alpha in the dropdown\r\n");
            app.make_current(first);
            app.make_acting(first);

            let _ = app.run_action(Action::SearchAllPanes);
            query(&mut app, "zq-alpha");
            let state = app.w.all_search.as_ref().unwrap();
            let results = state.results.as_ref().expect("results");
            assert_eq!(results.total, 4);
            let panes: Vec<PaneId> = results.groups.iter().map(|group| group.pane).collect();
            assert_eq!(panes[..2], [one, other_tab], "this window first");
            assert!(panes.contains(&two) && panes.contains(&three));
            let label = |pane| {
                results
                    .groups
                    .iter()
                    .find(|group| group.pane == pane)
                    .unwrap()
                    .label
                    .clone()
            };
            assert!(label(one).starts_with("Window 1 · 1: "), "{}", label(one));
            assert!(
                label(other_tab).starts_with("Window 1 · 2: "),
                "{}",
                label(other_tab)
            );
            assert!(label(two).starts_with("Window 2 · "), "{}", label(two));
            assert!(label(three).starts_with("Dropdown · "), "{}", label(three));
            let hit = &results.groups[2..]
                .iter()
                .find(|group| group.pane == two)
                .unwrap()
                .hits[0];
            assert_eq!(hit.preview, "zq-alpha in window two");

            // The match in the second tab: that tab is shown, its search is open on it.
            let row = row_of(&app, first, other_tab);
            let _ = app.update(Message::AllSearch(Msg::Click(row)));
            assert!(app.w.all_search.is_none());
            assert_eq!(app.w.active, 1);
            assert_eq!(app.focused().id, other_tab);
            let search = app.focused().search.as_ref().expect("its search is open");
            assert_eq!(search.query, "zq-alpha");
            assert_eq!(search.matches.len(), 1);
            assert_eq!(search.current, Some(0));

            // The match in another window: there its pane's search opens.
            let _ = app.run_action(Action::SearchAllPanes);
            query(&mut app, "zq-alpha");
            let row = row_of(&app, first, two);
            let _ = app.update(Message::AllSearch(Msg::Click(row)));
            let win = app.win(second).unwrap();
            assert_eq!(win.focused().id, two);
            assert!(win.focused().search.is_some());
            if crate::startup::on_wayland() {
                assert!(app.notices.iter().any(|notice| notice.contains("another")));
            } else {
                assert_eq!(app.current, second);
            }

            // The hidden dropdown window shows for its match.
            app.make_current(first);
            app.make_acting(first);
            let _ = app.run_action(Action::SearchAllPanes);
            query(&mut app, "zq-alpha");
            let row = row_of(&app, first, three);
            let _ = app.update(Message::AllSearch(Msg::Click(row)));
            let win = app.win(dropdown).unwrap();
            assert!(!win.hidden(), "the dropdown window is shown");
            assert!(win.focused().search.is_some());
        }

        #[test]
        fn a_match_of_a_closed_pane_only_tells_so() {
            let mut app = app();
            let one = focused_pane(&app);
            write(&app, one, "zq-gone here\r\n");
            let _ = app.run_action(Action::SearchAllPanes);
            let state = app.w.all_search.as_mut().unwrap();
            let generation = state.set_query("zq-gone").unwrap();
            let latest = Arc::clone(&state.generation);
            let mut targets = app.all_search_targets();
            targets[0].pane = 9_999;
            let results = search(targets, "zq-gone", false, generation, &latest).unwrap();
            app.w.all_search.as_mut().unwrap().done(Arc::new(results));
            let _ = app.update(Message::AllSearch(Msg::Click(1)));
            assert!(app.w.all_search.is_none());
            assert!(app
                .notices
                .iter()
                .any(|notice| notice == "The pane of this match is closed."));
            assert!(app.focused().search.is_none());
        }

        #[test]
        fn answers_for_a_window_that_is_gone_are_dropped() {
            let mut app = app();
            let _ = app.run_action(Action::SearchAllPanes);
            let before = app
                .w
                .all_search
                .as_ref()
                .unwrap()
                .generation
                .load(Ordering::Relaxed);
            let _ = app.update(Message::For(
                WinKey(4242),
                Box::new(Message::AllSearch(Msg::Query("zz".into()))),
            ));
            let state = app.w.all_search.as_ref().unwrap();
            assert_eq!(state.query, "");
            assert_eq!(state.generation.load(Ordering::Relaxed), before);
        }
    }
}
