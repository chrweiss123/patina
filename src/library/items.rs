// SPDX-License-Identifier: GPL-3.0-or-later
//! The items of a library as Patina holds them, and their canonical text.
//!
//! Every item file of the repository is read with the reader of its kind (the same as for
//! Patina's own files: `snippets.rs`, `hosts/lists.rs`, `rules/file.rs`, `host_info.rs`) and written back with
//! its writer: that text is the canonical text the merge compares (`merge.rs`). A file a
//! colleague wrote by hand therefore compares equal to the same item written by Patina, and an
//! item the user did not touch is never a change.
//!
//! A rule is always canonical with `enabled = false` and without automatic runs: whether a rule
//! is on, and whether it may run without asking, belongs to this computer. A rule from a
//! library therefore arrives switched off, an update never switches it on or off, and switching
//! it on here is no change that a publish would send.
//!
//! Plain Rust (the fuzz crate compiles it).

use super::layout::{Kind, MAX_ITEM_BYTES};
use crate::host_info::{self, Entry};
use crate::hosts::lists::{self, HostList, HostsFile};
use crate::rules::{self, Origin, RuleSet, Spec};
use crate::snippets::{self, Snippet, Snippets};

/// One item of a library.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Snippet(Snippet),
    /// The Markdown text of a runbook.
    Runbook(String),
    HostList(HostList),
    Rule(Box<Spec>),
    /// The text value of a shared plugin store key.
    Data(String),
    HostInfo(Entry),
}

impl Item {
    /// The name of a named item (snippet, host list, rule, host info); `None` for runbooks and plugin
    /// data, which are named by their file and key.
    pub fn name(&self) -> Option<&str> {
        match self {
            Item::Snippet(snippet) => Some(&snippet.name),
            Item::HostList(list) => Some(&list.name),
            Item::Rule(spec) => Some(&spec.name),
            Item::HostInfo(entry) => Some(&entry.name),
            Item::Runbook(_) | Item::Data(_) => None,
        }
    }

    /// The same item under another name (named items only).
    pub fn renamed(mut self, name: &str) -> Item {
        match &mut self {
            Item::Snippet(snippet) => snippet.name = name.to_owned(),
            Item::HostList(list) => list.name = name.to_owned(),
            Item::Rule(spec) => spec.name = name.to_owned(),
            Item::HostInfo(entry) => entry.name = name.to_owned(),
            Item::Runbook(_) | Item::Data(_) => {}
        }
        self
    }
}

/// A rule as a library holds it: off, never automatic, from the user (the origin and the
/// switches belong to the computer it runs on).
pub fn portable_rule(mut spec: Spec) -> Spec {
    spec.enabled = false;
    spec.automatic = false;
    spec.origin = Origin::User;
    spec.problem = None;
    spec
}

