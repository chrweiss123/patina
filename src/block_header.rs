// SPDX-License-Identifier: GPL-3.0-or-later
//! The header of a command block: a small card at the right end of the block's prompt row
//! with when the command started, how long it ran and its exit code, and buttons for what
//! is done most (copy the output, copy the command, the block's menu). It shows for the
//! block under the pointer and for the selected block (see `blocks_app.rs`). It is an
//! iced layer stacked over the terminal's canvas, so its buttons are real buttons.

use std::time::{SystemTime, UNIX_EPOCH};

use iced::widget::{button, container, mouse_area, row, space, text};
use iced::{mouse, Alignment, Element, Length, Padding};

use crate::blocks::{format_duration, HeaderInfo, State};
use crate::clock::{fmt_hms, ClockZone};
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::menu::BlockOp;
use crate::theme::{self, dim, ButtonKind, PillKind, Surface};
use crate::{fonts, overlay, tip};

/// What the header asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// One of the block's actions (copy the output, copy the command).
    Block(BlockOp),
    /// The block's menu with all its actions.
    More,
    /// A click on the card itself: the block becomes the selected one.
    Select,
}

/// "12:03:04 · 3.4 s · exit 1"; without a known exit code (a guessed block, a command that
/// never reported its end) "12:03:04 · 3.4 s"; while it runs "running since 12:03:04". A
/// start the wall clock never saw is left out.
pub fn summary(info: &HeaderInfo, zone: ClockZone) -> String {
    let time = info.started_wall.map(|at| clock_text(at, zone));
    if info.state == State::Running {
        return match time {
            Some(time) => fill(tr("running since {time}"), &[("time", &time)]),
            None => tr("Running").to_owned(),
        };
    }
    let exit = info
        .exit
        .map(|code| fill(tr("exit {code}"), &[("code", &code.to_string())]));
    [time, info.duration.map(format_duration), exit]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A wall-clock time as "12:03:04" in `zone`.
fn clock_text(at: SystemTime, zone: ClockZone) -> String {
    let unix = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    fmt_hms(unix, zone.offset(unix))
}

/// Side of the header's icon buttons.
fn button_size() -> f32 {
    dim::scaled(22.0)
}

/// A small icon button of the header with its hover help.
fn icon_button<'a>(glyph: Glyph, help: &'static str, op: Op) -> Element<'a, Op> {
    let t = theme::tokens();
    let size = button_size();
    let content = button(container(icons::icon(glyph, t.text_weak, size)).center(Length::Fill))
        .padding(0)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .on_press(op)
        .style(theme::button_style_with_radius(
            ButtonKind::Ghost,
            dim::radius_small(),
        ));
    tip::tip(content, tr(help), tip::Position::Bottom)
}

/// The card of the header: summary, an "estimated" pill for a guessed block, the buttons.
pub fn card<'a>(info: &HeaderInfo, zone: ClockZone) -> Element<'a, Op> {
    let t = theme::tokens();
    let color = if info.failed() {
        t.live_text
    } else {
        t.text_weak
    };
    let mut items: Vec<Element<'a, Op>> = vec![text(summary(info, zone))
        .size(dim::font_caption())
        .font(fonts::UI_MEDIUM)
        .color(color)
        .into()];
    if info.estimated {
        items.push(overlay::pill(tr("estimated"), PillKind::Neutral));
    }
    if info.state == State::Finished && info.has_output {
        items.push(icon_button(
            Glyph::Copy,
            "Copy output",
            Op::Block(BlockOp::CopyOutput),
        ));
    }
    items.push(icon_button(
        Glyph::Prompt,
        "Copy command",
        Op::Block(BlockOp::CopyCommand),
    ));
    // A running block has nothing more to offer yet (its output is not finished).
    if info.state == State::Finished {
        items.push(icon_button(Glyph::List, "More…", Op::More));
    }
    let card = container(
        row(items)
            .spacing(dim::space_xs())
            .align_y(Alignment::Center),
    )
    .padding(Padding {
        top: card_padding_y(),
        bottom: card_padding_y(),
        left: dim::space_s(),
        right: dim::scaled(2.0),
    })
    .style(theme::container_style(Surface::Menu, dim::radius_small()));
    // The card takes its clicks (no text selection starts under it) and selects the block.
    mouse_area(card)
        .on_press(Op::Select)
        .interaction(mouse::Interaction::Idle)
        .into()
}

/// Space above and below the card's row.
fn card_padding_y() -> f32 {
    dim::scaled(1.0)
}

/// Height of the card: its buttons are the tallest item in it.
fn card_height() -> f32 {
    button_size() + 2.0 * card_padding_y()
}

