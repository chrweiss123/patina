// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the team libraries in the application: two Patinas (two apps with their own
//! folders) share one library, a local bare repository; never the network.

use super::*;
use crate::library::git::tests::{git, no_git, remote};
use crate::snippets::Snippet;
use crate::test_dir::TempDir;

/// An app with its own folders, set up for libraries (git jobs run at once).
fn app(dir: &TempDir, name: &str) -> App {
    let home = dir.path().join(name);
    std::fs::create_dir_all(&home).unwrap();
    let mut app = crate::test_env::app_with_config(&home);
    app.library.dir = Some(home.join("data").join(store::DIR));
    app.library.hosts_file = Some(home.join("patina").join("hosts.toml"));
    app.library.data_dir = Some(home.join("data"));
    app.library.git = Some(git());
    app.library.run_now = true;
    app.open_settings();
    app
}

fn add_library(app: &mut App, remote: &Path) -> String {
    let _ = app.library_request(Request::Add {
        name: "Ops team".into(),
        url: remote.display().to_string(),
        branch: "main".into(),
    });
    let id = app.library.libraries[0].id.clone();
    assert_eq!(app.library.busy, None);
    id
}

fn snippet(name: &str, text: &str) -> Snippet {
    Snippet {
        name: name.into(),
        text: text.into(),
        ..Snippet::default()
    }
}

fn rule(name: &str, message: &str) -> Spec {
    Spec {
        name: name.into(),
        trigger: "output".into(),
        pattern: "No space left".into(),
        action: "notice".into(),
        message: message.into(),
        ..Spec::default()
    }
}

fn status(app: &App, id: &str) -> String {
    app.library
        .status
        .get(id)
        .map(|s| s.0.clone())
        .unwrap_or_default()
}

/// Publishes everything this app changed (all lines of the list included).
fn publish(app: &mut App, id: &str) {
    let _ = app.library_request(Request::Publish(id.into()));
    assert!(app.library.outgoing.is_some(), "{}", status(app, id));
    let _ = app.library_request(Request::ConfirmPublish);
    assert!(
        status(app, id).starts_with("Published"),
        "{}",
        status(app, id)
    );
}

/// The own items the page offers for "Add to this library" with the items of `id` shown.
fn candidates(app: &mut App, id: &str) -> Vec<page::Candidate> {
    app.settings_dialog.as_mut().unwrap().library.expanded = Some(id.into());
    let _ = app.library_request(Request::Expanded);
    app.settings_dialog
        .as_ref()
        .unwrap()
        .library
        .candidates
        .clone()
}

/// Fetches; `true` when a review waits.
fn fetch(app: &mut App, id: &str) -> bool {
    let _ = app.library_request(Request::Fetch(id.into()));
    app.library.review.is_some()
}

fn snippet_text(app: &App, name: &str) -> Option<String> {
    app.settings.snippets.get(name).map(|s| s.text.clone())
}

#[test]
fn library_sync_never_overwrites_silently() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let (mut a, mut b) = (app(&dir, "a"), app(&dir, "b"));
    let id_a = add_library(&mut a, &remote);
    a.settings.snippets.list.push(snippet("Disk", "df -h"));
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::Snippet,
        "Disk".into(),
        None,
    ));
    publish(&mut a, &id_a);

    // B has an own snippet of the same name: the library's never replaces it unasked.
    b.settings.snippets.list.push(snippet("Disk", "du -sh"));
    let id_b = add_library(&mut b, &remote);
    let review = b.library.review.clone().expect("a conflict waits");
    assert_eq!(review.plan.conflicts.len(), 1);
    let _ = b.library_request(Request::Apply);
    assert_eq!(
        snippet_text(&b, "Disk").as_deref(),
        Some("du -sh"),
        "no choice, no change"
    );
    assert!(b.library.review.is_some());
    // Keep both: the library's takes the name, the own one goes on as a copy.
    let path = review.plan.conflicts[0].path.clone();
    let _ = b.library_request(Request::Choose(path.clone(), Choice::Both));
    let _ = b.library_request(Request::Apply);
    assert_eq!(snippet_text(&b, "Disk").as_deref(), Some("df -h"));
    assert_eq!(snippet_text(&b, "Disk copy").as_deref(), Some("du -sh"));
    assert_eq!(
        crate::library::badge(Kind::Snippet, "Disk").as_deref(),
        Some("Library: Ops team")
    );
    assert_eq!(crate::library::badge(Kind::Snippet, "Disk copy"), None);

    // Both edit the same snippet: B's fetch shows a conflict and changes nothing.
    a.settings.snippets.list[0].text = "df -hT".into();
    publish(&mut a, &id_a);
    let at = b
        .settings
        .snippets
        .list
        .iter()
        .position(|s| s.name == "Disk")
        .unwrap();
    b.settings.snippets.list[at].text = "df -i".into();
    assert!(fetch(&mut b, &id_b));
    assert_eq!(snippet_text(&b, "Disk").as_deref(), Some("df -i"));
    // B's publish fetches first and never sends over the library's change.
    let _ = b.library_request(Request::Discard);
    let _ = b.library_request(Request::Publish(id_b.clone()));
    assert!(b.library.outgoing.is_none());
    assert_eq!(
        b.library.review.as_ref().map(|r| r.plan.conflicts.len()),
        Some(1)
    );
    // Keep mine: B's text stays and goes out with B's next publish.
    let _ = b.library_request(Request::Choose(path.clone(), Choice::Mine));
    let _ = b.library_request(Request::Apply);
    assert_eq!(snippet_text(&b, "Disk").as_deref(), Some("df -i"));
    publish(&mut b, &id_b);
    // A changed nothing since: B's text comes in without a conflict.
    assert!(fetch(&mut a, &id_a));
    assert!(a.library.review.as_ref().unwrap().plan.conflicts.is_empty());
    let _ = a.library_request(Request::Apply);
    assert_eq!(snippet_text(&a, "Disk").as_deref(), Some("df -i"));
    // Up to date on both sides now: nothing to fetch, nothing to publish.
    assert!(!fetch(&mut a, &id_a));
    let _ = a.library_request(Request::Publish(id_a.clone()));
    assert_eq!(status(&a, &id_a), "Nothing to publish.");
}

