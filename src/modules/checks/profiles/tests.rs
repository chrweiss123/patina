// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the check profiles with recorded (invented) device outputs from
//! `testdata/checks/<profile>/`: detection, every check of every built-in profile, unsupported
//! versions, broken, empty, timed-out and huge outputs, hostile user profiles, the command
//! rule and the enhancement issue.

use super::*;
use crate::test_dir::TempDir;

fn fixture(profile: &str, name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/checks")
        .join(profile)
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// The output of a Linux command (exit code 0).
fn ok(text: &str) -> CommandOutput {
    CommandOutput {
        stdout: text.to_owned(),
        exit: Some(0),
        timed_out: false,
    }
}

/// The output of a network device (no exit code).
pub(super) fn net(text: &str) -> CommandOutput {
    CommandOutput {
        stdout: text.to_owned(),
        exit: None,
        timed_out: false,
    }
}

fn exit(text: &str, code: i32) -> CommandOutput {
    CommandOutput {
        stdout: text.to_owned(),
        exit: Some(code),
        timed_out: false,
    }
}

fn timed_out() -> CommandOutput {
    CommandOutput {
        stdout: String::new(),
        exit: None,
        timed_out: true,
    }
}

/// Whether the own profile `ops-day` (probe `show version`) is tried first of all the profiles
/// with a `show`/`display` probe, after those a shell answers.
fn first_with_show(profiles: &Profiles) -> bool {
    let ids = profiles.ids();
    let at = |id: &str| ids.iter().position(|i| i == id);
    at("ops-day").is_some() && at("ops-day") == at("linux").map(|linux| linux + 1)
}

/// The status of a report's items that needs the most attention.
fn worst(report: &Report) -> Status {
    report
        .items
        .iter()
        .map(|item| item.status)
        .max_by_key(|status| status.rank())
        .unwrap_or(Status::Unknown)
}

fn built_in() -> Profiles {
    let (profiles, warnings) = Profiles::load(None);
    assert!(warnings.is_empty(), "{warnings:#?}");
    profiles
}

/// Outputs for all probe commands: the given ones, an error for the others (as a device that
/// does not know the command answers).
fn probes(profiles: &Profiles, answers: &[(&str, CommandOutput)]) -> Vec<(String, CommandOutput)> {
    profiles
        .probe_commands()
        .into_iter()
        .map(|command| {
            let output = answers
                .iter()
                .find(|(c, _)| *c == command)
                .map(|(_, output)| output.clone())
                .unwrap_or_else(|| exit("error: unknown command", 127));
            (command, output)
        })
        .collect()
}

fn detected(profiles: &Profiles, answers: &[(&str, CommandOutput)]) -> Detected {
    profiles.detect(&probes(profiles, answers))
}

fn profile(id: &str, version: Option<&str>) -> Detected {
    Detected::Profile {
        id: id.to_owned(),
        version: version.map(str::to_owned),
    }
}

fn unsupported(detected: Detected) -> Unsupported {
    match detected {
        Detected::Unsupported(unsupported) => unsupported,
        other => panic!("expected unsupported, got {other:?}"),
    }
}

/// Evaluates profile `id` with outputs for its commands.
fn report(profiles: &Profiles, id: &str, outputs: &[(&str, CommandOutput)]) -> Report {
    let outputs: Vec<(String, CommandOutput)> = outputs
        .iter()
        .map(|(command, output)| ((*command).to_owned(), output.clone()))
        .collect();
    profiles.evaluate(id, &outputs)
}

fn item<'a>(report: &'a Report, key: &str) -> &'a Item {
    report
        .items
        .iter()
        .find(|item| item.key == key)
        .unwrap_or_else(|| panic!("no item {key} in {report:#?}"))
}

#[track_caller]
fn expect(report: &Report, key: &str, status: Status, detail: &str) {
    let item = item(report, key);
    assert_eq!(item.status, status, "{item:?}");
    assert!(
        item.detail.contains(detail),
        "{item:?} should contain {detail:?}"
    );
}

const WRAPPER: &str = "/opt/vyatta/bin/vyatta-op-cmd-wrapper";

fn wrapped(command: &str) -> String {
    format!("{WRAPPER} {command}")
}

// ----- the built-in profiles -----

#[test]
fn the_built_in_profiles_load_cleanly_with_valid_commands() {
    let profiles = built_in();
    assert_eq!(
        profiles.ids(),
        [
            "unifi-switch",
            "vyos",
            "unifi-gateway",
            "linux-debian",
            "linux-rhel",
            "linux",
            "junos",
            "cisco-nxos",
            "cisco-ios",
            "aruba-cx",
            "aruba-aoss",
            "hpe-comware"
        ]
    );
    assert_eq!(
        profiles.probe_commands(),
        [
            "cat /etc/version".to_owned(),
            wrapped("show version"),
            "cat /etc/os-release".to_owned(),
            "show version".to_owned(),
            "display version".to_owned()
        ]
    );
    for profile in &profiles.list {
        assert!(validate_command(&profile.probe).is_ok());
        assert!(!profile.checks.is_empty(), "{}", profile.id);
        for check in &profile.checks {
            assert_eq!(
                validate_command(&check.command),
                Ok(()),
                "{}",
                check.command
            );
        }
        // Every network profile checks interfaces, errors, uptime and version.
        if !profile.id.starts_with("linux") {
            for key in ["interface-errors", "uptime", "version"] {
                assert!(
                    profile.checks.iter().any(|c| c.key == key),
                    "{} lacks {key}",
                    profile.id
                );
            }
        }
    }
    let keys: Vec<String> = profiles
        .checks("linux-debian")
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    assert_eq!(
        keys,
        [
            "failed-units",
            "load",
            "filesystems",
            "last-reboot",
            "updates"
        ]
    );
    assert!(profiles.checks("nope").is_empty());
    // Only enabled checks, each command once.
    let commands = profiles.commands("cisco-ios", &|key| key != "interface-errors");
    assert_eq!(commands, ["show ip interface brief", "show version"]);
    assert!(profiles.commands("cisco-ios", &|_| false).is_empty());
}

