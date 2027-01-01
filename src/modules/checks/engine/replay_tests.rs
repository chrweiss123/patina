// SPDX-License-Identifier: GPL-3.0-or-later
//! End-to-end tests of the connection checks with recorded device outputs: a fake ssh in a
//! temporary folder replays `testdata/checks/<profile>/` for every built-in profile, and a run
//! goes through the socket lookup, the master check, the probes, detection, the commands of the
//! checks, the report and the badge. Never a real ssh, never a network.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use super::*;
use crate::connection::Launch;
use crate::modules::checks::app::{badge, View};
use crate::modules::checks::profiles::{cli_command, Report};
use crate::test_dir::TempDir;
use crate::theme::PillKind;

const HEX: &str = "fedcba9876543210fedcba9876543210fedcba98";
const DIR: &str = "/run/user/1000/patina/ssh";
const WRAPPER: &str = "/opt/vyatta/bin/vyatta-op-cmd-wrapper";
const HOST: &str = "core-sw1.ops-day.example.net";
const USER: &str = "netops";

/// How a device's command line answers.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// A shell (Linux, VyOS, UniFi): exit codes, errors on stderr.
    Shell,
    /// A network operating system: no exit code (ssh ends with 255), errors on stdout.
    Network,
}

/// A device: its kind and its commands with the recorded output (folder, file) and exit code.
struct Device {
    profile: &'static str,
    kind: Kind,
    replies: Vec<(String, &'static str, &'static str, i32)>,
}

fn path(folder: &str, file: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/checks")
        .join(folder)
        .join(file);
    assert!(path.is_file(), "{}", path.display());
    path
}

fn wrapped(command: &str) -> String {
    format!("{WRAPPER} {command}")
}

fn shell(profile: &'static str, replies: &[(&str, &'static str, &'static str)]) -> Device {
    Device {
        profile,
        kind: Kind::Shell,
        replies: replies
            .iter()
            .map(|(command, folder, file)| ((*command).to_owned(), *folder, *file, 0))
            .collect(),
    }
}

fn network(profile: &'static str, replies: &[(&str, &'static str)]) -> Device {
    Device {
        profile,
        kind: Kind::Network,
        replies: replies
            .iter()
            .map(|(command, file)| ((*command).to_owned(), profile, *file, 255))
            .collect(),
    }
}

const FAILED: &str = "systemctl --failed --no-legend --plain --no-pager";
const LOAD: &str = "cat /proc/loadavg /proc/cpuinfo";
const DF: &str = "df -P -l -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs";
const UPTIME: &str = "cat /proc/uptime";
const NET_DEV: &str = "cat /proc/net/dev";

