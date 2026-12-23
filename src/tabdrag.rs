// SPDX-License-Identifier: GPL-3.0-or-later
//! Dragging a tab along the tab strip.
//!
//! The drag state machine: a press on a tab, a small threshold so that a click stays a
//! click (a larger one for pinned tabs, so they are not moved by accident), the lifted tab
//! following the pointer, the slot it would land in, and release or cancel. The tabs are not
//! reordered while dragging: the strip shows the order the drop would give
//! ([`display_order`]), so cancelling (Escape, the window losing the focus) leaves
//! everything as it was.
//!
//! Pinned tabs stay among the pinned tabs at the left, the others among the others: the
//! lifted tab cannot leave its area. Positions are strip coordinates (the left edge of
//! the first tab is 0); the geometry comes from [`StripLayout`].
//!
//! A tab dragged out of the window and released there is torn off ([`Outcome::TearOff`]):
//! the app moves it into the window it is dropped on, or into a new one.

use crate::theme::dim;
use crate::titlebar::{StripLayout, TabId};

/// How far the pointer has to move before a press on a tab becomes a drag, in design
/// pixels (follows the interface scale). Pinned tabs need a deliberate move.
pub fn threshold(pinned: bool) -> f32 {
    dim::scaled(if pinned { 18.0 } else { 6.0 })
}

/// How far a drag has come.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// Pressed, not moved far enough yet. `origin` is where the pointer was seen first.
    Pending { origin: Option<f32> },
    /// Dragging: the pointer is at `pointer`, `grab` pixels right of the tab's left edge;
    /// `outside`: the pointer is out of the window (the tab is shown in its slot meanwhile).
    Active {
        pointer: f32,
        grab: f32,
        outside: bool,
    },
}

/// A drag of a tab in the strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub tab: TabId,
    /// Index of the tab when it was pressed.
    pub from: usize,
    /// Number of tabs when it was pressed (a tab opened or closed meanwhile ends the drag).
    pub count: usize,
    /// Number of pinned tabs when it was pressed (a tab pinned or unpinned meanwhile ends
    /// the drag: its area changed).
    pub pinned_tabs: usize,
    /// The area the tab may move in: `start..end` indices (pinned or unpinned tabs).
    start: usize,
    end: usize,
    pinned: bool,
    phase: Phase,
}

/// What a finished drag means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Released before the threshold: a click on the tab (it was selected on the press).
    Click,
    /// Released with the tab over another slot.
    Move { from: usize, to: usize },
    /// Released where it started.
    Nothing,
    /// Released outside the window: the tab leaves it.
    TearOff,
}

impl Drag {
    /// The button went down on tab `tab` at index `from`, with `pinned` of `count` tabs
    /// pinned (pinned tabs come first).
    pub fn press(tab: TabId, from: usize, count: usize, pinned: usize) -> Self {
        let pinned_count = pinned.min(count);
        let is_pinned = from < pinned_count;
        let (start, end) = if is_pinned {
            (0, pinned_count)
        } else {
            (pinned_count, count)
        };
        Self {
            tab,
            from,
            count,
            pinned_tabs: pinned,
            start,
            end: end.max(start + 1),
            pinned: is_pinned,
            phase: Phase::Pending { origin: None },
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::Active { .. })
    }

    /// The pointer moved to `x` (strip coordinates). Returns whether the picture changes.
    /// The first position seen after the press counts as the starting point.
    pub fn moved(&mut self, x: f32, layout: &StripLayout) -> bool {
        match &mut self.phase {
            Phase::Pending { origin } => match *origin {
                None => {
                    *origin = Some(x);
                    false
                }
                Some(start) if (x - start).abs() >= threshold(self.pinned) => {
                    // The tab keeps its place under the pointer where it was grabbed.
                    let grab = (start - layout.slot_left(self.from))
                        .clamp(0.0, layout.slot_width(self.from));
                    self.phase = Phase::Active {
                        pointer: x,
                        grab,
                        outside: false,
                    };
                    true
                }
                Some(_) => false,
            },
            Phase::Active { pointer, .. } => {
                let changed = *pointer != x;
                *pointer = x;
                changed
            }
        }
    }

