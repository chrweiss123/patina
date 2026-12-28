// SPDX-License-Identifier: GPL-3.0-or-later
//! The validation of rules: what makes a rule unusable, and the message the user reads. A rule
//! with a problem is kept as written but switched off ([`check_set`]).

use std::time::Duration;

use crate::cleantext::{is_hidden, same_name};
use crate::config::Value;
use crate::i18n::{fill, tr};
use crate::snippet_scope::{self, ScopeProblem};

use super::engine::{Action, Rule, Scope, Suggestion, Trigger};
use super::pattern::{self, PatternError, MAX_GROUPS};
use super::template;
use super::{
    ActionKind, ConnEvent, MarkTarget, PaneKind, RuleSet, Spec, TriggerKind, MAX_COMMAND_BYTES,
    MAX_COMMAND_MATCH_CHARS, MAX_COOLDOWN_SECS, MAX_MESSAGE_CHARS, MAX_NAME_CHARS,
    MIN_AUTOMATIC_COOLDOWN_SECS,
};

/// Why a rule cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    NameMissing,
    NameTooLong,
    NameHidden,
    NameTaken,
    /// A known key with a value of the wrong kind (the key).
    ValueKind(String),
    /// A known key that is there twice (the key).
    KeyTwice(String),
    /// A key this version does not know (the key).
    UnknownKey(String),
    BadOrigin,
    TriggerUnknown(String),
    PatternMissing,
    PatternTooLong,
    PatternNotHere,
    /// The engine's message, one line.
    RegexInvalid(String),
    RegexTooComplex,
    ExitInvalid,
    ExitNotHere,
    CommandMatchInvalid,
    CommandMatchNotHere,
    EventMissing,
    EventNotHere,
    ChannelInvalid,
    ChannelNotHere,
    Scope(ScopeProblem),
    PanesUnknown(String),
    PanesNotHere,
    ChannelHasNoPane,
    ActionUnknown(String),
    MessageMissing,
    MessageTooLong,
    MessageControl,
    MarkUnknown,
    MarkNoBlock,
    NoPane,
    CommandMissing,
    CommandAndSnippet,
    RunNeedsCommand,
    SnippetInvalid,
    CommandMultiLine,
    CommandControl,
    CommandTooLong,
    UnclosedQuote,
    PlaceholderUnknown(String),
    PlaceholderQuoted(String),
    /// Where bash may evaluate the value as arithmetic (see `template`).
    PlaceholderArithmetic(String),
    /// After `$( )`, backticks or `${ }` inside double quotes.
    PlaceholderNested(String),
    PlaceholderNotHere,
    TooManyPlaceholders,
    GroupNameReserved(String),
    PluginInvalid,
    AutomaticNeedsRun,
    AutomaticPlaceholders,
    AutomaticCooldown,
    CooldownRange,
}

/// The keys of a `[[rule]]` (anything else is unknown).
pub const KEYS: [&str; 22] = [
    "name",
    "enabled",
    "origin",
    "trigger",
    "event",
    "channel",
    "pattern",
    "regex",
    "ignore_case",
    "exit",
    "command_match",
    "hosts",
    "groups",
    "panes",
    "action",
    "message",
    "mark",
    "command",
    "snippet",
    "plugin",
    "automatic",
    "cooldown",
];