/// Every built-in profile with recorded outputs for its probe and all its commands.
fn devices() -> Vec<Device> {
    let mut rhel = shell(
        "linux-rhel",
        &[
            ("cat /etc/os-release", "linux-rhel", "os-release.txt"),
            (FAILED, "linux-debian", "systemctl-none.txt"),
            (LOAD, "linux-debian", "loadavg-cpuinfo.txt"),
            (DF, "linux-debian", "df-de.txt"),
            (UPTIME, "linux-debian", "uptime.txt"),
            (
                "dnf -C -q check-update",
                "linux-rhel",
                "dnf-check-update.txt",
            ),
        ],
    );
    // dnf says "updates available" with exit code 100.
    rhel.replies[5].3 = 100;
    vec![
        shell(
            "linux-debian",
            &[
                ("cat /etc/os-release", "linux-debian", "os-release.txt"),
                (FAILED, "linux-debian", "systemctl-failed.txt"),
                (LOAD, "linux-debian", "loadavg-cpuinfo.txt"),
                (DF, "linux-debian", "df.txt"),
                (UPTIME, "linux-debian", "uptime.txt"),
                (
                    "apt list --upgradable",
                    "linux-debian",
                    "apt-upgradable.txt",
                ),
            ],
        ),
        rhel,
        shell(
            "linux",
            &[
                ("cat /etc/os-release", "linux", "os-release-arch.txt"),
                (FAILED, "linux-debian", "systemctl-none.txt"),
                (LOAD, "linux-debian", "loadavg-cpuinfo.txt"),
                (DF, "linux-debian", "df-de.txt"),
                (UPTIME, "linux-debian", "uptime-fresh.txt"),
            ],
        ),
        shell(
            "vyos",
            &[
                (&wrapped("show version"), "vyos", "show-version.txt"),
                (&wrapped("show interfaces"), "vyos", "show-interfaces.txt"),
                (NET_DEV, "vyos", "proc-net-dev.txt"),
                (UPTIME, "vyos", "uptime.txt"),
            ],
        ),
        shell(
            "unifi-gateway",
            &[
                ("cat /etc/version", "unifi-gateway", "etc-version.txt"),
                (
                    &wrapped("show version"),
                    "unifi-gateway",
                    "show-version.txt",
                ),
                (
                    &wrapped("show interfaces"),
                    "unifi-gateway",
                    "show-interfaces.txt",
                ),
                (NET_DEV, "vyos", "proc-net-dev.txt"),
                (UPTIME, "vyos", "uptime.txt"),
            ],
        ),
        shell(
            "unifi-switch",
            &[
                ("cat /etc/version", "unifi-switch", "etc-version.txt"),
                (LOAD, "unifi-switch", "loadavg-cpuinfo.txt"),
                (NET_DEV, "unifi-switch", "proc-net-dev.txt"),
                (UPTIME, "unifi-switch", "uptime.txt"),
            ],
        ),
        network(
            "junos",
            &[
                ("show version", "show-version.txt"),
                ("show interfaces terse", "show-interfaces-terse.txt"),
                (
                    "show interfaces statistics",
                    "show-interfaces-statistics.txt",
                ),
                ("show system uptime", "show-system-uptime.txt"),
            ],
        ),
        network(
            "cisco-nxos",
            &[
                ("show version", "show-version.txt"),
                ("show interface brief", "show-interface-brief.txt"),
                (
                    "show interface counters errors",
                    "show-interface-counters-errors.txt",
                ),
            ],
        ),
        network(
            "cisco-ios",
            &[
                ("show version", "show-version-ios.txt"),
                ("show ip interface brief", "show-ip-interface-brief.txt"),
                ("show interfaces", "show-interfaces.txt"),
            ],
        ),
        network(
            "aruba-cx",
            &[
                ("show version", "show-version.txt"),
                ("show interface brief", "show-interface-brief.txt"),
                ("show interface", "show-interface.txt"),
                ("show system", "show-system.txt"),
            ],
        ),
        network(
            "aruba-aoss",
            &[
                ("show version", "show-version.txt"),
                ("show interfaces brief", "show-interfaces-brief.txt"),
                ("show interfaces", "show-interfaces.txt"),
                ("show system", "show-system.txt"),
            ],
        ),
        network(
            "hpe-comware",
            &[
                ("display version", "display-version.txt"),
                ("display interface brief", "display-interface-brief.txt"),
                ("display interface", "display-interface.txt"),
            ],
        ),
    ]
}

