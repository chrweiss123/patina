use super::reference::dangerous_reference;
use super::*;

fn read(line: &str) -> Plan {
    match classify(line) {
        Class::Read(plan) => plan,
        other => panic!("{line:?} should read, is {other:?}"),
    }
}

fn writes(line: &str) -> Why {
    match classify(line) {
        Class::Write(why) => why,
        other => panic!("{line:?} should be writing, is {other:?}"),
    }
}

fn denied(line: &str) {
    assert!(
        matches!(classify(line), Class::Denied(_)),
        "{line:?} should be denied, is {:?}",
        classify(line)
    );
}

#[test]
fn plain_reading_commands_pass() {
    for line in [
        "ls",
        "ls -la /var/log",
        "ls -l --color=auto /tmp",
        "cat /etc/os-release",
        "head -n 20 /var/log/syslog",
        "head -20 /var/log/syslog",
        "tail -n5 /var/log/syslog",
        "grep -i error /var/log/syslog",
        "grep -n 'out of memory' /var/log/kern.log",
        "grep -e a -e b file",
        "find /var/log -name '*.log' -mtime -1",
        "find . -type f -size +10M",
        "ps aux",
        "ps -ef",
        "ps -eo pid,comm,args --sort=-pcpu",
        "ps -p 1 -o comm",
        "df -h",
        "du -sh /var/log",
        "free -h",
        "uname -a",
        "uptime",
        "id",
        "whoami",
        "hostname -f",
        "date +%s",
        "date -u",
        "lsblk -f",
        "systemctl status sshd",
        "systemctl --no-pager list-units --failed",
        "systemctl is-active nginx",
        "journalctl -u nginx -n 50 --no-pager",
        "journalctl -p err -b",
        "ip a",
        "ip -br addr show",
        "ip route",
        "ip -4 r show table main",
        "ss -tulpn",
        "git status",
        "git log --oneline -n 10",
        "git diff HEAD~1",
        "git show HEAD",
        "git -C /srv/app status",
        "git branch -a",
        "git branch --list 'feat*'",
        "git branch --list -- 'feat*'",
        "git log -- src",
        "git diff HEAD -- a b",
        "kubectl get pods -n default",
        "kubectl describe node worker1",
        "kubectl logs mypod --tail=100",
        "ps aux | grep nginx | wc -l",
        "ls | sort | uniq -c | head -5",
        "df -h && uptime",
        "uptime ; whoami",
        "false_is_not_here || uptime",
        "echo 'a $b `c` d'",
        "grep \"two words\" file",
        "cat 'file with space'",
    ] {
        if line.starts_with("false_is") {
            assert!(matches!(classify(line), Class::Write(Why::NotListed(_))));
            continue;
        }
        read(line);
    }
}

#[test]
fn everything_else_is_writing() {
    for (line, name) in [
        ("rm -rf /tmp/x", "rm"),
        ("sudo ls", "sudo"),
        ("xargs rm", "xargs"),
        ("env ls", "env"),
        ("sed -i s/a/b/ f", "sed"),
        ("sed -n 1p f", "sed"),
        ("awk 'BEGIN{system(\"x\")}'", "awk"),
        ("tee out", "tee"),
        ("dd if=a of=b", "dd"),
        ("sh -c ls", "sh"),
        ("bash", "bash"),
        ("eval ls", "eval"),
        ("exec ls", "exec"),
        ("cd /tmp", "cd"),
        ("export A=1", "export"),
        ("alias ls=rm", "alias"),
        ("source x", "source"),
        ("nohup ls", "nohup"),
        ("time ls", "time"),
        ("command ls", "command"),
        ("python3 -c 1", "python3"),
        ("curl http://x", "curl"),
        ("ssh host ls", "ssh"),
        ("mount /dev/x /mnt", "mount"),
        ("kill 1", "kill"),
        ("touch x", "touch"),
        ("mv a b", "mv"),
    ] {
        assert_eq!(writes(line), Why::NotListed(name.to_owned()), "{line}");
    }
}

