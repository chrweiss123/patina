// SPDX-License-Identifier: GPL-3.0-or-later
//! The three-way merge of a library, item by item.
//!
//! Three trees, each a map from an item's path in the repository to its canonical text (see
//! `items.rs`): `base`, the library as it was at the last fetch or publish; `mine`, the same
//! items as they are in Patina now (the user may have changed or removed some); `theirs`, the
//! library as the fetch found it. For every path:
//!
//! - mine and theirs agree: nothing to do;
//! - only theirs changed (mine is still the base): theirs comes in, listed as added, changed
//!   or removed;
//! - only mine changed: mine stays (it is published with the next "Publish");
//! - both changed, differently: a [`Conflict`]. Nothing happens to it until the user chooses
//!   [`Choice::Mine`], [`Choice::Theirs`] or [`Choice::Both`] (the library's version takes the
//!   item's place, the user's own goes on as a local copy).
//!
//! Nothing is ever overwritten silently: a version that differs from the base is either kept
//! or dropped by an explicit choice of the user. The fuzz target `library_conflict` checks
//! exactly that.
//!
//! Plain Rust (the fuzz crate compiles it).

use std::collections::{BTreeMap, BTreeSet};

/// Path → canonical text of the item.
pub type Tree = BTreeMap<String, String>;

/// How an item differs from the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    Added,
    Changed,
    Removed,
}

/// The change from `from` to `to`, if there is one.
pub fn change(from: Option<&String>, to: Option<&String>) -> Option<Change> {
    match (from, to) {
        (None, Some(_)) => Some(Change::Added),
        (Some(_), None) => Some(Change::Removed),
        (Some(a), Some(b)) if a != b => Some(Change::Changed),
        _ => None,
    }
}

/// An item both sides changed, differently. `None`: that side removed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub path: String,
    pub mine: Option<String>,
    pub theirs: Option<String>,
}

/// How the user resolves a conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Keep my version (it is published with the next "Publish").
    Mine,
    /// Take the library's version.
    Theirs,
    /// The library's version takes the item's place, mine stays as a local copy.
    Both,
}

/// What a fetch brings before the user decides.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Items only the library changed: they come in as they are.
    pub incoming: Vec<(String, Change)>,
    /// Items both sides changed.
    pub conflicts: Vec<Conflict>,
    /// The merged items without the conflicts.
    merged: Tree,
}

impl Plan {
    /// Whether the fetch brings nothing at all.
    pub fn is_empty(&self) -> bool {
        self.incoming.is_empty() && self.conflicts.is_empty()
    }
}

/// The result of applying a plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// What every library item is in Patina afterwards (missing: not there).
    pub tree: Tree,
    /// The user's own versions kept as local copies ([`Choice::Both`]), by path.
    pub copies: Vec<(String, String)>,
}

/// Compares the three trees (see the module documentation).
pub fn plan(base: &Tree, mine: &Tree, theirs: &Tree) -> Plan {
    let paths: BTreeSet<&String> = base
        .keys()
        .chain(mine.keys())
        .chain(theirs.keys())
        .collect();
    let mut plan = Plan::default();
    for path in paths {
        let (b, m, t) = (base.get(path), mine.get(path), theirs.get(path));
        let merged = if m == t || t == b {
            m
        } else if m == b {
            if let Some(change) = change(b, t) {
                plan.incoming.push((path.clone(), change));
            }
            t
        } else {
            plan.conflicts.push(Conflict {
                path: path.clone(),
                mine: m.cloned(),
                theirs: t.cloned(),
            });
            continue;
        };
        if let Some(text) = merged {
            plan.merged.insert(path.clone(), text.clone());
        }
    }
    plan
}

