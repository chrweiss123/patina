// SPDX-License-Identifier: GPL-3.0-or-later
//! The card that chooses the panes of a broadcast ("Choose panes…", "Add more panes…"): every
//! pane of every window with a check box, its place (window and tab), name, `user@host` and
//! LIVE mark; a pattern filter with the quick filters "Only live" / "Without live"; "All",
//! "None" and "Invert" for the rows the filter shows.
//!
//! The card holds a snapshot of the panes taken when it opened; the app applies the checked
//! ones (`App::pick_apply`) and ignores panes that closed meanwhile. Nothing here writes to a
//! pane.
//!
//! Keys: typing goes to the filter; Up/Down (PageUp/PageDown) move the highlight, Tab
//! (Shift+Tab) checks or unchecks the highlighted row and moves down (up), as in the host
//! picker; Enter applies, Escape cancels.
//!
//! Click mode ("Click panes…", "Click in window") chooses panes right in the windows
//! instead: every pane gets a layer that takes the click ([`click_overlay`]), and a bar in
//! place of the input line counts the chosen ones ([`click_bar`]). The app keeps its state
//! ([`Clicks`]) for all windows and lets no key and no click reach a pane meanwhile.

use crate::present_view::{text, text_input};
use std::collections::BTreeSet;

use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, mouse_area, opaque, responsive, row, space};
use iced::{Background, Border, Element, Length, Padding, Size};

use crate::fonts;
use crate::icons::{self, Glyph};
use crate::listwindow::{self, View};
use crate::modules::broadcast::filter::{self as broadcast_filter, Facts, LiveFilter};
use crate::modules::broadcast::ring::RingId;
use crate::overlay::{self, CardKind, Place};
use crate::picker::{self, KeyCommand};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Id of the scrollable list (for scrolling the highlight into view).
pub const LIST: &str = "broadcast-pick-list";

/// Pitch of the rows in the list: the row and the gap below it.
pub fn row_pitch() -> f32 {
    dim::list_row_height() + picker::row_gap()
}

/// One pane as the card lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickRow {
    pub pane: PaneId,
    /// Its tab, with "Window N" in front while there are several windows.
    pub place: String,
    pub name: String,
    /// `user@host` as its prompt shows it, else its host; may be empty.
    pub user_host: String,
    /// What the filter looks at (`facts.live`: the LIVE mark).
    pub facts: Facts,
    pub checked: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// Text of the filter field changed.
    Query(String),
    /// A quick filter was chosen.
    Live(LiveFilter),
    /// Check all shown rows.
    All,
    /// Uncheck all shown rows.
    None,
    /// Flip the shown rows.
    Invert,
    /// A click on shown row `index`.
    Click(usize),
    /// The list was scrolled.
    Scrolled(View),
    /// "Start broadcast" / "Apply".
    Apply,
    /// "Cancel" or a click beside the card.
    Cancel,
    /// "Click in window": on in click mode, with the checks of the card.
    ClickInWindow,
    /// Click mode: a click on a pane chooses it or leaves it out again.
    ClickPane(PaneId),
    /// Click mode: "Apply" in its bar.
    ClickApply,
    /// Click mode: "Cancel" in its bar.
    ClickCancel,
}

/// What the app has to do after a message or a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    /// The highlight moved: bring it into view.
    Moved,
    /// The filter changed: back to the top of the list.
    Filtered,
    Cancel,
    /// Make these panes the broadcast (`editing`: the one that is changed; `None`: a new one).
    Apply {
        panes: Vec<PaneId>,
        editing: Option<RingId>,
    },
    /// Go on in click mode with these panes chosen.
    Click(Clicks),
}

/// Click mode: the panes chosen so far, and the broadcast they will make up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clicks {
    pub chosen: BTreeSet<PaneId>,
    /// The broadcast that is changed; `None`: a new one starts.
    pub editing: Option<RingId>,
}

impl Clicks {
    /// Chooses `pane`, or leaves it out again.
    pub fn toggle(&mut self, pane: PaneId) {
        if !self.chosen.remove(&pane) {
            self.chosen.insert(pane);
        }
    }
}

