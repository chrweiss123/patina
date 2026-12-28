// SPDX-License-Identifier: GPL-3.0-or-later
//! The form of the rule editor (Settings → Rules) and its dry run. Plain data and logic, no
//! window: the page (`settings_rules.rs`) draws it.
//!
//! The form keeps every field as typed, also those of the other triggers and actions, so that
//! switching back and forth loses nothing; [`Form::to_spec`] takes only the fields of the chosen
//! kinds. The engine's own check (`rules::check`) decides what is valid; the form adds only the
//! unique name. The dry run compiles the rule and tests it against one finished command block:
//! it shows what would happen and does nothing (nothing is run, typed, counted, marked or logged).

use crate::cleantext::{one_line_max, same_name};
use crate::i18n::{fill, tr};
use crate::rules::engine::{self, Event, Facts, Trigger};
use crate::rules::gate::{self, Gate, Why};
use crate::rules::template::{self, Part};
use crate::rules::{
    check, ActionKind, ConnEvent, MarkTarget, Origin, PaneKind, Spec, TriggerKind,
    DEFAULT_COOLDOWN_SECS,
};
use crate::snippet_scope::split_list;

/// Longest pattern or command shown in a summary, in characters.
const SUMMARY_CHARS: usize = 40;
/// Longest match shown by the dry run, in characters.
const MATCH_CHARS: usize = 120;

/// The fields of the form, as typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub name: String,
    pub trigger: TriggerKind,
    pub pattern: String,
    pub regex: bool,
    pub ignore_case: bool,
    pub exit: String,
    pub command_match: String,
    pub event: ConnEvent,
    pub channel: String,
    pub panes: PaneKind,
    /// Comma-separated host patterns.
    pub hosts: String,
    /// Comma-separated tab group names.
    pub groups: String,
    pub action: ActionKind,
    pub message: String,
    pub mark: MarkTarget,
    pub command: String,
    pub snippet: String,
    pub plugin: String,
    pub automatic: bool,
    pub cooldown: String,
    /// Kept from the rule being edited.
    pub enabled: bool,
    pub origin: Origin,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            name: String::new(),
            trigger: TriggerKind::Output,
            pattern: String::new(),
            regex: false,
            ignore_case: false,
            exit: String::new(),
            command_match: String::new(),
            event: ConnEvent::Opened,
            channel: String::new(),
            panes: PaneKind::All,
            hosts: String::new(),
            groups: String::new(),
            action: ActionKind::Notice,
            message: String::new(),
            mark: MarkTarget::Block,
            command: String::new(),
            snippet: String::new(),
            plugin: String::new(),
            automatic: false,
            cooldown: DEFAULT_COOLDOWN_SECS.to_string(),
            enabled: true,
            origin: Origin::User,
        }
    }
}

impl Form {
    /// The form of an existing rule. Values the form cannot show (an unknown trigger, action or
    /// pane kind) fall back to the defaults.
    pub fn from_spec(spec: &Spec) -> Self {
        let defaults = Form::default();
        Self {
            name: spec.name.clone(),
            trigger: spec.trigger_kind().unwrap_or(defaults.trigger),
            pattern: spec.pattern.clone(),
            regex: spec.regex,
            ignore_case: spec.ignore_case,
            exit: spec.exit.clone(),
            command_match: spec.command_match.clone(),
            event: ConnEvent::from_id(&spec.event).unwrap_or(defaults.event),
            channel: spec.channel.clone(),
            panes: spec.pane_kind().unwrap_or(defaults.panes),
            hosts: spec.hosts.join(", "),
            groups: spec.groups.join(", "),
            action: spec.action_kind().unwrap_or(defaults.action),
            message: spec.message.clone(),
            mark: MarkTarget::from_id(&spec.mark).unwrap_or(defaults.mark),
            command: spec.command.clone(),
            snippet: spec.snippet.clone(),
            plugin: spec.plugin.clone(),
            automatic: spec.automatic,
            cooldown: spec.cooldown.to_string(),
            enabled: spec.enabled,
            origin: spec.origin.clone(),
        }
    }

    /// Whether the command has a `{{placeholder}}` (such a command never runs without asking).
    pub fn has_placeholders(&self) -> bool {
        !crate::snippets::placeholders(&self.command).is_empty()
    }

    /// Whether "Run without asking" can be chosen for this rule.
    pub fn automatic_possible(&self) -> bool {
        self.action == ActionKind::Run && !self.has_placeholders()
    }

