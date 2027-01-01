// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the system state in the app: a fake ssh in a temporary folder (the one of the
//! connection checks' tests), never a real connection.

use std::fs;

use super::*;
use crate::modules::checks::app::tests::{open, Setup};
use crate::modules::checks::state::Snapshot;
use crate::{cockpit_app, hosts, policy, sidebar};

/// An app whose host `web01.example.com` is opted in for the state by its name.
fn app_for(setup: &Setup, mode: Mode) -> App {
    let mut app = setup.app();
    // The connection checks themselves stay off: only the state may run.
    app.settings.checks.hosts = String::new();
    app.settings.checks.state_mode = mode;
    app.settings.checks.state_hosts = "web*.example.com".to_owned();
    app
}

/// Runs the due jobs of the state tick here and hands the answers to the app.
fn tick(app: &mut App, now: Instant) {
    // The tick's tasks run on a thread pool; the jobs are run by hand instead: the same
    // runs, in this thread.
    let before: Vec<(String, u64)> = app
        .checks
        .state
        .running
        .iter()
        .map(|(key, (run, _))| (key.clone(), *run))
        .collect();
    let _ = app.state_tick(now);
    let started: Vec<_> = app
        .checks
        .state
        .running
        .iter()
        .filter(|(key, (run, _))| !before.contains(&((*key).clone(), *run)))
        .map(|(key, (run, cancel))| (key.clone(), *run, cancel.clone()))
        .collect();
    assert!(started.len() <= 1, "one host, one run");
    for (key, run, cancel) in started {
        // What spawn() would have run.
        let launch = launch_of(app, &key);
        let job = Job {
            target: app.state_target(&launch).unwrap(),
            dir: app.mux.dir().ok(),
            direct: false,
            timeout: app.checks.state.timeout(),
            cancel,
        };
        let outcome = job.run();
        let _ = app.state_message(Msg::Done { key, run, outcome });
    }
}

/// The launch of the only pane whose identity is `key`.
fn launch_of(app: &App, key: &str) -> Launch {
    app.windows()
        .flat_map(|win| &win.tabs)
        .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
        .filter_map(|pane| pane.launch.clone())
        .find(|launch| state::identity(launch) == key)
        .expect("a pane of the host")
}

fn host(name: &str) -> Host {
    Host {
        name: name.to_owned(),
        user: Some("ops".to_owned()),
        source: hosts::SourceId::History,
        connect: hosts::Connect::Ssh,
    }
}

fn launch(name: &str) -> Launch {
    Launch {
        host: name.to_owned(),
        user: Some("ops".to_owned()),
        connect: hosts::Connect::Ssh,
        extras: Default::default(),
    }
}

fn outcome_of(app: &App, name: &str) -> Option<Outcome> {
    let key = state::identity(&launch(name));
    app.checks.state.cache.get(&key).map(|c| c.outcome.clone())
}

/// The calls of the fake ssh that ran the state command (its last argument).
fn state_calls(setup: &Setup) -> Vec<Vec<String>> {
    setup
        .calls()
        .into_iter()
        .filter(|call| call.last().is_some_and(|last| last == state::COMMAND))
        .collect()
}

#[test]
fn by_itself_nothing_runs_unless_the_mode_names_the_host() {
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::Off);
    let _ = open(&mut app, "web01.example.com");
    tick(&mut app, Instant::now());
    assert!(setup.calls().is_empty(), "off is off");
    assert!(!app.state_wanted());
    assert!(app.state_card(&host("web01.example.com")).is_none());
    // Host patterns: another host is left alone, the named one runs.
    app.settings.checks.state_mode = Mode::Hosts;
    let _ = open(&mut app, "db01.example.com");
    tick(&mut app, Instant::now());
    assert_eq!(outcome_of(&app, "db01.example.com"), None);
    assert!(app.state_card(&host("db01.example.com")).is_none());
    // The pane of the named host was not looked at before: it runs now.
    tick(&mut app, Instant::now());
    assert!(matches!(
        outcome_of(&app, "web01.example.com"),
        Some(Outcome::Linux(_))
    ));
}

