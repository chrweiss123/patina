// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the triage sets: the built-in sets, parsing good, bad and hostile files, the
//! read-only check and the live host guard.

use super::*;

fn no_rules() -> Vec<String> {
    Vec::new()
}

fn check(command: &str) -> Result<(), Refusal> {
    check_command(command, false, &no_rules())
}

#[test]
fn the_built_in_sets_pass_every_check() {
    let loaded = load(None, &no_rules());
    assert!(loaded.refused.is_empty(), "{:?}", loaded.refused);
    let names: Vec<&str> = loaded.sets.iter().map(|set| set.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Linux first response",
            "Linux network view",
            "Linux persistence check"
        ]
    );
    let first = &loaded.sets[0];
    assert!(first.builtin);
    assert!(!first.sudo);
    assert_eq!(first.id, "builtin:linux-first-response");
    assert_eq!(first.timeout, Duration::from_secs(60));
    assert_eq!(first.max_output, 256 * 1024);
    for command in ["who", "w", "last -n 20", "ps auxf", "ss -tupan", "ip addr"] {
        assert!(first.commands.iter().any(|c| c == command), "{command}");
    }
    // A pager would wait for a key: the commands that use one are told not to.
    for set in &loaded.sets {
        for command in &set.commands {
            if command.starts_with("systemctl") || command.starts_with("journalctl") {
                assert!(command.contains("--no-pager"), "{command}");
            }
        }
    }
}

#[test]
fn reading_commands_pass() {
    for command in [
        "who",
        "w",
        "last -n 20",
        "ps auxf",
        "ss -tupan",
        "ip addr",
        "ip -brief link show",
        "df -h",
        "uptime",
        "journalctl -n 200 --no-pager",
        "systemctl --failed --no-pager",
        "systemctl status sshd --no-pager",
        "crontab -l",
        "crontab -u ops -l",
        "ls -la /tmp ~/.ssh",
        "find /tmp -mtime -2 -ls",
        "iptables -L -n -v",
        "iptables -t nat -S",
        "/usr/bin/id",
        "date",
        "hostname -f",
        "show version",
        "terminal length 0",
        "ip -6 route",
        "ip -s -f inet addr",
        "ip --brief addr",
        "ss -s",
        "dmesg -T",
        "date -u",
        "sort -n /etc/passwd",
        "resolvectl dns eth0",
        "smartctl -a /dev/sda",
        "ls -la /etc/cron.d/*",
        "cat ~/.ssh/id_*.pub",
        "lastlog",
        "file /tmp/x",
    ] {
        assert_eq!(check(command), Ok(()), "{command}");
    }
}

#[test]
fn chaining_redirecting_and_substituting_are_refused() {
    for (command, c) in [
        ("who; rm -rf /", ';'),
        ("who && reboot", '&'),
        ("who & disown", '&'),
        ("ps aux | grep x", '|'),
        ("cat /etc/passwd > /tmp/x", '>'),
        ("cat < /etc/shadow", '<'),
        ("echo `id`", '`'),
        ("echo $(id)", '$'),
        ("ls $HOME", '$'),
        ("(id)", '('),
        ("{ id; }", '{'),
        ("ls \\; rm x", '\\'),
        ("!!", '!'),
        ("ls # comment", '#'),
        ("ls \"/tmp\"", '"'),
        ("r''m -rf /", '\''),
    ] {
        assert_eq!(check(command), Err(Refusal::ShellChar(c)), "{command}");
    }
}

#[test]
fn hostile_bytes_are_refused() {
    assert_eq!(check(""), Err(Refusal::Empty));
    assert_eq!(check("   "), Err(Refusal::Empty));
    assert_eq!(
        check(&"a".repeat(MAX_COMMAND_BYTES + 1)),
        Err(Refusal::TooLong)
    );
    for command in [
        "who\nrm -rf /",
        "who\rreboot",
        "r\u{1}m -rf /",
        "ls\u{202e}",
        "ls\u{200b}",
        "ls\t-la",
        "ls ü",
        "who\u{0}",
    ] {
        assert_eq!(check(command), Err(Refusal::NotPrintable), "{command:?}");
    }
}

