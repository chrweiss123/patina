// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the system state: the command, the parser with outputs shaped like those of real
//! hosts, the thresholds and the lines. No ssh anywhere; the command itself runs on this
//! computer (it only reads).

use super::*;

const DEBIAN: &str = "@patina 1\nos Linux\ncores 4\nload 0.52 0.40 0.30 1/345 12345\n\
up 123456.78 400000.00\nS yes\nU ● apt-daily.service loaded failed failed apt-daily\n\
U systemd-fsck@dev-disk-by\\x2duuid-1.service loaded failed failed File System Check\n\
F Filesystem     1024-blocks      Used Available Capacity Mounted on\n\
F udev               8131456         0   8131456       0% /dev\n\
F tmpfs              1631032      1500   1629532       1% /run\n\
F /dev/sda2         102626232  96000000   6600000      94% /\n\
F /dev/sda2         102626232  96000000   6600000      94% /home\n\
F /dev/sda1            523248      5312    517936       2% /boot/efi\n\
F /dev/loop3             65536     65536         0     100% /snap/core/123\n\
R yes\n";

const RHEL: &str =
    "@patina 1\nos Linux\ncores 16\nload 17.20 16.90 16.50 3/900 99\nup 90061.5 1.0\n\
S yes\nF Filesystem                  1024-blocks     Used Available Capacity Mounted on\n\
F devtmpfs                        8000000        0   8000000       0% /dev\n\
F /dev/mapper/rhel-root          52403200 20000000  32403200      39% /\n\
F /dev/mapper/rhel-var           20000000 19000000   1000000      95% /var\n\
F /dev/sda1                       1038336   200000    838336      20% /boot\n\
R rc1\n";

const ALPINE: &str =
    "@patina 1\nos Linux\ncores 1\nload 0.00 0.01 0.05 1/60 1234\nup 3600.00 3400.00\n\
S na\nF Filesystem           1024-blocks    Used Available Capacity Mounted on\n\
F /dev/vda3                 19475088   1500000  17975088   8% /\n\
F devtmpfs                     10240        0     10240   0% /dev\n\
F shm                         499712        0    499712   0% /dev/shm\n\
R no\n";

fn linux(output: &str) -> Snapshot {
    match parse(output) {
        Some(Parsed::Linux(snap)) => *snap,
        other => panic!("not a Linux snapshot: {other:?}"),
    }
}

fn all() -> Vec<String> {
    Check::ALL.iter().map(|c| c.key().to_owned()).collect()
}

#[test]
fn debian_output_is_read_and_pseudo_file_systems_are_left_out() {
    let snap = linux(DEBIAN);
    assert_eq!(
        snap.units,
        Some(vec![
            "apt-daily.service".to_owned(),
            "systemd-fsck@dev-disk-by\\x2duuid-1.service".to_owned()
        ])
    );
    // udev, tmpfs and the loop device are gone; / and /home are one file system (same numbers).
    let disks: Vec<_> = snap
        .disks
        .iter()
        .map(|d| (d.mount.as_str(), d.percent))
        .collect();
    assert_eq!(disks, [("/", 94), ("/boot/efi", 2)]);
    assert_eq!(snap.load, Some([0.52, 0.40, 0.30]));
    assert_eq!(snap.cores, Some(4));
    assert_eq!(snap.uptime_secs, Some(123_456));
    assert_eq!(snap.reboot, Reboot::Yes);
}

#[test]
fn rhel_and_alpine_outputs_are_read() {
    let snap = linux(RHEL);
    assert_eq!(snap.units, Some(vec![]));
    assert_eq!(snap.disks[0].mount, "/var");
    assert_eq!(snap.reboot, Reboot::Yes);
    let snap = linux(ALPINE);
    assert_eq!(snap.units, None, "no systemd");
    assert_eq!(snap.disks.len(), 1);
    assert_eq!(snap.reboot, Reboot::No);
    assert_eq!(snap.cores, Some(1));
}