#[test]
fn a_connected_host_is_read_once_over_the_shared_connection_with_the_constant_command() {
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::All);
    let id = open(&mut app, "web01.example.com");
    assert!(app.any_pane(id).unwrap().shared);
    let now = Instant::now();
    tick(&mut app, now);
    let Some(Outcome::Linux(snap)) = outcome_of(&app, "web01.example.com") else {
        panic!("no result");
    };
    assert_eq!(snap.units, Some(vec!["ssh.service".to_owned()]));
    // The socket lookup, the master check and one session with exactly the command; nothing
    // of a profile ran.
    let calls = setup.calls();
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert_eq!(calls[0][0], "-G");
    assert_eq!(calls[1][..2], ["-O", "check"]);
    let session = &calls[2];
    assert_eq!(session.last().map(String::as_str), Some(state::COMMAND));
    assert!(session.contains(&"ControlMaster=no".to_owned()));
    assert!(session.contains(&"BatchMode=yes".to_owned()));
    assert!(session.iter().any(|a| a.starts_with("ControlPath=")));
    // Nothing shows in the pane: no badge, no card.
    assert!(!app.any_pane(id).unwrap().checks.shows());
    // Again, later and from a second pane: not asked for again within the cache time.
    tick(&mut app, now + Duration::from_secs(60));
    let second = open(&mut app, "WEB01.example.com.");
    assert!(app.any_pane(second).is_some());
    tick(&mut app, now + Duration::from_secs(120));
    assert_eq!(setup.calls().len(), 3);
}

#[test]
fn a_stale_result_is_not_asked_for_again_without_a_new_connection() {
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::All);
    let _ = open(&mut app, "web01.example.com");
    let now = Instant::now();
    tick(&mut app, now);
    assert_eq!(state_calls(&setup).len(), 1);
    // The cache time is over, the pane is the same connection: no repeat (no retries, no timer).
    tick(&mut app, now + state::CACHE_TTL * 3);
    assert_eq!(state_calls(&setup).len(), 1);
    let key = state::identity(&launch("web01.example.com"));
    assert!(app.checks.state.fresh(&key, now + Duration::from_secs(10)));
    assert!(!app
        .checks
        .state
        .fresh(&key, now + state::CACHE_TTL + Duration::from_secs(5)));
}

#[test]
fn without_a_shared_connection_nothing_runs_by_itself_and_the_card_offers_the_button() {
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::All);
    let id = open(&mut app, "web01.example.com");
    app.pane_mut(id).unwrap().shared = false;
    tick(&mut app, Instant::now());
    assert!(setup.calls().is_empty());
    assert!(
        app.state_card(&host("web01.example.com")).is_some(),
        "the button"
    );
    // The click: a session of its own (no control path of Patina's, never a question).
    let _ = app.state_message(Msg::Run(launch("web01.example.com")));
    let key = state::identity(&launch("web01.example.com"));
    let (run, cancel) = app.checks.state.running.get(&key).cloned().unwrap();
    let job = Job {
        target: app.state_target(&launch("web01.example.com")).unwrap(),
        dir: None,
        direct: true,
        timeout: Duration::from_secs(20),
        cancel,
    };
    let outcome = job.run();
    let _ = app.state_message(Msg::Done { key, run, outcome });
    assert!(matches!(
        outcome_of(&app, "web01.example.com"),
        Some(Outcome::Linux(_))
    ));
    let calls = state_calls(&setup);
    assert_eq!(calls.len(), 1);
    assert!(calls[0].contains(&"BatchMode=yes".to_owned()));
    assert!(!calls[0].iter().any(|a| a.starts_with("ControlPath=")));
    // An ssh of 8.7 or newer (its `-G` names `sessiontype`) gets the options that keep the
    // session a plain command whatever the user's configuration says; an older one does not.
    assert!(!calls[0].iter().any(|a| a.starts_with("SessionType")));
    fs::write(setup.checks.0.join("newssh"), "").unwrap();
    // A banner of the host's startup files in front of the output does not spoil it.
    fs::write(
        setup.checks.0.join("state"),
        "Last login: yesterday\nos Windows\n@patina 1\nos Linux\ncores 2\n",
    )
    .unwrap();
    let target = app.state_target(&launch("web01.example.com")).unwrap();
    let outcome = state::run_direct(&target, Duration::from_secs(20), &Cancel::default());
    let Outcome::Linux(snap) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(snap.cores, Some(2));
    let calls = state_calls(&setup);
    assert_eq!(calls.len(), 2);
    for option in [
        "SessionType=default",
        "ForkAfterAuthentication=no",
        "StdinNull=yes",
    ] {
        assert!(calls[1].contains(&option.to_owned()), "{option}");
    }
}

