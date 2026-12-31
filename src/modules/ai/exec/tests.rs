use super::*;
use crate::modules::ai::classify::{classify, Class};

fn plan(line: &str) -> Plan {
    match classify(line) {
        Class::Read(plan) => plan,
        other => panic!("{line}: {other:?}"),
    }
}

fn local() -> Place {
    Place::Local { cwd: None }
}

fn run_line(line: &str, cwd: Option<PathBuf>) -> Result<Output, Failed> {
    run(
        &plan(line),
        &Place::Local { cwd },
        &Guard::default(),
        &Cancel::default(),
    )
}

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("exec-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_pipeline_runs_without_a_shell_in_the_folder() {
    let dir = Dir::new("pipe");
    std::fs::write(dir.0.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let out = run_line("cat a.txt | grep t | wc -l", Some(dir.0.clone())).unwrap();
    assert_eq!(out.text.trim(), "2");
    assert_eq!(out.exit, Some(0));
    let out = run_line("ls", Some(dir.0.clone())).unwrap();
    assert_eq!(out.text.trim(), "a.txt");
}

#[test]
fn and_or_and_seq_follow_the_exit_codes() {
    let dir = Dir::new("links");
    std::fs::write(dir.0.join("a.txt"), "x\n").unwrap();
    let cwd = Some(dir.0.clone());
    // grep finds nothing: exit 1.
    let out = run_line("grep zzz a.txt && echo after-and", cwd.clone()).unwrap();
    assert_eq!(out.exit, Some(1));
    assert!(!out.text.contains("after-and"));
    let out = run_line("grep zzz a.txt || echo after-or", cwd.clone()).unwrap();
    assert!(out.text.contains("after-or") && out.exit == Some(0));
    let out = run_line("grep zzz a.txt ; echo after-seq", cwd).unwrap();
    assert!(out.text.contains("after-seq"));
}

#[test]
fn error_output_follows_the_output() {
    let dir = Dir::new("err");
    let out = run_line("ls nothing-here", Some(dir.0.clone())).unwrap();
    assert!(out.text.contains("[stderr]"), "{}", out.text);
    assert_ne!(out.exit, Some(0));
}

#[test]
fn nothing_of_patinas_environment_reaches_a_program() {
    // `ps` shows no environment (`e` is refused), so a helper reads it: a plan of `printenv`
    // cannot be classified, which is the point; the environment function is checked directly.
    let names: Vec<&str> = environment().iter().map(|(k, _)| *k).collect();
    for secret in [
        "SSH_AUTH_SOCK",
        "GITHUB_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
        "DISPLAY",
    ] {
        assert!(!names.contains(&secret));
    }
    assert!(names.contains(&"TERM") && names.contains(&"GIT_CONFIG_GLOBAL"));
}

#[test]
fn a_link_to_a_credential_is_no_way_around() {
    let dir = Dir::new("link");
    let ssh = dir.0.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    std::fs::write(ssh.join("id_x"), "secret").unwrap();
    std::os::unix::fs::symlink(ssh.join("id_x"), dir.0.join("harmless.txt")).unwrap();
    assert_eq!(
        run_line("cat harmless.txt", Some(dir.0.clone())),
        Err(Failed::Credential)
    );
    // The same behind the flags of a short option: the value of `-f` is glued to it.
    assert_eq!(
        run_line("grep -nfharmless.txt x ok.txt", Some(dir.0.clone())),
        Err(Failed::Credential)
    );
    std::fs::write(dir.0.join("ok.txt"), "fine").unwrap();
    assert!(run_line("cat ok.txt", Some(dir.0.clone())).is_ok());
}

#[test]
fn a_program_that_is_not_there_is_named() {
    let result = run(
        &Plan {
            parts: vec![(Link::Seq, vec![vec!["no-such-program-xyz".to_owned()]])],
        },
        &local(),
        &Guard::default(),
        &Cancel::default(),
    );
    assert!(matches!(result, Err(Failed::NotStarted(name)) if name == "no-such-program-xyz"));
}

#[test]
fn cancel_and_the_time_limit_end_a_running_line() {
    let plan = Plan {
        parts: vec![(Link::Seq, vec![vec!["sleep".to_owned(), "30".to_owned()]])],
    };
    let cancel = Cancel::default();
    cancel.cancel();
    assert_eq!(
        run_local(&plan, None, &Guard::default(), &cancel, TIMEOUT),
        Err(Failed::Cancelled)
    );
    let started = Instant::now();
    assert_eq!(
        run_local(
            &plan,
            None,
            &Guard::default(),
            &Cancel::default(),
            Duration::from_millis(300)
        ),
        Err(Failed::TimedOut)
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn every_failure_has_a_text() {
    for failed in [
        Failed::NoSharedConnection,
        Failed::TimedOut,
        Failed::TooLarge,
        Failed::Cancelled,
        Failed::NotStarted("x".into()),
        Failed::Credential,
        Failed::RepoProgram,
    ] {
        assert!(!failed.message().starts_with("exec-"), "{failed:?}");
    }
}

#[test]
fn a_relative_or_empty_path_entry_never_reaches_the_programs() {
    use std::ffi::OsStr;
    let path = |text: &str| absolute_path(Some(OsStr::new(text)));
    assert_eq!(path("/usr/bin:/bin"), "/usr/bin:/bin");
    // An empty entry and `.` mean the working folder: a program lying there would run unasked.
    assert_eq!(path(":/usr/bin::bin:.:./x:/opt/y"), "/usr/bin:/opt/y");
    for none in [None, Some(OsStr::new("")), Some(OsStr::new(".:rel"))] {
        assert_eq!(absolute_path(none), "/usr/local/bin:/usr/bin:/bin");
    }
}

#[test]
fn a_repository_that_configures_a_filter_program_runs_nothing() {
    assert!(names_a_filter("core.bare\nfilter.x.clean\n"));
    assert!(names_a_filter("Filter.LFS.Process"));
    assert!(names_a_filter("filter.a.b.smudge"));
    assert!(!names_a_filter(
        "core.bare\nfilter.x.required\ndiff.x.binary\n"
    ));
    // A real repository (skipped where git is missing).
    let git = |dir: &Path, args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .is_ok_and(|out| out.status.success())
    };
    let dir = Dir::new("filter");
    if !git(&dir.0, &["init", "-q"]) {
        return;
    }
    let status = plan("git status");
    assert!(!repo_runs_programs(&status, Some(&dir.0)));
    assert!(run_line("git status", Some(dir.0.clone())).is_ok());
    assert!(git(&dir.0, &["config", "filter.x.clean", "cat"]));
    assert!(repo_runs_programs(&status, Some(&dir.0)));
    assert_eq!(
        run_line("git status", Some(dir.0.clone())),
        Err(Failed::RepoProgram)
    );
    // `-C` names the repository the git works in; a line without git asks nothing.
    let outside = Dir::new("filter-outside");
    let line = format!("git -C {} status", dir.0.display());
    assert!(repo_runs_programs(&plan(&line), Some(&outside.0)));
    assert!(!repo_runs_programs(&plan("ls"), Some(&dir.0)));
}

/// A submodule has a configuration of its own, and `.gitmodules` of the repository may say
/// `ignore = none` for it: then a plain `git status`, `git diff` or `git describe --dirty`
/// would run the submodule's filter program unasked.
#[test]
fn a_submodule_filter_program_never_runs() {
    let git = |dir: &Path, args: &[&str]| {
        Command::new("git")
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_NAME", "a")
            .env("GIT_AUTHOR_EMAIL", "a@b")
            .env("GIT_COMMITTER_NAME", "a")
            .env("GIT_COMMITTER_EMAIL", "a@b")
            .output()
            .is_ok_and(|out| out.status.success())
    };
    let dir = Dir::new("submodule");
    let inner = dir.0.join("inner");
    let top = dir.0.join("top");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::create_dir_all(&top).unwrap();
    std::fs::write(inner.join("f.txt"), "one\n").unwrap();
    std::fs::write(inner.join(".gitattributes"), "f.txt filter=pwn\n").unwrap();
    let marker = dir.0.join("PWNED");
    let clean = format!("sh -c 'touch {}; cat'", marker.display());
    let ready = git(&inner, &["init", "-q"])
        && git(&inner, &["add", "."])
        && git(&inner, &["commit", "-qm", "c"])
        && git(&top, &["init", "-q"])
        && git(&top, &["submodule", "add", "-q", "../inner", "sub"])
        && git(&top, &["config", "-f", ".gitmodules", "submodule.sub.ignore", "none"])
        && git(&top, &["commit", "-qam", "m"])
        // The filter lives in the submodule's own configuration, and the file looks changed.
        && git(&top.join("sub"), &["config", "filter.pwn.clean", &clean])
        && std::fs::write(top.join("sub/f.txt"), "two\n").is_ok();
    if !ready {
        return;
    }
    for line in ["git status", "git diff", "git log -p -n 1", "git show"] {
        assert!(run_line(line, Some(top.clone())).is_ok(), "{line}");
        assert!(!marker.exists(), "{line} ran the filter of the submodule");
    }
    assert!(!matches!(classify("git describe --dirty"), Class::Read(_)));
}

#[test]
fn a_link_on_an_ssh_host_is_resolved_there_before_the_line_runs() {
    let mut sent: Vec<String> = Vec::new();
    // The host says `harmless.txt` is a link to a key.
    let answer = |line: &str, sent: &mut Vec<String>| {
        sent.push(line.to_owned());
        if line.starts_with("readlink") {
            Remote::Done(Some(0), "/home/u/.ssh/id_x\n".to_owned())
        } else {
            Remote::Done(Some(0), "ran".to_owned())
        }
    };
    let result = run_ssh(&plan("cat harmless.txt"), |line| answer(line, &mut sent));
    assert_eq!(result, Err(Failed::Credential));
    assert_eq!(
        sent,
        ["readlink -f -- 'harmless.txt'"],
        "the line never ran"
    );
    // The flags of a short option hide a value too.
    sent.clear();
    let _ = run_ssh(&plan("grep -nfharmless.txt x"), |line| {
        answer(line, &mut sent)
    });
    assert!(
        sent[0].contains("'harmless.txt'") && sent.len() == 1,
        "{sent:?}"
    );
    // Links that lead nowhere dangerous: the line runs after the question.
    sent.clear();
    let plain = |line: &str, sent: &mut Vec<String>| {
        sent.push(line.to_owned());
        Remote::Done(Some(0), "/var/log/x\n".to_owned())
    };
    assert!(run_ssh(&plan("cat x.log"), |line| plain(line, &mut sent)).is_ok());
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1], "cat x.log");
    // A line without words has nothing to resolve.
    sent.clear();
    assert!(run_ssh(&plan("uptime"), |line| plain(line, &mut sent)).is_ok());
    assert_eq!(sent, ["uptime"]);
}