#[test]
fn rules_from_the_library_arrive_disabled() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let (mut a, mut b) = (app(&dir, "a"), app(&dir, "b"));
    let id_a = add_library(&mut a, &remote);
    let mut on = rule("Disk full", "The disk is full");
    on.enabled = true;
    on.automatic = true;
    a.settings.rules.list.push(on);
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::Rule,
        "Disk full".into(),
        None,
    ));
    publish(&mut a, &id_a);
    // The file in the library is off and never automatic.
    let repo = a.library.dir.clone().unwrap().join(&id_a).join(store::REPO);
    let commit = a.library.libraries[0].commit.clone().unwrap();
    let files = git().read(&repo, &commit).unwrap();
    let text = String::from_utf8(files.files["rules/disk-full.toml"].clone()).unwrap();
    assert!(text.contains("enabled = false"), "{text}");
    assert!(!text.contains("automatic = true"), "{text}");
    // A keeps its own switches.
    assert!(a.settings.rules.list[0].enabled && a.settings.rules.list[0].automatic);

    let id_b = add_library(&mut b, &remote);
    let _ = b.library_request(Request::Apply);
    let got = &b.settings.rules.list[0];
    assert_eq!(got.name, "Disk full");
    assert!(!got.enabled && !got.automatic, "arrives switched off");
    // B switches it on: no change to publish, and an update keeps B's switch.
    b.settings.rules.list[0].enabled = true;
    let _ = b.library_request(Request::Publish(id_b.clone()));
    assert_eq!(status(&b, &id_b), "Nothing to publish.");
    a.settings.rules.list[0].message = "Disk full: clean up".into();
    publish(&mut a, &id_a);
    assert!(fetch(&mut b, &id_b));
    let _ = b.library_request(Request::Apply);
    let got = &b.settings.rules.list[0];
    assert_eq!(got.message, "Disk full: clean up");
    assert!(got.enabled, "an update never switches a rule off or on");
    assert!(!got.automatic);
}

#[test]
fn every_kind_travels_and_a_removed_library_leaves_its_items() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let (mut a, mut b) = (app(&dir, "a"), app(&dir, "b"));
    let id_a = add_library(&mut a, &remote);
    // A runbook, a host list and a shared plugin store value.
    let runbooks = a
        .config_file
        .path
        .as_deref()
        .map(crate::runbook::folder_beside)
        .unwrap();
    std::fs::create_dir_all(&runbooks).unwrap();
    std::fs::write(
        runbooks.join("restart.md"),
        "# Restart\n\n```sh\nsystemctl restart x\n```\n",
    )
    .unwrap();
    let hosts_a = a.library.hosts_file.clone().unwrap();
    crate::inventory_lists::add_list(
        &hosts_a,
        lists::HostList {
            name: "DNS".into(),
            hosts: vec!["dns-1".into(), "dns-2".into()],
            ..lists::HostList::default()
        },
    )
    .unwrap();
    crate::inventory_lists::add_list(
        &hosts_a,
        lists::HostList {
            name: "Mine only".into(),
            hosts: vec!["lab-1".into()],
            device_only: true,
            ..lists::HostList::default()
        },
    )
    .unwrap();
    let data_a = a.library.data_dir.clone().unwrap();
    let store = kv::open(&data_a, "alarm-list", kv::MAX_TOTAL);
    let mut txn = kv::Txn::new(store.clone());
    txn.set(b"shared/filters", b"severity >= 3".to_vec())
        .unwrap();
    txn.set(b"private", b"x".to_vec()).unwrap();
    txn.commit();
    store.flush();
    let candidates = candidates(&mut a, &id_a);
    assert_eq!(candidates.len(), 3, "{candidates:?}");
    assert!(candidates.iter().all(|c| c.name != "private"));
    for candidate in candidates {
        let _ = a.library_request(Request::Share(
            id_a.clone(),
            candidate.kind,
            candidate.name,
            candidate.plugin,
        ));
    }
    // A list only for this device never leaves it, not even by a request of its own.
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::HostList,
        "Mine only".into(),
        None,
    ));
    assert_eq!(a.library.libraries[0].items.len(), 3);
    publish(&mut a, &id_a);

    let id_b = add_library(&mut b, &remote);
    let _ = b.library_request(Request::Apply);
    let runbooks_b = b
        .config_file
        .path
        .as_deref()
        .map(crate::runbook::folder_beside)
        .unwrap();
    assert!(std::fs::read_to_string(runbooks_b.join("restart.md"))
        .unwrap()
        .contains("systemctl restart x"));
    let lists_b = crate::inventory_lists::load(b.library.hosts_file.as_ref().unwrap()).unwrap();
    assert_eq!(lists_b[0].name, "DNS");
    let store_b = kv::open(
        b.library.data_dir.as_ref().unwrap(),
        "alarm-list",
        kv::MAX_TOTAL,
    );
    assert_eq!(
        store_b.get(b"shared/filters").unwrap().as_deref(),
        Some("severity >= 3")
    );
    assert_eq!(store_b.get(b"private").unwrap(), None);
    assert!(crate::library::badge(Kind::Runbook, "restart.md").is_some());
    assert!(crate::library::badge(Kind::HostList, "DNS").is_some());

    // "Make a local copy": an own copy no library touches.
    let path = b.library.libraries[0]
        .path_of(Kind::HostList, "DNS")
        .unwrap()
        .to_owned();
    let _ = b.library_request(Request::Copy(id_b.clone(), path));
    let lists_b = crate::inventory_lists::load(b.library.hosts_file.as_ref().unwrap()).unwrap();
    assert!(lists_b.iter().any(|l| l.name == "DNS copy"), "{lists_b:?}");
    assert_eq!(crate::library::badge(Kind::HostList, "DNS copy"), None);

    // A removed library leaves its items as B's own.
    let _ = b.library_request(Request::Remove(id_b.clone()));
    assert!(b.library.libraries.is_empty());
    assert!(crate::library::badge(Kind::HostList, "DNS").is_none());
    assert_eq!(
        crate::inventory_lists::load(b.library.hosts_file.as_ref().unwrap())
            .unwrap()
            .len(),
        2
    );
    assert!(!b.library.dir.clone().unwrap().join(&id_b).exists());
}

