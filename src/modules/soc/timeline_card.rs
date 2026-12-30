// SPDX-License-Identifier: GPL-3.0-or-later
//! The card "Timeline" (palette: "Timeline of all panes…"): the command blocks of all panes and
//! their running evidence logs in one list by time (see `timeline.rs`), with the filters (pane,
//! host, kind, text), the jump to a block in its pane, "Add to case" for the ticked rows (rows
//! the open case file has already are marked) and the export (Markdown, CSV, JSON, to a path
//! the user types). The work runs in `timeline_app.rs`; this is the card's state and view.
//!
//! Keys: Up and Down move the row cursor, Space ticks the row, Enter jumps to it, Escape
//! closes; Tab moves between the controls (while a field has the keys, only Escape counts).

use crate::present_view::{text, text_input};
use std::collections::BTreeSet;
use std::sync::Arc;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, mouse_area, responsive, row, scrollable, Id};
use iced::{Element, Length, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::i18n::tr;
use crate::modules::case::card::{button, switch};
use crate::modules::case::evidence::redact::Category;
use crate::modules::soc::timeline::{self, Event, Filter, Format, Kind, PaneLog};
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Rows shown at most (the newest of the filtered ones; the export has them all).
pub const MAX_ROWS: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Text(String),
    /// The pane filter one back or forward (`None`: every pane at the start).
    Pane(bool),
    Host(bool),
    Kind(Kind, bool),
    /// Tick or untick the event with this index.
    Tick(usize),
    /// Tick every row the filter shows, or untick all.
    TickShown(bool),
    /// Jump to the event with this index.
    Jump(usize),
    AddToCase,
    Format(Format),
    Path(String),
    Redact(Category, bool),
    Export,
    Refresh,
    Close,
}

/// The card.
pub struct State {
    /// Still reading the running logs.
    pub loading: bool,
    /// The number of the newest reading (an older answer is dropped).
    pub generation: u64,
    pub events: Arc<Vec<Event>>,
    /// The running logs the events came from (for the output of a logged command).
    pub logs: Arc<Vec<PaneLog>>,
    pub filter: Filter,
    pub labels: Vec<String>,
    pub hosts: Vec<String>,
    /// Indices into `events` the filter lets through.
    pub shown: Vec<usize>,
    /// The ticked events.
    pub ticked: BTreeSet<usize>,
    /// The row cursor: an index into `shown`.
    pub cursor: Option<usize>,
    /// Per event: the open case file has it.
    pub in_case: Vec<bool>,
    pub format: Format,
    pub path: String,
    pub redact: BTreeSet<Category>,
    /// Something to say (and whether it is a problem).
    pub notice: Option<(String, bool)>,
    pub scroll_id: Id,
    pub focus: focus::Ring,
    /// The local offset (seconds east) at a Unix time (the system's; tests fix it).
    pub offset: fn(u64) -> i32,
}

pub fn filter_field() -> Id {
    Id::new("timeline-filter")
}

pub fn path_field() -> Id {
    Id::new("timeline-path")
}

impl State {
    pub fn new(path: String, redact: &[Category]) -> Self {
        Self {
            loading: true,
            generation: 0,
            events: Arc::default(),
            logs: Arc::default(),
            filter: Filter::default(),
            labels: Vec::new(),
            hosts: Vec::new(),
            shown: Vec::new(),
            ticked: BTreeSet::new(),
            cursor: None,
            in_case: Vec::new(),
            format: Format::Markdown,
            path,
            redact: redact.iter().copied().collect(),
            notice: None,
            scroll_id: Id::unique(),
            focus: focus::Ring::default(),
            offset: crate::clock::local_offset,
        }
    }

    /// The events are there: the choices and the filtered rows follow; ticks of events that
    /// are gone go.
    pub fn set_events(&mut self, events: Arc<Vec<Event>>, logs: Arc<Vec<PaneLog>>) {
        let (labels, hosts) = timeline::labels_and_hosts(&events);
        self.labels = labels;
        self.hosts = hosts;
        if self
            .filter
            .pane
            .as_ref()
            .is_some_and(|pane| !self.labels.contains(pane))
        {
            self.filter.pane = None;
        }
        if self
            .filter
            .host
            .as_ref()
            .is_some_and(|host| !self.hosts.contains(host))
        {
            self.filter.host = None;
        }
        self.ticked.clear();
        self.events = events;
        self.logs = logs;
        self.loading = false;
        self.refilter();
    }

    /// The filter changed: the rows follow, the cursor stays in them.
    pub fn refilter(&mut self) {
        self.shown = self.filter.apply(&self.events);
        self.cursor = self
            .cursor
            .map(|cursor| cursor.min(self.shown.len().saturating_sub(1)))
            .filter(|_| !self.shown.is_empty());
    }

