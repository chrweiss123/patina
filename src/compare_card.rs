// SPDX-License-Identifier: GPL-3.0-or-later
//! The result card of the broadcast comparison (see `compare.rs`): the groups of equal
//! output with their panes and an excerpt, the panes that did not answer, two switches that
//! group again ("Ignore numbers", "Ignore IP addresses") and copies the result as a report
//! (text or Markdown, see `compare::report_text`). It only shows and copies: none of its
//! messages writes to a pane, starts a process or changes a broadcast. A pane's chip shows the
//! pane (its window, tab and focus), nothing more. "Select only outliers" opens the selection
//! card with the panes outside the reference group checked; it never changes a broadcast
//! itself (the selection card's Apply does).

use iced::widget::{button, column, container, responsive, row, scrollable, space, text};
use iced::{Color, Element, Length, Padding, Size};

use crate::compare::{group_heading, special_heading, Group, Member, Outcome, Special};
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::session::PaneId;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{cleantext, clock, fonts};

/// The scrollable list of groups (to bring a group into view).
pub const LIST_ID: &str = "compare-result-list";
/// Longest command the title shows, in characters.
const TITLE_CHARS: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// "Ignore numbers".
    Numbers(bool),
    /// "Ignore IP addresses".
    Ips(bool),
    /// A pane's chip: show the pane.
    Jump(PaneId),
    /// "Stop and compare": stop waiting for the panes that are not done.
    Stop,
    /// "Clear marks": the panes' marks go, the result stays.
    ClearMarks,
    /// "Copy as text": the result as a plain text report to the clipboard.
    CopyText,
    /// "Copy as Markdown": the same as Markdown.
    CopyMarkdown,
    /// "Host names only": the copied report leaves out the outputs.
    HostNamesOnly(bool),
    /// "Select only outliers": the selection card with the outliers checked.
    SelectOutliers,
    Close,
}

/// What the card was opened at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Focus {
    Group(String),
    Special(Special),
}

/// The open card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The group (or special group) whose pane's mark opened the card; drawn highlighted.
    pub focus: Option<Focus>,
    /// "Host names only" for the copied report.
    pub host_names_only: bool,
}

/// What the card shows.
#[derive(Clone, Copy, Debug)]
pub enum Shown<'a> {
    /// The panes' outputs are being collected.
    Collecting {
        command: &'a str,
        done: usize,
        total: usize,
    },
    /// Collected; compared in the background.
    Comparing {
        command: &'a str,
        total: usize,
    },
    Result(&'a Outcome),
}

impl State {
    pub fn at(focus: Option<Focus>, host_names_only: bool) -> Self {
        Self {
            focus,
            host_names_only,
        }
    }

    /// Where the list has to scroll to show the focused group (0 top … 1 bottom).
    pub fn scroll_share(&self, outcome: &Outcome) -> Option<f32> {
        let blocks = outcome.groups.len() + outcome.special.len();
        let index = match self.focus.as_ref()? {
            Focus::Group(letter) => outcome.groups.iter().position(|g| &g.letter == letter)?,
            Focus::Special(kind) => {
                outcome.groups.len() + outcome.special.iter().position(|(k, _)| k == kind)?
            }
        };
        Some(if blocks < 2 {
            0.0
        } else {
            index as f32 / (blocks - 1) as f32
        })
    }
}

/// One line, at most `max` characters, without hidden characters.
fn short(raw: &str, max: usize) -> String {
    let line = cleantext::one_line(raw);
    let mut shown: String = line.chars().take(max).collect();
    if line.chars().count() > max {
        shown.push('…');
    }
    shown
}