#[test]
fn a_library_the_policy_refuses_is_never_fetched() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let mut a = app(&dir, "a");
    let policy =
        crate::policy::parse("[library]\nurls = [\"https://git.corp.example/ops.git\"]\n").policy;
    crate::policy::set_policy_for_test(policy);
    let _ = a.library_request(Request::Add {
        name: "Ops".into(),
        url: remote.display().to_string(),
        branch: "main".into(),
    });
    assert!(a.library.libraries.is_empty());
    a.library_page_refresh();
    let page = &a.settings_dialog.as_ref().unwrap().library;
    assert!(page.error.as_deref().unwrap_or_default().contains("policy"));
    assert_eq!(page.presets, ["https://git.corp.example/ops.git"]);
    // Bad input never reaches git.
    let _ = a.library_request(Request::Add {
        name: "Ops".into(),
        url: "-uhelp".into(),
        branch: "main".into(),
    });
    assert!(a.library.libraries.is_empty());
}

#[test]
fn the_fetch_at_start_only_shows_what_comes_in() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let (empty, full) = (dir.path().join("empty"), dir.path().join("full"));
    std::fs::create_dir_all(&empty).unwrap();
    std::fs::create_dir_all(&full).unwrap();
    let (empty, full) = (remote(&empty), remote(&full));
    let mut a = app(&dir, "a");
    let id_a = add_library(&mut a, &full);
    a.settings.snippets.list.push(snippet("Disk", "df -h"));
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::Snippet,
        "Disk".into(),
        None,
    ));
    publish(&mut a, &id_a);

    let mut b = app(&dir, "b");
    for (id, url, at_start) in [
        ("aa", &empty, true),
        ("bb", &full, true),
        ("cc", &full, false),
    ] {
        b.library.libraries.push(Library {
            version: store::VERSION,
            id: id.into(),
            name: id.into(),
            url: url.display().to_string(),
            branch: "main".into(),
            fetch_at_start: at_start,
            ..Library::default()
        });
    }
    let _ = b.library_start();
    assert_eq!(status(&b, "aa"), "Up to date.");
    let review = b.library.review.as_ref().expect("the second one waits");
    assert_eq!(review.id, "bb");
    assert_eq!(review.plan.incoming.len(), 1);
    // Nothing was applied, and the library without the switch was not fetched.
    assert!(b.settings.snippets.list.is_empty());
    assert!(!b.library.status.contains_key("cc"));
}

/// Sets `key` of `plugin`'s store in `app`'s data folder to `value`.
fn store_set(app: &App, plugin: &str, key: &str, value: &str) {
    let store = kv::open(
        app.library.data_dir.as_ref().unwrap(),
        plugin,
        kv::MAX_TOTAL,
    );
    let mut txn = kv::Txn::new(store.clone());
    txn.set(key.as_bytes(), value.as_bytes().to_vec()).unwrap();
    txn.commit();
    store.flush();
}

fn store_get(app: &App, plugin: &str, key: &str) -> Option<String> {
    let store = kv::open(
        app.library.data_dir.as_ref().unwrap(),
        plugin,
        kv::MAX_TOTAL,
    );
    store.get(key.as_bytes()).unwrap()
}

/// Adds a library named `name` at `remote`; its id.
fn add_named(app: &mut App, name: &str, remote: &Path) -> String {
    let before: Vec<String> = app.library.libraries.iter().map(|l| l.id.clone()).collect();
    let _ = app.library_request(Request::Add {
        name: name.into(),
        url: remote.display().to_string(),
        branch: "main".into(),
    });
    app.library
        .libraries
        .iter()
        .map(|l| l.id.clone())
        .find(|id| !before.contains(id))
        .expect("added")
}