#[test]
fn a_tool_that_is_missing_reads_as_unknown_not_as_no() {
    let text = "@patina 1\nos Linux\nR na\n";
    assert_eq!(linux(text).reboot, Reboot::Unknown);
    assert_eq!(
        linux("@patina 1\nos Linux\nR rc3\n").reboot,
        Reboot::Unknown
    );
    assert_eq!(linux("@patina 1\nos Linux\nR rc0\n").reboot, Reboot::No);
    // The rest is simply missing.
    let snap = linux(text);
    assert_eq!(
        (snap.load, snap.cores, snap.uptime_secs),
        (None, None, None)
    );
    assert!(snap.disks.is_empty());
}

#[test]
fn a_host_that_is_not_linux_is_named_and_nothing_else_is_read() {
    assert_eq!(
        parse("@patina 1\nos FreeBSD\ncores 4\n"),
        Some(Parsed::Other("FreeBSD".to_owned()))
    );
    let long = format!("@patina 1\nos {}\n", "x".repeat(500));
    let Some(Parsed::Other(name)) = parse(&long) else {
        panic!()
    };
    assert!(name.chars().count() <= 33);
}

#[test]
fn an_odd_locale_crlf_and_garbage_are_survived() {
    // A German df: the head line is skipped, the numbers and the % are the same.
    let text = "@patina 1\r\nos Linux\r\nF Dateisystem 1024-Blöcke Benutzt Verfügbar Kapazität Eingehängt auf\r\n\
F /dev/sda1 1000 900 100 90% /mnt/my disk\r\nF /dev/sda2 1000 999 1 99% /x\r\nR no\r\n";
    let snap = linux(text);
    let disks: Vec<_> = snap
        .disks
        .iter()
        .map(|d| (d.mount.as_str(), d.percent))
        .collect();
    assert_eq!(disks, [("/x", 99), ("/mnt/my disk", 90)]);
    assert_eq!(snap.reboot, Reboot::No);
    // Decimal commas are not /proc's format: no load, no panic.
    assert_eq!(
        linux("@patina 1\nos Linux\nload 0,52 0,40 0,30\n").load,
        None
    );
    // Not the output of the command.
    for bad in [
        "",
        "\n\n",
        "hello",
        "os Linux\ncores 4\n",
        "sh: 1: sh: not found\n",
        "@patina 2\nos Linux\n",
        "@patina 1\ncores 4\n",
    ] {
        assert_eq!(parse(bad), None, "{bad:?}");
    }
    for garbage in [
        "@patina 1\nos Linux\ncores -3\nload nan inf -1\nup 1e400\nS\nU\nF\nF a b c d e f\nR\nfoo bar\n",
        "@patina 1\nos Linux\ncores 0\ncores 99999999999999999999\nup -5\nF /dev/x 0 0 0 0% /\n",
    ] {
        let snap = linux(garbage);
        assert_eq!((snap.cores, snap.load, snap.uptime_secs), (None, None, None), "{garbage:?}");
        assert!(snap.disks.is_empty());
    }
}

#[test]
fn startup_output_of_the_host_before_the_head_line_is_dropped() {
    let banner = "Welcome to web01\nos Windows\ncores 99\nF /dev/x 1 1 1 99% /bad\n\n";
    let snap = linux(&format!("{banner}{DEBIAN}"));
    assert_eq!(snap, linux(DEBIAN));
    assert!(!snap.disks.iter().any(|d| d.mount == "/bad"));
    // A head line further down than the allowance is not found.
    let late = format!("{}{DEBIAN}", "noise\n".repeat(HEAD_LINES));
    assert_eq!(parse(&late), None);
    let edge = format!("{}{DEBIAN}", "noise\n".repeat(HEAD_LINES - 1));
    assert!(parse(&edge).is_some());
    // Without a head line the banner's text is never taken for output.
    assert_eq!(parse("os Windows\ncores 4\n"), None);
}