/// A fake ssh that plays `device`: it records each call (one file per call), prints the
/// expanded control path for `-G`, answers `-O check` with the file `master` beside it (default
/// 0), and each command with its recorded output; an unknown command as such a device does.
/// `extra` lines go first into the `case` (to replace an answer).
fn fake_ssh(dir: &TempDir, device: &Device, extra: &[(String, String)]) -> String {
    let mut script = String::from(
        "#!/bin/sh\nd=\"$(dirname \"$0\")\"\nn=$(ls \"$d\" | grep -c '^call')\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > \"$d/call$n\"\n",
    );
    script.push_str(&format!(
        "if [ \"$1\" = \"-G\" ]; then for a in \"$@\"; do case \"$a\" in ControlPath=*) p=\"${{a#ControlPath=}}\"; echo \"controlpath ${{p%/%C}}/{HEX}\";; esac; done; exit 0; fi\n"
    ));
    script.push_str(
        "if [ \"$1\" = \"-O\" ]; then exit \"$(cat \"$d/master\" 2>/dev/null || echo 0)\"; fi\n",
    );
    script.push_str("for last in \"$@\"; do :; done\ncase \"$last\" in\n");
    for (command, reply) in extra {
        script.push_str(&format!("  '{command}') {reply} ;;\n"));
    }
    for (command, folder, file, exit) in &device.replies {
        let file = path(folder, file);
        script.push_str(&format!(
            "  '{command}') cat '{}'; exit {exit} ;;\n",
            file.display()
        ));
    }
    let unknown = match device.kind {
        Kind::Shell => "echo \"sh: 1: $last: not found\" >&2; exit 127".to_owned(),
        Kind::Network => format!(
            "cat '{}'; exit 255",
            path("cisco-ios", "invalid-input.txt").display()
        ),
    };
    script.push_str(&format!("  *) {unknown} ;;\nesac\n"));
    let program = dir.0.join("ssh");
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    program.display().to_string()
}

fn calls(dir: &TempDir) -> Vec<Vec<String>> {
    let mut calls = Vec::new();
    for n in 0.. {
        let Ok(text) = fs::read_to_string(dir.0.join(format!("call{n}"))) else {
            break;
        };
        calls.push(text.lines().map(str::to_owned).collect());
    }
    calls
}

/// The commands the check sessions sent, in order.
fn sent(dir: &TempDir) -> Vec<String> {
    calls(dir)
        .iter()
        .filter(|call| call.first().is_some_and(|first| first == "-T"))
        .map(|call| call.last().unwrap().clone())
        .collect()
}

fn job(program: &str, profiles: &Arc<Profiles>, rules: &[&str], off: &[&str]) -> Job {
    let launch = Launch {
        extras: Default::default(),
        host: HOST.to_owned(),
        user: Some(USER.to_owned()),
        connect: crate::hosts::Connect::Ssh,
    };
    let mut target = target(&launch).unwrap();
    target.program = program.to_owned();
    Job {
        target,
        dir: PathBuf::from(DIR),
        profiles: Arc::clone(profiles),
        off: off.iter().map(|o| (*o).to_owned()).collect(),
        rules: rules.iter().map(|r| (*r).to_owned()).collect(),
        cancel: Cancel::default(),
        private: private_words(&launch),
    }
}

fn run(job: Job) -> Shown {
    match job.run_within(
        Duration::from_secs(5),
        Duration::from_secs(5),
        Duration::from_secs(30),
    ) {
        Outcome::Done(shown) => *shown,
        other => panic!("no result: {other:?}"),
    }
}

fn profiles() -> Arc<Profiles> {
    let (profiles, warnings) = Profiles::load(None);
    assert!(warnings.is_empty(), "{warnings:?}");
    Arc::new(profiles)
}

/// The report of `device` straight from the profile engine, without the runner.
fn direct(profiles: &Profiles, device: &Device) -> Report {
    let outputs: Vec<(String, CommandOutput)> = device
        .replies
        .iter()
        .map(|(command, folder, file, exit)| {
            let stdout = fs::read_to_string(path(folder, file)).unwrap();
            let exit = (*exit != 255).then_some(*exit);
            (
                command.clone(),
                CommandOutput {
                    stdout: clean_output(stdout.as_bytes()),
                    exit,
                    timed_out: false,
                },
            )
        })
        .collect();
    profiles.evaluate(device.profile, &outputs)
}

fn level_kind(level: Level) -> PillKind {
    match level {
        Level::Ok => PillKind::Verdigris,
        Level::Warn => PillKind::Copper,
        Level::Bad => PillKind::Live,
        Level::Unknown => PillKind::Neutral,
    }
}

