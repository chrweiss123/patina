// SPDX-License-Identifier: GPL-3.0-or-later
//! The table view: a card over the window with the output of a command block as a table or a
//! tree (the model is `table.rs`). A text field filters the rows (any cell), a click on a
//! column header sorts by it (again: the other way), and the shown rows, filtered and sorted,
//! are copied as CSV or Markdown.
//!
//! Only the first rows are drawn (`MAX_DRAWN_CELLS` cells, at most `MAX_DRAWN_ROWS` rows) so a
//! large output does not make the window slow; the filter and the copies cover every row
//! read. Cells are drawn on one line and cut after `MAX_CELL_CHARS` characters.
//!
//! The keys: the filter field has them when the card opens; Tab moves through the field, the
//! column headers and the buttons, Enter and Space press the focused one, Escape closes the
//! card (also from the field). Nothing here reaches a shell.

use crate::present_view::{text, text_input};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, scrollable, Id};
use iced::{Element, Length, Padding, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::i18n::{count_text, fill, tr};
use crate::overlay::{self, CardKind, Place};
use crate::table::{self, Model, Sort};
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{cleantext, fonts};

/// The most cells drawn.
pub const MAX_DRAWN_CELLS: usize = 4000;
/// The most rows drawn.
pub const MAX_DRAWN_ROWS: usize = 300;
/// Characters of a cell drawn before it is cut.
pub const MAX_CELL_CHARS: usize = 60;
/// Characters of the command shown under the title.
const COMMAND_CHARS: usize = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Filter(String),
    /// Sort by this column: up first, then the other way.
    Sort(usize),
    CopyCsv,
    CopyMarkdown,
    Close,
}

/// The open table view.
#[derive(Debug)]
pub struct State {
    /// The block's command, on one line.
    pub command: String,
    pub model: Model,
    pub filter: String,
    pub sort: Option<Sort>,
    /// The rows shown, in order (see `table::shown_rows`).
    pub shown: Vec<usize>,
    /// What the last copy did ("Copied 3 rows as CSV.").
    pub note: Option<String>,
    pub scroll_id: Id,
    pub focus: focus::Ring,
}

/// The id of the filter field (the card opens with the keys in it).
pub fn filter_id() -> Id {
    Id::new("table-view-filter")
}

impl State {
    /// The view of `model` for the block that ran `command`, every row shown in its order, the
    /// keys in the filter field.
    pub fn new(command: &str, model: Model) -> Self {
        let shown = (0..model.rows.len()).collect();
        Self {
            command: cleantext::one_line_max(command, COMMAND_CHARS),
            model,
            filter: String::new(),
            sort: None,
            shown,
            note: None,
            scroll_id: Id::unique(),
            focus: focus::Ring::starting_at(0),
        }
    }

    fn refresh(&mut self) {
        self.shown = table::shown_rows(&self.model, &self.filter, self.sort);
        self.note = None;
    }

    pub fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.refresh();
    }

    /// Sorts by `column`: up, or the other way when it is sorted by it already. A tree keeps
    /// its order.
    pub fn sort_by(&mut self, column: usize) {
        if self.model.is_tree() || column >= self.model.columns.len() {
            return;
        }
        self.sort = Some(Sort {
            column,
            descending: self
                .sort
                .is_some_and(|sort| sort.column == column && !sort.descending),
        });
        self.refresh();
    }

    /// The shown rows as CSV or Markdown, and the note saying so. `guard`: the CSV copy is
    /// protected against spreadsheet formulas (`table::formula_guard`); Markdown is not opened
    /// in spreadsheets and stays as it is.
    pub fn copy(&mut self, markdown: bool, guard: bool) -> String {
        let (copied, note) = if markdown {
            (
                table::to_markdown(&self.model, &self.shown),
                count_text(
                    self.shown.len(),
                    "Copied 1 row as Markdown.",
                    "Copied {count} rows as Markdown.",
                ),
            )
        } else {
            (
                table::to_csv(&self.model, &self.shown, guard),
                count_text(
                    self.shown.len(),
                    "Copied 1 row as CSV.",
                    "Copied {count} rows as CSV.",
                ),
            )
        };
        self.note = Some(note);
        copied
    }

    /// Feeds a key: Escape closes the card; Tab moves between the controls (into the field
    /// too), Enter and Space press the focused one. The message to handle, and what to do with
    /// the iced focus.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        if matches!(key, Key::Named(Named::Escape)) {
            return (Some(Msg::Close), Task::none());
        }
        let slots = focus::slots(Scope::Table);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::Table, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }

    /// How many of the shown rows are drawn.
    fn drawn(&self) -> usize {
        let per_row = self.model.columns.len().max(1);
        self.shown
            .len()
            .min(MAX_DRAWN_ROWS)
            .min((MAX_DRAWN_CELLS / per_row).max(1))
    }
}

