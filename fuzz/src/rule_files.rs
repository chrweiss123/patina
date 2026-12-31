// SPDX-License-Identifier: GPL-3.0-or-later
//! The rules: `rules.toml` (read, write, read again: the same rules with the same problems and
//! switches; the rules run against a block that ended) and the values put into the commands of
//! rules (quoted so that the shell reads each one back as one word).

use std::time::Duration;

use crate::rules;
use crate::rules::engine::{Action, BuildOptions, Engine, Event, Facts, Suggestion};
use crate::rules::template::{self, Part, Values};

/// Inputs up to this size always fit into the file Patina writes (escapes make it larger).
const ROUND_TRIP_BYTES: usize = 64 << 10;

/// `rules.toml`: parse, write, parse again; the export copy never has automatic on.
pub fn rules_toml(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let parsed = rules::file::parse(text);
    let _ = (parsed.notices(), parsed.log_line(), parsed.lossy());
    for spec in &parsed.rules.list {
        // A rule with a problem is off; every problem has a message.
        if let Some(problem) = &spec.problem {
            assert!(!spec.enabled);
            assert!(!problem.message().is_empty());
        }
    }
    let (written, omitted) = rules::file::serialize_capped(&parsed.rules);
    if data.len() <= ROUND_TRIP_BYTES {
        assert_eq!(omitted, 0);
        let again = rules::file::parse(&written);
        assert_eq!(again.rules, parsed.rules);
        assert!(!again.lossy());
    }
    let (portable, _) = rules::file::serialize_portable(&parsed.rules);
    assert!(!rules::file::parse(&portable).rules.automatic.enabled);
    // The active rules against a block that ended, with the input as its output.
    let engine = Engine::build(&parsed.rules, BuildOptions { plugin_rules: true });
    let facts = Facts {
        hosts: vec!["web-01".to_owned()],
        user: Some("ops".to_owned()),
        ..Facts::default()
    };
    let event = Event::CommandEnd {
        command: "make",
        exit: Some(1),
        output: Some(crate::cleantext::cut_bytes(text, 4096)),
    };
    let evaluation = engine.evaluate(Some(&facts), &event, None, Duration::from_millis(50));
    for hit in &evaluation.hits {
        let rule = engine.rule(hit.index).expect("a rule of the engine");
        if let Action::Run { command }
        | Action::Suggest {
            command: Suggestion::Command(command),
        } = &rule.action
        {
            // A checked rule's command takes its values (or the result would be too long).
            match template::render(command, &hit.values) {
                Ok(rendered) => assert!(!rendered.command.chars().any(char::is_control)),
                // Or a value fish would read differently is refused.
                Err(error) => assert!(
                    matches!(
                        error,
                        template::RenderError::TooLong | template::RenderError::Value
                    ),
                    "{error:?}"
                ),
            }
        }
    }
}

/// The values of a rule's command. First line: the command; every further line `name=value`.
pub fn rule_placeholders(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let mut lines = text.split('\n');
    let command = lines.next().unwrap_or_default();
    let mut values = Values::default();
    for line in lines.take(16) {
        if let Some((name, value)) = line.split_once('=') {
            values.0.insert(name.to_owned(), value.to_owned());
        }
    }
    let _ = template::placeholder_contexts(command);
    let _ = template::check(command, &|_| true);
    for value in values.0.values() {
        let (clean, _) = template::clean_value(value);
        assert!(!clean.chars().any(crate::cleantext::is_hidden));
        assert!(clean.chars().count() <= template::MAX_VALUE_CHARS);
        let quoted = template::shell_quote(&clean);
        assert_eq!(
            template::unquote_word(&quoted).as_deref(),
            Some(clean.as_str())
        );
    }
    let checked = template::check(command, &|name| values.0.contains_key(name)).is_ok();
    match template::render(command, &values) {
        Ok(rendered) => {
            assert!(!rendered.command.chars().any(crate::cleantext::is_hidden));
            // The values make the command longer than the template (`MAX_COMMAND_BYTES` bounds
            // that); the render limit is the one of a pane (and of a runbook step).
            assert!(rendered.command.len() <= crate::runbook::MAX_STEP_BYTES);
            let mut joined = String::new();
            for part in &rendered.parts {
                match part {
                    Part::Text(text) => joined += text,
                    Part::Value { name, quoted } => {
                        assert!(quoted.starts_with('\'') && quoted.ends_with('\''));
                        let value = template::unquote_word(quoted).expect("one shell word");
                        assert_eq!(value, template::clean_value(&values.0[name]).0);
                        joined += quoted;
                    }
                }
            }
            assert_eq!(joined, rendered.command);
        }
        // What the check accepts renders (unless the values make it too long, or one holds a
        // backslash or a single quote, or starts with a dash).
        Err(error) => {
            let refused = error == template::RenderError::Value;
            assert!(
                !refused
                    || values
                        .0
                        .values()
                        .any(|value| !template::value_allowed(&template::clean_value(value).0)),
                "{error:?}"
            );
            assert!(
                !checked || error == template::RenderError::TooLong || refused,
                "{error:?}"
            );
        }
    }
}