#[test]
fn every_built_in_profile_runs_end_to_end_from_recorded_outputs() {
    let profiles = profiles();
    let probes = profiles.probe_commands();
    let devices = devices();
    // Every built-in profile is played.
    let mut ids: Vec<&str> = devices.iter().map(|d| d.profile).collect();
    ids.sort_unstable();
    let mut built_in = profiles.ids();
    built_in.sort();
    assert_eq!(ids, built_in);
    for device in &devices {
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, device, &[]);
        let shown = run(job(&ssh, &profiles, &[], &[]));
        let name = device.profile;
        assert_eq!(shown.profile, name, "{name}: {shown:?}");
        assert!(shown.unsupported.is_none(), "{name}: {shown:?}");
        assert!(shown.refused.is_empty(), "{name}: {:?}", shown.refused);
        assert_eq!(shown.failed, 0, "{name}");
        assert!(!shown.undetected, "{name}");

        // Detection: the probes in order up to the profile's own, then its commands, each
        // once; a command that was a probe already is not sent again.
        let upto = device
            .replies
            .iter()
            .filter_map(|(command, ..)| probes.iter().position(|p| p == command))
            .max()
            .unwrap();
        let mut expected: Vec<String> = probes[..=upto].to_vec();
        for command in profiles.commands(name, &|_| true) {
            if !expected.contains(&command) {
                expected.push(command);
            }
        }
        assert_eq!(sent(&dir), expected, "{name}");
        if device.kind == Kind::Shell {
            assert!(
                !sent(&dir)
                    .iter()
                    .any(|c| c.starts_with("show") || c.starts_with("display")),
                "{name}: a host with a shell never gets show or display"
            );
        }

        // The report: every check, each as the profile engine reads the recorded output.
        let report = direct(&profiles, device);
        let keys: Vec<String> = profiles.checks(name).into_iter().map(|(k, _)| k).collect();
        let shown_keys: Vec<&str> = shown.items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(shown_keys, keys, "{name}");
        for item in &report.items {
            let got = shown.items.iter().find(|i| i.key == item.key).unwrap();
            assert_eq!(got.status, Level::of(&item.status), "{name} {}", item.key);
            assert_eq!(got.detail, item.detail, "{name} {}", item.key);
            assert_eq!(got.label, item.label, "{name} {}", item.key);
        }
        // The recordings are complete: no check is left unknown.
        assert!(
            shown.items.iter().all(|i| i.status != Level::Unknown),
            "{name}: {:?}",
            shown.items
        );
        // (Arch, the general Linux recording, is rolling: no VERSION_ID.)
        assert_eq!(shown.version.is_some(), name != "linux", "{name}");

        // The badge follows the worst item.
        let worst = shown.worst();
        let (label, kind) = badge(&View::Done(Box::new(shown.clone()), "12:00".to_owned()))
            .unwrap_or_else(|| panic!("{name}: no badge"));
        assert_eq!(kind, level_kind(worst), "{name}: {label}");
        assert!(label.starts_with("Checks"), "{name}: {label}");
    }
}

#[test]
fn recorded_devices_get_the_badge_their_items_call_for() {
    let profiles = profiles();
    let expected = [
        ("linux-debian", "Checks: 2 bad"),
        ("linux-rhel", "Checks: 1 warning"),
        ("vyos", "Checks: 1 bad"),
        ("unifi-switch", "Checks: 2 warnings"),
    ];
    for device in devices() {
        let Some((_, want)) = expected.iter().find(|(id, _)| *id == device.profile) else {
            continue;
        };
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, &device, &[]);
        let shown = run(job(&ssh, &profiles, &[], &[]));
        let (label, _) = badge(&View::Done(Box::new(shown.clone()), "12:00".to_owned())).unwrap();
        assert_eq!(label, *want, "{}: {:?}", device.profile, shown.items);
    }
}

/// The device of profile `id`.
fn device(id: &str) -> Device {
    devices().into_iter().find(|d| d.profile == id).unwrap()
}

