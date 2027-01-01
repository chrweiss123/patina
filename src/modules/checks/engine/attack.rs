// SPDX-License-Identifier: GPL-3.0-or-later
//! Attack tests of the connection checks (independent security review): the floor and the
//! profile rule together against hostile commands, the ssh calls against hostile hosts and
//! users, the socket lookup against hostile `ssh -G` output, the address of the suggested
//! issue, what may leave the machine, and hostile device output through a whole run with a
//! fake ssh. Never a real ssh, never a network.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use super::*;
use crate::hosts::Connect;
use crate::test_dir::TempDir;

const HEX: &str = "0123456789abcdef0123456789abcdef01234567";
const DIR: &str = "/run/user/1000/patina/ssh";

fn launch(host: &str, user: Option<&str>) -> Launch {
    Launch {
        extras: Default::default(),
        host: host.to_owned(),
        user: user.map(str::to_owned),
        connect: Connect::Ssh,
    }
}

/// Commands both gates let through.
const GOOD: &[&str] = &[
    "show version",
    "show interfaces terse",
    "display interface brief",
    "/opt/vyatta/bin/vyatta-op-cmd-wrapper show interfaces",
    "cat /proc/loadavg /proc/cpuinfo",
    "systemctl --failed --no-legend --plain --no-pager",
    "df -P -l -x tmpfs -x devtmpfs",
    "uptime -p",
    "uname -a",
    "who -b",
    "nproc --all",
    "free -m",
    "apt list --upgradable",
    "dnf -C -q check-update",
    "pacman -Qu",
    "ip -br link show dev eth0",
];

/// Snippets no command may carry. The floor refuses all of them on its own except the `@` ones
/// (`@` is plain ASCII; the profile rule refuses it: only listed words).
const HOSTILE: &[&str] = &[
    "*",
    "?",
    "[a]",
    "{a,b}",
    "~",
    "~root",
    "$x",
    "${x}",
    "$(id)",
    "`id`",
    "'x'",
    "\"x\"",
    "\\",
    "#",
    "!",
    "!!",
    "^a^b",
    "%",
    "(",
    ")",
    "<(id)",
    ">(id)",
    "=(id)",
    ";",
    "&&",
    "||",
    "|",
    "&",
    ">",
    ">>",
    "<",
    "2>&1",
    "\n",
    "\r",
    "\r\n",
    "\0",
    "\t",
    "\u{b}",
    "\u{c}",
    "\u{1b}[2J",
    "\u{85}",
    "\u{a0}",
    "\u{2028}",
    "\u{200b}",
    "\u{2060}",
    "\u{feff}",
    "\u{202e}",
    "а",
    "ｓhow",
    "；",
    "－",
];

fn variants(command: &str, hostile: &str) -> Vec<String> {
    let first = command.split(' ').next().unwrap();
    let (a, b) = first.split_at(first.len() / 2);
    let mut out = vec![
        format!("{command} {hostile}"),
        format!("{command}{hostile}"),
        format!("{hostile}{command}"),
        format!("{hostile} {command}"),
        command.replacen(first, &format!("{a}{hostile}{b}"), 1),
    ];
    if let Some((head, _)) = command.rsplit_once(' ') {
        out.push(format!("{head} {hostile}"));
    }
    out
}

#[test]
fn the_good_commands_pass_and_every_hostile_variant_is_refused_by_the_floor_alone() {
    for command in GOOD {
        assert_eq!(allowed(command, &[]), Ok(()), "{command}");
        for hostile in HOSTILE {
            for variant in variants(command, hostile) {
                assert!(floor(&variant).is_some(), "{variant:?} passed the floor");
                assert!(
                    matches!(allowed(&variant, &[]), Err(Refusal::NotAllowed(_))),
                    "{variant:?}"
                );
            }
        }
    }
}