#[test]
fn programs_that_run_others_or_change_things_are_refused() {
    for (command, word) in [
        ("sh -c id", "sh"),
        ("/bin/bash -c id", "bash"),
        ("env ls", "env"),
        ("xargs rm", "xargs"),
        ("timeout 5 rm x", "timeout"),
        ("python3 -c print", "python3"),
        ("awk -f /tmp/x", "awk"),
        ("curl http://example.com/x", "curl"),
        ("ssh root@db-1.example.net", "ssh"),
        ("less /var/log/syslog", "less"),
        ("top", "top"),
        ("tcpdump -w /tmp/x", "tcpdump"),
        ("busctl call org.freedesktop.login1", "busctl"),
        ("docker exec x id", "docker"),
        ("openssl enc -out /tmp/x", "openssl"),
        ("vim /etc/hosts", "vim"),
    ] {
        assert_eq!(check(command), Err(Refusal::Runs(word.into())), "{command}");
    }
    for (command, word) in [
        ("rm -r /tmp/x", "rm"),
        ("mv a b", "mv"),
        ("tee /etc/hosts", "tee"),
        ("kill 1234", "kill"),
        ("sed -i s/a/b/ f", "sed"),
        ("apt install nmap", "apt"),
        ("mkfs.ext4 /dev/sda1", "mkfs.ext4"),
        ("systemctl stop sshd", "systemctl"),
        ("systemctl enable --now x", "systemctl"),
        ("crontab -e", "crontab"),
        ("crontab -r", "crontab"),
        ("crontab /tmp/evil", "crontab"),
        ("crontab -l -r", "crontab"),
        ("find / -name x -delete", "find"),
        ("find / -exec id", "find"),
        ("find / -fprint /tmp/x", "find"),
        ("ip link set eth0 down", "ip"),
        ("ip route add default via 192.0.2.1", "ip"),
        ("iptables -F", "iptables"),
        ("iptables -L -F", "iptables"),
        ("date -s 2020-01-01", "date"),
        ("date --set=2020-01-01", "date"),
        ("hostname evil", "hostname"),
        ("journalctl --vacuum-size=1M", "journalctl"),
        ("dmesg -c", "dmesg"),
        ("configure terminal", "configure"),
        ("copy running-config startup-config", "copy"),
        ("reload", "reload"),
        ("hostnamectl set-hostname x", "hostnamectl"),
        ("ss -tK dst 192.0.2.7", "ss"),
        ("ss --kill", "ss"),
        ("ip -batch /tmp/cmds", "ip"),
        ("sort -o /etc/passwd /tmp/x", "sort"),
        ("uniq /tmp/a /etc/hosts", "uniq"),
        ("loginctl terminate-session 3", "loginctl"),
        ("timedatectl set-time 10:00", "timedatectl"),
        ("ip -ba /tmp/cmds", "ip"),
        ("ip --batch /tmp/cmds", "ip"),
        ("ip -b /tmp/cmds", "ip"),
        ("ip -fo -b /tmp/cmds", "ip"),
        ("ip netns exec blue id", "ip"),
        ("ss -tD /tmp/x", "ss"),
        ("ss --diag=/tmp/x", "ss"),
        ("sort -uo /etc/passwd /tmp/x", "sort"),
        ("sort --compress-program=evil /tmp/x", "sort"),
        ("dmesg -Tc", "dmesg"),
        ("dmesg --read-clear", "dmesg"),
        ("date -us 2020-01-01", "date"),
        ("hostname -Fb /tmp/x", "hostname"),
        ("systemctl -H ops@web-1.example.com status", "systemctl"),
        ("systemctl --host=web-1.example.com status", "systemctl"),
        ("timedatectl -H web-1.example.com status", "timedatectl"),
        (
            "loginctl --host web-1.example.com list-sessions",
            "loginctl",
        ),
        ("resolvectl dns eth0 192.0.2.53", "resolvectl"),
        ("resolvectl domain eth0 example.net", "resolvectl"),
        ("resolvectl flush-caches", "resolvectl"),
        ("file -C -m /tmp/magic", "file"),
        ("lastlog -C -u ops", "lastlog"),
        ("faillock --user ops --reset", "faillock"),
        ("smartctl -t long /dev/sda", "smartctl"),
        ("smartctl --smart=off /dev/sda", "smartctl"),
        ("history -c", "history"),
        ("cd /tmp", "cd"),
        ("export PATH", "export"),
        ("csplit /tmp/x 10", "csplit"),
        ("wg set wg0 peer x remove", "wg"),
    ] {
        assert_eq!(
            check(command),
            Err(Refusal::Changes(word.into())),
            "{command}"
        );
    }
    assert_eq!(check("LD_PRELOAD=/tmp/x.so id"), Err(Refusal::Assignment));
    for (command, word) in [
        ("nmap --script x 192.0.2.7", "nmap"),
        ("coredumpctl debug", "coredumpctl"),
        ("fc -s", "fc"),
        ("taskset -c 0 id", "taskset"),
        ("setpriv --reuid=0 id", "setpriv"),
    ] {
        assert_eq!(check(command), Err(Refusal::Runs(word.into())), "{command}");
    }
}

