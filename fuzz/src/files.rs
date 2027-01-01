// SPDX-License-Identifier: GPL-3.0-or-later
//! The files Patina reads: `config.toml`, `session.json`, `hosts.toml`, `snippets.toml`,
//! `layouts.toml`, custom colour scheme files and the system policy. Like the program, the targets only take UTF-8 text
//! (anything else is refused before parsing). Where Patina also writes the file, what
//! it writes must read back to the same value.

use crate::bars_store;
use crate::config;
use crate::hosts::lists;
use crate::keymap::Keymap;
use crate::layouts;
use crate::modules::store as modules_store;
use crate::plugin::repo;
use crate::plugin::sources::{self, RepoOrigin};
use crate::policy::{self, Policy};
use crate::rights_store;
use crate::schemes::CUSTOM_PREFIX;
use crate::session_state::{self, Snapshot};
use crate::snippet_scope;
use crate::snippets;
use crate::themefile;
use crate::tunnels::{self, Kind};

fn utf8(data: &[u8]) -> Option<&str> {
    std::str::from_utf8(data).ok()
}

/// `config.toml`: parse, write, parse again.
pub fn config_toml(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let settings = config::parse(text).settings;
    let written = config::serialize(&settings);
    let again = config::parse(&written).settings;
    assert_eq!(
        again, settings,
        "the written config does not read back:\n{written}"
    );
    assert_eq!(
        config::serialize(&again),
        written,
        "writing the config is not stable"
    );
    // The `[keys]` table becomes the keymap.
    let _ = Keymap::from_overrides(&settings.keys);
}

/// `session.json`: read and validate as at start-up, restore the pane layouts the way the
/// GUI does, and save again.
/// The run marker `running` (see `src/recovery.rs`): never panics; what reads as a marker
/// is written back to a text that reads the same, and fits the size limit.
pub fn run_marker(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let Some(marker) = crate::recovery::parse_marker(&text) else {
        return;
    };
    let written = crate::recovery::marker_text(&marker);
    assert!(written.len() <= 256, "a marker of {} bytes", written.len());
    assert_eq!(crate::recovery::parse_marker(&written), Some(marker));
}

pub fn session_json(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let Ok(snapshot) = serde_json::from_str::<Snapshot>(text) else {
        return;
    };
    let Some(clean) = session_state::sanitize(snapshot) else {
        return;
    };
    assert!(!clean.tabs.is_empty(), "a usable session without tabs");
    assert!(
        clean.active < clean.tabs.len(),
        "the active tab is out of range"
    );

    if !clean.windows.is_empty() {
        let counts = clean.window_counts();
        // Several windows, a lone dropdown window or one window with its size or maximised
        // state (`session_state::worth_listing`).
        assert!(
            counts.len() > 1
                || clean.windows.iter().any(|window| window.dropdown
                    || window.maximized
                    || (window.width.is_some() && window.height.is_some())),
            "one window is written without windows"
        );
        assert!(counts.iter().all(|&tabs| tabs > 0), "a window without tabs");
        assert_eq!(counts.iter().sum::<usize>(), clean.tabs.len());
        assert!(clean
            .windows
            .iter()
            .all(|window| window.active < window.tabs));
    }

    // Saving and loading again changes nothing.
    let saved = serde_json::to_string(&clean).expect("a snapshot can be written");
    let reread = serde_json::from_str::<Snapshot>(&saved).expect("a written snapshot reads back");
    assert_eq!(
        session_state::sanitize(reread).as_ref(),
        Some(&clean),
        "the saved session reads back differently"
    );

    let _ = session_state::groups(&clean);
    for tab in &clean.tabs {
        // The page is valid (the file is refused otherwise) and restores whole: every pane
        // that starts keeps its place, the focus stays inside.
        let handles = session_state::leaf_handles(&tab.page.root);
        assert_eq!(handles.len(), tab.leaf_count(), "panes lost on read");
        assert!(
            handles.contains(&tab.page.focus.0),
            "focus outside the page"
        );
        let started: std::collections::HashMap<u64, u64> =
            handles.iter().map(|id| (*id, *id + 1_000_000)).collect();
        for pane in tab.panes() {
            let _ = pane.valid_launch();
        }
        let restored =
            session_state::restored_page(&tab.page, &started).expect("a tab with panes restores");
        assert_eq!(restored.root.leaves().len(), handles.len());
        assert!(restored
            .root
            .leaves()
            .iter()
            .any(|leaf| leaf.id == restored.focus));
    }
}

