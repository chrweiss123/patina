// SPDX-License-Identifier: GPL-3.0-or-later
//! A broadcast over many panes in several windows, chosen by a saved selection's pattern,
//! with some panes left out: a command of the input line, its outputs compared (every
//! shell prints its own process id), grouped again without numbers, then a flood that
//! fills every pane's capture. The left out panes must get nothing, the captures must stop
//! at their limit and everything must be gone after the broadcast ends.

use std::time::{Duration, Instant};

use super::{settings, Harness, Spec};
use crate::broadcast::{self, RingId};
use crate::broadcast_app::CardMsg;
use crate::broadcast_menu::Choice;
use crate::broadcast_saved::Selection;
use crate::keymap::Action;
use crate::session::PaneId;
use crate::{compare_app, compare_card, config, Message};

pub(crate) const SPEC: Spec = Spec {
    name: "broadcast_many",
    rounds: 4,
    budget: Duration::from_secs(150),
    hwm_cap_mib: 1536,
    heap_noise_mib: 0,
    settings: compare_settings,
};

/// The comparison on; a short scrollback, since the scenario is about the broadcast and its
/// captures (48 full scrollbacks per round only stir the allocator, see `WARM_ROUNDS`).
fn compare_settings() -> config::Settings {
    let mut settings = settings();
    settings.broadcast.compare_outputs = true;
    settings.terminal.scrollback_lines = 1_000;
    settings
}

/// What the first command prints in every pane it reaches (and in no other).
const TOKEN: &str = "bc-same";

pub(crate) fn round(h: &mut Harness, _: usize) -> Result<(), String> {
    let first = h.app.w.key;
    let (windows, per_tab) = (h.n(4), h.n(6));
    // 1. Windows with two tabs of panes each; every pane gets a name the pattern matches.
    fill_window(h, per_tab);
    while h.app.window_count() < windows {
        let before = h.app.window_count();
        let _ = h.app.open_window_for_test();
        if h.app.window_count() <= before {
            return Err("no further window opened".into());
        }
        fill_window(h, per_tab);
    }
    let panes = h.panes();
    for (index, pane) in panes.iter().enumerate() {
        let pane = h.app.any_pane_mut(*pane).ok_or("a pane went away")?;
        pane.name = Some(format!("bc-{index}"));
    }
    // Every shell is ready before anything is broadcast.
    for pane in &panes {
        let marker = h.start(*pane, "true", false)?;
        if !h.wait_for(*pane, &marker, Duration::from_secs(30))? {
            return Err(format!("pane {pane} did not answer"));
        }
    }
    // 2. A saved selection with the pattern `bc-*` takes in every pane of every window.
    h.app.make_acting(first);
    h.app.selections.list = vec![Selection {
        name: "stress".into(),
        hosts: Vec::new(),
        patterns: vec!["bc-*".into()],
    }];
    let _ = h.app.broadcast_choice(Choice::Apply(0));
    let ring = h
        .app
        .tab()
        .ring()
        .ok_or("the selection started no broadcast")?;
    let scope = h.app.ring_scope(ring);
    if scope.len() != panes.len() {
        return Err(format!(
            "the broadcast has {} of {} panes",
            scope.len(),
            panes.len()
        ));
    }
    // 3. Every fifth pane is left out; the input line of the first window sends.
    let excluded: Vec<PaneId> = panes.iter().copied().skip(4).step_by(5).collect();
    for pane in &excluded {
        let _ = h
            .app
            .update(Message::Broadcast(broadcast::Msg::TogglePane(*pane)));
    }
    let included = panes.len() - excluded.len();
    if h.app.tab().input_line.is_none() {
        let _ = h.app.toggle_input_line();
    }
    submit(h, "printf 'bc-%s\\n' same; echo $$")?;
    let outcome = compared(h, Duration::from_secs(60))?;
    // Each shell has its own process id: as many groups as panes that took part.
    if outcome.pane_count() != included || outcome.groups.len() != included {
        return Err(format!(
            "{} panes in {} groups ({} special), {included} expected in as many groups",
            outcome.pane_count(),
            outcome.groups.len(),
            outcome.special.len()
        ));
    }
    h.note("groups", outcome.groups.len().into());
    // Without numbers, all are the same.
    card(h, compare_card::Msg::Numbers(true));
    let regrouped = h.app.compare.outcome.clone().ok_or("no result")?;
    if regrouped.groups.len() != 1 || regrouped.groups[0].members.len() != included {
        return Err(format!(
            "{} groups without numbers, 1 expected",
            regrouped.groups.len()
        ));
    }
    card(h, compare_card::Msg::Numbers(false));
    for pane in &excluded {
        let text = h
            .pane(*pane)
            .ok_or("a pane went away")?
            .session
            .visible_text();
        if text.contains(TOKEN) || text.contains("bc-%s") {
            return Err(format!("the left out pane {pane} got the command"));
        }
    }
    // 4. A flood: every capture stops at its limit, the result still comes.
    submit(h, "seq 1 100000")?;
    let started = Instant::now();
    let flood = compared(h, Duration::from_secs(90))?;
    if flood.pane_count() != included || !flood.panes.iter().all(|pane| pane.truncated) {
        return Err(format!(
            "{} of {} captures were cut at the limit",
            flood.panes.iter().filter(|pane| pane.truncated).count(),
            flood.pane_count()
        ));
    }
    let bytes: usize = flood.panes.iter().map(|pane| pane.text.len()).sum();
    h.note("compared_text_kib", (bytes / 1024).into());
    h.note(
        "flood_secs",
        (started.elapsed().as_secs_f64().round() as u64).into(),
    );
    card(h, compare_card::Msg::ClearMarks);
    if h.app.compare.marks {
        return Err("the marks stayed".into());
    }
    let _ = h.app.broadcast_choice(Choice::Stop);
    if !h.app.ring_scope(ring).is_empty() {
        return Err("the broadcast did not end".into());
    }
    finished(h, ring)?;
    h.note("windows", windows.into());
    h.note("panes", panes.len().into());
    // 5. Back to one window with one pane; the terminals of the closed panes must go.
    let terms: Vec<_> = panes
        .iter()
        .filter_map(|id| {
            h.pane(*id)
                .map(|pane| (*id, std::sync::Arc::downgrade(&pane.session.term)))
        })
        .collect();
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
    while h.app.w.tabs.len() > 1 {
        let before = h.app.w.tabs.len();
        h.action(Action::CloseTab);
        if h.app.w.tabs.len() >= before {
            return Err("a tab did not close (a question?)".into());
        }
    }
    while h.app.tab().panes.len() > 1 {
        let before = h.app.tab().panes.len();
        h.action(Action::ClosePane);
        if h.app.tab().panes.len() >= before {
            return Err("a pane did not close (a question?)".into());
        }
    }
    let kept = h.panes();
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let alive = terms
            .iter()
            .filter(|(id, term)| !kept.contains(id) && term.strong_count() > 0)
            .count();
        if alive == 0 {
            break;
        }
        if Instant::now() >= until {
            return Err(format!("{alive} closed pane(s) keep their terminal alive"));
        }
        h.idle(Duration::from_millis(50))?;
    }
    h.idle(Duration::from_millis(200))
}