/// "web-01 (shown cut)": a cell on one line, cut after `MAX_CELL_CHARS` characters.
fn cell_text(cell: &str) -> String {
    cleantext::one_line_max(cell, MAX_CELL_CHARS)
}

fn cell<'a>(label: String) -> Element<'a, Msg> {
    text(label)
        .size(dim::font_small())
        .font(fonts::TERMINAL_FONT)
        .color(theme::tokens().text)
        .wrapping(text::Wrapping::None)
        .into()
}

/// The header of column `index`: a button that sorts by it, with an arrow while it does.
/// A tree's headers are plain text.
fn header<'a>(state: &State, index: usize) -> Element<'a, Msg> {
    let name = cell_text(&state.model.columns[index]);
    if state.model.is_tree() {
        return text(name)
            .size(dim::font_small())
            .font(fonts::UI_SEMIBOLD)
            .color(theme::tokens().text_secondary)
            .into();
    }
    let label = match state.sort {
        Some(sort) if sort.column == index && sort.descending => format!("{name} ↓"),
        Some(sort) if sort.column == index => format!("{name} ↑"),
        _ => name,
    };
    focus::control(
        overlay::compact_action(label, ButtonKind::Ghost, Some(Msg::Sort(index))),
        Spec::press(Some(Msg::Sort(index))),
        dim::radius_button(),
    )
}

/// The drawn rows as a table (a tree indents each node's name in its path column).
fn grid<'a>(state: &'a State) -> Element<'a, Msg> {
    let model = &state.model;
    let drawn: Vec<usize> = state.shown[..state.drawn()].to_vec();
    let columns = (0..model.columns.len()).map(|index| {
        iced::widget::table::column(
            header(state, index),
            move |row: usize| -> Element<'a, Msg> {
                match model.tree.get(row) {
                    Some(node) if index == 0 => container(cell(cell_text(&node.name)))
                        .padding(Padding {
                            left: f32::from(node.depth) * dim::space_l(),
                            ..Padding::ZERO
                        })
                        .into(),
                    _ => cell(cell_text(&model.rows[row][index])),
                }
            },
        )
    });
    iced::widget::table(columns, drawn)
        .padding_x(dim::space_s())
        .padding_y(dim::space_xs())
        .separator(1.0)
        .into()
}

/// What is said under the table: a filter that hides every row, rows beyond what is drawn,
/// rows or columns beyond the limits.
fn notes(state: &State) -> Vec<String> {
    let mut notes = Vec::new();
    if state.shown.is_empty() {
        notes.push(tr("No row matches the filter.").to_owned());
    } else if state.drawn() < state.shown.len() {
        notes.push(fill(
            tr("The first {drawn} of {count} rows are shown; the filter and the copies cover all of them."),
            &[
                ("drawn", &state.drawn().to_string()),
                ("count", &state.shown.len().to_string()),
            ],
        ));
    }
    if state.model.cut {
        notes.push(fill(
            tr("Only the first {rows} rows and {columns} columns were read."),
            &[
                ("rows", &table::MAX_ROWS.to_string()),
                ("columns", &table::MAX_COLUMNS.to_string()),
            ],
        ));
    }
    notes
}