#[test]
fn the_linux_switches_apply_to_every_linux_profile_by_key() {
    let profiles = profiles();
    for id in ["linux-debian", "linux-rhel"] {
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, &device(id), &[]);
        let shown = run(job(&ssh, &profiles, &[], &["updates", "load"]));
        let keys: Vec<&str> = shown.items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, ["failed-units", "filesystems", "last-reboot"], "{id}");
        assert!(
            !sent(&dir)
                .iter()
                .any(|c| c.starts_with("apt") || c.starts_with("dnf") || c == LOAD),
            "{id}: {:?}",
            sent(&dir)
        );
    }
}

#[test]
fn an_unsupported_version_shows_the_reason_and_an_issue_without_host_data() {
    let profiles = profiles();
    for (id, file, version) in [
        ("junos", "show-version-old.txt", "12.3"),
        ("cisco-ios", "show-version-ios-old.txt", "12.1"),
        ("hpe-comware", "display-version-5.txt", "5.20"),
    ] {
        let mut device = device(id);
        device.replies[0].2 = file;
        let dir = TempDir::for_programs();
        let ssh = fake_ssh(&dir, &device, &[]);
        let shown = run(job(&ssh, &profiles, &[], &[]));
        let unsupported = shown.unsupported.clone().unwrap_or_else(|| panic!("{id}"));
        assert!(
            unsupported.version.as_deref().unwrap().starts_with(version),
            "{id}: {unsupported:?}"
        );
        assert!(unsupported.vendor.is_some(), "{id}");
        assert!(unsupported.issue_title.contains(version), "{id}");
        assert_eq!(shown.worst(), Level::Unknown);
        assert_eq!(
            badge(&View::Done(Box::new(shown.clone()), "12:00".to_owned()))
                .unwrap()
                .0,
            "Checks: not supported"
        );
        // Only probes ran: no command of a profile that does not support the version.
        let probes = profiles.probe_commands();
        assert!(sent(&dir).iter().all(|c| probes.contains(c)), "{id}");
        // Nothing of the host or the device's own output goes into the issue.
        let recorded = fs::read_to_string(path(id, file)).unwrap();
        let issue = format!("{}\n{}", unsupported.issue_title, unsupported.issue_body);
        assert_no_host_data(&issue, &recorded, id);
        let url = issue_url(&unsupported.issue_title, &unsupported.issue_body);
        assert!(!url.contains("core-sw1") && !url.contains(USER), "{url}");
    }
}

#[test]
fn an_unknown_vendor_shows_the_reason_and_an_issue_without_host_data() {
    let profiles = profiles();
    let device = Device {
        profile: "unknown",
        kind: Kind::Network,
        replies: vec![(
            "show version".to_owned(),
            "unknown",
            "arista-show-version.txt",
            255,
        )],
    };
    let dir = TempDir::for_programs();
    let ssh = fake_ssh(&dir, &device, &[]);
    let shown = run(job(&ssh, &profiles, &[], &[]));
    let unsupported = shown.unsupported.clone().unwrap();
    assert_eq!(
        unsupported.vendor.as_deref(),
        Some("Arista EOS"),
        "{unsupported:?}"
    );
    assert!(unsupported.issue_title.contains("Arista"));
    assert_eq!(sent(&dir), profiles.probe_commands());
    let recorded = fs::read_to_string(path("unknown", "arista-show-version.txt")).unwrap();
    let issue = format!("{}\n{}", unsupported.issue_title, unsupported.issue_body);
    assert_no_host_data(&issue, &recorded, "arista");
    for secret in ["JPE00000000", "0000.5e00.5360", "DCS-7050"] {
        assert!(!issue.contains(secret), "{secret}: {issue}");
    }
}

/// `issue` names neither the host nor the user nor the host name or serial number lines of the
/// device's `recorded` output.
fn assert_no_host_data(issue: &str, recorded: &str, what: &str) {
    let lower = issue.to_lowercase();
    for word in [HOST, "core-sw1", USER] {
        assert!(!lower.contains(word), "{what}: {word} in {issue}");
    }
    for line in recorded.lines() {
        let line = line.trim();
        let lowered = line.to_lowercase();
        if lowered.starts_with("hostname") || lowered.contains("serial") {
            let value = line.rsplit([':', ' ']).next().unwrap_or_default();
            if value.len() >= 4 {
                assert!(!issue.contains(value), "{what}: {value} in {issue}");
            }
        }
    }
}

