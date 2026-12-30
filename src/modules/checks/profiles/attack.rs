// SPDX-License-Identifier: GPL-3.0-or-later
//! Attack tests of the check profiles (independent security review): hostile commands, hostile
//! profile files and text from a device that must not reach the issue that may leave the
//! machine. Everything here runs on temporary files; nothing starts a program.

use super::*;
use crate::test_dir::TempDir;

/// The output of a network device (no exit code).
fn net(text: &str) -> CommandOutput {
    CommandOutput {
        stdout: text.to_owned(),
        exit: None,
        timed_out: false,
    }
}

/// Commands that pass the rule; every hostile variant below is made from them.
const GOOD: &[&str] = &[
    "show version",
    "show interfaces terse",
    "show interface ge-0/0/1 extensive",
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

#[test]
fn the_good_commands_pass() {
    for command in GOOD {
        assert_eq!(validate_command(command), Ok(()), "{command}");
    }
}

/// Characters and words that no command may carry, whatever the position: the shell and the
/// device's command line must see plain words only.
const HOSTILE: &[&str] = &[
    // Globs, braces, tilde, variables, substitution, quotes, backslash, comments, history.
    "*",
    "?",
    "[a]",
    "{a,b}",
    "{1..9}",
    "~",
    "~root",
    "$x",
    "${x}",
    "$(id)",
    "`id`",
    "'x'",
    "\"x\"",
    "\\",
    "\\n",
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
    // Chaining, pipes, redirection, background.
    ";",
    "&&",
    "||",
    "|",
    "&",
    ">",
    ">>",
    "<",
    "2>&1",
    "| sh",
    "; id",
    // Control characters, line breaks, NUL, other white space.
    "\n",
    "\r",
    "\r\n",
    "\0",
    "\t",
    "\u{b}",
    "\u{c}",
    "\u{1b}[2J",
    "\u{7}",
    "\u{85}",
    "\u{a0}",
    "\u{2028}",
    "\u{2029}",
    "\u{3000}",
    // Invisible and look-alike characters.
    "\u{200b}",
    "\u{200d}",
    "\u{2060}",
    "\u{feff}",
    "\u{202e}",
    "\u{2066}",
    "\u{ad}",
    "а",
    "ｓhow",
    "；",
    "＆",
    "｜",
    "﹣",
    "－",
    "‐",
    "–",
    // Text that is not a command at all.
    "@",
    "@file",
    "@/etc/passwd",
];

/// Where a hostile snippet is put into `command`: after it as a word, glued to its end, glued
/// to its start, in the middle of its first word, replacing its last word.
fn variants(command: &str, hostile: &str) -> Vec<String> {
    let mut out = vec![
        format!("{command} {hostile}"),
        format!("{command}{hostile}"),
        format!("{hostile}{command}"),
        format!("{hostile} {command}"),
    ];
    let first = command.split(' ').next().unwrap();
    let (a, b) = first.split_at(first.len() / 2);
    out.push(command.replacen(first, &format!("{a}{hostile}{b}"), 1));
    if let Some((head, _)) = command.rsplit_once(' ') {
        out.push(format!("{head} {hostile}"));
    }
    out
}

#[test]
fn a_hostile_snippet_in_any_position_never_passes() {
    for command in GOOD {
        for hostile in HOSTILE {
            for variant in variants(command, hostile) {
                // `x` replacing the last word of a command can leave a good command; a
                // snippet made of allowed characters only is tested separately.
                assert!(
                    validate_command(&variant).is_err(),
                    "{variant:?} passed the profile rule"
                );
            }
        }
    }
}

#[test]
fn arguments_that_read_other_files_or_act_are_refused() {
    for command in [
        // Files `cat` must not reach, also through the path.
        "cat /proc/self/root/etc/passwd",
        "cat /proc/self/fd/0",
        "cat /proc/self/environ",
        "cat /proc/1/environ",
        "cat /proc/kmsg",
        "cat /proc/kcore",
        "cat /dev/kmsg",
        "cat /dev/zero",
        "cat /proc/./loadavg",
        "cat /proc//loadavg",
        "cat /proc/loadavg/",
        "cat /proc/loadavg/../kmsg",
        "cat /PROC/LOADAVG",
        "cat /etc/os-release/../shadow",
        "cat /etc/shadow",
        "cat -",
        "cat -- /proc/loadavg",
        "cat -f /proc/loadavg",
        "cat -n /proc/loadavg",
        "cat --file=/etc/shadow",
        "cat /proc/loadavg /proc/loadavg /proc/loadavg /proc/loadavg /proc/loadavg",
        "tac /proc/loadavg",
        "head /proc/loadavg",
        "less /proc/loadavg",
        // Options of the read-only programs that follow, write, or run something.
        "systemctl --host=other list-units",
        "systemctl -H other list-units",
        "systemctl -M x list-units",
        "systemctl --machine=x list-units",
        "systemctl --user list-units",
        "systemctl --failed --state=running",
        "systemctl status ssh",
        "systemctl show ssh",
        "systemctl cat ssh",
        "systemctl list-units --job-mode=x",
        "systemctl list-unit-files",
        "systemctl list-sockets",
        "systemctl edit ssh",
        "systemctl mask ssh",
        "systemctl daemon-reexec",
        "systemctl is-active ssh",
        "df /",
        "df ~",
        "df -x",
        "df -x -P",
        "df -x ..",
        "df -t .",
        "df -t /",
        "df -x tmpfs --",
        "df --exclude-type tmpfs",
        "df --output=source",
        "df --sync",
        "df -a",
        "df -B1",
        "df --block-size=1",
        "free -s 1",
        "free --seconds=1",
        "free -c 3",
        "free --count=3",
        "free -hm",
        "uptime -V",
        "uptime --help",
        "uname -X",
        "uname -p -p -x",
        "who am i",
        "who -a",
        "who -u",
        "w",
        "last",
        "nproc --ignore=1",
        "apt list",
        "apt list --installed",
        "apt list --upgradable -a",
        "apt list --upgradable --",
        "apt update",
        "apt-get -s upgrade",
        "dnf -C list --installed",
        "dnf -C -y check-update",
        "dnf -C --assumeyes check-update",
        "dnf -C --enablerepo=x check-update",
        "dnf -C --setopt=x=y check-update",
        "dnf -C --installroot=/x list",
        "dnf -C -c /tmp/x list",
        "dnf -C check-update --refresh",
        "dnf check-update",
        "dnf --refresh -C check-update",
        "dnf -C makecache",
        "dnf -C upgrade",
        "dnf -C shell",
        "yum -C list --setopt=x=y",
        "yum -C -y update",
        "pacman -Qu --",
        "pacman -Qu -y",
        "pacman -Quu",
        "pacman -Qi",
        "pacman -Sy",
        "ip -n ns link show",
        "ip -netns ns link show",
        "ip -b /etc/x link show",
        "ip -batch /etc/x link show",
        "ip -force link show",
        "ip -j link show",
        "ip -c link show",
        "ip link set eth0 down",
        "ip link add x type dummy",
        "ip addr add 192.0.2.1/24 dev eth0",
        "ip addr show eth0 eth1 eth2",
        "ip route get 192.0.2.1",
        "ip route flush all",
        "ip route show table all",
        "ip route show type local",
        "ip neigh show nud all",
        "ip monitor",
        "ip netns exec x id",
        "ip addr show =ls",
        "ip addr show +x",
        "ip addr show ,x",
        "ip addr show a=b",
        "ip addr show ..",
        "ip addr show ../..",
        "ip addr show a/../b",
        "ip addr show .hidden",
        "ip route show dev =ls",
        "ip link show dev --help",
        "ip link show -x",
        // Network device command lines: configuration, secrets, files, diagnostics, acting.
        "show running-config",
        "show startup-config",
        "show configuration",
        "show config",
        "show tech-support",
        "show tech",
        "show logging",
        "show log",
        "show history",
        "show users",
        "show version detail all",
        "show version brief extra",
        "show ver",
        "show int",
        "show interfaces ter",
        "show tec",
        "show ?",
        "show",
        "display",
        "display -write /tmp/x version",
        "display -h",
        "display -display :0 version",
        "display version -x",
        "display ../x",
        "display interface ../../x",
        "display interface 1/../..",
        "display interface PNG24:/etc/passwd",
        "display interface label:x1",
        "display interface a1:b",
        "show interfaces -x",
        "show interface --help",
        "show interface ge-0/0/0 ge-0/0/1 -",
        "show clear",
        "show clear counters",
        "show clock set",
        "show interfaces clear",
        "show interfaces counters clear",
        "show request",
        "show file",
        "show monitor",
        "show save",
        "show tftp",
        "show copy",
        "show start shell",
        "show terminal",
        "show terminal length 0",
        "terminal length 0",
        "terminal pager 0",
        "set cli screen-length 0",
        "request system reboot",
        "file copy x y",
        "file delete x",
        "monitor traffic",
        "start shell",
        "guestshell",
        "tclsh",
        "run show version",
        "SHOW version",
        "Show version",
        "show VERSION",
        "show Version",
        "show version CLEAR",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper configure",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper reset",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper show",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper -x show version",
        "/opt/vyatta/bin/../bin/vyatta-op-cmd-wrapper show version",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper2 show version",
        "/opt/vyatta/bin/vyatta-op-cmd-wrapper show configuration",
        "//opt/vyatta/bin/vyatta-op-cmd-wrapper show version",
        // Other programs, paths, shell words and prefixes.
        "env show version",
        "sudo show version",
        "time show version",
        "nice show version",
        "command show version",
        "exec show version",
        "builtin cat /proc/loadavg",
        "./show version",
        "/usr/bin/cat /proc/loadavg",
        "/bin/cat /proc/loadavg",
        "FOO=bar cat /proc/loadavg",
        "FOO=bar show version",
        "=ls",
        ".",
        ": show version",
        "- show version",
        "-- show version",
        "-o show version",
        "-oProxyCommand=id",
        "ssh -V",
        "sh -c id",
        "bash",
        "cat",
        "",
        " ",
        "  \t ",
    ] {
        assert!(
            validate_command(command).is_err(),
            "{command:?} passed the profile rule"
        );
    }
    // Too long, too many and too long words.
    assert!(validate_command(&format!("show {}", "version ".repeat(20))).is_err());
    assert!(validate_command(&format!("show {}", "a".repeat(300))).is_err());
    assert!(validate_command(&format!("show interface a{}", "1".repeat(80))).is_err());
}

#[test]
fn the_names_after_ip_show_are_plain_names_and_addresses() {
    for good in [
        "ip addr show eth0",
        "ip addr show dev eth0.100",
        "ip -br link show br-0a1b",
        "ip addr show lo",
        "ip route show 192.0.2.0/24",
        "ip route show ::/0",
        "ip neigh show 2001:db8::1",
        "ip addr show eth0:1",
        "ip link show vlan_10",
        "df -t ext4",
        "df -x tmpfs",
        "df --type=ext4",
        "df --exclude-type=fuse.sshfs",
    ] {
        assert_eq!(validate_command(good), Ok(()), "{good}");
    }
}

/// A profile file with `probe` and one check with `command`.
fn file(probe: &str, command: &str) -> String {
    format!(
        "id = \"ops-day\"\nvendor = \"Example\"\nprobe = {probe}\ndetect = 'x'\n\n[[check]]\nkey = \"k\"\nlabel = \"K\"\ncommand = {command}\nrule = \"count\"\npattern = 'x'\n"
    )
}

#[test]
fn a_profile_cannot_smuggle_a_command_through_probe_or_command_text() {
    for hostile in [
        // The same text in every way a TOML string can carry a line break or a control
        // character, and the second command itself.
        r#""show version\nid""#,
        r#""show version\r\nid""#,
        r#""show version\u000Aid""#,
        r#""show version\u0000id""#,
        r#""show version\U0000000Aid""#,
        r#""show version\u202Eid""#,
        r#""show version\tid""#,
        r#""show version; id""#,
        r#""show version | sh""#,
        r#""show version $(id)""#,
        r#"'show version `id`'"#,
        r#"'show version
id'"#,
        r#""""show version
id""""#,
        "'''show version\nid'''",
        r#""show version #""#,
        r#""show version \""#,
        r#""\u0073how version; id""#,
        r#""show version\u2028id""#,
        r#"["show version", "id"]"#,
        "5",
        "true",
        r#""configure""#,
        r#""   ""#,
        r#""""#,
        r#""rm -rf /""#,
        r#""show running-config""#,
        r#""cat /etc/shadow""#,
    ] {
        match format::parse(&file(hostile, "\"show version\"")) {
            Err(_) => {}
            Ok((profile, _)) => panic!("probe {hostile} gave the probe {:?}", profile.probe),
        }
        match format::parse(&file("\"show version\"", hostile)) {
            Err(_) => {}
            Ok((profile, _)) => assert!(
                profile.checks.is_empty(),
                "command {hostile} gave {:?}",
                profile.checks[0].command
            ),
        }
    }
    // And through the file loader, with its folder.
    let dir = TempDir::new();
    std::fs::write(
        dir.0.join("evil.toml"),
        file("\"show version\"", "\"show version; id\""),
    )
    .unwrap();
    let (profiles, warnings) = Profiles::load(Some(&dir.0));
    assert!(!warnings.is_empty());
    for id in profiles.ids() {
        for command in profiles.commands(&id, &|_| true) {
            assert_eq!(validate_command(&command), Ok(()), "{id}: {command}");
        }
    }
    for command in profiles.probe_commands() {
        assert_eq!(validate_command(&command), Ok(()), "{command}");
    }
}

#[test]
fn names_and_texts_of_a_profile_are_one_plain_line() {
    for hostile in [
        "\"Evil\\nVendor\"",
        "\"Evil\\u202EVendor\"",
        "\"Evil\\u0000Vendor\"",
        "\"Evil\\u001b[2JVendor\"",
        "\"\"",
        "\"   \"",
        "\"\\u200b\"",
        &format!("\"{}\"", "v".repeat(49)),
    ] {
        let text = format!(
            "id = \"ops-day\"\nvendor = {hostile}\nprobe = \"show version\"\ndetect = 'x'\n"
        );
        assert!(format::parse(&text).is_err(), "vendor {hostile}");
        let text = file("\"show version\"", "\"show version\"")
            .replace("label = \"K\"", &format!("label = {hostile}"));
        let (profile, warnings) = format::parse(&text).unwrap();
        assert!(profile.checks.is_empty(), "label {hostile}");
        assert!(!warnings.is_empty());
    }
    for id in [
        "\"../x\"",
        "\"a b\"",
        "\"A\"",
        "\"-a\"",
        "\"a\\nb\"",
        "\"é\"",
        "\"\"",
        &format!("\"{}\"", "a".repeat(33)),
    ] {
        let text = file("\"show version\"", "\"show version\"")
            .replace("id = \"ops-day\"", &format!("id = {id}"));
        assert!(format::parse(&text).is_err(), "id {id}");
    }
    // Warnings never carry a control or invisible character of the file's text.
    let text = "id = \"ops-day\"\nvendor = \"E\"\nprobe = \"show version\"\ndetect = 'x'\n\u{202E}evil\u{1b}[2J = 1\nkey\u{0}x = 2\n[\u{202E}table]\nx = 1\n";
    let (_, warnings) = format::parse(text).unwrap();
    assert!(!warnings.is_empty());
    for warning in warnings {
        assert!(
            !warning.chars().any(crate::cleantext::is_hidden),
            "{warning:?}"
        );
    }
}

#[test]
fn a_folder_of_hostile_profile_files_is_read_safely() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new();
    let root = &dir.0;
    // A FIFO, a link to a device, a link to a FIFO, a dangling link, a folder, a hidden file,
    // a name with a right-to-left override, a non-UTF-8 file, one with NUL, a huge one.
    let fifo = std::ffi::CString::new(root.join("fifo.toml").to_str().unwrap()).unwrap();
    // SAFETY: a plain mkfifo call with a valid C string.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    symlink("/dev/zero", root.join("zero.toml")).unwrap();
    symlink(root.join("fifo.toml"), root.join("fifo-link.toml")).unwrap();
    symlink(root.join("nothing"), root.join("dangling.toml")).unwrap();
    std::fs::create_dir(root.join("folder.toml")).unwrap();
    std::fs::write(
        root.join(".hidden.toml"),
        file("\"show version\"", "\"show version\""),
    )
    .unwrap();
    std::fs::write(
        root.join("rl\u{202E}o.toml"),
        file("\"show version\"", "\"show version\""),
    )
    .unwrap();
    std::fs::write(root.join("binary.toml"), [0xff, 0xfe, 0x00, b'i', b'd']).unwrap();
    std::fs::write(root.join("nul.toml"), "id = \"a\"\0\nvendor = \"b\"\n").unwrap();
    std::fs::write(
        root.join("huge.toml"),
        vec![b'#'; (MAX_FILE_BYTES as usize) + 1],
    )
    .unwrap();
    let started = std::time::Instant::now();
    let (profiles, warnings) = Profiles::load(Some(root));
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    // Only the built-in profiles are there.
    let (builtin, _) = Profiles::load(None);
    assert_eq!(profiles.ids(), builtin.ids());
    for warning in warnings {
        assert!(
            !warning.chars().any(crate::cleantext::is_hidden),
            "{warning:?}"
        );
    }
    // More files than allowed: the rest are not read (and not all of them become profiles).
    let many = TempDir::new();
    for n in 0..(MAX_USER_FILES + 20) {
        std::fs::write(
            many.0.join(format!("p{n:03}.toml")),
            file("\"show version\"", "\"show version\"").replace("ops-day", &format!("own-{n}")),
        )
        .unwrap();
    }
    let (profiles, warnings) = Profiles::load(Some(&many.0));
    assert!(profiles.ids().len() <= builtin.ids().len() + MAX_USER_FILES);
    assert!(!warnings.is_empty());
}