/// Applies `plan` with the user's choices; `None` while a conflict has no choice.
pub fn resolve(plan: &Plan, choices: &BTreeMap<String, Choice>) -> Option<Outcome> {
    let mut outcome = Outcome {
        tree: plan.merged.clone(),
        copies: Vec::new(),
    };
    for conflict in &plan.conflicts {
        let (kept, copy) = match choices.get(&conflict.path)? {
            Choice::Mine => (conflict.mine.as_ref(), None),
            Choice::Theirs => (conflict.theirs.as_ref(), None),
            Choice::Both => (conflict.theirs.as_ref(), conflict.mine.as_ref()),
        };
        if let Some(text) = kept {
            outcome.tree.insert(conflict.path.clone(), text.clone());
        }
        if let Some(text) = copy {
            outcome.copies.push((conflict.path.clone(), text.clone()));
        }
    }
    Some(outcome)
}

/// The changes a publish would send: mine compared to the base.
pub fn outgoing(base: &Tree, mine: &Tree) -> Vec<(String, Change)> {
    let paths: BTreeSet<&String> = base.keys().chain(mine.keys()).collect();
    paths
        .into_iter()
        .filter_map(|path| Some((path.clone(), change(base.get(path), mine.get(path))?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(items: &[(&str, &str)]) -> Tree {
        items
            .iter()
            .map(|(path, text)| (path.to_string(), text.to_string()))
            .collect()
    }

    #[test]
    fn one_sided_changes_merge_and_both_sided_ones_wait_for_the_user() {
        let base = tree(&[("a", "1"), ("b", "1"), ("c", "1"), ("d", "1"), ("e", "1")]);
        // a: only theirs changed; b: only mine; c: both, differently; d: both, the same;
        // e: mine removed, theirs changed; f: added by theirs; g: added by mine.
        let mine = tree(&[("a", "1"), ("b", "2"), ("c", "2"), ("d", "2"), ("g", "1")]);
        let theirs = tree(&[
            ("a", "2"),
            ("b", "1"),
            ("c", "3"),
            ("d", "2"),
            ("e", "2"),
            ("f", "1"),
        ]);
        let plan = plan(&base, &mine, &theirs);
        assert_eq!(
            plan.incoming,
            vec![("a".into(), Change::Changed), ("f".into(), Change::Added)]
        );
        assert_eq!(plan.conflicts.len(), 2);
        assert_eq!(plan.conflicts[0].path, "c");
        assert_eq!(plan.conflicts[1].mine, None);
        // Nothing happens before every conflict has a choice.
        assert_eq!(resolve(&plan, &BTreeMap::new()), None);
        let choices = BTreeMap::from([("c".to_string(), Choice::Both), ("e".into(), Choice::Mine)]);
        let outcome = resolve(&plan, &choices).unwrap();
        assert_eq!(
            outcome.tree,
            tree(&[
                ("a", "2"),
                ("b", "2"),
                ("c", "3"),
                ("d", "2"),
                ("f", "1"),
                ("g", "1")
            ])
        );
        assert_eq!(outcome.copies, vec![("c".into(), "2".into())]);
        // After it, mine compared to the new base (theirs) is what the next publish sends.
        assert_eq!(
            outgoing(&theirs, &outcome.tree),
            vec![
                ("b".into(), Change::Changed),
                ("e".into(), Change::Removed),
                ("g".into(), Change::Added)
            ]
        );
    }

    #[test]
    fn a_removal_by_the_library_is_incoming_and_never_touches_an_edit() {
        let base = tree(&[("a", "1"), ("b", "1")]);
        let mine = tree(&[("a", "1"), ("b", "2")]);
        let theirs = tree(&[]);
        let plan = plan(&base, &mine, &theirs);
        assert_eq!(plan.incoming, vec![("a".into(), Change::Removed)]);
        assert_eq!(plan.conflicts[0].theirs, None);
        let both = BTreeMap::from([("b".to_string(), Choice::Both)]);
        let outcome = resolve(&plan, &both).unwrap();
        assert!(outcome.tree.is_empty());
        assert_eq!(outcome.copies, vec![("b".into(), "2".into())]);
        let theirs_choice = BTreeMap::from([("b".to_string(), Choice::Theirs)]);
        assert!(resolve(&plan, &theirs_choice).unwrap().copies.is_empty());
        assert!(plan_is_quiet());
    }

    fn plan_is_quiet() -> bool {
        let same = tree(&[("a", "1")]);
        plan(&same, &same, &same).is_empty()
    }
}