#[test]
fn huge_and_long_outputs_are_cut() {
    // Too large: not read at all.
    let huge = format!(
        "@patina 1\nos Linux\n{}",
        "F /dev/a 1 1 1 1% /a\n".repeat(5000)
    );
    assert!(huge.len() > MAX_OUTPUT);
    assert_eq!(parse(&huge), None);
    // Many units and file systems: the counts are capped.
    let mut many = String::from("@patina 1\nos Linux\nS yes\n");
    for n in 0..300 {
        many.push_str(&format!("U u{n}.service loaded failed failed x\n"));
    }
    for n in 0..300 {
        many.push_str(&format!("F /dev/d{n} 100 {n} 1 {}% /m{n}\n", n % 100));
    }
    let snap = linux(&many);
    assert!(snap.units.as_ref().unwrap().len() <= MAX_UNITS);
    assert!(snap.disks.len() <= MAX_DISKS);
    // A very long line is dropped, the next one is read.
    let long = format!(
        "@patina 1\nos Linux\nU {}.service loaded failed failed\nR yes\n",
        "a".repeat(5000)
    );
    let snap = linux(&long);
    assert_eq!(snap.reboot, Reboot::Yes);
    // Names are cut to one short line.
    let name = format!(
        "@patina 1\nos Linux\nS yes\nU {}.service loaded failed failed x\n",
        "n".repeat(900)
    );
    assert!(linux(&name).units.unwrap()[0].chars().count() <= 61);
    // Lines beyond the limit are not read.
    let late = format!("@patina 1\nos Linux\n{}R yes\n", "junk\n".repeat(MAX_LINES));
    assert_eq!(linux(&late).reboot, Reboot::Unknown);
}

#[test]
fn the_error_output_of_the_session_is_not_read_as_output() {
    let text = "@patina 1\nos Linux\nR no\n[stderr]\nR yes\nU fake.service loaded failed failed\n";
    let snap = linux(text);
    assert_eq!(snap.reboot, Reboot::No);
    assert_eq!(snap.units, None);
}

#[test]
fn a_hostile_unit_line_cannot_become_more_than_a_name() {
    let text =
        "@patina 1\nos Linux\nS yes\nU evil.service\nU ../../etc/passwd loaded failed failed\n\
U a loaded failed failed\nU x.service loaded failed failed `reboot`\n";
    // Only the last line has a unit name with a type and three more columns.
    assert_eq!(linux(text).units, Some(vec!["x.service".to_owned()]));
}

#[test]
fn the_threshold_flags_only_what_is_above_it() {
    let snap = linux(DEBIAN);
    let lines = report(&snap, &all(), 90);
    let disks = lines.iter().find(|l| l.check == Check::Disks).unwrap();
    assert!(disks.attention);
    assert_eq!(disks.short, "/ 94 %");
    // At the threshold itself: not above it.
    assert!(!report(&snap, &all(), 94)
        .iter()
        .any(|l| l.check == Check::Disks && l.attention));
    assert!(report(&snap, &all(), 93)
        .iter()
        .any(|l| l.check == Check::Disks && l.attention));
    // An absurd threshold is held in its range (99): nothing at 94 is above 99.
    assert!(!report(&snap, &all(), 5000)
        .iter()
        .any(|l| l.check == Check::Disks && l.attention));
    assert!(report(&snap, &all(), 0)
        .iter()
        .any(|l| l.check == Check::Disks && l.attention));
    // Three file systems over: two shown, the rest counted.
    let text = "@patina 1\nos Linux\nF /dev/a 100 95 5 95% /a\nF /dev/b 100 96 4 96% /b\nF /dev/c 100 97 3 97% /c\n";
    let lines = report(&linux(text), &["disks".to_owned()], 90);
    assert_eq!(lines[0].short, "/c 97 %, /b 96 %, +1 more");
}

#[test]
fn the_compact_line_names_what_needs_a_look() {
    let lines = report(&linux(DEBIAN), &all(), 90);
    assert_eq!(
        compact(&lines),
        "2 services failed · / 94 % · reboot needed"
    );
    // Everything fine: nothing to say.
    let fine = "@patina 1\nos Linux\ncores 4\nload 0.10 0.10 0.10\nup 100\nS yes\nF /dev/a 100 10 90 10% /\nR no\n";
    let lines = report(&linux(fine), &all(), 90);
    assert_eq!(compact(&lines), "");
    assert!(lines.iter().all(|l| !l.attention));
    // A check switched off is not there at all.
    let lines = report(&linux(DEBIAN), &["uptime".to_owned()], 90);
    assert_eq!(lines.len(), 1);
    assert_eq!(compact(&lines), "");
    assert!(report(&linux(DEBIAN), &[], 90).is_empty());
}

