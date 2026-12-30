// SPDX-License-Identifier: GPL-3.0-or-later
//! The soak test: hours of simulated use (commands with output, typing, tabs, splits, closing,
//! search, scrolling, resizing, zoom, broadcast, palette, settings, bookmarks, windows), one
//! round per minute, back to one pane after each. The process must not grow: besides the rule
//! of every scenario (`mem::verdict`), the heap and stacks of all rounds after the warm-up must
//! show no steady climb, and files, threads and child processes must stay level
//! (`mem::soak_verdict`).
//!
//! `PATINA_SOAK_MINUTES` (default 3, 1 to 330) sets the rounds: the stress job runs the default
//! as a smoke test, the CI job `soak` runs 180. `PATINA_SOAK_SEED` (default 0x5eed, decimal or
//! 0x-hex) seeds the steps; it is in the report, so a failing run can be replayed.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use iced::Size;

use super::mem::{self, Mem};
use super::payload::{self, XorShift64};
use super::{settings, settle, Harness, Spec};
use crate::keymap::Action;
use crate::modules::broadcast::menu::Choice;
use crate::modules::broadcast::ring as broadcast;
use crate::search::SearchMsg;
use crate::view::ViewEvent;
use crate::{palette, settings_ui, Message};

/// How long one round of simulated use lasts.
const ROUND: Duration = Duration::from_secs(60);
/// Most panes and windows the steps open.
const MAX_PANES: usize = 12;
const MAX_WINDOWS: usize = 4;
const DEFAULT_SEED: u64 = 0x5eed;

/// The window sizes the steps switch between.
const SIZES: [Size; 3] = [
    Size::new(1200.0, 800.0),
    Size::new(900.0, 600.0),
    Size::new(1600.0, 1000.0),
];

/// The steps of simulated use and their weights (percent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Command,
    Typed,
    NewTab,
    Split,
    ClosePane,
    CloseTab,
    SwitchTab,
    Focus,
    Search,
    Scroll,
    Resize,
    Zoom,
    Broadcast,
    Palette,
    Settings,
    Reopen,
    Bookmark,
    Maximize,
    Window,
}

const STEPS: [(Step, usize); 19] = [
    (Step::Command, 22),
    (Step::Typed, 8),
    (Step::NewTab, 9),
    (Step::Split, 8),
    (Step::ClosePane, 8),
    (Step::CloseTab, 4),
    (Step::SwitchTab, 5),
    (Step::Focus, 4),
    (Step::Search, 5),
    (Step::Scroll, 5),
    (Step::Resize, 4),
    (Step::Zoom, 3),
    (Step::Broadcast, 3),
    (Step::Palette, 3),
    (Step::Settings, 2),
    (Step::Reopen, 2),
    (Step::Bookmark, 2),
    (Step::Maximize, 2),
    (Step::Window, 1),
];

/// What lasts from round to round.
struct State {
    rng: XorShift64,
    seed: u64,
    started: Instant,
    /// After each round: (minutes since the start, the process).
    samples: Vec<(f64, Mem)>,
    /// How often each step ran (in the order of `STEPS`).
    counts: [u64; STEPS.len()],
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// `PATINA_SOAK_MINUTES`, clamped to 1..=330 (default 3).
pub(crate) fn minutes() -> usize {
    parse_minutes(std::env::var("PATINA_SOAK_MINUTES").ok().as_deref())
}

fn parse_minutes(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse::<usize>().ok())
        .map_or(3, |minutes| minutes.clamp(1, 330))
}

/// `PATINA_SOAK_SEED` (decimal or 0x-hex; default 0x5eed).
fn seed() -> u64 {
    parse_seed(std::env::var("PATINA_SOAK_SEED").ok().as_deref())
}

fn parse_seed(value: Option<&str>) -> u64 {
    let Some(value) = value.map(str::trim) else {
        return DEFAULT_SEED;
    };
    match value.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    }
    .unwrap_or(DEFAULT_SEED)
}

/// The scenario: one round per minute, a budget of 75 s per round plus two minutes.
pub(crate) fn spec() -> Spec {
    let rounds = minutes();
    Spec {
        name: "soak",
        rounds,
        budget: Duration::from_secs(rounds as u64 * 75 + 120),
        hwm_cap_mib: 1536,
        heap_noise_mib: 64,
        settings,
    }
}

/// Rounds before the trend is taken: a fifth of them, at least 5.
fn warm_rounds(rounds: usize) -> usize {
    (rounds / 5).max(5)
}

/// The step the weights pick for `roll` (0..100).
fn pick(roll: usize) -> usize {
    let mut left = roll;
    for (index, (_, weight)) in STEPS.iter().enumerate() {
        if left < *weight {
            return index;
        }
        left -= weight;
    }
    0
}

pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
    let mut state = STATE
        .with(|cell| cell.borrow_mut().take())
        .unwrap_or_else(|| {
            let seed = seed();
            State {
                rng: XorShift64::new(seed),
                seed,
                started: Instant::now(),
                samples: Vec::new(),
                counts: [0; STEPS.len()],
            }
        });
    let result = use_for_a_minute(h, &mut state).and_then(|()| back_to_one_pane(h));
    let result = result.and_then(|()| {
        let sample = settle(h)?;
        let minute = state.started.elapsed().as_secs_f64() / 60.0;
        state.samples.push((minute, sample));
        if index + 1 == minutes() {
            finish(h, &state)
        } else {
            Ok(())
        }
    });
    STATE.with(|cell| *cell.borrow_mut() = Some(state));
    result
}

fn use_for_a_minute(h: &mut Harness, state: &mut State) -> Result<(), String> {
    let until = Instant::now() + ROUND;
    while Instant::now() < until {
        let step = pick(state.rng.below(100));
        state.counts[step] += 1;
        let kind = STEPS[step].0;
        run_step(h, &mut state.rng, kind).map_err(|error| format!("{kind:?}: {error}"))?;
        let pause = 50 + state.rng.below(251) as u64;
        h.idle(Duration::from_millis(pause))?;
    }
    Ok(())
}

fn run_step(h: &mut Harness, rng: &mut XorShift64, step: Step) -> Result<(), String> {
    let panes = h.panes();
    let pane = panes[rng.below(panes.len())];
    match step {
        Step::Command => {
            let command = match rng.below(6) {
                0 => format!("seq 1 {}", 1_000 + rng.below(49_001)),
                1 => {
                    let path = h.payload("soak-text", || payload::text(1 << 20));
                    format!("cat '{}'", path.display())
                }
                2 => "printf '\\033]133;A\\007$ \\033]133;B\\007ls\\n\\033]133;C\\007'; \
                      ls / | head -20; printf '\\033]133;D;0\\007'"
                    .to_owned(),
                3 => "printf '\\033]8;;https://example.invalid/%s\\033\\\\link %s\\033]8;;\\033\\\\\\n' a b"
                    .to_owned(),
                4 => "ls -la /usr/bin | head -200".to_owned(),
                _ => format!("printf '\\033]2;soak title {}\\007'", rng.below(1000)),
            };
            h.run_with(pane, &command, false)
        }
        Step::Typed => {
            let pane = h.pane(pane).ok_or("the pane is gone")?;
            pane.session.write(&b"echo typed\n"[..]);
            Ok(())
        }
        Step::NewTab => {
            if panes.len() < MAX_PANES {
                h.action(Action::NewTab);
            }
            Ok(())
        }
        Step::Split => {
            if panes.len() < MAX_PANES {
                h.action(if rng.below(2) == 0 {
                    Action::SplitBeside
                } else {
                    Action::SplitBelow
                });
            }
            Ok(())
        }
        Step::ClosePane => {
            if panes.len() > 3 {
                h.action(Action::ClosePane);
            }
            Ok(())
        }
        Step::CloseTab => {
            if h.app.w.tabs.len() > 2 {
                h.action(Action::CloseTab);
            }
            Ok(())
        }
        Step::SwitchTab => {
            h.action(if rng.below(2) == 0 {
                Action::NextTab
            } else {
                Action::PrevTab
            });
            Ok(())
        }
        Step::Focus => {
            h.action(
                [
                    Action::FocusLeft,
                    Action::FocusRight,
                    Action::FocusUp,
                    Action::FocusDown,
                ][rng.below(4)],
            );
            Ok(())
        }
        Step::Search => {
            h.action(Action::Search);
            let id = h.focused();
            for query in ["s", "se", "seq", "1"] {
                let _ = h
                    .app
                    .update(Message::Search(id, SearchMsg::Input(query.to_owned())));
                h.idle(Duration::from_millis(30))?;
            }
            let _ = h.app.update(Message::Search(id, SearchMsg::Next));
            let _ = h.app.update(Message::Search(id, SearchMsg::Close));
            Ok(())
        }
        Step::Scroll => {
            let lines = rng.below(200) as i32 + 1;
            let _ = h.app.update(Message::View(pane, ViewEvent::Scroll(lines)));
            h.idle(Duration::from_millis(30))?;
            let _ = h.app.update(Message::View(pane, ViewEvent::Scroll(-lines)));
            Ok(())
        }
        Step::Resize => {
            h.resize_window(SIZES[rng.below(SIZES.len())]);
            Ok(())
        }
        Step::Zoom => {
            h.action([Action::ZoomIn, Action::ZoomOut, Action::ZoomReset][rng.below(3)]);
            Ok(())
        }
        Step::Broadcast => {
            let _ = h.app.broadcast_choice(Choice::AllInTab);
            if h.app.tab().input_line.is_none() {
                let _ = h.app.toggle_input_line();
            }
            let _ = h.app.update(Message::Broadcast(broadcast::Msg::Input(
                "echo to all".to_owned(),
            )));
            let _ = h.app.update(Message::Broadcast(broadcast::Msg::Submit));
            h.idle(Duration::from_millis(200))?;
            if h.app.tab().input_line.is_some() {
                let _ = h.app.toggle_input_line();
            }
            let _ = h.app.broadcast_choice(Choice::Stop);
            Ok(())
        }
        Step::Palette => {
            h.action(Action::CommandPalette);
            let _ = h
                .app
                .update(Message::Palette(palette::Msg::Query("split".to_owned())));
            h.idle(Duration::from_millis(50))?;
            let _ = h.app.update(Message::Palette(palette::Msg::Close));
            Ok(())
        }
        Step::Settings => {
            h.action(Action::OpenSettings);
            h.idle(Duration::from_millis(100))?;
            let _ = h.app.update(Message::Settings(settings_ui::Message::Close));
            Ok(())
        }
        Step::Reopen => {
            if panes.len() < MAX_PANES {
                h.action(Action::ReopenClosed);
            }
            Ok(())
        }
        Step::Bookmark => {
            h.action(Action::ToggleBookmark);
            Ok(())
        }
        Step::Maximize => {
            h.action(Action::MaximizePane);
            Ok(())
        }
        Step::Window => {
            if h.app.window_count() < MAX_WINDOWS {
                let _ = h.app.open_window_for_test();
            }
            Ok(())
        }
    }
}