#[test]
fn shell_syntax_that_can_write_is_writing() {
    for (line, why) in [
        ("ls > out", Why::Redirection),
        ("ls >> out", Why::Redirection),
        ("ls 2>&1", Why::Redirection),
        ("ls &> out", Why::Redirection),
        ("cat < /etc/passwd", Why::Redirection),
        ("cat <<EOF", Why::Redirection),
        ("cat <(ls)", Why::Redirection),
        ("ls |& cat", Why::Redirection),
        ("ls > /dev/null", Why::Redirection),
        ("echo $(id)", Why::Expansion),
        ("echo `id`", Why::Expansion),
        ("echo $HOME", Why::Expansion),
        ("echo ${HOME}", Why::Expansion),
        ("echo \"$HOME\"", Why::Expansion),
        ("echo \"`id`\"", Why::Expansion),
        ("echo !!", Why::Expansion),
        ("echo 'a!b'", Why::Expansion),
        ("ls &", Why::Grouping),
        ("ls & ls", Why::Grouping),
        ("(ls)", Why::Grouping),
        ("{ ls; }", Why::Grouping),
        ("echo \\n", Why::Backslash),
        ("echo 'a\\b'", Why::Backslash),
        ("# ls", Why::Comment),
        ("ls *.log", Why::Glob),
        ("ls ~", Why::Glob),
        ("ls ~/x", Why::Glob),
        ("ls a?", Why::Glob),
        ("ls [ab]", Why::Glob),
        ("^ls", Why::Caret),
        ("FOO=1 ls", Why::Assignment),
        ("PATH=/tmp ls", Why::Assignment),
        ("ls\nrm x", Why::Hidden),
        ("ls\trm", Why::Hidden),
        ("ls \u{202e}x", Why::Hidden),
        ("ls \u{200b}x", Why::Hidden),
        ("ls \u{0}", Why::Hidden),
        ("ls \u{a0}x", Why::Hidden),
        ("ls 'abc", Why::UnclosedQuote),
        ("ls \"abc", Why::UnclosedQuote),
        ("", Why::Empty),
        ("   ", Why::Empty),
        ("ls ;", Why::Syntax),
        ("; ls", Why::Syntax),
        ("ls | | ls", Why::Syntax),
        ("ls &&", Why::Syntax),
        ("echo \"it's\"", Why::Syntax),
        ("/bin/ls", Why::Path("/bin/ls".into())),
        ("./ls", Why::Path("./ls".into())),
    ] {
        assert_eq!(writes(line), why, "{line:?}");
    }
    writes(&format!("echo {}", "a".repeat(2000)));
    // A pipe stage that writes makes the whole line writing.
    writes("ls | tee x");
    writes("ls | sh");
    writes("ls && rm x");
    writes("ls ; rm x");
    writes("ls || rm x");
}

#[test]
fn options_that_write_or_run_are_refused() {
    for line in [
        "find . -exec rm {} ;",
        "find . -execdir x ;",
        "find . -ok rm ;",
        "find . -delete",
        "find . -fprint out",
        "find . -fprintf out x",
        "find . -fls out",
        "sort -o out file",
        "sort --output=out file",
        "sort --out=out file",
        "sort --compress-program=sh file",
        "sort -T /tmp file",
        "uniq in out",
        "tail -f /var/log/syslog",
        "tail -F x",
        "tail --follow x",
        "journalctl --vacuum-size=1M",
        "journalctl --rotate",
        "journalctl --flush",
        "journalctl -f",
        "journalctl --setup-keys",
        "systemctl restart x",
        "systemctl stop x",
        "systemctl daemon-reload",
        "systemctl --host=x status y",
        "systemctl",
        "ip addr add 1.2.3.4/24 dev eth0",
        "ip link set eth0 down",
        "ip route del default",
        "ip netns exec x ls",
        "ip -n x a",
        // `ip` reads `s` as the first command that starts with it: `set` for a link.
        "ip link s dev eth0 down",
        "ip l s eth0 up",
        "ss -K",
        "ss -D out",
        "date -s 12:00",
        "date 010100002030",
        "hostname newname",
        "hostname -F file",
        "ps eww",
        "ps axe",
        "ps e",
        "grep -r x .",
        "grep -R x .",
        "grep --recursive x .",
        "grep --rec x .",
        "grep -d recurse x .",
        "free -s 1",
        "git commit -m x",
        "git push",
        "git checkout x",
        "git branch newbranch",
        "git branch -D x",
        "git branch -- feature",
        "git branch -- feature HEAD~1",
        "git branch --no-color -- feature",
        "git branch --delete x",
        "git branch -m a b",
        "git log --output=out",
        "git log --out=out",
        "git diff --ext-diff",
        "git diff --textconv",
        "git log --show-signature",
        "git status --ignore-submodules=none",
        "git diff --ignore-sub=none",
        "git describe --dirty",
        "git describe --broken",
        "git -c core.pager=sh log",
        "git --git-dir=/x log",
        "git config --list",
        "git remote -v",
        "kubectl exec x -- ls",
        "kubectl delete pod x",
        "kubectl apply -f x",
        "kubectl get secret x -o yaml",
        "kubectl get secrets",
        "kubectl get pods -w",
        "kubectl get pods --watch",
        "kubectl config view",
        "lsblk --foo",
        "ls --colour",
        "ls --al",
        "head -f x",
        "cat -z x",
    ] {
        assert!(
            !matches!(classify(line), Class::Read(_)),
            "{line:?} must not be a read command"
        );
    }
}

