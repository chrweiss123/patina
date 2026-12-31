// SPDX-License-Identifier: GPL-3.0-or-later
//! The file of the host inventory: `inventory.json` beside the config file.
//!
//! It holds what Patina itself keeps about hosts, never what `~/.ssh/config` says (that is only
//! read): the manual hosts, the tags and groups added by hand to hosts of other sources (by host
//! name), the properties of a group, and the host info entries (notes and documentation links for
//! host patterns and groups).
//!
//! ```json
//! {"version": 1,
//!  "hosts": [{"name": "dns-live-01", "user": "root", "tags": ["dns"], "groups": ["live"],
//!             "meta": {"note": "reboot only on Sundays"}}],
//!  "labels": {"web01": {"tags": ["prod"], "groups": []}},
//!  "groups": {"live": {"user": "root"}},
//!  "info": [{"name": "Web", "hosts": ["web-*"], "level": "warning", "text": "Ask #ops first"}]}
//! ```
//!
//! Trust boundary: the file may be edited by hand or arrive through a backup. It is read with a
//! size cap and strictly: an unknown key, a wrong type or a newer version refuses the whole
//! file (it is then never overwritten); a single entry that breaks a rule (a host name that is
//! no argument for ssh, a bad tag) is left out and counted. Written atomically, mode 600.
//! 3.0 does not read `hosts.toml`, `host-info.toml` or `host-tags.txt` of 2.x.
//!
//! Plain Rust without the GUI (the fuzz target `inventory_store` compiles it).

use patina_ids::valid_id;
use patina_inventory::{
    valid_hostname, valid_label, valid_name, valid_user, Host, Labels, MAX_LABELS,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The file's name beside the config file.
pub const FILE: &str = "inventory.json";
/// The version written and the only one read.
pub const VERSION: u32 = 1;
/// Largest file read or written.
pub const MAX_FILE_BYTES: u64 = 8 << 20;
/// Most manual hosts, groups with properties, labelled host names and info entries.
pub const MAX_HOSTS: usize = 50_000;
pub const MAX_GROUPS: usize = 1000;
pub const MAX_LABELLED: usize = 100_000;
pub const MAX_INFO: usize = 500;
/// Most patterns, groups and links of one info entry.
pub const MAX_ITEMS: usize = 32;
/// Most facts of one host and longest value (bytes).
pub const MAX_FACTS: usize = 16;
pub const MAX_FACT: usize = 512;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A host the user typed in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredHost {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub tags: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub groups: BTreeSet<String>,
    /// Made by a host list, not typed in as a host: it goes with its last group.
    #[serde(default, skip_serializing_if = "is_default")]
    pub listed: bool,
}

impl StoredHost {
    /// The host of the inventory, if it passes `Host::validate`.
    pub fn to_host(&self) -> Option<Host> {
        let mut host = Host::manual(&self.name, self.hostname.as_deref().unwrap_or(&self.name));
        host.user = self.user.clone();
        host.port = self.port;
        host.tags = self.tags.clone();
        host.groups = self.groups.clone();
        host.validate().ok().map(|()| host)
    }
}

/// Tags and groups added by hand to a host that another source provides.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredLabels {
    #[serde(default)]
    pub tags: BTreeSet<String>,
    #[serde(default)]
    pub groups: BTreeSet<String>,
}

/// What a group is besides its name: the login of its members without their own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredGroup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// The local login name of whoever opens the group, instead of `user`.
    #[serde(default, skip_serializing_if = "is_default")]
    pub own_user: bool,
    /// Left out of an export of the settings.
    #[serde(default, skip_serializing_if = "is_default")]
    pub device_only: bool,
}

/// A note or documentation links for the hosts that fit its patterns or groups.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub groups: Vec<String>,
    /// `info` (the default) or `warning`.
    #[serde(default, skip_serializing_if = "is_default")]
    pub level: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub text: String,
    /// `Label https://…` or `https://…`.
    #[serde(default, skip_serializing_if = "is_default")]
    pub links: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stored {
    pub version: u32,
    #[serde(default)]
    pub hosts: Vec<StoredHost>,
    #[serde(default)]
    pub labels: BTreeMap<String, StoredLabels>,
    #[serde(default)]
    pub groups: BTreeMap<String, StoredGroup>,
    /// Facts about a host by its name, whatever its source: `note`, `connect`, `serial`.
    #[serde(default)]
    pub meta: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default)]
    pub info: Vec<StoredInfo>,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            version: VERSION,
            hosts: Vec::new(),
            labels: BTreeMap::new(),
            groups: BTreeMap::new(),
            meta: BTreeMap::new(),
            info: Vec::new(),
        }
    }
}

