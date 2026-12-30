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
        "iptables -S",
        "/usr/bin/id",
        "date",
        "hostname -s",
        "ip -6 route",
        "ip -s -f inet addr",
        "ip --brief addr",
        "ss -s",
        "dmesg -T",
        "date -u",
        "grep -n sshd /var/log/auth.log",
        "grep -c -i failed /var/log/secure /var/log/auth.log",
        "lsof -i -n -P",
        "lsof -n -i:22",
        "rpm -qa",
        "rpm -Va --noscripts",
        "dpkg -l --no-pager",
        "dpkg -S /usr/bin/ssh --no-pager",
        "getent passwd",
        "nft list ruleset",
        "nft -a list table inet filter",
        "journalctl -u sshd --since=today --no-pager",
        "journalctl -b -1 -p err --no-pager",
        "journalctl _COMM=sshd -n 50 --no-pager",
        "systemctl list-units --type=service --state=running --no-pager",
        "loginctl list-sessions --no-pager",
        "timedatectl status",
        "head -n 50 /var/log/syslog",
        "tail -200 /var/log/messages",
        "sha256sum /usr/bin/ssh /usr/sbin/sshd",
        "stat /etc/passwd",
        "du -sh /var/log",
        "lsblk -f",
        "findmnt -l",
        "ps -eo pid,ppid,user,lstart,cmd --sort=-pcpu",
        "netstat -tulpn",
        "ss -tn state established",
        "ss -tln sport = :22",
        "uname -a",
        "last -F -n 50",
        "find /home -name authorized_keys -mtime -30 -ls",
        "find /tmp /var/tmp -perm -4000 -type f",
        "date +%F",
        "cat /proc/net/tcp /proc/loadavg",
        "cat /sys/class/net/eth0/address",
        "who -a",
        "id ops",
        "getfacl /etc/shadow",
        "ss -tn dst 192.0.2.7",
        "ss -tn dst 192.0.2.0/24 dport = :22",
        "ss -tn src 2001:db8::1",
        "df -h /var",
        "cat /etc/cron.d/*",
        "systemctl status user@1000.service --no-pager",
        "who am i",
        "smartctl -l error /dev/nvme0",
        "resolvectl dns eth0 --no-pager",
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

/// The commands the denylist before the allow rule refused: still refused, now because the
/// program is unknown or the form is not a reading one.
#[test]
fn programs_that_run_others_or_change_things_are_refused() {
    for command in [
        "sh -c id",
        "/bin/bash -c id",
        "env ls",
        "xargs rm",
        "timeout 5 rm x",
        "python3 -c print",
        "awk -f /tmp/x",
        "curl http://example.com/x",
        "ssh root@db-1.example.net",
        "less /var/log/syslog",
        "top",
        "tcpdump -w /tmp/x",
        "busctl call org.freedesktop.login1",
        "docker exec x id",
        "openssl enc -out /tmp/x",
        "vim /etc/hosts",
        "rm -r /tmp/x",
        "mv a b",
        "tee /etc/hosts",
        "kill 1234",
        "sed -i s/a/b/ f",
        "apt install nmap",
        "mkfs.ext4 /dev/sda1",
        "configure terminal",
        "copy running-config startup-config",
        "reload",
        "history -c",
        "cd /tmp",
        "export PATH",
        "csplit /tmp/x 10",
        "wg set wg0 peer x remove",
        "nmap --script x 192.0.2.7",
        "coredumpctl debug",
        "fc -s",
        "taskset -c 0 id",
        "setpriv --reuid=0 id",
        "sort -o /etc/passwd /tmp/x",
        "uniq /tmp/a /etc/hosts",
    ] {
        let name = command.split(' ').next().unwrap();
        let name = name.rsplit('/').next().unwrap();
        assert_eq!(
            check(command),
            Err(Refusal::Unknown(name.into())),
            "{command}"
        );
    }
    for (command, word) in [
        ("systemctl stop sshd", "stop"),
        ("systemctl enable --now x", "enable"),
        ("crontab -e", "-e"),
        ("crontab -r", "-r"),
        ("crontab /tmp/evil", "/tmp/evil"),
        ("crontab -l -r", "-r"),
        ("find / -name x -delete", "-delete"),
        ("find / -exec id", "-exec"),
        ("find / -fprint /tmp/x", "-fprint"),
        ("ip link set eth0 down", "set"),
        ("ip route add default via 192.0.2.1", "add"),
        ("iptables -F", "-F"),
        ("iptables -L -F", "-F"),
        ("date -s 2020-01-01", "-s"),
        ("date --set=2020-01-01", "--set=2020-01-01"),
        ("hostname evil", "evil"),
        ("journalctl --vacuum-size=1M", "--vacuum-size=1M"),
        ("dmesg -c", "-c"),
        ("hostnamectl set-hostname x", "set-hostname"),
        ("ss -tK dst 192.0.2.7", "-tK"),
        ("ss --kill", "--kill"),
        ("ip -batch /tmp/cmds", "-batch"),
        ("loginctl terminate-session 3", "terminate-session"),
        ("timedatectl set-time 10:00", "set-time"),
        ("ip -ba /tmp/cmds", "-ba"),
        ("ip --batch /tmp/cmds", "--batch"),
        ("ip -b /tmp/cmds", "-b"),
        ("ip -fo -b /tmp/cmds", "-fo"),
        ("ip netns exec blue id", "exec"),
        ("ss -tD /tmp/x", "-tD"),
        ("ss --diag=/tmp/x", "--diag=/tmp/x"),
        ("dmesg -Tc", "-Tc"),
        ("dmesg --read-clear", "--read-clear"),
        ("date -us 2020-01-01", "-us"),
        ("hostname -Fb /tmp/x", "-Fb"),
        ("systemctl -H ops@web-1.example.com status", "-H"),
        (
            "systemctl --host=web-1.example.com status",
            "--host=web-1.example.com",
        ),
        ("timedatectl -H web-1.example.com status", "-H"),
        ("loginctl --host web-1.example.com list-sessions", "--host"),
        ("resolvectl dns eth0 192.0.2.53", "192.0.2.53"),
        ("resolvectl domain eth0 example.net", "example.net"),
        ("resolvectl flush-caches", "flush-caches"),
        ("file -C -m /tmp/magic", "-C"),
        ("lastlog -C -u ops", "-C"),
        ("smartctl -t long /dev/sda", "-t"),
        ("smartctl --smart=off /dev/sda", "--smart=off"),
    ] {
        let name = command.split(' ').next().unwrap();
        assert_eq!(
            check(command),
            Err(Refusal::Argument(name.into(), word.into())),
            "{command}"
        );
    }
    assert_eq!(check("LD_PRELOAD=/tmp/x.so id"), Err(Refusal::Assignment));
}