/// A pill that is a button (a pane's chip, a pane's mark).
pub fn pill_button<'a, M: Clone + 'a>(label: String, kind: PillKind, message: M) -> Element<'a, M> {
    button(
        text(label)
            .size(dim::font_caption())
            .font(fonts::UI_SEMIBOLD)
            .wrapping(text::Wrapping::None),
    )
    .padding(theme::pill_padding())
    .on_press(message)
    .style(move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (background, text_color) = theme::pill_colors(kind);
        let background = if hovered {
            Color {
                a: (background.a * 1.7).min(1.0),
                ..background
            }
        } else {
            background
        };
        button::Style {
            background: Some(background.into()),
            text_color,
            border: iced::Border {
                radius: dim::radius_pill().into(),
                ..iced::Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn chips<'a>(members: &'a [Member], kind: PillKind) -> Element<'a, Msg> {
    row(members
        .iter()
        .map(|member| pill_button(short(&member.label, 40), kind, Msg::Jump(member.pane))))
    .spacing(dim::space_s())
    .wrap()
    .vertical_spacing(dim::space_s())
    .into()
}

fn toggle<'a>(on: bool, label: &'a str, message: Msg) -> Element<'a, Msg> {
    button(
        row![
            overlay::checkbox_mark(on),
            text(label).size(dim::font_small())
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center),
    )
    .padding([dim::scaled(4.0), dim::space_s()])
    .on_press(message)
    .style(theme::button_style_with_radius(
        ButtonKind::Ghost,
        dim::radius_button(),
    ))
    .into()
}

fn excerpt(group: &Group) -> Element<'_, Msg> {
    let t = theme::tokens();
    let body: Element<'_, Msg> = if group.excerpt.is_empty() {
        text(tr("No output"))
            .size(dim::font_small())
            .color(t.text_tertiary)
            .into()
    } else {
        let mut lines = group.excerpt.join("\n");
        if group.lines > group.excerpt.len() {
            lines += "\n…";
        }
        text(lines)
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .wrapping(text::Wrapping::None)
            .into()
    };
    overlay::inset(body)
        .padding([dim::space_s(), dim::space_m()])
        .width(Length::Fill)
        .into()
}