#[test]
fn plugin_data_another_library_holds_is_never_overwritten_unasked() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let (one, two) = (dir.path().join("one"), dir.path().join("two"));
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let (one, two) = (remote(&one), remote(&two));
    // Library one: alarm-list's shared/filters; library two: other's shared/filters.
    let (mut a, mut c, mut b) = (app(&dir, "a"), app(&dir, "c"), app(&dir, "b"));
    let id_a = add_named(&mut a, "One", &one);
    store_set(&a, "alarm-list", "shared/filters", "from one");
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::PluginData,
        "shared/filters".into(),
        Some("alarm-list".into()),
    ));
    publish(&mut a, &id_a);
    let id_c = add_named(&mut c, "Two", &two);
    store_set(&c, "other", "shared/filters", "from two");
    let _ = c.library_request(Request::Share(
        id_c.clone(),
        Kind::PluginData,
        "shared/filters".into(),
        Some("other".into()),
    ));
    publish(&mut c, &id_c);

    // B has an own value of the other plugin under the same key, and takes library one.
    store_set(&b, "other", "shared/filters", "mine");
    let _ = add_named(&mut b, "One", &one);
    let _ = b.library_request(Request::Apply);
    assert_eq!(
        store_get(&b, "alarm-list", "shared/filters").as_deref(),
        Some("from one")
    );
    // Library two's value for the other plugin is a conflict, never a silent overwrite.
    let _ = add_named(&mut b, "Two", &two);
    let _ = b.library_request(Request::Apply);
    assert_eq!(
        store_get(&b, "other", "shared/filters").as_deref(),
        Some("mine")
    );
    let review = b.library.review.as_ref().expect("a conflict waits");
    assert_eq!(review.plan.conflicts.len(), 1);
}

fn runbooks_of(app: &App) -> PathBuf {
    app.config_file
        .path
        .as_deref()
        .map(crate::runbook::folder_beside)
        .unwrap()
}

#[test]
fn a_runbook_here_that_cannot_be_read_is_never_written_over() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let (mut a, mut b) = (app(&dir, "a"), app(&dir, "b"));
    let id_a = add_library(&mut a, &remote);
    std::fs::create_dir_all(runbooks_of(&a)).unwrap();
    std::fs::write(runbooks_of(&a).join("restart.md"), "# Restart\n").unwrap();
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::Runbook,
        "restart.md".into(),
        None,
    ));
    publish(&mut a, &id_a);
    // B's own runbook of that name is larger than an item may be (Patina cannot read it).
    let big = format!("# Mine\n{}", "x".repeat(layout::MAX_ITEM_BYTES));
    std::fs::create_dir_all(runbooks_of(&b)).unwrap();
    std::fs::write(runbooks_of(&b).join("restart.md"), &big).unwrap();
    let _ = add_library(&mut b, &remote);
    let _ = b.library_request(Request::Apply);
    let kept = std::fs::read_to_string(runbooks_of(&b).join("restart.md")).unwrap();
    assert!(kept == big, "B's own runbook was written over");
    assert_eq!(
        std::fs::read_to_string(runbooks_of(&b).join("restart-2.md")).unwrap(),
        "# Restart\n"
    );
}

#[test]
fn an_edit_made_while_the_review_waits_is_never_overwritten() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let (mut a, mut b) = (app(&dir, "a"), app(&dir, "b"));
    let id_a = add_library(&mut a, &remote);
    a.settings.snippets.list.push(snippet("Disk", "df -h"));
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::Snippet,
        "Disk".into(),
        None,
    ));
    publish(&mut a, &id_a);
    let id_b = add_library(&mut b, &remote);
    let _ = b.library_request(Request::Apply);
    a.settings.snippets.list[0].text = "df -hT".into();
    publish(&mut a, &id_a);
    // B's fetch lists the change; before B applies it, B edits the snippet.
    assert!(fetch(&mut b, &id_b));
    assert_eq!(b.library.review.as_ref().unwrap().plan.incoming.len(), 1);
    b.settings.snippets.list[0].text = "df -i".into();
    let _ = b.library_request(Request::Apply);
    assert_eq!(snippet_text(&b, "Disk").as_deref(), Some("df -i"));
    // It is a conflict now, waiting for B's choice.
    let review = b.library.review.as_ref().expect("the review waits");
    assert_eq!(review.plan.conflicts.len(), 1);
    assert!(review.plan.incoming.is_empty());
}

#[test]
fn an_item_that_could_not_be_written_here_comes_again_and_is_never_sent_as_removed() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let (mut a, mut b) = (app(&dir, "a"), app(&dir, "b"));
    let id_a = add_library(&mut a, &remote);
    let value = "v".repeat(250_000);
    for key in ["shared/a", "shared/b", "shared/c", "shared/d", "shared/e"] {
        store_set(&a, "demo", key, &value);
        let _ = a.library_request(Request::Share(
            id_a.clone(),
            Kind::PluginData,
            key.into(),
            Some("demo".into()),
        ));
    }
    publish(&mut a, &id_a);
    // B's plugin stores may hold 1 MiB: the five values do not fit.
    let policy = crate::policy::parse("[plugins]\nstore_mib = 1\n").policy;
    crate::policy::set_policy_for_test(policy);
    let id_b = add_library(&mut b, &remote);
    let _ = b.library_request(Request::Apply);
    assert!(status(&b, &id_b).contains("could not be written"));
    assert_eq!(store_get(&b, "demo", "shared/a"), None);
    // Nothing of it counts as taken: the next fetch brings it again, a publish sends nothing.
    let _ = b.library_request(Request::Publish(id_b.clone()));
    assert!(b.library.outgoing.is_none(), "{}", status(&b, &id_b));
    let review = b.library.review.as_ref().expect("the values come again");
    assert_eq!(review.plan.incoming.len(), 5);
}

