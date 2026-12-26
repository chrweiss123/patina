// SPDX-License-Identifier: GPL-3.0-or-later
//! Paced redraws during floods of output.
//!
//! Every wake-up of a pane's terminal used to throw away the pane's picture, so a flood
//! (`cat` of a big file, `yes`) rebuilt and painted the whole pane as fast as the UI thread
//! could, and each rebuild held the terminal lock that the reader thread needs to parse more
//! output. Now a pane's picture is rebuilt at most once per [`FRAME_FLOOR`]: the first output
//! after a quiet moment still draws at once (typing stays as fast as before), output within
//! the floor marks the pane as due and a tick at the end of the interval redraws it.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use crate::session::PaneId;

/// The shortest time between two rebuilt pictures of one pane (about one frame of a 60 Hz
/// screen).
pub const FRAME_FLOOR: Duration = Duration::from_millis(16);

/// How long the ticks go on after output last had to wait for a tick, so a flood does not start
/// and stop the timer for every frame. Output that never has to wait (typing, `ping`, a spinner)
/// starts no ticks at all.
pub const TICK_GRACE: Duration = Duration::from_millis(250);

/// More remembered panes than this: the old entries are dropped (an entry older than the floor
/// means the same as none).
const PRUNE_AT: usize = 32;

/// When each pane's picture was last rebuilt, and which panes wait for the next tick.
#[derive(Debug, Default)]
pub struct Pacer {
    last: HashMap<PaneId, Instant>,
    due: BTreeSet<PaneId>,
    /// When output last had to wait for a tick (the pacing was needed).
    last_due: Option<Instant>,
}

impl Pacer {
    /// New output in `pane` at `now`: true when its picture may be rebuilt now; false when it
    /// was rebuilt less than [`FRAME_FLOOR`] ago (it is due at the next tick then).
    pub fn output(&mut self, pane: PaneId, now: Instant) -> bool {
        if self.last.len() > PRUNE_AT {
            self.prune(now);
        }
        match self.last.get(&pane) {
            Some(at) if now.saturating_duration_since(*at) < FRAME_FLOOR => {
                self.due.insert(pane);
                self.last_due = Some(now);
                false
            }
            _ => {
                self.last.insert(pane, now);
                self.due.remove(&pane);
                true
            }
        }
    }

    /// The panes whose picture is due, taken at the tick `now` (their pictures are rebuilt).
    pub fn take_due(&mut self, now: Instant) -> Vec<PaneId> {
        let due: Vec<PaneId> = std::mem::take(&mut self.due).into_iter().collect();
        for pane in &due {
            self.last.insert(*pane, now);
        }
        due
    }

    /// Whether the ticks are wanted at `now`: a pane is due, or output had to wait for a tick
    /// within [`TICK_GRACE`].
    pub fn wants_ticks(&self, now: Instant) -> bool {
        !self.due.is_empty()
            || self
                .last_due
                .is_some_and(|at| now.saturating_duration_since(at) < TICK_GRACE)
    }

    /// Forgets the entries that no longer hold anything back.
    fn prune(&mut self, now: Instant) {
        let due = &self.due;
        self.last.retain(|pane, at| {
            due.contains(pane) || now.saturating_duration_since(*at) < FRAME_FLOOR
        });
    }

    /// How many panes are remembered (tests).
    #[cfg(test)]
    fn remembered(&self) -> usize {
        self.last.len()
    }
}