#[test]
fn a_hostile_pattern_or_output_cannot_hold_the_run() {
    // Patterns that are huge, nested or made to backtrack are refused or run in linear time.
    for pattern in [
        "(a+)+$".to_owned(),
        "(a|aa)+$".to_owned(),
        "(x+x+)+y".to_owned(),
        "((((((((((((((((((((((((((((((((((a))))))))))))))))))))))))))))))))))".to_owned(),
        "\\p{L}{1000}".to_owned(),
        "(?:\\p{L}|\\p{N}){0,500}".to_owned(),
        "a{1000}{1000}".to_owned(),
        "[a-z]{100}{100}".to_owned(),
        "a".repeat(500),
        "(?i)\\w{200}\\w{200}\\w{200}".to_owned(),
        "(?-u:\\xff)".to_owned(),
        "\\b{start}".to_owned(),
        "(?<=a)b".to_owned(),
        "\\1".to_owned(),
        "(?P<value>".to_owned(),
    ] {
        let Ok(compiled) = matcher::compile(&pattern) else {
            continue;
        };
        let line = "a".repeat(2048);
        let started = std::time::Instant::now();
        for _ in 0..200 {
            let _ = compiled.is_match(&line);
            let _ = compiled.find(&line);
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{pattern} took {:?}",
            started.elapsed()
        );
    }
}