#[test]
fn the_click_runs_the_way_the_pane_with_the_shared_connection_connects() {
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::Hosts);
    let id = open(&mut app, "web01.example.com");
    // The pane came from a typed `ssh -J bastion.example.com ops@web01.example.com`.
    app.pane_mut(id)
        .unwrap()
        .launch
        .as_mut()
        .unwrap()
        .extras
        .jump = vec!["bastion.example.com".to_owned()];
    let (_, _, job) = app
        .state_click_job(&launch("web01.example.com"))
        .expect("a run");
    assert!(job.dir.is_some(), "over the shared connection");
    let jump = job.target.args.iter().position(|arg| arg == "-J");
    assert_eq!(
        jump.and_then(|at| job.target.args.get(at + 1))
            .map(String::as_str),
        Some("bastion.example.com"),
        "{:?}",
        job.target.args
    );
    // Without a shared connection the card's own host is used, for a session of its own.
    let key = state::identity(&launch("web01.example.com"));
    app.checks.state.running.remove(&key);
    app.pane_mut(id).unwrap().shared = false;
    let (_, _, job) = app
        .state_click_job(&launch("web01.example.com"))
        .expect("a run");
    assert!(job.dir.is_none());
    assert!(!job.target.args.iter().any(|arg| arg == "-J"));
}

#[test]
fn the_card_of_a_host_from_the_ssh_configuration_shows_the_result_of_its_pane() {
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::All);
    // `Host web01.example.com` with `User deploy` in ~/.ssh/config: the pane leaves the user
    // to ssh, the host of the cockpit names it.
    for (source, user) in [
        (hosts::SourceId::SshConfig, None),
        (hosts::SourceId::History, Some("deploy")),
    ] {
        let card = Host {
            name: "web01.example.com".to_owned(),
            user: Some("deploy".to_owned()),
            source,
            connect: hosts::Connect::Ssh,
        };
        let _ = app.open_hosts(String::new(), vec![card.clone()], None);
        let pane = app.focused().launch.clone().expect("a launch");
        assert_eq!(pane.user.as_deref(), user);
        assert_eq!(state::identity(&card_launch(&card)), state::identity(&pane));
        tick(&mut app, Instant::now());
        assert!(app
            .checks
            .state
            .cache
            .contains_key(&state::identity(&card_launch(&card))));
    }
}