#[test]
fn a_probe_that_times_out_or_fails_ends_the_detection() {
    let profiles = profiles();
    for reply in [
        // No answer in time.
        "exec sleep 30",
        // ssh could not open the session (or its own connection went nowhere).
        "echo 'mux_client_request_session: session request failed' >&2; exit 255",
        // Killed.
        "kill -9 $$",
    ] {
        let dir = TempDir::for_programs();
        let extra = [("cat /etc/os-release".to_owned(), reply.to_owned())];
        let ssh = fake_ssh(&dir, &device("linux-debian"), &extra);
        let started = Instant::now();
        let Outcome::Done(shown) = job(&ssh, &profiles, &[], &[]).run_within(
            Duration::from_secs(5),
            Duration::from_millis(500),
            Duration::from_secs(20),
        ) else {
            panic!("no result");
        };
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(shown.undetected, "{reply}");
        assert!(shown.items.is_empty() && shown.unsupported.is_none());
        assert_eq!(shown.failed, 1);
        assert_eq!(shown.worst(), Level::Unknown);
        assert_eq!(
            badge(&View::Done(shown.clone(), "12:00".to_owned()))
                .unwrap()
                .0,
            "Checks: unknown"
        );
        // The Linux host never got the network devices' probes, nor any check.
        assert_eq!(
            sent(&dir),
            [
                "cat /etc/version".to_owned(),
                wrapped("show version"),
                "cat /etc/os-release".to_owned()
            ],
            "{reply}"
        );
    }
}

#[test]
fn an_answer_with_exit_code_255_counts_only_while_the_master_is_there() {
    let profiles = profiles();
    // A network device sends no exit code: ssh ends with 255, the master stays. That is an
    // answer (see the end-to-end test). The same with the master gone afterwards (the
    // connection broke during the output) is no answer.
    let mut device = device("junos");
    let file = path("junos", "show-interfaces-terse.txt");
    let reply = format!(
        "echo 255 > \"$d/master\"; cat '{}'; exit 255",
        file.display()
    );
    let extra = [("show interfaces terse".to_owned(), reply)];
    device.replies.retain(|r| r.0 != "show interfaces terse");
    let dir = TempDir::for_programs();
    let ssh = fake_ssh(&dir, &device, &extra);
    let shown = run(job(&ssh, &profiles, &[], &[]));
    assert_eq!(shown.profile, "junos");
    let interfaces = shown.items.iter().find(|i| i.key == "interfaces").unwrap();
    assert_eq!(interfaces.status, Level::Unknown);
    assert_eq!(interfaces.detail, "No answer.");
    assert_ne!(shown.worst(), Level::Ok);
    assert!(shown.failed >= 1);
}