#[test]
fn debian_and_ubuntu_hosts_are_checked() {
    let profiles = built_in();
    let os = ok(&fixture("linux-debian", "os-release.txt"));
    let probes = [
        (
            "cat /etc/version",
            exit("cat: /etc/version: No such file or directory", 1),
        ),
        ("cat /etc/os-release", os),
    ];
    assert_eq!(
        detected(&profiles, &probes),
        profile("linux-debian", Some("12"))
    );
    let ubuntu = [(
        "cat /etc/os-release",
        ok(&fixture("linux-debian", "os-release-ubuntu.txt")),
    )];
    assert_eq!(
        detected(&profiles, &ubuntu),
        profile("linux-debian", Some("24.04"))
    );

    let r = report(
        &profiles,
        "linux-debian",
        &[
            (
                "systemctl --failed --no-legend --plain --no-pager",
                ok(&fixture("linux-debian", "systemctl-failed.txt")),
            ),
            (
                "cat /proc/loadavg /proc/cpuinfo",
                ok(&fixture("linux-debian", "loadavg-cpuinfo.txt")),
            ),
            (
                "df -P -l -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs",
                ok(&fixture("linux-debian", "df.txt")),
            ),
            (
                "cat /proc/uptime",
                ok(&fixture("linux-debian", "uptime.txt")),
            ),
            (
                "apt list --upgradable",
                ok(&fixture("linux-debian", "apt-upgradable.txt")),
            ),
        ],
    );
    assert_eq!(r.profile, "linux-debian");
    assert_eq!(r.vendor, "Debian / Ubuntu");
    assert_eq!(r.items.len(), 5);
    expect(
        &r,
        "failed-units",
        Status::Bad,
        "2 found: backup-ops-day.service, nfs-mount-archive.mount",
    );
    // 0.74 over 4 processors.
    expect(&r, "load", Status::Ok, "per CPU");
    assert!(
        item(&r, "load").detail.starts_with("0.18"),
        "{:?}",
        item(&r, "load")
    );
    expect(
        &r,
        "filesystems",
        Status::Bad,
        "/var/log: 97 %, /srv/data: 94 %",
    );
    expect(&r, "last-reboot", Status::Ok, "12.67 days ago");
    expect(
        &r,
        "updates",
        Status::Warn,
        "3 found: libssl3, openssl, tzdata",
    );
    assert_eq!(item(&r, "failed-units").label, "Failed units");
    assert_eq!(worst(&r), Status::Bad);

    let r = report(
        &profiles,
        "linux-debian",
        &[
            (
                "systemctl --failed --no-legend --plain --no-pager",
                ok(&fixture("linux-debian", "systemctl-none.txt")),
            ),
            (
                "df -P -l -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs",
                ok(&fixture("linux-debian", "df-de.txt")),
            ),
            (
                "cat /proc/uptime",
                ok(&fixture("linux-debian", "uptime-fresh.txt")),
            ),
            (
                "apt list --upgradable",
                ok(&fixture("linux-debian", "apt-none.txt")),
            ),
        ],
    );
    // The load check was not run (disabled): no item.
    assert_eq!(r.items.len(), 4);
    expect(&r, "failed-units", Status::Ok, "None found.");
    // A German df header is read the same way.
    expect(
        &r,
        "filesystems",
        Status::Ok,
        "2 checked, the highest: /: 39 %",
    );
    expect(&r, "last-reboot", Status::Warn, "0.04 days ago");
    expect(&r, "updates", Status::Ok, "None found.");
    assert_eq!(worst(&r), Status::Warn);
}

#[test]
fn red_hat_hosts_read_dnf_exit_code_100_as_success() {
    let profiles = built_in();
    let probes = [(
        "cat /etc/os-release",
        ok(&fixture("linux-rhel", "os-release.txt")),
    )];
    assert_eq!(
        detected(&profiles, &probes),
        profile("linux-rhel", Some("9.4"))
    );
    let updates = fixture("linux-rhel", "dnf-check-update.txt");
    let r = report(
        &profiles,
        "linux-rhel",
        &[("dnf -C -q check-update", exit(&updates, 100))],
    );
    expect(
        &r,
        "updates",
        Status::Warn,
        "3 found: kernel, kernel-core, python3-urllib3",
    );
    let r = report(
        &profiles,
        "linux-rhel",
        &[("dnf -C -q check-update", ok(""))],
    );
    expect(&r, "updates", Status::Ok, "None found.");
    let r = report(
        &profiles,
        "linux-rhel",
        &[(
            "dnf -C -q check-update",
            exit("Error: Cache-only enabled but no cache", 1),
        )],
    );
    expect(&r, "updates", Status::Unknown, "exit code 1");
}

#[test]
fn any_other_linux_gets_the_general_profile() {
    let profiles = built_in();
    let probes = [(
        "cat /etc/os-release",
        ok(&fixture("linux", "os-release-arch.txt")),
    )];
    assert_eq!(detected(&profiles, &probes), profile("linux", None));
    assert!(profiles
        .checks("linux")
        .iter()
        .all(|(key, _)| key != "updates"));
}

#[test]
fn junos_devices_are_checked() {
    let profiles = built_in();
    let probes = [("show version", net(&fixture("junos", "show-version.txt")))];
    assert_eq!(
        detected(&profiles, &probes),
        profile("junos", Some("21.4R3-S5.4"))
    );
    let old = [(
        "show version",
        net(&fixture("junos", "show-version-old.txt")),
    )];
    let u = unsupported(detected(&profiles, &old));
    assert_eq!(u.vendor.as_deref(), Some("Juniper Junos"));
    assert_eq!(u.version.as_deref(), Some("12.3R12.4"));
    assert!(u.reason.contains("15.1 – 25"), "{u:?}");

    let r = report(
        &profiles,
        "junos",
        &[
            (
                "show interfaces terse",
                net(&fixture("junos", "show-interfaces-terse.txt")),
            ),
            (
                "show interfaces statistics",
                net(&fixture("junos", "show-interfaces-statistics.txt")),
            ),
            (
                "show system uptime",
                net(&fixture("junos", "show-system-uptime.txt")),
            ),
            ("show version", net(&fixture("junos", "show-version.txt"))),
        ],
    );
    assert_eq!(r.version.as_deref(), Some("21.4R3-S5.4"));
    expect(&r, "interfaces", Status::Bad, "2 found: ge-0/0/1, ae1");
    expect(
        &r,
        "interface-errors",
        Status::Bad,
        "xe-0/2/0: 23456 errors, ge-0/0/1: 127 errors",
    );
    expect(&r, "uptime", Status::Ok, "12w3d 04:45");
    expect(&r, "version", Status::Ok, "21.4R3-S5.4");
    let r = report(
        &profiles,
        "junos",
        &[(
            "show system uptime",
            net(&fixture("junos", "show-system-uptime-fresh.txt")),
        )],
    );
    expect(&r, "uptime", Status::Warn, "02:45");
}

#[test]
fn cisco_ios_and_ios_xe_devices_are_checked() {
    let profiles = built_in();
    let xe = fixture("cisco-ios", "show-version-iosxe.txt");
    let invalid = net(&fixture("cisco-ios", "invalid-input.txt"));
    let probes = [
        ("cat /etc/version", invalid.clone()),
        ("cat /etc/os-release", invalid.clone()),
        ("show version", net(&xe)),
    ];
    assert_eq!(
        detected(&profiles, &probes),
        profile("cisco-ios", Some("17.9.4a"))
    );
    let classic = [(
        "show version",
        net(&fixture("cisco-ios", "show-version-ios.txt")),
    )];
    assert_eq!(
        detected(&profiles, &classic),
        profile("cisco-ios", Some("15.2(7)E8"))
    );
    let old = [(
        "show version",
        net(&fixture("cisco-ios", "show-version-ios-old.txt")),
    )];
    let u = unsupported(detected(&profiles, &old));
    assert_eq!(u.version.as_deref(), Some("12.1(22)EA14"));

    let r = report(
        &profiles,
        "cisco-ios",
        &[
            (
                "show ip interface brief",
                net(&fixture("cisco-ios", "show-ip-interface-brief.txt")),
            ),
            (
                "show interfaces",
                net(&fixture("cisco-ios", "show-interfaces.txt")),
            ),
            ("show version", net(&xe)),
        ],
    );
    expect(
        &r,
        "interfaces",
        Status::Bad,
        "3 found: Vlan200, GigabitEthernet0/0, GigabitEthernet1/0/2",
    );
    expect(
        &r,
        "interface-errors",
        Status::Warn,
        "GigabitEthernet1/0/3: 153 errors",
    );
    expect(
        &r,
        "uptime",
        Status::Ok,
        "12 weeks, 3 days, 4 hours, 45 minutes",
    );
    expect(&r, "version", Status::Ok, "17.9.4a");
    let r = report(
        &profiles,
        "cisco-ios",
        &[(
            "show version",
            net(&fixture("cisco-ios", "show-version-ios.txt")),
        )],
    );
    expect(&r, "uptime", Status::Warn, "3 hours, 12 minutes");
    // An error instead of the table is not "no interface down".
    let r = report(
        &profiles,
        "cisco-ios",
        &[("show ip interface brief", invalid)],
    );
    expect(&r, "interfaces", Status::Unknown, "not understood");
}