#[test]
fn a_new_library_never_takes_over_a_folder_that_could_not_be_read() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let (old, new) = (dir.path().join("old"), dir.path().join("new"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    let (old, new) = (remote(&old), remote(&new));
    let mut c = app(&dir, "c");
    let id_c = add_library(&mut c, &old);
    c.settings.snippets.list.push(snippet("Old", "x"));
    let _ = c.library_request(Request::Share(
        id_c.clone(),
        Kind::Snippet,
        "Old".into(),
        None,
    ));
    publish(&mut c, &id_c);
    // A folder "ops-team" Patina could not read: a clone of the old library, no state file.
    let mut a = app(&dir, "a");
    let root = a.library.dir.clone().unwrap();
    let folder = root.join("ops-team");
    git()
        .init(
            &folder.join(store::REPO),
            &old.display().to_string(),
            "main",
        )
        .unwrap();
    std::fs::write(folder.join(store::FILE), "{ not json").unwrap();
    let id = add_named(&mut a, "Ops team", &new);
    assert_ne!(id, "ops-team");
    // The folder is left alone, and only the URL the user entered is fetched.
    assert_eq!(
        std::fs::read_to_string(folder.join(store::FILE)).unwrap(),
        "{ not json"
    );
    assert!(a.library.review.is_none(), "{}", status(&a, &id));
    assert_eq!(status(&a, &id), "Up to date.");
}

#[test]
fn a_host_list_marked_only_on_this_device_never_leaves_it() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let (mut a, mut b) = (app(&dir, "a"), app(&dir, "b"));
    let id_a = add_library(&mut a, &remote);
    let hosts_a = a.library.hosts_file.clone().unwrap();
    let dns = |hosts: &[&str], device_only: bool| lists::HostList {
        name: "DNS".into(),
        hosts: hosts.iter().map(|h| (*h).into()).collect(),
        device_only,
        ..lists::HostList::default()
    };
    crate::inventory_lists::add_list(&hosts_a, dns(&["dns-1"], false)).unwrap();
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::HostList,
        "DNS".into(),
        None,
    ));
    publish(&mut a, &id_a);
    // A marks the list "Only on this device" and adds a host: nothing of it is published.
    crate::inventory_lists::add_list(&hosts_a, dns(&["dns-1", "secret-1"], true)).unwrap();
    let _ = a.library_request(Request::Publish(id_a.clone()));
    assert_eq!(status(&a, &id_a), "Nothing to publish.");
    // An update from the library never replaces it (nor its mark).
    let id_b = add_library(&mut b, &remote);
    let _ = b.library_request(Request::Apply);
    let hosts_b = b.library.hosts_file.clone().unwrap();
    crate::inventory_lists::add_list(&hosts_b, dns(&["dns-1", "dns-2"], false)).unwrap();
    publish(&mut b, &id_b);
    let _ = fetch(&mut a, &id_a);
    let _ = a.library_request(Request::Apply);
    let lists_a = crate::inventory_lists::load(&hosts_a).unwrap();
    let mine = lists_a.iter().find(|l| l.name == "DNS").unwrap();
    assert!(mine.device_only);
    assert_eq!(mine.hosts.len(), 2);
    assert!(mine.hosts.iter().any(|h| h.host == "secret-1"));
}

#[test]
fn a_library_the_policy_refuses_at_start_does_not_hold_back_the_others() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let mut a = app(&dir, "a");
    let id_a = add_library(&mut a, &remote);
    a.settings.snippets.list.push(snippet("Disk", "df -h"));
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::Snippet,
        "Disk".into(),
        None,
    ));
    publish(&mut a, &id_a);
    let mut b = app(&dir, "b");
    let url = remote.display().to_string();
    let policy = crate::policy::parse(&format!("[library]\nurls = [\"{url}\"]\n")).policy;
    crate::policy::set_policy_for_test(policy);
    for (id, url) in [("aa", "/srv/elsewhere.git"), ("bb", url.as_str())] {
        b.library.libraries.push(Library {
            version: store::VERSION,
            id: id.into(),
            name: id.into(),
            url: url.into(),
            branch: "main".into(),
            fetch_at_start: true,
            ..Library::default()
        });
    }
    let _ = b.library_start();
    assert!(status(&b, "aa").contains("policy"), "{}", status(&b, "aa"));
    let review = b.library.review.as_ref().expect("bb was fetched");
    assert_eq!(review.id, "bb");
}

#[test]
fn the_same_key_of_another_plugin_can_be_shared_as_well() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let mut a = app(&dir, "a");
    let id_a = add_library(&mut a, &remote);
    store_set(&a, "alarm-list", "shared/filters", "x");
    store_set(&a, "other", "shared/filters", "y");
    let share = |a: &mut App, plugin: &str| {
        let _ = a.library_request(Request::Share(
            id_a.clone(),
            Kind::PluginData,
            "shared/filters".into(),
            Some(plugin.into()),
        ));
    };
    share(&mut a, "alarm-list");
    let candidates = candidates(&mut a, &id_a);
    assert!(
        candidates
            .iter()
            .any(|c| c.plugin.as_deref() == Some("other")),
        "{candidates:?}"
    );
    share(&mut a, "other");
    assert_eq!(a.library.libraries[0].items.len(), 2);
}

