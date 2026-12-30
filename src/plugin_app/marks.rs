// SPDX-License-Identifier: GPL-3.0-or-later
//! Marks of plugins in the panes: which rules apply to a pane (`applies`), the marks a plugin
//! decides in code (`marks(text)`), and the cards a plugin builds at run time (`hover(id, ctx)`).
//!
//! Nothing here runs on the UI thread except looking at the screen: the calls are jobs for a
//! thread that waits for the worker. They are bounded: one `marks` call in flight per plugin and
//! at most two a second, at most 64 KiB of one pane's screen, only with the rights `dock.mark`
//! and `pane.read` and never while presenting; at most ten cards a second per plugin and one in
//! flight, only with `dock.hover` and `pane.read`. What a plugin answers is checked before it gets
//! here (`patina_plugin_host::check`) and again when it is turned into columns.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use iced::Task;
use patina_ids::PluginId;
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_plugin_host::{Call, CallError, Reply};

use super::{Plugins, Why};
use crate::plugin_marks::code::{self, Answered, Shown};
use crate::plugin_marks::{CodeMarks, Line, Look, PaneMarks, Tone};
use crate::{App, Message, Pane};

/// The least time between two `marks` calls of one plugin.
const MARKS_EVERY: Duration = Duration::from_millis(500);
/// The longest wait after failed calls.
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// Cards a plugin may build per second.
const CARDS_PER_SECOND: usize = 10;

/// What the app knows about the `marks` calls of one plugin.
#[derive(Debug)]
pub struct MarkJob {
    pub in_flight: bool,
    next: Instant,
    strikes: u32,
    /// The pane served last: the next call goes to the next pane.
    last_pane: u64,
}

impl MarkJob {
    fn new(now: Instant) -> Self {
        Self {
            in_flight: false,
            next: now,
            strikes: 0,
            last_pane: 0,
        }
    }
}

/// A card a plugin built, for the mark it was asked about.
#[derive(Clone, Debug)]
pub struct LiveCard {
    pub pane: u64,
    pub owner: String,
    pub id: String,
    pub text: String,
    pub card: wit::Card,
}

fn look_of(style: &wit::MarkStyle) -> Look {
    let line = match style.underline {
        wit::Underline::None if style.background => Line::Solid,
        wit::Underline::None => Line::None,
        wit::Underline::Solid => Line::Solid,
        wit::Underline::Dotted => Line::Dotted,
        wit::Underline::Dashed => Line::Dashed,
        wit::Underline::Wavy => Line::Wavy,
    };
    Look {
        tone: Tone::from_token(super::convert::color_name(style.color)),
        line,
    }
}

/// The marks a plugin answered, as byte offsets with their look.
pub fn answered(marks: &[wit::Mark]) -> Vec<Answered> {
    marks
        .iter()
        .map(|m| Answered {
            start: m.start as usize,
            end: m.end as usize,
            look: look_of(&m.style),
            hover: m.hover.clone(),
            data: m.data.clone(),
        })
        .collect()
}

impl Plugins {
    /// The plugins that may be shown a pane's screen: they hold `dock.mark` and `pane.read`.
    fn code_markers(&self) -> Vec<String> {
        self.list
            .iter()
            .filter(|p| p.running())
            .filter(|p| {
                let id = PluginId(p.id().to_owned());
                self.gate().granted(&id, "dock.mark") && self.gate().granted(&id, "pane.read")
            })
            .map(|p| p.id().to_owned())
            .collect()
    }

    /// Forgets the marks of panes that are gone and of plugins that no longer may mark.
    pub fn prune_code_marks(&mut self, panes: &[u64]) {
        let markers = self.code_markers();
        self.code_marks
            .retain(|(pane, plugin), _| panes.contains(pane) && markers.contains(plugin));
        self.code_jobs.retain(|plugin, _| markers.contains(plugin));
        self.hover_busy.retain(|plugin| markers.contains(plugin));
    }

    /// The pane `pane` was marked by `plugin` for the screen `shown`.
    pub fn set_code_marks(&mut self, plugin: &str, pane: u64, shown: &Shown, marks: &[wit::Mark]) {
        let owner = format!("plugin.{plugin}");
        let new = CodeMarks::new(&owner, shown, &answered(marks));
        self.code_marks.insert((pane, plugin.to_owned()), new);
    }