#[test]
fn the_floor_alone_keeps_options_and_odd_names_away_from_the_remote_shell() {
    for command in [
        // Names after `ip … show` that a remote shell (zsh `=cmd`) or ip would take specially.
        "ip addr show =ls",
        "ip addr show +x",
        "ip addr show ,x",
        "ip addr show ..",
        "ip addr show a/../b",
        "ip addr show dev =ls",
        "ip addr show -x",
        "ip route show dev -x",
        // Options, files and verbs of the other programs.
        "cat /proc/self/root/etc/passwd",
        "cat /proc/loadavg/..",
        "cat -- /proc/loadavg",
        "df -t /",
        "df /",
        "free -s 1",
        "systemctl --host=x list-units",
        "systemctl -H x list-units",
        "systemctl --machine=x list-units",
        "systemctl status x",
        "show -x",
        "display -write x",
        "who am i",
        "apt list",
        "pacman -Syu",
        "dnf -C --refresh check-update",
        "dnf -C -c x list",
        "yum -C --setopt=a=b list",
    ] {
        assert!(floor(command).is_some(), "{command:?} passed the floor");
    }
}

#[test]
fn a_hostile_host_or_user_never_becomes_an_ssh_argument() {
    for host in [
        "-oProxyCommand=id",
        "-oProxyCommand=touch$IFS/tmp/x",
        "-J jump",
        "-J",
        "--",
        "-",
        "-v",
        "a b",
        "a\tb",
        "a;b",
        "a|b",
        "a&b",
        "$(id)",
        "`id`",
        "a\nb",
        "a\0b",
        "host\u{202e}",
        "ｈost",
        "аpple.example.com",
        "user@host",
        "host:22",
        "host/x",
        "~/x",
        "*",
        "a%b",
        "host.-x",
        "",
    ] {
        assert!(target(&launch(host, Some("ops"))).is_err(), "{host:?}");
        assert!(target(&launch(host, None)).is_err(), "{host:?}");
    }
    for user in [
        "-oProxyCommand=id",
        "-o",
        "-l",
        "--",
        "a b",
        "a@b",
        "a;b",
        "a|b",
        "$(id)",
        "`id`",
        "a\nb",
        "a\0b",
        "ops\u{202e}",
        "ｏps",
        "ops%h",
        "ops%r",
    ] {
        assert!(
            target(&launch("web01.example.com", Some(user))).is_err(),
            "{user:?}"
        );
    }
}

#[test]
fn every_ssh_call_ends_with_the_host_and_the_command_is_one_argument_after_it() {
    let host = launch("web01.example.com", Some("ops"));
    let target = target(&host).unwrap();
    let dir = Path::new(DIR);
    let socket = dir.join(HEX);
    let resolve = resolve_argv(dir, &target);
    assert_eq!(resolve[0], "-G");
    assert_eq!(&resolve[resolve.len() - 2..], ["--", "web01.example.com"]);
    let master = master_argv(&socket, &target);
    assert_eq!(&master[..2], ["-O", "check"]);
    assert_eq!(&master[master.len() - 2..], ["--", "web01.example.com"]);
    for new_options in [false, true] {
        let channel = channel_argv(&socket, &target, new_options);
        assert_eq!(&channel[..2], ["-T", "-n"]);
        assert_eq!(&channel[channel.len() - 2..], ["--", "web01.example.com"]);
        let text = channel.join(" ");
        for option in [
            "BatchMode=yes",
            "ControlMaster=no",
            "PubkeyAuthentication=no",
            "PasswordAuthentication=no",
            "KbdInteractiveAuthentication=no",
            "GSSAPIAuthentication=no",
            "HostbasedAuthentication=no",
            "NumberOfPasswordPrompts=0",
            "ClearAllForwardings=yes",
            "ForwardAgent=no",
            "ForwardX11=no",
            "PermitLocalCommand=no",
            "RemoteCommand=none",
            "RequestTTY=no",
            "EscapeChar=none",
            "Tunnel=no",
            "ProxyCommand=none",
            "ProxyJump=none",
            "HostName=127.0.0.1",
            "Port=1",
            "CanonicalizeHostname=no",
        ] {
            assert!(text.contains(option), "{option} missing: {text}");
        }
        // Exactly one ControlPath, the literal socket.
        let paths: Vec<&String> = channel
            .iter()
            .filter(|a| a.starts_with("ControlPath="))
            .collect();
        assert_eq!(paths, [&format!("ControlPath={}", socket.display())]);
        assert_eq!(new_options, text.contains("StdinNull=yes"));
        // No option after `--`, nothing before the first option that is not an option.
        let dashes = channel.iter().position(|a| a == "--").unwrap();
        assert_eq!(channel.len() - dashes, 2);
    }
}