/// A small gap between the card and the grid's right edge (the bookmarks' bars lie beyond
/// that edge, in the gutter: see `bookmarks::paint`).
fn edge_room() -> f32 {
    dim::space_xs()
}

/// Top of the card for a block whose prompt is on `row` (rows `cell_height` high): centred
/// on that row, so a card taller than a row reaches as little into the output below as into
/// the line above; never above the grid.
fn card_top(row: usize, cell_height: f32) -> f32 {
    (row as f32 * cell_height + (cell_height - card_height()) / 2.0).max(0.0)
}

/// The header as a layer over the terminal area: the card at the right end of row `info.row`
/// (rows `cell_height` high) of the grid, which is `grid_width` wide from the left edge (the
/// area can be a little wider).
pub fn layer<'a>(
    info: &HeaderInfo,
    zone: ClockZone,
    cell_height: f32,
    grid_width: f32,
) -> Element<'a, Op> {
    let grid = container(row![space::horizontal(), card(info, zone)])
        .padding(Padding {
            top: card_top(info.row, cell_height),
            right: edge_room(),
            ..Padding::ZERO
        })
        .width(Length::Fixed(grid_width.max(0.0)))
        .height(Length::Fill);
    container(grid)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_language, Lang};
    use std::time::Duration;

    fn info(state: State, exit: Option<i32>, started: Option<u64>) -> HeaderInfo {
        HeaderInfo {
            id: 1,
            row: 3,
            state,
            started_wall: started.map(|secs| UNIX_EPOCH + Duration::from_secs(secs)),
            duration: (state == State::Finished).then(|| Duration::from_millis(3400)),
            exit,
            estimated: false,
            has_output: true,
        }
    }

    /// 2026-12-24 03:15:07 UTC.
    const AT: u64 = 1_798_082_107;

    #[test]
    fn the_summary_says_when_how_long_and_how_it_ended() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                set_language(Lang::En);
            }
        }
        let _reset = Reset;
        set_language(Lang::En);
        let utc = ClockZone::Utc;
        assert_eq!(
            summary(&info(State::Finished, Some(1), Some(AT)), utc),
            "03:15:07 · 3.4 s · exit 1"
        );
        assert_eq!(
            summary(&info(State::Finished, None, Some(AT)), utc),
            "03:15:07 · 3.4 s"
        );
        assert_eq!(
            summary(&info(State::Finished, Some(0), None), utc),
            "3.4 s · exit 0"
        );
        assert_eq!(
            summary(&info(State::Running, None, Some(AT)), utc),
            "running since 03:15:07"
        );
        assert_eq!(summary(&info(State::Running, None, None), utc), "Running");
        set_language(Lang::De);
        assert_eq!(
            summary(&info(State::Finished, Some(2), Some(AT)), utc),
            "03:15:07 · 3,4 s · Exit 2"
        );
        assert_eq!(
            summary(&info(State::Running, None, Some(AT)), utc),
            "läuft seit 03:15:07"
        );
    }

    #[test]
    fn the_card_keeps_clear_of_the_bookmark_bars() {
        // The card ends before the grid's right edge, the bars begin after it.
        for percent in [100, 150, 200] {
            theme::dim::with_ui_scale(percent, || {
                assert!(edge_room() > 0.0, "{percent} %");
                let (left, _) = crate::bookmarks::bar_span(800.0);
                assert!(left > 800.0, "{percent} %");
            });
        }
    }

    #[test]
    fn the_card_is_centred_on_the_prompt_row() {
        let height = card_height();
        // A row lower than the card: as much above the row as below it.
        let top = card_top(3, 18.0);
        assert!((top + height / 2.0 - (3.0 * 18.0 + 9.0)).abs() < 0.01);
        assert!(top < 3.0 * 18.0 && top + height > 4.0 * 18.0);
        // A taller row: the card lies inside it.
        let top = card_top(2, 40.0);
        assert!(top > 80.0 && top + height < 120.0);
        // On the first row the card never sticks out above the grid.
        assert_eq!(card_top(0, 18.0), 0.0);
    }

    #[test]
    fn the_header_builds_in_both_languages() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                set_language(Lang::En);
            }
        }
        let _reset = Reset;
        for lang in [Lang::En, Lang::De] {
            set_language(lang);
            for state in [State::Finished, State::Running] {
                let mut header = info(state, Some(1), Some(AT));
                let _: Element<'_, Op> = layer(&header, ClockZone::Utc, 18.0, 800.0);
                header.estimated = true;
                header.has_output = false;
                let _: Element<'_, Op> = layer(&header, ClockZone::Local, 18.0, 0.0);
            }
        }
    }
}