/// The open card.
#[derive(Debug)]
pub struct State {
    pub rows: Vec<PickRow>,
    pub query: String,
    /// The patterns of `query` and how many of them were left out.
    patterns: Vec<String>,
    pub rejected: usize,
    pub live: LiveFilter,
    /// The rows the filters keep (indices into `rows`).
    shown: Vec<usize>,
    /// Index into the shown rows.
    pub highlight: usize,
    /// The broadcast that is changed ("Add more panes…"); `None`: a new one starts.
    pub editing: Option<RingId>,
    pub filter_id: iced::widget::Id,
    pub view: View,
    /// A line under the quick filters saying why some panes are checked ("Select only
    /// outliers" of the comparison).
    pub note: Option<String>,
}

impl State {
    pub fn new(rows: Vec<PickRow>, editing: Option<RingId>) -> Self {
        let mut state = Self {
            rows,
            query: String::new(),
            patterns: Vec::new(),
            rejected: 0,
            live: LiveFilter::All,
            shown: Vec::new(),
            highlight: 0,
            editing,
            filter_id: iced::widget::Id::unique(),
            view: View::default(),
            note: None,
        };
        state.refilter();
        state
    }

    /// The patterns typed into the filter (kept for "Save selection…").
    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// The rows the filters keep, as indices into `rows`.
    #[cfg(test)]
    pub fn shown(&self) -> &[usize] {
        &self.shown
    }

    fn refilter(&mut self) {
        let (patterns, live) = (&self.patterns, self.live);
        self.shown = (0..self.rows.len())
            .filter(|&index| broadcast_filter::passes(patterns, live, &self.rows[index].facts))
            .collect();
        self.highlight = self.highlight.min(self.shown.len().saturating_sub(1));
    }

    pub fn set_query(&mut self, query: String) {
        (self.patterns, self.rejected) = broadcast_filter::parse_patterns(&query);
        self.query = query;
        self.highlight = 0;
        self.refilter();
    }

    pub fn set_live(&mut self, live: LiveFilter) {
        self.live = live;
        self.highlight = 0;
        self.refilter();
    }

    /// Checks (`Some(true)`), unchecks or flips (`None`) every shown row; hidden rows keep
    /// their marks.
    fn mark_shown(&mut self, to: Option<bool>) {
        for &index in &self.shown {
            let row = &mut self.rows[index];
            row.checked = to.unwrap_or(!row.checked);
        }
    }

    /// Flips shown row `index`.
    pub fn toggle(&mut self, index: usize) {
        if let Some(&row) = self.shown.get(index) {
            self.rows[row].checked = !self.rows[row].checked;
        }
    }

    pub fn move_highlight(&mut self, delta: isize) {
        let last = self.shown.len().saturating_sub(1);
        self.highlight = self.highlight.saturating_add_signed(delta).min(last);
    }

    /// Checks exactly the panes in `panes` (hidden rows included) and unchecks the rest.
    pub fn check_only(&mut self, panes: &BTreeSet<PaneId>) {
        for row in &mut self.rows {
            row.checked = panes.contains(&row.pane);
        }
    }

    /// The checked panes, in list order (hidden rows included).
    pub fn checked(&self) -> Vec<PaneId> {
        self.rows
            .iter()
            .filter(|row| row.checked)
            .map(|row| row.pane)
            .collect()
    }

    fn apply(&self) -> Outcome {
        let panes = self.checked();
        if panes.is_empty() {
            return Outcome::Nothing;
        }
        Outcome::Apply {
            panes,
            editing: self.editing,
        }
    }

    pub fn update(&mut self, msg: Msg) -> Outcome {
        match msg {
            Msg::Query(query) => {
                self.set_query(query);
                return Outcome::Filtered;
            }
            Msg::Live(live) => {
                self.set_live(live);
                return Outcome::Filtered;
            }
            Msg::All => self.mark_shown(Some(true)),
            Msg::None => self.mark_shown(Some(false)),
            Msg::Invert => self.mark_shown(None),
            Msg::Click(index) => {
                self.highlight = index.min(self.shown.len().saturating_sub(1));
                self.toggle(index);
            }
            Msg::Scrolled(view) => self.view = view,
            Msg::Apply => return self.apply(),
            Msg::Cancel => return Outcome::Cancel,
            Msg::ClickInWindow => {
                return Outcome::Click(Clicks {
                    chosen: self.checked().into_iter().collect(),
                    editing: self.editing,
                })
            }
            // Click mode's messages are the app's.
            Msg::ClickPane(_) | Msg::ClickApply | Msg::ClickCancel => {}
        }
        Outcome::Nothing
    }