impl Problem {
    /// The message for the user (translated).
    pub fn message(&self) -> String {
        let with = |template: &str, key: &str, value: &str| fill(template, &[(key, value)]);
        match self {
            Self::NameMissing => tr("The rule has no name.").to_owned(),
            Self::NameTooLong => tr("The name is too long (at most 60 characters).").to_owned(),
            Self::NameHidden => tr("The name contains control or invisible characters.").to_owned(),
            Self::NameTaken => tr("Another rule has the same name.").to_owned(),
            Self::ValueKind(key) => with(tr("“{key}” has a value of the wrong kind."), "key", &shown(key)),
            Self::KeyTwice(key) => with(tr("“{key}” is set twice."), "key", &shown(key)),
            Self::UnknownKey(key) => with(tr("Unknown setting “{key}”."), "key", &shown(key)),
            Self::BadOrigin => tr("The origin of the rule is not valid.").to_owned(),
            Self::TriggerUnknown(value) => with(
                tr("Unknown trigger “{value}” (output, command_end, connection or channel)."),
                "value",
                &shown(value),
            ),
            Self::PatternMissing => tr("The trigger needs a pattern.").to_owned(),
            Self::PatternTooLong => tr("The pattern is too long (at most 512 characters).").to_owned(),
            Self::PatternNotHere => tr("Only the output and channel triggers have a pattern.").to_owned(),
            Self::RegexInvalid(error) => with(
                tr("The regular expression is not valid: {error}"),
                "error",
                error,
            ),
            Self::RegexTooComplex => tr("The regular expression is too complex.").to_owned(),
            Self::ExitInvalid => tr("The exit code condition is not valid (examples: 0, !=0, 1-5).").to_owned(),
            Self::ExitNotHere => tr("An exit code condition only works with the output and command end triggers.").to_owned(),
            Self::CommandMatchInvalid => tr("The command pattern is too long or contains control characters.").to_owned(),
            Self::CommandMatchNotHere => tr("A command pattern only works with the output and command end triggers.").to_owned(),
            Self::EventMissing => tr("Choose when the rule fires: opened, closed or failed.").to_owned(),
            Self::EventNotHere => tr("Only the connection trigger has an event.").to_owned(),
            Self::ChannelInvalid => tr("Write the channel as plugin.channel.").to_owned(),
            Self::ChannelNotHere => tr("Only the channel trigger has a channel.").to_owned(),
            Self::Scope(problem) => problem.message().to_owned(),
            Self::PanesUnknown(value) => with(
                tr("Unknown pane kind “{value}” (all, local or ssh)."),
                "value",
                &shown(value),
            ),
            Self::PanesNotHere => tr("A connection is always an ssh pane.").to_owned(),
            Self::ChannelHasNoPane => tr("A channel trigger has no pane, so it has no scope.").to_owned(),
            Self::ActionUnknown(value) => with(
                tr("Unknown action “{value}” (notice, mark, host_note, suggest, run or plugin)."),
                "value",
                &shown(value),
            ),
            Self::MessageMissing => tr("The notice needs a text.").to_owned(),
            Self::MessageTooLong => tr("The notice is too long (at most 200 characters).").to_owned(),
            Self::MessageControl => tr("The notice must not contain control characters.").to_owned(),
            Self::MarkUnknown => tr("Mark what? Choose block, pane or tab.").to_owned(),
            Self::MarkNoBlock => tr("Only the output and command end triggers have a block to mark.").to_owned(),
            Self::NoPane => tr("A channel trigger has no pane: use a notice or a plugin.").to_owned(),
            Self::CommandMissing => tr("The action needs a command or a snippet.").to_owned(),
            Self::CommandAndSnippet => tr("Give a command or a snippet, not both.").to_owned(),
            Self::RunNeedsCommand => tr("Run takes a command, not a snippet.").to_owned(),
            Self::SnippetInvalid => tr("The snippet name is not valid.").to_owned(),
            Self::CommandMultiLine => tr("The command must be one line.").to_owned(),
            Self::CommandControl => tr("The command must not contain control characters.").to_owned(),
            Self::CommandTooLong => tr("The command is too long (at most 1024 bytes).").to_owned(),
            Self::UnclosedQuote => tr("The command has a quote that is not closed.").to_owned(),
            Self::PlaceholderUnknown(name) => with(
                tr("Unknown placeholder {{{name}}}: use host, user, exit, match or a group of the pattern."),
                "name",
                &shown(name),
            ),
            Self::PlaceholderQuoted(name) => with(
                tr("The placeholder {{{name}}} must stand outside quotes: Patina quotes its value itself."),
                "name",
                &shown(name),
            ),
            Self::PlaceholderArithmetic(name) => with(
                tr("The placeholder {{{name}}} must not stand in arithmetic, [[ ]], ${ }, a subscript, after case, among the arguments of let, declare, read, unset, trap, eval, alias, source, watch and the like, after sh -c or in the value of PS1, PROMPT_COMMAND and the like: the shell would evaluate its value."),
                "name",
                &shown(name),
            ),
            Self::PlaceholderNested(name) => with(
                tr("The placeholder {{{name}}} must not come after $( ), backticks or ${ } inside double quotes: Patina cannot tell how the shell reads it there."),
                "name",
                &shown(name),
            ),
            Self::PlaceholderNotHere => tr("Placeholders only work in the commands of suggest and run.").to_owned(),
            Self::TooManyPlaceholders => tr("Too many different placeholders (at most 12).").to_owned(),
            Self::GroupNameReserved(name) => with(
                tr("The group name “{name}” is reserved (host, user, exit, match, g1 to g9)."),
                "name",
                &shown(name),
            ),
            Self::PluginInvalid => tr("The plugin name is not valid.").to_owned(),
            Self::AutomaticNeedsRun => tr("Only the run action can run without asking.").to_owned(),
            Self::AutomaticPlaceholders => tr("A command with placeholders never runs without asking.").to_owned(),
            Self::AutomaticCooldown => tr("A rule that runs without asking needs a cooldown of at least 30 seconds.").to_owned(),
            Self::CooldownRange => tr("The cooldown must be between 1 and 86400 seconds.").to_owned(),
        }
    }
}