/// `inventory.json` (the hosts, labels, groups, facts and host info): what is kept is within the
/// limits, every kept host is usable, and what is written reads back to the same value.
pub fn inventory_json(data: &[u8]) {
    use crate::inventory_store as store;
    let Some(text) = utf8(data) else {
        return;
    };
    let Ok((stored, _dropped)) = store::parse(text) else {
        return;
    };
    assert!(stored.hosts.len() <= store::MAX_HOSTS);
    assert!(stored.groups.len() <= store::MAX_GROUPS);
    assert!(stored.info.len() <= store::MAX_INFO);
    for host in &stored.hosts {
        assert!(host.to_host().is_some(), "a kept host is usable: {host:?}");
    }
    let Ok(written) = store::serialize(&stored) else {
        return;
    };
    let (again, dropped) = store::parse(&written).expect("what is written reads back");
    assert_eq!(
        dropped, 0,
        "nothing of what was written is left out:\n{written}"
    );
    assert_eq!(again, stored, "the written file reads back:\n{written}");
}

/// `hosts.toml` (the host lists and notes): parse, write, parse again; the notes as Patina
/// keeps them are clean and stay so.
pub fn hosts_toml(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let Ok(parsed) = lists::parse_file(text) else {
        return;
    };
    let written = lists::serialize(&parsed);
    assert_eq!(
        lists::parse_file(&written).as_ref(),
        Ok(&parsed),
        "the written host lists do not read back:\n{written}"
    );
    // What `normalized` accepts can be saved and opened: valid hosts and users, no duplicates,
    // and every login gives a command line that ends in `--`, host.
    for list in parsed.lists.iter().cloned() {
        let Ok(list) = list.normalized() else {
            continue;
        };
        let mut seen = std::collections::HashSet::new();
        for entry in &list.hosts {
            assert!(crate::hosts::validate_host(&entry.host), "{entry:?}");
            assert!(
                entry
                    .user
                    .as_deref()
                    .is_none_or(crate::hosts::validate_user),
                "{entry:?}"
            );
            assert!(
                seen.insert((crate::hosts::host_key(&entry.host), entry.user.clone())),
                "duplicate entry kept: {entry:?}"
            );
            let host = crate::hosts::Host {
                name: entry.host.clone(),
                user: entry.login(&list.user, Some("fuzz")).map(str::to_owned),
                source: crate::hosts::SourceId::List(list.name.clone()),
                connect: crate::hosts::Connect::Ssh,
            };
            let (_, args) = crate::hosts::command(&host, None).expect("a valid entry connects");
            let name = entry
                .host
                .strip_prefix('[')
                .and_then(|inner| inner.strip_suffix(']'))
                .unwrap_or(&entry.host);
            assert_eq!(args[args.len() - 2..], ["--", name], "{args:?}");
        }
        assert!(list.user.name().is_none_or(crate::hosts::validate_user));
    }
    let notes = lists::clean_notes(parsed.notes);
    assert!(notes.len() <= lists::MAX_NOTES);
    for note in &notes {
        assert!(note.text.chars().count() <= lists::MAX_NOTE_CHARS);
        assert!(
            !note.text.chars().any(|c| c.is_control()),
            "{:?}",
            note.text
        );
    }
    assert_eq!(
        lists::clean_notes(notes.clone()),
        notes,
        "cleaning twice changes notes"
    );
    // The details (port, user, tags of typed-in hosts) as Patina keeps them are usable and stay so.
    let details = lists::clean_details(parsed.details);
    assert!(details.len() <= lists::MAX_NOTES);
    for entry in &details {
        assert!(crate::hosts::validate_host(&entry.host), "{entry:?}");
        assert!(
            entry.port.is_none() || entry.port_number().is_some(),
            "{entry:?}"
        );
        assert!(entry.tags.len() <= lists::MAX_TAGS, "{entry:?}");
        assert!(!entry.is_empty(), "{entry:?}");
    }
    assert_eq!(
        lists::clean_details(details.clone()),
        details,
        "cleaning twice changes details"
    );
}