    /// The rows the list shows: the newest [`MAX_ROWS`] of `shown`.
    pub fn visible(&self) -> &[usize] {
        &self.shown[self.shown.len().saturating_sub(MAX_ROWS)..]
    }

    /// The event the cursor is on.
    pub fn cursor_event(&self) -> Option<usize> {
        self.visible().get(self.cursor?).copied()
    }

    /// The events an action works on: the ticked ones, else the one at the cursor.
    pub fn chosen(&self) -> Vec<usize> {
        if self.ticked.is_empty() {
            self.cursor_event().into_iter().collect()
        } else {
            self.ticked.iter().copied().collect()
        }
    }

    fn step<T: Clone + PartialEq>(choices: &[T], current: &Option<T>, forward: bool) -> Option<T> {
        // `None` is the first choice ("all"), then the choices in order.
        let at = current
            .as_ref()
            .and_then(|value| choices.iter().position(|choice| choice == value))
            .map_or(0, |index| index + 1);
        let next = if forward {
            (at + 1).min(choices.len())
        } else {
            at.saturating_sub(1)
        };
        next.checked_sub(1)
            .and_then(|index| choices.get(index).cloned())
    }

    /// Applies a message that only changes the card; `false` for the ones the app handles.
    pub fn update(&mut self, msg: &Msg) -> bool {
        match msg {
            Msg::Text(text) => {
                self.filter.text = text.chars().take(200).collect();
                self.refilter();
            }
            Msg::Pane(forward) => {
                self.filter.pane = Self::step(&self.labels, &self.filter.pane, *forward);
                self.refilter();
            }
            Msg::Host(forward) => {
                self.filter.host = Self::step(&self.hosts, &self.filter.host, *forward);
                self.refilter();
            }
            Msg::Kind(kind, on) => {
                if *on {
                    self.filter.kinds.insert(*kind);
                } else {
                    self.filter.kinds.remove(kind);
                }
                self.refilter();
            }
            Msg::Tick(index) => {
                if !self.ticked.remove(index) && *index < self.events.len() {
                    self.ticked.insert(*index);
                }
            }
            Msg::TickShown(on) => {
                if *on {
                    self.ticked.extend(self.shown.iter().copied());
                } else {
                    self.ticked.clear();
                }
            }
            Msg::Format(format) => {
                self.format = *format;
                // The extension of a typed path follows the format.
                for other in Format::ALL {
                    let suffix = format!(".{}", other.extension());
                    if let Some(stem) = self.path.strip_suffix(&suffix) {
                        self.path = format!("{stem}.{}", format.extension());
                        break;
                    }
                }
            }
            Msg::Path(path) => {
                self.path = path
                    .chars()
                    .take(crate::modules::ai::docs::MAX_PATH)
                    .collect()
            }
            Msg::Redact(category, on) => {
                if *on {
                    self.redact.insert(*category);
                } else {
                    self.redact.remove(category);
                }
            }
            _ => return false,
        }
        true
    }

    /// Up and Down move the cursor, Space ticks, Enter jumps, Escape closes; Tab moves between
    /// the controls (Enter and Space then press the focused one).
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        match key {
            Key::Named(Named::Escape) => return (Some(Msg::Close), Task::none()),
            Key::Named(Named::ArrowUp | Named::ArrowDown) if self.focus.current().is_none() => {
                let rows = self.visible().len();
                if rows > 0 {
                    let down = matches!(key, Key::Named(Named::ArrowDown));
                    self.cursor = Some(match (self.cursor, down) {
                        (None, true) => 0,
                        (None, false) => rows - 1,
                        (Some(at), true) => (at + 1).min(rows - 1),
                        (Some(at), false) => at.saturating_sub(1),
                    });
                }
                return (None, Task::none());
            }
            Key::Named(Named::Enter) if self.focus.current().is_none() => {
                return (self.cursor_event().map(Msg::Jump), Task::none());
            }
            Key::Named(Named::Space) if self.focus.current().is_none() => {
                return (self.cursor_event().map(Msg::Tick), Task::none());
            }
            _ => {}
        }
        let slots = focus::slots(Scope::Timeline);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::Timeline, index), Task::none())
            }
            Effect::Adjust(index, delta) => (
                focus::adjust::<Msg>(Scope::Timeline, index, delta),
                Task::none(),
            ),
            Effect::Ignored => (None, Task::none()),
        }
    }
}

fn small(label: String, color: iced::Color) -> iced::widget::Text<'static> {
    text(label).size(dim::font_small()).color(color)
}