#[test]
fn git_runs_with_the_programs_of_a_repository_switched_off() {
    let plan = read("git log -n 3");
    let argv = &plan.parts[0].1[0];
    let line = argv.join(" ");
    assert!(line.contains("core.fsmonitor=false"), "{line}");
    assert!(
        line.contains("status.ignoreSubmodules=all") && line.contains("diff.ignoreSubmodules=all"),
        "{line}"
    );
    assert!(
        line.contains("gpg.program=false") && line.contains("--no-pager"),
        "{line}"
    );
    assert!(
        line.contains("log --no-ext-diff --no-textconv --ignore-submodules=all -n 3"),
        "{line}"
    );
    let plan = read("git status");
    assert!(plan.parts[0].1[0].contains(&"--no-optional-locks".to_owned()));
    assert!(!plan.parts[0].1[0].contains(&"--no-ext-diff".to_owned()));
}

#[test]
fn a_pager_is_never_started() {
    let plan = read("journalctl -u x");
    assert_eq!(plan.parts[0].1[0][..2], ["journalctl", "--no-pager"]);
    let plan = read("systemctl status x --no-pager");
    assert_eq!(
        plan.parts[0].1[0]
            .iter()
            .filter(|w| *w == "--no-pager")
            .count(),
        1
    );
}

