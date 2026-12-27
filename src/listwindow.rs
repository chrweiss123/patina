// SPDX-License-Identifier: GPL-3.0-or-later
//! Long lists that build only the rows near the visible part (settings: snippets, layouts,
//! host lists, shortcuts).
//!
//! iced has no virtual list. A long list therefore lives in a scrollable of its own whose
//! offset and height the page keeps ([`View`], from `on_scroll`). Rows have a known height
//! (each is put into a frame of exactly that height), so the rows within a screenful of the
//! visible part can be found without a layout; the others are spacers of the same height.
//!
//! The keyboard focus numbers its stops in build order ([`crate::focus`]). A row that is
//! not built still registers its stops (`register`), so the numbers do not change while the
//! list scrolls and Up/Down walk through all rows. The row with the ring is always built,
//! so scrolling it into view finds it.

use iced::widget::{column, container, scrollable, space};
use iced::{Element, Length, Padding};

use crate::focus;
use crate::theme::{self, dim};

/// A list with at most this many rows is shown as it is, without a box of its own.
pub const MAX_PLAIN_ROWS: usize = 8;

/// Height (design pixels) assumed for a list's box before it has reported its own.
const ASSUMED_HEIGHT: f32 = 900.0;

/// Where a list's box is scrolled to and how high it is (from its `on_scroll`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub offset: f32,
    /// 0: not known yet.
    pub height: f32,
}

impl View {
    pub fn of(viewport: scrollable::Viewport) -> Self {
        Self {
            offset: viewport.absolute_offset().y,
            height: viewport.bounds().height,
        }
    }

    /// The part of the content that is built: the visible part and a screenful before and after it.
    fn reach(self) -> (f32, f32) {
        let height = if self.height > 0.0 {
            self.height
        } else {
            dim::scaled(ASSUMED_HEIGHT)
        };
        let offset = self.offset.max(0.0);
        (offset - height, offset + 2.0 * height)
    }
}

/// Whether a row from `top` with `height` is within reach of `view` (and so is built).
pub fn in_reach(view: View, top: f32, height: f32) -> bool {
    let (from, to) = view.reach();
    top + height > from && top < to
}

/// The rows of a list with constant `pitch` that are within reach of `view`, as a range.
#[cfg(test)]
pub fn rows_in_reach(count: usize, pitch: f32, view: View) -> std::ops::Range<usize> {
    let rows: Vec<usize> = (0..count)
        .filter(|&row| in_reach(view, row as f32 * pitch, pitch))
        .collect();
    match (rows.first(), rows.last()) {
        (Some(&first), Some(&last)) => first..last + 1,
        _ => 0..0,
    }
}

/// A list of `count` rows in a scrollable `id` of `height`. Row `i` is `pitch(i)` high (its
/// gap to the next included); `build(i)` makes it, `register(i)` only registers its focus
/// stops (the same ones `build` registers). `on_scroll` reports the box's [`View`].
#[allow(
    clippy::too_many_arguments,
    reason = "the pieces of one list; a struct would only rename them"
)]
pub fn list<'a, M: Clone + 'a>(
    id: &'static str,
    count: usize,
    view: View,
    height: Length,
    pitch: impl Fn(usize) -> f32,
    mut build: impl FnMut(usize) -> Element<'a, M>,
    mut register: impl FnMut(usize),
    on_scroll: impl Fn(View) -> M + 'a,
) -> Element<'a, M> {
    let spacer =
        |gap: f32| -> Element<'a, M> { space::vertical().height(Length::Fixed(gap)).into() };
    let mut rows: Vec<Element<'a, M>> = Vec::new();
    let mut top = 0.0;
    let mut gap = 0.0;
    for row in 0..count {
        let row_height = pitch(row);
        let built = in_reach(view, top, row_height) || {
            // Out of reach: only its stops, unless the ring is on one of them.
            let mark = focus::mark();
            register(row);
            let ring = focus::ring_since(mark);
            if ring {
                focus::forget_since(mark);
            }
            ring
        };
        if built {
            if gap > 0.0 {
                rows.push(spacer(gap));
                gap = 0.0;
            }
            rows.push(
                container(build(row))
                    .width(Length::Fill)
                    .height(Length::Fixed(row_height))
                    .into(),
            );
        } else {
            gap += row_height;
        }
        top += row_height;
    }
    if gap > 0.0 {
        rows.push(spacer(gap));
    }
    scrollable(
        container(column(rows))
            .padding(Padding {
                right: dim::space_l(),
                ..Padding::ZERO
            })
            .width(Length::Fill),
    )
    .id(id)
    .direction(theme::scroll_vertical())
    .height(height)
    .style(theme::scrollbar_style)
    .on_scroll(move |viewport| on_scroll(View::of(viewport)))
    .into()
}