/// `snippets.toml`: parse, write, parse again; match the scopes against a few panes.
pub fn snippets_toml(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let parsed = snippets::parse(text);
    let _ = parsed.notices();
    let _ = parsed.log_line();
    // A local pane, a host pane with the built-in profile, a tab of a group.
    let mut web = snippet_scope::Target {
        profile: Some("Default".to_owned()),
        ..Default::default()
    };
    web.add_host("web-01.example.com");
    let targets = [
        snippet_scope::Target::default(),
        web,
        snippet_scope::Target {
            group: Some("Production".to_owned()),
            ..Default::default()
        },
    ];
    for snippet in &parsed.snippets.list {
        let _ = snippets::segments(&snippet.text);
        let _ = snippets::placeholders(&snippet.text);
        let _ = snippets::hint_of(snippet);
        // A scope that was read is one the settings would accept.
        assert_eq!(snippet.scope.check(), Ok(()), "{:?}", snippet.scope);
        let _ = snippet.scope.describe();
        for target in &targets {
            let _ = snippet_scope::matches(&snippet.scope, target, &[]);
        }
    }
    // The data as a pattern and a host name (split at the first line break).
    if let Some((pattern, host)) = text.split_once('\n') {
        let _ = snippet_scope::host_matches(pattern, host);
        let _ = snippet_scope::is_local_name(host, pattern);
    }
    let (written, omitted) = snippets::serialize_capped(&parsed.snippets);
    if omitted == 0 {
        assert_eq!(
            snippets::parse(&written).snippets,
            parsed.snippets,
            "the written snippets do not read back:\n{written}"
        );
    }
}

/// `layouts.toml`: parse, write, parse again; every layout opens as a valid session, unchanged.
pub fn layouts_toml(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let parsed = layouts::parse(text);
    let _ = parsed.notices();
    let _ = parsed.log_line();
    for layout in &parsed.layouts.list {
        let _ = layout.summary();
        let snapshot = layout.to_snapshot();
        assert_eq!(
            session_state::sanitize(snapshot.clone()),
            Some(snapshot),
            "a layout does not open as it was read"
        );
    }
    let (written, omitted) = layouts::serialize_capped(&parsed.layouts);
    if omitted == 0 {
        assert_eq!(
            layouts::parse(&written).layouts,
            parsed.layouts,
            "the written layouts do not read back:\n{written}"
        );
    }
}

/// A custom colour scheme file: input is the file name stem up to the first line break,
/// then the content.
pub fn theme_file(data: &[u8]) {
    let Some(input) = utf8(data) else {
        return;
    };
    let (stem, text) = input.split_once('\n').unwrap_or(("fuzz", input));
    // The folder loader never parses a file whose name fails this.
    if !themefile::stem_ok(stem) {
        return;
    }
    let parsed = themefile::parse(stem, text);
    if let Some(def) = parsed.def {
        assert_eq!(
            def.id,
            format!("{CUSTOM_PREFIX}{}", stem.to_ascii_lowercase())
        );
        assert!(
            !def.name.is_empty() && !def.name.chars().any(char::is_control),
            "unusable scheme name {:?}",
            def.name
        );
    }
}

/// Two signing key fingerprints for the probes (those of the plugin test fixtures).
const KEYS: [&str; 2] = [
    "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90",
    "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0",
];

/// `rights.toml` (the answers kept "Always"): reading never fails and is deterministic; what is
/// kept is a right of the catalogue, a valid subject and a clean resource, at most the limit; a
/// file that cannot be used keeps nothing; what is written reads back unchanged; the engine takes
/// no more than it was given and never panics on it; the notice holds no hidden characters.
pub fn rights_toml(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let catalog = patina_rights::Catalog::builtin();
    let read = rights_store::parse(text, &catalog);
    assert_eq!(
        rights_store::parse(text, &catalog),
        read,
        "not deterministic"
    );
    assert!(read.records.len() <= rights_store::MAX_GRANTS);
    if read.unusable {
        assert!(
            read.records.is_empty(),
            "a file that cannot be used kept records"
        );
    }
    for record in &read.records {
        assert!(
            catalog.get(&record.key.right).is_some(),
            "unknown right kept"
        );
        assert_eq!(record.grant.scope, patina_rights::Scope::Always);
        assert_eq!(
            rights_store::parse_who(&rights_store::who_text(&record.key.who)),
            Some(record.key.who.clone()),
            "a subject that does not read back"
        );
        if let Some(resource) = &record.key.resource {
            assert!(
                !resource.is_empty() && !resource.chars().any(crate::cleantext::is_hidden),
                "a resource with hidden characters: {resource:?}"
            );
        }
    }
    let again = rights_store::parse(&rights_store::serialize(&read.records), &catalog);
    assert_eq!(
        again.records, read.records,
        "what is written does not read back"
    );
    assert!(again.dropped.is_empty() && !again.unusable);
    let mut engine = patina_rights::Engine::new();
    let skipped = engine.restore_grants(read.records.clone());
    assert!(skipped <= read.records.len());
    assert!(engine.persistent_grants().len() <= read.records.len());
    if let Some(notice) = read.dropped.notice() {
        assert!(
            !notice.chars().any(crate::cleantext::is_hidden),
            "{notice:?}"
        );
    }
}