// ----- What may leave the machine: the suggested issue ---------------------------------------

/// Host data in many forms; none may be in a suggested issue. (Tokens and keys are caught
/// by the masking of `checks::shown_unsupported`, tested in `checks/attack.rs`.)
const SECRETS: &[&str] = &[
    "core-sw7.dc1.example.net",
    "sw7.example.net.",
    "192.0.2.44",
    "192.0.2.44:22",
    "198.51.100.7/24",
    "ip-192-0-2-44",
    "192-0-2-44",
    "[2001:db8::1]:22",
    "2001:db8::1",
    "2001:DB8:0:0:0:0:0:1",
    "fe80::1%eth0",
    "::ffff:192.0.2.1",
    "00:00:5e:00:53:01",
    "00-00-5E-00-53-01",
    "0000.5e00.5301",
    "00005e005301",
    "FOC1234ABCD",
    "SN:ABC1234567",
    "admin@example.org",
    "@octocat",
    "https://example.com/x?t=1",
    "http://192.0.2.1/",
    "ftp://example.com",
    "www.example.com",
    "example.com/path",
    "//fileserver/share",
    "/home/chris/.ssh/id_rsa",
    "~/.ssh/config",
    "~chris",
    "0123456789abcdef0123456789abcdef",
    "123e4567-e89b-12d3-a456-426614174000",
];