/// "‹ label ›": a choice of the filter.
fn chooser<'a>(label: String, back: Msg, forward: Msg) -> Element<'a, Msg> {
    let t = theme::tokens();
    let arrow = |glyph: &str, message: Msg| {
        overlay::compact_action(glyph.to_owned(), ButtonKind::Ghost, Some(message))
    };
    let choice = row![
        arrow("‹", back.clone()),
        text(label)
            .size(dim::font_small())
            .font(fonts::UI_MEDIUM)
            .color(t.text)
            .wrapping(text::Wrapping::None)
            .width(Length::Fixed(dim::scaled(170.0)))
            .align_x(iced::alignment::Horizontal::Center),
        arrow("›", forward.clone()),
    ]
    .spacing(dim::space_xs())
    .align_y(iced::Alignment::Center);
    focus::control(
        container(choice),
        Spec::adjust(Some(back), Some(forward)),
        dim::radius_button(),
    )
}

fn event_row<'a>(state: &State, index: usize, at_cursor: bool) -> Element<'a, Msg> {
    let t = theme::tokens();
    let Some(event) = state.events.get(index) else {
        return row![].into();
    };
    let ticked = state.ticked.contains(&index);
    let tick = iced::widget::button(overlay::checkbox_mark(ticked))
        .on_press(Msg::Tick(index))
        .padding(0)
        .style(theme::button_style(ButtonKind::Ghost));
    let kind_color = match event.kind {
        Kind::Command | Kind::Logged if event.exit.is_some_and(|code| code != 0) => t.copper_text,
        _ => t.text,
    };
    let mut what = row![
        small(
            timeline::row_time(event.at, (state.offset)(event.at / 1000)),
            t.text_weak
        )
        .font(fonts::TERMINAL_FONT)
        .wrapping(text::Wrapping::None),
        small(tr(event.kind.label()).to_owned(), kind_color).font(fonts::UI_SEMIBOLD),
        small(event.label.clone(), t.text_tertiary).wrapping(text::Wrapping::None),
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    if let Some(code) = event.exit.filter(|code| *code != 0) {
        what = what.push(small(
            crate::modules::mta("soc", "exit-code-code", &[("code", &code.to_string())]),
            t.copper_text,
        ));
    }
    if event.logged {
        what = what.push(overlay::tag(
            crate::modules::mt("soc", "logged"),
            PillKind::Neutral,
        ));
    }
    if state.in_case.get(index).copied() == Some(true) {
        what = what.push(overlay::tag(
            crate::modules::mt("soc", "in-case"),
            PillKind::Verdigris,
        ));
    }
    let body = column![
        what,
        small(event.text.clone(), t.text)
            .font(fonts::TERMINAL_FONT)
            .wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(dim::space_xxs())
    .width(Length::Fill);
    let body = mouse_area(body).on_press(Msg::Jump(index));
    let line = row![tick, body]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    let line = container(line)
        .padding([dim::space_xs(), dim::space_s()])
        .width(Length::Fill);
    if at_cursor {
        line.style(overlay::inset_style(dim::radius_button()))
            .into()
    } else {
        line.into()
    }
}

fn panel<'a>(state: &'a State, width: f32, height: f32, anim: f32) -> Element<'a, Msg> {
    let content = focus::scoped(Scope::Timeline, state.focus.shown(), || {
        let t = theme::tokens();
        let mut counts = vec![crate::modules::mtn(
            "soc",
            "count-events",
            state.events.len(),
        )];
        if state.shown.len() != state.events.len() {
            counts.push(crate::modules::mtn("soc", "count-shown", state.shown.len()));
        }
        if !state.ticked.is_empty() {
            counts.push(crate::modules::mtn(
                "soc",
                "count-ticked",
                state.ticked.len(),
            ));
        }
        let header = row![
            overlay::title_sized(crate::modules::mt("soc", "timeline"), dim::font_title()),
            overlay::hint(counts.join(" · ")),
            iced::widget::space::horizontal(),
            button(
                crate::modules::mt("soc", "read-again"),
                ButtonKind::Ghost,
                Some(Msg::Refresh)
            ),
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        let filter = text_input(
            crate::modules::mt("soc", "filter-by-text"),
            &state.filter.text,
        )
        .id(filter_field())
        .on_input(Msg::Text)
        .size(dim::font_ui())
        .padding(dim::scaled(8.0))
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button()));
        let filter = focus::control(filter, Spec::text(filter_field()), dim::radius_button());
        let all =
            |value: &Option<String>, all: &str| value.clone().unwrap_or_else(|| all.to_owned());
        let choices = row![
            small(crate::modules::mt("soc", "pane").to_owned(), t.text_weak),
            chooser(
                all(&state.filter.pane, crate::modules::mt("soc", "all-panes")),
                Msg::Pane(false),
                Msg::Pane(true)
            ),
            small(crate::modules::mt("soc", "host").to_owned(), t.text_weak),
            chooser(
                all(&state.filter.host, crate::modules::mt("soc", "all-hosts")),
                Msg::Host(false),
                Msg::Host(true)
            ),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        let mut kinds = row![]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        for kind in Kind::ALL {
            kinds = kinds.push(switch(
                state.filter.kinds.contains(&kind),
                tr(kind.label()).to_owned(),
                move |on| Msg::Kind(kind, on),
            ));
        }
        let list: Element<'a, Msg> = if state.loading {
            overlay::hint(crate::modules::mt("soc", "reading-the-evidence-logs"))
        } else if state.events.is_empty() {
            overlay::hint(crate::modules::mt(
                "soc",
                "no-commands-yet-blocks-appear-with-the",
            ))
        } else if state.shown.is_empty() {
            overlay::hint(crate::modules::mt("soc", "nothing-matches-the-filter"))
        } else {
            let visible = state.visible();
            let mut rows = column![].spacing(dim::space_xxs());
            if visible.len() < state.shown.len() {
                rows = rows.push(overlay::hint(crate::modules::mtn(
                    "soc",
                    "count-older-rows-are-not-listed-the-export",
                    state.shown.len() - visible.len(),
                )));
            }
            for (at, index) in visible.iter().enumerate() {
                rows = rows.push(event_row(state, *index, state.cursor == Some(at)));
            }
            let list = scrollable(
                container(rows)
                    .padding(iced::Padding {
                        right: dim::space_xl(),
                        ..iced::Padding::ZERO
                    })
                    .width(Length::Fill),
            )
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .id(state.scroll_id.clone());
            container(list).max_height(height).into()
        };
        let some_ticked = !state.ticked.is_empty();
        let ticks = row![
            button(
                crate::modules::mt("soc", "tick-all-shown"),
                ButtonKind::Ghost,
                (!state.shown.is_empty()).then_some(Msg::TickShown(true))
            ),
            button(
                crate::modules::mt("soc", "untick-all"),
                ButtonKind::Ghost,
                some_ticked.then_some(Msg::TickShown(false))
            ),
            iced::widget::space::horizontal(),
            button(
                crate::modules::mt("soc", "add-to-case"),
                ButtonKind::Secondary,
                (!state.chosen().is_empty()).then_some(Msg::AddToCase)
            ),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        let mut formats = row![small(
            crate::modules::mt("soc", "export-as").to_owned(),
            t.text_weak
        )]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center);
        for format in Format::ALL {
            let kind = if format == state.format {
                ButtonKind::Primary
            } else {
                ButtonKind::Ghost
            };
            formats = formats.push(button(format.label(), kind, Some(Msg::Format(format))));
        }
        let path = text_input(crate::modules::mt("soc", "file-absolute-or"), &state.path)
            .id(path_field())
            .on_input(Msg::Path)
            .on_submit(Msg::Export)
            .size(dim::font_small())
            .padding(dim::scaled(6.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        let path = focus::control(path, Spec::text(path_field()), dim::radius_button());
        let export_row = row![
            formats,
            path,
            button(
                crate::modules::mt("soc", "export"),
                ButtonKind::Secondary,
                (!state.shown.is_empty()).then_some(Msg::Export)
            )
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        let mut redact = row![small(
            crate::modules::mt("soc", "redact-in-the-export").to_owned(),
            t.text_weak
        )]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        for category in Category::ALL {
            redact = redact.push(switch(
                state.redact.contains(&category),
                tr(category.label()).to_owned(),
                move |on| Msg::Redact(category, on),
            ));
        }
        let mut content = column![header, filter, choices, kinds, list, ticks, export_row, redact]
            .spacing(dim::scaled(12.0));
        if let Some((notice, problem)) = &state.notice {
            let color = if *problem { t.copper_text } else { t.text_weak };
            content = content.push(overlay::hint_colored(notice.clone(), color));
        }
        let footer = row![
            overlay::key_hint("↑↓", crate::modules::mt("soc", "row")),
            overlay::key_hint("Space", crate::modules::mt("soc", "tick")),
            overlay::key_hint("Enter", crate::modules::mt("soc", "go-to-the-block")),
            overlay::key_hint("Esc", crate::modules::mt("soc", "close")),
            iced::widget::space::horizontal(),
            button(
                crate::modules::mt("soc", "close-2"),
                ButtonKind::Primary,
                Some(Msg::Close)
            ),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        Element::from(content.push(footer))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// Builds the card once, so the controls register for the keyboard focus (tests).
#[cfg(test)]
pub fn rebuild(state: &State) {
    let _ = panel(state, 900.0, 600.0, 1.0);
}

/// The modal card over the whole window.
pub fn view(state: &State, anim: f32) -> Element<'_, Msg> {
    responsive(move |window| {
        let width = dim::scaled(960.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let height = (window.height - dim::scaled(2.0 * 40.0 + 380.0)).max(dim::scaled(100.0));
        overlay::modal(
            panel(state, width, height, anim),
            Place::Center,
            Some(Msg::Close),
            anim,
        )
    })
    .into()
}