impl Stored {
    /// The manual labels as the inventory takes them.
    pub fn overlay(&self) -> BTreeMap<String, Labels> {
        self.labels
            .iter()
            .map(|(name, l)| {
                (
                    name.clone(),
                    Labels {
                        tags: l.tags.clone(),
                        groups: l.groups.clone(),
                    },
                )
            })
            .collect()
    }
}

/// A group name: as a tag or group of the inventory.
fn group_name_ok(name: &str) -> bool {
    valid_label(name)
}

fn labels_ok(tags: &BTreeSet<String>, groups: &BTreeSet<String>) -> bool {
    tags.len() <= MAX_LABELS
        && groups.len() <= MAX_LABELS
        && tags.iter().chain(groups).all(|l| valid_label(l))
        && tags.iter().all(|t| *t == t.to_lowercase())
}

/// Reads the file's text. `Err`: the file is refused whole (too large, not JSON of this shape,
/// another version). `Ok`: what was kept, and how many entries were left out.
pub fn parse(text: &str) -> Result<(Stored, usize), String> {
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err("the file is too large".to_owned());
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let raw: Stored = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if raw.version != VERSION {
        return Err(format!("version {} is not understood", raw.version));
    }
    let mut dropped = 0;
    let mut kept = Stored::default();
    let mut keys = HashSet::new();
    for stored in raw.hosts {
        match stored.to_host() {
            Some(host) if kept.hosts.len() < MAX_HOSTS && keys.insert(host.key.0.clone()) => {
                kept.hosts.push(stored)
            }
            _ => dropped += 1,
        }
    }
    for (name, l) in raw.labels {
        if kept.labels.len() < MAX_LABELLED && valid_name(&name) && labels_ok(&l.tags, &l.groups) {
            kept.labels.insert(name, l);
        } else {
            dropped += 1;
        }
    }
    for (name, g) in raw.groups {
        let user_ok = g.user.as_deref().is_none_or(valid_user);
        if kept.groups.len() < MAX_GROUPS && group_name_ok(&name) && user_ok {
            kept.groups.insert(name, g);
        } else {
            dropped += 1;
        }
    }
    for (name, facts) in raw.meta {
        let facts_ok = facts.len() <= MAX_FACTS
            && facts.iter().all(|(k, v)| {
                valid_id(k) && v.len() <= MAX_FACT && !v.chars().any(char::is_control)
            });
        // By host name or address (notes and connection types of an IPv6 host).
        if kept.meta.len() < MAX_LABELLED && valid_hostname(&name) && facts_ok {
            kept.meta.insert(name, facts);
        } else {
            dropped += 1;
        }
    }
    for info in raw.info {
        if kept.info.len() < MAX_INFO && info_shape_ok(&info) {
            kept.info.push(info);
        } else {
            dropped += 1;
        }
    }
    Ok((kept, dropped))
}

/// The shape rules of an info entry; the text and the links are cleaned and checked where the
/// entry becomes a `host_info::Entry`.
fn info_shape_ok(info: &StoredInfo) -> bool {
    !info.name.trim().is_empty()
        && info.name.chars().count() <= 80
        && info.hosts.len() <= MAX_ITEMS
        && info.groups.len() <= MAX_ITEMS
        && info.links.len() <= MAX_ITEMS
        && matches!(info.level.as_str(), "" | "info" | "warning")
}