#[test]
fn file_patterns_only_in_paths_from_the_root_or_home() {
    // A pattern in the working folder can turn into an option (a file named `-delete`).
    for command in [
        "find * -name x",
        "ls -la *",
        "cat ?",
        "ls [a-z]*",
        "/usr/bin/r* -rf /tmp/x",
        "/usr/bin/i?",
        "cat ~ops/*",
    ] {
        assert_eq!(check(command), Err(Refusal::Pattern), "{command}");
    }
    assert_eq!(check("ls -la /tmp/*"), Ok(()));
    assert_eq!(check("ls -la ~/.config/*"), Ok(()));
}

#[test]
fn sudo_only_where_the_set_allows_it_and_without_options() {
    assert_eq!(check("sudo ss -tupan"), Err(Refusal::Sudo));
    assert_eq!(check_command("sudo ss -tupan", true, &no_rules()), Ok(()));
    assert_eq!(
        check_command("sudo -u root id", true, &no_rules()),
        Err(Refusal::Sudo)
    );
    assert_eq!(check_command("sudo", true, &no_rules()), Err(Refusal::Sudo));
    // What follows sudo is checked like any command.
    assert_eq!(
        check_command("sudo sudo id", true, &no_rules()),
        Err(Refusal::Runs("sudo".into()))
    );
    assert_eq!(
        check_command("sudo rm x", true, &no_rules()),
        Err(Refusal::Changes("rm".into()))
    );
    assert_eq!(
        check_command("sudo LD_PRELOAD=x id", true, &no_rules()),
        Err(Refusal::Assignment)
    );
}

#[test]
fn the_live_host_guard_refuses_what_it_calls_dangerous() {
    // The user's own rule.
    let rules = vec!["uptime".to_owned(), "ss -t".to_owned()];
    assert_eq!(
        check_command("uptime", false, &rules),
        Err(Refusal::Dangerous("uptime".into()))
    );
    assert_eq!(
        check_command("ss -tupan", false, &rules),
        Err(Refusal::Dangerous("ss -t".into()))
    );
    assert_eq!(check_command("ss -s", false, &rules), Ok(()));
    // The built-in rules count even when the user's list is empty.
    assert!(
        crate::guard::dangerous("init 0", &crate::config::default_confirm_commands()).is_some()
    );
    assert!(check("init 0").is_err());
    // A built-in set whose command the user's list calls dangerous is not offered.
    let loaded = load(None, &["who".to_owned()]);
    assert_eq!(loaded.sets.len(), 2);
    assert_eq!(loaded.refused.len(), 1);
    assert!(loaded.refused[0].message().contains("linux-first-response"));
}

const GOOD: &str = r#"
# A set of my own
name = "Web host look"
description = "Logs and sockets"
sudo = true
timeout = 20
max_output_kib = 64
commands = [
  "sudo ss -tlpn",   # listening sockets
  "  df -h  ",
]
"#;

#[test]
fn a_good_set_file_is_read() {
    let set = parse("web", GOOD, false, &no_rules()).expect("good set");
    assert_eq!(set.id, "user:web");
    assert_eq!(set.name, "Web host look");
    assert_eq!(set.description, "Logs and sockets");
    assert!(set.sudo);
    assert!(!set.builtin);
    assert_eq!(set.timeout, Duration::from_secs(20));
    assert_eq!(set.max_output, 64 * 1024);
    assert_eq!(set.commands, ["sudo ss -tlpn", "df -h"]);
}