    /// The rule as the form describes it: only the fields of the chosen trigger and action
    /// (the rest is empty), not yet checked. A cooldown that is no number is an error.
    pub fn to_spec(&self) -> Result<Spec, String> {
        let cooldown = self
            .cooldown
            .trim()
            .parse::<u32>()
            .map_err(|_| check::Problem::CooldownRange.message())?;
        let trigger = self.trigger;
        let blocks = matches!(trigger, TriggerKind::Output | TriggerKind::CommandEnd);
        let pattern_here = matches!(trigger, TriggerKind::Output | TriggerKind::Channel);
        let scoped = trigger != TriggerKind::Channel;
        let action = self.action;
        let commands = matches!(action, ActionKind::Suggest | ActionKind::Run);
        let text = |on: bool, value: &str| if on { value.to_owned() } else { String::new() };
        Ok(Spec {
            name: self.name.trim().to_owned(),
            enabled: self.enabled,
            origin: self.origin.clone(),
            hosts: if scoped {
                split_list(&self.hosts)
            } else {
                Vec::new()
            },
            groups: if scoped {
                split_list(&self.groups)
            } else {
                Vec::new()
            },
            panes: if scoped {
                self.panes.id().to_owned()
            } else {
                String::new()
            },
            trigger: trigger.id().to_owned(),
            pattern: text(pattern_here, &self.pattern),
            regex: pattern_here && self.regex,
            ignore_case: pattern_here && self.ignore_case,
            exit: text(blocks, self.exit.trim()),
            command_match: text(blocks, self.command_match.trim()),
            event: text(trigger == TriggerKind::Connection, self.event.id()),
            channel: text(trigger == TriggerKind::Channel, self.channel.trim()),
            action: action.id().to_owned(),
            message: text(action == ActionKind::Notice, &self.message),
            mark: text(action == ActionKind::Mark, self.mark.id()),
            command: text(commands, self.command.trim()),
            snippet: text(action == ActionKind::Suggest, self.snippet.trim()),
            plugin: text(action == ActionKind::Plugin, self.plugin.trim()),
            automatic: self.automatic && self.automatic_possible(),
            cooldown,
            ..Spec::default()
        })
    }

    /// The checked rule, or the message of its first problem. `others`: the rules there are;
    /// `original`: the name of the rule being edited (it may keep its name).
    pub fn validate(&self, others: &[Spec], original: Option<&str>) -> Result<Spec, String> {
        let spec = self.to_spec()?;
        check::check(&spec).map_err(|problem| problem.message())?;
        let taken = others.iter().any(|other| {
            same_name(&other.name, &spec.name)
                && original.is_none_or(|original| !same_name(&other.name, original))
        });
        if taken {
            return Err(check::Problem::NameTaken.message());
        }
        Ok(spec)
    }
}

/// Longest program name taken into a prefilled rule, in characters.
const PROGRAM_CHARS: usize = 30;
/// Longest selection that becomes the pattern of a prefilled rule, in characters.
const SELECTION_CHARS: usize = 200;

/// The field that wants the keyboard focus after "Create rule from this block".
pub const NAME_FIELD: &str = "rule-name";
pub const PATTERN_FIELD: &str = "rule-pattern";

impl Form {
    /// A rule prefilled from a command block ("Create rule from this block"): the selected text
    /// (one line) as the output pattern, else a failed command's end, else an output rule whose
    /// pattern the user types; for the block's pane (its host, or local panes) and its tab group;
    /// a notice. `taken`: whether a rule of that name exists. Also the field to focus.
    pub fn from_block(
        block: &BlockInfo,
        selection: Option<&str>,
        taken: impl Fn(&str) -> bool,
    ) -> (Self, &'static str) {
        let program: String = block
            .command
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| !crate::cleantext::is_hidden(*c))
            .take(PROGRAM_CHARS)
            .collect();
        let selection = selection
            .map(str::trim)
            .filter(|text| {
                !text.is_empty()
                    && !text.contains('\n')
                    && text.chars().count() <= SELECTION_CHARS
                    && !text.chars().any(crate::cleantext::is_hidden)
            })
            .map(str::to_owned);
        let failed = block.exit.is_some_and(|code| code != 0);
        let mut form = Form {
            // A glob on the command line: the program and whatever follows.
            command_match: if program.is_empty() || program.contains(['*', '?', '[']) {
                String::new()
            } else {
                format!("{program}*")
            },
            ..Form::default()
        };
        let base = if program.is_empty() {
            tr("New rule").to_owned()
        } else if selection.is_none() && failed {
            fill(tr("When “{command}” fails"), &[("command", &program)])
        } else {
            fill(tr("Output of “{command}”"), &[("command", &program)])
        };
        let focus = match selection {
            Some(text) => {
                form.pattern = text;
                NAME_FIELD
            }
            None if failed => {
                form.trigger = TriggerKind::CommandEnd;
                form.exit = "!=0".to_owned();
                NAME_FIELD
            }
            None => PATTERN_FIELD,
        };
        if block.facts.ssh {
            form.panes = PaneKind::Ssh;
            form.hosts = block.facts.hosts.first().cloned().unwrap_or_default();
        } else {
            form.panes = PaneKind::Local;
        }
        form.groups = block.facts.group.clone().unwrap_or_default();
        form.name = crate::cleantext::free_name(&base, crate::rules::MAX_NAME_CHARS, taken);
        form.message = form.name.clone();
        (form, focus)
    }
}