#[test]
fn cisco_nxos_devices_are_checked() {
    let profiles = built_in();
    let probes = [(
        "show version",
        net(&fixture("cisco-nxos", "show-version.txt")),
    )];
    assert_eq!(
        detected(&profiles, &probes),
        profile("cisco-nxos", Some("9.3(10)"))
    );
    let seven = [(
        "show version",
        net(&fixture("cisco-nxos", "show-version-7.txt")),
    )];
    assert_eq!(
        detected(&profiles, &seven),
        profile("cisco-nxos", Some("7.0(3)I7(9)"))
    );
    let five = [(
        "show version",
        net(&fixture("cisco-nxos", "show-version-5.txt")),
    )];
    assert_eq!(
        unsupported(detected(&profiles, &five)).version.as_deref(),
        Some("5.2(1)N1(9)")
    );

    let r = report(
        &profiles,
        "cisco-nxos",
        &[
            (
                "show interface brief",
                net(&fixture("cisco-nxos", "show-interface-brief.txt")),
            ),
            (
                "show interface counters errors",
                net(&fixture("cisco-nxos", "show-interface-counters-errors.txt")),
            ),
            (
                "show version",
                net(&fixture("cisco-nxos", "show-version.txt")),
            ),
        ],
    );
    expect(&r, "interfaces", Status::Bad, "2 found: Eth1/3, Eth1/5");
    expect(
        &r,
        "interface-errors",
        Status::Warn,
        "Eth1/2: 124 errors, Po10: 124 errors",
    );
    expect(&r, "uptime", Status::Ok, "85 day(s)");
    expect(&r, "version", Status::Ok, "9.3(10)");
    let r = report(
        &profiles,
        "cisco-nxos",
        &[(
            "show version",
            net(&fixture("cisco-nxos", "show-version-7.txt")),
        )],
    );
    expect(&r, "uptime", Status::Warn, "0 day(s), 2 hour(s)");
}

#[test]
fn aruba_aos_cx_devices_are_checked() {
    let profiles = built_in();
    let probes = [(
        "show version",
        net(&fixture("aruba-cx", "show-version.txt")),
    )];
    assert_eq!(
        detected(&profiles, &probes),
        profile("aruba-cx", Some("FL.10.13.1000"))
    );
    let nine = [(
        "show version",
        net(&fixture("aruba-cx", "show-version-aoscx-9.txt")),
    )];
    let u = unsupported(detected(&profiles, &nine));
    assert_eq!(
        (u.vendor.as_deref(), u.version.as_deref()),
        (Some("Aruba AOS-CX"), Some("TL.09.10.0040"))
    );

    let r = report(
        &profiles,
        "aruba-cx",
        &[
            (
                "show interface brief",
                net(&fixture("aruba-cx", "show-interface-brief.txt")),
            ),
            (
                "show interface",
                net(&fixture("aruba-cx", "show-interface.txt")),
            ),
            ("show system", net(&fixture("aruba-cx", "show-system.txt"))),
            (
                "show version",
                net(&fixture("aruba-cx", "show-version.txt")),
            ),
        ],
    );
    expect(&r, "interfaces", Status::Bad, "1 found: 1/1/2");
    expect(&r, "interface-errors", Status::Warn, "1/1/2: 450 errors");
    expect(&r, "uptime", Status::Ok, "12 days, 4 hours, 45 minutes");
    expect(&r, "version", Status::Ok, "FL.10.13.1000");
}

#[test]
fn aruba_aos_s_devices_are_checked() {
    let profiles = built_in();
    let probes = [(
        "show version",
        net(&fixture("aruba-aoss", "show-version.txt")),
    )];
    assert_eq!(
        detected(&profiles, &probes),
        profile("aruba-aoss", Some("WC.16.11.0012"))
    );
    let old = [(
        "show version",
        net(&fixture("aruba-aoss", "show-version-15.txt")),
    )];
    assert_eq!(
        unsupported(detected(&profiles, &old)).version.as_deref(),
        Some("YA.15.18.0013")
    );

    let r = report(
        &profiles,
        "aruba-aoss",
        &[
            (
                "show interfaces brief",
                net(&fixture("aruba-aoss", "show-interfaces-brief.txt")),
            ),
            (
                "show interfaces",
                net(&fixture("aruba-aoss", "show-interfaces.txt")),
            ),
            (
                "show system",
                net(&fixture("aruba-aoss", "show-system.txt")),
            ),
            (
                "show version",
                net(&fixture("aruba-aoss", "show-version.txt")),
            ),
        ],
    );
    expect(&r, "interfaces", Status::Bad, "2 found: 2, 4");
    // Thousands separators are read.
    expect(
        &r,
        "interface-errors",
        Status::Bad,
        "4: 12345 errors, 49: 150 errors",
    );
    expect(&r, "uptime", Status::Ok, "85 days");
    expect(&r, "version", Status::Ok, "WC.16.11.0012");
}

#[test]
fn hpe_comware_devices_are_checked() {
    let profiles = built_in();
    let probes = [(
        "display version",
        net(&fixture("hpe-comware", "display-version.txt")),
    )];
    assert_eq!(
        detected(&profiles, &probes),
        profile("hpe-comware", Some("7.1.070"))
    );
    let five = [(
        "display version",
        net(&fixture("hpe-comware", "display-version-5.txt")),
    )];
    assert_eq!(
        unsupported(detected(&profiles, &five)).version.as_deref(),
        Some("5.20.105")
    );

    let r = report(
        &profiles,
        "hpe-comware",
        &[
            (
                "display interface brief",
                net(&fixture("hpe-comware", "display-interface-brief.txt")),
            ),
            (
                "display interface",
                net(&fixture("hpe-comware", "display-interface.txt")),
            ),
            (
                "display version",
                net(&fixture("hpe-comware", "display-version.txt")),
            ),
        ],
    );
    expect(&r, "interfaces", Status::Bad, "1 found: XGE1/0/2");
    expect(
        &r,
        "interface-errors",
        Status::Ok,
        "2 checked, the highest: Ten-GigabitEthernet1/0/1: 3 errors",
    );
    expect(&r, "uptime", Status::Ok, "0 weeks, 12 days");
    expect(&r, "version", Status::Ok, "7.1.070, Release 6728P22");
}

#[test]
fn vyos_routers_are_checked_through_the_wrapper() {
    let profiles = built_in();
    let probe = wrapped("show version");
    let probes = [(probe.as_str(), ok(&fixture("vyos", "show-version.txt")))];
    assert_eq!(detected(&profiles, &probes), profile("vyos", Some("1.4.0")));
    let old = [(probe.as_str(), ok(&fixture("vyos", "show-version-1.2.txt")))];
    assert_eq!(
        unsupported(detected(&profiles, &old)).version.as_deref(),
        Some("1.2.9-S1")
    );

    let interfaces = wrapped("show interfaces");
    let version = wrapped("show version");
    let r = report(
        &profiles,
        "vyos",
        &[
            (&interfaces, ok(&fixture("vyos", "show-interfaces.txt"))),
            (
                "cat /proc/net/dev",
                ok(&fixture("vyos", "proc-net-dev.txt")),
            ),
            ("cat /proc/uptime", ok(&fixture("vyos", "uptime.txt"))),
            (&version, ok(&fixture("vyos", "show-version.txt"))),
        ],
    );
    expect(&r, "interfaces", Status::Bad, "1 found: eth1");
    expect(&r, "interface-errors", Status::Warn, "eth1: 150 errors");
    expect(&r, "uptime", Status::Ok, "60 days ago");
    expect(&r, "version", Status::Ok, "1.4.0");
    assert_eq!(item(&r, "uptime").label, "Last reboot");
}