/// A value from the file for a message: one line, at most 40 characters.
fn shown(text: &str) -> String {
    crate::cleantext::one_line_max(text, 40)
}

/// Whether a key is one of a `[[rule]]`.
pub fn known_key(key: &str) -> bool {
    KEYS.contains(&key)
}

/// Whether `value` is of the kind the known `key` takes (then a second one went to `extra`).
fn right_kind(key: &str, value: &Value) -> bool {
    match key {
        "enabled" | "regex" | "ignore_case" | "automatic" => matches!(value, Value::Bool(_)),
        "hosts" | "groups" => matches!(value, Value::Array(_)),
        "cooldown" => matches!(value, Value::Int(n) if u32::try_from(*n).is_ok()),
        _ => matches!(value, Value::Str(_)),
    }
}

/// `"user"` or `"plugin:<name>"`.
pub fn valid_origin(text: &str) -> bool {
    text == "user"
        || text
            .strip_prefix("plugin:")
            .is_some_and(crate::plugin::valid_name)
}

/// Checks one rule (not whether its name is unique).
pub fn check(spec: &Spec) -> Result<(), Problem> {
    compile(spec).map(drop)
}

/// Checks the rule and builds what the engine runs.
pub fn compile(spec: &Spec) -> Result<Rule, Problem> {
    if let Some((key, value)) = spec.extra.first() {
        return Err(match (key.as_str(), value) {
            ("origin", Value::Str(text)) if !valid_origin(text) => Problem::BadOrigin,
            (key, value) if known_key(key) && right_kind(key, value) => {
                Problem::KeyTwice(key.to_owned())
            }
            (key, _) if known_key(key) => Problem::ValueKind(key.to_owned()),
            (key, _) => Problem::UnknownKey(key.to_owned()),
        });
    }
    check_name(&spec.name)?;
    let trigger = spec
        .trigger_kind()
        .ok_or_else(|| Problem::TriggerUnknown(spec.trigger.clone()))?;
    let matcher = check_trigger(spec, trigger)?;
    let panes = check_scope(spec, trigger)?;
    let action = spec
        .action_kind()
        .ok_or_else(|| Problem::ActionUnknown(spec.action.clone()))?;
    let known = |name: &str| known_placeholder(name, trigger, spec.regex, matcher.as_ref());
    check_action(spec, trigger, action, &known)?;
    if spec.automatic {
        if action != ActionKind::Run {
            return Err(Problem::AutomaticNeedsRun);
        }
        if !crate::snippets::placeholders(&spec.command).is_empty() {
            return Err(Problem::AutomaticPlaceholders);
        }
        if spec.cooldown < MIN_AUTOMATIC_COOLDOWN_SECS {
            return Err(Problem::AutomaticCooldown);
        }
    }
    if !(1..=MAX_COOLDOWN_SECS).contains(&spec.cooldown) {
        return Err(Problem::CooldownRange);
    }
    let exit = pattern::parse_exit(&spec.exit);
    let command = (!spec.command_match.is_empty()).then(|| spec.command_match.clone());
    let trigger = match (trigger, matcher) {
        (TriggerKind::Output, Some(pattern)) => Trigger::Output {
            pattern,
            exit,
            command,
        },
        (TriggerKind::CommandEnd, _) => Trigger::CommandEnd { exit, command },
        (TriggerKind::Connection, _) => Trigger::Connection {
            event: ConnEvent::from_id(&spec.event).ok_or(Problem::EventMissing)?,
        },
        (TriggerKind::Channel, pattern) => Trigger::Channel {
            channel: spec.channel.clone(),
            pattern,
        },
        (TriggerKind::Output, None) => return Err(Problem::PatternMissing),
    };
    let action = match action {
        ActionKind::Notice => Action::Notice {
            message: spec.message.clone(),
        },
        ActionKind::Mark => Action::Mark {
            target: MarkTarget::from_id(&spec.mark).ok_or(Problem::MarkUnknown)?,
        },
        ActionKind::HostNote => Action::HostNote,
        ActionKind::Suggest if spec.command.is_empty() => Action::Suggest {
            command: Suggestion::Snippet(spec.snippet.clone()),
        },
        ActionKind::Suggest => Action::Suggest {
            command: Suggestion::Command(spec.command.clone()),
        },
        ActionKind::Run => Action::Run {
            command: spec.command.clone(),
        },
        ActionKind::Plugin => Action::Plugin {
            name: spec.plugin.clone(),
        },
    };
    Ok(Rule {
        name: spec.name.clone(),
        scope: Scope {
            hosts: spec.hosts.clone(),
            groups: spec.groups.clone(),
            panes,
        },
        trigger,
        action,
        cooldown: Duration::from_secs(u64::from(spec.cooldown)),
        automatic: spec.automatic,
    })
}

