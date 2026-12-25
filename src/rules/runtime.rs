// SPDX-License-Identifier: GPL-3.0-or-later
//! What the rules remember while Patina runs: how often each rule fired, its cooldown and rate
//! limit per pane, which block a rule's own command caused (so that the rule does not fire on its
//! own output), and the rule log in memory. The log never holds output.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::plugin::limits::RateLimit;
use crate::session::PaneId;

use super::ActionKind;

/// Most firings of one rule in one pane within [`RULE_PANE_WINDOW`].
pub const RULE_PANE_MAX: usize = 6;
pub const RULE_PANE_WINDOW: Duration = Duration::from_secs(600);
/// A block that starts this soon after a rule typed a command is that command's.
pub const CAUSED_WINDOW: Duration = Duration::from_secs(30);
/// Lines of the rule log kept in memory.
pub const MAX_LOG: usize = 500;
/// Limits kept at most (rules × panes); older ones are dropped beyond it.
const MAX_LIMITS: usize = 4096;
/// Most automatic runs of one rule in one pane within [`AUTO_WINDOW`].
pub const AUTO_RULE_PANE_MAX: usize = 3;
/// Most automatic runs of all rules within [`AUTO_WINDOW`]; beyond it automatic pauses itself.
pub const AUTO_GLOBAL_MAX: usize = 20;
pub const AUTO_WINDOW: Duration = Duration::from_secs(600);

/// The state of the rules.
#[derive(Debug, Default)]
pub struct Runtime {
    stats: HashMap<String, Stats>,
    limits: HashMap<(String, Option<PaneId>), Limit>,
    caused: HashMap<PaneId, Caused>,
    /// The rule log, newest last.
    pub log: VecDeque<Fired>,
    /// Automatic is paused (the emergency stop); only while Patina runs.
    pub paused: bool,
    auto_limits: HashMap<(String, PaneId), Window>,
    auto_global: Window,
    /// Panes a rule sent a command to, with the prompt it went to: busy until another prompt
    /// shows there.
    busy: HashMap<PaneId, PromptMark>,
}

/// Times of the runs within a sliding window (oldest first).
#[derive(Debug, Default)]
struct Window(VecDeque<Instant>);

impl Window {
    /// Runs still counted at `now`.
    fn used(&self, now: Instant) -> usize {
        self.0
            .iter()
            .filter(|at| now.saturating_duration_since(**at) < AUTO_WINDOW)
            .count()
    }

    fn take(&mut self, now: Instant) {
        while self
            .0
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= AUTO_WINDOW)
        {
            self.0.pop_front();
        }
        self.0.push_back(now);
    }
}

/// What the automatic budgets still allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Budget {
    Left,
    /// This rule ran its command in this pane often enough.
    RuleFull,
    /// All rules together ran often enough: automatic pauses itself.
    GlobalFull,
}

/// How often a rule fired.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub hits: u64,
    /// When it last fired (Unix seconds).
    pub last: Option<u64>,
}

#[derive(Debug)]
struct Limit {
    last: Instant,
    /// The rule's cooldown when it last fired: the entry is kept at least this long.
    cooldown: Duration,
    window: RateLimit,
}

/// Whether a rule may act now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    Yes,
    Cooldown,
    RateLimited,
}

/// Which prompt of a pane waits for a command: the block of a marked prompt, or the count of
/// unmarked `user@host` prompts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptMark {
    Marked(u64),
    Unmarked(u64),
}

/// A command a rule typed into a pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caused {
    pub rule: String,
    /// How many rule commands led to it (1 for a rule that reacted to the user's own command).
    pub depth: u8,
    pub sent: Instant,
}

impl Runtime {
    /// The cooldown of `rule` in `pane` and its limit of [`RULE_PANE_MAX`] in
    /// [`RULE_PANE_WINDOW`]; a firing that is admitted counts.
    pub fn admit(
        &mut self,
        rule: &str,
        pane: Option<PaneId>,
        cooldown: Duration,
        now: Instant,
    ) -> Admit {
        if self.limits.len() >= MAX_LIMITS {
            self.limits.retain(|_, limit| {
                now.saturating_duration_since(limit.last) < limit.cooldown.max(RULE_PANE_WINDOW)
            });
        }
        let key = (rule.to_owned(), pane);
        if let Some(limit) = self.limits.get_mut(&key) {
            if now.saturating_duration_since(limit.last) < cooldown {
                return Admit::Cooldown;
            }
            if !limit.window.allow(now) {
                return Admit::RateLimited;
            }
            limit.last = now;
            limit.cooldown = cooldown;
            return Admit::Yes;
        }
        let mut window = RateLimit::new(RULE_PANE_MAX, RULE_PANE_WINDOW);
        window.allow(now);
        self.limits.insert(
            key,
            Limit {
                last: now,
                cooldown,
                window,
            },
        );
        Admit::Yes
    }

