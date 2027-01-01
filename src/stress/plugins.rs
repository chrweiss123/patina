// SPDX-License-Identifier: GPL-3.0-or-later
//! Many plugins (API 7, Lua) under load, as the app runs them: 24 calm plugins with a sidebar view,
//! commands, a counter and a mark rule that count the events they get, and the ones that
//! misbehave: one that floods the UI thread with toasts, events and refreshes, one that spins
//! until its time limit on every event, one that eats memory, one that fails on every call,
//! one that is slow, one with a big tree, one with a pane that embeds a terminal.
//!
//! The ticks, the calls (one thread per plugin, as `App::plugin_calls` makes them), the answers
//! and the requests go through the same code as in the app; only the iced tasks are replaced by
//! threads. Every round loads all plugins, drives them for several seconds, then unloads all
//! of them while their calls are still under way. Fails when the UI thread stood still for
//! seconds, a calm plugin missed most of its events (the others held it up), a plugin that
//! was switched off shows up as failed, a worker or a thread stays behind, or memory grows.

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use patina_ids::PluginId;
use patina_plugin_host::{Call, Runtime};

use super::{settings, Harness, Spec};
use crate::plugin::{archive, install};
use crate::plugin_app::{run_calls, Answer, Deps, Msg, Plugins, State, Why};
use crate::Message;

pub(crate) const SPEC: Spec = Spec {
    name: "plugin_load",
    rounds: 4,
    budget: Duration::from_secs(240),
    hwm_cap_mib: 1536,
    heap_noise_mib: 0,
    settings,
};

/// Calm plugins (before `PATINA_STRESS_SCALE`).
const CALM: usize = 24;
/// Steps of a round: a step is a tick of the app (100 ms) with three events.
const STEPS: usize = 90;
/// The UI thread may stand still this long at most (a frame or an update).
const STALL: Duration = Duration::from_secs(3);

const RIGHTS: &[&str] = &[
    "dock.sidebar",
    "dock.command",
    "dock.topbar",
    "dock.mark",
    "events.block",
    "events.pane",
    "events.focus",
    "store",
    "ui.toast",
    "events.publish",
    "dock.refresh",
    "dock.pane",
];

const CALM_LUA: &str = r#"
function init()
  patina.docks.register{
    views = {{id = "main", title = "t", dock = "left"}},
    commands = {{id = "go", title = "t", category = "demo"}, {id = "report", title = "t", category = "demo"}},
    bar_items = {{id = "count", bar = "top-bar", title = "t", content = {counter = {label = "t", value = 0}}}},
    marks = {{id = "m", pattern = "calm-[0-9]+", color = "info"}},
  }
  patina.events.subscribe{"block.finished", "pane.opened", "pane.closed", "focus.changed"}
