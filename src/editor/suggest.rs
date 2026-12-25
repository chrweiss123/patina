// SPDX-License-Identifier: GPL-3.0-or-later
//! Suggestions for the input editor: the grey rest of a command after the cursor (from the
//! host's history, then from snippets), the list Ctrl+R opens (both, matched loosely) and
//! ↑/↓ through the history. Pure functions over the texts; the app gives them the history of
//! the pane's host (newest first) and the snippets that fit the pane.

use crate::palette_match::{best_match, fuzzy_match};

/// Most entries the list holds.
pub const MAX_LIST: usize = 50;

/// A snippet the pane may use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetCandidate {
    pub name: String,
    pub text: String,
    /// The text asks for values first (`{{name}}`): never shown grey after the cursor.
    pub placeholders: bool,
}

/// Where a suggestion comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    History,
    Snippet,
}

/// One entry of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub source: Source,
    /// The command (a snippet's text).
    pub text: String,
    /// What the row shows: the command, or the snippet's name.
    pub label: String,
    /// The matched characters of `label` (indices in characters, ascending).
    pub positions: Vec<usize>,
    /// The snippet's name (it is inserted the way snippets are: placeholders ask first).
    pub snippet: Option<String>,
}

/// The rest of a suggestion for `text`: the newest one-line command of `history` that starts
/// with `text` and is longer, else the first one-line snippet without placeholders that does.
/// Nothing for an empty text or one with a line break.
pub fn inline(text: &str, history: &[&str], snippets: &[SnippetCandidate]) -> Option<String> {
    if text.is_empty() || text.contains('\n') {
        return None;
    }
    let fits = |candidate: &str| {
        !candidate.contains('\n') && candidate.len() > text.len() && candidate.starts_with(text)
    };
    history
        .iter()
        .copied()
        .find(|command| fits(command))
        .or_else(|| {
            snippets
                .iter()
                .filter(|snippet| !snippet.placeholders)
                .map(|snippet| snippet.text.as_str())
                .find(|candidate| fits(candidate))
        })
        .map(|found| found[text.len()..].to_owned())
}

/// The list for `query`: with an empty query the history (newest first), then the snippets;
/// else what matches loosely, best first (equal ones in that order). A text both have is
/// listed once, as history. At most [`MAX_LIST`].
pub fn list(query: &str, history: &[&str], snippets: &[SnippetCandidate]) -> Vec<Candidate> {
    let query = query.trim();
    let mut found: Vec<(i32, Candidate)> = Vec::new();
    for command in history {
        if let Some(hit) = fuzzy_match(query, command) {
            found.push((
                hit.score,
                Candidate {
                    source: Source::History,
                    text: (*command).to_owned(),
                    label: (*command).to_owned(),
                    positions: hit.positions,
                    snippet: None,
                },
            ));
        }
    }
    for snippet in snippets {
        if history.contains(&snippet.text.as_str()) {
            continue;
        }
        if let Some(hit) = best_match(query, &snippet.name, &[&snippet.text]) {
            found.push((
                hit.score,
                Candidate {
                    source: Source::Snippet,
                    text: snippet.text.clone(),
                    label: snippet.name.clone(),
                    positions: hit.positions,
                    snippet: Some(snippet.name.clone()),
                },
            ));
        }
    }
    // Stable: equal scores keep the history's order, then the snippets'.
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out: Vec<Candidate> = Vec::new();
    for (_, candidate) in found {
        if out.len() >= MAX_LIST {
            break;
        }
        if out.iter().all(|kept| kept.text != candidate.text) {
            out.push(candidate);
        }
    }
    out
}