fn check_name(name: &str) -> Result<(), Problem> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(Problem::NameMissing);
    }
    if trimmed.chars().count() > MAX_NAME_CHARS {
        return Err(Problem::NameTooLong);
    }
    if name.chars().any(is_hidden) {
        return Err(Problem::NameHidden);
    }
    Ok(())
}

/// The trigger's own fields; the compiled pattern of an output rule (its groups name
/// placeholders).
fn check_trigger(spec: &Spec, trigger: TriggerKind) -> Result<Option<pattern::Matcher>, Problem> {
    let blocks = matches!(trigger, TriggerKind::Output | TriggerKind::CommandEnd);
    let pattern_here = matches!(trigger, TriggerKind::Output | TriggerKind::Channel);
    if !pattern_here && !spec.pattern.is_empty() {
        return Err(Problem::PatternNotHere);
    }
    if !blocks && !spec.exit.is_empty() {
        return Err(Problem::ExitNotHere);
    }
    if !blocks && !spec.command_match.is_empty() {
        return Err(Problem::CommandMatchNotHere);
    }
    if trigger != TriggerKind::Connection && !spec.event.is_empty() {
        return Err(Problem::EventNotHere);
    }
    if trigger != TriggerKind::Channel && !spec.channel.is_empty() {
        return Err(Problem::ChannelNotHere);
    }
    let mut matcher = None;
    if trigger == TriggerKind::Output && spec.pattern.is_empty() {
        return Err(Problem::PatternMissing);
    }
    if pattern_here && !spec.pattern.is_empty() {
        let compiled = pattern::compile(&spec.pattern, spec.regex, spec.ignore_case).map_err(
            |err| match err {
                PatternError::Empty => Problem::PatternMissing,
                PatternError::TooLong => Problem::PatternTooLong,
                PatternError::Invalid(error) => Problem::RegexInvalid(error),
                PatternError::TooComplex => Problem::RegexTooComplex,
            },
        )?;
        if spec.regex {
            if let Some(name) = compiled
                .group_names()
                .into_iter()
                .find(|n| template::reserved(n))
            {
                return Err(Problem::GroupNameReserved(name));
            }
        }
        matcher = Some(compiled);
    }
    if blocks {
        if !spec.exit.is_empty() && pattern::parse_exit(&spec.exit).is_none() {
            return Err(Problem::ExitInvalid);
        }
        let command = &spec.command_match;
        if command.chars().count() > MAX_COMMAND_MATCH_CHARS || command.chars().any(is_hidden) {
            return Err(Problem::CommandMatchInvalid);
        }
    }
    match trigger {
        TriggerKind::Connection if ConnEvent::from_id(&spec.event).is_none() => {
            Err(Problem::EventMissing)
        }
        TriggerKind::Channel if !valid_channel(&spec.channel) => Err(Problem::ChannelInvalid),
        _ => Ok(matcher),
    }
}

/// `<plugin>.<channel>`, both parts valid plugin names.
pub fn valid_channel(channel: &str) -> bool {
    channel.split_once('.').is_some_and(|(plugin, name)| {
        crate::plugin::valid_name(plugin) && crate::plugin::valid_name(name)
    })
}