#[test]
fn load_is_flagged_above_one_per_core_by_the_15_minute_average() {
    let text = |load: &str, cores: &str| {
        format!("@patina 1\nos Linux\ncores {cores}\nload {load} 1/1 1\n")
    };
    let only = ["load".to_owned()];
    let line = |t: &str| report(&linux(t), &only, 90).remove(0);
    assert!(
        !line(&text("9.0 9.0 4.0", "4")).attention,
        "1.0 per core is not above"
    );
    let high = line(&text("0.1 0.1 4.4", "4"));
    assert!(high.attention);
    assert_eq!(high.short, "load 4.4 on 4 cores");
    // A short spike of the 1-minute load does not count.
    assert!(!line(&text("40.0 1.0 1.0", "4")).attention);
    // No core count: shown, never flagged.
    let unknown = line("@patina 1\nos Linux\nload 50.0 50.0 50.0\n");
    assert!(!unknown.attention);
    assert!(unknown.detail.contains("unknown"));
}

#[test]
fn the_details_say_calmly_what_is_not_available() {
    let lines = report(&linux("@patina 1\nos Linux\n"), &all(), 90);
    assert_eq!(lines.len(), 5);
    assert!(lines.iter().all(|l| !l.attention && l.short.is_empty()));
    let details: Vec<&str> = lines.iter().map(|l| l.detail.as_str()).collect();
    assert!(details[0].contains("not available"), "{details:?}");
    assert!(details[4].contains("not available"), "{details:?}");
    // Uptime reads in days, hours and minutes.
    assert_eq!(duration_text(59), "0 min");
    assert_eq!(duration_text(3 * 3600 + 20 * 60), "3 h 20 min");
    assert_eq!(duration_text(12 * 86_400 + 3 * 3600), "12 d 3 h");
}

#[test]
fn hosts_are_chosen_by_mode_and_pattern() {
    assert!(!opted_in(Mode::Off, "*", "web01", &[]));
    assert!(opted_in(Mode::All, "", "anything", &[]));
    assert!(opted_in(
        Mode::Hosts,
        "db*, web-*",
        "WEB-01.example.com",
        &[]
    ));
    assert!(!opted_in(Mode::Hosts, "db*", "web-01", &[]));
    assert!(
        !opted_in(Mode::Hosts, "", "web-01", &[]),
        "no pattern, no host"
    );
    assert!(opted_in(
        Mode::Hosts,
        "tag:prod",
        "x",
        &["tag:prod".to_owned()]
    ));
    assert!(!opted_in(Mode::Hosts, "tag:prod", "x", &[]));
    for mode in Mode::ALL {
        assert_eq!(Mode::from_id(mode.id()), Some(mode));
    }
    assert_eq!(Mode::from_id("yes"), None);
}

#[test]
fn the_command_is_a_constant_that_only_reads() {
    assert!(COMMAND.starts_with("sh -c '") && COMMAND.ends_with('\''));
    assert!(COMMAND.len() < 1500, "{}", COMMAND.len());
    // One printable ASCII line; inside the one quoted word no quote, no `!`, no backslash: the
    // login shell of the host may be bash, zsh, fish or csh.
    assert!(COMMAND.bytes().all(|b| b == b' ' || b.is_ascii_graphic()));
    let inner = &COMMAND["sh -c '".len()..COMMAND.len() - 1];
    assert!(!inner.contains(['\'', '!', '\\']));
    // Nothing is written but to /dev/null, and no word that changes something.
    for (at, _) in inner.match_indices('>') {
        let tail = inner[at + 1..].trim_start_matches('&');
        assert!(
            tail.starts_with("/dev/null") || tail.starts_with('1') || tail.starts_with(' '),
            "{}",
            &inner[at..(at + 20).min(inner.len())]
        );
    }
    for bad in [
        "rm ",
        "mv ",
        "cp ",
        "dd ",
        "tee ",
        "kill",
        "systemctl reboot",
        "shutdown",
        "install",
        "chmod",
        "chown",
        "mkdir",
        "touch",
        "curl",
        "wget",
        "nc ",
        "sudo",
        " ssh",
        "eval",
        "exec",
        ">>",
        "systemctl start",
        "systemctl stop",
        "systemctl restart",
        "systemctl enable",
        "systemctl daemon",
    ] {
        assert!(!inner.contains(bad), "{bad}");
    }
    // The live protection of the checks names nothing in it.
    let builtin = crate::config::default_confirm_commands();
    assert_eq!(crate::guard::dangerous(COMMAND, &builtin), None);
}