#[test]
fn never_two_runs_at_once_for_one_host_and_a_late_answer_is_ignored() {
    let mut runs = Runs::default();
    let now = Instant::now();
    let (first, _) = runs.begin("a", true).unwrap();
    assert!(runs.begin("a", true).is_none());
    assert!(runs.begin("a", false).is_none(), "a click too");
    // Other hosts run beside it, up to the limit; a click ignores the limit.
    for key in ["b", "c", "d"] {
        assert!(runs.begin(key, true).is_some());
    }
    assert!(runs.begin("e", true).is_none());
    assert!(runs.begin("e", false).is_some());
    // An answer of another run number is ignored.
    runs.finish(
        "a",
        first + 99,
        Outcome::Other("x".into()),
        now,
        "1:00".into(),
    );
    assert!(runs.is_running("a") && !runs.fresh("a", now));
    runs.finish("a", first, Outcome::Other("x".into()), now, "1:00".into());
    assert!(!runs.is_running("a") && runs.fresh("a", now));
    // An ended run keeps nothing.
    let (second, _) = runs.running["b"].clone();
    runs.finish("b", second, Outcome::Cancelled, now, "1:00".into());
    assert!(!runs.fresh("b", now));
    let cancel = runs.running["c"].1.clone();
    assert!(!cancel.is_cancelled());
    // Switched off: every run ends and nothing is kept.
    runs.clear();
    assert!(runs.cache.is_empty() && runs.running.is_empty());
    assert!(cancel.is_cancelled());
}

#[test]
fn the_cache_holds_a_bounded_number_of_hosts() {
    let mut runs = Runs::default();
    let start = Instant::now();
    for n in 0..(MAX_CACHED + 40) {
        let key = format!("h{n}");
        let (run, _) = runs.begin(&key, false).unwrap();
        runs.finish(
            &key,
            run,
            Outcome::Other("x".into()),
            start + Duration::from_secs(n as u64),
            "1:00".into(),
        );
    }
    assert_eq!(runs.cache.len(), MAX_CACHED);
    // The oldest went first.
    assert!(!runs.cache.contains_key("h0"));
    assert!(runs.cache.contains_key(&format!("h{}", MAX_CACHED + 39)));
}

#[test]
fn a_host_that_is_not_linux_is_said_calmly_and_not_asked_again() {
    let setup = Setup::new();
    fs::write(setup.checks.0.join("state"), "@patina 1\nos Darwin\n").unwrap();
    let mut app = app_for(&setup, Mode::All);
    let _ = open(&mut app, "web01.example.com");
    let now = Instant::now();
    tick(&mut app, now);
    assert_eq!(
        outcome_of(&app, "web01.example.com"),
        Some(Outcome::Other("Darwin".to_owned()))
    );
    tick(&mut app, now + state::CACHE_TTL * 2);
    assert_eq!(state_calls(&setup).len(), 1);
}

#[test]
fn a_host_that_does_not_answer_in_time_shows_a_note_and_is_not_retried() {
    let setup = Setup::new();
    fs::write(setup.checks.0.join("sleep"), "").unwrap();
    let mut app = app_for(&setup, Mode::All);
    app.checks.state.timeout = Some(Duration::from_millis(600));
    let _ = open(&mut app, "web01.example.com");
    let now = Instant::now();
    tick(&mut app, now);
    assert_eq!(
        outcome_of(&app, "web01.example.com"),
        Some(Outcome::Failed(Failure::TimedOut))
    );
    assert!(app.state_card(&host("web01.example.com")).is_some());
    tick(&mut app, now + Duration::from_secs(600));
    assert_eq!(state_calls(&setup).len(), 1, "no retry");
}

#[test]
fn a_host_that_prints_something_else_is_no_result() {
    let setup = Setup::new();
    fs::write(
        setup.checks.0.join("state"),
        "Welcome to a router\n% Invalid input\n",
    )
    .unwrap();
    let mut app = app_for(&setup, Mode::All);
    let _ = open(&mut app, "web01.example.com");
    tick(&mut app, Instant::now());
    assert_eq!(
        outcome_of(&app, "web01.example.com"),
        Some(Outcome::Failed(Failure::Unreadable))
    );
}