fn check_scope(spec: &Spec, trigger: TriggerKind) -> Result<PaneKind, Problem> {
    let panes = spec
        .pane_kind()
        .ok_or_else(|| Problem::PanesUnknown(spec.panes.clone()))?;
    if trigger == TriggerKind::Channel {
        return if spec.hosts.is_empty() && spec.groups.is_empty() && panes == PaneKind::All {
            Ok(panes)
        } else {
            Err(Problem::ChannelHasNoPane)
        };
    }
    snippet_scope::check_hosts(&spec.hosts).map_err(Problem::Scope)?;
    snippet_scope::check_names(&spec.groups, crate::hosts::lists::MAX_NAME_CHARS)
        .map_err(Problem::Scope)?;
    if trigger == TriggerKind::Connection && panes == PaneKind::Local {
        return Err(Problem::PanesNotHere);
    }
    Ok(panes)
}

/// Whether `{{name}}` has a value for a rule with this trigger and pattern.
fn known_placeholder(
    name: &str,
    trigger: TriggerKind,
    regex: bool,
    matcher: Option<&pattern::Matcher>,
) -> bool {
    match name {
        "host" | "user" => true,
        "exit" => matches!(trigger, TriggerKind::Output | TriggerKind::CommandEnd),
        "match" => trigger == TriggerKind::Output,
        _ => {
            let Some(matcher) = matcher.filter(|_| regex && trigger == TriggerKind::Output) else {
                return false;
            };
            match template::group_number(name) {
                Some(number) => number <= matcher.group_count().min(MAX_GROUPS),
                None => {
                    crate::snippets::valid_placeholder_name(name)
                        && matcher.group_names().iter().any(|group| group == name)
                }
            }
        }
    }
}

fn check_action(
    spec: &Spec,
    trigger: TriggerKind,
    action: ActionKind,
    known: &dyn Fn(&str) -> bool,
) -> Result<(), Problem> {
    let channel = trigger == TriggerKind::Channel;
    match action {
        ActionKind::Notice => {
            let message = spec.message.trim();
            if message.is_empty() {
                return Err(Problem::MessageMissing);
            }
            if spec.message.chars().count() > MAX_MESSAGE_CHARS {
                return Err(Problem::MessageTooLong);
            }
            if spec.message.chars().any(is_hidden) {
                return Err(Problem::MessageControl);
            }
            if !crate::snippets::placeholders(&spec.message).is_empty() {
                return Err(Problem::PlaceholderNotHere);
            }
        }
        ActionKind::Mark => {
            let target = MarkTarget::from_id(&spec.mark).ok_or(Problem::MarkUnknown)?;
            if channel {
                return Err(Problem::NoPane);
            }
            if target == MarkTarget::Block && trigger == TriggerKind::Connection {
                return Err(Problem::MarkNoBlock);
            }
        }
        ActionKind::HostNote if channel => return Err(Problem::NoPane),
        ActionKind::HostNote => {}
        ActionKind::Suggest => {
            if channel {
                return Err(Problem::NoPane);
            }
            match (spec.command.is_empty(), spec.snippet.is_empty()) {
                (true, true) => return Err(Problem::CommandMissing),
                (false, false) => return Err(Problem::CommandAndSnippet),
                (true, false) => {
                    if crate::snippets::sanitize_name(&spec.snippet).as_deref()
                        != Some(spec.snippet.as_str())
                    {
                        return Err(Problem::SnippetInvalid);
                    }
                }
                (false, true) => template::check(&spec.command, known)?,
            }
        }
        ActionKind::Run => {
            if channel {
                return Err(Problem::NoPane);
            }
            if spec.command.is_empty() || !spec.snippet.is_empty() {
                return Err(Problem::RunNeedsCommand);
            }
            template::check(&spec.command, known)?;
        }
        ActionKind::Plugin => {
            if !crate::plugin::valid_name(&spec.plugin) {
                return Err(Problem::PluginInvalid);
            }
        }
    }
    Ok(())
}