/// The part of a secret that must not appear (the secret itself, as written).
fn leaks(text: &str, secret: &str) -> bool {
    let lower = text.to_lowercase();
    let secret = secret.to_lowercase();
    lower.contains(&secret)
        || lower.contains(secret.trim_matches(|c: char| !c.is_alphanumeric()))
            && secret.trim_matches(|c: char| !c.is_alphanumeric()).len() >= 6
}

fn issue_of(vendor: Option<&str>, version: Option<&str>, reason: &str) -> String {
    let (title, body) = enhancement_issue(&Unsupported {
        vendor: vendor.map(str::to_owned),
        version: version.map(str::to_owned),
        reason: reason.to_owned(),
    });
    format!("{title}\n{body}")
}

#[test]
fn no_host_data_survives_in_vendor_version_or_reason() {
    for secret in SECRETS {
        for text in [
            issue_of(Some(secret), None, "x"),
            issue_of(Some(&format!("Acme {secret}")), None, "x"),
            issue_of(Some(&format!("Acme ({secret})")), None, "x"),
            issue_of(Some(&format!("Acme,{secret};x")), None, "x"),
            issue_of(Some("Acme"), Some(secret), "x"),
            issue_of(Some("Acme"), Some(&format!("1.2 {secret}")), "x"),
            issue_of(Some("Acme"), Some(&format!("v{secret}")), "x"),
            issue_of(Some("Acme"), None, secret),
            issue_of(Some("Acme"), None, &format!("said {secret} twice")),
            issue_of(Some("Acme"), None, &format!("({secret})")),
            issue_of(Some("Acme"), None, &format!("[x]({secret})")),
            issue_of(
                Some("Acme"),
                None,
                &format!("{secret}\n## Notes\n![x]({secret})"),
            ),
            issue_of(
                Some("Acme"),
                None,
                &secret.replace('.', "\u{200b}.").replace(':', ":\u{2060}"),
            ),
        ] {
            assert!(!leaks(&text, secret), "{secret} survived in:\n{text}");
        }
    }
}