#[test]
fn unifi_gateways_and_switches_are_checked() {
    let profiles = built_in();
    let probe = wrapped("show version");
    let gateway = [
        (
            "cat /etc/version",
            ok(&fixture("unifi-gateway", "etc-version.txt")),
        ),
        (
            probe.as_str(),
            ok(&fixture("unifi-gateway", "show-version.txt")),
        ),
    ];
    assert_eq!(
        detected(&profiles, &gateway),
        profile("unifi-gateway", Some("4.4.57"))
    );
    let interfaces = wrapped("show interfaces");
    let r = report(
        &profiles,
        "unifi-gateway",
        &[(
            &interfaces,
            ok(&fixture("unifi-gateway", "show-interfaces.txt")),
        )],
    );
    expect(&r, "interfaces", Status::Bad, "1 found: eth2");

    // A switch is recognised by the first probe alone.
    let switch = vec![(
        "cat /etc/version".to_owned(),
        ok(&fixture("unifi-switch", "etc-version.txt")),
    )];
    assert_eq!(
        profiles.detect(&switch),
        profile("unifi-switch", Some("6.5.59"))
    );
    let old = [(
        "cat /etc/version",
        ok(&fixture("unifi-switch", "etc-version-old.txt")),
    )];
    assert_eq!(
        unsupported(detected(&profiles, &old)).version.as_deref(),
        Some("3.9.27")
    );
    let r = report(
        &profiles,
        "unifi-switch",
        &[
            (
                "cat /proc/loadavg /proc/cpuinfo",
                ok(&fixture("unifi-switch", "loadavg-cpuinfo.txt")),
            ),
            (
                "cat /proc/net/dev",
                ok(&fixture("unifi-switch", "proc-net-dev.txt")),
            ),
            (
                "cat /proc/uptime",
                ok(&fixture("unifi-switch", "uptime.txt")),
            ),
            (
                "cat /etc/version",
                ok(&fixture("unifi-switch", "etc-version.txt")),
            ),
        ],
    );
    expect(&r, "load", Status::Warn, "1.3 per CPU");
    expect(&r, "interface-errors", Status::Ok, "2 checked");
    expect(&r, "uptime", Status::Warn, "0.5 days ago");
    expect(&r, "version", Status::Ok, "6.5.59");
    assert_eq!(r.version.as_deref(), Some("6.5.59"));
}

// ----- detection -----

#[test]
fn an_unknown_device_is_unsupported_with_a_vendor_from_a_fixed_list() {
    let profiles = built_in();
    let invalid = net("% Invalid input detected at '^' marker.");
    let arista = fixture("unknown", "arista-show-version.txt");
    let probes = [
        ("cat /etc/version", invalid.clone()),
        ("cat /etc/os-release", invalid.clone()),
        ("show version", net(&arista)),
        ("display version", invalid),
    ];
    let u = unsupported(detected(&profiles, &probes));
    assert_eq!(u.vendor.as_deref(), Some("Arista EOS"));
    assert_eq!(u.version.as_deref(), Some("4.30.1F"));
    assert!(u.reason.contains("No check profile"), "{u:?}");

    // Nothing Patina knows: no vendor, no version.
    let probes = [(
        "show version",
        net("Welcome to the ops-day appliance\nrelease 2"),
    )];
    let u = unsupported(detected(&profiles, &probes));
    assert_eq!((u.vendor, u.version), (None, None));
}

#[test]
fn a_device_that_does_not_answer_is_unsupported() {
    let profiles = built_in();
    let all: Vec<(String, CommandOutput)> = profiles
        .probe_commands()
        .into_iter()
        .map(|command| (command, timed_out()))
        .collect();
    let u = unsupported(profiles.detect(&all));
    assert!(u.reason.contains("did not answer"), "{u:?}");
    let empty: Vec<(String, CommandOutput)> = profiles
        .probe_commands()
        .into_iter()
        .map(|command| (command, net("   \n")))
        .collect();
    assert!(unsupported(profiles.detect(&empty))
        .reason
        .contains("did not answer"));
    assert!(unsupported(profiles.detect(&[]))
        .reason
        .contains("Not all probe"));
}

#[test]
fn detection_with_the_first_probes_only_decides_when_it_is_certain() {
    let profiles = built_in();
    let debian = ok(&fixture("linux-debian", "os-release.txt"));
    // The VyOS probe has not run yet: a VyOS router could still say Debian in os-release.
    let partial = vec![
        ("cat /etc/version".to_owned(), exit("", 1)),
        ("cat /etc/os-release".to_owned(), debian.clone()),
    ];
    assert!(matches!(
        profiles.detect(&partial),
        Detected::Unsupported(_)
    ));
    let partial = vec![
        ("cat /etc/version".to_owned(), exit("", 1)),
        (wrapped("show version"), exit("not found", 127)),
        ("cat /etc/os-release".to_owned(), debian),
    ];
    assert_eq!(
        profiles.detect(&partial),
        profile("linux-debian", Some("12"))
    );
    // A timed-out probe does not match, the next profiles are tried.
    let mut outputs = probes(
        &profiles,
        &[("show version", net(&fixture("junos", "show-version.txt")))],
    );
    outputs[0].1 = timed_out();
    assert_eq!(
        profiles.detect(&outputs),
        profile("junos", Some("21.4R3-S5.4"))
    );
}

#[test]
fn a_version_that_looks_like_host_data_is_not_taken() {
    let profiles = built_in();
    // A version line that holds an address or a host name instead of a version.
    for fake in [
        "Junos: 192.0.2.1",
        "Junos: sw-core-1.example.net",
        "Junos: 2001:db8::1",
    ] {
        let probes = [("show version", net(fake))];
        let u = unsupported(detected(&profiles, &probes));
        assert_eq!(u.version, None, "{fake}");
        assert!(u.reason.contains("not recognised"), "{u:?}");
    }
}

#[test]
fn versions_are_compared_number_by_number() {
    use format::parse_version;
    assert_eq!(parse_version("15.2(7)E8"), Some(vec![15, 2, 7, 8]));
    assert_eq!(parse_version("FL.10.13.1000"), Some(vec![10, 13, 1000]));
    assert_eq!(parse_version("v4.4.57"), Some(vec![4, 4, 57]));
    assert_eq!(parse_version("17.09.04a"), Some(vec![17, 9, 4]));
    assert_eq!(parse_version("none"), None);
    assert_eq!(parse_version(&"9".repeat(40)), Some(vec![u64::MAX]));
    assert_eq!(
        parse_version("1.2.3.4.5.6.7.8.9.10").map(|v| v.len()),
        Some(8)
    );
    let text = "id = \"t\"\nvendor = \"T\"\nprobe = \"show version\"\ndetect = 'x'\n\
                min_version = \"12.2\"\nmax_version = \"17\"\n";
    let (p, _) = format::parse(text).unwrap();
    for (version, supported) in [
        ("12.2", true),
        ("12.1.99", false),
        ("15.2.7", true),
        ("17.9.4", true),
        ("17", true),
        ("18.1", false),
    ] {
        assert_eq!(
            p.supports(&parse_version(version).unwrap()),
            supported,
            "{version}"
        );
    }
    let text = "id = \"t\"\nvendor = \"T\"\nprobe = \"show version\"\ndetect = 'x'\n\
                versions = [\"7.0\", \"9.3\"]\n";
    let (p, _) = format::parse(text).unwrap();
    assert!(p.supports(&[9, 3, 10]));
    assert!(p.supports(&[7, 0, 3, 7]));
    assert!(!p.supports(&[9, 2]));
    assert!(!p.supports(&[9]));
    assert_eq!(p.range_text, "7.0, 9.3");
}