#[test]
fn a_waiting_review_is_never_replaced_by_the_fetch_of_another_library() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let (one, two) = (dir.path().join("one"), dir.path().join("two"));
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let (one, two) = (remote(&one), remote(&two));
    let mut a = app(&dir, "a");
    let id_a = add_library(&mut a, &one);
    a.settings.snippets.list.push(snippet("Disk", "df -h"));
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::Snippet,
        "Disk".into(),
        None,
    ));
    publish(&mut a, &id_a);
    let mut b = app(&dir, "b");
    let id_one = add_named(&mut b, "One", &one);
    assert_eq!(b.library.review.as_ref().unwrap().id, id_one);
    // Adding (and fetching) a second library leaves the review of the first waiting.
    let id_two = add_named(&mut b, "Two", &two);
    assert_eq!(b.library.review.as_ref().unwrap().id, id_one);
    assert!(
        status(&b, &id_two).contains("One"),
        "{}",
        status(&b, &id_two)
    );
}

#[test]
fn a_library_runbook_grown_too_large_here_is_never_published_as_removed() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let (mut a, mut b) = (app(&dir, "a"), app(&dir, "b"));
    let id_a = add_library(&mut a, &remote);
    std::fs::create_dir_all(runbooks_of(&a)).unwrap();
    std::fs::write(runbooks_of(&a).join("restart.md"), "# Restart\n").unwrap();
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::Runbook,
        "restart.md".into(),
        None,
    ));
    publish(&mut a, &id_a);
    let id_b = add_library(&mut b, &remote);
    let _ = b.library_request(Request::Apply);
    // B's copy grows past what an item may be: Patina cannot read it any more.
    let big = format!("# Restart\n{}", "x".repeat(layout::MAX_ITEM_BYTES));
    std::fs::write(runbooks_of(&b).join("restart.md"), &big).unwrap();
    let _ = b.library_request(Request::Publish(id_b.clone()));
    assert!(b.library.outgoing.is_none(), "{}", status(&b, &id_b));
    assert!(
        status(&b, &id_b).starts_with("Nothing to publish."),
        "{}",
        status(&b, &id_b)
    );
    assert!(status(&b, &id_b).contains("could not be read"));
    // A change from the library never goes over it either.
    std::fs::write(runbooks_of(&a).join("restart.md"), "# Restart now\n").unwrap();
    publish(&mut a, &id_a);
    assert!(fetch(&mut b, &id_b));
    let _ = b.library_request(Request::Apply);
    let kept = std::fs::read_to_string(runbooks_of(&b).join("restart.md")).unwrap();
    assert!(kept == big);
}

#[test]
fn a_removal_while_git_runs_for_the_library_happens_when_it_ends() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let mut a = app(&dir, "a");
    let id = add_library(&mut a, &remote);
    // A fetch (at start, say) runs for it when the user confirms "Remove".
    a.library.busy = Some(id.clone());
    let _ = a.library_request(Request::Remove(id.clone()));
    assert_eq!(a.library.libraries.len(), 1);
    assert!(!status(&a, &id).is_empty(), "the page says why it waits");
    let _ = a.library_message(Msg::Fetched {
        id: id.clone(),
        purpose: Purpose::Fetch,
        result: Arc::new(Err(GitError::Timeout)),
    });
    assert!(a.library.libraries.is_empty());
    assert!(!a.library.dir.clone().unwrap().join(&id).exists());
}

#[test]
fn a_new_item_never_goes_over_a_library_file_patina_could_not_use() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    // A colleague's hand-written file Patina cannot use (two snippets in one file).
    let work = dir.path().join("work");
    let run = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&work)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    };
    let odd = "[[snippet]]\nname = \"a\"\ntext = \"x\"\n[[snippet]]\nname = \"b\"\ntext = \"y\"\n";
    std::fs::create_dir_all(work.join("snippets")).unwrap();
    run(&["init", "-q", "-b", "main"]);
    std::fs::write(work.join("snippets/disk.toml"), odd).unwrap();
    std::fs::write(work.join(layout::MANIFEST), "format = 1\n").unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "odd"]);
    run(&["push", "-q", remote.to_str().unwrap(), "main"]);

    let mut b = app(&dir, "b");
    let id = add_library(&mut b, &remote);
    b.settings.snippets.list.push(snippet("Disk", "df -h"));
    let _ = b.library_request(Request::Share(
        id.clone(),
        Kind::Snippet,
        "Disk".into(),
        None,
    ));
    publish(&mut b, &id);
    let repo = b.library.dir.clone().unwrap().join(&id).join(store::REPO);
    let commit = b.library.libraries[0].commit.clone().unwrap();
    let files = git().read(&repo, &commit).unwrap();
    assert_eq!(
        files.files.get("snippets/disk.toml").map(Vec::as_slice),
        Some(odd.as_bytes())
    );
    assert!(files.files.contains_key("snippets/disk-2.toml"));
}

#[test]
fn the_page_reads_the_own_items_off_the_window_thread() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let mut a = app(&dir, "a");
    let id = add_library(&mut a, &remote);
    std::fs::create_dir_all(runbooks_of(&a)).unwrap();
    std::fs::write(runbooks_of(&a).join("restart.md"), "# Restart\n").unwrap();
    let page = |a: &App| a.settings_dialog.as_ref().unwrap().library.clone();
    // Refreshing the page reads no runbook, host list or plugin store itself.
    a.library.run_now = false;
    a.settings_dialog.as_mut().unwrap().library.expanded = Some(id.clone());
    a.library_page_refresh();
    assert!(page(&a).candidates.is_empty());
    // Showing a library's items starts the job that reads them.
    a.library.run_now = true;
    a.settings_dialog.as_mut().unwrap().library.expanded = None;
    let request = a
        .settings_dialog
        .as_mut()
        .unwrap()
        .library
        .update(page::Msg::Expand(id.clone()))
        .expect("the application reads the own items");
    let _ = a.library_request(request);
    assert!(
        page(&a).candidates.iter().any(|c| c.name == "restart.md"),
        "{:?}",
        page(&a).candidates
    );
}