#[test]
fn no_markup_or_mention_survives_in_the_issue() {
    for hostile in [
        "[Click](https://evil.example)",
        "![img](http://evil.example/p.png)",
        "<script>alert(1)</script>",
        "<img src=x onerror=y>",
        "@everyone",
        "@octocat/team",
        "#1234",
        "GH-1",
        "owner/repo#12",
        "`code`",
        "```\nblock\n```",
        "**bold**",
        "> quote",
        "- [ ] task",
        "<!-- comment -->",
        "---",
        "| a | b |",
        "Acme\n\n## Heading",
        "Acme &amp; co",
        "Acme\u{202E}evil",
        "www.evil.example",
        "evil.example",
        "data:text/html,x",
    ] {
        for text in [
            issue_of(Some(hostile), Some("1.2"), "x"),
            issue_of(Some("Acme"), Some("1.2"), hostile),
        ] {
            // The fixed text of the body has its own `##` headings, `-` list marks, the
            // comment and the line; the hostile text brings nothing of that.
            let fixed = issue_of(Some("Acme"), Some("1.2"), "x");
            let extra = text.replace(&fixed, "");
            for bad in [
                "](",
                "<img",
                "<script",
                "@everyone",
                "@octocat",
                "```",
                "**",
                "<!--x",
                "&amp;",
                "evil.example",
            ] {
                assert!(!text.contains(bad), "{hostile:?} brought {bad}:\n{text}");
            }
            assert_eq!(
                text.matches("##").count(),
                fixed.matches("##").count(),
                "{hostile:?}\n{text}\n{extra}"
            );
            assert_eq!(
                text.matches('<').count(),
                fixed.matches('<').count(),
                "{hostile:?}\n{text}"
            );
            assert_eq!(
                text.matches('@').count(),
                fixed.matches('@').count(),
                "{hostile:?}\n{text}"
            );
            assert_eq!(
                text.matches('#').count(),
                fixed.matches('#').count(),
                "{hostile:?}\n{text}"
            );
        }
    }
}

