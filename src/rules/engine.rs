// SPDX-License-Identifier: GPL-3.0-or-later
//! The compiled rules and the question which of them fire for an event: a block that ended, a
//! connection that opened, closed or failed, or new data in a plugin channel. Plain logic: what a
//! rule then does is up to `rules_app.rs`.

use std::time::Duration;

use crate::cleantext::same_name;
use crate::cpu_time::CpuInstant;
use crate::snippet_scope::host_matches;

use super::check;
use super::pattern::{ExitCond, Matcher, TooSlow};
use super::template::Values;
use super::{ConnEvent, MarkTarget, Origin, PaneKind, RuleSet};

/// Most output of one block that output patterns look at, in bytes (the start of the output).
pub const MAX_SCAN_BYTES: usize = 256 << 10;
/// Longest CPU time the rules may take for one event (the thread's: a busy machine does not
/// make rules skip); the rules after that are skipped.
pub const EVENT_BUDGET: Duration = Duration::from_millis(50);

/// A rule ready to run.
#[derive(Clone, Debug)]
pub struct Rule {
    pub name: String,
    pub scope: Scope,
    pub trigger: Trigger,
    pub action: Action,
    /// Time before the rule acts again in the same pane.
    pub cooldown: Duration,
    /// The rule may run its command without asking (only through the full gate).
    pub automatic: bool,
}

/// Which panes a rule watches: all set criteria must hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    /// Host patterns (any of them); empty: any pane.
    pub hosts: Vec<String>,
    /// Tab group names (any of them); empty: any tab.
    pub groups: Vec<String>,
    pub panes: PaneKind,
}

/// What a rule reacts to.
#[derive(Clone, Debug)]
pub enum Trigger {
    /// A match in the output of a block that ended.
    Output {
        pattern: Matcher,
        exit: Option<ExitCond>,
        command: Option<String>,
    },
    /// A block that ended.
    CommandEnd {
        exit: Option<ExitCond>,
        command: Option<String>,
    },
    Connection {
        event: ConnEvent,
    },
    /// New data in a plugin channel (`plugin.channel`), optionally matching a pattern.
    Channel {
        channel: String,
        pattern: Option<Matcher>,
    },
}

/// What a rule does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Notice { message: String },
    Mark { target: MarkTarget },
    HostNote,
    Suggest { command: Suggestion },
    Run { command: String },
    Plugin { name: String },
}

/// The command a rule suggests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Suggestion {
    Command(String),
    /// The text of the snippet of this name.
    Snippet(String),
}

/// What is known about the pane of an event.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// Host candidates as for the snippet scope (the host the pane was opened for, an ssh in its
    /// foreground, the host of its prompt); the first one is `{{host}}`.
    pub hosts: Vec<String>,
    pub user: Option<String>,
    /// The tab's group.
    pub group: Option<String>,
    /// A remote pane: opened for a host, an ssh in its foreground, or a prompt of another host.
    pub ssh: bool,
}

/// Something that happened.
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    /// A block ended (marked by the shell or estimated). `output`: the start of its output, `None`
    /// when it was not read.
    CommandEnd {
        command: &'a str,
        exit: Option<i32>,
        output: Option<&'a str>,
    },
    Connection(ConnEvent),
    Channel {
        channel: &'a str,
        data: &'a str,
    },
}

/// A rule that fires, with the values for its command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub index: usize,
    pub values: Values,
}

/// The result of one event.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Evaluation {
    pub hits: Vec<Hit>,
    /// Rules not looked at because the time was up.
    pub over_budget: Vec<usize>,
}

#[derive(Clone, Copy, Debug)]
pub struct BuildOptions {
    /// Whether rules suggested by plugins take part.
    pub plugin_rules: bool,
}

/// The active rules.
#[derive(Clone, Debug, Default)]
pub struct Engine {
    rules: Vec<Rule>,
}