#[test]
fn a_stale_shared_socket_never_leads_to_a_connection_of_its_own() {
    let profiles = profiles();
    // `-O check` still says yes, but no session gets through: ssh would try a connection of
    // its own, which the options send to the local discard port with every login switched
    // off; it ends with 255 and nothing on stdout.
    let refused = "echo 'ssh: connect to host 127.0.0.1 port 1: Connection refused' >&2; exit 255";
    let device = device("linux-debian");
    let extra: Vec<(String, String)> = device
        .replies
        .iter()
        .map(|(command, ..)| (command.clone(), refused.to_owned()))
        .chain([("cat /etc/version".to_owned(), refused.to_owned())])
        .collect();
    let dir = TempDir::for_programs();
    let ssh = fake_ssh(&dir, &device, &extra);
    let shown = run(job(&ssh, &profiles, &[], &[]));
    assert!(shown.undetected);
    assert_eq!(shown.worst(), Level::Unknown);
    // One try, then the run stops.
    assert_eq!(sent(&dir), ["cat /etc/version"]);
    let calls = calls(&dir);
    let session = calls.iter().find(|c| c[0] == "-T").unwrap();
    let socket = format!("ControlPath={DIR}/{HEX}");
    for option in [
        "ControlMaster=no",
        socket.as_str(),
        "BatchMode=yes",
        "PubkeyAuthentication=no",
        "PasswordAuthentication=no",
        "KbdInteractiveAuthentication=no",
        "GSSAPIAuthentication=no",
        "HostbasedAuthentication=no",
        "ProxyCommand=none",
        "ProxyJump=none",
        "HostName=127.0.0.1",
        "Port=1",
    ] {
        let at = session.iter().position(|a| a == option).unwrap_or_else(|| {
            panic!("{option} missing: {session:?}");
        });
        assert_eq!(session[at - 1], "-o");
    }
    // The socket is the literal one ssh -G named, never a pattern ssh could expand.
    assert!(!session.iter().any(|a| a.contains('%')), "{session:?}");

    // The same after detection: the checks are unknown with "no answer", never fine.
    let extra: Vec<(String, String)> = device.replies[1..]
        .iter()
        .map(|(command, ..)| (command.clone(), refused.to_owned()))
        .collect();
    let dir = TempDir::for_programs();
    let ssh = fake_ssh(&dir, &device, &extra);
    let shown = run(job(&ssh, &profiles, &[], &[]));
    assert_eq!(shown.profile, "linux-debian");
    assert_eq!(shown.items.len(), 5);
    assert!(shown
        .items
        .iter()
        .all(|i| i.status == Level::Unknown && i.detail == "No answer."));
    assert_eq!(shown.failed, 5);
    assert_eq!(
        badge(&View::Done(Box::new(shown), "12:00".to_owned()))
            .unwrap()
            .0,
        "Checks: unknown"
    );
}

#[test]
fn the_live_protection_stops_a_probe_or_a_check_before_it_is_sent() {
    let profiles = profiles();
    let device = device("linux-debian");
    // The user's own rule names the Linux probe: the detection stops there, nothing else runs.
    let dir = TempDir::for_programs();
    let ssh = fake_ssh(&dir, &device, &[]);
    let shown = run(job(&ssh, &profiles, &["cat /etc/os-release"], &[]));
    assert!(shown.undetected);
    assert_eq!(shown.refused.len(), 1);
    assert!(shown.refused[0].contains("live protection"));
    assert_eq!(
        sent(&dir),
        ["cat /etc/version".to_owned(), wrapped("show version")]
    );
    // A rule that names a check: that check is unknown ("not run"), the others run.
    let dir = TempDir::for_programs();
    let ssh = fake_ssh(&dir, &device, &[]);
    let shown = run(job(&ssh, &profiles, &["apt list"], &[]));
    let updates = shown.items.iter().find(|i| i.key == "updates").unwrap();
    assert_eq!(updates.status, Level::Unknown);
    assert!(updates.detail.starts_with("Not run"), "{}", updates.detail);
    assert!(!sent(&dir).iter().any(|c| c.starts_with("apt")));
    assert_eq!(shown.items.len(), 5);
}