// ----- untrusted output -----

#[test]
fn broken_empty_and_timed_out_outputs_give_unknown() {
    let profiles = built_in();
    let commands = profiles.commands("junos", &|_| true);
    for output in [
        timed_out(),
        net(""),
        net("\n\n  \n"),
        net("error: syntax error, expecting <command>: frobnicate"),
        net("\u{0}\u{1}\u{1b}[31m\u{fffd}\u{202e}garbage"),
    ] {
        let outputs: Vec<(String, CommandOutput)> = commands
            .iter()
            .map(|c| (c.clone(), output.clone()))
            .collect();
        let r = profiles.evaluate("junos", &outputs);
        assert_eq!(r.items.len(), 4);
        for item in &r.items {
            assert_eq!(item.status, Status::Unknown, "{item:?} for {output:?}");
            assert!(!item.detail.chars().any(crate::cleantext::is_hidden));
        }
    }
    // A failing Linux command is unknown, not "nothing failed".
    let r = report(
        &profiles,
        "linux",
        &[(
            "systemctl --failed --no-legend --plain --no-pager",
            exit("bash: systemctl: command not found", 127),
        )],
    );
    expect(&r, "failed-units", Status::Unknown, "exit code 127");
    // An empty answer to a count without an expected header is fine (nothing failed).
    let r = report(
        &profiles,
        "linux",
        &[("systemctl --failed --no-legend --plain --no-pager", ok(""))],
    );
    expect(&r, "failed-units", Status::Ok, "None found.");
    // An unknown profile.
    let r = profiles.evaluate("gone", &[]);
    assert!(r.items.is_empty());
    assert!(r.unsupported.is_some());
}

#[test]
fn huge_and_hostile_outputs_are_bounded() {
    let profiles = built_in();
    // Megabytes of failed units, very long lines and a line without end.
    let mut huge = String::new();
    for i in 0..200_000 {
        huge.push_str(&format!("unit-{i}.service loaded failed failed x\n"));
    }
    huge.push_str(&"x".repeat(5 << 20));
    let started = std::time::Instant::now();
    let r = report(
        &profiles,
        "linux",
        &[(
            "systemctl --failed --no-legend --plain --no-pager",
            ok(&huge),
        )],
    );
    let unit = item(&r, "failed-units");
    // Only the first lines are read (an unoptimised test build may run out of time on them
    // instead), the detail is short.
    assert!(
        (unit.status == Status::Bad
            && unit
                .detail
                .starts_with(&format!("{} found", rules::MAX_LINES)))
            || (unit.status == Status::Unknown && unit.detail.contains("too long")),
        "{unit:?}"
    );
    assert!(unit.detail.chars().count() <= rules::MAX_DETAIL_CHARS + 1);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));

    // Numbers that are no numbers.
    let r = report(
        &profiles,
        "linux",
        &[
            (
                "cat /proc/uptime",
                ok("99999999999999999999999999999999999999999 1\n"),
            ),
            (
                "df -P -l -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs",
                ok("/dev/x 1 1 1 99999999999999999999999999999999999999999% /\n"),
            ),
        ],
    );
    expect(&r, "last-reboot", Status::Unknown, "not found");
    expect(&r, "filesystems", Status::Unknown, "not found");
    // Many distinct names in an each rule.
    let mut many = String::new();
    for i in 0..4500 {
        many.push_str(&format!("/dev/x{i} 10 5 5 50% /m{i}\n"));
    }
    let r = report(
        &profiles,
        "linux",
        &[(
            "df -P -l -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs",
            ok(&many),
        )],
    );
    // Names beyond the limit are not graded: not "all good".
    expect(&r, "filesystems", Status::Unknown, "4096 checked");
    expect(&r, "filesystems", Status::Unknown, "only the first part");
    // Host names and control characters in names are cleaned and cut.
    let r = report(
        &profiles,
        "linux",
        &[(
            "systemctl --failed --no-legend --plain --no-pager",
            ok(&format!("{}.service x\n", "a\u{202e}".repeat(500))),
        )],
    );
    let detail = &item(&r, "failed-units").detail;
    assert!(
        !detail.contains('\u{202e}') && detail.chars().count() < 80,
        "{detail}"
    );
}

#[test]
fn numbers_are_shown_in_the_users_language() {
    let profiles = built_in();
    crate::i18n::set_language(crate::i18n::Lang::De);
    let r = report(
        &profiles,
        "linux-debian",
        &[
            (
                "cat /proc/uptime",
                ok(&fixture("linux-debian", "uptime.txt")),
            ),
            (
                "apt list --upgradable",
                ok(&fixture("linux-debian", "apt-upgradable.txt")),
            ),
        ],
    );
    crate::i18n::set_language(crate::i18n::Lang::En);
    let reboot = item(&r, "last-reboot");
    assert_eq!(reboot.label, "Letzter Neustart");
    assert_eq!(reboot.detail, "vor 12,67 Tagen");
    expect(
        &r,
        "updates",
        Status::Warn,
        "3 gefunden: libssl3, openssl, tzdata",
    );
}

// ----- user profiles -----

const MINIMAL: &str = "id = \"ops-day\"\nvendor = \"Ops Day OS\"\nprobe = \"show version\"\n\
                       detect = '^OpsDay OS (?P<version>[0-9.]+)'\n";

fn load_dir(files: &[(&str, &str)]) -> (Profiles, Vec<String>, TempDir) {
    let dir = TempDir::sub("check-profiles");
    for (name, text) in files {
        std::fs::write(dir.0.join(name), text).unwrap();
    }
    let (profiles, warnings) = Profiles::load(Some(&dir.0));
    (profiles, warnings, dir)
}

#[test]
fn a_user_profile_adds_a_device_and_comes_first() {
    let text = format!(
        "{MINIMAL}\n[[check]]\nkey = \"ports\"\nlabel = \"Ports\"\ncommand = \"show interfaces brief\"\n\
         rule = \"count\"\npattern = '^(?P<name>p[0-9]+) down'\nexpect = '^Port'\nwarn = 1\nbad = 3\n"
    );
    let (profiles, warnings, _dir) = load_dir(&[("ops.toml", &text), ("notes.txt", "x")]);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(first_with_show(&profiles), "{:?}", profiles.ids());
    // Its probe is that of Junos and the other `show version` devices.
    assert_eq!(profiles.probe_commands(), built_in().probe_commands());
    let probes = [("show version", net("OpsDay OS 3.1\n"))];
    assert_eq!(
        detected(&profiles, &probes),
        profile("ops-day", Some("3.1"))
    );
    let r = report(
        &profiles,
        "ops-day",
        &[(
            "show interfaces brief",
            net("Port State\np1 down\np2 up\np3 down\n"),
        )],
    );
    // The user's own label is shown as written.
    assert_eq!(item(&r, "ports").label, "Ports");
    expect(&r, "ports", Status::Warn, "2 found: p1, p3");
}