/// The ticks that redraw the due panes (`Message::FrameTick`), one per [`FRAME_FLOOR`].
pub(crate) fn ticks() -> impl iced::futures::Stream<Item = crate::Message> {
    crate::ticker::every(FRAME_FLOOR, || crate::Message::FrameTick)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> PaneId {
        n
    }

    #[test]
    fn the_first_output_after_a_quiet_moment_draws_at_once() {
        let mut pacer = Pacer::default();
        let start = Instant::now();
        assert!(pacer.output(id(1), start), "nothing drawn yet");
        assert!(!pacer.wants_ticks(start + TICK_GRACE), "quiet again");
        assert!(pacer.output(id(1), start + FRAME_FLOOR), "one floor later");
        assert!(pacer.output(id(1), start + Duration::from_secs(5)));
        assert!(pacer.take_due(start + Duration::from_secs(5)).is_empty());
    }

    #[test]
    fn output_within_the_floor_waits_for_the_tick() {
        let mut pacer = Pacer::default();
        let start = Instant::now();
        assert!(pacer.output(id(1), start));
        let soon = start + Duration::from_millis(3);
        assert!(!pacer.output(id(1), soon));
        assert!(!pacer.output(id(1), soon), "still due, once");
        // Another pane has its own floor.
        assert!(pacer.output(id(2), soon));
        assert!(pacer.wants_ticks(soon));
        let tick = start + FRAME_FLOOR;
        assert_eq!(pacer.take_due(tick), vec![id(1)]);
        assert!(pacer.take_due(tick).is_empty(), "taken");
        // The tick counts as a drawn picture: output right after it waits again.
        assert!(!pacer.output(id(1), tick + Duration::from_millis(1)));
        assert_eq!(pacer.take_due(tick + FRAME_FLOOR), vec![id(1)]);
        // The ticks stop a while after the last picture.
        assert!(pacer.wants_ticks(tick + FRAME_FLOOR + Duration::from_millis(100)));
        assert!(!pacer.wants_ticks(tick + FRAME_FLOOR + TICK_GRACE));
    }

    #[test]
    fn a_drawn_picture_clears_the_due_mark() {
        let mut pacer = Pacer::default();
        let start = Instant::now();
        assert!(pacer.output(id(1), start));
        assert!(!pacer.output(id(1), start + Duration::from_millis(5)));
        // The tick came late; the next output draws itself and the pane is no longer due.
        assert!(pacer.output(id(1), start + Duration::from_millis(40)));
        assert!(pacer.take_due(start + Duration::from_millis(41)).is_empty());
    }

    #[test]
    fn output_that_never_waits_starts_no_ticks() {
        // Typing, `ping`, `tail -f`, a spinner: every output draws at once, so nothing keeps
        // the frame ticks (and a redraw of every window) going.
        let mut pacer = Pacer::default();
        let start = Instant::now();
        for n in 0..=10u32 {
            let at = start + Duration::from_millis(100) * n;
            assert!(pacer.output(id(1), at), "output {n} draws at once");
            assert!(
                !pacer.wants_ticks(at + Duration::from_millis(1)),
                "no ticks after output {n}"
            );
        }
        // A flood still keeps them going for the grace after its last waiting output.
        let flood = start + Duration::from_secs(2);
        assert!(pacer.output(id(1), flood));
        assert!(!pacer.output(id(1), flood + Duration::from_millis(2)));
        assert_eq!(pacer.take_due(flood + FRAME_FLOOR), vec![id(1)]);
        assert!(pacer.wants_ticks(flood + Duration::from_millis(200)));
        assert!(!pacer.wants_ticks(flood + Duration::from_millis(2) + TICK_GRACE));
    }

    #[test]
    fn closed_panes_are_forgotten() {
        let mut pacer = Pacer::default();
        let start = Instant::now();
        for n in 0..1000 {
            let at = start + FRAME_FLOOR * u32::try_from(n).unwrap();
            assert!(pacer.output(id(n), at));
        }
        assert!(pacer.remembered() <= PRUNE_AT + 1, "{}", pacer.remembered());
        // A due pane is kept until its tick.
        let mut pacer = Pacer::default();
        assert!(pacer.output(id(1), start));
        assert!(!pacer.output(id(1), start + Duration::from_millis(1)));
        for n in 2..100 {
            let _ = pacer.output(id(n), start + Duration::from_secs(1));
        }
        assert_eq!(pacer.take_due(start + Duration::from_secs(1)), vec![id(1)]);
    }
}