/// "12 rows" or "3 of 12 rows".
fn count_label(state: &State) -> String {
    let total = state.model.rows.len();
    if state.shown.len() == total {
        count_text(total, "1 row", "{count} rows")
    } else {
        fill(
            tr("{shown} of {count} rows"),
            &[
                ("shown", &state.shown.len().to_string()),
                ("count", &total.to_string()),
            ],
        )
    }
}

fn button<'a>(label: &str, kind: ButtonKind, message: Msg) -> Element<'a, Msg> {
    focus::control(
        overlay::action(label.to_owned(), kind, Some(message.clone())),
        Spec::press(Some(message)),
        dim::radius_button_large(),
    )
}

fn panel<'a>(state: &'a State, width: f32, list_height: f32, anim: f32) -> Element<'a, Msg> {
    let content = focus::scoped(Scope::Table, state.focus.shown(), || {
        let kind = if state.model.is_tree() {
            tr("Tree")
        } else {
            tr("Table")
        };
        let head = row![
            overlay::title_sized(tr("Table view"), dim::font_title()),
            overlay::pill(
                &format!("{} · {kind}", state.model.format.label()),
                PillKind::Neutral
            ),
            iced::widget::space::horizontal(),
            text(count_label(state))
                .size(dim::font_small())
                .color(theme::tokens().text_weak),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        let command = text(state.command.clone())
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(theme::tokens().text_tertiary)
            .wrapping(text::Wrapping::None);
        let field = text_input(tr("Filter rows…"), &state.filter)
            .id(filter_id())
            .on_input(Msg::Filter)
            .size(dim::font_ui())
            .padding(dim::scaled(8.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        let field = focus::control(field, Spec::text(filter_id()), dim::radius_button());
        let grid = scrollable(container(grid(state)).padding(Padding {
            right: dim::space_xl(),
            bottom: dim::space_l(),
            ..Padding::ZERO
        }))
        .direction(iced::widget::scrollable::Direction::Both {
            vertical: theme::scrollbar(),
            horizontal: theme::scrollbar(),
        })
        .style(theme::scrollbar_style)
        .id(state.scroll_id.clone())
        .width(Length::Fill);
        let grid = overlay::inset(grid)
            .padding(dim::space_s())
            .width(Length::Fill)
            .max_height(list_height);
        let mut body = column![head, command, field, grid].spacing(dim::space_m());
        for note in notes(state) {
            body = body.push(overlay::hint(note));
        }
        let mut buttons = row![overlay::key_hint("Esc", tr("close"))]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        if let Some(note) = &state.note {
            buttons = buttons.push(
                text(note.clone())
                    .size(dim::font_small())
                    .color(theme::tokens().text_secondary),
            );
        }
        buttons = buttons
            .push(iced::widget::space::horizontal())
            .push(button(
                tr("Copy as CSV"),
                ButtonKind::Secondary,
                Msg::CopyCsv,
            ))
            .push(button(
                tr("Copy as Markdown"),
                ButtonKind::Secondary,
                Msg::CopyMarkdown,
            ))
            .push(button(tr("Close"), ButtonKind::Primary, Msg::Close));
        column![body, buttons].spacing(dim::scaled(18.0))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// The modal card over the whole window.
pub fn view(state: &State, anim: f32) -> Element<'_, Msg> {
    responsive(move |window| {
        let width = dim::scaled(960.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let list_height = (window.height - dim::scaled(2.0 * 40.0 + 260.0)).max(dim::scaled(120.0));
        overlay::modal(
            panel(state, width, list_height, anim),
            Place::Center,
            Some(Msg::Close),
            anim,
        )
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_language, Lang};

    fn state(text: &str) -> State {
        State::new(
            "kubectl get pods -o json",
            table::parse(text).expect("a table"),
        )
    }

    #[test]
    fn sorting_goes_up_then_down_and_the_filter_keeps_it() {
        let mut state = state("name,size\nb,10\na,9\nc,100\n");
        state.sort_by(1);
        assert_eq!(state.shown, [1, 0, 2]);
        state.sort_by(1);
        assert_eq!(
            state.sort,
            Some(Sort {
                column: 1,
                descending: true
            })
        );
        assert_eq!(state.shown, [2, 0, 1]);
        state.sort_by(0);
        assert_eq!(state.shown, [1, 0, 2]);
        state.set_filter("b".into());
        assert_eq!(state.shown, [0]);
        state.sort_by(7);
        assert_eq!(state.shown, [0]);
    }

    #[test]
    fn copies_cover_the_shown_rows_and_say_so() {
        set_language(Lang::En);
        let mut state = state("name,size\nb,10\na,9\nc,100\n");
        state.set_filter("a".into());
        assert_eq!(state.copy(false, true), "name,size\na,9\n");
        assert_eq!(state.note.as_deref(), Some("Copied 1 row as CSV."));
        state.set_filter(String::new());
        assert_eq!(state.note, None);
        assert!(state
            .copy(true, true)
            .starts_with("| name | size |\n| --- | --- |\n| b | 10 |"));
        assert_eq!(state.note.as_deref(), Some("Copied 3 rows as Markdown."));
    }

    #[test]
    fn a_tree_is_never_sorted() {
        let mut state = state("{\"b\":1,\"a\":{\"c\":2}}");
        state.sort_by(0);
        assert_eq!(state.sort, None);
        assert_eq!(state.shown, [0, 1, 2]);
    }

    #[test]
    fn escape_closes_and_tab_moves_the_focus() {
        let mut state = state("a,b\n1,2\n");
        let (message, _) = state.key(&Key::Named(Named::Escape), Modifiers::empty());
        assert_eq!(message, Some(Msg::Close));
        let (message, _) = state.key(&Key::Named(Named::ArrowDown), Modifiers::empty());
        assert_eq!(message, None);
    }

    #[test]
    fn only_a_bounded_part_is_drawn() {
        set_language(Lang::En);
        let rows: String = (0..1000).map(|i| format!("{i},x\n")).collect();
        let state = state(&format!("n,v\n{rows}"));
        assert_eq!(state.drawn(), MAX_DRAWN_ROWS);
        let notes = notes(&state);
        assert_eq!(
            notes,
            ["The first 300 of 1000 rows are shown; the filter and the copies cover all of them."]
        );
        let header: Vec<String> = (0..80).map(|i| format!("c{i}")).collect();
        let line = header.join(",");
        let wide = format!("{line}\n{}", format!("{line}\n").repeat(200));
        let state = State::new("x", table::parse(&wide).unwrap());
        assert_eq!(state.drawn(), MAX_DRAWN_CELLS / 80);
        assert_eq!(
            cell_text(&"y".repeat(100)).chars().count(),
            MAX_CELL_CHARS + 1
        );
    }

    #[test]
    fn the_view_builds_in_both_languages_and_every_scheme() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                set_language(Lang::En);
            }
        }
        let _reset = Reset;
        let _ = crate::view::measure_cell(14.0);
        let mut table = state("name,size\nb,10\na,9\n");
        table.sort_by(0);
        let _ = table.copy(false, true);
        let tree = state("{\"b\":1,\"a\":{\"c\":[1,2]}}");
        let mut empty = state("a,b\n1,2\n");
        empty.set_filter("nothing".into());
        for lang in [Lang::En, Lang::De] {
            set_language(lang);
            assert!(!count_label(&table).is_empty());
            for scheme in crate::schemes::BUILT_IN {
                crate::colors::set_scheme(scheme);
                for card in [&table, &tree, &empty] {
                    let _: Element<'_, Msg> = view(card, 1.0);
                    let _: Element<'_, Msg> = panel(card, 800.0, 300.0, 0.5);
                }
            }
        }
        crate::colors::set_scheme(crate::colors::Scheme::PatinaDark);
        assert_eq!(notes(&empty).len(), 1);
    }
}