#[test]
fn a_user_profile_replaces_a_built_in_one_in_its_place() {
    let text = "id = \"junos\"\nvendor = \"Juniper (site)\"\nprobe = \"show version\"\n\
                detect = '^Junos: '\nversion = '^Junos: (?P<version>\\S+)'\n\n\
                [[check]]\nkey = \"version\"\nlabel = \"Version\"\ncommand = \"show version\"\n\
                rule = \"info\"\npattern = '^Junos: (?P<value>\\S+)'\n";
    let (profiles, warnings, _dir) = load_dir(&[("junos.toml", text)]);
    assert!(warnings.is_empty(), "{warnings:?}");
    let ids = profiles.ids();
    assert_eq!(ids.iter().filter(|id| *id == "junos").count(), 1);
    assert_eq!(ids, built_in().ids());
    // No version range any more: an old Junos is checked.
    let old = [("show version", net("Junos: 12.3R12.4\n"))];
    assert_eq!(
        detected(&profiles, &old),
        profile("junos", Some("12.3R12.4"))
    );
    assert_eq!(profiles.checks("junos").len(), 1);
}

#[test]
fn hostile_user_profiles_are_refused_with_warnings() {
    let bad_commands = [
        "show version; reload",
        "show running-config | include secret",
        "show version && reboot",
        "show version > /tmp/x",
        "show $(reboot)",
        "show `reboot`",
        "configure terminal",
        "conf t",
        "show configuration\nset system host-name x",
        "rm -rf /",
        "cat /etc/shadow",
        "cat /proc/self/environ",
        "cat /proc/../etc/shadow",
        "request system reboot",
        "show clear counters",
        "display current-configuration | include x",
        "systemctl restart sshd",
        "apt update",
        "dnf check-update",
        "ip link set eth0 down",
    ];
    for command in bad_commands {
        let text = format!(
            "{MINIMAL}\n[[check]]\nkey = \"x\"\nlabel = \"X\"\ncommand = \"{}\"\nrule = \"info\"\n\
             pattern = 'x'\n",
            command.replace('\n', "\\n")
        );
        let (profiles, warnings, _dir) = load_dir(&[("bad.toml", &text)]);
        // The profile loads, the check does not.
        assert!(profiles.checks("ops-day").is_empty(), "{command}");
        assert_eq!(warnings.len(), 1, "{command}: {warnings:?}");
        assert!(
            warnings[0].starts_with("check-profiles/bad.toml: line 6: This check cannot be used")
        );
        // A bad probe makes the whole profile unusable.
        let text = MINIMAL.replace("show version", &command.replace('\n', "\\n"));
        let (profiles, warnings, _dir) = load_dir(&[("bad.toml", &text)]);
        assert!(!profiles.ids().contains(&"ops-day".to_owned()), "{command}");
        assert!(
            warnings[0].contains("the profile is not used"),
            "{warnings:?}"
        );
    }
}

#[test]
fn broken_huge_and_strange_files_do_not_stop_the_others() {
    let mut huge = MINIMAL.to_owned();
    huge.push_str(&format!("# {}\n", "x".repeat(MAX_FILE_BYTES as usize)));
    let broken = "id = \"broken\nvendor = [\n[[check\n= = =\n";
    let no_detect = "id = \"nodetect\"\nvendor = \"X\"\nprobe = \"show version\"\n";
    let bad_regex = MINIMAL.replace("^OpsDay OS (?P<version>[0-9.]+)", "(unclosed");
    let complex = MINIMAL.replace("^OpsDay OS (?P<version>[0-9.]+)", "\\w{200}{200}");
    let long_pattern = MINIMAL.replace("^OpsDay OS (?P<version>[0-9.]+)", &"a".repeat(1000));
    let bad_id = MINIMAL.replace("ops-day", "../../etc");
    let bad_version = format!("{MINIMAL}min_version = \"latest\"\n");
    let (profiles, warnings, dir) = load_dir(&[
        ("a-huge.toml", &huge),
        ("b-broken.toml", broken),
        ("c-nodetect.toml", no_detect),
        ("d-regex.toml", &bad_regex),
        ("e-complex.toml", &complex),
        ("f-long.toml", &long_pattern),
        ("g-id.toml", &bad_id),
        ("h-version.toml", &bad_version),
        ("z-good.toml", MINIMAL),
    ]);
    std::fs::write(dir.0.join("i-binary.toml"), [0xff, 0xfe, 0x00, 0x01]).unwrap();
    std::fs::create_dir(dir.0.join("j-folder.toml")).unwrap();
    std::fs::write(dir.0.join(".hidden.toml"), "nonsense").unwrap();
    let (profiles2, warnings2) = Profiles::load(Some(&dir.0));
    assert!(first_with_show(&profiles), "{:?}", profiles.ids());
    assert!(first_with_show(&profiles2), "{:?}", profiles2.ids());
    assert_eq!(profiles2.ids().len(), built_in().ids().len() + 1);
    let all = warnings2.join("\n");
    for file in [
        "a-huge.toml: cannot be read",
        "b-broken.toml: the profile is not used",
        "c-nodetect.toml: the profile is not used: “detect” is missing.",
        "d-regex.toml: the profile is not used",
        "e-complex.toml: the profile is not used",
        "f-long.toml: the profile is not used",
        "g-id.toml: the profile is not used",
        "h-version.toml: the profile is not used",
        "i-binary.toml: cannot be read",
    ] {
        assert!(all.contains(file), "{file} missing in {all}");
    }
    assert!(
        !all.contains("hidden") && !all.contains("j-folder"),
        "{all}"
    );
    assert_eq!(warnings.len() + 1, warnings2.len());
}

#[test]
fn a_fifo_or_a_link_to_a_device_does_not_block_loading() {
    let dir = TempDir::sub("check-profiles");
    let fifo = dir.0.join("fifo.toml");
    let path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a valid, NUL-terminated path; mkfifo only creates the node.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    std::os::unix::fs::symlink("/dev/zero", dir.0.join("zero.toml")).unwrap();
    std::fs::write(dir.0.join("real.toml"), MINIMAL).unwrap();
    std::os::unix::fs::symlink(dir.0.join("real.toml"), dir.0.join("linked.toml")).unwrap();
    let (profiles, warnings) = Profiles::load(Some(&dir.0));
    // The link to a profile is read (same id: the second file is not used).
    assert!(first_with_show(&profiles), "{:?}", profiles.ids());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("real.toml: another file already has the id"));
}

