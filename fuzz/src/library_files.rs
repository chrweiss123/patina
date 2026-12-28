// SPDX-License-Identifier: GPL-3.0-or-later
//! Team libraries: what a library repository holds is written by other people, and the merge
//! decides what happens to the user's own items.

use std::collections::BTreeMap;

use crate::library::items;
use crate::library::layout::{self, Kind};
use crate::library::manifest::{self, Read};
use crate::library::merge::{self, Change, Choice, Tree};

/// `patina-library.toml`, an item file and item paths (first byte: the kind of the item file;
/// the rest is the manifest, the item and one path per line): a manifest that reads writes
/// back to the same; an item's canonical text is canonical again; a path of the layout keeps
/// its kind, a plugin key reads back from its file name.
pub fn library_manifest(data: &[u8]) {
    let Some((&first, rest)) = data.split_first() else {
        return;
    };
    let text = String::from_utf8_lossy(rest);
    if let Read::Ok(read) = manifest::parse(&text) {
        assert!(read.format >= 1 && read.format <= manifest::FORMAT);
        assert!(!read.name.contains(['\n', '\r']));
        assert_eq!(manifest::parse(&manifest::serialize(&read)), Read::Ok(read));
    }
    let kind = Kind::ALL[usize::from(first) % Kind::ALL.len()];
    if let Some(canonical) = items::canonical(kind, rest) {
        assert!(canonical.len() <= layout::MAX_ITEM_BYTES);
        assert_eq!(
            items::canonical(kind, canonical.as_bytes()),
            Some(canonical)
        );
    }
    for line in text.lines().take(64) {
        if let Some(kind) = layout::kind_of(line) {
            // Every part is a plain name: never empty, `.` or `..`, no other separator.
            assert!(line
                .split('/')
                .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains('\\')));
            if kind == Kind::PluginData {
                let key = layout::key_of(line).expect("a key");
                let plugin = layout::plugin_of(line).expect("a plugin");
                let again = layout::free_path(kind, &key, Some(plugin), |_| false);
                assert_eq!(again.as_deref(), Some(line));
            }
        }
        let _ = layout::check_url(line);
        let _ = layout::check_branch(line);
        let slug = layout::slug(line);
        let path = format!("snippets/{slug}.toml");
        assert_eq!(layout::kind_of(&path), Some(Kind::Snippet), "{path}");
    }
}

/// The three-way merge of a library (four paths; per path one byte each for base, mine and
/// theirs: a version 1..=3 or none; then one byte per conflict for the choice): one-sided
/// changes merge, both-sided ones wait for a choice, and with the choices no version that
/// differs from the base is ever lost unless the user chose the other one.
pub fn library_conflict(data: &[u8]) {
    const PATHS: [&str; 4] = [
        "snippets/a.toml",
        "rules/b.toml",
        "hosts/c.toml",
        "runbooks/d.md",
    ];
    let mut bytes = data.iter().copied();
    let mut next = || bytes.next().unwrap_or(0);
    let mut trees = [Tree::new(), Tree::new(), Tree::new()];
    for path in PATHS {
        for tree in trees.iter_mut() {
            let version = next() % 4;
            if version > 0 {
                tree.insert(path.to_owned(), format!("v{version}"));
            }
        }
    }
    let [base, mine, theirs] = trees;
    let plan = merge::plan(&base, &mine, &theirs);
    let mut choices = BTreeMap::new();
    for conflict in &plan.conflicts {
        assert_ne!(conflict.mine.as_ref(), base.get(&conflict.path));
        assert_ne!(conflict.theirs.as_ref(), base.get(&conflict.path));
        assert_ne!(conflict.mine, conflict.theirs);
        if let Some(choice) = [
            None,
            Some(Choice::Mine),
            Some(Choice::Theirs),
            Some(Choice::Both),
        ][usize::from(next() % 4)]
        {
            choices.insert(conflict.path.clone(), choice);
        }
    }
    for (path, change) in &plan.incoming {
        assert_eq!(mine.get(path), base.get(path));
        assert_eq!(
            merge::change(base.get(path), theirs.get(path)),
            Some(*change)
        );
    }
    let Some(outcome) = merge::resolve(&plan, &choices) else {
        assert!(plan
            .conflicts
            .iter()
            .any(|c| !choices.contains_key(&c.path)));
        return;
    };
    for path in PATHS {
        let (b, m, t) = (base.get(path), mine.get(path), theirs.get(path));
        let got = outcome.tree.get(path);
        let copied: Vec<&String> = outcome
            .copies
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, text)| text)
            .collect();
        match choices.get(path) {
            None => {
                // Not a conflict: whichever side changed wins, nothing is copied.
                assert!(copied.is_empty());
                assert_eq!(got, if m != b { m } else { t });
            }
            Some(Choice::Mine) => assert_eq!(got, m),
            Some(Choice::Theirs) => assert_eq!(got, t),
            Some(Choice::Both) => {
                assert_eq!(got, t);
                assert_eq!(copied, m.into_iter().collect::<Vec<_>>());
            }
        }
        // Nothing lost: a changed version is still there, or the user chose the other one.
        let kept = |text: &String| got == Some(text) || copied.contains(&text);
        if let Some(m) = m.filter(|_| m != b) {
            assert!(kept(m) || choices.get(path) == Some(&Choice::Theirs));
        }
        if let Some(t) = t.filter(|_| t != b) {
            assert!(kept(t) || choices.get(path) == Some(&Choice::Mine));
        }
    }
    // What the next publish sends is exactly where Patina now differs from the library.
    for (path, change) in merge::outgoing(&theirs, &outcome.tree) {
        assert_ne!(outcome.tree.get(&path), theirs.get(&path));
        assert_eq!(change == Change::Removed, outcome.tree.get(&path).is_none());
    }
}

/// `host-info.toml` (host notes and documentation links, written by hand or from a library):
/// what reads writes back to the same entries; every kept entry has a host pattern or list,
/// a clean text and only http(s) links; the Markdown of a text only ever links to http(s).
pub fn host_info(data: &[u8]) {
    use crate::host_info::{self, Block};
    let text = String::from_utf8_lossy(data);
    let parsed = host_info::parse(&text);
    assert!(parsed.entries.len() <= host_info::MAX_ENTRIES);
    for entry in &parsed.entries {
        assert!(!entry.scope.hosts.is_empty() || !entry.scope.host_lists.is_empty());
        assert!(entry.scope.profiles.is_empty() && !entry.scope.local);
        assert!(entry.text.chars().count() <= host_info::MAX_TEXT_CHARS);
        assert!(!entry
            .text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t'));
        assert!(entry
            .links
            .iter()
            .all(|link| crate::links::validate_link(&link.url).is_ok()));
        for block in host_info::blocks(&entry.text) {
            let spans = match block {
                Block::Heading(spans) | Block::Paragraph(spans) | Block::Item(_, spans) => spans,
                Block::Code(_) => continue,
            };
            for span in spans {
                if let Some(url) = &span.link {
                    assert!(crate::links::validate_link(url).is_ok(), "{url}");
                }
            }
        }
    }
    let again = host_info::parse(&host_info::serialize(&parsed.entries));
    assert_eq!(again.entries, parsed.entries);
    assert_eq!(again.dropped, 0);
}