/// Checks every rule, sets `problem` and switches rules with a problem off. Names must be unique
/// (ignoring case): of two, the later one gets [`Problem::NameTaken`].
pub fn check_set(set: &mut RuleSet) {
    let mut names: Vec<String> = Vec::with_capacity(set.list.len());
    for spec in &mut set.list {
        let mut problem = check(spec).err();
        let name = spec.name.trim();
        if !name.is_empty() {
            if problem.is_none() && names.iter().any(|seen| same_name(seen, name)) {
                problem = Some(Problem::NameTaken);
            }
            names.push(name.to_owned());
        }
        if problem.is_some() {
            spec.enabled = false;
        }
        spec.problem = problem;
    }
}

/// Why an allow-list entry cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadAllowEntry;

impl BadAllowEntry {
    pub fn message(self) -> &'static str {
        tr("An allowed command must be one line without placeholders (at most 1024 bytes).")
    }
}

/// One entry of the allow list: not blank, one line, no control characters, at most 1024 bytes,
/// no `{{placeholder}}`.
pub fn check_allow(entry: &str) -> Result<(), BadAllowEntry> {
    let usable = !entry.trim().is_empty()
        && entry.len() <= MAX_COMMAND_BYTES
        && !entry.chars().any(char::is_control)
        && crate::snippets::placeholders(entry).is_empty();
    if usable {
        Ok(())
    } else {
        Err(BadAllowEntry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Origin;

    fn output(pattern: &str) -> Spec {
        Spec {
            name: "Rule".into(),
            pattern: pattern.into(),
            message: "Seen".into(),
            ..Spec::default()
        }
    }

    fn with(change: impl FnOnce(&mut Spec)) -> Spec {
        let mut spec = output("error");
        change(&mut spec);
        spec
    }

    #[test]
    fn a_plain_rule_is_usable() {
        assert_eq!(check(&output("error")), Ok(()));
    }

    #[test]
    fn refused_placeholders_say_where_and_why() {
        let arithmetic = with(|s| {
            s.action = "suggest".into();
            s.message.clear();
            s.command = "echo $(( {{exit}} + 1 ))".into();
        });
        let problem = check(&arithmetic).unwrap_err();
        assert_eq!(problem, Problem::PlaceholderArithmetic("exit".into()));
        assert!(problem
            .message()
            .starts_with("The placeholder {{exit}} must not stand in arithmetic"));
        let nested = with(|s| {
            s.action = "run".into();
            s.message.clear();
            s.command = "echo \"$(date) x\" {{host}}".into();
        });
        let problem = check(&nested).unwrap_err();
        assert_eq!(problem, Problem::PlaceholderNested("host".into()));
        assert!(problem
            .message()
            .starts_with("The placeholder {{host}} must not come after $( )"));
    }

    #[test]
    fn a_suggestion_without_a_command_suggests_its_snippet() {
        let snippet = with(|s| {
            s.action = "suggest".into();
            s.message.clear();
            s.snippet = "Disk usage".into();
        });
        let rule = compile(&snippet).unwrap();
        assert!(matches!(
            rule.action,
            Action::Suggest {
                command: Suggestion::Snippet(ref name)
            } if name == "Disk usage"
        ));
    }

    #[test]
    fn every_problem_is_found() {
        use Problem::*;
        let cases: Vec<(Spec, Problem)> = vec![
            (with(|s| s.name = "  ".into()), NameMissing),
            (with(|s| s.name = "n".repeat(61)), NameTooLong),
            (with(|s| s.name = "a\u{202E}b".into()), NameHidden),
            (
                with(|s| s.extra = vec![("regex".into(), Value::Str(String::from("yes")))]),
                ValueKind("regex".into()),
            ),
            (
                with(|s| s.extra = vec![("colour".into(), Value::Bool(true))]),
                UnknownKey("colour".into()),
            ),
            (
                with(|s| s.extra = vec![("origin".into(), Value::Str(String::from("me")))]),
                BadOrigin,
            ),
            (
                with(|s| s.extra = vec![("regex".into(), Value::Bool(true))]),
                KeyTwice("regex".into()),
            ),
            (
                with(|s| s.trigger = "bell".into()),
                TriggerUnknown("bell".into()),
            ),
            (with(|s| s.pattern.clear()), PatternMissing),
            (with(|s| s.pattern = "p".repeat(513)), PatternTooLong),
            (
                with(|s| {
                    s.trigger = "command_end".into();
                }),
                PatternNotHere,
            ),
            (
                with(|s| {
                    s.regex = true;
                    s.pattern = "(".into();
                }),
                RegexInvalid(String::new()),
            ),
            (
                with(|s| {
                    s.regex = true;
                    s.pattern = "(a{1000}){1000}".into();
                }),
                RegexTooComplex,
            ),
            (with(|s| s.exit = "x".into()), ExitInvalid),
            (
                with(|s| {
                    s.trigger = "channel".into();
                    s.channel = "a.b".into();
                    s.exit = "0".into();
                }),
                ExitNotHere,
            ),
            (
                with(|s| s.command_match = "a\u{7}".into()),
                CommandMatchInvalid,
            ),
            (
                with(|s| {
                    s.trigger = "connection".into();
                    s.pattern.clear();
                    s.event = "opened".into();
                    s.command_match = "ls".into();
                }),
                CommandMatchNotHere,
            ),
            (
                with(|s| {
                    s.trigger = "connection".into();
                    s.pattern.clear();
                }),
                EventMissing,
            ),
            (with(|s| s.event = "opened".into()), EventNotHere),
            (
                with(|s| {
                    s.trigger = "channel".into();
                    s.channel = "A.b".into();
                }),
                ChannelInvalid,
            ),
            (with(|s| s.channel = "a.b".into()), ChannelNotHere),
            (
                with(|s| s.hosts = vec!["web 1".into()]),
                Scope(ScopeProblem::BadPattern),
            ),
            (
                with(|s| s.groups = vec![" padded".into()]),
                Scope(ScopeProblem::BadName),
            ),
            (
                with(|s| s.hosts = (0..33).map(|i| format!("h{i}")).collect()),
                Scope(ScopeProblem::TooMany),
            ),
            (
                with(|s| s.panes = "remote".into()),
                PanesUnknown("remote".into()),
            ),
            (
                with(|s| {
                    s.trigger = "connection".into();
                    s.pattern.clear();
                    s.event = "failed".into();
                    s.panes = "local".into();
                }),
                PanesNotHere,
            ),
            (
                with(|s| {
                    s.trigger = "channel".into();
                    s.channel = "a.b".into();
                    s.panes = "ssh".into();
                }),
                ChannelHasNoPane,
            ),
            (
                with(|s| s.action = "beep".into()),
                ActionUnknown("beep".into()),
            ),
            (with(|s| s.message = " ".into()), MessageMissing),
            (with(|s| s.message = "m".repeat(201)), MessageTooLong),
            (with(|s| s.message = "a\tb".into()), MessageControl),
            (
                with(|s| s.message = "on {{host}}".into()),
                PlaceholderNotHere,
            ),
            (with(|s| s.action = "mark".into()), MarkUnknown),
            (
                with(|s| {
                    s.trigger = "connection".into();
                    s.pattern.clear();
                    s.event = "opened".into();
                    s.action = "mark".into();
                    s.mark = "block".into();
                }),
                MarkNoBlock,
            ),
            (
                with(|s| {
                    s.trigger = "channel".into();
                    s.channel = "a.b".into();
                    s.action = "host_note".into();
                }),
                NoPane,
            ),
            (with(|s| s.action = "suggest".into()), CommandMissing),
            (
                with(|s| {
                    s.action = "suggest".into();
                    s.command = "ls".into();
                    s.snippet = "List".into();
                }),
                CommandAndSnippet,
            ),
            (
                with(|s| {
                    s.action = "run".into();
                    s.snippet = "List".into();
                }),
                RunNeedsCommand,
            ),
            (
                with(|s| {
                    s.action = "suggest".into();
                    s.snippet = " List".into();
                }),
                SnippetInvalid,
            ),
            (
                with(|s| {
                    s.action = "run".into();
                    s.command = "ls\nrm".into();
                }),
                CommandMultiLine,
            ),
            (
                with(|s| {
                    s.action = "run".into();
                    s.command = "ls\u{1b}".into();
                }),
                CommandControl,
            ),
            (
                with(|s| {
                    s.action = "run".into();
                    s.command = "x".repeat(1025);
                }),
                CommandTooLong,
            ),
            (
                with(|s| {
                    s.action = "run".into();
                    s.command = "echo 'x".into();
                }),
                UnclosedQuote,
            ),
            (
                with(|s| {
                    s.action = "run".into();
                    s.command = "ls {{g1}}".into();
                }),
                PlaceholderUnknown("g1".into()),
            ),
            (
                with(|s| {
                    s.action = "run".into();
                    s.command = "ls \"{{host}}\"".into();
                }),
                PlaceholderQuoted("host".into()),
            ),
            (
                with(|s| {
                    s.action = "suggest".into();
                    s.command = (0..13).map(|i| format!("{{{{p{i}}}}} ")).collect();
                }),
                TooManyPlaceholders,
            ),
            (
                with(|s| {
                    s.regex = true;
                    s.pattern = "(?P<host>x)".into();
                }),
                GroupNameReserved("host".into()),
            ),
            (with(|s| s.action = "plugin".into()), PluginInvalid),
            (with(|s| s.automatic = true), AutomaticNeedsRun),
            (
                with(|s| {
                    s.action = "run".into();
                    s.command = "ls {{host}}".into();
                    s.automatic = true;
                    s.cooldown = 60;
                }),
                AutomaticPlaceholders,
            ),
            (
                with(|s| {
                    s.action = "run".into();
                    s.command = "uptime".into();
                    s.automatic = true;
                }),
                AutomaticCooldown,
            ),
            (with(|s| s.cooldown = 0), CooldownRange),
            (with(|s| s.cooldown = 86_401), CooldownRange),
        ];
        for (spec, expected) in cases {
            let found = check(&spec);
            match (&found, &expected) {
                (Err(RegexInvalid(_)), RegexInvalid(_)) => {}
                _ => assert_eq!(found, Err(expected.clone()), "{spec:?}"),
            }
            assert!(!expected.message().is_empty());
        }
    }

    #[test]
    fn placeholders_follow_the_trigger_and_the_pattern() {
        let run = |trigger: &str, regex: bool, pattern: &str, command: &str| {
            check(&Spec {
                name: "R".into(),
                trigger: trigger.into(),
                pattern: pattern.into(),
                regex,
                action: "run".into(),
                command: command.into(),
                ..Spec::default()
            })
        };
        assert_eq!(
            run(
                "output",
                true,
                r"unit (?P<unit>\S+) (\d+)",
                "x {{unit}} {{g1}} {{g2}} {{match}} {{exit}} {{host}} {{user}}"
            ),
            Ok(())
        );
        assert_eq!(
            run("output", true, r"(\d+)", "x {{g2}}"),
            Err(Problem::PlaceholderUnknown("g2".into()))
        );
        assert_eq!(
            run("output", false, "(x)", "x {{g1}}"),
            Err(Problem::PlaceholderUnknown("g1".into()))
        );
        assert_eq!(run("command_end", false, "", "x {{exit}} {{host}}"), Ok(()));
        assert_eq!(
            run("command_end", false, "", "x {{match}}"),
            Err(Problem::PlaceholderUnknown("match".into()))
        );
        assert_eq!(
            run("connection", false, "", "x {{exit}}"),
            Err(Problem::EventMissing)
        );
    }

    #[test]
    fn check_set_switches_off_and_finds_twins() {
        let mut set = RuleSet {
            list: vec![
                output("a"),
                Spec {
                    name: "rule".into(),
                    ..output("b")
                },
                Spec {
                    name: "Other".into(),
                    trigger: "nope".into(),
                    origin: Origin::Plugin("demo".into()),
                    ..output("c")
                },
            ],
            ..RuleSet::default()
        };
        check_set(&mut set);
        assert!(set.list[0].enabled && set.list[0].problem.is_none());
        assert_eq!(set.list[1].problem, Some(Problem::NameTaken));
        assert!(!set.list[1].enabled);
        assert_eq!(
            set.list[2].problem,
            Some(Problem::TriggerUnknown("nope".into()))
        );
        assert!(!set.list[2].enabled);
    }

    #[test]
    fn allow_entries() {
        assert!(check_allow("systemctl status nginx").is_ok());
        for bad in ["", "  ", "a\nb", "ls {{x}}", &"x".repeat(1025)] {
            assert!(check_allow(bad).is_err(), "{bad:?}");
        }
        assert!(!BadAllowEntry.message().is_empty());
    }

    #[test]
    fn channels_are_plugin_and_channel() {
        assert!(valid_channel("alarm-feed.alarms"));
        for bad in ["alarms", ".a", "a.", "a.b.c", "A.b", "a b.c"] {
            assert!(!valid_channel(bad), "{bad}");
        }
    }
}