end
local function n() return tonumber(patina.store.get("n")) or 0 end
function view(id, size)
  local rows = {}
  for i = 1, 100 do rows[#rows + 1] = ui.text("row " .. i .. " of " .. n()) end
  return ui.column(rows)
end
function on_event(e)
  patina.store.set("n", tostring(n() + 1))
  patina.events.publish("count", tostring(n()))
end
function on_command(id, args)
  if id == "report" then patina.toast.show("info", "n=" .. n()) end
end
"#;

/// The same shape as a calm plugin, with what is wrong with it in `init` and `on_event`.
fn hostile(event: &str, extra_init: &str) -> String {
    format!(
        r#"
function init()
  patina.docks.register{{
    views = {{{{id = "main", title = "t", dock = "left"}}}},
    commands = {{{{id = "go", title = "t", category = "demo"}}, {{id = "report", title = "t", category = "demo"}}}},
    bar_items = {{{{id = "count", bar = "top-bar", title = "t", content = {{counter = {{label = "t", value = 0}}}}}}}},
    marks = {{{{id = "m", pattern = "calm-[0-9]+", color = "info"}}}},
    {extra_init}
  }}
  patina.events.subscribe{{"block.finished", "pane.opened", "pane.closed", "focus.changed"}}
end
function view(id, size) return ui.column{{ ui.text("hostile") }} end
function on_command(id, args) on_event(nil) end
function on_event(e)
{event}
end
"#
    )
}

/// What the plugins of a round are: id, script and the pane or big-tree extras.
fn plugins(calm: usize) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = (0..calm)
        .map(|i| (format!("calm-{i:02}"), CALM_LUA.to_owned()))
        .collect();
    let spam = r#"
  for i = 1, 3000 do
    pcall(patina.toast.show, "info", string.rep("flood", 100))
    pcall(patina.events.publish, "count", "1")
    pcall(patina.docks.refresh, "main")
  end
  for i = 1, 10 do pcall(patina.store.set, "blob" .. i, string.rep("x", 200000)) end"#;
    // A loop until the time limit of a call ends it (the app's limit is five seconds).
    let hog = "  local x = 0\n  while true do x = x + 1 end";
    // Memory: strings until the limit of a call is reached.
    let bomb = "  local t = {}\n  for i = 1, 1e9 do t[i] = string.rep(\"x\", 15000000) .. i end";
    let crash = "  error(\"boom\")";
    // A few milliseconds of work on every event, below the share a plugin may hold its worker.
    let slow = "  local x = 0\n  for i = 1, 200000 do x = x + i end";
    for (id, event) in [
        ("spam", spam),
        ("hog", hog),
        ("bomb", bomb),
        ("crash", crash),
        ("slow", slow),
    ] {
        list.push((id.to_owned(), hostile(event, "")));
    }
    // A sidebar view of five thousand nodes (more than the 3000 that are drawn).
    list.push((
        "big".to_owned(),
        r#"
function init()
  patina.docks.register{views = {{id = "main", title = "t", dock = "left"}}}
end
function view(id, size)
  local rows = {}
  for i = 1, 5000 do rows[#rows + 1] = ui.text("row " .. i) end
  return ui.column(rows)
end
"#
        .to_owned(),
    ));
    list.push((
        "term".to_owned(),
        r#"
function init()
  patina.docks.register{pane_types = {{kind = "t", title = "t", embeds_terminal = true}}}
end
function pane(kind, id, size) return ui.column{ ui.text("pane " .. id) } end
"#
        .to_owned(),
    ));
    list
}

fn docks_of(id: &str) -> &'static str {
    match id {
        "big" => "sidebar = [\"main\"]",
        "term" => "pane = [\"t\"]",
        _ => "sidebar = [\"main\"]\ncommand = [\"go\", \"report\"]\ntopbar = [\"count\"]\nmark = [\"m\"]",
    }
}

fn manifest(id: &str, rights: &[&str]) -> String {
    let mut m = format!(
        "id = \"{id}\"\nname = \"Stress\"\nversion = \"1.0.0\"\napi = 7\nauthors = [\"Jane Doe\"]\nlicense = \"MIT\"\ndescription = \"A stress plugin.\"\nscript = \"main.lua\"\n"
    );
    for r in rights {
        m += &format!("\n[[rights]]\nid = \"{r}\"\nwhy = \"Because.\"\n");
    }
    m + &format!(
        "\n[docks]\n{}\n\n[l10n]\nfiles = [\"l10n/en.ftl\"]\n",
        docks_of(id)
    )
}

/// Installs the plugins into the data folder with every right they ask for, and makes the
/// state of the app with them.
fn install_all(h: &mut Harness, list: &[(String, String)]) -> Result<(), String> {
    let data = h.dir().join("plugin-data");
    std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    for (id, script) in list {
        let rights: Vec<&str> = RIGHTS
            .iter()
            .copied()
            .filter(|r| match id.as_str() {
                "big" => *r == "dock.sidebar",
                "term" => *r == "dock.pane",
                _ => *r != "dock.pane",
            })
            .collect();
        let files = [
            ("main.lua".to_owned(), script.as_bytes().to_vec()),
            ("l10n/en.ftl".to_owned(), b"t = Title\n".to_vec()),
        ]
        .into();
        let bytes = archive::pack(&manifest(id, &rights), files, None)
            .and_then(|p| p.to_bytes())
            .map_err(|e| format!("{id}: {e}"))?;
        let review = install::inspect(&bytes, &data).map_err(|e| format!("{id}: {e:?}"))?;
        let granted = rights.iter().map(|r| (*r).to_owned()).collect();
        install::commit(
            &review,
            Some(&granted),
            Some(&Default::default()),
            true,
            &data,
            100,
        )
        .map_err(|e| format!("{id}: {e:?}"))?;
    }
    let (installed, problems) = install::list(&data);
    if !problems.is_empty() {
        return Err(format!("the plugin folder has problems: {problems:?}"));
    }
    let mut deps = Deps::production();
    deps.engine = std::sync::Arc::new(crate::customize::rig::AllowAll);
    h.app.plugins = Plugins::new(Some(data), false, deps);
    h.app.plugins.set_listed(installed, problems);
    Ok(())
}