/// A library "ops" and what its fetch found: the snippet "Disk" (`df -h`).
fn fetched_disk() -> (Library, Fetched, String) {
    let library = Library {
        version: store::VERSION,
        id: "ops".into(),
        name: "Ops".into(),
        ..Library::default()
    };
    let path = layout::free_path(Kind::Snippet, "Disk", None, |_| false).unwrap();
    let text = items::render(&Item::Snippet(snippet("Disk", "df -h")));
    let files = Files {
        files: [(path.clone(), text.into_bytes())].into(),
        skipped: 0,
        paths: [path.clone()].into(),
    };
    let fetched = Fetched {
        commit: Some("c1".into()),
        files,
    };
    (library, fetched, path)
}

#[test]
fn compare_and_apply_work_on_data_alone() {
    let (library, fetched, path) = fetched_disk();
    let tracked = BTreeSet::new();
    let local =
        |snippets: Vec<Snippet>| Local::read(Snippets { list: snippets }, vec![], None, None, None);
    // Nothing here yet: the snippet comes in.
    let review = compare("ops", &library, &tracked, &fetched, &local(vec![])).unwrap();
    assert_eq!(review.plan.incoming.len(), 1);
    assert!(review.needs_manifest);
    let Applied::Done(done) = apply(review, &library, &tracked, local(vec![]), false) else {
        panic!("applied");
    };
    let snippets = done.written.snippets.expect("handed on");
    assert_eq!(snippets.get("Disk").unwrap().text, "df -h");
    assert_eq!(done.items[&path].local, "Disk");
    assert_eq!(done.review.commit.as_deref(), Some("c1"));
    // An own "Disk" of another text is a conflict: nothing applies without a choice, "Keep
    // mine" leaves it as it is.
    let own = || local(vec![snippet("Disk", "df -i")]);
    let mut review = compare("ops", &library, &tracked, &fetched, &own()).unwrap();
    assert_eq!(review.plan.conflicts.len(), 1);
    assert!(matches!(
        apply(review.clone(), &library, &tracked, own(), false),
        Applied::Unresolved
    ));
    review.choices.insert(path.clone(), Choice::Mine);
    let Applied::Done(done) = apply(review, &library, &tracked, own(), false) else {
        panic!("applied");
    };
    assert!(done.written.snippets.is_none());
    // An own edit after the compare: compared again, the user checks once more.
    let review = compare("ops", &library, &tracked, &fetched, &local(vec![])).unwrap();
    let edited = local(vec![snippet("Disk", "df -hT")]);
    let Applied::Changed(again) = apply(review, &library, &tracked, edited, false) else {
        panic!("compared again");
    };
    assert_eq!(again.plan.conflicts.len(), 1);
}

#[test]
fn an_apply_runs_once_off_the_window_thread_and_never_overwrites_newer_items() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let mut a = app(&dir, "a");
    a.library.run_now = false;
    let (library, fetched, _) = fetched_disk();
    a.library.libraries.push(library.clone());
    let tracked = BTreeSet::new();
    let compared = Compared {
        review: compare("ops", &library, &tracked, &fetched, &a.library_local()),
        unreadable: 0,
    };
    // The fetch comes back: the compare runs off the window's thread.
    a.library.busy = Some("ops".into());
    let _ = a.library_message(Msg::Fetched {
        id: "ops".into(),
        purpose: Purpose::Fetch,
        result: Arc::new(Ok(fetched)),
    });
    assert_eq!(a.library.busy.as_deref(), Some("ops"));
    assert!(a.library.review.is_none());
    assert_eq!(status(&a, "ops"), "Comparing…");
    let _ = a.library_message(Msg::Compared {
        id: "ops".into(),
        purpose: Purpose::Fetch,
        result: Arc::new(Ok(compared)),
    });
    assert_eq!(a.library.busy, None);
    let review = a.library.review.clone().expect("the review is shown");
    let _ = a.library_request(Request::Apply);
    // What the job reads at its start.
    let local = a.library_local();
    assert_eq!(a.library.busy.as_deref(), Some("ops"));
    let page = |a: &App| a.settings_dialog.as_ref().unwrap().library.clone();
    assert_eq!(
        page(&a).busy.as_deref(),
        Some("ops"),
        "the page shows it works"
    );
    // While it runs nothing starts twice and the review stays as it is.
    let _ = a.library_request(Request::Apply);
    let _ = a.library_request(Request::Discard);
    let _ = a.library_request(Request::Fetch("ops".into()));
    assert!(a.library.review.is_some());
    assert_eq!(status(&a, "ops"), "Applying…");
    // The user adds a snippet meanwhile.
    a.settings.snippets.list.push(snippet("Uptime", "uptime"));
    let mine = a.settings.snippets.clone();
    let result = Arc::new(Ok(apply(review, &library, &tracked, local, false)));
    let applied = |id: &str| Msg::Applied {
        id: id.into(),
        auto: None,
        result: result.clone(),
    };
    // A result for another library waits for nothing.
    let _ = a.library_message(applied("other"));
    assert_eq!(a.library.busy.as_deref(), Some("ops"));
    // The result arrives: the newer snippets stay, the library's comes with the next fetch.
    let _ = a.library_message(applied("ops"));
    assert_eq!(a.library.busy, None);
    assert!(a.library.review.is_none());
    assert_eq!(a.settings.snippets, mine);
    assert!(a.library.libraries[0].items.is_empty());
    assert_eq!(a.library.libraries[0].commit.as_deref(), Some("c1"));
    assert!(
        status(&a, "ops").contains("fetch again"),
        "{}",
        status(&a, "ops")
    );
    // Delivered once more, it is stale and changes nothing.
    a.settings.snippets.list.clear();
    let _ = a.library_message(applied("ops"));
    assert!(a.settings.snippets.list.is_empty());
}