    /// A key of the card (see the module comment); `None` for keys that belong to the filter
    /// field.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Outcome> {
        Some(match picker::key_command(key, modifiers)? {
            KeyCommand::Move(delta) => {
                self.move_highlight(delta);
                Outcome::Moved
            }
            KeyCommand::Toggle(delta) => {
                self.toggle(self.highlight);
                self.move_highlight(delta);
                Outcome::Moved
            }
            KeyCommand::Open => self.apply(),
            KeyCommand::Close => Outcome::Cancel,
        })
    }

    /// The scroll offset that brings the highlighted row into view, if it is out of view.
    pub fn scroll_target(&self) -> Option<f32> {
        if self.shown.is_empty() || self.view.height <= 0.0 {
            return None;
        }
        let pitch = row_pitch();
        let top = self.highlight as f32 * pitch;
        if top < self.view.offset {
            Some(top)
        } else if top + pitch > self.view.offset + self.view.height {
            Some((top + pitch - self.view.height).max(0.0))
        } else {
            None
        }
    }

    fn row_view(&self, index: usize) -> Element<'_, Msg> {
        let t = theme::tokens();
        let row_data = &self.rows[self.shown[index]];
        let mut line = row![
            overlay::checkbox_mark(row_data.checked),
            column![
                text(row_data.name.clone())
                    .size(dim::font_ui())
                    .wrapping(text::Wrapping::None),
                text(row_data.place.clone())
                    .size(dim::font_small())
                    .color(t.text_weak)
                    .wrapping(text::Wrapping::None),
            ]
            .width(Length::FillPortion(3)),
            text(row_data.user_host.clone())
                .size(dim::font_small())
                .font(fonts::TERMINAL_FONT)
                .color(t.text_icon)
                .wrapping(text::Wrapping::None)
                .width(Length::FillPortion(2)),
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        if row_data.facts.live {
            line = line.push(crate::guard::live_tag());
        }
        let row = button(container(line).center_y(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fixed(dim::list_row_height()))
            .padding([0.0, dim::space_m()])
            .on_press(Msg::Click(index))
            .style(overlay::row_style(
                index == self.highlight,
                dim::radius_button_large(),
            ));
        container(row)
            .padding(Padding {
                bottom: picker::row_gap(),
                ..Padding::ZERO
            })
            .into()
    }

    fn filter_field(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let field = text_input(
            crate::modules::mt("broadcast", "filter-by-host-or-pane-name-e-g-live-dns"),
            &self.query,
        )
        .id(self.filter_id.clone())
        .on_input(Msg::Query)
        .size(dim::font_ui())
        .padding(0)
        .width(Length::Fill)
        .style(overlay::bare_input_style);
        container(
            row![
                icons::icon(Glyph::Search, t.verdigris_text, dim::scaled(16.0)),
                field
            ]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center),
        )
        .padding([0.0, dim::space_l()])
        .height(Length::Fixed(dim::scaled(36.0)))
        .align_y(iced::alignment::Vertical::Center)
        .style(overlay::field_frame_style(dim::radius_button(), true))
        .into()
    }

    fn quick_filters(&self) -> Element<'_, Msg> {
        let segment = |label: &'static str, live: LiveFilter| -> Element<'_, Msg> {
            let kind = if self.live == live {
                ButtonKind::Soft
            } else {
                ButtonKind::Ghost
            };
            button(text(label).size(dim::font_small()))
                .padding([dim::scaled(5.0), dim::space_l()])
                .on_press(Msg::Live(live))
                .style(theme::button_style_with_radius(kind, dim::radius_button()))
                .into()
        };
        let segments = row![
            segment(
                crate::modules::mt("broadcast", "all-panes"),
                LiveFilter::All
            ),
            segment(
                crate::modules::mt("broadcast", "only-live"),
                LiveFilter::Only
            ),
            segment(
                crate::modules::mt("broadcast", "without-live"),
                LiveFilter::Without
            ),
        ]
        .spacing(dim::space_xxs());
        let any = !self.shown.is_empty();
        row![
            segments,
            space::horizontal(),
            overlay::compact_action(
                crate::modules::mt("broadcast", "all"),
                ButtonKind::Ghost,
                any.then_some(Msg::All)
            ),
            overlay::compact_action(
                crate::modules::mt("broadcast", "none"),
                ButtonKind::Ghost,
                any.then_some(Msg::None)
            ),
            overlay::compact_action(
                crate::modules::mt("broadcast", "invert"),
                ButtonKind::Ghost,
                any.then_some(Msg::Invert)
            ),
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center)
        .into()
    }

    fn list(&self, height: f32) -> Element<'_, Msg> {
        if self.shown.is_empty() {
            return container(
                text(crate::modules::mt(
                    "broadcast",
                    "no-pane-matches-the-filter",
                ))
                .size(dim::font_ui())
                .color(theme::tokens().text_tertiary),
            )
            .padding(dim::space_xl())
            .height(Length::Fixed(height))
            .into();
        }
        listwindow::list(
            LIST,
            self.shown.len(),
            self.view,
            Length::Fixed(height),
            |_| row_pitch(),
            |index| self.row_view(index),
            |_| {},
            Msg::Scrolled,
        )
    }

    fn footer(&self) -> Element<'_, Msg> {
        let t = theme::tokens();
        let checked = self.rows.iter().filter(|row| row.checked).count();
        let count = text(crate::modules::mta(
            "broadcast",
            "n-of-total-selected",
            &[
                ("n", &checked.to_string()),
                ("total", &self.rows.len().to_string()),
            ],
        ))
        .size(dim::font_small())
        .color(t.text_icon);
        let hints = row![
            overlay::key_hint("↑↓", crate::modules::mt("broadcast", "move")),
            overlay::key_hint("Tab", crate::modules::mt("broadcast", "select")),
        ]
        .spacing(dim::scaled(14.0));
        let primary = if self.editing.is_some() {
            crate::modules::mt("broadcast", "apply")
        } else {
            crate::modules::mt("broadcast", "start-broadcast")
        };
        let line = row![
            hints,
            space::horizontal(),
            count,
            overlay::compact_action(
                crate::modules::mt("broadcast", "click-in-window"),
                ButtonKind::Ghost,
                Some(Msg::ClickInWindow)
            ),
            overlay::compact_action(
                crate::modules::mt("broadcast", "cancel"),
                ButtonKind::Secondary,
                Some(Msg::Cancel)
            ),
            overlay::compact_action(
                primary,
                ButtonKind::Copper,
                (checked > 0).then_some(Msg::Apply)
            ),
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        container(line)
            .padding([dim::space_m(), dim::space_xl()])
            .width(Length::Fill)
            .style(overlay::footer_style(CardKind::Panel.radius()))
            .into()
    }

    fn panel(&self, size: Size, anim: f32) -> Element<'_, Msg> {
        let header = row![
            overlay::icon_tile(Glyph::Broadcast, PillKind::Copper),
            overlay::title_sized(
                crate::modules::mt("broadcast", "choose-panes-for-broadcast"),
                dim::scaled(17.0)
            ),
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        let mut top = column![header, self.filter_field()].spacing(dim::space_l());
        if self.rejected > 0 {
            top = top.push(overlay::hint_colored(
                crate::modules::mt("broadcast", "some-patterns-are-ignored-at-most-32-no"),
                theme::tokens().copper_text,
            ));
        }
        top = top.push(self.quick_filters());
        if let Some(note) = &self.note {
            top = top.push(overlay::hint(note.as_str()));
        }
        // What is left of the card's height goes to the list (the note may take two lines).
        let rejected = if self.rejected > 0 { 22.0 } else { 0.0 };
        let note = if self.note.is_some() { 40.0 } else { 0.0 };
        let fixed = dim::scaled(210.0 + rejected + note);
        let list_height = (size.height - fixed).max(row_pitch());
        let content = column![
            container(top).padding(Padding {
                top: dim::scaled(20.0),
                right: dim::space_xl(),
                bottom: dim::space_m(),
                left: dim::space_xl(),
            }),
            container(self.list(list_height)).padding([0.0, dim::space_m()]),
            overlay::divider(),
            self.footer(),
        ];
        overlay::card(content, CardKind::Panel, anim)
            .width(Length::Fixed(size.width))
            .into()
    }

    /// The modal card over the whole window.
    pub fn view(&self, anim: f32) -> Element<'_, Msg> {
        responsive(move |window: Size| {
            let margin = dim::scaled(24.0);
            let size = Size::new(
                dim::scaled(720.0).min(window.width - 2.0 * margin).max(0.0),
                dim::scaled(600.0)
                    .min(window.height - 2.0 * margin)
                    .max(0.0),
            );
            overlay::modal(
                self.panel(size, anim),
                Place::Center,
                Some(Msg::Cancel),
                anim,
            )
        })
        .into()
    }
}