#[test]
fn bad_set_files_are_refused_with_their_reasons() {
    let cases: [(&str, Problem); 9] = [
        ("commands = [\"who\"]", Problem::NoName),
        ("name = \"x\"", Problem::NoCommands),
        ("name = \"x\"\ncommands = []", Problem::NoCommands),
        (
            "name = \"x\"\ncommands = [\"who\"]\ncolor = 1",
            Problem::UnknownKey("color".into()),
        ),
        (
            "name = \"x\"\ncommands = [\"who\"]\ntimeout = 9999",
            Problem::WrongType("timeout".into()),
        ),
        (
            "name = \"x\"\ncommands = [\"who\"]\ntimeout = 1",
            Problem::WrongType("timeout".into()),
        ),
        (
            "name = \"x\"\ncommands = \"who\"",
            Problem::WrongType("commands".into()),
        ),
        (
            "name = \"x\"\nname = \"y\"\ncommands = [\"who\"]",
            Problem::DuplicateKey("name".into()),
        ),
        (
            "name = \"x\"\n[extra]\ncommands = [\"who\"]",
            Problem::Syntax(2),
        ),
    ];
    for (text, problem) in cases {
        let problems = parse("bad", text, false, &no_rules()).expect_err(text);
        assert!(problems.contains(&problem), "{text}: {problems:?}");
    }
    // One bad command refuses the whole set.
    let text = "name = \"x\"\ncommands = [\"who\", \"who; reboot\", \"sudo id\"]";
    let problems = parse("bad", text, false, &no_rules()).expect_err("bad commands");
    assert_eq!(
        problems,
        [
            Problem::Command(2, Refusal::ShellChar(';')),
            Problem::Command(3, Refusal::Sudo)
        ]
    );
    let many = format!(
        "name = \"x\"\ncommands = [{}]",
        vec!["\"who\""; MAX_COMMANDS + 1].join(",")
    );
    assert!(parse("many", &many, false, &no_rules())
        .expect_err("too many")
        .contains(&Problem::TooManyCommands));
}

#[test]
fn hostile_names_are_one_clean_line() {
    let text = "name = \"evil\\u202e name\"\ncommands = [\"who\"]";
    // The subset's strings keep the characters; the set's name is cleaned.
    if let Ok(set) = parse("evil", text, false, &no_rules()) {
        assert!(!set.name.contains('\u{202e}'));
    }
    let long = format!("name = \"{}\"\ncommands = [\"who\"]", "n".repeat(500));
    let set = parse("long", &long, false, &no_rules()).expect("long name");
    assert!(set.name.chars().count() <= MAX_NAME_CHARS + 1);
}

#[test]
fn the_folder_is_read_with_limits_and_refusals() {
    let dir = crate::test_dir::TempDir::new();
    let folder = dir.0.join("triage");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("a-good.toml"), GOOD).unwrap();
    std::fs::write(
        folder.join("b-bad.toml"),
        "name = \"Bad\"\ncommands = [\"cat /etc/shadow > /tmp/x\"]",
    )
    .unwrap();
    std::fs::write(
        folder.join("c-same.toml"),
        "name = \"linux FIRST response\"\ncommands = [\"who\"]",
    )
    .unwrap();
    std::fs::write(
        folder.join("d-big.toml"),
        "#".repeat(MAX_FILE_BYTES as usize + 1),
    )
    .unwrap();
    std::fs::write(folder.join("e-bytes.toml"), [0xff, 0xfe, b'x']).unwrap();
    std::os::unix::fs::symlink(folder.join("a-good.toml"), folder.join("f-link.toml")).unwrap();
    std::fs::create_dir(folder.join("g-dir.toml")).unwrap();
    std::fs::write(folder.join("notes.txt"), "not a set").unwrap();
    let loaded = load(Some(&folder), &no_rules());
    let names: Vec<&str> = loaded.sets.iter().map(|set| set.name.as_str()).collect();
    assert_eq!(names.last(), Some(&"Web host look"));
    assert_eq!(loaded.sets.len(), 4);
    let refused: Vec<(&str, &Problem)> = loaded
        .refused
        .iter()
        .map(|refused| (refused.file.as_str(), &refused.problems[0]))
        .collect();
    assert_eq!(
        refused,
        [
            ("b-bad.toml", &Problem::Command(1, Refusal::ShellChar('>'))),
            ("c-same.toml", &Problem::SameName),
            ("d-big.toml", &Problem::TooLarge),
            ("e-bytes.toml", &Problem::NotUtf8),
            ("f-link.toml", &Problem::NotRegular),
            ("g-dir.toml", &Problem::NotRegular),
        ]
    );
    assert!(loaded.refused[0].message().contains("b-bad.toml"));
    // A missing folder is no set and no problem.
    assert_eq!(load(Some(&dir.0.join("none")), &no_rules()).sets.len(), 3);
}
