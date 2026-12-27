// SPDX-License-Identifier: GPL-3.0-or-later
//! Runbooks (`runbook.rs`): the Markdown step parser for files that may come from someone
//! else, and the commands its steps become with values.

use std::collections::BTreeMap;

use crate::runbook::{self, Item};

/// The Markdown of a runbook: the limits hold, every step is one the app may send (bounded,
/// no control or invisible characters but tab and line break), the items point at the steps
/// in order, and a step with values builds a command whose values are quoted.
pub fn runbook_parser(data: &[u8]) {
    if data.len() as u64 > runbook::MAX_FILE_BYTES {
        return;
    }
    let text = String::from_utf8_lossy(data);
    let book = runbook::parse(&text);
    assert!(book.steps.len() <= runbook::MAX_STEPS);
    assert!(book.title.chars().count() <= runbook::MAX_TITLE_CHARS + 1);
    let mut next = 0;
    let mut texts = 0;
    for item in &book.items {
        match item {
            Item::Step(index) => {
                assert_eq!(*index, next, "steps out of order");
                next += 1;
            }
            Item::Heading(level, text) => {
                assert!((1..=6).contains(level));
                assert!(!text.chars().any(crate::cleantext::is_hidden));
                texts += 1;
            }
            Item::Text(text) => {
                assert!(!text.chars().any(crate::cleantext::is_hidden));
                assert!(text.chars().count() <= runbook::MAX_TEXT_CHARS + 1);
                texts += 1;
            }
        }
    }
    assert_eq!(next, book.steps.len(), "every step is shown once");
    assert!(texts <= runbook::MAX_TEXTS);
    let _ = book.problem_lines();
    for step in &book.steps {
        assert!(!step.code.trim().is_empty());
        assert!(step.code.len() <= runbook::MAX_STEP_BYTES);
        assert!(!step
            .code
            .chars()
            .any(|c| c != '\n' && c != '\t' && crate::cleantext::is_hidden(c)));
        assert!(step.variables.len() <= crate::rules::template::MAX_PLACEHOLDERS);
        let values: BTreeMap<String, String> = step
            .variables
            .iter()
            .map(|name| (name.clone(), "a b;c".to_owned()))
            .collect();
        match runbook::command(step, &values) {
            Ok(command) => {
                if step.variables.is_empty() {
                    assert_eq!(command, step.code);
                } else {
                    assert!(command.contains("'a b;c'"), "{command:?}");
                    assert_eq!(command.split('\n').count(), step.code.split('\n').count());
                }
            }
            Err(error) => assert!(!runbook::render_error_text(&error).is_empty()),
        }
    }
}
