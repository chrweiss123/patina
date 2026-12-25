// SPDX-License-Identifier: GPL-3.0-or-later
//! Many rules on much output: 200 rules (output patterns, some of them slow for engines that
//! backtrack, command ends and suggestions for a host that never matches), with automatic
//! switched on but allowed to no rule. Each round thousands of commands end with 2 KiB of
//! output, and a few with 512 KiB (only the end is scanned). Every block must be handled, no
//! event may take much longer than its time budget, the log stays bounded, and nothing is
//! asked or run.

use std::time::Duration;

use super::{Harness, Spec};
use crate::blocks::tests::{command_output, feed_session};
use crate::config;
use crate::rules::engine::EVENT_BUDGET;
use crate::rules::runtime::{Outcome, MAX_LOG};
use crate::rules::{check, RuleSet, Spec as Rule};
use crate::Message;

pub(crate) const SPEC: Spec = Spec {
    name: "many_rules",
    rounds: 3,
    budget: Duration::from_secs(180),
    hwm_cap_mib: 1024,
    heap_noise_mib: 0,
    settings,
};

/// Commands per round (before `PATINA_STRESS_SCALE`).
const COMMANDS: usize = 3000;
/// Commands with a large output per round.
const LARGE: usize = 5;
/// Commands fed at once before their blocks are handed to the rules.
const BATCH: usize = 50;

/// Patterns that take exponential time on an engine that backtracks.
const SLOW: [&str; 3] = ["(a+)+$", "(.*a){12}", r"^(\w+\s?)*$"];

fn rule(name: String, edit: impl FnOnce(&mut Rule)) -> Rule {
    let mut rule = Rule {
        name,
        message: "Seen".to_owned(),
        ..Rule::default()
    };
    edit(&mut rule);
    rule
}

fn rules() -> Vec<Rule> {
    let mut list = Vec::new();
    // 60 plain texts, half of them ignoring case.
    for k in 0..60 {
        list.push(rule(format!("text-{k}"), |r| {
            r.pattern = format!("E{k:03} ");
            r.ignore_case = k % 2 == 0;
        }));
    }
    // 60 regexes, half with captures; some mark the block or the pane.
    for k in 0..60 {
        list.push(rule(format!("regex-{k}"), |r| {
            r.regex = true;
            r.pattern = if k % 2 == 0 {
                format!(r"E{k:03} at (\w+) line (?P<line>\d+)")
            } else {
                format!("warn-{k} [a-z]+")
            };
            if k % 3 == 0 {
                r.action = "mark".to_owned();
                r.mark = if k % 2 == 0 { "block" } else { "pane" }.to_owned();
                r.message.clear();
            }
        }));
    }
    // 30 patterns that would be slow for a backtracking engine.
    for k in 0..30 {
        list.push(rule(format!("slow-{k}"), |r| {
            r.regex = true;
            r.pattern = SLOW[k % SLOW.len()].to_owned();
        }));
    }
    // 40 command ends with exit codes and command patterns.
    for k in 0..40 {
        list.push(rule(format!("end-{k}"), |r| {
            r.trigger = "command_end".to_owned();
            r.pattern.clear();
            r.exit = ["!=0", "1", "2-5", "0"][k % 4].to_owned();
            r.command_match = format!("cmd{}*", k % 10);
        }));
    }
    // 10 suggestions for a host no pane has.
    for k in 0..10 {
        list.push(rule(format!("suggest-{k}"), |r| {
            r.hosts = vec!["never-matches-*".to_owned()];
            r.pattern = "error".to_owned();
            r.action = "suggest".to_owned();
            r.message.clear();
            r.command = "uptime".to_owned();
        }));
    }
    list
}

/// Automatic is on with an allow list, but no rule may use it.
fn settings() -> config::Settings {
    let mut settings = super::settings();
    let mut set = RuleSet {
        list: rules(),
        ..RuleSet::default()
    };
    set.automatic.enabled = true;
    set.automatic.allow = vec!["uptime".to_owned()];
    check::check_set(&mut set);
    settings.rules = set;
    settings
}