/// Calls into plugins on threads of their own, one per plugin as in the app, and the answers
/// that came back.
struct Drive {
    runtime: Runtime,
    tx: mpsc::Sender<Vec<Answer>>,
    rx: mpsc::Receiver<Vec<Answer>>,
    pending: usize,
    /// The longest the UI thread stood still, and in what.
    stall: Duration,
    stalled_in: &'static str,
}

impl Drive {
    fn new(runtime: Runtime) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            runtime,
            tx,
            rx,
            pending: 0,
            stall: Duration::ZERO,
            stalled_in: "",
        }
    }

    fn stalled(&mut self, took: Duration, what: &'static str) {
        if took > self.stall {
            (self.stall, self.stalled_in) = (took, what);
        }
    }

    fn launch(&mut self, plugins: &Plugins, calls: Vec<(PluginId, Call, Why)>) {
        let mut groups: BTreeMap<PluginId, Vec<(PluginId, Call, Why)>> = BTreeMap::new();
        for call in calls {
            groups.entry(call.0.clone()).or_default().push(call);
        }
        for (plugin, group) in groups {
            let (runtime, tx) = (self.runtime.clone(), self.tx.clone());
            let instance = plugins.instance_of(&plugin);
            self.pending += 1;
            std::thread::spawn(move || {
                let _ = tx.send(run_calls(runtime, group, instance));
            });
        }
    }

    /// The answers that are there, given to the app like the app's own messages.
    fn collect(&mut self, h: &mut Harness) {
        while let Ok(answers) = self.rx.try_recv() {
            self.pending -= 1;
            let started = Instant::now();
            let what = answers.first().map_or("answers", |a| match a.why {
                Why::Tree(_) => "the answer with a tree",
                Why::Event => "the answer to events",
                _ => "answers",
            });
            let _ = h.app.update(Message::Plugin(Msg::Answered(answers)));
            self.stalled(started.elapsed(), what);
        }
    }

    /// Takes in answers and frames for `time`; the time a frame or an update took beyond that
    /// is the UI standing still.
    fn slice(&mut self, h: &mut Harness, time: Duration) -> Result<(), String> {
        let until = Instant::now() + time;
        loop {
            self.collect(h);
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            let part = left.min(Duration::from_millis(10));
            let started = Instant::now();
            h.idle(part)?;
            self.stalled(started.elapsed().saturating_sub(part), "a frame or a timer");
        }
    }

    /// Waits for every call that is under way (their time limits end them).
    fn finish(&mut self, h: &mut Harness) -> Result<(), String> {
        let until = Instant::now() + Duration::from_secs(60);
        while self.pending > 0 {
            if Instant::now() > until {
                return Err(format!("{} groups of calls never answered", self.pending));
            }
            self.slice(h, Duration::from_millis(50))?;
        }
        Ok(())
    }
}

fn block(n: u64) -> patina_events::Event {
    patina_events::Event::BlockFinished {
        pane: patina_ids::PaneId(1),
        block: n,
        exit: Some(0),
        millis: 1,
    }
}

/// Loads every plugin on a thread of its own, as the app does in the background.
fn load_all(h: &mut Harness, ids: &[String]) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    for id in ids {
        let job = h
            .app
            .plugins
            .prepare_load(id)
            .ok_or_else(|| format!("{id} does not load"))?;
        let (tx, id) = (tx.clone(), id.clone());
        let instance = job.instance();
        std::thread::spawn(move || {
            let _ = tx.send((id, instance, job.run()));
        });
    }
    for _ in ids {
        let (id, instance, result) = rx
            .recv_timeout(Duration::from_secs(120))
            .map_err(|_| "a plugin did not load in time".to_owned())?;
        h.app.plugins.finish_load(&id, instance, result);
    }
    h.app.sync_plugin_keys();
    Ok(())
}