/// The text of the file for `stored` (pretty, in a fixed order); `parse` reads it back.
pub fn serialize(stored: &Stored) -> Result<String, String> {
    let mut text = serde_json::to_string_pretty(stored).map_err(|e| e.to_string())?;
    text.push('\n');
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err("the inventory is too large to save".to_owned());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str) -> StoredHost {
        StoredHost {
            name: name.to_owned(),
            ..StoredHost::default()
        }
    }

    #[test]
    fn a_file_round_trips() {
        let mut stored = Stored::default();
        let mut h = host("dns-live-01");
        h.user = Some("root".into());
        h.tags.insert("dns".into());
        h.groups.insert("live".into());
        stored.hosts.push(h);
        stored.meta.insert(
            "dns-live-01".into(),
            [("note".to_owned(), "reboot only on Sundays".to_owned())].into(),
        );
        stored.labels.insert(
            "web01".into(),
            StoredLabels {
                tags: ["prod".to_owned()].into(),
                groups: BTreeSet::new(),
            },
        );
        stored.groups.insert(
            "live".into(),
            StoredGroup {
                user: Some("root".into()),
                own_user: false,
                device_only: true,
            },
        );
        stored.info.push(StoredInfo {
            name: "Web".into(),
            hosts: vec!["web-*".into()],
            level: "warning".into(),
            text: "Ask ops".into(),
            ..StoredInfo::default()
        });
        let text = serialize(&stored).unwrap();
        assert_eq!(parse(&text).unwrap(), (stored, 0));
    }

    #[test]
    fn the_file_is_read_strictly() {
        for bad in [
            "",
            "[]",
            "{}",
            r#"{"version": 2}"#,
            r#"{"version": 1, "extra": 1}"#,
            r#"{"version": 1, "hosts": [{"name": "a", "colour": "red"}]}"#,
            r#"{"version": 1, "hosts": "web"}"#,
            r#"{"version": 1, "hosts": [{"name": 5}]}"#,
            r#"{"version": 1, "hosts": [{"name": "a", "port": 70000}]}"#,
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let big = format!(
            r#"{{"version": 1, "info": [], "pad": "{}"}}"#,
            "x".repeat(9 << 20)
        );
        assert!(parse(&big).is_err());
        assert!(parse(r#"{"version": 1}"#).unwrap().0.hosts.is_empty());
    }

    #[test]
    fn entries_that_break_a_rule_are_left_out_and_counted() {
        let text = r#"{"version": 1, "hosts": [
            {"name": "-oProxyCommand=x"}, {"name": "a b"}, {"name": "ok"}, {"name": "OK"},
            {"name": "web", "user": "-l"}, {"name": "web", "port": 0},
            {"name": "w", "tags": ["Upper"]},
            {"name": "good", "hostname": "good.example.org", "port": 2222}],
          "labels": {"web01": {"tags": ["a b"]}, "web02": {"tags": ["fine"]}, "-x": {}},
          "groups": {"live": {"user": "root"}, "bad group": {}, "g2": {"user": "-l"}},
          "meta": {"web": {"note": "ok"}, "w2": {"BAD KEY": "x"}, "w3": {"note": "a\u0007b"}},
          "info": [{"name": ""}, {"name": "x", "level": "fatal"}, {"name": "fine"}]}"#;
        let (stored, dropped) = parse(text).unwrap();
        let names: Vec<&str> = stored.hosts.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["ok", "good"]);
        assert_eq!(stored.labels.keys().collect::<Vec<_>>(), ["web02"]);
        assert_eq!(stored.groups.keys().collect::<Vec<_>>(), ["live"]);
        assert_eq!(stored.meta.keys().collect::<Vec<_>>(), ["web"]);
        assert_eq!(stored.info.len(), 1);
        // 6 hosts + `OK` (same key), 2 labels, 2 groups, 2 facts, 2 info.
        assert_eq!(dropped, 6 + 2 + 2 + 2 + 2);
    }

    #[test]
    fn limits_hold() {
        let mut text = String::from(r#"{"version": 1, "hosts": ["#);
        for i in 0..MAX_HOSTS + 5 {
            if i > 0 {
                text.push(',');
            }
            text.push_str(&format!(r#"{{"name": "h{i}"}}"#));
        }
        text.push_str("]}");
        let (stored, dropped) = parse(&text).unwrap();
        assert_eq!((stored.hosts.len(), dropped), (MAX_HOSTS, 5));
    }

    #[test]
    fn the_fuzz_seeds_read_and_read_back() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/corpus/inventory_json");
        let mut read = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            if let Ok((stored, _)) = parse(&text) {
                let (again, dropped) = parse(&serialize(&stored).unwrap()).unwrap();
                assert_eq!((again, dropped), (stored, 0));
                read += 1;
            }
        }
        assert!(read >= 4, "the good seeds are read");
    }
}