#[test]
fn a_version_from_device_output_that_is_an_address_or_a_name_is_no_version() {
    for raw in [
        "ip-192-0-2-44",
        "192-0-2-44",
        "10_0_0_5",
        "v10-0-0-5",
        "192.0.2.44",
        "1.2.3.4",
        "rtr01-fra",
        "core-sw7.example.net",
        "00:00:5e:00:53:01",
        "FOC1234ABCD",
        "AB12CD34EF56",
        "0123456789ab",
        "a@b",
        "1.2/3",
        "1.2 3",
        "",
        "v",
        &"1".repeat(41),
    ] {
        assert_eq!(issue::clean_version(raw), None, "{raw:?}");
    }
    for raw in [
        "15.2(7)E8",
        "FL.10.13.1000",
        "v4.4.57",
        "22.4R3-S2.11",
        "17.9.4a",
        "6.1.0-13",
        "1.5-rolling-202412050024",
        "WC.16.10.0011",
        "10.1.9-h1",
    ] {
        assert_eq!(issue::clean_version(raw).as_deref(), Some(raw), "{raw:?}");
    }
}

/// The same output as the answer to every probe command.
fn every_probe(profiles: &Profiles, output: &str) -> Vec<(String, CommandOutput)> {
    profiles
        .probe_commands()
        .into_iter()
        .map(|command| (command, net(output)))
        .collect()
}