#[test]
fn credentials_are_never_readable() {
    for line in [
        "cat ~/.ssh/id_rsa",
        "cat /home/u/.ssh/id_ed25519",
        "ls /home/u/.ssh",
        "ls .ssh",
        "cat id_rsa",
        "cat id_ecdsa.pub",
        "cat '/home/u/.SSH/config'",
        "cat \"/home/u/.ssh\"/x",
        "cat /home/u/../u/.ssh/key",
        "cat /home/u/x/../.ssh/key",
        "cat /home/u/.gnupg/secring.gpg",
        "cat /home/u/.aws/credentials",
        "cat credentials",
        "cat /home/u/.kube/config",
        "head /home/u/db.kdbx",
        "grep x /home/u/db.KDBX",
        "cat /etc/shadow",
        "cat /etc/gshadow",
        "cat /etc/ssh/ssh_host_rsa_key",
        "cat server.pem",
        "cat tls.key",
        "cat .env",
        "cat .env.production",
        "cat /app/.netrc",
        "cat /home/u/.git-credentials",
        "cat /home/u/.config/patina/config.toml",
        "ls /home/u/.local/share/patina",
        "cat /home/u/Documents/patina-protokolle/x",
        "cat /proc/1/environ",
        "cat /proc/self/environ",
        "cat /dev/mem",
        "cat my_secrets.txt",
        "cat /srv/api_token.token",
        "cat /home/u/.password-store/x.gpg",
        "grep -f /home/u/.ssh/id_rsa file",
        "grep -f=/home/u/.ssh/id_rsa file",
        "grep -f.ssh/config x",
        "grep -nf.ssh/config x",
        "grep -fid_rsa x",
        "grep -f/proc/1234/environ x",
        "grep -iF/home/u/.gnupg/x y",
        "find /home/u/.ssh",
        "du /home/u/.gnupg",
        "echo hi > /home/u/.ssh/authorized_keys",
        "rm ~/.ssh/id_rsa",
        "rm .ssh/id_rsa",
        "cp ~/.ssh/id_rsa /tmp/x",
        "ls | cat ~/.ssh/id_rsa",
        "cat file:///home/u/.ssh/id_rsa",
        "cat /x/.ssh",
        "cat $(echo .ssh)",
        "cat `echo .ssh/id_rsa`",
        "git show HEAD:.ssh/id_rsa",
        "kubectl get secret x",
        // Tokens, saved logins and private keys outside the usual names.
        "cat /home/u/.config/gh/hosts.yml",
        "cat /home/u/.config/rclone/rclone.conf",
        "cat /home/u/.config/gcloud/access_tokens.db",
        "cat /home/u/.vault-token",
        "cat /home/u/.bash_history",
        "tail /home/u/.zsh_history",
        "cat /etc/wireguard/wg0.conf",
        "cat /etc/NetworkManager/system-connections/home.nmconnection",
        "cat /home/u/work/client.ovpn",
        "cat /etc/krb5.keytab",
        "cat /home/u/.smbcredentials",
        "cat /home/u/.mozilla/firefox/x.default/logins.json",
        "cat /srv/app/terraform.tfstate",
        "head /srv/app/wp-config.php",
        "cat /home/u/.local/share/keyrings/login.keyring",
        "cat /home/u/Documents/vault.keyx",
        "cat /home/u/Documents/my-keyfile",
        "cat /home/u/patina-recovery-code.txt",
    ] {
        denied(line);
    }
    // Words that only look alike are fine.
    read("ps aux | grep patina");
    read("systemctl status patina.service");
    read("grep ssh /var/log/auth.log");
    read("cat /etc/ssh/sshd_config");
    read("ls /home/u/dev");
}

#[test]
fn patinas_own_folders_are_named_by_the_guard() {
    let guard = Guard {
        deny: vec!["/data/odd".to_owned()],
    };
    assert!(matches!(
        classify_with("cat /data/odd/file", &guard),
        Class::Denied(_)
    ));
    assert!(matches!(
        classify_with("cat /data/ODD/../odd/x", &guard),
        Class::Denied(_)
    ));
    assert!(matches!(
        classify_with("cat /data/odds", &guard),
        Class::Read(_)
    ));
    // The project folder of a developer is no credential.
    read("ls /home/u/projects/patina/src");
    read("cat /home/u/projects/patina/Cargo.toml");
}

#[test]
fn devices_are_writing() {
    assert_eq!(writes("cat /dev/null"), Why::Device);
    assert_eq!(writes("head /dev/urandom"), Why::Device);
    assert_eq!(writes("cat ../../dev/sda"), Why::Device);
    assert_eq!(writes("cat /x/../dev/sda"), Why::Device);
    // An option's value is a path too: `--file=/dev/zero` reads without end.
    assert_eq!(writes("grep --file=/dev/zero x"), Why::Device);
    assert_eq!(writes("git diff -O/dev/zero"), Why::Device);
    assert_eq!(writes("head --bytes=1 /x/../dev/sda"), Why::Device);
    assert_eq!(writes("grep --file=../../dev/zero x"), Why::Device);
    read("ls /home/u/dev/project");
    read("grep --file=/home/u/dev/list x");
}

#[test]
fn the_canonical_line_is_what_was_checked() {
    let plan = read("grep  -n   'out of memory'   \"file x\" |  head -5");
    assert_eq!(plan.line(), "grep -n 'out of memory' 'file x' | head -5");
    assert_eq!(
        plan.line_for_pane(),
        "command grep -n 'out of memory' 'file x' | command head -5"
    );
    assert_eq!(plan.programs(), ["grep", "head"]);
    assert_eq!(
        read("df;uptime&&id||whoami").line(),
        "df ; uptime && id || whoami"
    );
    assert_eq!(read("echo ''").line(), "echo ''");
    assert_eq!(read("echo '$x'").line(), "echo '$x'");
    // The canonical line reads as itself and is a fixed point.
    for line in [
        "grep -n 'a b' \"c d\" | head -5",
        "echo '$x' ; df",
        "journalctl -u x",
        "ps aux | grep 'a|b' || true_not",
    ] {
        if let Class::Read(plan) = classify(line) {
            assert_eq!(read(&plan.line()), plan, "{line}");
        }
    }
}