/// `/etc/patina/policy.toml`: parsing is deterministic, the problems are short plain lines, a
/// broken file gives the strictest settings, and a rule only ever takes something away.
pub fn policy_toml(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let parsed = policy::parse(text);
    assert_eq!(policy::parse(text), parsed, "parsing is not deterministic");
    assert!(
        parsed.problems.len() <= policy::MAX_PROBLEMS + 1,
        "too many problems: {}",
        parsed.problems.len()
    );
    for problem in &parsed.problems {
        let line = problem.text();
        assert!(line.chars().count() <= 300, "a long problem: {line}");
        assert!(
            !line.chars().any(crate::cleantext::is_hidden),
            "hidden characters in a problem: {line:?}"
        );
    }
    let strict = Policy::strictest();
    if parsed.broken.is_some() {
        assert_eq!(parsed.policy, strict, "a broken file is not strictest");
    }
    let policy = &parsed.policy;
    let open = Policy::unrestricted();
    // The strictest settings refuse what an administrator is most likely to switch off.
    for right in [
        "plugin.install",
        "plugin.run",
        "rules.auto",
        "updates.check",
        "tunnel.start",
        "input.history.file",
        "evidence.record",
        "session.persist",
        "ssh.share",
        "ssh.state",
        "tmux.connect",
        "clipboard.history",
        "ai.chat",
        "vpn.start",
        "remote.relay.connect",
        "share.start",
        "library.use",
    ] {
        assert!(!strict.allows(right, None), "{right}");
        assert!(!strict.may_ever(right), "{right}");
    }
    // A policy never opens what is closed without one, and its answers agree with each other.
    let resources = [None, Some("a.example:443"), Some("127.0.0.1"), Some("*")];
    for entry in patina_rights::Catalog::builtin().entries() {
        let id = entry.right.as_str();
        for resource in resources {
            let allowed = policy.allows(id, resource);
            assert_eq!(
                allowed,
                !matches!(
                    policy.decide(id, resource),
                    patina_rights::Decision::Deny(_)
                )
            );
            if allowed {
                assert!(open.allows(id, resource), "{id}");
                assert!(policy.may_ever(id), "{id} allowed, but never");
            }
        }
        if policy.only_list(id).is_some_and(|list| list.is_empty()) {
            assert!(!policy.may_ever(id), "{id}: an empty list allows nothing");
        }
    }
    assert!(policy.rights().deny.len() <= policy::MAX_RULES);
    for name in ["demo", "x"] {
        for key in [Some(KEYS[0]), Some(KEYS[1]), None] {
            let allowed = policy.plugin_allowed(name, key);
            assert!(!strict.plugin_allowed(name, key));
            assert_eq!(policy.check_plugin(name, key).is_ok(), allowed);
            if !policy.allows("plugin.run", None) {
                assert!(!allowed, "plugins are off, {name} is allowed");
            }
        }
    }
    if let Some(list) = &policy.listed {
        for entry in list {
            assert!(
                entry.name.is_some() || entry.key.is_some(),
                "an empty entry"
            );
            assert!(
                policy.plugin_allowed(entry.name.as_deref().unwrap_or("any"), entry.key.as_deref())
                    == policy.allows("plugin.run", None)
            );
        }
        assert!(list.len() <= policy::MAX_ALLOWED_PLUGINS);
    }
    let hosts = [
        ("a.example", 443),
        ("b.a.example", 443),
        ("a.example", 8443),
    ];
    for (host, port) in hosts {
        assert_eq!(
            policy.network_target_allowed(host, port),
            policy.allows("net.fetch", Some(&format!("{host}:{port}")))
        );
        assert!(!strict.network_target_allowed(host, port) || strict.allows("net.fetch", None));
    }
    // Plugin repositories: every repository the policy sets has a normalized address and a
    // key, is there once and passes the policy's own check.
    assert!(!strict.repos_allowed());
    assert!(!strict.user_repos_allowed());
    if !policy.plugins_allowed() {
        assert!(
            !policy.repos_allowed(),
            "plugins are off, repositories are not"
        );
    }
    assert!(policy.repos.len() <= policy::MAX_POLICY_REPOS);
    for (at, entry) in policy.repos.iter().enumerate() {
        let url = sources::RepoUrl::parse(&entry.url).expect("a valid address");
        assert_eq!(url.as_str(), entry.url);
        assert!(sources::key_ok(&entry.key), "{:?}", entry.key);
        assert!(repo::one_line(&entry.name, repo::MAX_REPO_NAME));
        assert!(!policy.repos[..at]
            .iter()
            .any(|other| other.url == entry.url));
        assert_eq!(
            policy
                .check_repo(RepoOrigin::Policy, &entry.url, &entry.key)
                .is_ok(),
            policy.repos_allowed()
        );
        assert!(strict
            .check_repo(RepoOrigin::Policy, &entry.url, &entry.key)
            .is_err());
    }
    for key in KEYS {
        assert!(strict
            .check_repo(RepoOrigin::User, "https://u.example/", key)
            .is_err());
        if policy.user_repos_allowed() && policy.only_list("plugin.repo.add").is_none() {
            assert!(policy
                .check_repo(RepoOrigin::User, "https://u.example/", key)
                .is_ok());
        }
    }
    // SSH tunnels: the strictest settings allow none; a policy check agrees with its rules.
    assert!(!tunnels::allowed::any(&strict));
    for kind in Kind::ALL {
        for bind in ["127.0.0.1", "::1", "0.0.0.0", "192.0.2.7"] {
            assert!(tunnels::allowed::check(&strict, kind, bind).is_err());
            assert_eq!(
                tunnels::allowed::check(policy, kind, bind).is_ok(),
                tunnels::allowed::kind_allowed(policy, kind)
                    && tunnels::allowed::bind_allowed(policy, bind),
                "{kind:?} on {bind}"
            );
            if !tunnels::allowed::any(policy) {
                assert!(tunnels::allowed::check(policy, kind, bind).is_err());
            }
        }
    }
}