/// What the rule does, in a few words (also the "Would …" of the dry run).
fn action_text(spec: &Spec) -> String {
    let command = || one_line_max(&spec.command, SUMMARY_CHARS);
    match spec.action_kind() {
        Some(ActionKind::Notice) => fill(
            tr("show the notice “{text}”"),
            &[("text", &one_line_max(&spec.message, SUMMARY_CHARS))],
        ),
        Some(ActionKind::Mark) => match MarkTarget::from_id(&spec.mark) {
            Some(MarkTarget::Pane) => tr("mark the pane").to_owned(),
            Some(MarkTarget::Tab) => tr("mark the tab").to_owned(),
            _ => tr("mark the block").to_owned(),
        },
        Some(ActionKind::HostNote) => tr("show the host note").to_owned(),
        Some(ActionKind::Suggest) if spec.command.is_empty() => fill(
            tr("suggest the snippet “{name}”"),
            &[("name", &one_line_max(&spec.snippet, SUMMARY_CHARS))],
        ),
        Some(ActionKind::Suggest) => fill(tr("suggest “{command}”"), &[("command", &command())]),
        Some(ActionKind::Run) => fill(
            tr("run “{command}” after asking"),
            &[("command", &command())],
        ),
        Some(ActionKind::Plugin) => fill(
            tr("call the plugin “{plugin}”"),
            &[("plugin", &one_line_max(&spec.plugin, SUMMARY_CHARS))],
        ),
        None => one_line_max(&spec.action, SUMMARY_CHARS),
    }
}

/// One line about a rule: when it fires, where, and what it does.
pub fn summary(spec: &Spec) -> String {
    let pattern = || one_line_max(&spec.pattern, SUMMARY_CHARS);
    let when = match spec.trigger_kind() {
        Some(TriggerKind::Output) if spec.regex => fill(
            tr("When the output matches /{pattern}/"),
            &[("pattern", &pattern())],
        ),
        Some(TriggerKind::Output) => fill(
            tr("When the output contains “{pattern}”"),
            &[("pattern", &pattern())],
        ),
        Some(TriggerKind::CommandEnd) if !spec.exit.is_empty() => fill(
            tr("When a command ends with exit code {exit}"),
            &[("exit", &one_line_max(&spec.exit, SUMMARY_CHARS))],
        ),
        Some(TriggerKind::CommandEnd) => tr("When a command ends").to_owned(),
        Some(TriggerKind::Connection) => match ConnEvent::from_id(&spec.event) {
            Some(ConnEvent::Closed) => tr("When an ssh connection closes").to_owned(),
            Some(ConnEvent::Failed) => tr("When an ssh connection fails").to_owned(),
            _ => tr("When an ssh connection opens").to_owned(),
        },
        Some(TriggerKind::Channel) => fill(
            tr("When “{channel}” gets data"),
            &[("channel", &one_line_max(&spec.channel, SUMMARY_CHARS))],
        ),
        None => one_line_max(&spec.trigger, SUMMARY_CHARS),
    };
    let mut text = when;
    if spec.trigger_kind() != Some(TriggerKind::Channel) {
        let panes = match spec.pane_kind() {
            Some(PaneKind::Local) => tr("in local panes"),
            Some(PaneKind::Ssh) => tr("in ssh panes"),
            _ => tr("in all panes"),
        };
        text += " · ";
        text += panes;
        if !spec.hosts.is_empty() {
            text += " · ";
            text += &fill(
                tr("on {hosts}"),
                &[(
                    "hosts",
                    &one_line_max(&spec.hosts.join(", "), SUMMARY_CHARS),
                )],
            );
        }
    }
    text += " → ";
    text += &action_text(spec);
    text
}

/// A finished command block to test a rule against (taken when the Rules page shows up, held
/// only in the dialog, never logged).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockInfo {
    pub command: String,
    /// The start of its output (as much as output rules look at); `None`: no longer readable.
    pub output: Option<String>,
    pub exit: Option<i32>,
    /// Guessed without the shell integration (no exit code).
    pub estimated: bool,
    pub facts: Facts,
    pub live: bool,
    pub broadcast: bool,
    /// How the pane is named.
    pub pane: String,
    /// The selected block (else the newest one).
    pub selected: bool,
}

impl BlockInfo {
    /// "“make” · exit 2 · web-1" for the head of the dry run.
    pub fn label(&self) -> String {
        let mut text = fill(
            tr("“{command}”"),
            &[("command", &one_line_max(&self.command, SUMMARY_CHARS))],
        );
        if let Some(exit) = self.exit {
            text += " · ";
            text += &fill(tr("exit {code}"), &[("code", &exit.to_string())]);
        }
        text += " · ";
        text += &one_line_max(&self.pane, SUMMARY_CHARS);
        text
    }
}

/// What the dry run needs to know about automatic runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DryEnv {
    pub automatic: bool,
    pub paused: bool,
    pub policy_allows: bool,
    /// The system policy forbids rules from plugins (the engine leaves them out).
    pub plugin_rules_forbidden: bool,
    pub allow: Vec<String>,
    /// The snippets a "suggest" rule may name.
    pub snippets: crate::snippets::Snippets,
}