/// Ways around the denylist the allow rule closes (found in the review before 2.6): each was
/// accepted by the old check.
#[test]
fn bypasses_of_the_old_denylist_are_refused() {
    // A program of somebody's choosing under a known name, or one nobody listed.
    for (command, name) in [
        ("/tmp/x/cat /etc/hosts", "/tmp/x/cat"),
        ("./ps aux", "./ps"),
        ("~/bin/ls", "~/bin/ls"),
        ("/home/ops/who", "/home/ops/who"),
        ("/usr/local/bin/id", "/usr/local/bin/id"),
        ("/usr/bin/../../tmp/id", "/usr/bin/../../tmp/id"),
    ] {
        assert_eq!(
            check(command),
            Err(Refusal::Unknown(name.into())),
            "{command}"
        );
    }
    for command in [
        "python3.12 -m http.server",
        "perl5.36 -e 1",
        "bash5 -c id",
        "rbash -c id",
        "pwsh -c id",
        "julia -e 1",
        "Rscript -e 1",
        "aria2c http://example.com/x",
        "wget2 http://example.com/x",
        "nc.openbsd 192.0.2.7 4444",
        "vim.basic /etc/hosts",
        "pdsh -w web-1 id",
        "ansible all -m shell",
        "nsupdate /tmp/x",
        "chronyc makestep",
        "ntpdate pool.example.net",
        "systemd-resolve --flush-caches",
        "setcap cap_net_raw+ep /tmp/x",
        "auditd",
        "journalctl2",
        "install -m 755 /tmp/x /usr/bin/x",
        "sort --compress-program=/tmp/x /etc/hosts",
        "zcat /var/log/syslog.1.gz",
        "rev /etc/hosts",
        "tr a-z A-Z",
        "show version",
        "terminal length 0",
    ] {
        assert!(
            matches!(check(command), Err(Refusal::Unknown(_))),
            "{command}: {:?}",
            check(command)
        );
    }
    // Reading forms that write, act, never end or reach another host.
    for command in [
        "journalctl -f",
        "journalctl --follow",
        "journalctl --rotate",
        "journalctl --flush",
        "journalctl --setup-keys",
        "tail -f /var/log/syslog",
        "tail -F /var/log/syslog",
        "tail --follow=name /var/log/syslog",
        "free -s 1",
        "netstat -c",
        "ss -E",
        "lsof -r 1",
        "lsof +r 1",
        "lspci -Q",
        "lsusb -D /dev/bus/usb/001/001",
        "dmesg -H",
        "dmesg -w",
        "dmesg -n 1",
        "dmesg -D",
        "findmnt -p",
        "systemctl -M container status",
        "systemctl kill sshd",
        "systemctl daemon-reload",
        "systemctl edit sshd",
        "systemctl --root=/tmp status",
        "systemctl status -- -x",
        "ls -- -la",
        "crontab -u ops",
        "crontab -u -l",
        "find / -execdir id",
        "find / -okdir id",
        "find / -fls /tmp/x",
        "find / -fprintf /tmp/x %p",
        "find / -name x -newer /tmp/a -delete",
        "find /tmp -D exec",
        "grep -r root /etc",
        "grep -R root /etc",
        "grep -f /etc/shadow /etc/passwd",
        "grep --devices=read x /var/log/syslog",
        "grep root",
        "getent hosts example.com",
        "getent ahosts example.com",
        "nft -f /tmp/rules",
        "nft flush ruleset",
        "nft add rule inet filter input drop",
        "nft -i",
        "iptables -L -M /tmp/modprobe",
        "iptables -L --modprobe=/tmp/x",
        "iptables -t nat -A PREROUTING",
        "ip -force -batch /tmp/x",
        "ip route get 192.0.2.1",
        "ip monitor",
        "ip netns add blue",
        "ip -n blue link",
        "rpm -e openssh",
        "rpm -i /tmp/x.rpm",
        "rpm -qa --eval=x",
        "rpm --dbpath=/tmp -qa",
        "rpm -U /tmp/x.rpm",
        "dpkg -i /tmp/x.deb",
        "dpkg --purge openssh-server",
        "dpkg -l --admindir=/tmp",
        "smartctl -a /dev/watchdog",
        "smartctl -a /dev/sda/../watchdog",
        "smartctl -s on /dev/sda",
        "smartctl -X /dev/sda",
        "hostname -b x",
        "hostname --file /tmp/x",
        "date -f /tmp/dates",
        "date +%F +%T",
        "who --dns -- -x",
        "file -s /dev/sda",
        "lsattr -R /",
        "md5sum -c /tmp/list",
        "resolvectl query example.com",
        "resolvectl revert eth0",
        "loginctl kill-user ops",
        "loginctl lock-sessions",
        "timedatectl set-ntp false",
        "localectl set-keymap us",
        "hostnamectl hostname evil",
        "cat -",
        "cat",
        "head -n 5",
        "id -- -x",
        "ps aux -- x",
        "w -x",
        "last -f /dev/watchdog",
        "last --file=/dev/watchdog",
    ] {
        assert!(
            matches!(check(command), Err(Refusal::Argument(..))),
            "{command}: {:?}",
            check(command)
        );
    }
    // Reading that acts: device files (opening `/dev/watchdog` arms it), log buffers that
    // reading empties (the system's logger would never see those messages), links out of
    // `/proc` and `..`.
    for command in [
        "cat /dev/watchdog",
        "head -c 1 /dev/watchdog0",
        "cat /dev/../dev/watchdog",
        "cat /etc/../dev/watchdog",
        "cat ~/../../dev/watchdog",
        "cat /d?v/watchdog",
        "cat /*/watchdog",
        "cat /[d]ev/watchdog",
        "cat /proc/kmsg",
        "cat /proc/km?g",
        "cat /proc/*/environ",
        "cat /proc/self/root/dev/watchdog",
        "cat /proc/1/cwd/watchdog",
        "cat /proc/self/fd/0",
        "cat /proc/1/task/1/root/dev/watchdog",
        "cat /proc/1/map_files/x",
        "cat /sys/kernel/debug/tracing/trace_pipe",
        "cat /sys/kernel/tracing/trace_pipe",
        "cat /sys/kernel/tracing/per_cpu/cpu0/trace_pipe_raw",
        "cat /dev/stdin",
        "cat /dev/tcp/192.0.2.7/80",
        "tail -n 1 /dev/kmsg",
        "file /dev/watchdog",
        "lsattr /dev/watchdog",
        "strings /dev/mem",
        "grep x /dev/mem",
        "wc -c /dev/zero",
        "sha256sum /dev/sda",
        "cat watchdog",
        "cat ./watchdog",
        "cat ~+/watchdog",
        "cat ~-/watchdog",
        "cat ~root/.ssh/authorized_keys",
        "cat /etc/./../dev/watchdog",
    ] {
        assert!(
            matches!(check(command), Err(Refusal::Path(_) | Refusal::Pattern)),
            "{command}: {:?}",
            check(command)
        );
    }
    // A pager would wait for a key; a delay without a count never ends.
    for (command, program) in [
        ("journalctl -n 50", "journalctl"),
        ("systemctl status sshd", "systemctl"),
        ("loginctl list-sessions", "loginctl"),
        ("sudo journalctl -u sshd", "journalctl"),
    ] {
        assert_eq!(
            check_command(command, true, &no_rules()),
            Err(Refusal::Pager(program.into())),
            "{command}"
        );
    }
    assert_eq!(
        check("vmstat 1"),
        Err(Refusal::Argument("vmstat".into(), String::new()))
    );
    assert_eq!(check("vmstat 1 5"), Ok(()));
    assert_eq!(
        check("cat /proc/kcore"),
        Err(Refusal::Path("/proc/kcore".into()))
    );
    // Found by the second review: optional values, response files, settings through a
    // log name, a value counted as an operand, DNS, kernel modules, utmp files, decompressors.
    for command in [
        "grep x --color /dev/watchdog /etc/hostname",
        "grep --color /proc/kmsg x /etc/hostname",
        "strings -n @/dev/watchdog /etc/hostname",
        "strings @/proc/kmsg",
        "smartctl -l scterc,70,70 /dev/sda",
        "smartctl -l scterc,0,0 /dev/sda",
        "smartctl --log=scttempint,1,p /dev/sda",
        "smartctl -l sataphy,reset /dev/sda",
        "vmstat -S M 1",
        "rpm -Va",
        "rpm -V openssh-server",
        "rpm -qa --noscripts",
        "lsof -n -i@x.attacker.example",
        "ss -t dst x.attacker.example",
        "ss -t dst cafe.de",
        "ss -t dst 192.0.2.7:ssh.attacker.example",
        "who watchdog",
        "who am watchdog",
        "users watchdog",
        "hostname -f",
        "hostname --fqdn",
        "hostname -A",
        "who --lookup",
        "last -d",
        "last --dns",
        "ss -r",
        "ss --resolve",
        "ss -S",
        "ss -d",
        "ss -tw",
        "file -p /etc/passwd",
        "file -z /tmp/x.gz",
        "lsusb -v",
        "iptables -t nat -L -n",
        "iptables -t raw -S",
        "journalctl -D /var/log/journal --no-pager",
        "journalctl -n /dev/watchdog --no-pager",
        "journalctl --since /dev/watchdog --no-pager",
        "ls /net/attacker.example",
        "stat /net/attacker.example/x",
        "lsns -p @/dev/watchdog",
    ] {
        assert!(
            matches!(check(command), Err(Refusal::Argument(..))),
            "{command}: {:?}",
            check(command)
        );
    }
    for command in [
        "df /dev/watchdog",
        "cat /etc/.[.]/dev/watchdog",
        "cat /etc/.[.]/proc/kmsg",
        "head -c 1 ~/.[.]/.[.]/dev/watchdog",
        "cat ~/dev/watchdog",
        "cat ~/proc/kmsg",
        "cat /etc/.*",
        "cat /etc/*/passwd",
        "cat /sys/bus/pci/devices/0000:00:1f.3/config",
        "cat /sys/class/net/eth0/device/config",
        "cat /sys/bus/pci/devices/0000:00:1f.3/resource0",
        "cat /sys/bus/pci/devices/0000:00:1f.3/rom",
        "cat /proc/bus/pci/00/1f.3",
        "cat /sys/kernel/debug/kmemleak",
        "cat /sys/kernel/tracing/trace",
        "cat /run/initctl",
        "cat /net/attacker.example/x",
    ] {
        assert!(
            matches!(check(command), Err(Refusal::Path(_) | Refusal::Pattern)),
            "{command}: {:?}",
            check(command)
        );
    }
    for (command, program) in [
        ("netstat -tulp", "netstat"),
        ("lsof -i", "lsof"),
        ("lsof -iTCP:domain", "lsof"),
        ("iptables -L", "iptables"),
        ("iptables -L -v --line-numbers", "iptables"),
    ] {
        assert_eq!(
            check(command),
            Err(Refusal::Numeric(program.into())),
            "{command}"
        );
    }
    for (command, program) in [
        ("dpkg -l", "dpkg"),
        ("dpkg-query -s openssh-server", "dpkg-query"),
        ("resolvectl status", "resolvectl"),
        ("resolvectl", "resolvectl"),
    ] {
        assert_eq!(
            check(command),
            Err(Refusal::Pager(program.into())),
            "{command}"
        );
    }
    // Characters beyond the allowed ones.
    for command in ["^who^rm", "ls %1^", "date +%F^"] {
        assert_eq!(check(command), Err(Refusal::ShellChar('^')), "{command}");
    }
    // What follows sudo goes through the same rule.
    for command in [
        "sudo /tmp/x/cat /etc/shadow",
        "sudo cat /dev/watchdog",
        "sudo tail -f /x",
    ] {
        assert!(
            check_command(command, true, &no_rules()).is_err(),
            "{command}"
        );
    }
    assert_eq!(
        check_command("sudo cat /etc/shadow", true, &no_rules()),
        Ok(())
    );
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
        Err(Refusal::Unknown("sudo".into()))
    );
    assert_eq!(
        check_command("sudo rm x", true, &no_rules()),
        Err(Refusal::Unknown("rm".into()))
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