/// Runs the command in `shell` on this computer: it only reads. The same text the host's login
/// shell gets as its command line.
fn run_here(shell: &[&str]) -> Option<String> {
    let out = std::process::Command::new(shell[0])
        .args(&shell[1..])
        .arg(COMMAND)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn the_command_runs_in_the_shells_a_host_may_have_and_reads_back() {
    let mut ran = 0;
    for shell in [
        &["bash", "-c"][..],
        &["busybox", "sh", "-c"][..],
        &["fish", "-c"][..],
    ] {
        let Some(text) = run_here(shell) else {
            continue;
        };
        ran += 1;
        // This runs on Linux (the CI does too); the kernel name decides the rest.
        let snap = linux(&text);
        assert!(snap.cores.is_some_and(|n| n >= 1), "{shell:?}: {text}");
        assert!(snap.load.is_some(), "{shell:?}: {text}");
        assert!(snap.uptime_secs.is_some(), "{shell:?}: {text}");
        assert!(
            snap.disks.iter().any(|d| d.mount == "/") || !snap.disks.is_empty(),
            "{shell:?}: {text}"
        );
    }
    assert!(ran >= 1, "no shell could run the command");
}

#[test]
fn no_reboot_is_said_only_where_the_reboot_file_is_the_way_to_tell() {
    // The command with the tools it reads and nothing else: no `needs-restarting`, and no
    // package tool of another system's (an Arch host may have `rpm` or `dpkg` as a tool).
    let dir = crate::test_dir::TempDir::new();
    let path = std::env::var_os("PATH").unwrap_or_default();
    for tool in ["sh", "uname", "nproc", "cat", "grep", "head", "sed", "df"] {
        let Some(found) = std::env::split_paths(&path)
            .map(|folder| folder.join(tool))
            .find(|file| file.exists())
        else {
            return;
        };
        std::os::unix::fs::symlink(found, dir.0.join(tool)).unwrap();
    }
    let out = std::process::Command::new(dir.0.join("sh"))
        .arg("-c")
        .arg(COMMAND)
        .env("PATH", &dir.0)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let snap = linux(&String::from_utf8_lossy(&out.stdout));
    let expected = if std::path::Path::new("/var/run/reboot-required").exists() {
        Reboot::Yes
    } else if std::path::Path::new("/etc/debian_version").exists() {
        Reboot::No
    } else {
        // Arch, Alpine, Gentoo, ...: a kernel update leaves no mark this command could read.
        Reboot::Unknown
    };
    assert_eq!(snap.reboot, expected);
}

#[test]
fn the_direct_session_has_no_question_no_forwarding_and_the_constant_command() {
    let target = Target {
        program: "ssh".to_owned(),
        args: vec![
            "-l".to_owned(),
            "bob".to_owned(),
            "--".to_owned(),
            "web01".to_owned(),
        ],
    };
    let old = direct_argv(&target, false);
    assert!(!old.iter().any(|a| a.starts_with("SessionType")));
    let args = direct_argv(&target, true);
    for option in [
        "SessionType=default",
        "ForkAfterAuthentication=no",
        "StdinNull=yes",
    ] {
        assert!(args.contains(&option.to_owned()), "{option}");
    }
    let args = direct_argv(&target, false);
    assert_eq!(args.last().map(String::as_str), Some(COMMAND));
    assert_eq!(
        args[args.len() - 5..args.len() - 1],
        ["-l", "bob", "--", "web01"]
    );
    for option in [
        "BatchMode=yes",
        "ClearAllForwardings=yes",
        "ForwardAgent=no",
        "RemoteCommand=none",
        "RequestTTY=no",
        "PermitLocalCommand=no",
    ] {
        assert!(args.contains(&option.to_owned()), "{option}");
    }
    // Exactly one word after the host: the command is one argument.
    let host_at = args.iter().position(|a| a == "web01").unwrap();
    assert_eq!(args.len(), host_at + 2);
}

#[test]
fn failures_are_told_from_the_error_output() {
    assert_eq!(
        failure_of("user@h: Permission denied (publickey,password)."),
        Failure::Denied
    );
    assert_eq!(
        failure_of("Host key verification failed."),
        Failure::HostKey
    );
    assert_eq!(
        failure_of("ssh: connect to host x port 22: Connection refused"),
        Failure::NoAnswer
    );
    assert_eq!(failure_of(""), Failure::NoAnswer);
    for failure in [
        Failure::NoAnswer,
        Failure::Denied,
        Failure::HostKey,
        Failure::TimedOut,
        Failure::TooLarge,
        Failure::Unreadable,
    ] {
        assert!(!failure.text().is_empty());
    }
}

#[test]
fn what_a_session_gave_becomes_an_outcome() {
    assert!(matches!(
        outcome_of(Remote::Done(Some(0), DEBIAN.to_owned())),
        Outcome::Linux(_)
    ));
    assert_eq!(
        outcome_of(Remote::Done(Some(0), "@patina 1\nos SunOS\n".to_owned())),
        Outcome::Other("SunOS".to_owned())
    );
    assert_eq!(
        outcome_of(Remote::Done(Some(127), "sh: not found".to_owned())),
        Outcome::Failed(Failure::Unreadable)
    );
    assert_eq!(
        outcome_of(Remote::TimedOut),
        Outcome::Failed(Failure::TimedOut)
    );
    assert_eq!(
        outcome_of(Remote::NoAnswer),
        Outcome::Failed(Failure::NoAnswer)
    );
    assert_eq!(outcome_of(Remote::Cancelled), Outcome::Cancelled);
}

#[test]
fn a_host_is_told_by_name_user_and_way_not_by_address_alone() {
    use crate::connection::Launch;
    use crate::hosts::Connect;
    let launch = |host: &str, user: Option<&str>| Launch {
        host: host.to_owned(),
        user: user.map(str::to_owned),
        connect: Connect::Ssh,
        extras: Default::default(),
    };
    assert_eq!(
        identity(&launch("Web01.", None)),
        identity(&launch("web01", None))
    );
    assert_ne!(
        identity(&launch("web01", Some("a"))),
        identity(&launch("web01", Some("b")))
    );
    assert_ne!(
        identity(&launch("web01", None)),
        identity(&launch("web02", None))
    );
    let other_port = Launch {
        connect: Connect::SshPort(2222),
        ..launch("web01", None)
    };
    assert_ne!(identity(&other_port), identity(&launch("web01", None)));
}

#[test]
fn nothing_a_host_prints_reaches_the_card_as_control_or_reordering_text() {
    // Escape and OSC sequences, a bidi override, zero-width and tag characters, placeholders
    // of our own texts, and lines that try to pass as other lines: every name and mount point
    // that is shown is one short clean line.
    let evil = "a\u{1b}]0;owned\u{7}\u{202E}gpj\u{200B}\u{2066}{count}{list}\u{1b}[2J";
    let text = format!(
        "@patina 1\nos Linux\nS yes\nU {evil}.service loaded failed failed x\n\
F /dev/sda1 100 99 1 99% /mnt/{evil}\nF /dev/sda2 100 98 2 98% /{evil}/{evil}\nR yes\n"
    );
    let snap = linux(&text);
    let lines = report(&snap, &all(), 50);
    let mut shown: Vec<&str> = lines.iter().map(|l| l.detail.as_str()).collect();
    shown.extend(lines.iter().map(|l| l.short.as_str()));
    let compact = compact(&lines);
    shown.push(&compact);
    for text in shown {
        assert!(
            !text
                .chars()
                .any(|c| c.is_control() || crate::cleantext::is_invisible_format(c)),
            "{text:?}"
        );
        assert!(text.chars().count() < 400, "{text:?}");
    }
    // The kernel name of another system is cleaned the same way.
    let Some(Parsed::Other(name)) = parse(&format!("@patina 1\nos {evil}\n")) else {
        panic!()
    };
    assert!(!name
        .chars()
        .any(|c| c.is_control() || crate::cleantext::is_invisible_format(c)));
}