    /// The end of a `marks` call.
    pub fn marks_finished(
        &mut self,
        plugin: &str,
        result: &Result<Reply, CallError>,
        now: Instant,
    ) {
        let Some(job) = self.code_jobs.get_mut(plugin) else {
            return;
        };
        job.in_flight = false;
        match result {
            Ok(_) => {
                job.strikes = 0;
                job.next = now + MARKS_EVERY;
            }
            // A plugin without `marks`, or one that fails: it is asked less and less often.
            Err(_) => {
                job.strikes = (job.strikes + 1).min(16);
                job.next = now + Duration::from_secs(1 << job.strikes.min(6)).min(BACKOFF_MAX);
            }
        }
    }

    /// The code marks of `pane` of every plugin that made some.
    pub fn code_marks_of(&self, pane: u64) -> Vec<&CodeMarks> {
        self.code_marks
            .range((pane, String::new())..)
            .take_while(|((p, _), _)| *p == pane)
            .map(|(_, marks)| marks)
            .collect()
    }

    /// May a card be built for `plugin` now? One at a time, ten a second.
    pub fn hover_allowed(&mut self, plugin: &str, now: Instant) -> bool {
        if self.hover_busy.contains(plugin) {
            return false;
        }
        let ok = self
            .hover_limits
            .entry(plugin.to_owned())
            .or_insert_with(|| {
                crate::ratelimit::RateLimit::new(CARDS_PER_SECOND, Duration::from_secs(1))
            })
            .allow(now);
        if ok {
            self.hover_busy.insert(plugin.to_owned());
        }
        ok
    }
}

impl App {
    /// What the `applies` expressions of marks, bar items and menu entries see for `pane`: its
    /// kind (`terminal`, `ssh`, `preview`, or the pane type of a plugin), host, the program the
    /// shell runs (`pane.command`, the first word of the running command), and the modules.
    pub(crate) fn plugin_when_context_of(&self, pane: &Pane) -> patina_when::Context {
        use patina_when::Value;
        let mut ctx = crate::commands_facts::Facts::new().context(&self.modules.set());
        let ssh = pane.launch.is_some();
        let kind = match (
            pane.plugin_view.as_deref(),
            self.previews.contains_key(&pane.id),
        ) {
            (Some(open), _) => super::global(&PluginId(open.plugin.clone()), &open.kind),
            (None, true) => "preview".to_owned(),
            (None, false) if ssh => "ssh".to_owned(),
            (None, false) => "terminal".to_owned(),
        };
        ctx.set("pane.is_ssh", Value::Bool(ssh));
        ctx.set("pane.kind", Value::Text(kind));
        ctx.set(
            "pane.host",
            Value::Text(pane.host.clone().unwrap_or_default()),
        );
        let command = crate::blocks::lock(pane.session.blocks())
            .running()
            .and_then(|(_, text)| {
                let word = text.split_whitespace().next()?.to_owned();
                Some(word.rsplit('/').next().unwrap_or(&word).to_owned())
            })
            .unwrap_or_default();
        ctx.set("pane.command", Value::Text(command));
        ctx.set("focus", Value::Text("terminal".to_owned()));
        ctx.set(
            "selection",
            Value::Bool(pane.session.copy_text(false).is_some()),
        );
        ctx
    }

    /// The marks that apply to `pane`: the rules in its scope and the marks plugins decided for
    /// what it shows. `None` when there are none.
    pub(crate) fn plugin_pane_marks<'a>(&'a self, pane: &'a Pane) -> Option<PaneMarks<'a>> {
        if pane.is_content_only() {
            return None;
        }
        let code = self.plugins.code_marks_of(pane.id);
        let marker = self.plugins.marks();
        if marker.is_none() && code.is_empty() {
            return None;
        }
        let scope = match marker {
            Some(marker) => marker.scope(&self.plugin_when_context_of(pane)),
            None => crate::plugin_marks::Scope::ALL,
        };
        Some(PaneMarks {
            marker,
            scope,
            code,
        })
    }