#[test]
fn the_policy_can_switch_it_off_and_the_module_too() {
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::All);
    let _ = open(&mut app, "web01.example.com");
    policy::set_policy_for_test(policy::Policy::denying(&["ssh.state"]));
    tick(&mut app, Instant::now());
    assert!(setup.calls().is_empty());
    assert!(app.state_card(&host("web01.example.com")).is_none());
    let _ = app.state_message(Msg::Run(launch("web01.example.com")));
    assert!(app.checks.state.running.is_empty(), "a click too");
    policy::set_policy_for_test(policy::Policy::unrestricted());
    tick(&mut app, Instant::now());
    assert_eq!(state_calls(&setup).len(), 1);
    // The module off: everything goes.
    app.checks_stop_all();
    assert!(app.checks.state.cache.is_empty());
    assert!(
        app.state_card(&host("web01.example.com")).is_some(),
        "the button of a named host"
    );
}

#[test]
fn only_ssh_hosts_get_a_card() {
    let setup = Setup::new();
    let app = app_for(&setup, Mode::All);
    let mut telnet = host("web01.example.com");
    telnet.connect = hosts::Connect::Telnet(23);
    assert!(app.state_card(&telnet).is_none());
    assert!(app.state_card(&host("web01.example.com")).is_some());
}

/// Puts `names` into the cockpit and selects the first.
fn cockpit(app: &mut App, names: &[&str]) {
    let _ = app.run_action(crate::keymap::Action::ToggleHostCockpit);
    let id = app.w.cockpit.loading.expect("a load runs");
    let found = (names.iter().map(|n| host(n)).collect(), Vec::new());
    let _ = app.update(crate::Message::Sidebar(sidebar::Msg::Hosts(
        cockpit_app::Msg::Loaded(id, Ok(found)),
    )));
}

/// The texts the window shows.
fn shown(app: &App) -> Vec<String> {
    crate::present_view::start_recording();
    let _ = app.view();
    crate::present_view::take_shown()
}

fn snapshot_of_a_busy_host() -> Outcome {
    Outcome::Linux(Box::new(Snapshot {
        units: Some(vec![
            "backup-web01.example.com.service".to_owned(),
            "b.service".to_owned(),
        ]),
        disks: vec![state::Disk {
            mount: "/var".to_owned(),
            percent: 94,
        }],
        load: Some([0.1, 0.1, 0.1]),
        cores: Some(4),
        uptime_secs: Some(86_400),
        reboot: state::Reboot::No,
    }))
}

#[test]
fn the_host_card_shows_the_compact_line_then_the_details_and_everything_fine_as_a_mark() {
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::All);
    cockpit(&mut app, &["web01.example.com"]);
    // No result yet: the button.
    let texts = shown(&app);
    assert!(texts.iter().any(|t| t == "Check state"), "{texts:?}");
    let key = state::identity(&launch("web01.example.com"));
    let store = |app: &mut App, outcome: Outcome| {
        let (run, _) = app.checks.state.begin(&key, false).unwrap();
        app.checks
            .state
            .finish(&key, run, outcome, Instant::now(), "14:05".into());
    };
    store(&mut app, snapshot_of_a_busy_host());
    let texts = shown(&app);
    assert!(
        texts.iter().any(|t| t == "2 services failed · /var 94 %"),
        "{texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("Failed services:")),
        "collapsed"
    );
    let _ = app.state_message(Msg::Toggle(key.clone()));
    let texts = shown(&app);
    for expected in [
        "Failed services: backup-web01.example.com.service, b.service",
        "Checked at 14:05",
        "Check again",
    ] {
        assert!(texts.iter().any(|t| t == expected), "{expected}: {texts:?}");
    }
    // Everything fine: a quiet mark and no alarm text.
    store(
        &mut app,
        Outcome::Linux(Box::new(Snapshot {
            units: Some(vec![]),
            disks: vec![],
            load: Some([0.1, 0.1, 0.1]),
            cores: Some(4),
            uptime_secs: Some(5),
            reboot: state::Reboot::No,
        })),
    );
    let texts = shown(&app);
    assert!(
        texts.iter().any(|t| t == "System state: all fine"),
        "{texts:?}"
    );
    assert!(!texts
        .iter()
        .any(|t| t.contains("services failed") || t.contains("Failed services:")));
    // A failure is a muted note.
    store(&mut app, Outcome::Failed(Failure::Denied));
    let texts = shown(&app);
    assert!(
        texts
            .iter()
            .any(|t| t == "The host needs more than a key login; connect in a pane first."),
        "{texts:?}"
    );
}