#[test]
fn many_files_checks_and_problems_are_capped() {
    let files: Vec<(String, String)> = (0..40)
        .map(|i| {
            (
                format!("p{i:02}.toml"),
                MINIMAL.replace("ops-day", &format!("p{i:02}")),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (profiles, warnings, _dir) = load_dir(&refs);
    assert_eq!(
        profiles.ids().len(),
        built_in().ids().len() + MAX_USER_FILES
    );
    assert!(warnings[0].contains("more than 32 files"), "{warnings:?}");

    let mut text = MINIMAL.to_owned();
    for i in 0..40 {
        text.push_str(&format!(
            "\n[[check]]\nkey = \"c{i}\"\nlabel = \"C\"\ncommand = \"show version\"\n\
             rule = \"info\"\npattern = 'x'\n"
        ));
    }
    for i in 0..30 {
        text.push_str(&format!("junk line {i}\n"));
    }
    let (profiles, warnings, _dir) = load_dir(&[("many.toml", &text)]);
    assert_eq!(profiles.checks("ops-day").len(), format::MAX_CHECKS);
    assert!(warnings.len() <= 14, "{warnings:#?}");
    assert!(
        warnings.last().unwrap().contains("more problems"),
        "{warnings:?}"
    );
}

#[test]
fn check_values_are_checked() {
    let check = |body: &str| -> Vec<String> {
        let text = format!(
            "{MINIMAL}\n[[check]]\nkey = \"k\"\nlabel = \"L\"\ncommand = \"show version\"\n{body}\n"
        );
        format::parse(&text).unwrap().1
    };
    assert!(check("rule = \"info\"\npattern = 'x'").is_empty());
    for (body, problem) in [
        ("rule = \"magic\"\npattern = 'x'", "the rule must be"),
        ("rule = \"value\"\npattern = 'x'", "(?P<value>"),
        ("rule = \"each\"\npattern = '(?P<value>x)'", "(?P<name>"),
        ("rule = \"info\"", "“pattern” is missing"),
        (
            "rule = \"value\"\npattern = '(?P<value>x)'\nwarn = \"high\"",
            "must be a number",
        ),
        (
            "rule = \"value\"\npattern = '(?P<value>x)'\nscale = 0",
            "above 0",
        ),
        ("rule = \"info\"\npattern = 'x'\nlower = 1", "true or false"),
        (
            "rule = \"info\"\npattern = 'x'\nexit = \"zero\"",
            "exit must be",
        ),
        (
            "rule = \"info\"\npattern = 'x'\nexit = 99999999999",
            "exit must be",
        ),
        (
            "rule = \"info\"\npattern = 'x'\ndetail = \"\"",
            "detail must be",
        ),
        ("rule = \"info\"\npattern = 'x'\nexpect = '('", "not valid"),
    ] {
        let warnings = check(body);
        assert_eq!(warnings.len(), 1, "{body}: {warnings:?}");
        assert!(warnings[0].contains(problem), "{body}: {warnings:?}");
    }
    let warnings = check("rule = \"info\"\npattern = 'x'\nmystery = 1");
    assert!(
        warnings[0].contains("Unknown key “mystery”"),
        "{warnings:?}"
    );
    let text = format!(
        "{MINIMAL}\n[[check]]\nkey = \"k\"\nlabel = \"L\"\ncommand = \"show version\"\nrule = \"info\"\n\
         pattern = 'x'\n[[check]]\nkey = \"k\"\nlabel = \"L\"\ncommand = \"show system\"\n\
         rule = \"info\"\npattern = 'x'\n[other]\nkey = 1\n"
    );
    let (profile, warnings) = format::parse(&text).unwrap();
    assert_eq!(profile.checks.len(), 1);
    assert_eq!(warnings.len(), 2, "{warnings:?}");
}

#[test]
fn slow_patterns_stay_within_the_budget() {
    // A pattern that makes a backtracking engine explode runs linearly here.
    let text = format!(
        "{MINIMAL}\n[[check]]\nkey = \"k\"\nlabel = \"L\"\ncommand = \"show interfaces\"\nrule = \"count\"\n\
         pattern = '^(a|aa|a?a?)*(a+)+b$'\n"
    );
    let (profiles, warnings, _dir) = load_dir(&[("slow.toml", &text)]);
    assert!(warnings.is_empty(), "{warnings:?}");
    let line = "a".repeat(2000) + "\n";
    let started = std::time::Instant::now();
    let r = report(
        &profiles,
        "ops-day",
        &[("show interfaces", ok(&line.repeat(5000)))],
    );
    let status = item(&r, "k").status;
    assert!(matches!(status, Status::Ok | Status::Unknown), "{status:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

// ----- the command rule -----

#[test]
fn only_read_only_commands_are_allowed() {
    for good in [
        "show version",
        "show interfaces terse",
        "show ip interface brief",
        "show interface counters errors",
        "display interface brief",
        "show interfaces ge-0/0/1",
        "show interfaces ge-0/0/1.0 extensive",
        "show interface Ethernet1/1 counters errors",
        "display interface Ten-GigabitEthernet1/0/1",
        "show interface 1/1/1",
        "show system uptime",
        "show chassis environment",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper show interfaces",
        "cat /proc/loadavg /proc/cpuinfo",
        "cat /etc/os-release",
        "systemctl --failed --no-legend --plain --no-pager",
        "systemctl is-system-running",
        "df -P -l -x tmpfs -x devtmpfs",
        "df --exclude-type=squashfs -h",
        "uptime -p",
        "uname -a",
        "who -b",
        "nproc",
        "free -m",
        "apt list --upgradable",
        "dnf -C -q check-update",
        "yum --cacheonly list updates",
        "pacman -Qu",
        "ip -o link show",
        "ip -br addr show dev eth0",
        "ip route",
    ] {
        assert_eq!(validate_command(good), Ok(()), "{good}");
    }
    for bad in [
        "",
        "   ",
        "show",
        "display",
        "sh version",
        "SHOW version",
        "show version;reload",
        "show version | no-more",
        "show version & ",
        "show running-config",
        "show configuration",
        "display current-configuration",
        "show tec",
        "show tech-s",
        "display diag d.tar.gz",
        "display diagnostic-information",
        "show logging process x to-file bootflash:x",
        "show host example.org",
        "display -display 203.0.113.5:0 text:/etc/x",
        "display -write /x",
        "show key chain",
        "show crypto isakmp key",
        "show snmp community",
        "show interfaces -5",
        "show ge-0/0/1",
        "show interfaces ge-0/0/1 to-file",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper show configuration",
        "show $HOME",
        "show `id`",
        "show 'x'",
        "show \"x\"",
        "show x\\",
        "show x*",
        "show x?",
        "show ~",
        "show #",
        "show (x)",
        "show {a,b}",
        "show !x",
        "show version\nreload",
        "show version\treload",
        "show version\r",
        "show vérsion",
        "configure",
        "configure terminal",
        "conf t",
        "show conf",
        "show running-config ; write",
        "show system Reboot",
        "show interfaces | save /tmp/x",
        "display this > flash:/x",
        "edit",
        "set cli screen-length 0",
        "delete interfaces",
        "commit",
        "write memory",
        "copy run start",
        "request system reboot",
        "reload",
        "reboot",
        "clear counters",
        "show tech-support",
        "start shell",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper reboot",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper show",
        "cat",
        "cat /etc/shadow",
        "cat /proc/kmsg",
        "cat /proc/self/environ",
        "cat /proc/1/cmdline",
        "cat /proc/./loadavg",
        "cat /proc/loadavg /proc/cpuinfo /proc/stat /proc/uptime /proc/meminfo",
        "systemctl restart sshd",
        "systemctl stop x",
        "systemctl --failed --kill-who=all",
        "df /",
        "df -x",
        "df -x /tmp",
        "df --output=source,target",
        "uptime now",
        "uname x",
        "who",
        "who -a",
        "nproc 3",
        "free --wide x",
        "apt upgrade",
        "apt update",
        "apt list",
        "apt-get upgrade",
        "dnf check-update",
        "dnf -C upgrade",
        "dnf -C install x",
        "dnf --refresh check-update",
        "yum update",
        "pacman -Syu",
        "pacman -Sy",
        "ip link set eth0 down",
        "ip addr add 192.0.2.1/24 dev eth0",
        "ip netns exec x sh",
        "ip link show dev eth0 extra",
        "ip -force link",
        "sudo cat /proc/loadavg",
        "env LC_ALL=C df",
        "LC_ALL=C df",
        "bash -c show",
        "sh -c x",
        "python3 -c x",
        "rm -rf /",
        "echo hi",
        "printf x",
        "ls",
        "hostname x",
        "-show version",
    ] {
        assert!(validate_command(bad).is_err(), "{bad:?} should be refused");
    }
    assert!(validate_command(&format!("show {}", "a".repeat(300))).is_err());
    assert!(validate_command(&format!("show {}", "a ".repeat(20))).is_err());
    assert!(validate_command(&format!("show {}", "a".repeat(80))).is_err());
    // The message names the problem.
    assert!(validate_command("show x;y").unwrap_err().contains('“'));
    assert!(validate_command("configure")
        .unwrap_err()
        .contains("configure"));
}

// ----- the enhancement issue -----

#[test]
fn the_enhancement_issue_names_vendor_and_version_and_needed_commands() {
    let (title, body) = enhancement_issue(&Unsupported {
        vendor: Some("Arista EOS".into()),
        version: Some("4.30.1F".into()),
        reason: "No check profile recognises this device.".into(),
    });
    assert_eq!(title, "Support for Arista EOS 4.30.1F");
    assert!(body.contains("- Vendor: Arista EOS"));
    assert!(body.contains("- Software version: 4.30.1F"));
    assert!(body.contains("`show version`"));
    assert!(body.contains("interface error counters"));
    let (title, body) = enhancement_issue(&Unsupported {
        vendor: None,
        version: None,
        reason: String::new(),
    });
    assert_eq!(title, "Support for a device Patina does not recognise");
    assert!(body.contains("- Vendor: unknown"));
    // From a real detection.
    let profiles = built_in();
    let probes = [(
        "show version",
        net(&fixture("junos", "show-version-old.txt")),
    )];
    let (title, body) = enhancement_issue(&unsupported(detected(&profiles, &probes)));
    assert_eq!(title, "Support for Juniper Junos 12.3R12.4");
    assert!(
        !body.contains("sw-old-1") && !body.contains("ex2200"),
        "{body}"
    );
}

#[test]
fn the_enhancement_issue_holds_no_host_data() {
    let secrets = [
        "192.0.2.17",
        "198.51.100.7/24",
        "203.0.113.9:22",
        "2001:db8::17",
        "fe80::1%eth0",
        "00:00:5e:00:53:af",
        "0000.5e00.53af",
        "00005e-0053af",
        "sw-core-1.example.net",
        "core.lab",
        "ops@example.com",
        "@octocat",
        "https://intranet.example.org/x",
        "/home/ops/devices.txt",
        "home/ops/.ssh/config",
        "example.com/path",
        "sw1.example.net:22",
        "hwaddr:00:00:5e:00:53:01",
        "src:2001:db8::1",
        "büro.example.de",
        "FOC1234X5YZ",
        "SG00X0000Z",
        "0a1b2c3d4e5f60718293",
        "0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9",
        "at192.0.2.1",
        "device(sw1.example.net)",
        "<ops@example.com>",
        "sw2.example.org.",
    ];
    for secret in secrets {
        let unsupported = Unsupported {
            vendor: Some(format!("Acme {secret} OS")),
            version: Some(secret.to_owned()),
            reason: format!("Device ({secret}) at {secret}, serial {secret}: not supported."),
        };
        let (title, body) = enhancement_issue(&unsupported);
        assert!(!title.contains(secret), "{secret} in {title}");
        assert!(!body.contains(secret), "{secret} in {body}");
        assert!(!title.contains("Acme"), "{title}");
        assert!(body.contains("[removed]"), "{body}");
    }
    // Markdown, mentions, links and line breaks do not get through.
    let (title, body) = enhancement_issue(&Unsupported {
        vendor: Some("Evil](http://x.example) **bold**\n# heading".into()),
        version: Some("1.0\n## injected".into()),
        reason: "line one\n\n## Fake section\n<script>alert(1)</script> `code` @team".into(),
    });
    for bad in [
        "](",
        "**",
        "\n# heading",
        "## injected",
        "## Fake",
        "<script>",
        "`code`",
        "@team",
    ] {
        assert!(
            !title.contains(bad) && !body.contains(bad),
            "{bad}: {title}\n{body}"
        );
    }
    assert!(!title.contains('\n'));
    // A vendor with a slash between words keeps it.
    let (title, _) = enhancement_issue(&Unsupported {
        vendor: Some("Debian / Ubuntu".into()),
        version: Some("13".into()),
        reason: String::new(),
    });
    assert_eq!(title, "Support for Debian / Ubuntu 13");
    // Plain words pass.
    assert_eq!(
        issue::scrub("Cisco IOS XE 17.9.4a on C9300", 80),
        "Cisco IOS XE 17.9.4a on C9300"
    );
}

#[test]
fn versions_are_cleaned() {
    use issue::clean_version;
    for good in [
        "15.2(7)E8",
        "FL.10.13.1000",
        "WC.16.11.0012",
        "v4.4.57",
        "22.4R3-S2.11",
        "7.0(3)I7(9)",
        "1.4-rolling-202312050024",
        "6.5.59",
    ] {
        assert_eq!(clean_version(good).as_deref(), Some(good));
    }
    for bad in [
        "",
        "sw-core-1",
        "router",
        "192.0.2.1",
        "2001:db8::1",
        "a.example.net",
        "rtr01-fra",
        "db01-prod",
        "v1(acme-corp)",
        "sw2.example.org.",
        "r1.lab",
        "Version 1.2",
        "1.2; reboot",
        &"1".repeat(41),
    ] {
        assert_eq!(clean_version(bad), None, "{bad}");
    }
}

#[test]
fn the_example_of_the_handbook_loads_and_works() {
    let page = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/check-profiles.md"),
    )
    .unwrap();
    let start = page.find("```toml\n").expect("example") + "```toml\n".len();
    let example = &page[start..start + page[start..].find("```").unwrap()];
    let (profiles, warnings, _dir) = load_dir(&[("acme.toml", example)]);
    assert!(warnings.is_empty(), "{warnings:?}");
    let probes = [(
        "show version",
        net("Acme OS Software, Version 4.1.2\nsw uptime is 3 hours\n"),
    )];
    assert_eq!(
        detected(&profiles, &probes),
        profile("acme-os", Some("4.1.2"))
    );
    let r = report(
        &profiles,
        "acme-os",
        &[
            (
                "show interfaces brief",
                net("Port   State    Link\nport1  enabled  up\nport2  enabled  down\n"),
            ),
            (
                "show interfaces counters",
                net("Interface port1\n 3 input errors, 200 output errors\nInterface port2\n 0 input errors, 0 output errors\n"),
            ),
            ("show system cpu", net("CPU utilization: 85.5%\n")),
            ("show version", net("Acme OS Software, Version 4.1.2\nsw uptime is 3 hours\n")),
        ],
    );
    assert_eq!(r.version.as_deref(), Some("4.1.2"));
    expect(&r, "interfaces", Status::Bad, "1 found: port2");
    expect(&r, "errors", Status::Warn, "port1: 203 errors");
    expect(&r, "cpu", Status::Warn, "85.5 %");
    expect(&r, "uptime", Status::Warn, "3 hours");
}

#[test]
fn a_count_without_expect_needs_an_exit_code() {
    let text = format!(
        "{MINIMAL}\n[[check]]\nkey = \"k\"\nlabel = \"L\"\ncommand = \"show interfaces\"\n\
         rule = \"count\"\npattern = '^(?P<name>p[0-9]+) down'\n"
    );
    let (profiles, warnings, _dir) = load_dir(&[("c.toml", &text)]);
    assert!(warnings.is_empty(), "{warnings:?}");
    // A network device's error message has no exit code: not "nothing found".
    let r = report(
        &profiles,
        "ops-day",
        &[(
            "show interfaces",
            net("% Invalid input detected at '^' marker."),
        )],
    );
    expect(&r, "k", Status::Unknown, "expected line");
    // With an exit code it is read.
    let r = report(&profiles, "ops-day", &[("show interfaces", ok("p1 up\n"))]);
    expect(&r, "k", Status::Ok, "None found.");
}