/// Click mode's layer over pane `pane`: a copper frame and "Selected" when it is chosen, a
/// faint veil and "Click to select" when not. It takes every click, so none reaches the
/// terminal below (no selection, no mouse report).
pub fn click_overlay<'a>(pane: PaneId, chosen: bool) -> Element<'a, Msg> {
    let t = theme::tokens();
    let content: Element<'a, Msg> = if chosen {
        let pill = container(
            row![
                icons::icon(Glyph::Check, t.copper_text, dim::scaled(12.0)),
                text(crate::modules::mt("broadcast", "selected"))
                    .size(dim::font_small())
                    .font(fonts::UI_SEMIBOLD)
                    .color(t.copper_text),
            ]
            .spacing(dim::space_xs())
            .align_y(iced::Alignment::Center),
        )
        .padding([dim::scaled(3.0), dim::space_m()])
        .style(theme::pill_style(PillKind::Copper));
        container(pill)
            .padding(dim::space_m())
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        container(
            text(crate::modules::mt("broadcast", "click-to-select"))
                .size(dim::font_ui())
                .color(t.text_tertiary),
        )
        .center(Length::Fill)
        .into()
    };
    let layer = container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| {
            let t = theme::tokens();
            let (background, line, width) = if chosen {
                (iced::Color::TRANSPARENT, t.copper, dim::scaled(3.0))
            } else {
                (
                    iced::Color {
                        a: t.scrim.a * 0.5,
                        ..t.scrim
                    },
                    iced::Color::TRANSPARENT,
                    0.0,
                )
            };
            container::Style {
                background: Some(Background::Color(background)),
                border: Border {
                    color: line,
                    width,
                    radius: dim::radius_pane().into(),
                },
                ..container::Style::default()
            }
        });
    opaque(mouse_area(layer).on_press(Msg::ClickPane(pane)))
}