    /// `rule` typed a command into `pane` at `sent` (taken before it was written): the next block
    /// there is its.
    pub fn note_sent(&mut self, pane: PaneId, rule: &str, depth: u8, sent: Instant) {
        self.caused.insert(
            pane,
            Caused {
                rule: rule.to_owned(),
                depth,
                sent,
            },
        );
    }

    /// For a block of `pane` that started at `started`: the rule command that caused it, if any
    /// (then forgotten). The window of [`CAUSED_WINDOW`] counts from the command to the block's
    /// start (its end does not matter, so a long run stays the rule's); an entry no block started
    /// for in time is dropped. A block that started before the command was typed leaves it for
    /// the next one. A block without a known start is measured at `now` and counts as caused.
    pub fn caused_by(
        &mut self,
        pane: PaneId,
        started: Option<Instant>,
        now: Instant,
    ) -> Option<Caused> {
        let entry = self.caused.get(&pane)?;
        let at = started.unwrap_or(now);
        if at.saturating_duration_since(entry.sent) > CAUSED_WINDOW {
            self.caused.remove(&pane);
            return None;
        }
        if started.is_some_and(|started| started < entry.sent) {
            return None;
        }
        self.caused.remove(&pane)
    }

    /// Adds a line to the log; a firing counts for the rule's statistics.
    pub fn record(&mut self, fired: Fired) {
        if fired.outcome.counts() {
            let stats = self.stats.entry(fired.rule.clone()).or_default();
            stats.hits += 1;
            stats.last = Some(fired.at);
        }
        self.log.push_back(fired);
        while self.log.len() > MAX_LOG {
            self.log.pop_front();
        }
    }

    pub fn stats(&self, rule: &str) -> Option<&Stats> {
        self.stats.get(rule)
    }

    /// Whether `rule` may still run a command in `pane` without asking: at most
    /// [`AUTO_RULE_PANE_MAX`] per rule and pane and [`AUTO_GLOBAL_MAX`] in all within
    /// [`AUTO_WINDOW`]. Takes nothing.
    pub fn auto_budget(&self, rule: &str, pane: PaneId, now: Instant) -> Budget {
        if self.auto_global.used(now) >= AUTO_GLOBAL_MAX {
            return Budget::GlobalFull;
        }
        let used = self
            .auto_limits
            .get(&(rule.to_owned(), pane))
            .map_or(0, |window| window.used(now));
        if used >= AUTO_RULE_PANE_MAX {
            Budget::RuleFull
        } else {
            Budget::Left
        }
    }

    /// Counts an automatic run of `rule` in `pane` (after [`Runtime::auto_budget`] said `Left`).
    pub fn auto_take(&mut self, rule: &str, pane: PaneId, now: Instant) {
        if self.auto_limits.len() >= MAX_LIMITS {
            self.auto_limits.retain(|_, window| window.used(now) > 0);
        }
        self.auto_limits
            .entry((rule.to_owned(), pane))
            .or_default()
            .take(now);
        self.auto_global.take(now);
    }

    /// `pane` closed: forgets its limits, budgets, caused entry and busy mark (pane ids are never
    /// reused).
    pub fn pane_closed(&mut self, pane: PaneId) {
        self.limits.retain(|(_, of), _| *of != Some(pane));
        self.auto_limits.retain(|(_, of), _| *of != pane);
        self.caused.remove(&pane);
        self.busy.remove(&pane);
    }

    /// A rule put a command into `pane` at the prompt `at` (a suggestion or a run): no rule may
    /// send to it again until it shows another prompt (the command ended or was dropped).
    pub fn mark_busy(&mut self, pane: PaneId, at: PromptMark) {
        self.busy.insert(pane, at);
    }

    /// Whether a rule already put a command into `pane` at the prompt that waits there now
    /// (`now`; `None`: no prompt waits). A mark for an earlier prompt is forgotten.
    pub fn is_busy(&mut self, pane: PaneId, now: Option<PromptMark>) -> bool {
        match self.busy.get(&pane) {
            Some(at) if Some(*at) == now => true,
            Some(_) if now.is_some() => {
                self.busy.remove(&pane);
                false
            }
            // No prompt waits (the command runs): still busy.
            Some(_) => true,
            None => false,
        }
    }

    /// After the rules changed: forgets what belongs to rules that are gone (by name).
    pub fn retain_rules(&mut self, keep: impl Fn(&str) -> bool) {
        self.stats.retain(|name, _| keep(name));
        self.limits.retain(|(name, _), _| keep(name));
        self.caused.retain(|_, caused| keep(&caused.rule));
        self.auto_limits.retain(|(name, _), _| keep(name));
    }
}