/// The result of a dry run, ready to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DryRun {
    /// Whether the rule fires for the block.
    pub fires: bool,
    /// What was found (or why nothing fires).
    pub verdict: String,
    /// The placeholders of the command with the values they would get (quoted).
    pub values: Vec<(String, String)>,
    /// What the rule would do.
    pub would: Option<String>,
    /// The command as it would be typed, in pieces: `true` for a value from the event.
    pub command: Vec<(String, bool)>,
    /// Further lines (live host, automatic).
    pub notes: Vec<String>,
}

impl DryRun {
    fn verdict(verdict: String) -> Self {
        Self {
            fires: false,
            verdict,
            values: Vec::new(),
            would: None,
            command: Vec::new(),
            notes: Vec::new(),
        }
    }
}

/// Tests the checked rule `spec` against `block`: whether it fires, with which values and what it
/// would do. Pure: nothing happens. Rate limits, the cooldown and the loop protection are left
/// out.
pub fn dry_run(spec: &Spec, block: &BlockInfo, env: &DryEnv) -> DryRun {
    let rule = match check::compile(spec) {
        Ok(rule) => rule,
        Err(problem) => return DryRun::verdict(problem.message()),
    };
    if env.plugin_rules_forbidden && matches!(spec.origin, Origin::Plugin(_)) {
        return DryRun::verdict(
            tr("The system policy does not allow rules from plugins: this rule does not run.")
                .to_owned(),
        );
    }
    if matches!(
        rule.trigger,
        Trigger::Connection { .. } | Trigger::Channel { .. }
    ) {
        return DryRun::verdict(
            tr("Connection and plugin channel rules cannot be tested against a command block.")
                .to_owned(),
        );
    }
    if !engine::in_scope(&rule, &block.facts) {
        return DryRun::verdict(tr("The rule does not apply to this pane.").to_owned());
    }
    let event = Event::CommandEnd {
        command: &block.command,
        exit: block.exit,
        output: block.output.as_deref(),
    };
    let Ok(found) = engine::dry_run(&rule, &block.facts, &event) else {
        return DryRun::verdict(
            tr("The pattern took too long on this output and was stopped.").to_owned(),
        );
    };
    let Some(values) = found else {
        let reason = if matches!(rule.trigger, Trigger::Output { .. }) && block.output.is_none() {
            tr("No match: the output of this block can no longer be read.")
        } else {
            tr("No match.")
        };
        return DryRun::verdict(reason.to_owned());
    };
    let verdict = match values.0.get("match") {
        Some(found) => fill(
            tr("Match: “{text}”"),
            &[("text", &one_line_max(found, MATCH_CHARS))],
        ),
        None => tr("The rule fires for this block.").to_owned(),
    };
    let mut out = DryRun {
        fires: true,
        verdict,
        values: Vec::new(),
        would: Some(fill(
            tr("Would: {action}"),
            &[("action", &action_text(spec))],
        )),
        command: Vec::new(),
        notes: Vec::new(),
    };
    // The command, or the text of the snippet the rule suggests (built the same way).
    let command = match spec.action_kind() {
        Some(ActionKind::Suggest | ActionKind::Run) if !spec.command.is_empty() => {
            spec.command.clone()
        }
        Some(ActionKind::Suggest) if !spec.snippet.is_empty() => {
            match env.snippets.named(&spec.snippet) {
                Some(snippet) => snippet.text.clone(),
                None => {
                    out.notes.push(fill(
                        tr("The snippet “{snippet}” was not found: nothing would be suggested."),
                        &[("snippet", &one_line_max(&spec.snippet, MATCH_CHARS))],
                    ));
                    return out;
                }
            }
        }
        _ => return out,
    };
    for name in crate::snippets::placeholders(&command) {
        if let Some(value) = values.0.get(&name) {
            let quoted = template::shell_quote(&template::clean_value(value).0);
            out.values.push((name, one_line_max(&quoted, MATCH_CHARS)));
        }
    }
    let rendered = match template::render(&command, &values) {
        Ok(rendered) => rendered,
        Err(template::RenderError::Value) => {
            out.notes.push(
                tr("A value holds a backslash, a single quote, a backtick, $( or ${, or starts with a dash: no command would be built.")
                    .to_owned(),
            );
            return out;
        }
        Err(_) => {
            out.notes
                .push(tr("The command cannot be built from these values.").to_owned());
            let reason = template::failure_reason(&command, &values);
            if !out.notes.contains(&reason) {
                out.notes.push(reason);
            }
            return out;
        }
    };
    out.command = rendered
        .parts
        .iter()
        .map(|part| match part {
            Part::Text(text) => (text.clone(), false),
            Part::Value { quoted, .. } => (quoted.clone(), true),
        })
        .collect();
    if spec.action_kind() != Some(ActionKind::Run) {
        return out;
    }
    if block.live {
        out.notes
            .push(tr("The pane is a live host: the live warning applies as well.").to_owned());
    }
    let decision = gate::gate(&gate::Inputs {
        global_on: env.automatic,
        paused: env.paused,
        policy_allows: env.policy_allows,
        rule_allows: spec.automatic,
        has_placeholders: rendered
            .parts
            .iter()
            .any(|part| matches!(part, Part::Value { .. })),
        command: &rendered.command,
        allow: &env.allow,
        live: block.live,
        broadcast: block.broadcast,
        depth: 0,
        budget_left: true,
    });
    out.notes.push(match decision {
        Gate::Run => tr("Would run without asking.").to_owned(),
        Gate::Ask(Why::NotInRule) => tr("Would ask before running.").to_owned(),
        Gate::Ask(why) => fill(
            tr("Would ask before running: {reason}"),
            &[("reason", why.message())],
        ),
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(edit: impl FnOnce(&mut Form)) -> Form {
        let mut form = Form {
            name: "Disk full".into(),
            pattern: "No space left".into(),
            message: "Check the disk".into(),
            ..Form::default()
        };
        edit(&mut form);
        form
    }

    #[test]
    fn every_kind_round_trips_through_the_form() {
        for trigger in TriggerKind::ALL {
            for action in ActionKind::ALL {
                let mut f = form(|f| {
                    f.trigger = *trigger;
                    f.action = *action;
                    f.event = ConnEvent::Failed;
                    f.channel = "mon.alerts".into();
                    f.mark = MarkTarget::Pane;
                    f.command = "df -h".into();
                    f.plugin = "mon".into();
                    f.exit = "!=0".into();
                    f.command_match = "make*".into();
                    f.hosts = "web-*, db1".into();
                    f.panes = PaneKind::Ssh;
                });
                if *trigger == TriggerKind::CommandEnd {
                    f.pattern.clear();
                }
                let Ok(spec) = f.validate(&[], None) else {
                    continue;
                };
                let back = Form::from_spec(&spec);
                assert_eq!(back.to_spec(), Ok(spec.clone()), "{trigger:?} {action:?}");
                assert_eq!(back.trigger, *trigger);
                assert_eq!(back.action, *action);
            }
        }
    }

    #[test]
    fn only_the_fields_of_the_chosen_kinds_are_taken() {
        let f = form(|f| {
            f.trigger = TriggerKind::CommandEnd;
            f.exit = " !=0 ".into();
            f.event = ConnEvent::Closed;
            f.channel = "a.b".into();
            f.command = "df".into();
        });
        let spec = f.validate(&[], None).unwrap();
        assert_eq!(spec.pattern, "");
        assert_eq!(spec.exit, "!=0");
        assert_eq!(spec.event, "");
        assert_eq!(spec.channel, "");
        assert_eq!(spec.command, "");
        assert_eq!(spec.message, "Check the disk");
        // Switching back keeps what was typed.
        let back = Form {
            trigger: TriggerKind::Output,
            ..f
        };
        assert_eq!(back.to_spec().unwrap().pattern, "No space left");
        // A channel rule has no scope.
        let channel = form(|f| {
            f.trigger = TriggerKind::Channel;
            f.channel = "mon.alerts".into();
            f.hosts = "web-*".into();
            f.panes = PaneKind::Local;
        });
        let spec = channel.validate(&[], None).unwrap();
        assert!(spec.hosts.is_empty() && spec.panes.is_empty());
    }

    #[test]
    fn the_engine_check_and_the_unique_name_give_the_messages() {
        let others = vec![form(|_| {}).to_spec().unwrap()];
        let taken = form(|f| f.name = "DISK FULL".into());
        assert_eq!(
            taken.validate(&others, None),
            Err(check::Problem::NameTaken.message())
        );
        assert!(taken.validate(&others, Some("disk full")).is_ok());
        let cases: Vec<(Form, check::Problem)> = vec![
            (form(|f| f.name = " ".into()), check::Problem::NameMissing),
            (form(|f| f.pattern.clear()), check::Problem::PatternMissing),
            (
                form(|f| {
                    f.pattern = "(".into();
                    f.regex = true;
                }),
                check::Problem::RegexInvalid(String::new()),
            ),
            (form(|f| f.exit = "x".into()), check::Problem::ExitInvalid),
            (form(|f| f.message.clear()), check::Problem::MessageMissing),
            (
                form(|f| {
                    f.action = ActionKind::Run;
                    f.command = "echo {{nope}}".into();
                }),
                check::Problem::PlaceholderUnknown("nope".into()),
            ),
            (
                form(|f| {
                    f.trigger = TriggerKind::Connection;
                    f.pattern.clear();
                    f.panes = PaneKind::Local;
                }),
                check::Problem::PanesNotHere,
            ),
        ];
        for (f, problem) in cases {
            let err = f.validate(&[], None).unwrap_err();
            if let check::Problem::RegexInvalid(_) = problem {
                assert!(
                    err.starts_with("The regular expression is not valid"),
                    "{err}"
                );
            } else {
                assert_eq!(err, problem.message());
            }
        }
        let bad_cooldown = form(|f| f.cooldown = "soon".into());
        assert_eq!(
            bad_cooldown.validate(&[], None),
            Err(check::Problem::CooldownRange.message())
        );
    }

    #[test]
    fn automatic_only_for_run_without_placeholders() {
        let run = form(|f| {
            f.action = ActionKind::Run;
            f.command = "systemctl restart nginx".into();
            f.automatic = true;
            f.cooldown = "60".into();
        });
        assert!(run.validate(&[], None).unwrap().automatic);
        let with_value = Form {
            command: "echo {{host}}".into(),
            ..run.clone()
        };
        assert!(!with_value.automatic_possible());
        assert!(!with_value.validate(&[], None).unwrap().automatic);
        let suggest = Form {
            action: ActionKind::Suggest,
            ..run.clone()
        };
        assert!(!suggest.validate(&[], None).unwrap().automatic);
        let short = Form {
            cooldown: "10".into(),
            ..run
        };
        assert_eq!(
            short.validate(&[], None),
            Err(check::Problem::AutomaticCooldown.message())
        );
    }

    #[test]
    fn summaries_are_short_and_clean() {
        let spec = form(|f| {
            f.pattern = format!("disk\u{202E}full{}", "x".repeat(100));
            f.hosts = "web-*".into();
            f.panes = PaneKind::Ssh;
        })
        .to_spec()
        .unwrap();
        let text = summary(&spec);
        assert!(
            text.starts_with("When the output contains “diskfullxxx"),
            "{text}"
        );
        assert!(!text.contains('\u{202E}'));
        assert!(text.contains(" · in ssh panes · on web-* → show the notice “Check the disk”"));
        let run = form(|f| {
            f.trigger = TriggerKind::CommandEnd;
            f.pattern.clear();
            f.exit = "!=0".into();
            f.action = ActionKind::Run;
            f.command = "make clean\nrm -rf /".into();
        })
        .to_spec()
        .unwrap();
        let text = summary(&run);
        assert!(text.starts_with(
            "When a command ends with exit code !=0 · in all panes → run “make clean"
        ));
        assert!(!text.contains('\n'));
    }

    #[test]
    fn every_trigger_and_action_has_its_summary() {
        /// A change to the rule and the summary (or its part) it gives.
        type Case = (fn(&mut Spec), &'static str);
        let spec = |edit: fn(&mut Spec)| {
            let mut spec = Spec {
                name: "x".into(),
                pattern: "boom".into(),
                message: "Look".into(),
                ..Spec::default()
            };
            edit(&mut spec);
            summary(&spec)
        };
        let whens: [Case; 9] = [
            (|_| {}, "When the output contains “boom” · in all panes"),
            (
                |s| s.regex = true,
                "When the output matches /boom/ · in all panes",
            ),
            (
                |s| s.trigger = "command_end".into(),
                "When a command ends · in all panes",
            ),
            (
                |s| {
                    s.trigger = "connection".into();
                    s.panes = "local".into();
                },
                "When an ssh connection opens · in local panes",
            ),
            (
                |s| {
                    s.trigger = "connection".into();
                    s.event = "closed".into();
                },
                "When an ssh connection closes · in all panes",
            ),
            (
                |s| {
                    s.trigger = "connection".into();
                    s.event = "failed".into();
                    s.hosts = vec!["db-*".into(), "web1".into()];
                },
                "When an ssh connection fails · in all panes · on db-*, web1",
            ),
            // A channel rule has no panes.
            (
                |s| {
                    s.trigger = "channel".into();
                    s.channel = "feed.alarms".into();
                },
                "When “feed.alarms” gets data",
            ),
            // Unknown kinds (from a newer version) are shown as written.
            (|s| s.trigger = "bell".into(), "bell · in all panes"),
            (
                |s| s.panes = "remote".into(),
                "When the output contains “boom” · in all panes",
            ),
        ];
        for (edit, want) in whens {
            let text = spec(edit);
            assert_eq!(text, format!("{want} → show the notice “Look”"));
        }
        let actions: [Case; 9] = [
            (|s| s.action = "mark".into(), "mark the block"),
            (
                |s| {
                    s.action = "mark".into();
                    s.mark = "pane".into();
                },
                "mark the pane",
            ),
            (
                |s| {
                    s.action = "mark".into();
                    s.mark = "tab".into();
                },
                "mark the tab",
            ),
            (|s| s.action = "host_note".into(), "show the host note"),
            (
                |s| {
                    s.action = "suggest".into();
                    s.snippet = "Disk usage".into();
                },
                "suggest the snippet “Disk usage”",
            ),
            (
                |s| {
                    s.action = "suggest".into();
                    s.command = "df -h".into();
                },
                "suggest “df -h”",
            ),
            (
                |s| {
                    s.action = "run".into();
                    s.command = "uptime".into();
                },
                "run “uptime” after asking",
            ),
            (
                |s| {
                    s.action = "plugin".into();
                    s.plugin = "tips".into();
                },
                "call the plugin “tips”",
            ),
            (|s| s.action = "beep".into(), "beep"),
        ];
        for (edit, want) in actions {
            let text = spec(edit);
            assert_eq!(
                text,
                format!("When the output contains “boom” · in all panes → {want}")
            );
        }
    }

    fn block(output: &str) -> BlockInfo {
        BlockInfo {
            command: "systemctl status nginx".into(),
            output: Some(output.into()),
            exit: Some(3),
            estimated: false,
            facts: Facts {
                hosts: vec!["web-1".into()],
                user: Some("ops".into()),
                group: None,
                ssh: true,
            },
            live: false,
            broadcast: false,
            pane: "web-1".into(),
            selected: true,
        }
    }

    fn env() -> DryEnv {
        DryEnv {
            automatic: true,
            paused: false,
            policy_allows: true,
            plugin_rules_forbidden: false,
            allow: vec!["systemctl restart nginx".into()],
            snippets: crate::snippets::Snippets::default(),
        }
    }

    #[test]
    fn the_dry_run_shows_the_match_the_values_and_the_command() {
        let spec = form(|f| {
            f.pattern = r"unit (\S+) failed".into();
            f.regex = true;
            f.action = ActionKind::Suggest;
            f.command = "systemctl restart {{g1}} {{host}}".into();
        })
        .validate(&[], None)
        .unwrap();
        let dry = dry_run(&spec, &block("x\nunit it-s; failed\n"), &env());
        assert!(dry.fires);
        assert_eq!(dry.verdict, "Match: “unit it-s; failed”");
        assert_eq!(
            dry.values,
            [
                ("g1".to_owned(), "'it-s;'".to_owned()),
                ("host".to_owned(), "'web-1'".to_owned())
            ]
        );
        assert_eq!(
            dry.command,
            [
                ("systemctl restart ".to_owned(), false),
                ("'it-s;'".to_owned(), true),
                (" ".to_owned(), false),
                ("'web-1'".to_owned(), true),
            ]
        );
        assert!(dry.notes.is_empty(), "suggest never runs: {:?}", dry.notes);
        // A value with a single quote builds no command.
        let quote = dry_run(&spec, &block("x\nunit it's failed\n"), &env());
        assert!(quote.fires && quote.command.is_empty());
        assert_eq!(
            quote.notes,
            ["A value holds a backslash, a single quote, a backtick, $( or ${, or starts with a dash: no command would be built."]
        );
        // Neither does a value that starts with a dash (it would be an option).
        let dash = dry_run(&spec, &block("x\nunit --now failed\n"), &env());
        assert!(dash.fires && dash.command.is_empty());
        assert_eq!(dash.notes, quote.notes);
        let none = dry_run(&spec, &block("all fine"), &env());
        assert!(!none.fires);
        assert_eq!(none.verdict, "No match.");
    }

    #[test]
    fn the_dry_run_builds_a_snippet_like_a_command_and_says_why_it_cannot() {
        let snippet = |name: &str, text: &str| crate::snippets::Snippet {
            name: name.into(),
            text: text.into(),
            ..crate::snippets::Snippet::default()
        };
        let with = |list| DryEnv {
            snippets: crate::snippets::Snippets { list },
            ..env()
        };
        let spec = |name: &str| {
            form(|f| {
                f.pattern = r"unit (\S+) failed".into();
                f.regex = true;
                f.action = ActionKind::Suggest;
                f.snippet = name.into();
            })
            .validate(&[], None)
            .unwrap()
        };
        let block = block("unit nginx failed\n");
        // A snippet that fits the rule is shown as the command it gives (any case of its name).
        let good = with(vec![snippet("Restart unit", "systemctl restart {{g1}}")]);
        let dry = dry_run(&spec("restart UNIT"), &block, &good);
        assert!(dry.fires);
        assert_eq!(
            dry.command,
            [
                ("systemctl restart ".to_owned(), false),
                ("'nginx'".to_owned(), true)
            ]
        );
        assert!(dry.notes.is_empty(), "{:?}", dry.notes);
        // Its own placeholder, a line break, a quoted placeholder: no command, and why.
        for (text, why) in [
            (
                "systemctl restart {{service}}",
                "Unknown placeholder {{service}}: use host, user, exit, match or a group of the pattern.",
            ),
            ("df -h\nfree -m", "The command must be one line."),
            (
                "echo \"{{g1}}\"",
                "The placeholder {{g1}} must stand outside quotes: Patina quotes its value itself.",
            ),
        ] {
            let dry = dry_run(
                &spec("Restart unit"),
                &block,
                &with(vec![snippet("Restart unit", text)]),
            );
            assert!(dry.fires && dry.command.is_empty(), "{text}");
            assert_eq!(
                dry.notes,
                ["The command cannot be built from these values.", why],
                "{text}"
            );
        }
        // A snippet that is not there (renamed or deleted).
        let dry = dry_run(&spec("Gone"), &block, &good);
        assert!(dry.command.is_empty());
        assert_eq!(
            dry.notes,
            ["The snippet “Gone” was not found: nothing would be suggested."]
        );
    }

    #[test]
    fn the_dry_run_says_what_automatic_would_do() {
        let run = form(|f| {
            f.pattern = "failed".into();
            f.action = ActionKind::Run;
            f.command = "systemctl restart nginx".into();
            f.automatic = true;
            f.cooldown = "60".into();
        })
        .validate(&[], None)
        .unwrap();
        let notes = |block: &BlockInfo, env: &DryEnv| dry_run(&run, block, env).notes;
        assert_eq!(
            notes(&block("failed"), &env()),
            ["Would run without asking."]
        );
        let mut live = block("failed");
        live.live = true;
        assert_eq!(
            notes(&live, &env()),
            [
                "The pane is a live host: the live warning applies as well.",
                "Would ask before running: The pane is a live host."
            ]
        );
        let mut broadcast = block("failed");
        broadcast.broadcast = true;
        assert_eq!(
            notes(&broadcast, &env()),
            ["Would ask before running: The pane is part of a broadcast."]
        );
        let off = DryEnv {
            automatic: false,
            ..env()
        };
        assert_eq!(
            notes(&block("failed"), &off),
            ["Would ask before running: Automatic is switched off."]
        );
        let asking = Spec {
            automatic: false,
            ..run.clone()
        };
        assert_eq!(
            dry_run(&asking, &block("failed"), &env()).notes,
            ["Would ask before running."]
        );
    }

    #[test]
    fn the_dry_run_checks_the_scope_and_the_kind() {
        let local = form(|f| f.panes = PaneKind::Local)
            .validate(&[], None)
            .unwrap();
        let dry = dry_run(&local, &block("No space left"), &env());
        assert_eq!(dry.verdict, "The rule does not apply to this pane.");
        let connection = form(|f| {
            f.trigger = TriggerKind::Connection;
            f.pattern.clear();
        })
        .validate(&[], None)
        .unwrap();
        assert!(!dry_run(&connection, &block(""), &env()).fires);
        let mut gone = block("");
        gone.output = None;
        let plain = form(|_| {}).validate(&[], None).unwrap();
        assert_eq!(
            dry_run(&plain, &gone, &env()).verdict,
            "No match: the output of this block can no longer be read."
        );
        let dry = dry_run(&plain, &block("No space left on device"), &env());
        assert_eq!(
            dry.would.as_deref(),
            Some("Would: show the notice “Check the disk”")
        );
        assert!(block("x")
            .label()
            .starts_with("“systemctl status nginx” · exit 3 · web-1"));
    }

    #[test]
    fn the_dry_run_says_a_plugin_rule_is_skipped_under_the_policy() {
        let mut spec = form(|_| {}).validate(&[], None).unwrap();
        spec.origin = Origin::Plugin("disk".into());
        let output = block("No space left on device");
        assert!(dry_run(&spec, &output, &env()).fires);
        let forbidden = DryEnv {
            plugin_rules_forbidden: true,
            ..env()
        };
        let dry = dry_run(&spec, &output, &forbidden);
        assert!(!dry.fires);
        assert_eq!(
            dry.verdict,
            "The system policy does not allow rules from plugins: this rule does not run."
        );
        // The user's own rules are not affected.
        assert!(
            dry_run(
                &form(|_| {}).validate(&[], None).unwrap(),
                &output,
                &forbidden
            )
            .fires
        );
    }

    #[test]
    fn a_block_prefills_the_form() {
        let none = |_: &str| false;
        // A selected line becomes the pattern.
        let (f, focus) = Form::from_block(&block(""), Some("  unit nginx failed "), none);
        assert_eq!(focus, NAME_FIELD);
        assert_eq!(f.trigger, TriggerKind::Output);
        assert_eq!(f.pattern, "unit nginx failed");
        assert_eq!(f.command_match, "systemctl*");
        assert_eq!((f.panes, f.hosts.as_str()), (PaneKind::Ssh, "web-1"));
        assert_eq!(f.name, "Output of “systemctl”");
        assert_eq!(f.message, f.name);
        assert!(f.validate(&[], None).is_ok());
        // A failed command without a selection: its end with exit code != 0.
        let (f, focus) = Form::from_block(&block(""), Some("two\nlines"), none);
        assert_eq!(focus, NAME_FIELD);
        assert_eq!(
            (f.trigger, f.exit.as_str()),
            (TriggerKind::CommandEnd, "!=0")
        );
        assert_eq!(f.name, "When “systemctl” fails");
        assert!(f.validate(&[], None).is_ok());
        // A command that went well: an output rule whose pattern the user types.
        let mut fine = block("");
        fine.exit = Some(0);
        fine.facts = Facts {
            group: Some("Prod".into()),
            ..Facts::default()
        };
        fine.command = "make\u{202E}  all".into();
        let taken = |name: &str| name == "Output of “make”";
        let (f, focus) = Form::from_block(&fine, None, taken);
        assert_eq!(focus, PATTERN_FIELD);
        assert_eq!(f.trigger, TriggerKind::Output);
        assert_eq!(f.pattern, "");
        assert_eq!(f.panes, PaneKind::Local);
        assert_eq!(f.groups, "Prod");
        assert_eq!(f.name, "Output of “make” 2");
        assert_eq!(
            f.validate(&[], None),
            Err(check::Problem::PatternMissing.message())
        );
        // No command at all.
        let mut empty = fine.clone();
        empty.command.clear();
        let (f, _) = Form::from_block(&empty, None, none);
        assert_eq!(f.name, "New rule");
        assert_eq!(f.command_match, "");
    }
}