    /// The `marks` calls due now: for each plugin that may, the next pane whose screen changed
    /// since the plugin looked.
    pub(crate) fn plugin_code_marks_due(&mut self, now: Instant) -> Vec<(PluginId, Call, Why)> {
        let visible: Vec<u64> = self
            .windows()
            .filter_map(|win| win.tabs.get(win.active))
            .flat_map(|tab| tab.ordered_panes())
            .filter(|p| !p.is_content_only())
            .map(|p| p.id)
            .collect();
        let all: Vec<u64> = self.all_panes().map(|p| p.id).collect();
        self.plugins.prune_code_marks(&all);
        // Never while presenting: the plugin would see what is masked.
        if self.present.on {
            self.plugins.code_marks.clear();
            return Vec::new();
        }
        let mut calls = Vec::new();
        for plugin in self.plugins.code_markers() {
            let job = self
                .plugins
                .code_jobs
                .entry(plugin.clone())
                .or_insert_with(|| MarkJob::new(now));
            if job.in_flight || now < job.next {
                continue;
            }
            let after = job.last_pane;
            // The panes after the one served last first, then the rest.
            let order = visible
                .iter()
                .filter(|id| **id > after)
                .chain(visible.iter().filter(|id| **id <= after));
            for id in order {
                let Some(pane) = self.any_pane(*id) else {
                    continue;
                };
                let term = pane.session.term.lock();
                let view = code::screen_hash(&*term);
                let known = self
                    .plugins
                    .code_marks
                    .get(&(*id, plugin.clone()))
                    .is_some_and(|m| m.view == view);
                let shown = if known { None } else { code::shown(&*term) };
                drop(term);
                let Some(shown) = shown else {
                    continue;
                };
                if let Some(job) = self.plugins.code_jobs.get_mut(&plugin) {
                    job.in_flight = true;
                    job.last_pane = *id;
                }
                calls.push((
                    PluginId(plugin.clone()),
                    Call::Marks(shown.text.clone()),
                    Why::Marks { pane: *id, shown },
                ));
                break;
            }
        }
        calls
    }

    /// A plugin answered a `marks` call.
    pub(crate) fn plugin_marks_answered(
        &mut self,
        plugin: &PluginId,
        pane: u64,
        shown: &Shown,
        result: &Result<Reply, CallError>,
    ) {
        self.plugins
            .marks_finished(&plugin.0, result, Instant::now());
        if let Ok(Reply::Marks(marks)) = result {
            // Only for a pane that is still there and for a plugin that may.
            if self.any_pane(pane).is_some() {
                self.plugins.set_code_marks(&plugin.0, pane, shown, marks);
                self.clear_pane_caches();
            }
        }
    }

    /// The pointer rests on a mark: the plugin may build the card (the declared one is shown
    /// meanwhile, and stays when the plugin has none).
    pub(crate) fn plugin_hover_wanted(
        &mut self,
        pane: u64,
        mark: Option<&crate::view::PluginMark>,
    ) -> Task<Message> {
        self.w.plugin_live = None;
        let Some(mark) = mark else {
            return Task::none();
        };
        let Some(plugin) = mark.owner.strip_prefix("plugin.") else {
            return Task::none();
        };
        if !self.plugin_may(plugin, "dock.hover")
            || !self.plugin_may(plugin, "pane.read")
            || self.present.on
        {
            return Task::none();
        }
        if !self.plugins.hover_allowed(plugin, Instant::now()) {
            return Task::none();
        }
        let ctx = wit::HoverCtx {
            pane: Some(pane),
            text: mark.text.clone(),
            data: mark.data.clone(),
        };
        self.plugin_calls(vec![(
            PluginId(plugin.to_owned()),
            Call::Hover {
                id: mark.card.clone(),
                ctx,
            },
            Why::Hover {
                pane,
                id: mark.card.clone(),
                text: mark.text.clone(),
            },
        )])
    }

    /// A plugin answered a `hover` call: its card is shown if the pointer is still on the mark.
    pub(crate) fn plugin_hover_answered(
        &mut self,
        plugin: &PluginId,
        pane: u64,
        id: &str,
        text: &str,
        result: Result<Reply, CallError>,
    ) {
        self.plugins.hover_busy.remove(&plugin.0);
        let Ok(Reply::Card(card)) = result else {
            return;
        };
        let owner = format!("plugin.{}", plugin.0);
        for win in self.windows_mut() {
            let on_it = win.plugin_card.as_ref().is_some_and(|(p, m)| {
                *p == pane && m.owner == owner && m.card == id && m.text == text
            });
            if on_it {
                win.plugin_live = Some(LiveCard {
                    pane,
                    owner: owner.clone(),
                    id: id.to_owned(),
                    text: text.to_owned(),
                    card: card.clone(),
                });
            }
        }
    }
}

/// Per-plugin state kept by [`Plugins`].
pub type CodeJobs = BTreeMap<String, MarkJob>;