#[test]
fn only_the_literal_socket_in_patinas_folder_is_taken_from_ssh_g() {
    let dir = Path::new(DIR);
    let good = format!("{DIR}/{HEX}");
    assert_eq!(
        socket_from(&format!("hostname x\ncontrolpath {good}\nport 22\n"), dir),
        Some(dir.join(HEX))
    );
    for output in [
        String::new(),
        "controlpath none\n".to_owned(),
        format!("ControlPath {good}\n"),
        format!("controlpath {DIR}/{}\n", HEX.to_uppercase()),
        format!("controlpath {DIR}/{}\n", &HEX[1..]),
        format!("controlpath {DIR}/{HEX}0\n"),
        format!("controlpath {DIR}/../{HEX}\n"),
        format!("controlpath {DIR}/x/{HEX}\n"),
        format!("controlpath {DIR}//{HEX}\n"),
        format!("controlpath {DIR}2/{HEX}\n"),
        format!("controlpath {DIR}\n"),
        format!("controlpath /tmp/{HEX}\n"),
        format!("controlpath {HEX}\n"),
        format!("controlpath {good} extra\n"),
        format!("controlpath {good}%C\n"),
        format!("controlpath {DIR}/%C\n"),
        format!("xcontrolpath {good}\n"),
        format!(" controlpath {good}\n"),
        // The first `controlpath` line decides: a later honest one does not rescue a forged one.
        format!("controlpath /tmp/evil/{HEX}\ncontrolpath {good}\n"),
        format!(
            "identityfile x\u{0}\ncontrolpath {DIR}/{}\n",
            "g".repeat(40)
        ),
    ] {
        assert_eq!(socket_from(&output, dir), None, "{output:?}");
    }
}

/// The part of a URL after `?`: (title, body) decoded.
fn decode(url: &str) -> (String, String) {
    let query = url.split_once('?').unwrap().1;
    let (labels, rest) = query.split_once("&title=").unwrap();
    assert_eq!(labels, "labels=enhancement");
    let (title, body) = rest.split_once("&body=").unwrap();
    let un = |text: &str| {
        let bytes = text.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    };
    (un(title), un(body))
}

#[test]
fn the_issue_address_cannot_be_bent_by_its_text() {
    for hostile in [
        "x&body=evil",
        "x&labels=bug&assignees=octocat",
        "x#fragment",
        "x?y=z",
        "x%26body%3Devil",
        "x%00",
        "x\r\nHost: evil",
        "x/../../..",
        "x\\",
        "x\u{202e}y",
        "x\u{0}y",
        "x y z",
        "\u{1f600}",
        "ä\u{301}",
        "=&=&",
        "%",
        "%%%",
        "%zz",
    ] {
        let url = issue_url(hostile, &format!("{hostile}\n{hostile}"));
        assert!(url.starts_with(&format!("{ISSUE_URL}?labels=enhancement&title=")));
        assert!(url.len() <= MAX_ISSUE_URL_CHARS);
        // Only the structure carries `?`, `&`, `=`; nothing else raw but unreserved characters.
        let query = url.split_once('?').unwrap().1;
        assert_eq!(query.matches('&').count(), 2, "{url}");
        assert_eq!(query.matches('=').count(), 3, "{url}");
        assert!(!query.contains('#') && !query.contains('?'), "{url}");
        assert!(
            query
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._~%&=".contains(c)),
            "{url}"
        );
        crate::links::validate_link(&url).unwrap();
        // The text that arrives is the cleaned text that was shown.
        let (title, body) = decode(&url);
        assert_eq!(title, line(hostile, MAX_ISSUE_TITLE_CHARS));
        assert!(!title.chars().any(crate::cleantext::is_hidden));
        assert!(!body
            .chars()
            .any(|c| c != '\n' && crate::cleantext::is_hidden(c)));
    }
}