/// About 2 KiB of output for command `i`: plain lines, and now and then an error or a warning
/// for the rules to find.
fn output(i: usize) -> String {
    let mut out = String::with_capacity(2200);
    let mut line = 0;
    while out.len() < 2048 {
        match (i + line) % 9 {
            0 => out += &format!("E{:03} at main line {line}\r\n", (i + line) % 60),
            4 => out += &format!("warn-{} disk aaaa\r\n", (i + line) % 60),
            _ => out += &format!("line {line} of command {i}: all fine, nothing to see here\r\n"),
        }
        line += 1;
    }
    out
}

/// 512 KiB of output that ends with a line for the slow patterns.
fn large_output() -> String {
    let mut out =
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab\r\n"
            .repeat(512 * 1024 / 82);
    out += "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa!\r\n";
    out
}

pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
    if index == 0 {
        let problems: Vec<_> = h
            .app
            .settings
            .rules
            .list
            .iter()
            .filter_map(|rule| {
                rule.problem
                    .as_ref()
                    .map(|p| (rule.name.clone(), p.clone()))
            })
            .collect();
        if !problems.is_empty() {
            return Err(format!("rules switched off: {problems:?}"));
        }
    }
    let pane = h.focused();
    let commands = h.n(COMMANDS);
    h.app.rules.handled = (0, Duration::ZERO);
    let large = large_output();
    let large_every = (commands / LARGE).max(1);
    let mut large_fed = 0;
    let mut fed = 0;
    let mut i = 0;
    while i < commands {
        let mut text = String::new();
        for j in i..(i + BATCH).min(commands) {
            let exit = j % 7;
            text += &command_output(&format!("cmd{j}"), &output(j), exit as i32);
        }
        // The large outputs, spread over the round.
        if large_fed < LARGE && i >= large_fed * large_every {
            text += &command_output("cat big.log", &large, 0);
            large_fed += 1;
        }
        i += BATCH;
        let finished = {
            let session = &h.pane(pane).ok_or("the pane is gone")?.session;
            feed_session(session, &text);
            feed_session(session, "\x1b]133;A\x07$ \x1b]133;B\x07");
            session.take_finished()
        };
        fed += finished.len();
        for info in finished {
            let _ = h.app.update(Message::CommandFinished { pane, info });
        }
        h.idle(Duration::from_millis(5))?;
    }
    let (handled, longest) = h.app.rules.handled;
    h.note("blocks", (fed as u64).into());
    h.note("longest_event_ms", (longest.as_millis() as u64).into());
    if (handled as usize) < fed || fed < commands {
        return Err(format!(
            "{handled} events handled, {fed} blocks finished of {commands} commands"
        ));
    }
    if longest > EVENT_BUDGET + Duration::from_millis(50) {
        return Err(format!("an event took {longest:?}"));
    }
    let runtime = &h.app.rules.runtime;
    if runtime.log.len() > MAX_LOG {
        return Err(format!("the rule log has {} lines", runtime.log.len()));
    }
    let over = runtime
        .log
        .iter()
        .filter(|fired| fired.outcome == Outcome::OverBudget)
        .count();
    let hits: u64 = h
        .app
        .settings
        .rules
        .list
        .iter()
        .filter_map(|rule| runtime.stats(&rule.name))
        .map(|stats| stats.hits)
        .sum();
    h.note("over_budget_in_log", (over as u64).into());
    h.note("hits", hits.into());
    if hits == 0 {
        return Err("no rule fired".to_owned());
    }
    if h.app.w.pending_run.is_some() {
        return Err("a rule asked to run a command".to_owned());
    }
    if !h.app.rules.ran.is_empty() {
        return Err(format!("rules ran commands: {:?}", h.app.rules.ran));
    }
    if h.pane(pane).is_some_and(|p| !p.line.line().is_empty()) {
        return Err("a rule typed into the pane".to_owned());
    }
    h.idle(Duration::from_millis(100))
}
