// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the connection checks in the app: a fake ssh in a temporary folder, never a real
//! connection.

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::PathBuf;

use super::*;
use crate::hosts::{self, ssh_config, Connect};
use crate::sshmux_app::Env;
use crate::test_dir::TempDir;
use crate::test_env;

/// The pane's ssh: keeps running like a connection.
const PANE_SSH: &str = "#!/bin/sh\nexec sleep 600\n";

/// The checks' ssh: records each call (one file per call), answers `-O check` with the file
/// `master` beside it (default 0) and the commands like a Debian server (`os-release` beside it
/// replaces its os-release; a file `newssh` makes `-G` name `sessiontype` like an ssh of 8.7 or newer).
const CHECK_SSH: &str = r#"#!/bin/sh
d="$(dirname "$0")"
n=$(ls "$d" | grep -c '^call')
for a in "$@"; do printf '%s\n' "$a"; done > "$d/call$n"
if [ "$1" = "-G" ]; then
  for a in "$@"; do case "$a" in ControlPath=*) p="${a#ControlPath=}"; echo "controlpath ${p%/%C}/0123456789abcdef0123456789abcdef01234567";; esac; done
  [ -f "$d/newssh" ] && echo "sessiontype default"
  exit 0
fi
if [ "$1" = "-O" ]; then exit "$(cat "$d/master" 2>/dev/null || echo 0)"; fi
for last in "$@"; do :; done
case "$last" in
  "sh -c '"*) [ -f "$d/sleep" ] && sleep 30; cat "$d/state" 2>/dev/null || printf '@patina 1\nos Linux\ncores 4\nload 0.10 0.10 0.10 1/1 1\nup 3600.0 1.0\nS yes\nU ssh.service loaded failed failed ssh\nF /dev/sda1 100 95 5 95%% /var\nR no\n' ;;
  'cat /etc/os-release') cat "$d/os-release" 2>/dev/null || printf 'NAME="Debian GNU/Linux"\nID=debian\nVERSION_ID="12"\n' ;;
  'systemctl --failed --no-legend --plain --no-pager') echo 'nginx.service loaded failed failed nginx' ;;
  'cat /proc/loadavg /proc/cpuinfo') printf '0.10 0.10 0.10 1/100 100\nprocessor\t: 0\n' ;;
  'df -P -l -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs') printf 'Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 100 10 90 10%% /\n' ;;
  'cat /proc/uptime') echo '864000.0 1.0' ;;
  'apt list --upgradable') echo 'Listing...' ;;
  *) echo "sh: 1: $last: not found" >&2; exit 127 ;;
esac
"#;

pub(in crate::modules::checks) struct Setup {
    pub(in crate::modules::checks) home: TempDir,
    pub(in crate::modules::checks) runtime: TempDir,
    bin: TempDir,
    pub(in crate::modules::checks) checks: TempDir,
}