/// Click mode's bar at the bottom of every window, in place of the input line: what to do,
/// how many panes are chosen, Cancel and Apply (only with a pane chosen).
pub fn click_bar<'a>(chosen: usize) -> Element<'a, Msg> {
    let t = theme::tokens();
    let count = container(
        text(crate::modules::mta(
            "broadcast",
            "count-selected",
            &[("count", &chosen.to_string())],
        ))
        .size(dim::font_small())
        .font(fonts::UI_SEMIBOLD),
    )
    .padding([dim::scaled(3.0), dim::space_m()])
    .style(theme::pill_style(PillKind::Copper));
    let content = row![
        icons::icon(Glyph::Broadcast, t.copper_text, dim::scaled(16.0)),
        text(crate::modules::mt(
            "broadcast",
            "click-panes-to-choose-them-for-broadcast"
        ))
        .size(dim::font_ui())
        .wrapping(text::Wrapping::None),
        count,
        space::horizontal(),
        text(crate::modules::mt("broadcast", "enter-applies-esc-cancels"))
            .size(dim::font_small())
            .color(t.text_tertiary)
            .wrapping(text::Wrapping::None),
        overlay::compact_action(
            crate::modules::mt("broadcast", "cancel"),
            ButtonKind::Secondary,
            Some(Msg::ClickCancel)
        ),
        overlay::compact_action(
            crate::modules::mt("broadcast", "apply"),
            ButtonKind::Copper,
            (chosen > 0).then_some(Msg::ClickApply)
        ),
    ]
    .spacing(dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    container(content)
        .padding(Padding {
            top: 0.0,
            right: dim::space_m(),
            bottom: 0.0,
            left: dim::scaled(14.0),
        })
        .width(Length::Fill)
        .height(Length::Fixed(dim::scaled(48.0)))
        .align_y(iced::alignment::Vertical::Center)
        .style(theme::container_style(
            theme::Surface::BroadcastBar,
            dim::radius_card(),
        ))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::Named;

    fn pick_row(pane: PaneId, name: &str, host: &str, live: bool) -> PickRow {
        PickRow {
            pane,
            place: "DNS (1/2)".into(),
            name: name.into(),
            user_host: format!("root@{host}"),
            facts: Facts {
                name: name.into(),
                hosts: vec![host.into()],
                live,
                labels: Vec::new(),
            },
            checked: false,
        }
    }

    fn sample() -> State {
        State::new(
            vec![
                pick_row(1, "a", "dns-live-01", true),
                pick_row(2, "b", "dns-live-02", true),
                pick_row(3, "c", "dns-test-01", false),
                pick_row(4, "d", "web01", false),
            ],
            None,
        )
    }

    fn shown_panes(state: &State) -> Vec<PaneId> {
        state
            .shown()
            .iter()
            .map(|&index| state.rows[index].pane)
            .collect()
    }

    #[test]
    fn all_none_and_invert_act_on_the_shown_rows_only() {
        let mut state = sample();
        assert_eq!(state.update(Msg::Query("dns-*".into())), Outcome::Filtered);
        assert_eq!(shown_panes(&state), [1, 2, 3]);
        state.update(Msg::All);
        assert_eq!(state.checked(), [1, 2, 3]);
        assert_eq!(state.update(Msg::Live(LiveFilter::Only)), Outcome::Filtered);
        assert_eq!(shown_panes(&state), [1, 2]);
        state.update(Msg::Invert);
        assert_eq!(state.checked(), [3], "the hidden row keeps its mark");
        state.update(Msg::Live(LiveFilter::Without));
        state.update(Msg::Query(String::new()));
        assert_eq!(shown_panes(&state), [3, 4]);
        state.update(Msg::Invert);
        assert_eq!(state.checked(), [4]);
        state.update(Msg::Live(LiveFilter::All));
        state.update(Msg::All);
        assert_eq!(state.checked(), [1, 2, 3, 4]);
        state.update(Msg::Query("web".into()));
        state.update(Msg::None);
        assert_eq!(state.checked(), [1, 2, 3]);
    }

    #[test]
    fn check_only_checks_exactly_the_given_panes_hidden_rows_included() {
        let mut state = sample();
        state.update(Msg::All);
        state.update(Msg::Query("web".into()));
        state.check_only(&BTreeSet::from([2, 4]));
        assert_eq!(state.checked(), [2, 4], "hidden rows too");
        state.note = Some("Checked: the 2 panes outside the reference group.".into());
        let _ = crate::view::measure_cell(14.0);
        let _ = state.view(1.0);
        let _ = state.panel(Size::new(700.0, 500.0), 1.0);
        assert_eq!(
            state.update(Msg::Apply),
            Outcome::Apply {
                panes: vec![2, 4],
                editing: None
            }
        );
        state.check_only(&BTreeSet::new());
        assert!(state.checked().is_empty());
    }

    #[test]
    fn apply_needs_a_checked_pane_and_names_the_broadcast_it_changes() {
        let mut state = sample();
        assert_eq!(
            state.update(Msg::Apply),
            Outcome::Nothing,
            "nothing checked"
        );
        assert_eq!(
            state.key(&Key::Named(Named::Enter), Modifiers::empty()),
            Some(Outcome::Nothing)
        );
        state.update(Msg::Click(2));
        assert_eq!(state.highlight, 2);
        assert_eq!(
            state.update(Msg::Apply),
            Outcome::Apply {
                panes: vec![3],
                editing: None
            }
        );
        let mut editing = State::new(sample().rows, Some(RingId(7)));
        editing.rows[0].checked = true;
        assert_eq!(
            editing.key(&Key::Named(Named::Enter), Modifiers::empty()),
            Some(Outcome::Apply {
                panes: vec![1],
                editing: Some(RingId(7))
            })
        );
        assert_eq!(editing.update(Msg::Cancel), Outcome::Cancel);
        // "Click in window" goes on in click mode with the checked panes.
        editing.rows[3].checked = true;
        let Outcome::Click(mut clicks) = editing.update(Msg::ClickInWindow) else {
            panic!("click mode")
        };
        assert_eq!(clicks.editing, Some(RingId(7)));
        assert_eq!(clicks.chosen.iter().copied().collect::<Vec<_>>(), [1, 4]);
        clicks.toggle(4);
        clicks.toggle(2);
        assert_eq!(clicks.chosen.iter().copied().collect::<Vec<_>>(), [1, 2]);
        // Click mode's own messages change nothing in the card.
        assert_eq!(editing.update(Msg::ClickPane(3)), Outcome::Nothing);
        assert_eq!(editing.update(Msg::ClickApply), Outcome::Nothing);
        assert_eq!(editing.checked(), [1, 4]);
        assert_eq!(
            editing.key(&Key::Named(Named::Escape), Modifiers::empty()),
            Some(Outcome::Cancel)
        );
    }

    #[test]
    fn keys_move_the_highlight_and_tab_checks_rows() {
        let mut state = sample();
        let tab = Key::Named(Named::Tab);
        assert_eq!(state.key(&tab, Modifiers::empty()), Some(Outcome::Moved));
        assert_eq!((state.checked(), state.highlight), (vec![1], 1));
        state.key(&tab, Modifiers::empty());
        state.key(&tab, Modifiers::SHIFT);
        assert_eq!((state.checked(), state.highlight), (vec![1, 2, 3], 1));
        state.key(&Key::Named(Named::PageDown), Modifiers::empty());
        assert_eq!(state.highlight, 3);
        state.key(&Key::Named(Named::ArrowUp), Modifiers::empty());
        assert_eq!(state.highlight, 2);
        // Typing belongs to the filter field.
        assert_eq!(
            state.key(&Key::Character("a".into()), Modifiers::empty()),
            None
        );
        // A narrower filter keeps the highlight on a shown row.
        state.update(Msg::Query("web01".into()));
        assert_eq!((shown_panes(&state), state.highlight), (vec![4], 0));
        state.update(Msg::Query("nothing".into()));
        assert!(state.shown().is_empty());
        state.key(&tab, Modifiers::empty());
        assert_eq!(state.checked(), [1, 2, 3]);
    }

    #[test]
    fn the_highlight_is_scrolled_into_view() {
        let rows = (1..=40)
            .map(|pane| pick_row(pane, "x", "h", false))
            .collect();
        let mut state = State::new(rows, None);
        assert_eq!(
            state.scroll_target(),
            None,
            "the list's height is not known yet"
        );
        state.update(Msg::Scrolled(View {
            offset: 0.0,
            height: 5.0 * row_pitch(),
        }));
        state.move_highlight(9);
        let offset = state.scroll_target().expect("below the visible part");
        assert!((offset - 5.0 * row_pitch()).abs() < 0.01);
        state.update(Msg::Scrolled(View {
            offset,
            height: 5.0 * row_pitch(),
        }));
        assert_eq!(state.scroll_target(), None);
        state.move_highlight(-9);
        assert_eq!(state.scroll_target(), Some(0.0));
    }

    #[test]
    fn a_rejected_pattern_is_counted() {
        let mut state = sample();
        state.update(Msg::Query("dns-* \u{7}x".into()));
        assert_eq!((state.rejected, shown_panes(&state)), (1, vec![1, 2, 3]));
    }

    #[test]
    fn the_card_builds_in_every_scheme_scale_and_language() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
                crate::i18n::set_language(language);
                for scale in [70, 200] {
                    theme::dim::with_ui_scale(scale, || {
                        let mut state = sample();
                        state.rows[1].checked = true;
                        let _ = state.view(1.0);
                        state.update(Msg::Query("none-* \u{1}".into()));
                        let _ = state.view(0.5);
                        let editing = State::new(sample().rows, Some(RingId(1)));
                        let _ = editing.view(1.0);
                        let _ = click_overlay(1, true);
                        let _ = click_overlay(2, false);
                        let _ = click_bar(0);
                        let _ = click_bar(12);
                    });
                }
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