impl Engine {
    /// The active rules of `set` (switched on, without a problem), compiled.
    pub fn build(set: &RuleSet, options: BuildOptions) -> Engine {
        let mut rules = Vec::new();
        let mut failed = 0;
        for spec in &set.list {
            if !spec.enabled || spec.problem.is_some() {
                continue;
            }
            if matches!(spec.origin, Origin::Plugin(_)) && !options.plugin_rules {
                continue;
            }
            match check::compile(spec) {
                Ok(rule) => rules.push(rule),
                Err(_) => failed += 1,
            }
        }
        if failed > 0 {
            log::warn!("{failed} rules could not be compiled and are left out");
        }
        Engine { rules }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn rule(&self, index: usize) -> Option<&Rule> {
        self.rules.get(index)
    }

    /// Whether an output rule watches a pane with `facts` (only then is the output read).
    pub fn wants_output(&self, facts: &Facts) -> bool {
        self.rules
            .iter()
            .any(|rule| matches!(rule.trigger, Trigger::Output { .. }) && in_scope(rule, facts))
    }

    pub fn wants_connections(&self) -> bool {
        self.rules
            .iter()
            .any(|rule| matches!(rule.trigger, Trigger::Connection { .. }))
    }

    pub fn watches_channel(&self, channel: &str) -> bool {
        self.rules.iter().any(
            |rule| matches!(&rule.trigger, Trigger::Channel { channel: c, .. } if c == channel),
        )
    }

    /// The rules that fire for `event` in a pane with `facts` (`None` for channel events), in
    /// file order. `skip`: a rule that must not fire (loop protection). After `budget` the rest
    /// is not looked at but listed.
    pub fn evaluate(
        &self,
        facts: Option<&Facts>,
        event: &Event<'_>,
        skip: Option<&str>,
        budget: Duration,
    ) -> Evaluation {
        let started = CpuInstant::now();
        let none = Facts::default();
        let mut out = Evaluation::default();
        let mut looked = false;
        for (index, rule) in self.rules.iter().enumerate() {
            if !fits(&rule.trigger, event) || skip.is_some_and(|name| same_name(name, &rule.name)) {
                continue;
            }
            let is_channel = matches!(rule.trigger, Trigger::Channel { .. });
            let facts = match facts {
                Some(facts) if !is_channel => facts,
                None if is_channel => &none,
                _ => continue,
            };
            if !is_channel && !in_scope(rule, facts) {
                continue;
            }
            if looked && started.elapsed() >= budget {
                out.over_budget.push(index);
                continue;
            }
            looked = true;
            match dry_run(rule, facts, event) {
                Ok(Some(values)) => out.hits.push(Hit { index, values }),
                Ok(None) => {}
                Err(TooSlow) => {
                    log::warn!("rules: a pattern took too long and was stopped");
                    out.over_budget.push(index);
                }
            }
        }
        out
    }
}

/// Whether the trigger is of the kind of the event.
fn fits(trigger: &Trigger, event: &Event<'_>) -> bool {
    matches!(
        (trigger, event),
        (
            Trigger::Output { .. } | Trigger::CommandEnd { .. },
            Event::CommandEnd { .. }
        ) | (Trigger::Connection { .. }, Event::Connection(_))
            | (Trigger::Channel { .. }, Event::Channel { .. })
    )
}

/// Whether `rule` watches a pane with `facts` (hosts, groups and the kind of pane).
pub fn in_scope(rule: &Rule, facts: &Facts) -> bool {
    let scope = &rule.scope;
    let hosts = scope.hosts.is_empty()
        || scope
            .hosts
            .iter()
            .any(|pattern| facts.hosts.iter().any(|host| host_matches(pattern, host)));
    let groups = scope.groups.is_empty()
        || facts
            .group
            .as_deref()
            .is_some_and(|group| scope.groups.iter().any(|name| same_name(name, group)));
    let panes = match scope.panes {
        PaneKind::All => true,
        PaneKind::Local => !facts.ssh,
        PaneKind::Ssh => facts.ssh,
    };
    hosts && groups && panes
}

/// The conditions on the command and the exit code of a block.
fn block_holds(
    exit: Option<ExitCond>,
    command: Option<&str>,
    code: Option<i32>,
    line: &str,
) -> bool {
    let exit = exit.is_none_or(|cond| code.is_some_and(|code| cond.holds(code)));
    let command = command.is_none_or(|pattern| crate::guard::glob_match(pattern, line.trim()));
    exit && command
}

/// Whether `rule` fires for `event` and with which values, ignoring scope and limits (also the
/// dry run of the editor); `Err` when a search took too long and was stopped (see
/// `pattern::SEARCH_LIMIT`).
pub fn dry_run(rule: &Rule, facts: &Facts, event: &Event<'_>) -> Result<Option<Values>, TooSlow> {
    let mut values = Values::default();
    let mut put = |name: &str, value: String| {
        values.0.insert(name.to_owned(), value);
    };
    match (&rule.trigger, *event) {
        (
            Trigger::Output {
                pattern,
                exit,
                command,
            },
            Event::CommandEnd {
                command: line,
                exit: code,
                output,
            },
        ) => {
            if !block_holds(*exit, command.as_deref(), code, line) {
                return Ok(None);
            }
            let Some(output) = output else {
                return Ok(None);
            };
            let Some(found) = pattern.find(output)? else {
                return Ok(None);
            };
            for (name, value) in found {
                put(&name, value);
            }
            put("exit", code.map(|c| c.to_string()).unwrap_or_default());
        }
        (
            Trigger::CommandEnd { exit, command },
            Event::CommandEnd {
                command: line,
                exit: code,
                ..
            },
        ) => {
            if !block_holds(*exit, command.as_deref(), code, line) {
                return Ok(None);
            }
            put("exit", code.map(|c| c.to_string()).unwrap_or_default());
        }
        (Trigger::Connection { event }, Event::Connection(happened)) => {
            if *event != happened {
                return Ok(None);
            }
        }
        (Trigger::Channel { channel, pattern }, Event::Channel { channel: c, data }) => {
            if channel != c {
                return Ok(None);
            }
            if let Some(pattern) = pattern {
                if !pattern.is_match(data)? {
                    return Ok(None);
                }
            }
            return Ok(Some(values));
        }
        _ => return Ok(None),
    }
    put("host", facts.hosts.first().cloned().unwrap_or_default());
    put("user", facts.user.clone().unwrap_or_default());
    Ok(Some(values))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rules::Spec;

    /// A rule `name` that shows "Look" on "error", changed by `edit`.
    pub(crate) fn spec(name: &str, edit: impl FnOnce(&mut Spec)) -> Spec {
        let mut spec = Spec {
            name: name.to_owned(),
            pattern: "error".to_owned(),
            message: "Look".to_owned(),
            ..Spec::default()
        };
        edit(&mut spec);
        spec
    }

    fn engine(list: Vec<Spec>) -> Engine {
        let mut set = RuleSet {
            list,
            ..RuleSet::default()
        };
        check::check_set(&mut set);
        for spec in &set.list {
            assert_eq!(spec.problem, None, "{}", spec.name);
        }
        Engine::build(&set, BuildOptions { plugin_rules: true })
    }

    fn ended<'a>(command: &'a str, exit: Option<i32>, output: &'a str) -> Event<'a> {
        Event::CommandEnd {
            command,
            exit,
            output: Some(output),
        }
    }

    fn names(engine: &Engine, evaluation: &Evaluation) -> Vec<String> {
        evaluation
            .hits
            .iter()
            .map(|hit| engine.rule(hit.index).unwrap().name.clone())
            .collect()
    }

    fn fired(engine: &Engine, facts: &Facts, event: &Event<'_>) -> Vec<String> {
        names(
            engine,
            &engine.evaluate(Some(facts), event, None, EVENT_BUDGET),
        )
    }

    fn remote(host: &str) -> Facts {
        Facts {
            hosts: vec![host.to_owned()],
            user: Some("ops".to_owned()),
            group: Some("Prod".to_owned()),
            ssh: true,
        }
    }

    #[test]
    fn the_scope_needs_every_criterion() {
        let engine = engine(vec![
            spec("any", |_| {}),
            spec("web", |s| s.hosts = vec!["web-*".to_owned()]),
            spec("prod", |s| s.groups = vec!["prod".to_owned()]),
            spec("local", |s| s.panes = "local".to_owned()),
            spec("ssh-db", |s| {
                s.panes = "ssh".to_owned();
                s.hosts = vec!["db*".to_owned()];
            }),
        ]);
        let event = ended("make", Some(0), "an error");
        assert_eq!(
            fired(&engine, &remote("web-01"), &event),
            ["any", "web", "prod"]
        );
        assert_eq!(
            fired(&engine, &remote("db1"), &event),
            ["any", "prod", "ssh-db"]
        );
        assert_eq!(fired(&engine, &Facts::default(), &event), ["any", "local"]);
        assert!(engine.wants_output(&Facts::default()));
        assert!(!engine.wants_connections());
    }

    #[test]
    fn output_rules_check_the_exit_code_and_the_command() {
        let engine = engine(vec![
            spec("failed", |s| s.exit = "!=0".to_owned()),
            spec("make", |s| s.command_match = "make*".to_owned()),
            spec("plain", |_| {}),
        ]);
        let facts = Facts::default();
        assert_eq!(
            fired(&engine, &facts, &ended("make all", Some(2), "error: x")),
            ["failed", "make", "plain"]
        );
        assert_eq!(
            fired(&engine, &facts, &ended("ls", Some(0), "error: x")),
            ["plain"]
        );
        assert!(fired(&engine, &facts, &ended("make", Some(2), "fine")).is_empty());
        // An estimated block has no exit code: an exit condition never holds.
        assert_eq!(
            fired(&engine, &facts, &ended("make", None, "error")),
            ["make", "plain"]
        );
        let unread = Event::CommandEnd {
            command: "make",
            exit: Some(1),
            output: None,
        };
        assert!(fired(&engine, &facts, &unread).is_empty());
    }

    #[test]
    fn command_end_rules_without_conditions_always_fire() {
        let engine = engine(vec![spec("end", |s| {
            s.trigger = "command_end".to_owned();
            s.pattern.clear();
        })]);
        let event = Event::CommandEnd {
            command: "true",
            exit: None,
            output: None,
        };
        assert_eq!(fired(&engine, &Facts::default(), &event), ["end"]);
        assert!(!engine.wants_output(&Facts::default()));
    }

    #[test]
    fn connection_and_channel_rules() {
        let engine = engine(vec![
            spec("down", |s| {
                s.trigger = "connection".to_owned();
                s.event = "failed".to_owned();
                s.pattern.clear();
            }),
            spec("feed", |s| {
                s.trigger = "channel".to_owned();
                s.channel = "mon.alerts".to_owned();
                s.pattern = "crit".to_owned();
            }),
        ]);
        assert!(engine.wants_connections());
        assert!(engine.watches_channel("mon.alerts") && !engine.watches_channel("mon.other"));
        let facts = remote("web-01");
        assert_eq!(
            fired(&engine, &facts, &Event::Connection(ConnEvent::Failed)),
            ["down"]
        );
        assert!(fired(&engine, &facts, &Event::Connection(ConnEvent::Closed)).is_empty());
        let data = Event::Channel {
            channel: "mon.alerts",
            data: "{\"level\":\"crit\"}",
        };
        // A channel rule ignores the facts of panes; pane events never reach it.
        let channel = engine.evaluate(None, &data, None, EVENT_BUDGET);
        assert_eq!(names(&engine, &channel), ["feed"]);
        assert_eq!(channel.hits[0].values, Values::default());
        assert!(fired(&engine, &facts, &data).is_empty());
        let quiet = Event::Channel {
            channel: "mon.alerts",
            data: "ok",
        };
        assert!(engine
            .evaluate(None, &quiet, None, EVENT_BUDGET)
            .hits
            .is_empty());
    }

    #[test]
    fn a_slow_pattern_is_stopped_and_listed_over_budget() {
        let engine = engine(vec![
            spec("slow", |s| {
                s.pattern = "[a-z]*a[a-z]{2000}[^a-z]".into();
                s.regex = true;
            }),
            spec("next", |s| s.pattern = "a".into()),
        ]);
        let output = "a".repeat(MAX_SCAN_BYTES);
        let event = ended("make", Some(1), &output);
        let started = CpuInstant::now();
        let evaluation = engine.evaluate(Some(&Facts::default()), &event, None, EVENT_BUDGET);
        let took = started.elapsed();
        assert!(took < Duration::from_secs(3), "{took:?}");
        assert_eq!(evaluation.over_budget.first(), Some(&0));
        // The next rule ran if time was left, else it is listed too.
        let next_listed = evaluation.over_budget.contains(&1);
        assert_eq!(names(&engine, &evaluation).is_empty(), next_listed);
    }

    #[test]
    fn skip_and_budget() {
        let engine = engine(vec![
            spec("one", |_| {}),
            spec("two", |_| {}),
            spec("three", |_| {}),
        ]);
        let facts = Facts::default();
        let event = ended("make", Some(1), "error");
        let skipped = engine.evaluate(Some(&facts), &event, Some("TWO"), EVENT_BUDGET);
        assert_eq!(names(&engine, &skipped), ["one", "three"]);
        let late = engine.evaluate(Some(&facts), &event, None, Duration::ZERO);
        assert_eq!(names(&engine, &late), ["one"]);
        assert_eq!(late.over_budget, [1, 2]);
    }

    #[test]
    fn the_values_of_a_hit() {
        let engine = engine(vec![spec("unit", |s| {
            s.pattern = r"unit (?P<unit>\S+) (failed)( again)?".to_owned();
            s.regex = true;
        })]);
        let event = ended("systemctl", Some(3), "unit nginx failed\n");
        let hits = engine
            .evaluate(Some(&remote("web-01")), &event, None, EVENT_BUDGET)
            .hits;
        let values = &hits[0].values.0;
        let get = |name: &str| values.get(name).map(String::as_str);
        assert_eq!(get("host"), Some("web-01"));
        assert_eq!(get("user"), Some("ops"));
        assert_eq!(get("exit"), Some("3"));
        assert_eq!(get("match"), Some("unit nginx failed"));
        assert_eq!(get("g1"), Some("nginx"));
        assert_eq!(get("unit"), Some("nginx"));
        assert_eq!(get("g2"), Some("failed"));
        assert_eq!(get("g3"), Some(""));
        let local = engine
            .evaluate(
                Some(&Facts::default()),
                &ended("x", None, "unit a failed"),
                None,
                EVENT_BUDGET,
            )
            .hits;
        assert_eq!(local[0].values.0.get("host").map(String::as_str), Some(""));
        assert_eq!(local[0].values.0.get("exit").map(String::as_str), Some(""));
    }

    #[test]
    fn switched_off_and_plugin_rules() {
        let mut set = RuleSet {
            list: vec![
                spec("off", |s| s.enabled = false),
                spec("plugin", |s| s.origin = Origin::Plugin("mon".to_owned())),
                spec("bad", |s| s.pattern.clear()),
            ],
            ..RuleSet::default()
        };
        check::check_set(&mut set);
        let all = Engine::build(&set, BuildOptions { plugin_rules: true });
        assert_eq!(all.rules.len(), 1);
        assert!(Engine::build(
            &set,
            BuildOptions {
                plugin_rules: false
            }
        )
        .is_empty());
    }
}