/// `modules.toml` (the modules switched on or off): reading never fails, only valid module ids with
/// a yes/no are kept and at most `MAX_ENTRIES`, a file that cannot be used keeps nothing, and what
/// is written reads back unchanged with nothing dropped.
pub fn modules_toml(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let read = modules_store::parse(text);
    assert_eq!(modules_store::parse(text), read, "not deterministic");
    assert!(read.choices.len() <= modules_store::MAX_ENTRIES);
    if read.unusable {
        assert!(
            read.choices.is_empty(),
            "a file that cannot be used kept choices"
        );
    }
    for id in read.choices.keys() {
        assert!(
            id.len() <= 96 && patina_ids::valid_id(id),
            "invalid module id kept: {id:?}"
        );
    }
    let again = modules_store::parse(&modules_store::serialize(&read.choices));
    assert_eq!(
        again.choices, read.choices,
        "what is written does not read back"
    );
    assert_eq!(
        again.dropped, 0,
        "what is written has entries that are dropped"
    );
    assert!(!again.unusable);
}

/// `bars.toml` (the order of the bar items and the sides of the sidebar views): reading never
/// fails, every item kept has valid ids and stands once, the lists stay within their limits, a file
/// that cannot be used keeps nothing, and what is written reads back unchanged with nothing dropped.
pub fn bars_toml(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let read = bars_store::parse(text);
    assert_eq!(bars_store::parse(text), read, "not deterministic");
    let stored = &read.stored;
    if read.unusable {
        assert!(
            *stored == bars_store::Stored::default(),
            "a file that cannot be used kept something"
        );
    }
    stored.layout.validate().expect("a kept layout is valid");
    assert!(stored.docks.len() <= bars_store::MAX_DOCKS);
    for view in stored.docks.keys() {
        assert!(patina_ids::valid_id(view), "invalid view id kept: {view:?}");
    }
    for width in stored.width.iter().flatten() {
        assert!(
            (bars_store::MIN_WIDTH..=bars_store::MAX_WIDTH).contains(width),
            "a width outside the limits was kept: {width}"
        );
    }
    let again = bars_store::parse(&bars_store::serialize(stored));
    assert_eq!(again.stored, *stored, "what is written does not read back");
    assert_eq!(
        again.dropped, 0,
        "what is written has entries that are dropped"
    );
    assert!(!again.unusable);
}