#[test]
fn host_info_from_a_library_never_grows_the_file_past_what_is_read() {
    let dir = TempDir::new();
    let mut local = Local::read(
        Snippets::default(),
        vec![],
        Some(dir.join("hosts.toml")),
        None,
        None,
    );
    let entry = |name: &str| {
        Item::HostInfo(host_info::Entry {
            name: name.into(),
            scope: crate::snippet_scope::Scope {
                hosts: vec!["web-*".into()],
                ..Default::default()
            },
            text: "x".repeat(host_info::MAX_TEXT_CHARS),
            ..Default::default()
        })
    };
    let path = "host-info/n.toml";
    let mut taken = 0;
    while local
        .put(Kind::HostInfo, path, None, entry(&format!("n{taken}")))
        .is_ok()
    {
        taken += 1;
    }
    let (file, entries) = local.info.clone().unwrap();
    assert_eq!(entries.len(), taken);
    assert!(taken > 1 && taken < host_info::MAX_ENTRIES);
    // The written file reads back whole; a change that does not fit keeps the old entry.
    host_info::save(&file, &entries).unwrap();
    assert_eq!(host_info::load(&file).unwrap().unwrap().entries, entries);
    let mut bigger = entry("n0");
    if let Item::HostInfo(info) = &mut bigger {
        let long = format!("https://e.org/{}", "a".repeat(1000));
        info.links = vec![host_info::Link::parse(&long).unwrap(); host_info::MAX_LINKS];
    }
    assert!(local.put(Kind::HostInfo, path, Some("n0"), bigger).is_err());
    assert_eq!(local.info.unwrap().1, entries);
}

#[test]
fn host_info_goes_through_a_library_and_shows_at_once() {
    if no_git() {
        return;
    }
    let dir = TempDir::new();
    let remote = remote(dir.path());
    let (mut a, mut b) = (app(&dir, "a"), app(&dir, "b"));
    let id_a = add_library(&mut a, &remote);
    let info_a = a
        .library
        .hosts_file
        .clone()
        .unwrap()
        .with_file_name(host_info::FILE);
    let entry = |text: &str| host_info::Entry {
        name: "Web".into(),
        scope: crate::snippet_scope::Scope {
            hosts: vec!["web-*".into()],
            ..Default::default()
        },
        level: host_info::Level::Warning,
        text: text.into(),
        links: vec![host_info::Link::parse("Wiki https://wiki.example.org/web").unwrap()],
    };
    host_info::save(&info_a, &[entry("Maintenance on **Tuesdays**")]).unwrap();
    let candidates = candidates(&mut a, &id_a);
    assert_eq!(candidates.len(), 1, "{candidates:?}");
    assert_eq!(candidates[0].kind, Kind::HostInfo);
    let _ = a.library_request(Request::Share(
        id_a.clone(),
        Kind::HostInfo,
        "Web".into(),
        None,
    ));
    publish(&mut a, &id_a);

    // B takes it into its own file and shows it without a restart.
    let id_b = add_library(&mut b, &remote);
    let _ = b.library_request(Request::Apply);
    let info_b = b
        .library
        .hosts_file
        .clone()
        .unwrap()
        .with_file_name(host_info::FILE);
    let read_b = || host_info::load(&info_b).unwrap().unwrap().entries;
    assert_eq!(read_b(), [entry("Maintenance on **Tuesdays**")]);
    assert_eq!(*b.host_info, read_b());
    assert!(crate::library::badge(Kind::HostInfo, "Web").is_some());

    // A changes it: B's fetch shows the change, applying takes it.
    host_info::save(&info_a, &[entry("Maintenance on Wednesdays")]).unwrap();
    publish(&mut a, &id_a);
    assert!(fetch(&mut b, &id_b));
    let _ = b.library_request(Request::Apply);
    assert_eq!(read_b()[0].text, "Maintenance on Wednesdays");
    assert_eq!(b.host_info[0].text, "Maintenance on Wednesdays");

    // A file with an entry B cannot read is never written over: the library's change waits.
    std::fs::write(
        &info_b,
        format!(
            "{}\n[[info]]\nname = \"bad\"\n",
            std::fs::read_to_string(&info_b).unwrap()
        ),
    )
    .unwrap();
    host_info::save(&info_a, &[entry("Maintenance on Fridays")]).unwrap();
    publish(&mut a, &id_a);
    let _ = fetch(&mut b, &id_b);
    let _ = b.library_request(Request::Apply);
    assert!(std::fs::read_to_string(&info_b)
        .unwrap()
        .contains("Wednesdays"));
}