/// Hands the requests of the plugins that wait to the app, as the tick does; the toasts of the
/// plugins' `report` command are returned as numbers instead.
fn requests(h: &mut Harness) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    loop {
        let taken = h.app.plugins.take_requests();
        if taken.is_empty() {
            return out;
        }
        for request in taken {
            match request {
                crate::plugin_app::Request::Toast { plugin, text, .. } => {
                    if let Some(n) = text.strip_prefix("n=").and_then(|n| n.parse().ok()) {
                        out.insert(plugin.0, n);
                    }
                }
                other => {
                    let _ = h.app.plugin_request_handle(other);
                }
            }
        }
    }
}

/// How many events each calm plugin has counted so far (asks every one for its `report`).
fn counted(
    h: &mut Harness,
    drive: &mut Drive,
    calm: &[String],
) -> Result<BTreeMap<String, u64>, String> {
    requests(h);
    for id in calm {
        drive
            .runtime
            .call(
                &PluginId(id.clone()),
                Call::Command {
                    id: "report".into(),
                    args: vec![],
                },
                Duration::from_secs(30),
            )
            .map_err(|e| format!("{id}: report: {e}"))?;
    }
    Ok(requests(h))
}

/// One tick of the app with three events, the calls it makes (and commands and refreshes of the
/// trees now and then) on their threads, the answers that came, and 100 ms of frames.
fn step_of(
    h: &mut Harness,
    drive: &mut Drive,
    ids: &[String],
    round: usize,
    step: usize,
    published: &mut u64,
) -> Result<(), String> {
    for _ in 0..3 {
        *published += 1;
        h.app
            .plugin_event(block(round as u64 * 1_000_000 + *published));
    }
    let tick = Instant::now();
    let (task, mut calls) = h.app.plugin_tick_calls();
    drop(task);
    drive.stalled(tick.elapsed(), "the tick");
    if step.is_multiple_of(5) {
        for id in ids.iter().filter(|id| *id != "big" && *id != "term") {
            calls.push((
                PluginId(id.clone()),
                Call::Command {
                    id: "go".into(),
                    args: vec![],
                },
                Why::Command,
            ));
        }
    }
    if step.is_multiple_of(10) {
        let keys: Vec<_> = h.app.plugins.trees.keys().cloned().collect();
        calls.extend(h.app.plugin_tree_calls(keys));
    }
    calls.extend(h.app.plugin_tree_calls(h.app.plugin_wanted_trees()));
    drive.launch(&h.app.plugins, calls);
    // Panes come and go, which the plugins hear of.
    if step % 10 == 5 {
        h.action(crate::keymap::Action::NewTab);
    } else if step % 10 == 9 && h.app.w.tabs.len() > 1 {
        h.action(crate::keymap::Action::CloseTab);
    }
    drive.slice(h, Duration::from_millis(100))?;
    if drive.stall > STALL {
        return Err(format!(
            "the UI thread stood still for {:?} in step {step} ({})",
            drive.stall, drive.stalled_in
        ));
    }
    Ok(())
}

pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
    let calm = h.n(CALM);
    let list = plugins(calm);
    let ids: Vec<String> = list.iter().map(|(id, _)| id.clone()).collect();
    let calm_ids: Vec<String> = ids.iter().take(calm).cloned().collect();
    if index == 0 {
        install_all(h, &list)?;
    }
    let started = Instant::now();
    load_all(h, &ids)?;
    h.note("load_ms", (started.elapsed().as_millis() as u64).into());
    let runtime = h
        .app
        .plugins
        .runtime_handle()
        .ok_or("the plugins have no worker")?;
    let mut drive = Drive::new(runtime);
    let expect_running = ids.len();
    let running = h.app.plugins.list.iter().filter(|p| p.running()).count();
    if running != expect_running {
        let not: Vec<String> = h
            .app
            .plugins
            .list
            .iter()
            .filter(|p| !p.running())
            .map(|p| format!("{}: {:?}", p.id(), p.state))
            .collect();
        return Err(format!(
            "{running} of {expect_running} plugins run after the load: {not:?}"
        ));
    }
    // The big sidebar view is open, the pane of the terminal plugin too.
    h.app.w.plugin_side.open = Some(("big".to_owned(), "main".to_owned()));
    let _ = h.app.open_plugin_pane("term", "t", false);
    let term_pane = h.focused();
    let before = counted(h, &mut drive, &calm_ids)?;
    let runs_before: BTreeMap<String, u64> = calm_ids
        .iter()
        .map(|id| (id.clone(), h.app.plugins.instance_of(&PluginId(id.clone()))))
        .collect();

    let steps = h.n(STEPS);
    let mut published = 0u64;
    for step in 0..steps {
        step_of(h, &mut drive, &ids, index, step, &mut published)?;
    }
    // The one that fails on every call is stopped after five of them; wait for it.
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut step = steps;
    while !matches!(
        h.app.plugins.find("crash").map(|p| &p.state),
        Some(State::Failed(_))
    ) {
        if Instant::now() > deadline {
            return Err("the plugin that fails on every call was not stopped".into());
        }
        step_of(h, &mut drive, &ids, index, step, &mut published)?;
        step += 1;
    }
    // The calm ones went on (the memory bomb fills 128 MiB for every event; how fast its limit
    // stops it depends on the machine, so only the memory and the threads at the end are checked).
    drive.slice(h, Duration::from_millis(500))?;
    let after = counted(h, &mut drive, &calm_ids)?;
    let mut fewest = u64::MAX;
    for id in &calm_ids {
        // A calm plugin must run as the same instance from the first count to the last, and
        // both counts must have come (its store keeps the number, so a smaller one means that
        // the count was read from somewhere else).
        let plugin = h.app.plugins.find(id);
        let run = plugin.map_or(0, |p| p.instance);
        let state = plugin.map(|p| format!("{:?}", p.state));
        if runs_before.get(id) != Some(&run) {
            return Err(format!(
                "{id} was started again under load (run {:?} before, {run} after, {state:?})",
                runs_before.get(id)
            ));
        }
        let (Some(&was), Some(&now)) = (before.get(id), after.get(id)) else {
            return Err(format!(
                "{id} did not report its count (before {:?}, after {:?}, {state:?})",
                before.get(id),
                after.get(id)
            ));
        };
        let Some(got) = now.checked_sub(was) else {
            return Err(format!(
                "{id} reported {now} events after {was} before ({state:?})"
            ));
        };
        fewest = fewest.min(got);
        if got * 2 < published {
            return Err(format!(
                "{id} counted {got} of {published} events: something held it up"
            ));
        }
        if !h.app.plugins.find(id).is_some_and(|p| p.running()) {
            return Err(format!("{id} does not run any more"));
        }
    }
    // `slow` and `spam` may be stopped for holding their worker (a debug build is slow); the
    // plugins that do nothing wrong run.
    for id in ["big", "term"] {
        if !h.app.plugins.find(id).is_some_and(|p| p.running()) {
            return Err(format!(
                "{id} does not run any more: {:?}",
                h.app.plugins.find(id).map(|p| &p.state)
            ));
        }
    }
    h.note("events_published", published.into());
    h.note("fewest_events_of_a_calm_plugin", fewest.into());
    h.note("stall_ms", (drive.stall.as_millis() as u64).into());

    // Everything is switched off while calls are still under way (the hog is, for seconds).
    let mut calls = Vec::new();
    for id in &ids {
        calls.push((
            PluginId(id.clone()),
            Call::Command {
                id: "go".into(),
                args: vec![],
            },
            Why::Command,
        ));
    }
    drive.launch(&h.app.plugins, calls);
    drive.slice(h, Duration::from_millis(50))?;
    for id in &ids {
        h.app.plugins.stop(id);
    }
    drive.finish(h)?;
    if let Some(p) = h.app.plugins.list.iter().find(|p| p.state != State::Off) {
        return Err(format!(
            "{} is {:?} after it was switched off",
            p.id(),
            p.state
        ));
    }
    // The pane of the plugin that is gone is closed like any other, its terminal freed.
    let terms = h.terms(&[term_pane]);
    let _ = h.app.update(Message::Plugin(Msg::ClosePane(term_pane)));
    h.app.w.plugin_side.open = None;
    h.close_to_one_pane()?;
    h.terms_freed(&terms, Duration::from_secs(10))?;
    // The workers go with the plugins.
    let until = Instant::now() + Duration::from_secs(10);
    while drive.runtime.workers() > 0 {
        if Instant::now() > until {
            return Err(format!("{} plugin workers stay", drive.runtime.workers()));
        }
        drive.slice(h, Duration::from_millis(50))?;
    }
    // The shell still answers.
    let pane = h.focused();
    h.run_with(pane, "true", false)
}
