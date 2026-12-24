// SPDX-License-Identifier: GPL-3.0-or-later
//! The performance meter at its shortest interval for ten minutes (simulated time, real
//! `/proc`): 1200 samples, the detail card (with the process scan) on every fourth, the
//! header drawn after each. The history stays bounded and sampling stays cheap.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::mem::{self, Mem};
use super::{Harness, Spec};
use crate::meter::collect::Sampler;
use crate::meter::fs::RealFs;
use crate::meter::{history, Plan};
use crate::{config, Message};

pub(crate) const SPEC: Spec = Spec {
    name: "meter_half_second",
    rounds: 4,
    budget: Duration::from_secs(120),
    hwm_cap_mib: 1024,
    heap_noise_mib: 0,
    settings,
};

fn settings() -> config::Settings {
    let mut settings = super::settings();
    settings.meter.enabled = true;
    settings.meter.interval_ms = 500;
    settings
}

/// The sampler and the simulated clock live across the rounds.
struct State {
    sampler: Sampler,
    clock: Instant,
    times: Vec<Duration>,
    longest_history: usize,
    after_first: Option<Mem>,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<State>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
    let mut state = STATE
        .with(|cell| cell.borrow_mut().take())
        .unwrap_or_else(|| State {
            sampler: Sampler::new(),
            clock: Instant::now(),
            times: Vec::new(),
            longest_history: 0,
            after_first: None,
        });
    let result = samples(h, index, &mut state);
    let keep = index + 1 < SPEC.rounds && result.is_ok();
    STATE.with(|cell| *cell.borrow_mut() = keep.then_some(state));
    result
}

fn samples(h: &mut Harness, index: usize, state: &mut State) -> Result<(), String> {
    if h.app.meter.is_none() {
        return Err("the meter is not on".into());
    }
    let fs = RealFs;
    let interval = Duration::from_millis(500);
    let stale = interval * 2 + Duration::from_secs(1);
    let count = h.n(1200) / SPEC.rounds;
    for sample in 0..count {
        let card = sample % 4 == 0;
        let plan = Plan::new(&h.app.settings.meter, card);
        state.clock += interval;
        let started = Instant::now();
        let readings =
            state
                .sampler
                .sample(&fs, &plan, state.clock, crate::clock::now_secs(), stale);
        let snapshot = state.sampler.snapshot(&plan, readings, state.clock);
        state.times.push(started.elapsed());
        if let Some(data) = &snapshot.card {
            for (item, ring) in &data.history {
                let len = ring.points().count();
                if len > history::MAX_SAMPLES {
                    return Err(format!("{item:?} keeps {len} samples"));
                }
                state.longest_history = state.longest_history.max(len);
            }
        }
        h.app.w.meter_card = card;
        let _ = h.app.update(Message::Meter(Arc::new(snapshot)));
        h.painter.frame(&h.app);
    }
    h.idle(Duration::from_millis(20))?;
    let mut sorted = state.times.clone();
    sorted.sort();
    let mean = sorted.iter().sum::<Duration>().as_secs_f64() * 1000.0 / sorted.len().max(1) as f64;
    let p95 = sorted
        .get(sorted.len() * 95 / 100)
        .copied()
        .unwrap_or_default();
    h.note("sample_mean_ms", ((mean * 100.0).round() / 100.0).into());
    h.note("sample_p95_ms", (p95.as_secs_f64() * 1000.0).round().into());
    h.note("longest_history", state.longest_history.into());
    if p95 > Duration::from_millis(50) {
        return Err(format!(
            "95 % of the samples took up to {p95:?} (limit 50 ms)"
        ));
    }
    // A stricter rule than the generic one: the meter holds bounded rings only.
    mem::trim();
    let now = Mem::sample();
    match state.after_first {
        None if index == 0 => state.after_first = Some(now),
        Some(first) if index + 1 == SPEC.rounds => {
            let grown = now.anon_kib.saturating_sub(first.anon_kib);
            h.note("anon_growth_kib", grown.into());
            if grown > 4 * 1024 {
                return Err(format!(
                    "heap and stacks grew by {grown} KiB (allowed 4 MiB)"
                ));
            }
        }
        _ => {}
    }
    if index + 1 == SPEC.rounds
        && h.n(1200) >= 1200
        && state.longest_history < history::MAX_SAMPLES - 10
    {
        return Err(format!(
            "after ten minutes the history holds only {} samples",
            state.longest_history
        ));
    }
    Ok(())
}