/// Closes every window but the first, then every tab and pane but one.
fn back_to_one_pane(h: &mut Harness) -> Result<(), String> {
    let first = h
        .app
        .windows()
        .map(|win| win.key)
        .next()
        .ok_or("no window")?;
    loop {
        let other = h.app.windows().map(|win| win.key).find(|key| *key != first);
        let Some(key) = other else {
            break;
        };
        let before = h.app.window_count();
        h.app.make_acting(key);
        let _ = h.app.close_window();
        let current = h.app.current;
        h.app.make_acting(current);
        if h.app.window_count() >= before {
            return Err("a window did not close".into());
        }
    }
    h.app.make_acting(first);
    h.close_to_one_pane()?;
    h.idle(Duration::from_millis(200))
}

/// The last round: the trend over the rounds after the warm-up, the report notes.
fn finish(h: &mut Harness, state: &State) -> Result<(), String> {
    let series: Vec<serde_json::Value> = state
        .samples
        .iter()
        .map(|(minute, mem)| {
            serde_json::json!([
                (minute * 10.0).round() / 10.0,
                mem.anon_mib(),
                mem.rss_mib(),
                mem.fds,
                mem.threads
            ])
        })
        .collect();
    let steps: serde_json::Map<String, serde_json::Value> = STEPS
        .iter()
        .zip(state.counts)
        .map(|((step, _), count)| (format!("{step:?}"), count.into()))
        .collect();
    h.note("soak_minutes", state.samples.len().into());
    h.note("seed", format!("{:#x}", state.seed).into());
    h.note("steps", steps.into());
    h.note("series", series.into());
    let warm = warm_rounds(state.samples.len());
    let Some(after) = state.samples.get(warm..).filter(|after| after.len() >= 2) else {
        // A short run (the smoke test in the stress job): the rule of every scenario only.
        return Ok(());
    };
    let points: Vec<(f64, u64)> = after.iter().map(|(m, mem)| (*m, mem.anon_kib)).collect();
    let trend = mem::trend(&points).ok_or("no trend")?;
    h.note(
        "slope_mib_per_hour",
        ((trend.slope_mib_per_hour * 100.0).round() / 100.0).into(),
    );
    h.note(
        "first_quarter_mib",
        ((trend.first_quarter_mib * 10.0).round() / 10.0).into(),
    );
    h.note(
        "last_quarter_mib",
        ((trend.last_quarter_mib * 10.0).round() / 10.0).into(),
    );
    let (first, last) = (after[0].1, after[after.len() - 1].1);
    mem::soak_verdict(
        &trend,
        (first.fds, last.fds),
        (first.threads, last.threads),
        (first.children, last.children),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_weights_add_up_to_100_and_every_roll_picks_a_step() {
        assert_eq!(STEPS.iter().map(|(_, weight)| weight).sum::<usize>(), 100);
        assert_eq!(STEPS[pick(0)].0, Step::Command);
        assert_eq!(STEPS[pick(21)].0, Step::Command);
        assert_eq!(STEPS[pick(22)].0, Step::Typed);
        assert_eq!(STEPS[pick(99)].0, Step::Window);
    }

    #[test]
    fn minutes_and_seed_from_the_environment() {
        assert_eq!(parse_minutes(None), 3);
        assert_eq!(parse_minutes(Some("180")), 180);
        assert_eq!(parse_minutes(Some("0")), 1);
        assert_eq!(parse_minutes(Some("9999")), 330);
        assert_eq!(parse_minutes(Some("x")), 3);
        assert_eq!(parse_seed(None), 0x5eed);
        assert_eq!(parse_seed(Some("0x10")), 16);
        assert_eq!(parse_seed(Some("42")), 42);
        assert_eq!(parse_seed(Some("zz")), 0x5eed);
    }

    #[test]
    fn the_warm_up_is_a_fifth_but_at_least_five_rounds() {
        assert_eq!(warm_rounds(3), 5);
        assert_eq!(warm_rounds(180), 36);
    }
}
