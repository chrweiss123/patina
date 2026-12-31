// SPDX-License-Identifier: GPL-3.0-or-later
//! The first start of 3.0 as the programs run it: `patina --first-start`, `patina --check-config`,
//! the window's start and the session service, each on a temporary home that holds the folders
//! of a 2.x user (testdata/upgrade/2.4.x). Everything old must be renamed with every file
//! unchanged, nothing deleted, and 3.0 must start new.
//!
//! The environment of every process is cleared: temporary folders only, no display, no network.

use std::fs;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FIXTURE: &str = "testdata/upgrade/2.4.x";

/// A temporary folder (mode 700) with the home of the test, removed at the end.
struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        // Tests run in parallel in one process: a counter keeps two folders made in the same
        // clock tick apart.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "patina-first-start-{}-{nanos}-{n}",
            std::process::id()
        ));
        for dir in [&root, &root.join("home"), &root.join("run")] {
            fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        Self(root)
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    fn config(&self) -> PathBuf {
        self.home().join(".config")
    }

    fn data(&self) -> PathBuf {
        self.home().join(".local/share")
    }

    fn state(&self) -> PathBuf {
        self.home().join(".local/state")
    }

    fn run_dir(&self) -> PathBuf {
        self.0.join("run")
    }

    /// The folders of a 2.4 user.
    fn old_tree(&self) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
        copy(&root.join("config"), &self.config().join("patina"));
        copy(&root.join("data"), &self.data().join("patina"));
        copy(&root.join("state"), &self.state().join("patina"));
        let vault = self.data().join("patina/secrets/vault");
        fs::set_permissions(vault, fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn command(&self, lang: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_patina"));
        command
            .env_clear()
            .env("HOME", self.home())
            .env("XDG_RUNTIME_DIR", self.run_dir())
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", lang)
            .stdin(Stdio::null());
        command
    }

    fn patina(&self, lang: &str, args: &[&str]) -> Output {
        let mut command = self.command(lang);
        command.args(args);
        finish(command.spawn_piped())
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Folders the test made unwritable.
        let _ = fs::set_permissions(self.config(), fs::Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&self.0);
    }
}

trait SpawnPiped {
    fn spawn_piped(&mut self) -> Child;
}

impl SpawnPiped for Command {
    fn spawn_piped(&mut self) -> Child {
        self.stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the program starts")
    }
}

/// Waits for the program (with a generous deadline) and collects its output.
fn finish(mut child: Child) -> Output {
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        if child.try_wait().unwrap().is_some() {
            return child.wait_with_output().unwrap();
        }
        if Instant::now() >= end {
            let _ = child.kill();
            panic!("the program did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// Every path below `dir` with its kind, mode and content (links: their target), sorted.
fn snapshot(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(Result::unwrap).collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let name = path.strip_prefix(base).unwrap().display();
            let mode = meta.permissions().mode() & 0o7777;
            if meta.is_symlink() {
                out.push(format!(
                    "{name} -> {}",
                    fs::read_link(&path).unwrap().display()
                ));
            } else if meta.is_dir() {
                out.push(format!("{name}/ {mode:o}"));
                walk(&path, base, out);
            } else if meta.is_file() {
                out.push(format!("{name} {mode:o} {:?}", fs::read(&path).unwrap()));
            } else {
                out.push(format!("{name} {mode:o} special"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Holds the session lock of the state folder, as a running Patina does (until dropped).
fn running_patina(sandbox: &Sandbox) -> fs::File {
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode_600()
        .open(sandbox.state().join("patina/session.json.lock"))
        .unwrap();
    assert_eq!(
        // SAFETY: flock on a file descriptor that `file` owns; no memory is touched.
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    file
}

trait Mode600 {
    fn mode_600(&mut self) -> &mut Self;
}

impl Mode600 for fs::OpenOptions {
    fn mode_600(&mut self) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.mode(0o600)
    }
}

fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_first_start_renames_everything_old_and_speaks_german() {
    let sandbox = Sandbox::new();
    sandbox.old_tree();
    let old_data = snapshot(&sandbox.data().join("patina"));
    let old_state = snapshot(&sandbox.state().join("patina"));
    let old_config = snapshot(&sandbox.config().join("patina"));

    // Before: the check says so and reads nothing.
    let check = sandbox.patina("de_DE.UTF-8", &["--check-config"]);
    assert_eq!(check.status.code(), Some(1));
    assert!(
        stdout(&check).contains("noch nicht umbenannt"),
        "{}",
        stdout(&check)
    );

    let first = sandbox.patina("de_DE.UTF-8", &["--first-start"]);
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    let text = stderr(&first);
    assert!(
        text.contains("beginnt neu") && text.contains("umbenannt"),
        "{text}"
    );
    assert!(
        text.contains("~/.config/patina → ~/.config/patina.vor-3.0"),
        "{text}"
    );

    // Every file is there under the new name, unchanged, with its mode (the vault: 600).
    assert_eq!(snapshot(&sandbox.data().join("patina.vor-3.0")), old_data);
    assert_eq!(snapshot(&sandbox.state().join("patina.vor-3.0")), old_state);
    assert_eq!(
        snapshot(&sandbox.config().join("patina.vor-3.0")),
        old_config
    );
    assert_eq!(
        mode(&sandbox.data().join("patina.vor-3.0/secrets/vault")),
        0o600
    );
    // 3.0's folders are new, private and hold nothing of 2.x.
    let fresh = snapshot(&sandbox.config().join("patina"));
    assert!(
        fresh.len() == 1 && fresh[0].starts_with("format-3 600 "),
        "{fresh:?}"
    );
    for folder in [sandbox.config(), sandbox.data(), sandbox.state()] {
        assert_eq!(mode(&folder.join("patina")), 0o700);
    }
    // Only the tag that keeps a later start from taking the fresh folder for an old one.
    assert_eq!(
        snapshot(&sandbox.data().join("patina")),
        [".format-3 600 []"]
    );
    assert!(!sandbox.config().join("patina/config.toml").exists());
    // No cache folder existed: none was made.
    assert!(!sandbox.home().join(".cache/patina").exists());

    // After: the check reads the new folder; a second start does nothing, in the user's language.
    let check = sandbox.patina("de_DE.UTF-8", &["--check-config"]);
    assert_eq!(check.status.code(), Some(0), "{}", stdout(&check));
    let second = sandbox.patina("de_DE.UTF-8", &["--first-start"]);
    assert_eq!(second.status.code(), Some(0));
    assert!(
        stdout(&second).contains("Nichts zu tun"),
        "{}",
        stdout(&second)
    );
    assert!(stderr(&second).is_empty(), "{}", stderr(&second));
    assert!(!sandbox.config().join("patina.vor-3.0-2").exists());
}

#[test]
fn the_messages_are_english_in_an_english_environment() {
    let sandbox = Sandbox::new();
    sandbox.old_tree();
    let check = sandbox.patina("C.UTF-8", &["--check-config"]);
    assert!(
        stdout(&check).contains("has not renamed the folders"),
        "{}",
        stdout(&check)
    );
    let first = sandbox.patina("C.UTF-8", &["--first-start"]);
    assert!(stderr(&first).contains("starts new"), "{}", stderr(&first));
    let second = sandbox.patina("C.UTF-8", &["--first-start"]);
    assert!(stdout(&second).contains("Nothing to do"));
}

#[test]
fn a_user_without_old_folders_gets_only_the_marker() {
    let sandbox = Sandbox::new();
    let output = sandbox.patina("C.UTF-8", &["--first-start"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).contains("Nothing to do"));
    assert_eq!(fs::read_dir(sandbox.config()).unwrap().count(), 1);
    assert!(sandbox.config().join("patina/format-3").is_file());
    assert!(!sandbox.data().exists() && !sandbox.state().exists());
}

#[test]
fn odd_trees_are_renamed_whole_and_taken_names_are_kept() {
    let sandbox = Sandbox::new();
    sandbox.old_tree();
    // Odd file names, a dangling link, a link to a file outside, a folder without rights to
    // list it, a named pipe: whatever a user has.
    let data = sandbox.data().join("patina");
    fs::write(data.join("ünï cödé \u{1F600}.txt"), "unicode").unwrap();
    fs::write(data.join("new\nline"), "line feed in the name").unwrap();
    fs::write(data.join("-rf"), "looks like a flag").unwrap();
    symlink("/nonexistent/target", data.join("dangling")).unwrap();
    symlink("../../patina/../secret", data.join("up")).unwrap();
    fs::create_dir(data.join("closed")).unwrap();
    fs::write(data.join("closed/inner"), "x").unwrap();
    fs::set_permissions(data.join("closed"), fs::Permissions::from_mode(0o500)).unwrap();
    // SAFETY: a NUL-terminated path that lives for the call.
    let fifo = std::ffi::CString::new(data.join("fifo").to_str().unwrap()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated CString that lives through the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    // An earlier attempt left two renamed folders: they stay, the new rename takes the next name.
    for taken in ["patina.vor-3.0", "patina.vor-3.0-2"] {
        fs::create_dir_all(sandbox.data().join(taken)).unwrap();
        fs::write(sandbox.data().join(taken).join("older"), taken).unwrap();
    }
    // The config folder is a link into a dotfiles folder inside the home.
    let dotfiles = sandbox.home().join("dotfiles/patina");
    copy(&sandbox.config().join("patina"), &dotfiles);
    fs::remove_dir_all(sandbox.config().join("patina")).unwrap();
    symlink(&dotfiles, sandbox.config().join("patina")).unwrap();
    // A file where the cache folder would be.
    fs::create_dir_all(sandbox.home().join(".cache")).unwrap();
    fs::write(sandbox.home().join(".cache/patina"), "a file").unwrap();
    let before = snapshot(&data);
    let dotfiles_before = snapshot(&dotfiles);

    let output = sandbox.patina("C.UTF-8", &["--first-start"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let renamed = sandbox.data().join("patina.vor-3.0-3");
    assert_eq!(snapshot(&renamed), before);
    for taken in ["patina.vor-3.0", "patina.vor-3.0-2"] {
        assert_eq!(
            fs::read_to_string(sandbox.data().join(taken).join("older")).unwrap(),
            taken
        );
    }
    // The link went along as a link; its target (the dotfiles) was not touched or written to.
    let link = sandbox.config().join("patina.vor-3.0");
    assert!(link.symlink_metadata().unwrap().is_symlink());
    assert_eq!(snapshot(&dotfiles), dotfiles_before);
    assert!(!dotfiles.join("format-3").exists());
    assert!(!sandbox
        .config()
        .join("patina")
        .symlink_metadata()
        .unwrap()
        .is_symlink());
    assert!(sandbox.config().join("patina/format-3").is_file());
    assert_eq!(
        fs::read_to_string(sandbox.home().join(".cache/patina.vor-3.0")).unwrap(),
        "a file"
    );
    let _ = fs::set_permissions(renamed.join("closed"), fs::Permissions::from_mode(0o700));
}

#[test]
fn a_start_that_was_cut_off_goes_on_where_it_stopped() {
    let sandbox = Sandbox::new();
    sandbox.old_tree();
    // The data and state folders were renamed already (before a crash); nothing else was done.
    fs::rename(
        sandbox.data().join("patina"),
        sandbox.data().join("patina.vor-3.0"),
    )
    .unwrap();
    fs::rename(
        sandbox.state().join("patina"),
        sandbox.state().join("patina.vor-3.0"),
    )
    .unwrap();
    let output = sandbox.patina("C.UTF-8", &["--first-start"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(sandbox
        .config()
        .join("patina.vor-3.0/config.toml")
        .is_file());
    assert!(sandbox.config().join("patina/format-3").is_file());
    // Nothing was renamed twice.
    assert!(!sandbox.data().join("patina.vor-3.0-2").exists());
    assert!(sandbox
        .data()
        .join("patina.vor-3.0/secrets/vault")
        .is_file());
}

#[test]
fn several_starts_at_once_rename_once() {
    let sandbox = Sandbox::new();
    sandbox.old_tree();
    let vault = fs::read(sandbox.data().join("patina/secrets/vault")).unwrap();
    let children: Vec<Child> = (0..4)
        .map(|_| {
            sandbox
                .command("C.UTF-8")
                .arg("--first-start")
                .spawn_piped()
        })
        .collect();
    let outputs: Vec<Output> = children.into_iter().map(finish).collect();
    for output in &outputs {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    }
    // One of them did it and said so; the others found the marker.
    let said = outputs
        .iter()
        .filter(|output| stderr(output).contains("starts new"))
        .count();
    assert_eq!(said, 1);
    assert!(!sandbox.data().join("patina.vor-3.0-2").exists());
    assert_eq!(
        fs::read(sandbox.data().join("patina.vor-3.0/secrets/vault")).unwrap(),
        vault
    );
}

#[test]
fn a_running_patina_keeps_the_old_folders_and_gets_the_request() {
    let sandbox = Sandbox::new();
    sandbox.old_tree();
    let running = running_patina(&sandbox);
    let before_state = snapshot(&sandbox.state());

    // `--first-start` says why it does not rename (exit code 1) and changes nothing.
    let output = sandbox.patina("C.UTF-8", &["--first-start"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("still runs"),
        "{}",
        stderr(&output)
    );
    assert!(!sandbox.config().join("patina/format-3").exists());
    assert!(!sandbox.config().join("patina.vor-3.0").exists());
    assert_eq!(snapshot(&sandbox.state()), before_state);

    // The window's start hands its request to that Patina (as before the upgrade) and ends
    // without reading or renaming anything.
    let socket_dir = sandbox.run_dir().join("patina");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&socket_dir)
        .unwrap();
    let listener = UnixListener::bind(socket_dir.join("instance.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(60);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
                Err(error) => panic!("no request: {error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        let mut request = Vec::new();
        // The client ends its half after the request.
        stream.read_to_end(&mut request).unwrap();
        stream.write_all(b"ok\n").unwrap();
        String::from_utf8(request).unwrap()
    });
    let output = sandbox.command("C.UTF-8").spawn_piped();
    let output = finish(output);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let request = server.join().unwrap();
    assert!(request.starts_with("patina 1\nopen-window\n"), "{request}");
    assert!(!sandbox.config().join("patina.vor-3.0").exists());
    assert!(!sandbox.config().join("patina/format-3").exists());

    // Once it has ended, the next start renames.
    drop(running);
    let output = sandbox.patina("C.UTF-8", &["--first-start"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(sandbox.config().join("patina/format-3").is_file());
}

#[test]
fn the_window_start_renames_before_anything_else_is_written() {
    let sandbox = Sandbox::new();
    sandbox.old_tree();
    let old_state = snapshot(&sandbox.state().join("patina"));
    // No display: the window cannot open, but everything before it runs.
    let output = sandbox.command("C.UTF-8").spawn_piped();
    let output = finish(output);
    assert_ne!(output.status.code(), Some(0));
    assert!(
        stderr(&output).contains("starts new"),
        "{}",
        stderr(&output)
    );
    // The old state folder is exactly as it was: the log and crash report of this start are
    // in the new one.
    assert_eq!(snapshot(&sandbox.state().join("patina.vor-3.0")), old_state);
    assert!(sandbox.state().join("patina/patina.log").is_file());
    assert!(sandbox.config().join("patina/format-3").is_file());
    assert!(!sandbox.config().join("patina/config.toml").exists());
}

/// Stops what the test started, also when it fails.
struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_session_service_takes_the_first_step_before_it_writes_its_log() {
    let sandbox = Sandbox::new();
    sandbox.old_tree();
    let old_state = snapshot(&sandbox.state().join("patina"));
    let mut command = sandbox.command("C.UTF-8");
    command
        .arg("--session-daemon")
        .env("SHELL", "/bin/sh")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut daemon = Daemon(command.spawn().expect("the session service"));
    let socket = sandbox.run_dir().join("patina/sessions.sock");
    eventually("the socket", || socket.exists());
    // The old folders were renamed (the service logs into the new state folder).
    assert!(sandbox.config().join("patina/format-3").is_file());
    assert_eq!(snapshot(&sandbox.state().join("patina.vor-3.0")), old_state);
    assert!(sandbox
        .data()
        .join("patina.vor-3.0/secrets/vault")
        .is_file());
    let logs = sandbox.state().join("patina/sessions");
    eventually("its log", || {
        fs::read_dir(&logs).is_ok_and(|mut entries| entries.next().is_some())
    });
    assert!(!sandbox.state().join("patina.vor-3.0/sessions").exists());
    // The window that starts later finds the marker: nothing more to rename, and no second set
    // of names.
    let output = sandbox.patina("C.UTF-8", &["--first-start"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(!sandbox.state().join("patina.vor-3.0-2").exists());
    // SAFETY: plain system call for the service this test started.
    assert_eq!(
        // SAFETY: kill(2) with the id of a child process this test started; no memory is touched.
        unsafe { libc::kill(daemon.0.id() as i32, libc::SIGTERM) },
        0
    );
    let end = Instant::now() + Duration::from_secs(30);
    while daemon.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "the service did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
}