fn program(dir: &TempDir, name: &str, text: &str) -> PathBuf {
    let path = dir.0.join(name);
    fs::write(&path, text).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

impl Setup {
    pub(in crate::modules::checks) fn new() -> Setup {
        let home = TempDir::new();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(home.0.join(".ssh"))
            .unwrap();
        let bin = TempDir::for_programs();
        program(&bin, "ssh", PANE_SSH);
        let checks = TempDir::for_programs();
        program(&checks, "ssh", CHECK_SSH);
        Setup {
            home,
            runtime: TempDir::sub("rt"),
            bin,
            checks,
        }
    }

    /// An app with this home (no ssh configuration of its own), runtime folder and fake ssh
    /// programs; the host `web01.example.com` is opted in.
    pub(in crate::modules::checks) fn app(&self) -> App {
        let mut app = test_env::app();
        let ssh = self.home.0.join(".ssh");
        app.mux.env = Some(Env {
            runtime: Some(self.runtime.0.clone().into()),
            roots: vec![ssh_config::Root {
                file: ssh.join("config"),
                bases: vec![ssh],
            }],
            homes: vec![self.home.0.clone()],
        });
        app.mux.fake_ssh = Some(self.bin.0.join("ssh"));
        app.mux.dir_limit = Some(4096);
        app.checks.fake_ssh = Some(self.checks.0.join("ssh"));
        app.checks.profiles = Some(Arc::new(Profiles::load(None).0));
        app.settings.checks.hosts = "web*.example.com".to_owned();
        app.link_opener = fake_opener;
        let _ = opened();
        app
    }

    /// Every call the checks' ssh got.
    pub(in crate::modules::checks) fn calls(&self) -> Vec<Vec<String>> {
        let mut calls = Vec::new();
        for n in 0.. {
            let Ok(text) = fs::read_to_string(self.checks.0.join(format!("call{n}"))) else {
                break;
            };
            calls.push(text.lines().map(str::to_owned).collect());
        }
        calls
    }
}

thread_local! {
    /// The addresses the fake opener was asked to open (the real one starts a browser).
    static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn fake_opener(url: &str) -> Result<(), String> {
    OPENED.with(|opened| opened.borrow_mut().push(url.to_owned()));
    Ok(())
}

fn opened() -> Vec<String> {
    OPENED.with(|opened| opened.borrow_mut().drain(..).collect())
}

/// Opens `name` (ssh) beside the focused pane; returns the new pane.
pub(in crate::modules::checks) fn open(app: &mut App, name: &str) -> PaneId {
    let host = hosts::Host {
        name: name.to_owned(),
        user: None,
        source: hosts::SourceId::History,
        connect: Connect::Ssh,
    };
    let _ = app.open_hosts(String::new(), vec![host], Some("ops".to_owned()));
    app.focused().id
}

fn view(app: &App, id: PaneId) -> View {
    app.any_pane(id).unwrap().checks.view.clone()
}

/// Runs the due jobs here and hands their answers to the app.
fn run_due(app: &mut App, now: Instant) -> usize {
    let jobs = app.checks_due(now);
    let count = jobs.len();
    for (pane, run, job) in jobs {
        let outcome = job.run();
        let _ = app.checks_message(Msg::Done { pane, run, outcome });
    }
    count
}

#[test]
fn nothing_runs_and_nothing_shows_unless_a_host_is_opted_in() {
    let setup = Setup::new();
    let mut app = setup.app();
    app.settings.checks = checks::Settings::default();
    let id = open(&mut app, "web01.example.com");
    assert!(app.any_pane(id).unwrap().shared);
    assert_eq!(run_due(&mut app, Instant::now()), 0);
    assert_eq!(view(&app, id), View::None);
    assert!(setup.calls().is_empty());
    // Another host than the opted-in ones: the same.
    app.settings.checks.hosts = "db*".to_owned();
    assert_eq!(run_due(&mut app, Instant::now()), 0);
    assert_eq!(view(&app, id), View::None);
    assert!(app.checks_subscription_on());
}

#[test]
fn an_opted_in_pane_is_checked_over_its_shared_connection_only() {
    let setup = Setup::new();
    let mut app = setup.app();
    let id = open(&mut app, "web01.example.com");
    let now = Instant::now();
    assert_eq!(run_due(&mut app, now), 1);
    let View::Done(shown, _) = view(&app, id) else {
        panic!("no result: {:?}", view(&app, id));
    };
    assert_eq!(shown.worst(), Level::Bad);
    assert_eq!(
        badge(&view(&app, id)),
        Some(("Checks: 1 bad".to_owned(), PillKind::Live))
    );
    // The master check and every session use Patina's socket folder and never a master of
    // their own.
    let folder = setup.runtime.0.join("patina").join("ssh");
    let sockets = format!(
        "ControlPath={}/0123456789abcdef0123456789abcdef01234567",
        folder.display()
    );
    let calls = setup.calls();
    // Socket lookup, master check, three probes (Debian is certain after the third), five
    // checks.
    assert_eq!(calls.len(), 10);
    let lookup = format!("ControlPath={}/%C", folder.display());
    assert_eq!(calls[0][..3], ["-G", "-o", lookup.as_str()]);
    assert_eq!(calls[1][..4], ["-O", "check", "-o", sockets.as_str()]);
    for call in &calls[2..] {
        assert!(call.contains(&"ControlMaster=no".to_owned()), "{call:?}");
        assert!(call.contains(&sockets), "{call:?}");
        assert!(call.contains(&"BatchMode=yes".to_owned()), "{call:?}");
        let n = call.len();
        assert_eq!(call[n - 5..n - 1], ["-l", "ops", "--", "web01.example.com"]);
    }
    // Not again before the interval, then again.
    assert_eq!(run_due(&mut app, now + Duration::from_secs(60)), 0);
    assert_eq!(run_due(&mut app, now + Duration::from_secs(301)), 1);
    // "Run now" runs at once.
    let _ = app.checks_message(Msg::RunNow(id));
    assert!(app.any_pane(id).unwrap().checks.running.is_some());
}

#[test]
fn at_most_one_run_per_pane_at_a_time() {
    let setup = Setup::new();
    let mut app = setup.app();
    let id = open(&mut app, "web01.example.com");
    let now = Instant::now();
    let jobs = app.checks_due(now);
    assert_eq!(jobs.len(), 1);
    assert_eq!(view(&app, id), View::Waiting);
    // Due again much later and asked for, but the first one still runs.
    let _ = app.checks_message(Msg::RunNow(id));
    assert!(app.checks_due(now + Duration::from_secs(3600)).is_empty());
    // The answer of another run is not taken for this one's.
    let (pane, run, _) = &jobs[0];
    let _ = app.checks_message(Msg::Done {
        pane: *pane,
        run: run + 1,
        outcome: Outcome::NoShared,
    });
    assert_eq!(view(&app, id), View::Waiting);
    assert!(app.any_pane(id).unwrap().checks.running.is_some());
    let _ = app.checks_message(Msg::Done {
        pane: *pane,
        run: *run,
        outcome: Outcome::NoShared,
    });
    assert_eq!(view(&app, id), View::NeedsShared);
    // "Run now" during the run did not queue another one.
    assert!(app.any_pane(id).unwrap().checks.running.is_none());
    drop(jobs);
}

#[test]
fn without_a_shared_connection_it_says_so_and_runs_nothing() {
    let setup = Setup::new();
    let mut app = setup.app();
    app.settings.hosts.share_connections = false;
    let id = open(&mut app, "web01.example.com");
    assert!(!app.any_pane(id).unwrap().shared);
    assert_eq!(run_due(&mut app, Instant::now()), 0);
    assert_eq!(view(&app, id), View::NeedsShared);
    assert_eq!(
        badge(&view(&app, id)).unwrap().0,
        "Checks: needs a shared connection"
    );
    assert!(setup.calls().is_empty());
    // The user's own ssh configuration owns multiplexing: the same.
    let mut app = setup.app();
    fs::write(
        setup.home.0.join(".ssh").join("config"),
        "Host *\n    ControlMaster auto\n",
    )
    .unwrap();
    let id = open(&mut app, "web02.example.com");
    assert!(!app.any_pane(id).unwrap().shared);
    assert_eq!(run_due(&mut app, Instant::now()), 0);
    assert_eq!(view(&app, id), View::NeedsShared);
    assert!(setup.calls().is_empty());
}

#[test]
fn a_master_that_went_away_shows_needs_a_shared_connection() {
    let setup = Setup::new();
    fs::write(setup.checks.0.join("master"), "255").unwrap();
    let mut app = setup.app();
    let id = open(&mut app, "web01.example.com");
    assert_eq!(run_due(&mut app, Instant::now()), 1);
    assert_eq!(view(&app, id), View::NeedsShared);
    assert_eq!(
        setup.calls().len(),
        2,
        "only the socket lookup and the master check ran"
    );
}

#[test]
fn switching_off_takes_the_badge_away_and_closing_the_pane_ends_its_run() {
    let setup = Setup::new();
    let mut app = setup.app();
    let id = open(&mut app, "web01.example.com");
    assert_eq!(run_due(&mut app, Instant::now()), 1);
    assert!(app.any_pane(id).unwrap().checks.shows());
    app.settings.checks.hosts = String::new();
    assert!(!app.checks_subscription_on());
    assert_eq!(run_due(&mut app, Instant::now()), 0);
    assert_eq!(view(&app, id), View::None);
    // A run under way ends when its pane closes.
    app.settings.checks.hosts = "web01.example.com".to_owned();
    let jobs = app.checks_due(Instant::now());
    let cancel = jobs[0].2.cancel.clone();
    assert!(!cancel.is_cancelled());
    let handle = app.tab().focus();
    let _ = app.close_pane(handle);
    assert!(app.any_pane(id).is_none());
    assert!(cancel.is_cancelled());
}

#[test]
fn the_card_opens_from_the_badge_and_an_unsupported_device_offers_a_reviewed_issue() {
    let setup = Setup::new();
    fs::write(setup.checks.0.join("os-release"), "AcmeOS\n").unwrap();
    let mut app = setup.app();
    let id = open(&mut app, "web01.example.com");
    assert_eq!(run_due(&mut app, Instant::now()), 1);
    assert_eq!(badge(&view(&app, id)).unwrap().0, "Checks: not supported");
    assert!(card(id, &app.any_pane(id).unwrap().checks).is_none());
    let _ = app.checks_message(Msg::Toggle(id));
    assert!(card(id, &app.any_pane(id).unwrap().checks).is_some());
    // Without the review nothing opens.
    let _ = app.checks_message(Msg::OpenIssue(id));
    assert!(opened().is_empty());
    let _ = app.checks_message(Msg::Issue(id, true));
    assert!(app.any_pane(id).unwrap().checks.issue);
    let _ = app.checks_message(Msg::OpenIssue(id));
    let urls = opened();
    assert_eq!(urls.len(), 1);
    assert!(urls[0].starts_with(checks::ISSUE_URL), "{}", urls[0]);
    assert!(urls[0].contains("Support%20for"), "{}", urls[0]);
    assert!(!urls[0].contains("web01") && !urls[0].contains("ops"));
    // Shown once per review.
    assert!(!app.any_pane(id).unwrap().checks.issue);
    let _ = app.checks_message(Msg::OpenIssue(id));
    assert!(opened().is_empty());
}

#[test]
fn the_badge_follows_the_worst_item() {
    let shown = |levels: &[Level]| {
        View::Done(
            Box::new(Shown {
                items: levels
                    .iter()
                    .map(|level| checks::ShownItem {
                        key: "k".to_owned(),
                        label: "K".to_owned(),
                        status: *level,
                        detail: String::new(),
                    })
                    .collect(),
                ..Shown::default()
            }),
            "12:00".to_owned(),
        )
    };
    assert_eq!(
        badge(&shown(&[Level::Ok, Level::Ok])),
        Some(("Checks OK".to_owned(), PillKind::Verdigris))
    );
    assert_eq!(
        badge(&shown(&[Level::Ok, Level::Warn, Level::Warn])),
        Some(("Checks: 2 warnings".to_owned(), PillKind::Copper))
    );
    assert_eq!(
        badge(&shown(&[Level::Unknown, Level::Ok])).unwrap().0,
        "Checks: unknown"
    );
    assert_eq!(badge(&shown(&[])).unwrap().0, "Checks: unknown");
    assert_eq!(badge(&View::None), None);
    assert_eq!(badge(&View::Waiting).unwrap().0, "Checks …");
}

#[test]
fn texts_in_german() {
    struct English;
    impl Drop for English {
        fn drop(&mut self) {
            crate::i18n::set_language(crate::i18n::Lang::En);
        }
    }
    let _english = English;
    crate::i18n::set_language(crate::i18n::Lang::De);
    assert_eq!(
        badge(&View::NeedsShared).unwrap().0,
        "Prüfungen: braucht eine geteilte Verbindung"
    );
    assert_eq!(tr("Open issue in browser"), "Issue im Browser öffnen");
}

#[test]
fn presentation_mode_masks_the_card() {
    use crate::modules::case::evidence::redact::Category;
    let mut checks = PaneChecks::default();
    checks.card = true;
    checks.view = View::Done(
        Box::new(Shown {
            vendor: "Linux".to_owned(),
            items: vec![checks::ShownItem {
                key: "filesystems".to_owned(),
                label: "Full file systems".to_owned(),
                status: Level::Warn,
                detail: "91% on 192.0.2.7:/export".to_owned(),
            }],
            ..Shown::default()
        }),
        "12:00".to_owned(),
    );
    let id = test_env::app().focused().id;
    crate::present_view::start_recording();
    drop(card(id, &checks));
    let plain = crate::present_view::take_shown();
    assert!(
        plain.iter().any(|text| text.contains("192.0.2.7")),
        "{plain:?}"
    );
    let masker = crate::present::Masker::new(&[Category::Ip], &[], Vec::new(), Vec::new());
    crate::present_view::set(Some(std::rc::Rc::new(masker)));
    crate::present_view::start_recording();
    drop(card(id, &checks));
    let masked = crate::present_view::take_shown();
    crate::present_view::set(None);
    assert!(
        masked.iter().any(|text| text.contains("Full file systems")),
        "{masked:?}"
    );
    assert!(
        !masked.iter().any(|text| text.contains("192.0.2.7")),
        "{masked:?}"
    );
}

#[test]
fn many_hosts_take_turns() {
    let setup = Setup::new();
    let mut app = setup.app();
    let ids: Vec<PaneId> = (1..=6)
        .map(|n| open(&mut app, &format!("web{n:02}.example.com")))
        .collect();
    let now = Instant::now();
    let first = app.checks_due(now);
    assert_eq!(first.len(), MAX_PARALLEL_RUNS);
    assert!(app.checks_due(now).is_empty(), "all places taken");
    // One ends: the next one starts.
    let (pane, run, job) = first.into_iter().next().unwrap();
    let outcome = job.run();
    let _ = app.checks_message(Msg::Done { pane, run, outcome });
    let running = ids
        .iter()
        .filter(|id| app.any_pane(**id).unwrap().checks.running.is_some())
        .count();
    assert_eq!(running, MAX_PARALLEL_RUNS);
}

#[test]
fn the_profiles_load_off_the_ui_thread_before_the_first_run() {
    let setup = Setup::new();
    let mut app = setup.app();
    app.checks.profiles = None;
    let id = open(&mut app, "web01.example.com");
    // Not loaded yet: nothing runs, and a look starts the load (once) instead.
    assert_eq!(run_due(&mut app, Instant::now()), 0);
    let _ = app.checks_message(Msg::Tick);
    assert!(app.checks.loading);
    assert!(app.checks.profiles.is_none());
    let _ = app.checks_message(Msg::Tick);
    assert!(app.checks.loading && app.checks.profiles.is_none());
    assert!(setup.calls().is_empty());
    // The loaded profiles arrive; the warnings about own files become notices.
    let before = app.notices.len();
    let _ = app.checks_message(Msg::Loaded(
        Arc::new(Profiles::load(None).0),
        vec!["check-profiles/ops-day.toml: line 3: odd".to_owned()],
    ));
    assert!(!app.checks.loading && app.checks.profiles.is_some());
    assert_eq!(app.notices.len(), before + 1);
    assert!(app.notices.last().unwrap().contains("ops-day.toml"));
    assert!(app.any_pane(id).unwrap().checks.running.is_some());
    // Nothing opted in: nothing is loaded at all.
    let mut app = setup.app();
    app.checks.profiles = None;
    app.settings.checks = checks::Settings::default();
    let _ = app.checks_message(Msg::Tick);
    assert!(!app.checks.loading);
}

#[test]
fn the_switches_cover_the_checks_of_every_linux_profile() {
    let built_in: Vec<String> = sod_checks(&Profiles::load(None).0)
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    // `updates` is only in linux-debian and linux-rhel, not in the general `linux`.
    assert_eq!(
        built_in,
        [
            "failed-units",
            "load",
            "filesystems",
            "last-reboot",
            "updates"
        ]
    );
    // An own Linux profile adds its keys; another device's keys are not switches here.
    let dir = TempDir::new();
    let check = |key: &str| {
        format!(
            "\n[[check]]\nkey = \"{key}\"\nlabel = \"{key}\"\ncommand = \"uptime\"\nrule = \"info\"\npattern = '(?P<value>.+)'\n"
        )
    };
    fs::write(
        dir.0.join("arch.toml"),
        format!(
            "id = \"linux-arch\"\nvendor = \"Arch\"\nprobe = \"cat /etc/os-release\"\ndetect = '^ID=arch'\n{}{}",
            check("load"),
            check("pacman")
        ),
    )
    .unwrap();
    fs::write(
        dir.0.join("acme.toml"),
        format!(
            "id = \"acme\"\nvendor = \"Acme\"\nprobe = \"show version\"\ndetect = '^Acme'\n{}",
            check("acme-only")
        ),
    )
    .unwrap();
    let (profiles, warnings) = Profiles::load(Some(&dir.0));
    assert!(warnings.is_empty(), "{warnings:?}");
    let keys: Vec<String> = sod_checks(&profiles).into_iter().map(|(k, _)| k).collect();
    assert!(keys.contains(&"pacman".to_owned()), "{keys:?}");
    assert!(!keys.contains(&"acme-only".to_owned()), "{keys:?}");
    assert_eq!(keys.iter().filter(|k| *k == "load").count(), 1);
    // The settings offer the built-in ones before the first load.
    let mut app = test_env::app();
    app.checks.profiles = None;
    assert_eq!(
        app.checks_available()
            .into_iter()
            .map(|(k, _)| k)
            .collect::<Vec<_>>(),
        built_in
    );
}

/// Whether the settings window has the section of the connection checks.
fn settings_has_checks_section(app: &mut App) -> bool {
    app.open_settings();
    let dialog = app.settings_dialog.as_ref().expect("the settings open");
    dialog.schema.sections.iter().any(|s| s.id == "checks")
}

#[test]
fn switching_the_module_off_stops_the_checks_and_keeps_the_settings() {
    let setup = Setup::new();
    let mut app = setup.app();
    let id = open(&mut app, "web01.example.com");
    let jobs = app.checks_due(Instant::now());
    assert_eq!(jobs.len(), 1);
    let cancel = jobs[0].2.cancel.clone();
    let _ = app.checks_message(Msg::Toggle(id));
    assert!(app.any_pane(id).unwrap().checks.card);
    assert!(settings_has_checks_section(&mut app));

    let _ = app.switch_module("checks", false);
    // The run under way ends, the badge and the card are gone.
    assert!(cancel.is_cancelled());
    assert!(app.any_pane(id).unwrap().checks.running.is_none());
    assert_eq!(view(&app, id), View::None);
    assert!(!app.any_pane(id).unwrap().checks.card);
    // Nothing is started again, a late answer and a tick change nothing.
    assert!(app
        .checks_due(Instant::now() + Duration::from_secs(3600))
        .is_empty());
    let (pane, run, _) = &jobs[0];
    let _ = app.checks_message(Msg::Done {
        pane: *pane,
        run: *run,
        outcome: Outcome::NoShared,
    });
    let _ = app.checks_message(Msg::Tick);
    assert_eq!(view(&app, id), View::None);
    // The page is gone, the values stay.
    assert!(!settings_has_checks_section(&mut app));
    assert_eq!(app.settings.checks.hosts, "web*.example.com");

    // On again: the checks run for the opted-in host as before.
    let _ = app.switch_module("checks", true);
    assert!(settings_has_checks_section(&mut app));
    assert_eq!(run_due(&mut app, Instant::now()), 1);
    assert!(matches!(view(&app, id), View::Done(..)));
}

#[test]
fn the_texts_of_the_module_come_in_german() {
    let modules = crate::modules::ModulesApp::open(None);
    let id = patina_ids::ModuleId("checks".to_owned());
    let title = |lang| modules.text(lang, &id, &patina_ids::MsgRef::new("module-title"));
    assert_eq!(title(crate::i18n::Lang::En), "Connection checks");
    assert_eq!(title(crate::i18n::Lang::De), "Verbindungsprüfungen");
}