/// Reads an item file of `kind`. `None`: not exactly one usable item, too large, not UTF-8.
pub fn parse(kind: Kind, bytes: &[u8]) -> Option<Item> {
    if bytes.len() > MAX_ITEM_BYTES {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    match kind {
        Kind::Snippet => {
            let mut list = snippets::parse(text).snippets.list;
            (list.len() == 1).then(|| Item::Snippet(list.remove(0)))
        }
        Kind::HostList => {
            let mut file = lists::parse_file(text).ok()?;
            if file.lists.len() != 1 {
                return None;
            }
            let mut list = file.lists.remove(0).normalized().ok()?;
            list.device_only = false;
            Some(Item::HostList(list))
        }
        Kind::Rule => {
            let mut list = rules::file::parse(text).rules.list;
            (list.len() == 1).then(|| Item::Rule(Box::new(portable_rule(list.remove(0)))))
        }
        Kind::Runbook => (!text.contains('\0')).then(|| Item::Runbook(text.to_owned())),
        Kind::PluginData => Some(Item::Data(text.to_owned())),
        Kind::HostInfo => {
            let mut parsed = host_info::parse(text);
            (parsed.entries.len() == 1 && parsed.dropped == 0 && parsed.newer.is_none())
                .then(|| Item::HostInfo(parsed.entries.remove(0)))
        }
    }
}

/// The canonical text of an item (see the module documentation).
pub fn render(item: &Item) -> String {
    match item {
        Item::Snippet(snippet) => {
            snippets::serialize_capped(&Snippets {
                list: vec![snippet.clone()],
            })
            .0
        }
        Item::HostList(list) => {
            let mut list = list.clone();
            list.device_only = false;
            lists::serialize(&HostsFile {
                lists: vec![list],
                notes: Vec::new(),
                connections: Vec::new(),
                details: Vec::new(),
            })
        }
        Item::Rule(spec) => {
            rules::file::serialize_portable(&RuleSet {
                automatic: Default::default(),
                list: vec![portable_rule(spec.as_ref().clone())],
            })
            .0
        }
        Item::Runbook(text) | Item::Data(text) => text.clone(),
        Item::HostInfo(entry) => host_info::serialize(std::slice::from_ref(entry)),
    }
}

/// The canonical text of an item file; `None` when it is not a usable item.
pub fn canonical(kind: Kind, bytes: &[u8]) -> Option<String> {
    let item = parse(kind, bytes)?;
    let text = render(&item);
    // A text Patina writes must read back as the same item (else it is not usable here).
    (text.len() <= MAX_ITEM_BYTES && parse(kind, text.as_bytes()).as_ref() == Some(&item))
        .then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_written_files_compare_equal_to_what_patina_writes() {
        let hand = "[[snippet]]\nname   = 'Disk'\ntext = \"df -h\"\n# a comment\n";
        let text = canonical(Kind::Snippet, hand.as_bytes()).unwrap();
        assert!(text.contains("name = \"Disk\""));
        assert_eq!(canonical(Kind::Snippet, text.as_bytes()), Some(text));
        // Two snippets in one file are not one item.
        let two =
            "[[snippet]]\nname = \"a\"\ntext = \"x\"\n[[snippet]]\nname = \"b\"\ntext = \"y\"\n";
        assert_eq!(canonical(Kind::Snippet, two.as_bytes()), None);
        let list = "[[list]]\nname = \"DNS\"\ndevice_only = true\nhosts = [\"dns-1\", \"dns-2\"]\n";
        let text = canonical(Kind::HostList, list.as_bytes()).unwrap();
        assert!(!text.contains("device_only"));
        assert_eq!(
            canonical(
                Kind::HostList,
                b"[[list]]\nname = \"x\"\nhosts = [\"-bad\"]\n"
            ),
            None
        );
        assert_eq!(
            canonical(Kind::Runbook, b"# Restart\n"),
            Some("# Restart\n".into())
        );
        assert_eq!(canonical(Kind::Runbook, &[0xff, 0xfe]), None);
        assert_eq!(
            canonical(Kind::PluginData, &vec![b'a'; MAX_ITEM_BYTES + 1]),
            None
        );
        let info = "[[info]]\nname = 'Web'\nhosts = ['web-*']\ntext = '''\nRead **me**\n'''\n";
        let text = canonical(Kind::HostInfo, info.as_bytes()).unwrap();
        assert!(text.contains("name = \"Web\""), "{text}");
        assert_eq!(canonical(Kind::HostInfo, text.as_bytes()), Some(text));
        // An entry that breaks a rule, or two entries, are no item.
        assert_eq!(canonical(Kind::HostInfo, b"[[info]]\nname = 'x'\n"), None);
        let two = format!("{info}[[info]]\nname = 'b'\nhosts = ['b']\ntext = 't'\n");
        assert_eq!(canonical(Kind::HostInfo, two.as_bytes()), None);
    }

    #[test]
    fn a_rule_is_canonical_switched_off_and_never_automatic() {
        let on = "[[rule]]\nname = \"Disk\"\nenabled = true\nautomatic = true\norigin = \"plugin:x\"\n\
                  trigger = \"output\"\npattern = \"No space left\"\naction = \"notice\"\nmessage = \"Disk full\"\n";
        let Some(Item::Rule(spec)) = parse(Kind::Rule, on.as_bytes()) else {
            panic!("a rule");
        };
        assert!(!spec.enabled && !spec.automatic);
        assert_eq!(spec.origin, Origin::User);
        let text = canonical(Kind::Rule, on.as_bytes()).unwrap();
        // The same rule switched on here renders the same: switching it on is no change.
        let mut local = spec.clone();
        local.enabled = true;
        local.automatic = true;
        assert_eq!(render(&Item::Rule(local)), text);
    }
}