/// ↑ (`older`) or ↓ through `history` (newest first) from the entry at `from` (`None`: the
/// draft is shown): the next entry that starts with `draft` (any entry for an empty draft) and
/// differs from what is shown and from the draft. `None` when there is none (↓ past the newest: the draft again).
pub fn browse(
    draft: &str,
    history: &[&str],
    from: Option<usize>,
    older: bool,
) -> Option<(usize, String)> {
    let shown = from
        .and_then(|index| history.get(index).copied())
        .unwrap_or(draft);
    let fits = |index: usize| {
        let command = history[index];
        command.starts_with(draft) && command != shown && command != draft
    };
    let found = if older {
        let start = from.map_or(0, |index| index + 1);
        (start..history.len()).find(|index| fits(*index))
    } else {
        let end = from?.min(history.len());
        (0..end).rev().find(|index| fits(*index))
    };
    found.map(|index| (index, history[index].to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(name: &str, text: &str) -> SnippetCandidate {
        SnippetCandidate {
            name: name.to_owned(),
            text: text.to_owned(),
            placeholders: text.contains("{{"),
        }
    }

    #[test]
    fn the_grey_rest_comes_from_the_newest_command_then_from_snippets() {
        let history = [
            "systemctl status nginx",
            "for f in *; do\n  ls\ndone",
            "systemctl restart nginx",
        ];
        let snippets = [
            snippet("restart", "systemctl restart {{unit}}"),
            snippet("journal", "journalctl -u nginx -f"),
            snippet("loop", "for x in 1 2 3; do echo $x; done"),
        ];
        assert_eq!(
            inline("systemctl", &history, &snippets).as_deref(),
            Some(" status nginx")
        );
        assert_eq!(
            inline("systemctl r", &history, &snippets).as_deref(),
            Some("estart nginx")
        );
        // Multi-line history entries are skipped; a snippet without placeholders is next.
        assert_eq!(
            inline("for ", &history, &snippets).as_deref(),
            Some("x in 1 2 3; do echo $x; done")
        );
        assert_eq!(
            inline("journalctl", &history, &snippets).as_deref(),
            Some(" -u nginx -f")
        );
        // A snippet with placeholders never shows grey.
        assert_eq!(inline("systemctl restart n", &[], &snippets), None);
        assert_eq!(inline("", &history, &snippets), None);
        assert_eq!(inline("systemctl status nginx", &history, &snippets), None);
        assert_eq!(inline("ls\n", &history, &snippets), None);
        // Umlauts: the rest starts on a character boundary.
        assert_eq!(inline("echo ä", &["echo äöü"], &[]).as_deref(), Some("öü"));
    }

    #[test]
    fn the_list_matches_loosely_both_kinds_once() {
        let history = ["git status", "cargo test", "git stash pop"];
        let snippets = [
            snippet("deploy", "ansible-playbook site.yml"),
            snippet("status", "git status"),
        ];
        let all = list("", &history, &snippets);
        let texts: Vec<&str> = all.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "git status",
                "cargo test",
                "git stash pop",
                "ansible-playbook site.yml"
            ],
            "newest history first, then snippets; a text both have once"
        );
        assert_eq!(all[3].source, Source::Snippet);
        assert_eq!(all[3].label, "deploy");
        assert_eq!(all[3].snippet.as_deref(), Some("deploy"));
        assert!(all.iter().all(|c| c.positions.is_empty()));
        let found = list("gst", &history, &snippets);
        let texts: Vec<&str> = found.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            ["git status", "git stash pop", "cargo test"],
            "best first"
        );
        assert_eq!(found[0].positions, [0, 4, 5]);
        let found = list("depl", &history, &snippets);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].positions, [0, 1, 2, 3]);
        // The snippet's text is found too.
        assert_eq!(list("ansible", &history, &snippets).len(), 1);
        assert!(list("zzz", &history, &snippets).is_empty());
        let many: Vec<String> = (0..200).map(|n| format!("echo {n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(list("", &many, &[]).len(), MAX_LIST);
    }

    #[test]
    fn up_and_down_go_through_the_commands_that_start_with_the_draft() {
        let history = ["ls -l", "git status", "ls", "git log"];
        assert_eq!(
            browse("", &history, None, true),
            Some((0, "ls -l".to_owned()))
        );
        assert_eq!(
            browse("", &history, Some(0), true),
            Some((1, "git status".to_owned()))
        );
        assert_eq!(browse("", &history, Some(3), true), None);
        assert_eq!(
            browse("", &history, Some(1), false),
            Some((0, "ls -l".to_owned()))
        );
        assert_eq!(
            browse("", &history, Some(0), false),
            None,
            "back to the draft"
        );
        assert_eq!(browse("", &history, None, false), None);
        // With a draft: only the commands that start with it, not the draft itself.
        assert_eq!(
            browse("git", &history, None, true),
            Some((1, "git status".to_owned()))
        );
        assert_eq!(
            browse("git", &history, Some(1), true),
            Some((3, "git log".to_owned()))
        );
        assert_eq!(
            browse("git", &history, Some(3), false),
            Some((1, "git status".to_owned()))
        );
        assert_eq!(
            browse("ls", &history, None, true),
            Some((0, "ls -l".to_owned()))
        );
        assert_eq!(
            browse("ls", &history, Some(0), true),
            None,
            "the draft is no step"
        );
        assert_eq!(browse("x", &history, None, true), None);
        assert_eq!(browse("", &[], None, true), None);
    }
}