/// The offset that brings row `row` of a [`page_list`] of `count` rows with `pitch` (row
/// height and spacing) into view of its box, if it is out of view; `None` when it is visible
/// or the list has no box. For a selection that moved (added, copied, moved rows): the focus
/// ring scrolls itself into view, a selection made by a button does not.
pub fn reveal(view: View, count: usize, row: usize, pitch: f32) -> Option<f32> {
    if count <= MAX_PLAIN_ROWS || row >= count || pitch <= 0.0 {
        return None;
    }
    let height = if view.height > 0.0 {
        view.height
    } else {
        MAX_PLAIN_ROWS as f32 * pitch
    };
    let offset = view.offset.max(0.0);
    let top = row as f32 * pitch;
    if top < offset {
        Some(top)
    } else if top + pitch > offset + height {
        Some((top + pitch - height).max(0.0))
    } else {
        None
    }
}

/// A list on a settings page: up to [`MAX_PLAIN_ROWS`] rows as a plain column with `spacing`
/// (as it always was), a longer one in a box of that many rows that builds only what is near
/// the visible part. Every row is `row_height` high.
#[allow(
    clippy::too_many_arguments,
    reason = "the pieces of one list; a struct would only rename them"
)]
pub fn page_list<'a, M: Clone + 'a>(
    id: &'static str,
    count: usize,
    view: View,
    row_height: f32,
    spacing: f32,
    mut build: impl FnMut(usize) -> Element<'a, M>,
    register: impl FnMut(usize),
    on_scroll: impl Fn(View) -> M + 'a,
) -> Element<'a, M> {
    if count <= MAX_PLAIN_ROWS {
        return column((0..count).map(&mut build)).spacing(spacing).into();
    }
    let pitch = row_height + spacing;
    list(
        id,
        count,
        view,
        Length::Fixed(MAX_PLAIN_ROWS as f32 * pitch),
        |_| pitch,
        build,
        register,
        on_scroll,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus::{Scope, Spec};
    use std::cell::Cell;

    #[test]
    fn a_selected_row_out_of_the_box_is_scrolled_into_view() {
        let view = View {
            offset: 400.0,
            height: 320.0,
        };
        // Rows of 40: 10..18 are visible.
        assert_eq!(reveal(view, 30, 12, 40.0), None);
        assert_eq!(reveal(view, 30, 10, 40.0), None);
        assert_eq!(reveal(view, 30, 17, 40.0), None);
        assert_eq!(reveal(view, 30, 9, 40.0), Some(360.0));
        assert_eq!(reveal(view, 30, 18, 40.0), Some(440.0));
        assert_eq!(reveal(view, 30, 29, 40.0), Some(880.0));
        // No box (a short list), a row past the end, no height reported yet.
        assert_eq!(reveal(view, MAX_PLAIN_ROWS, 2, 40.0), None);
        assert_eq!(reveal(view, 30, 30, 40.0), None);
        let unknown = View::default();
        assert_eq!(reveal(unknown, 30, 3, 40.0), None);
        assert_eq!(
            reveal(unknown, 30, 8, 40.0),
            Some(40.0 * 9.0 - MAX_PLAIN_ROWS as f32 * 40.0)
        );
    }

    #[test]
    fn the_rows_within_a_screenful_of_the_visible_part_are_in_reach() {
        let view = View {
            offset: 1000.0,
            height: 200.0,
        };
        // 800..1400 is in reach; rows of 40: 20 (800..840) to 34 (1360..1400).
        assert_eq!(rows_in_reach(5000, 40.0, view), 20..35);
        // A row that only touches the edge is not.
        assert!(!in_reach(view, 760.0, 40.0));
        assert!(in_reach(view, 761.0, 40.0));
        // At the top; past the end; an empty list.
        assert_eq!(
            rows_in_reach(
                5000,
                40.0,
                View {
                    offset: 0.0,
                    height: 200.0
                }
            ),
            0..10
        );
        assert_eq!(rows_in_reach(10, 40.0, view), 0..0);
        assert_eq!(rows_in_reach(0, 40.0, view), 0..0);
        // An unknown height assumes a tall window; a negative offset (overscroll) counts as 0.
        theme::dim::with_ui_scale(100, || {
            let unknown = rows_in_reach(5000, 40.0, View::default());
            assert_eq!(unknown, 0..(2.0 * ASSUMED_HEIGHT / 40.0) as usize);
            assert_eq!(
                rows_in_reach(
                    5000,
                    40.0,
                    View {
                        offset: -50.0,
                        height: 200.0
                    }
                ),
                0..10
            );
        });
    }

    /// Builds a list of `count` rows with one focus stop each (and a button after it), as
    /// the settings do; returns how many rows were built and the stops.
    fn build_list(count: usize, view: View, ring: Option<usize>) -> (usize, Vec<focus::Slot>) {
        let built = Cell::new(0);
        let _ = focus::scoped(Scope::Settings, ring, || {
            let group = focus::new_group();
            let element: Element<'_, u32> = page_list(
                "test-list",
                count,
                view,
                30.0,
                4.0,
                |row| {
                    built.set(built.get() + 1);
                    focus::control(
                        crate::present_view::text(row.to_string()),
                        Spec::list_row(group, Some(row as u32)),
                        2.0,
                    )
                },
                |row| {
                    focus::register_with_id(Spec::list_row(group, Some(row as u32)));
                },
                |_| 0,
            );
            let _ = focus::register_with_id(Spec::press(Some(u32::MAX)));
            element
        });
        (built.get(), focus::slots(Scope::Settings))
    }

    #[test]
    fn of_five_thousand_rows_only_those_in_view_are_built_but_all_keep_their_stops() {
        let view = View {
            offset: 0.0,
            height: 12.0 * 34.0,
        };
        let (built, slots) = build_list(5000, view, None);
        // A view of 12 rows; with a screenful after them: 24.
        assert_eq!(built, 24);
        assert_eq!(slots.len(), 5001, "every row has its stop, then the button");
        assert!(slots[..5000]
            .iter()
            .all(|slot| slot.kind == focus::Kind::List));
        // Scrolled to the middle: a screenful before, the visible rows, a screenful after.
        let (built, slots) = build_list(
            5000,
            View {
                offset: 34.0 * 2500.0,
                ..view
            },
            None,
        );
        assert_eq!(built, 36);
        assert_eq!(slots.len(), 5001);
        // The row with the ring is built even far away; its stop keeps its number.
        let (built, slots) = build_list(5000, view, Some(4000));
        assert_eq!(built, 25);
        assert_eq!(slots.len(), 5001);
        assert_eq!(focus::press::<u32>(Scope::Settings, 4000), Some(4000));
        assert_eq!(focus::press::<u32>(Scope::Settings, 5000), Some(u32::MAX));
        focus::clear(Scope::Settings);
    }

    #[test]
    fn a_short_list_is_built_as_it_always_was() {
        let (built, slots) = build_list(MAX_PLAIN_ROWS, View::default(), None);
        assert_eq!(built, MAX_PLAIN_ROWS);
        assert_eq!(slots.len(), MAX_PLAIN_ROWS + 1);
        focus::clear(Scope::Settings);
    }

    #[test]
    fn up_and_down_walk_through_rows_that_are_not_built() {
        use iced::keyboard::{key::Named, Key, Modifiers};
        let view = View {
            offset: 0.0,
            height: 100.0,
        };
        let (_, slots) = build_list(1000, view, Some(5));
        let mut ring = focus::Ring::starting_at(5);
        // Far beyond what is built, Down still goes one row on.
        for _ in 0..200 {
            ring.key(&Key::Named(Named::ArrowDown), Modifiers::empty(), &slots);
        }
        assert_eq!(ring.current(), Some(205));
        focus::clear(Scope::Settings);
    }
}