    /// The pointer left the window (`true`) or came back. Leaving it starts the drag even
    /// before the threshold: nothing but a drag gets there with the button down.
    pub fn set_outside(&mut self, outside: bool) {
        match &mut self.phase {
            Phase::Active { outside: now, .. } => *now = outside,
            Phase::Pending { origin } if outside => {
                self.phase = Phase::Active {
                    pointer: origin.unwrap_or_default(),
                    grab: 0.0,
                    outside: true,
                };
            }
            Phase::Pending { .. } => {}
        }
    }

    /// The pointer is out of the window while dragging.
    pub fn is_outside(&self) -> bool {
        matches!(self.phase, Phase::Active { outside: true, .. })
    }

    /// The left edge of the lifted tab while dragging: under the pointer, kept inside its area
    /// (`None` while the pointer is out of the window: the tab is shown in its slot).
    pub fn left(&self, layout: &StripLayout) -> Option<f32> {
        let Phase::Active {
            pointer,
            grab,
            outside: false,
        } = self.phase
        else {
            return None;
        };
        let lowest = layout.slot_left(self.start);
        let highest = layout.slot_left(self.end - 1);
        Some((pointer - grab).clamp(lowest, highest.max(lowest)))
    }

    /// The index the tab would land at if released now.
    pub fn target(&self, layout: &StripLayout) -> Option<usize> {
        let left = self.left(layout)?;
        let width = layout.slot_width(self.from);
        let step = width + dim::tab_gap();
        let first = layout.slot_left(self.start);
        let slot = ((left + width / 2.0 - first) / step).floor().max(0.0) as usize;
        Some((self.start + slot).min(self.end - 1))
    }

    /// The button was released.
    pub fn release(self, layout: &StripLayout) -> Outcome {
        if self.is_outside() {
            return Outcome::TearOff;
        }
        match self.target(layout) {
            None => Outcome::Click,
            Some(to) if to == self.from => Outcome::Nothing,
            Some(to) => Outcome::Move {
                from: self.from,
                to,
            },
        }
    }
}

/// The order the strip shows: the indices of the tabs with the one at `from` moved to `to`.
pub fn display_order(count: usize, from: usize, to: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    if from < count && to < count {
        let moved = order.remove(from);
        order.insert(to, moved);
    }
    order
}

/// Where a tab dropped at `x` (strip coordinates) into a strip of `count` tabs goes: before
/// the first tab whose middle is right of `x`, kept among the pinned tabs if it is `pinned`,
/// else among the others.
pub fn insert_index(x: f32, layout: &StripLayout, count: usize, pinned: bool) -> usize {
    let index = (0..count)
        .find(|&i| x < layout.slot_left(i) + layout.slot_width(i) / 2.0)
        .unwrap_or(count);
    let pinned_tabs = layout.pinned.min(count);
    if pinned {
        index.min(pinned_tabs)
    } else {
        index.clamp(pinned_tabs, count)
    }
}