#[test]
fn german_texts_exist_for_the_line_and_the_note() {
    crate::i18n::set_language(crate::i18n::Lang::De);
    let lines = state::report(
        match &snapshot_of_a_busy_host() {
            Outcome::Linux(s) => s,
            _ => unreachable!(),
        },
        &state::Check::ALL.map(|c| c.key().to_owned()),
        90,
    );
    assert_eq!(
        state::compact(&lines),
        "2 Dienste fehlgeschlagen · /var 94 %"
    );
    for failure in [
        Failure::NoAnswer,
        Failure::Denied,
        Failure::HostKey,
        Failure::TimedOut,
        Failure::TooLarge,
        Failure::Unreadable,
    ] {
        assert_ne!(tr(failure.text()), failure.text());
    }
    crate::i18n::set_language(crate::i18n::Lang::En);
}

#[test]
fn presentation_mode_masks_host_names_in_the_state_lines() {
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::All);
    cockpit(&mut app, &["web01.example.com"]);
    let key = state::identity(&launch("web01.example.com"));
    let (run, _) = app.checks.state.begin(&key, false).unwrap();
    app.checks.state.finish(
        &key,
        run,
        snapshot_of_a_busy_host(),
        Instant::now(),
        "14:05".into(),
    );
    let _ = app.state_message(Msg::Toggle(key));
    assert!(shown(&app)
        .iter()
        .any(|t| t.contains("backup-web01.example.com.service")));
    let _ = app.present_toggle();
    assert!(app.present.on);
    let texts = shown(&app);
    assert!(
        !texts.iter().any(|t| t.contains("web01")),
        "a host name shows masked: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.contains("Failed services")),
        "{texts:?}"
    );
    // The names the host chose (units, mount points) are not shown at all, the counts are.
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("backup-") || t.contains("b.service") || t.contains("/var")),
        "{texts:?}"
    );
    assert!(texts.iter().any(|t| t.contains("[unit]")), "{texts:?}");
}