/// One line of the rule log: never output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fired {
    /// Unix seconds.
    pub at: u64,
    pub rule: String,
    /// How the pane is named (host, else name, else `#id`).
    pub pane: Option<String>,
    pub host: Option<String>,
    pub action: ActionKind,
    pub outcome: Outcome,
}

/// What came of a firing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A notice, a host note or a mark was shown.
    Shown,
    /// A command was put into the command line.
    Inserted,
    /// The question before a run opened.
    Asked,
    /// The command ran after the user agreed.
    Ran,
    /// The command ran without asking (allow list, every condition of the gate held).
    RanAutomatically,
    /// The user cancelled the question.
    Declined,
    /// The plugin got the event.
    Sent,
    Cooldown,
    RateLimited,
    /// The pane was not waiting for a command with an empty command line.
    Busy,
    /// The pane, the snippet, the note or the plugin is gone.
    Gone,
    /// Not allowed (a right is missing, a question is open, the command cannot be built).
    Refused,
    /// The time for the event was up.
    OverBudget,
}

impl Outcome {
    /// Whether the line counts as a hit of the rule (the answer to a question does not count
    /// again).
    fn counts(self) -> bool {
        !matches!(
            self,
            Outcome::Cooldown
                | Outcome::RateLimited
                | Outcome::OverBudget
                | Outcome::Ran
                | Outcome::Declined
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fired(rule: &str, outcome: Outcome) -> Fired {
        Fired {
            at: 7,
            rule: rule.to_owned(),
            pane: None,
            host: None,
            action: ActionKind::Notice,
            outcome,
        }
    }

    #[test]
    fn cooldown_per_pane_and_rate_limit() {
        let mut runtime = Runtime::default();
        let start = Instant::now();
        let cool = Duration::from_secs(10);
        assert_eq!(runtime.admit("r", Some(1), cool, start), Admit::Yes);
        assert_eq!(
            runtime.admit("r", Some(1), cool, start + Duration::from_secs(5)),
            Admit::Cooldown
        );
        assert_eq!(runtime.admit("r", Some(2), cool, start), Admit::Yes);
        assert_eq!(runtime.admit("other", Some(1), cool, start), Admit::Yes);
        let mut at = start;
        for _ in 1..RULE_PANE_MAX {
            at += Duration::from_secs(11);
            assert_eq!(runtime.admit("r", Some(1), cool, at), Admit::Yes);
        }
        at += Duration::from_secs(11);
        assert_eq!(runtime.admit("r", Some(1), cool, at), Admit::RateLimited);
        assert_eq!(
            runtime.admit("r", Some(1), cool, start + RULE_PANE_WINDOW + cool),
            Admit::Yes
        );
    }

    #[test]
    fn automatic_budgets_per_rule_and_pane_and_in_all() {
        let mut runtime = Runtime::default();
        let start = Instant::now();
        for _ in 0..AUTO_RULE_PANE_MAX {
            assert_eq!(runtime.auto_budget("r", 1, start), Budget::Left);
            runtime.auto_take("r", 1, start);
        }
        assert_eq!(runtime.auto_budget("r", 1, start), Budget::RuleFull);
        assert_eq!(runtime.auto_budget("r", 2, start), Budget::Left);
        assert_eq!(
            runtime.auto_budget("r", 1, start + AUTO_WINDOW),
            Budget::Left
        );
        let mut pane = 10;
        while runtime.auto_global.used(start) < AUTO_GLOBAL_MAX {
            runtime.auto_take("other", pane, start);
            pane += 1;
        }
        assert_eq!(runtime.auto_budget("new", 99, start), Budget::GlobalFull);
        assert_eq!(
            runtime.auto_budget("new", 99, start + AUTO_WINDOW),
            Budget::Left
        );
        runtime.retain_rules(|name| name != "r");
        assert!(runtime.auto_limits.keys().all(|(name, _)| name != "r"));
    }

    #[test]
    fn the_block_after_a_rule_command_is_its() {
        let mut runtime = Runtime::default();
        let sent = Instant::now();
        runtime.note_sent(3, "fix", 1, sent);
        // A block that started before the command was typed is not its.
        let before = sent.checked_sub(Duration::from_secs(1));
        if before.is_some() {
            assert_eq!(runtime.caused_by(3, before, sent), None);
        }
        let caused = runtime
            .caused_by(3, Some(sent + Duration::from_millis(5)), sent)
            .unwrap();
        assert_eq!((caused.rule.as_str(), caused.depth), ("fix", 1));
        assert_eq!(runtime.caused_by(3, Some(sent), sent), None, "taken");
        runtime.note_sent(3, "fix", 1, sent);
        assert_eq!(
            runtime.caused_by(3, None, sent + CAUSED_WINDOW + Duration::from_secs(1)),
            None,
            "expired"
        );
        assert_eq!(runtime.caused_by(3, None, sent), None, "dropped");
        runtime.note_sent(4, "gone", 1, sent);
        runtime.retain_rules(|name| name != "gone");
        assert_eq!(runtime.caused_by(4, None, sent), None);
    }

    #[test]
    fn a_long_run_of_a_rule_command_stays_its_block() {
        let mut runtime = Runtime::default();
        let sent = Instant::now();
        runtime.note_sent(3, "fix", 1, sent);
        // The block started at once and ended a minute later: still the rule's.
        let caused = runtime.caused_by(
            3,
            Some(sent + Duration::from_millis(50)),
            sent + Duration::from_secs(60),
        );
        assert_eq!(
            caused.map(|c| (c.rule, c.depth)),
            Some(("fix".to_owned(), 1))
        );
        // A block that only started after the window is not the rule's; the entry goes.
        runtime.note_sent(3, "fix", 1, sent);
        let late = sent + CAUSED_WINDOW + Duration::from_secs(1);
        assert_eq!(runtime.caused_by(3, Some(late), late), None);
        assert_eq!(runtime.caused_by(3, None, sent), None, "dropped");
    }

    #[test]
    fn limits_keep_a_long_cooldown_and_go_with_their_pane() {
        let mut runtime = Runtime::default();
        let start = Instant::now();
        let hour = Duration::from_secs(3600);
        assert_eq!(runtime.admit("note", Some(1), hour, start), Admit::Yes);
        // Fill the limits up to the purge with other panes.
        for pane in 100..(100 + MAX_LIMITS as PaneId) {
            runtime.admit("other", Some(pane), Duration::ZERO, start);
        }
        let later = start + Duration::from_secs(11 * 60);
        // The purge at the cap drops the idle "other" entries, not the hour-long cooldown.
        assert_eq!(runtime.admit("x", Some(2), hour, later), Admit::Yes);
        assert_eq!(runtime.admit("note", Some(1), hour, later), Admit::Cooldown);
        // A closed pane takes its limits, budgets, caused entry and busy mark along.
        runtime.auto_take("note", 1, later);
        runtime.note_sent(1, "note", 1, later);
        runtime.mark_busy(1, PromptMark::Marked(4));
        runtime.pane_closed(1);
        assert_eq!(runtime.admit("note", Some(1), hour, later), Admit::Yes);
        assert_eq!(runtime.auto_budget("note", 1, later), Budget::Left);
        assert!(runtime.auto_limits.is_empty());
        assert_eq!(runtime.caused_by(1, None, later), None);
        assert!(!runtime.is_busy(1, Some(PromptMark::Marked(4))));
    }

    #[test]
    fn a_pane_is_busy_until_another_prompt_shows() {
        let mut runtime = Runtime::default();
        assert!(!runtime.is_busy(1, Some(PromptMark::Marked(4))));
        runtime.mark_busy(1, PromptMark::Marked(4));
        assert!(
            runtime.is_busy(1, Some(PromptMark::Marked(4))),
            "same prompt"
        );
        assert!(runtime.is_busy(1, None), "the command runs");
        assert!(
            !runtime.is_busy(2, Some(PromptMark::Marked(4))),
            "other pane"
        );
        assert!(
            !runtime.is_busy(1, Some(PromptMark::Marked(5))),
            "next prompt"
        );
        assert!(
            !runtime.is_busy(1, Some(PromptMark::Marked(4))),
            "forgotten"
        );
        runtime.mark_busy(1, PromptMark::Unmarked(2));
        assert!(runtime.is_busy(1, Some(PromptMark::Unmarked(2))));
        assert!(!runtime.is_busy(1, Some(PromptMark::Unmarked(3))));
    }

    #[test]
    fn the_log_is_bounded_and_counts_hits() {
        let mut runtime = Runtime::default();
        for _ in 0..MAX_LOG + 10 {
            runtime.record(fired("r", Outcome::Shown));
        }
        runtime.record(fired("r", Outcome::Cooldown));
        runtime.record(fired("r", Outcome::Declined));
        assert_eq!(runtime.log.len(), MAX_LOG);
        let stats = runtime.stats("r").unwrap();
        assert_eq!(stats.hits, (MAX_LOG + 10) as u64);
        assert_eq!(stats.last, Some(7));
        runtime.retain_rules(|_| false);
        assert!(runtime.stats("r").is_none());
    }
}