/// Tokens, keys and the like the masking of the suggested issue must take out (built from
/// pieces so that no secret scanner takes them for real ones).
fn tokens() -> Vec<String> {
    vec![
        format!("ghp_{}", "a1".repeat(18)),
        format!("AKIA{}", "B2".repeat(8)),
        format!(
            "xox{}-{}-{}-{}",
            "b",
            "1".repeat(12),
            "2".repeat(13),
            "c3".repeat(12)
        ),
        format!("sk-{}", "d4".repeat(20)),
    ]
}

#[test]
fn tokens_and_names_from_the_device_do_not_reach_the_suggested_issue() {
    let words = private_words(&launch("SW01.dc1.example.net", Some("netops")));
    let secrets: Vec<String> = tokens()
        .into_iter()
        .chain(
            [
                "core-sw7.dc1.example.net",
                "192.0.2.44",
                "00:00:5e:00:53:01",
                "admin@example.org",
            ]
            .map(str::to_owned),
        )
        .collect();
    for secret in &secrets {
        for (vendor, version, reason) in [
            (format!("Acme {secret}"), "1.2".to_owned(), "x".to_owned()),
            (
                "Acme".to_owned(),
                "1.2".to_owned(),
                format!("seen {secret} here"),
            ),
            ("Acme".to_owned(), secret.to_string(), "x".to_owned()),
            (
                "Acme".to_owned(),
                "1.2".to_owned(),
                format!("{secret}\n{secret}"),
            ),
        ] {
            let shown = shown_unsupported(
                &profiles::Unsupported {
                    vendor: Some(vendor),
                    version: Some(version),
                    reason,
                },
                &words,
            );
            let all = format!("{}\n{}", shown.issue_title, shown.issue_body);
            let core = secret.trim_matches(|c: char| !c.is_alphanumeric());
            assert!(
                !all.contains(core.get(..core.len().min(24)).unwrap()),
                "{secret} survived: {all}"
            );
        }
    }
}

// ----- Hostile device output through a whole run -----------------------------------------------