/// Writes the pictures of the host card (EN and DE, dark and light) to `PATINA_SHOT_DIR`:
/// `H=$(mktemp -d); HOME=$H XDG_CONFIG_HOME=$H/.config XDG_DATA_HOME=$H/.local/share
/// XDG_STATE_HOME=$H/.local/state PATINA_SHOT_DIR=<dir> cargo test state_shots -- --ignored`.
#[test]
#[ignore = "writes pictures to PATINA_SHOT_DIR"]
fn state_shots() {
    use crate::i18n::{set_language, Lang};
    let Some(dir) = std::env::var_os("PATINA_SHOT_DIR") else {
        eprintln!("PATINA_SHOT_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let size = iced::Size::new(520.0, 640.0);
    for (lang, lang_name) in [(Lang::En, "en"), (Lang::De, "de")] {
        for (scheme, scheme_name) in [
            (crate::schemes::Scheme::PatinaDark, "dark"),
            (crate::schemes::Scheme::PatinaLight, "light"),
        ] {
            set_language(lang);
            crate::colors::set_scheme(scheme);
            let setup = Setup::new();
            let mut app = app_for(&setup, Mode::All);
            // Building an app applies the settings' language and scheme: set ours after it.
            set_language(lang);
            crate::colors::set_scheme(scheme);
            cockpit(
                &mut app,
                &["web01.example.com", "web02.example.com", "db01.example.com"],
            );
            let key = state::identity(&launch("web01.example.com"));
            let put = |app: &mut App, outcome: Outcome| {
                let (run, _) = app.checks.state.begin(&key, false).unwrap();
                app.checks
                    .state
                    .finish(&key, run, outcome, Instant::now(), "14:05".into());
            };
            put(&mut app, snapshot_of_a_busy_host());
            let _ = app.state_message(Msg::Toggle(key.clone()));
            app.w.anims.settle(|_| true);
            crate::shots::shot(
                &app,
                size,
                &dir,
                &format!("state-attention-{lang_name}-{scheme_name}"),
            );
            let _ = app.state_message(Msg::Toggle(key.clone()));
            crate::shots::shot(
                &app,
                size,
                &dir,
                &format!("state-compact-{lang_name}-{scheme_name}"),
            );
            put(
                &mut app,
                Outcome::Linux(Box::new(Snapshot {
                    units: Some(vec![]),
                    load: Some([0.1, 0.1, 0.1]),
                    cores: Some(4),
                    uptime_secs: Some(86_400 * 12),
                    reboot: state::Reboot::No,
                    ..Snapshot::default()
                })),
            );
            crate::shots::shot(
                &app,
                size,
                &dir,
                &format!("state-fine-{lang_name}-{scheme_name}"),
            );
            put(&mut app, Outcome::Failed(Failure::Denied));
            crate::shots::shot(
                &app,
                size,
                &dir,
                &format!("state-note-{lang_name}-{scheme_name}"),
            );
            app.checks.state.clear();
            crate::shots::shot(
                &app,
                size,
                &dir,
                &format!("state-button-{lang_name}-{scheme_name}"),
            );
        }
    }
    set_language(Lang::En);
}

/// The picture of the release notes (dark theme, English): the host card of a host that needs a
/// look, beside a shell of that host. Writes `release-<version>.png` to `PATINA_RELEASE_SHOT_DIR`;
/// the host card shows paths under `HOME`, so use a throwaway one:
/// `H=$(mktemp -d); HOME=$H XDG_CONFIG_HOME=$H/.config XDG_DATA_HOME=$H/.local/share
/// XDG_STATE_HOME=$H/.local/state PATINA_RELEASE_SHOT_DIR=<dir> cargo test --bin patina
/// release_shot_state -- --ignored`.
#[test]
#[ignore = "writes the release-notes picture to PATINA_RELEASE_SHOT_DIR"]
fn release_shot_state() {
    use crate::i18n::{set_language, Lang};
    let Some(dir) = std::env::var_os("PATINA_RELEASE_SHOT_DIR") else {
        eprintln!("PATINA_RELEASE_SHOT_DIR is not set: no picture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let setup = Setup::new();
    let mut app = app_for(&setup, Mode::All);
    // Building an app applies the settings' language and scheme: set ours after it.
    set_language(Lang::En);
    crate::colors::set_scheme(crate::schemes::Scheme::PatinaDark);
    crate::shots::terminal_lines(&app);
    cockpit(
        &mut app,
        &[
            "db-01.example.com",
            "web01.example.com",
            "web02.example.com",
        ],
    );
    let key = state::identity(&launch("db-01.example.com"));
    let (run, _) = app.checks.state.begin(&key, false).unwrap();
    let outcome = Outcome::Linux(Box::new(Snapshot {
        units: Some(vec![
            "backup.service".to_owned(),
            "replication.service".to_owned(),
        ]),
        disks: vec![state::Disk {
            mount: "/var".to_owned(),
            percent: 94,
        }],
        load: Some([0.4, 0.3, 0.2]),
        cores: Some(4),
        uptime_secs: Some(86_400 * 12 + 3 * 3600),
        reboot: state::Reboot::No,
    }));
    app.checks
        .state
        .finish(&key, run, outcome, Instant::now(), "14:05".into());
    let _ = app.state_message(Msg::Toggle(key));
    app.w.anims.settle(|_| true);
    crate::shots::shot(&app, iced::Size::new(1400.0, 680.0), &dir, "release-3.3.0");
}
