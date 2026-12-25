// SPDX-License-Identifier: GPL-3.0-or-later
//! The rules: `rules.toml` (read, write, read again: the same rules with the same problems and
//! switches).

use crate::rules;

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
}