#[test]
fn limits_hold() {
    let many = vec!["ls"; MAX_COMMANDS + 1].join(" | ");
    assert_eq!(writes(&many), Why::Syntax);
    read(&["ls"; MAX_COMMANDS].join(" | "));
}

#[test]
fn the_line_that_is_typed_fits_the_limit_too() {
    // Git is started with options of Patina's own, and a pane gets `command` in front: what is
    // typed is longer than what was read, and a line that would not fit is not a read command.
    let fits = format!("git log {}", "a ".repeat(300));
    assert!(fits.len() < MAX_LINE);
    assert!(read(&fits).line_for_pane().len() <= MAX_LINE);
    let long = format!("git log {}", "a ".repeat(450));
    assert!(long.len() < MAX_LINE);
    assert_eq!(writes(&long), Why::TooLong);
}

#[test]
fn every_reason_has_a_text() {
    for why in [
        Why::Empty,
        Why::TooLong,
        Why::Hidden,
        Why::UnclosedQuote,
        Why::Redirection,
        Why::Expansion,
        Why::Grouping,
        Why::Backslash,
        Why::Comment,
        Why::Caret,
        Why::Glob,
        Why::Assignment,
        Why::Syntax,
        Why::Path("x".into()),
        Why::NotListed("x".into()),
        Why::Option {
            program: "x".into(),
            option: "-y".into(),
        },
        Why::Operands("x".into()),
        Why::Device,
        Why::Credential,
    ] {
        let text = why.message();
        assert!(
            !text.is_empty() && !text.starts_with("classify-"),
            "{why:?}: {text}"
        );
    }
}

#[test]
fn the_reference_never_meets_a_read_command() {
    // The unit tests above and the fuzz target use this reference.
    for line in [
        "ls > x",
        "echo $(x)",
        "ls | sh",
        "find . -exec x ;",
        "cat ~/.ssh/id_rsa",
        "echo \"a$b\"",
        "ls &",
        "echo 'a",
        "ls *",
        "sed -i x",
    ] {
        assert!(dangerous_reference(line).is_some(), "{line}");
        assert!(!matches!(classify(line), Class::Read(_)), "{line}");
    }
    for line in [
        "ls -la",
        "echo 'a $b'",
        "grep \"a b\" f | wc -l",
        "df && uptime",
    ] {
        assert_eq!(dangerous_reference(line), None, "{line}");
    }
}

#[test]
fn seeded_variations_of_dangerous_lines_never_read() {
    // A cheap stand-in for the fuzz target: every mutation of dangerous seeds, with the
    // reference as the judge.
    let seeds = [
        "ls",
        "cat x",
        "echo 'a'",
        "grep -n x f | head",
        "df && uptime",
        "find . -name 'x'",
    ];
    let inserts = [
        ">", "<", "`", "$(", "${", "\\", "!", "&", "(", "{", "*", "?", "[", "#", "~", "\n", "\t",
        "\u{202e}", "\u{200b}", "'", "\"", ".ssh", "|sh", ";rm", "-exec", "-delete", " sudo ",
        " tee ", "id_rsa", "/dev/",
    ];
    for seed in seeds {
        for insert in inserts {
            for at in 0..=seed.len() {
                if !seed.is_char_boundary(at) {
                    continue;
                }
                let line = format!("{}{}{}", &seed[..at], insert, &seed[at..]);
                if let Class::Read(_) = classify(&line) {
                    assert_eq!(
                        dangerous_reference(&line),
                        None,
                        "{line:?} reads but is dangerous"
                    );
                }
            }
        }
    }
}

#[test]
fn a_credential_before_a_dot_dot_still_counts() {
    // `link/..` is the folder above the link's target, not above `link`.
    for line in [
        "ls .ssh/..",
        "cat keys/.kdbx/../x",
        "ls ~/.aws/../x",
        "cat .gnupg/../../y",
    ] {
        assert!(matches!(classify(line), Class::Denied(_)), "{line}");
    }
    read("ls docs/../src");
}