/// A fake ssh answering `-G`, `-O check` and each command from a file of bytes.
fn fake_ssh(dir: &TempDir, replies: &[(&str, &[u8], i32)]) -> String {
    let path = dir.0.join("ssh");
    let mut script = String::from(
        "#!/bin/sh\nd=\"$(dirname \"$0\")\"\nn=$(ls \"$d\" | grep -c '^call')\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > \"$d/call$n\"\n",
    );
    script.push_str(&format!(
        "if [ \"$1\" = \"-G\" ]; then echo \"controlpath {DIR}/{HEX}\"; exit 0; fi\nif [ \"$1\" = \"-O\" ]; then exit 0; fi\nfor last in \"$@\"; do :; done\ncase \"$last\" in\n"
    ));
    for (n, (command, bytes, code)) in replies.iter().enumerate() {
        let file = dir.0.join(format!("reply{n}"));
        fs::write(&file, bytes).unwrap();
        script.push_str(&format!(
            "  '{command}') cat '{}'; exit {code} ;;\n",
            file.display()
        ));
    }
    script.push_str("  *) exit 127 ;;\nesac\n");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

fn job(program: &str) -> Job {
    let host = launch("web01.example.com", Some("ops"));
    let mut target = target(&host).unwrap();
    target.program = program.to_owned();
    Job {
        target,
        dir: PathBuf::from(DIR),
        profiles: Arc::new(Profiles::load(None).0),
        off: Vec::new(),
        rules: Vec::new(),
        cancel: Cancel::default(),
        private: private_words(&host),
    }
}

/// Every text of a result.
fn texts(shown: &Shown) -> Vec<String> {
    let mut out = vec![shown.profile.clone(), shown.vendor.clone()];
    out.extend(shown.version.clone());
    for item in &shown.items {
        out.extend([item.key.clone(), item.label.clone(), item.detail.clone()]);
    }
    out.extend(shown.refused.clone());
    if let Some(u) = &shown.unsupported {
        out.extend(u.vendor.clone());
        out.extend(u.version.clone());
        out.extend([u.reason.clone(), u.issue_title.clone()]);
    }
    out
}

const FAILED: &str = "systemctl --failed --no-legend --plain --no-pager";
const LOAD: &str = "cat /proc/loadavg /proc/cpuinfo";
const DF: &str = "df -P -l -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs";

#[test]
fn hostile_device_output_reaches_the_card_as_short_plain_lines() {
    let dir = TempDir::for_programs();
    let long = "x".repeat(100_000);
    let units = format!(
        "bad\u{202e}name.service loaded failed failed \u{1b}[2J\u{1b}]52;c;aGk=\u{7}evil\r\nwide-{long}.service loaded failed failed y\n{}",
        "u.service loaded failed failed z\n".repeat(5000)
    );
    let df = format!(
        "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/a 1 1 1 99% /mnt/ev\u{202e}il\u{200b}\u{1b}[31m\u{0}\n/dev/b 1 1 1 99% /{long}\n/dev/c 1 1 1 99% /mnt/line\nbreak\n"
    );
    let ssh = fake_ssh(
        &dir,
        &[
            ("cat /etc/os-release", b"ID=debian\nVERSION_ID=\"12\"\n", 0),
            (FAILED, units.as_bytes(), 0),
            (
                LOAD,
                b"0.1 0.1 \x1b[2J0.1 1/1 1\nprocessor : 0\n\xff\xfe\n",
                0,
            ),
            (DF, df.as_bytes(), 0),
            ("cat /proc/uptime", b"\x1b]0;title\x07 1.0 1.0\n", 0),
            (
                "apt list --upgradable",
                "\u{202e}Listing...\n".as_bytes(),
                0,
            ),
        ],
    );
    let Outcome::Done(shown) = job(&ssh).run() else {
        panic!("no result");
    };
    assert!(!shown.items.is_empty());
    for text in texts(&shown) {
        assert!(!text.chars().any(crate::cleantext::is_hidden), "{text:?}");
        assert!(
            text.chars().count() <= MAX_DETAIL_CHARS + 1,
            "{}",
            text.len()
        );
    }
    // The badge can say nothing better than the worst of what the device showed.
    assert!(shown.worst() >= Level::Warn || shown.items.iter().any(|i| i.status != Level::Ok));
}

#[test]
fn a_device_cannot_make_a_run_fine_by_a_cut_off_or_unreadable_answer() {
    let dir = TempDir::for_programs();
    // 255 with an output from a shell, no output at all, a 1 MiB flood: never a good result.
    let flood = vec![b'0'; MAX_OUTPUT + 10];
    let ssh = fake_ssh(
        &dir,
        &[
            ("cat /etc/os-release", b"ID=debian\nVERSION_ID=\"12\"\n", 0),
            (FAILED, b"", 255),
            (LOAD, b"0.0 0.0 0.0 1/1 1\nprocessor : 0\n", 255),
            (DF, &flood, 0),
            ("cat /proc/uptime", b"", 0),
            ("apt list --upgradable", b"", 255),
        ],
    );
    let Outcome::Done(shown) = job(&ssh).run() else {
        panic!("no result");
    };
    assert_ne!(shown.worst(), Level::Ok, "{:?}", shown.items);
    for item in &shown.items {
        assert_ne!(item.status, Level::Ok, "{item:?}");
    }
}

#[test]
fn a_device_that_prints_commands_or_escape_sequences_makes_no_command_run() {
    let dir = TempDir::for_programs();
    // The device answers every probe with ssh escape sequences, prompts and commands.
    let evil: &[u8] = b"~.\n~?\n~C\n[admin@host ~]$ rm -rf /\nswitch# configure terminal\n\x1b]0;x\x07\x1bP+q\x1b\\\nCisco IOS Software, Version 15.2(7)E8\n";
    let ssh = fake_ssh(
        &dir,
        &[
            ("cat /etc/version", evil, 0),
            ("show version", evil, 255),
            ("display version", evil, 255),
            ("cat /etc/os-release", evil, 0),
            (
                "/opt/vyatta/bin/vyatta-op-cmd-wrapper show version",
                evil,
                0,
            ),
        ],
    );
    let job = job(&ssh);
    let Outcome::Done(_) = job.run() else {
        panic!("no result");
    };
    // Only calls of the fake ssh with commands of the profiles; none of the device's text.
    let mut sent = Vec::new();
    for n in 0.. {
        let Ok(text) = fs::read_to_string(dir.0.join(format!("call{n}"))) else {
            break;
        };
        sent.push(text);
    }
    assert!(sent.iter().all(|call| !call.contains("rm -rf")));
}

#[test]
fn the_prompt_of_a_pager_is_recognised_in_the_forms_devices_print_it() {
    for text in [
        "Vlan1 is up\n--More--",
        "Vlan1 is up\n --More-- ",
        "Vlan1 is up\n--More--          Vlan2 is down",
        "a\n---- More ----\nb",
        "a\n<--- More --->\nb",
        "a\n---(more)---",
        "a\n---(more 12%)---",
        "a\n--(More 3%)--",
        "a\n-- MORE --, next page: Space, next line: Enter, quit: Control-C",
        "a\n- - More - -",
        "a\nPress any key to continue",
        "a\nPRESS ENTER TO CONTINUE",
        "a\nHit any key",
        "a\n(END)",
        "a\n  (END)  ",
    ] {
        assert!(paged(text), "{text:?}");
    }
    for text in [
        "",
        "Vlan1 is up\nVlan2 is down\n",
        "more interfaces than before",
        "ID=debian\nVERSION_ID=\"12\"\n",
        "nginx.service loaded failed failed nginx\n",
        "The end",
        "ENDING",
        "1 - more - 2",
    ] {
        assert!(!paged(text), "{text:?}");
    }
}

#[test]
fn a_first_page_that_stops_at_a_pager_is_no_answer_and_never_fine() {
    let dir = TempDir::for_programs();
    // The first page of the failed units lists nothing bad; the second would.
    let page = b"nginx.service loaded active running x\n--More--";
    let ssh = fake_ssh(
        &dir,
        &[
            ("cat /etc/os-release", b"ID=debian\nVERSION_ID=\"12\"\n", 0),
            (FAILED, page, 0),
            (LOAD, b"0.0 0.0 0.0 1/1 1\nprocessor : 0\n", 0),
            (DF, b"Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/a 100 1 99 1% /\n", 0),
            ("cat /proc/uptime", b"1000.0 1.0\n", 0),
            ("apt list --upgradable", b"Listing...\n", 0),
        ],
    );
    let Outcome::Done(shown) = job(&ssh).run() else {
        panic!("no result");
    };
    assert_eq!(
        shown
            .items
            .iter()
            .find(|item| item.key == "failed-units")
            .unwrap()
            .status,
        Level::Unknown
    );
    assert_eq!(shown.failed, 1);
    assert_ne!(shown.worst(), Level::Ok);
}