/// The acting window gets `per_tab` panes in its tab and a second tab with as many.
fn fill_window(h: &mut Harness, per_tab: usize) {
    for tab in 0..2 {
        if tab == 1 {
            h.action(Action::NewTab);
        }
        for split in 1..per_tab {
            h.action(if split % 2 == 0 {
                Action::SplitBelow
            } else {
                Action::SplitBeside
            });
        }
    }
}

/// Types `line` into the input line of the acting window and presses Enter.
fn submit(h: &mut Harness, line: &str) -> Result<(), String> {
    let _ = h
        .app
        .update(Message::Broadcast(broadcast::Msg::Input(line.to_owned())));
    let _ = h.app.update(Message::Broadcast(broadcast::Msg::Submit));
    if h.app.compare.run.is_none() {
        return Err(format!("`{line}` started no comparison"));
    }
    Ok(())
}

/// Takes in output and ticks the comparison (as its subscription does) until the result is
/// there.
fn compared(
    h: &mut Harness,
    limit: Duration,
) -> Result<std::sync::Arc<crate::compare::Outcome>, String> {
    let until = Instant::now() + limit;
    while h.app.compare.run.is_some() {
        if Instant::now() >= until {
            return Err(format!("no result within {limit:?}"));
        }
        h.idle(Duration::from_millis(250))?;
        let _ = h.app.update(Message::Compare(compare_app::Msg::Tick));
    }
    h.app
        .compare
        .outcome
        .clone()
        .ok_or_else(|| "the run ended without a result".into())
}

/// A message of the result card (opened first, as a click on the bar's button does).
fn card(h: &mut Harness, message: compare_card::Msg) {
    let _ = h.app.update(Message::Broadcast(broadcast::Msg::ShowResult));
    let _ = h
        .app
        .update(Message::BroadcastCard(CardMsg::Result(message)));
}

/// After the broadcast ended: no capture collects and nothing of the comparison is left.
fn finished(h: &Harness, ring: RingId) -> Result<(), String> {
    let armed = h
        .panes()
        .into_iter()
        .filter(|pane| {
            h.pane(*pane)
                .is_some_and(|pane| pane.session.capture().armed())
        })
        .count();
    if armed > 0 {
        return Err(format!("{armed} capture(s) still collect"));
    }
    let compare = &h.app.compare;
    if compare.run.is_some() || compare.outcome.is_some() || compare.ring == Some(ring) {
        return Err("the comparison outlived its broadcast".into());
    }
    if h.app.windows().any(|win| win.broadcast_card.is_some()) {
        return Err("a result card stayed open".into());
    }
    Ok(())
}