/// The index a tab may move to by `delta` steps (keyboard): it stays among the pinned or
/// the unpinned tabs. `None` at the edge of its area.
pub fn keyboard_target(index: usize, delta: isize, count: usize, pinned: usize) -> Option<usize> {
    let target = index.checked_add_signed(delta)?;
    let pinned = pinned.min(count);
    let same_area = (index < pinned) == (target < pinned);
    (target < count && same_area && target != index).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::titlebar::strip_layout;

    /// A strip wide enough for every tab (no scrolling).
    fn layout(count: usize, pinned: usize) -> StripLayout {
        strip_layout(4000.0, count, pinned, 0.0)
    }

    fn start(drag: &mut Drag, layout: &StripLayout) {
        let x = layout.slot_left(drag.from) + 10.0;
        drag.moved(x, layout);
    }

    #[test]
    fn a_tab_released_outside_the_window_is_torn_off() {
        let layout = layout(3, 0);
        let mut drag = Drag::press(7, 1, 3, 0);
        start(&mut drag, &layout);
        assert!(drag.moved(layout.slot_left(1) + 60.0, &layout));
        assert!(drag.left(&layout).is_some());
        drag.set_outside(true);
        assert!(drag.is_active() && drag.is_outside());
        assert_eq!(drag.left(&layout), None, "shown in its slot meanwhile");
        assert_eq!(drag.target(&layout), None);
        assert_eq!(drag.release(&layout), Outcome::TearOff);
        // Back inside, it is an ordinary drag again.
        drag.set_outside(false);
        assert!(!drag.is_outside());
        assert_ne!(drag.release(&layout), Outcome::TearOff);
        // Pressed and pulled out at once (no movement seen in the strip): a drag too.
        let mut quick = Drag::press(7, 1, 3, 0);
        quick.set_outside(true);
        assert_eq!(quick.release(&layout), Outcome::TearOff);
        // Pinned tabs tear off as well.
        let mut pinned = Drag::press(1, 0, 3, 1);
        pinned.set_outside(true);
        assert_eq!(pinned.release(&layout), Outcome::TearOff);
        // Without leaving the window nothing tears off.
        let mut pending = Drag::press(7, 1, 3, 0);
        pending.set_outside(false);
        assert_eq!(pending.release(&layout), Outcome::Click);
    }

    #[test]
    fn a_dropped_tab_goes_before_the_tab_under_the_pointer_in_its_area() {
        let layout = layout(4, 1);
        let middle = |i: usize| layout.slot_left(i) + layout.slot_width(i) / 2.0;
        // Unpinned: never among the pinned tab.
        assert_eq!(insert_index(-50.0, &layout, 4, false), 1);
        assert_eq!(insert_index(middle(2) - 1.0, &layout, 4, false), 2);
        assert_eq!(insert_index(middle(2) + 1.0, &layout, 4, false), 3);
        assert_eq!(insert_index(10_000.0, &layout, 4, false), 4);
        // Pinned: only among the pinned tabs.
        assert_eq!(insert_index(-50.0, &layout, 4, true), 0);
        assert_eq!(insert_index(10_000.0, &layout, 4, true), 1);
        // An empty strip (cannot happen in a window, but no panic).
        assert_eq!(insert_index(5.0, &layout, 0, false), 0);
    }

    #[test]
    fn a_small_movement_stays_a_click() {
        let layout = layout(3, 0);
        let mut drag = Drag::press(7, 1, 3, 0);
        start(&mut drag, &layout);
        let x = layout.slot_left(1) + 10.0;
        assert!(!drag.moved(x + threshold(false) - 1.0, &layout));
        assert!(!drag.is_active());
        assert_eq!(drag.release(&layout), Outcome::Click);
        // Without any movement it is a click too.
        assert_eq!(Drag::press(7, 1, 3, 0).release(&layout), Outcome::Click);
    }

    #[test]
    fn the_lifted_tab_follows_the_pointer_and_lands_in_the_slot_under_its_middle() {
        let layout = layout(4, 0);
        let step = layout.tab_width + dim::tab_gap();
        let mut drag = Drag::press(1, 0, 4, 0);
        start(&mut drag, &layout);
        let grabbed = layout.slot_left(0) + 10.0;
        assert!(drag.moved(grabbed + threshold(false), &layout));
        assert!(drag.is_active());
        assert_eq!(drag.left(&layout), Some(threshold(false)));
        assert_eq!(drag.target(&layout), Some(0), "not past the middle yet");
        // Past the middle of the next slot: lands there.
        drag.moved(grabbed + step * 0.6, &layout);
        assert_eq!(drag.target(&layout), Some(1));
        drag.moved(grabbed + step * 2.2, &layout);
        assert_eq!(drag.target(&layout), Some(2));
        assert_eq!(drag.release(&layout), Outcome::Move { from: 0, to: 2 });
        // Back to its own slot: nothing happens.
        let mut drag = Drag::press(1, 2, 4, 0);
        start(&mut drag, &layout);
        drag.moved(layout.slot_left(2) + 10.0 + step * 0.3, &layout);
        drag.moved(layout.slot_left(2) + 10.0 + step * 0.1, &layout);
        assert_eq!(drag.release(&layout), Outcome::Nothing);
    }

    #[test]
    fn the_tab_stays_inside_the_strip() {
        let layout = layout(3, 0);
        let mut drag = Drag::press(1, 1, 3, 0);
        start(&mut drag, &layout);
        drag.moved(-500.0, &layout);
        assert_eq!(drag.left(&layout), Some(0.0));
        assert_eq!(drag.target(&layout), Some(0));
        drag.moved(9_000.0, &layout);
        assert_eq!(drag.left(&layout), Some(layout.slot_left(2)));
        assert_eq!(drag.release(&layout), Outcome::Move { from: 1, to: 2 });
    }

    #[test]
    fn pinned_tabs_stay_among_the_pinned_ones_and_the_others_among_the_others() {
        // Two pinned tabs (narrow), three others.
        let layout = layout(5, 2);
        let mut pinned = Drag::press(1, 0, 5, 2);
        start(&mut pinned, &layout);
        let x = layout.slot_left(0) + 10.0;
        // A pinned tab needs a larger movement.
        assert!(!pinned.moved(x + threshold(false) + 1.0, &layout));
        pinned.moved(x + 9_000.0, &layout);
        assert_eq!(
            pinned.target(&layout),
            Some(1),
            "only up to the last pinned slot"
        );
        assert_eq!(pinned.release(&layout), Outcome::Move { from: 0, to: 1 });

        let mut other = Drag::press(2, 4, 5, 2);
        start(&mut other, &layout);
        other.moved(-9_000.0, &layout);
        assert_eq!(other.left(&layout), Some(layout.slot_left(2)));
        assert_eq!(other.target(&layout), Some(2), "not into the pinned area");
        assert_eq!(other.release(&layout), Outcome::Move { from: 4, to: 2 });
    }

    #[test]
    fn the_strip_shows_the_order_of_the_drop() {
        assert_eq!(display_order(4, 0, 2), vec![1, 2, 0, 3]);
        assert_eq!(display_order(4, 3, 1), vec![0, 3, 1, 2]);
        assert_eq!(display_order(3, 1, 1), vec![0, 1, 2]);
        assert_eq!(
            display_order(3, 5, 0),
            vec![0, 1, 2],
            "out of range: unchanged"
        );
    }

    #[test]
    fn keyboard_moves_stay_in_the_area() {
        assert_eq!(keyboard_target(0, 1, 4, 0), Some(1));
        assert_eq!(keyboard_target(0, -1, 4, 0), None);
        assert_eq!(keyboard_target(3, 1, 4, 0), None);
        // Pinned: 0 and 1.
        assert_eq!(
            keyboard_target(1, 1, 4, 2),
            None,
            "a pinned tab does not leave"
        );
        assert_eq!(
            keyboard_target(2, -1, 4, 2),
            None,
            "nor does another one enter"
        );
        assert_eq!(keyboard_target(0, 1, 4, 2), Some(1));
        assert_eq!(keyboard_target(3, -1, 4, 2), Some(2));
    }

    #[test]
    fn a_lonely_pinned_tab_cannot_move() {
        let layout = layout(3, 1);
        let mut drag = Drag::press(9, 0, 3, 1);
        start(&mut drag, &layout);
        drag.moved(5_000.0, &layout);
        assert_eq!(drag.target(&layout), Some(0));
        assert_eq!(drag.release(&layout), Outcome::Nothing);
    }
}