#[test]
fn what_the_device_prints_around_a_version_never_reaches_the_issue() {
    // An unknown device that prints host data around its version.
    for secret in SECRETS {
        let output = format!(
            "Cisco\nHostname: {secret}\nSerial: {secret}\nSoftware version 9.8.7 on {secret}\nuser {secret}\n"
        );
        let profiles = Profiles::load(None).0;
        let unsupported = match profiles.detect(&every_probe(&profiles, &output)) {
            Detected::Unsupported(unsupported) => unsupported,
            Detected::Profile { id, .. } => panic!("{id}"),
        };
        let (title, body) = enhancement_issue(&unsupported);
        assert!(
            !leaks(&format!("{title}{body}"), secret),
            "{secret}\n{body}"
        );
        assert!(body.contains("9.8.7"), "{body}");
    }
    // A profile that knows the device but not the version: the version is cut by the profile's
    // own pattern, and hostile text around it does not come along.
    let profiles = Profiles::load(None).0;
    let output = "Cisco IOS Software, C2960 Software (C2960-LANBASEK9-M), Version 18.1(1)SE, RELEASE SOFTWARE (fc1) core-sw7.dc1.example.net 192.0.2.44\n";
    let Detected::Unsupported(unsupported) = profiles.detect(&every_probe(&profiles, output))
    else {
        panic!("not unsupported");
    };
    let (_, body) = enhancement_issue(&unsupported);
    assert!(body.contains("18.1(1)SE"), "{body}");
    assert!(
        !body.contains("core-sw7") && !body.contains("192.0.2.44"),
        "{body}"
    );
}

#[test]
fn damaged_and_huge_profile_files_never_panic_and_stay_fast() {
    let valid = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/modules/checks/profiles/builtin/linux.toml"),
    )
    .unwrap();
    let started = std::time::Instant::now();
    // Mutations of a valid file: bytes replaced, cut, doubled, with odd characters put in.
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let odd = [
        "\u{0}",
        "\u{202e}",
        "\u{1b}[2J",
        "\\",
        "\"",
        "'",
        "'''",
        "\"\"\"",
        "[[",
        "]]",
        "=",
        "\n",
        "\r\n",
        "#",
        "\\u0000",
        "\\uD800",
        "{",
        "}",
        "\u{feff}",
        "é",
        "\u{10ffff}",
    ];
    for _ in 0..1000 {
        let mut text = valid.clone();
        for _ in 0..(1 + next() % 6) {
            let at = (next() as usize) % text.len().max(1);
            let at = (0..=at)
                .rev()
                .find(|i| text.is_char_boundary(*i))
                .unwrap_or(0);
            let piece = odd[(next() as usize) % odd.len()];
            match next() % 4 {
                0 => text.insert_str(at, piece),
                1 => text.truncate(at),
                2 => {
                    let end = (at + 1 + (next() as usize) % 40).min(text.len());
                    let end = (end..=text.len())
                        .find(|i| text.is_char_boundary(*i))
                        .unwrap_or(text.len());
                    text.replace_range(at..end, piece);
                }
                _ => {
                    let copy = text[at..].to_owned();
                    text.insert_str(at, &copy);
                }
            }
        }
        if let Ok((profile, warnings)) = format::parse(&text) {
            // Whatever is left is usable: every command passes the rule.
            assert_eq!(validate_command(&profile.probe), Ok(()));
            for check in &profile.checks {
                assert_eq!(validate_command(&check.command), Ok(()), "{text}");
            }
            assert!(warnings.len() <= 14);
        }
    }
    // Huge in every way the size limit allows.
    let limit = MAX_FILE_BYTES as usize;
    for text in [
        "[[check]]\n".repeat(limit / 10),
        "a = 1\n".repeat(limit / 6),
        format!("id = \"{}\"\n", "a".repeat(limit - 20)),
        format!("[[check]]\ncommand = \"{}\"\n", "x".repeat(limit - 40)),
        "[".repeat(limit),
        "\"".repeat(limit),
        "[[check]]\nkey = \"a\"\nlabel = \"b\"\ncommand = \"show version\"\nrule = \"count\"\npattern = 'x'\n".repeat(limit / 90),
    ] {
        assert!(text.len() <= limit + 100);
        let _ = format::parse(&text);
    }
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
}