fn block<'a>(
    heading: String,
    color: Color,
    content: Vec<Element<'a, Msg>>,
    focused: bool,
) -> Element<'a, Msg> {
    let t = theme::tokens();
    let mut body = column![text(heading)
        .size(dim::font_ui())
        .font(fonts::UI_SEMIBOLD)
        .color(color)]
    .spacing(dim::space_s());
    for part in content {
        body = body.push(part);
    }
    let frame = if focused { t.copper_text } else { t.line };
    container(body)
        .padding(dim::space_m())
        .width(Length::Fill)
        .style(move |_| container::Style {
            border: iced::Border {
                color: frame,
                width: 1.0,
                radius: dim::radius_button_large().into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn result_body<'a>(state: &'a State, outcome: &'a Outcome, height: f32) -> Element<'a, Msg> {
    let t = theme::tokens();
    let mut blocks: Vec<Element<'a, Msg>> = Vec::new();
    for group in &outcome.groups {
        let color = if group.first_diff.is_none() {
            t.copper_text
        } else {
            t.info_text
        };
        let kind = if group.first_diff.is_none() {
            PillKind::Copper
        } else {
            PillKind::Info
        };
        let mut content = vec![chips(&group.members, kind), excerpt(group)];
        if group.truncated {
            content.push(overlay::hint(tr("Output cut: only its start is compared")));
        }
        let focused = state.focus == Some(Focus::Group(group.letter.clone()));
        blocks.push(block(group_heading(group), color, content, focused));
    }
    for (kind, members) in &outcome.special {
        let focused = state.focus == Some(Focus::Special(*kind));
        blocks.push(block(
            special_heading(*kind).to_owned(),
            t.text_secondary,
            vec![chips(members, PillKind::Neutral)],
            focused,
        ));
    }
    let list = scrollable(
        container(column(blocks).spacing(dim::space_m())).padding(Padding {
            right: dim::space_m(),
            ..Padding::ZERO
        }),
    )
    .id(iced::widget::Id::new(LIST_ID))
    .height(Length::Fixed(height.max(dim::scaled(80.0))));
    let summary = fill(
        if outcome.groups.len() == 1 {
            tr("{time} · {panes} panes · 1 group")
        } else {
            tr("{time} · {panes} panes · {groups} groups")
        },
        &[
            (
                "time",
                &clock::fmt_hms(outcome.at_unix, clock::local_offset(outcome.at_unix)),
            ),
            ("panes", &outcome.pane_count().to_string()),
            ("groups", &outcome.groups.len().to_string()),
        ],
    );
    let options = row![
        toggle(
            outcome.options.numbers,
            tr("Ignore numbers"),
            Msg::Numbers(!outcome.options.numbers)
        ),
        toggle(
            outcome.options.ips,
            tr("Ignore IP addresses"),
            Msg::Ips(!outcome.options.ips)
        ),
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    let outliers = crate::compare::outliers(outcome).len();
    let options = if outliers > 0 {
        options
            .push(space::horizontal())
            .push(overlay::compact_action(
                fill(
                    tr("Select only outliers ({n})"),
                    &[("n", &outliers.to_string())],
                ),
                ButtonKind::Secondary,
                Some(Msg::SelectOutliers),
            ))
    } else {
        options
    };
    let mut body = column![overlay::hint(summary), options].spacing(dim::space_m());
    if outcome.groups.len() == 1 && outcome.special.is_empty() {
        body = body.push(
            text(fill(
                if outcome.groups[0].truncated {
                    tr("Same start of output on all {count} panes.")
                } else {
                    tr("Same output on all {count} panes.")
                },
                &[("count", &outcome.pane_count().to_string())],
            ))
            .size(dim::font_ui())
            .color(t.verdigris_text),
        );
    }
    body.push(list).into()
}

fn waiting_body<'a>(label: String, stop: bool) -> Element<'a, Msg> {
    let mut line = row![text(label)
        .size(dim::font_ui())
        .color(theme::tokens().text_secondary)]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    if stop {
        line = line.push(space::horizontal()).push(overlay::compact_action(
            tr("Stop and compare"),
            ButtonKind::Secondary,
            Some(Msg::Stop),
        ));
    }
    line.into()
}

fn panel<'a>(
    state: &'a State,
    shown: Shown<'a>,
    marks: bool,
    size: Size,
    anim: f32,
) -> Element<'a, Msg> {
    let command = match shown {
        Shown::Collecting { command, .. } | Shown::Comparing { command, .. } => command,
        Shown::Result(outcome) => outcome.command.as_str(),
    };
    let header = row![
        overlay::icon_tile(Glyph::Broadcast, PillKind::Copper),
        overlay::title_sized(
            fill(
                tr("Result of “{command}”"),
                &[("command", &short(command, TITLE_CHARS))]
            ),
            dim::scaled(17.0)
        ),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    // What is left of the card's height goes to the list.
    let list_height = size.height - dim::scaled(250.0);
    let body = match shown {
        Shown::Collecting { done, total, .. } => waiting_body(
            fill(
                tr("Collecting… {done}/{total}"),
                &[("done", &done.to_string()), ("total", &total.to_string())],
            ),
            true,
        ),
        Shown::Comparing { total, .. } => waiting_body(
            fill(
                tr("Comparing… {done}/{total}"),
                &[("done", &total.to_string()), ("total", &total.to_string())],
            ),
            false,
        ),
        Shown::Result(outcome) => result_body(state, outcome, list_height),
    };
    let mut buttons = row![]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    if matches!(shown, Shown::Result(_)) {
        buttons = buttons
            .push(toggle(
                state.host_names_only,
                tr("Host names only"),
                Msg::HostNamesOnly(!state.host_names_only),
            ))
            .push(overlay::compact_action(
                tr("Copy as text"),
                ButtonKind::Ghost,
                Some(Msg::CopyText),
            ))
            .push(overlay::compact_action(
                tr("Copy as Markdown"),
                ButtonKind::Ghost,
                Some(Msg::CopyMarkdown),
            ));
    }
    buttons = buttons.push(space::horizontal());
    if marks && matches!(shown, Shown::Result(_)) {
        buttons = buttons.push(overlay::compact_action(
            tr("Clear marks"),
            ButtonKind::Ghost,
            Some(Msg::ClearMarks),
        ));
    }
    buttons = buttons.push(overlay::compact_action(
        tr("Close"),
        ButtonKind::Secondary,
        Some(Msg::Close),
    ));
    let content = column![
        container(column![header, body].spacing(dim::space_l())).padding(Padding {
            top: dim::scaled(20.0),
            right: dim::space_xl(),
            bottom: dim::space_m(),
            left: dim::space_xl(),
        }),
        overlay::divider(),
        container(buttons)
            .padding([dim::scaled(10.0), dim::space_xl()])
            .width(Length::Fill)
            .style(overlay::footer_style(CardKind::Panel.radius())),
    ];
    overlay::card(content, CardKind::Panel, anim)
        .width(Length::Fixed(size.width))
        .into()
}

/// The modal card over the whole window.
pub fn view<'a>(state: &'a State, shown: Shown<'a>, marks: bool, anim: f32) -> Element<'a, Msg> {
    responsive(move |window: Size| {
        let margin = dim::scaled(24.0);
        let size = Size::new(
            dim::scaled(760.0).min(window.width - 2.0 * margin).max(0.0),
            dim::scaled(640.0)
                .min(window.height - 2.0 * margin)
                .max(0.0),
        );
        overlay::modal(
            panel(state, shown, marks, size, anim),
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
    use crate::compare::{evaluate, End, Input, Options, Own};

    fn outcome() -> Outcome {
        let input = |pane: PaneId, text: &str, end: End| Input {
            pane,
            label: format!("web{pane:02}"),
            own: Own::default(),
            end,
            bytes: format!("cmd\r\n{text}\r\n$ ").into_bytes(),
            truncated: pane == 3,
            full_screen: false,
            prompt_row: None,
        };
        evaluate(
            1,
            "cmd",
            1_766_519_340,
            vec![
                input(1, "a", End::Done),
                input(2, "a", End::Done),
                input(3, "b", End::Done),
                input(4, "", End::Closed),
            ],
            Options::default(),
        )
    }

    #[test]
    fn headings_name_the_group_and_where_it_differs() {
        let outcome = outcome();
        assert_eq!(group_heading(&outcome.groups[0]), "A · 2 panes · Reference");
        assert_eq!(
            group_heading(&outcome.groups[1]),
            "B · 1 pane · differs from line 1 on"
        );
        assert_eq!(special_heading(Special::NoAnswer), "No answer");
    }

    #[test]
    fn the_focused_group_is_scrolled_to() {
        let outcome = outcome();
        assert_eq!(State::default().scroll_share(&outcome), None);
        let state = State::at(Some(Focus::Group("A".into())), false);
        assert_eq!(state.scroll_share(&outcome), Some(0.0));
        let state = State::at(Some(Focus::Special(Special::NoAnswer)), false);
        assert_eq!(state.scroll_share(&outcome), Some(1.0));
        assert_eq!(
            State::at(Some(Focus::Group("Z".into())), false).scroll_share(&outcome),
            None
        );
    }

    #[test]
    fn the_card_builds_in_every_state_and_language() {
        let _ = crate::view::measure_cell(14.0);
        let outcome = outcome();
        let state = State::at(Some(Focus::Group("B".into())), true);
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for shown in [
                Shown::Collecting {
                    command: "uptime",
                    done: 1,
                    total: 3,
                },
                Shown::Comparing {
                    command: "uptime",
                    total: 3,
                },
                Shown::Result(&outcome),
            ] {
                let _ = view(&state, shown, true, 1.0);
                let _ = panel(&state, shown, false, Size::new(700.0, 500.0), 0.5);
            }
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn the_outliers_button_counts_the_panes_outside_the_reference() {
        let outcome = outcome();
        // Pane 3 differs, pane 4 was closed (no answer): one outlier.
        assert_eq!(crate::compare::outliers(&outcome), [3]);
        assert_eq!(
            fill(tr("Select only outliers ({n})"), &[("n", "1")]),
            "Select only outliers (1)"
        );
        let mut single = outcome.clone();
        single.groups.truncate(1);
        single.special.clear();
        assert!(crate::compare::outliers(&single).is_empty());
        let _ = result_body(&State::default(), &single, 300.0);
    }
}