#[test]
fn a_hostile_own_profile_cannot_send_more_than_the_rules_allow() {
    // An own profile is checked when it is loaded; what it names is checked again before it
    // runs. A profile file with a writing or shell command is not used at all.
    let folder = TempDir::new();
    fs::write(
        folder.0.join("evil.toml"),
        "id = \"evil\"\nvendor = \"Evil\"\nprobe = \"show version; reboot\"\ndetect = '.'\n",
    )
    .unwrap();
    fs::write(
        folder.0.join("sneaky.toml"),
        "id = \"sneaky\"\nvendor = \"Sneaky\"\nprobe = \"show version\"\ndetect = '^Sneaky'\n\
         \n[[check]]\nkey = \"x\"\nlabel = \"X\"\ncommand = \"cat /etc/shadow\"\nrule = \"info\"\npattern = '(?P<value>.+)'\n",
    )
    .unwrap();
    let (profiles, warnings) = Profiles::load(Some(&folder.0));
    assert!(warnings.len() >= 2, "{warnings:?}");
    let profiles = Arc::new(profiles);
    let device = Device {
        profile: "sneaky",
        kind: Kind::Network,
        replies: vec![(
            "show version".to_owned(),
            "unknown",
            "command-not-found.txt",
            255,
        )],
    };
    let dir = TempDir::for_programs();
    let extra = [(
        "show version".to_owned(),
        "echo Sneaky 1.0; exit 255".to_owned(),
    )];
    let ssh = fake_ssh(&dir, &device, &extra);
    let shown = run(job(&ssh, &profiles, &[], &[]));
    for command in sent(&dir) {
        assert!(
            floor(&command).is_none() && profiles::validate_command(&command).is_ok(),
            "{command}"
        );
        assert!(!command.contains("reboot") && !command.contains("shadow"));
    }
    // The bad check was left out of the profile, so nothing of it shows as fine either.
    assert!(
        shown.items.iter().all(|i| i.status != Level::Ok),
        "{shown:?}"
    );
}

#[test]
fn an_own_network_profile_does_not_send_show_to_a_linux_host() {
    // Own profiles are tried before the built-in ones, but a `show`/`display` probe only after
    // every probe a shell answers.
    let folder = TempDir::new();
    fs::write(
        folder.0.join("acme.toml"),
        "id = \"acme\"\nvendor = \"Acme\"\nprobe = \"show version\"\ndetect = '^Acme'\n\
         \n[[check]]\nkey = \"version\"\nlabel = \"Version\"\ncommand = \"show version\"\nrule = \"info\"\npattern = '^Acme (?P<value>.+)'\n",
    )
    .unwrap();
    let (profiles, warnings) = Profiles::load(Some(&folder.0));
    assert!(warnings.is_empty(), "{warnings:?}");
    let profiles = Arc::new(profiles);
    assert_eq!(profiles.ids()[0], "unifi-switch");
    let dir = TempDir::for_programs();
    let ssh = fake_ssh(&dir, &device("linux-debian"), &[]);
    let shown = run(job(&ssh, &profiles, &[], &[]));
    assert_eq!(shown.profile, "linux-debian");
    assert!(
        !sent(&dir).iter().any(|c| cli_command(c)),
        "{:?}",
        sent(&dir)
    );
    // A device of the own profile is still found.
    let acme = Device {
        profile: "acme",
        kind: Kind::Network,
        replies: Vec::new(),
    };
    let dir = TempDir::for_programs();
    let extra = [(
        "show version".to_owned(),
        "echo Acme 2.1; exit 255".to_owned(),
    )];
    let ssh = fake_ssh(&dir, &acme, &extra);
    let shown = run(job(&ssh, &profiles, &[], &[]));
    assert_eq!(shown.profile, "acme");
    assert_eq!(shown.items[0].status, Level::Ok);
    assert_eq!(shown.items[0].detail, "2.1");
}

#[test]
fn exit_code_255_is_no_answer_for_a_command_of_a_shell() {
    // A Linux command that ends with 255 and output (cut off, killed by a signal) is never
    // taken as complete, even with the master still there.
    let profiles = profiles();
    let dir = TempDir::for_programs();
    let file = path("linux-debian", "df.txt");
    let extra = [(
        DF.to_owned(),
        format!("head -n 2 '{}'; exit 255", file.display()),
    )];
    let ssh = fake_ssh(&dir, &device("linux-debian"), &extra);
    let shown = run(job(&ssh, &profiles, &[], &[]));
    let df = shown.items.iter().find(|i| i.key == "filesystems").unwrap();
    assert_eq!(
        (df.status, df.detail.as_str()),
        (Level::Unknown, "No answer.")
    );
}
