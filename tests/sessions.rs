// SPDX-License-Identifier: GPL-3.0-or-later
//! The session service as a program of its own (`patina --session-daemon`): the shells it
//! holds live on when the window that started them dies.
//!
//! Everything runs in temporary folders (HOME, XDG_RUNTIME_DIR and the other XDG folders), with
//! a cleared environment; every process the test starts is stopped at its end.

use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[allow(dead_code, reason = "the test uses a part of the protocol")]
#[path = "../src/persist_proto.rs"]
mod persist_proto;
#[allow(dead_code, reason = "the test uses a part of the socket layer")]
#[path = "../src/persist_sock.rs"]
mod persist_sock;

use persist_proto::{FromDaemon, Role, SpawnRequest, ToDaemon, Winsize, MAX_FRAME, PROTOCOL};
use persist_sock::SeqSocket;

/// Set for the client process: the socket it spawns its shell through.
const CLIENT_VAR: &str = "PATINA_SESSIONS_TEST_CLIENT";
/// Set for the client process: the file it writes the id and process id of its shell to (the
/// test harness keeps its output).
const READY_VAR: &str = "PATINA_SESSIONS_TEST_READY";

const SIZE: Winsize = Winsize {
    cols: 80,
    rows: 24,
    cell_w: 8,
    cell_h: 16,
};

/// A temporary folder (mode 700), removed at the end.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        // Tests run in parallel in one process: a counter keeps two folders made in the same
        // clock tick apart.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "patina-sessions-{}-{nanos}-{n}",
            std::process::id()
        ));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .expect("a temporary folder");
        Self(path)
    }

    fn sub(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .expect("a temporary folder");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Stops what the test started, also when it fails.
#[derive(Default)]
struct Guard {
    children: Vec<Child>,
    pids: Vec<i32>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        for pid in &self.pids {
            // SAFETY: plain system call with a process id this test learned of.
            unsafe { libc::kill(*pid, libc::SIGKILL) };
        }
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn send(sock: &SeqSocket, msg: &ToDaemon) {
    let frame = persist_proto::encode_to_daemon(msg).expect("a valid frame");
    sock.send(&frame, true).expect("sent");
}

fn receive(sock: &SeqSocket) -> FromDaemon {
    let mut buf = vec![0u8; MAX_FRAME];
    let len = sock.recv(&mut buf, true).expect("an answer");
    assert!(len > 0, "the service closed the connection");
    persist_proto::decode_from_daemon(&buf[..len]).expect("a valid answer")
}

/// A greeted connection to the service at `socket`.
fn connect(socket: &Path, role: Role) -> SeqSocket {
    // The socket file exists before the service listens: wait for the first connection.
    let end = Instant::now() + Duration::from_secs(60);
    let sock = loop {
        match SeqSocket::connect(socket) {
            Ok(sock) => break sock,
            Err(error) => {
                assert!(Instant::now() < end, "the service: {error}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    sock.set_timeouts(Some(Duration::from_secs(30)), Some(Duration::from_secs(30)))
        .unwrap();
    // SAFETY: `geteuid` has no preconditions.
    assert_eq!(sock.peer_cred().unwrap().uid, unsafe { libc::geteuid() });
    send(
        &sock,
        &ToDaemon::Hello {
            version: PROTOCOL,
            role,
        },
    );
    assert!(matches!(receive(&sock), FromDaemon::Welcome { .. }));
    sock
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Not a test of its own: the window that dies. Started by `ui_death_leaves_shells_running` as
/// a process of its own; does nothing in a normal test run.
#[test]
fn client_helper() {
    let Some(socket) = std::env::var_os(CLIENT_VAR) else {
        return;
    };
    let sock = connect(Path::new(&socket), Role::Pane);
    send(
        &sock,
        &ToDaemon::Spawn(SpawnRequest {
            program: Some("/bin/sh".to_owned()),
            args: vec!["-c".to_owned(), "echo started; exec sleep 600".to_owned()],
            cwd: Some("/".to_owned()),
            env: vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())],
            size: SIZE,
        }),
    );
    let mut buf = vec![0u8; MAX_FRAME];
    let (len, _master) = sock.recv_with_fd(&mut buf, true).expect("an answer");
    let FromDaemon::Ready { id, pid } = persist_proto::decode_from_daemon(&buf[..len]).unwrap()
    else {
        panic!("the shell did not start");
    };
    let ready = PathBuf::from(std::env::var_os(READY_VAR).expect("the ready file"));
    let part = ready.with_extension("part");
    std::fs::write(&part, format!("{id} {pid}")).unwrap();
    std::fs::rename(&part, &ready).unwrap();
    // Waits to be killed (the shell's output stays unread).
    std::thread::sleep(Duration::from_secs(600));
}

/// The environment of every process of a test: temporary folders only.
fn test_env(tmp: &TempDir) -> [(&'static str, PathBuf); 8] {
    [
        ("HOME", tmp.sub("home")),
        ("XDG_RUNTIME_DIR", tmp.sub("run")),
        ("XDG_STATE_HOME", tmp.sub("state")),
        ("XDG_CONFIG_HOME", tmp.sub("config")),
        ("XDG_DATA_HOME", tmp.sub("data")),
        ("XDG_CACHE_HOME", tmp.sub("cache")),
        ("SHELL", PathBuf::from("/bin/sh")),
        ("PATH", PathBuf::from("/usr/bin:/bin")),
    ]
}

/// Starts `patina --session-daemon` (kept in `guard`); its socket.
fn start_service(tmp: &TempDir, env: &[(&str, PathBuf)], guard: &mut Guard) -> PathBuf {
    start_service_as(tmp, env, guard, |_| {})
}

/// [`start_service`], with the command changed by `adjust` first.
fn start_service_as(
    tmp: &TempDir,
    env: &[(&str, PathBuf)],
    guard: &mut Guard,
    adjust: impl FnOnce(&mut Command),
) -> PathBuf {
    let mut daemon = Command::new(env!("CARGO_BIN_EXE_patina"));
    daemon
        .arg("--session-daemon")
        .env_clear()
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    adjust(&mut daemon);
    guard
        .children
        .push(daemon.spawn().expect("the session service"));
    let socket = tmp.0.join("run").join("patina").join("sessions.sock");
    eventually("the socket", || socket.exists());
    socket
}

#[test]
fn an_end_signal_ends_the_service_and_its_shells() {
    let tmp = TempDir::new();
    let env = test_env(&tmp);
    let mut guard = Guard::default();
    let socket = start_service(&tmp, &env, &mut guard);
    let pane = connect(&socket, Role::Pane);
    send(
        &pane,
        &ToDaemon::Spawn(SpawnRequest {
            program: Some("/bin/sh".to_owned()),
            args: vec!["-c".to_owned(), "exec sleep 600".to_owned()],
            cwd: Some("/".to_owned()),
            env: Vec::new(),
            size: SIZE,
        }),
    );
    let mut buf = vec![0u8; MAX_FRAME];
    let (len, _master) = pane.recv_with_fd(&mut buf, true).unwrap();
    let FromDaemon::Ready { pid, .. } = persist_proto::decode_from_daemon(&buf[..len]).unwrap()
    else {
        panic!("the shell did not start");
    };
    let pid = pid as i32;
    guard.pids.push(pid);
    let daemon = guard.children[0].id() as i32;
    // SAFETY: plain system call for the service this test started.
    assert_eq!(unsafe { libc::kill(daemon, libc::SIGTERM) }, 0);
    let end = Instant::now() + Duration::from_secs(30);
    while guard.children[0].try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "the service did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
    eventually("the shell ends", || !alive(pid));
}

/// Variables the AppImage runtime and the startup notification set for Patina itself.
const LAUNCH_VARS: [&str; 6] = [
    "APPIMAGE",
    "APPDIR",
    "ARGV0",
    "OWD",
    "DESKTOP_STARTUP_ID",
    "XDG_ACTIVATION_TOKEN",
];

#[test]
fn held_shells_get_the_users_umask_and_not_the_launch_variables() {
    use std::os::unix::process::CommandExt;
    let tmp = TempDir::new();
    let env = test_env(&tmp);
    let mut guard = Guard::default();
    // Started as from an AppImage, by a user whose umask is 027.
    let socket = start_service_as(&tmp, &env, &mut guard, |daemon| {
        for name in LAUNCH_VARS {
            daemon.env(name, "/tmp/.mount_patina");
        }
        // SAFETY: `umask` is async-signal-safe and touches no memory of this process.
        unsafe {
            daemon.pre_exec(|| {
                libc::umask(0o027);
                Ok(())
            });
        }
    });
    let pane = connect(&socket, Role::Pane);
    send(
        &pane,
        &ToDaemon::Spawn(SpawnRequest {
            program: Some("/bin/sh".to_owned()),
            args: vec!["-c".to_owned(), "exec sleep 600".to_owned()],
            cwd: Some("/".to_owned()),
            env: Vec::new(),
            size: SIZE,
        }),
    );
    let mut buf = vec![0u8; MAX_FRAME];
    let (len, _master) = pane.recv_with_fd(&mut buf, true).unwrap();
    let FromDaemon::Ready { pid, .. } = persist_proto::decode_from_daemon(&buf[..len]).unwrap()
    else {
        panic!("the shell did not start");
    };
    guard.pids.push(pid as i32);
    // The kernel names the process during `exec` before it gives it its environment (which
    // reads empty until then): both must be there.
    eventually("the shell runs `sleep`", || {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .is_ok_and(|comm| comm.trim() == "sleep")
            && std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|env| !env.is_empty())
    });
    // As a local shell: the user's umask, none of the service's own.
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let umask = status
        .lines()
        .find_map(|line| line.strip_prefix("Umask:"))
        .map(str::trim);
    assert_eq!(umask, Some("0027"));
    // Nor the variables meant for Patina only.
    let environ = std::fs::read(format!("/proc/{pid}/environ")).unwrap();
    let names: Vec<String> = environ
        .split(|&byte| byte == 0)
        .filter_map(|entry| entry.split(|&byte| byte == b'=').next())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
    assert!(names.iter().any(|name| name == "HOME"), "{names:?}");
    for name in LAUNCH_VARS {
        assert!(!names.iter().any(|got| got == name), "{name} in {names:?}");
    }
}

#[test]
fn ui_death_leaves_shells_running() {
    let tmp = TempDir::new();
    let env = test_env(&tmp);
    let runtime = tmp.0.join("run");
    let mut guard = Guard::default();
    let socket = start_service(&tmp, &env, &mut guard);

    // The window: this test binary again, running `client_helper`.
    let ready_file = tmp.0.join("ready");
    let mut client = Command::new(std::env::current_exe().unwrap());
    client
        .args(["client_helper", "--exact", "--test-threads=1"])
        .env_clear()
        .envs(env.iter().map(|(key, value)| (key, value)))
        .env(CLIENT_VAR, &socket)
        .env(READY_VAR, &ready_file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let client = client.spawn().expect("the client");
    let client_pid = client.id() as i32;
    guard.children.push(client);
    eventually("the client started a shell", || ready_file.exists());
    let ready = std::fs::read_to_string(&ready_file).unwrap();
    let mut parts = ready.split(' ');
    let id: u64 = parts.next().unwrap().parse().unwrap();
    let pid: i32 = parts.next().unwrap().parse().unwrap();
    guard.pids.push(pid);

    // The window dies without a word.
    // SAFETY: plain system call for the client this test started.
    assert_eq!(unsafe { libc::kill(client_pid, libc::SIGKILL) }, 0);
    let _ = guard.children[1].wait();

    // The shell lives on, held by the service.
    let control = connect(&socket, Role::Control);
    send(&control, &ToDaemon::List);
    let FromDaemon::Shells(shells) = receive(&control) else {
        panic!("no list of shells");
    };
    assert_eq!(shells.len(), 1);
    assert_eq!(shells[0].id, id);
    eventually("the client's connection is gone", || {
        send(&control, &ToDaemon::List);
        matches!(receive(&control), FromDaemon::Shells(list) if list.iter().all(|s| !s.attached))
    });
    assert!(alive(pid), "the shell still runs");
    // No signal of the service is blocked in the shell (Ctrl+C works).
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let blocked = status
        .lines()
        .find_map(|line| line.strip_prefix("SigBlk:"))
        .map(str::trim);
    assert_eq!(blocked, Some("0000000000000000"));

    // Attaching again replays what it printed.
    let pane = connect(&socket, Role::Pane);
    send(&pane, &ToDaemon::Attach { id, size: SIZE });
    let mut buf = vec![0u8; MAX_FRAME];
    let (len, _master) = pane.recv_with_fd(&mut buf, true).unwrap();
    assert!(matches!(
        persist_proto::decode_from_daemon(&buf[..len]).unwrap(),
        FromDaemon::Ready { .. }
    ));
    // A shell that has not printed yet sends it live after the replay (the read timeout ends a
    // wait that never comes true).
    let mut replay = Vec::new();
    while !String::from_utf8_lossy(&replay).contains("started") {
        match receive(&pane) {
            FromDaemon::Output(bytes) => replay.extend(bytes),
            FromDaemon::ReplayEnd => {}
            other => panic!("unexpected {other:?}"),
        }
    }

    // Private: the folder 700, the socket 600, both ours.
    let folder = std::fs::metadata(runtime.join("patina")).unwrap();
    assert_eq!(folder.mode() & 0o777, 0o700);
    let meta = std::fs::symlink_metadata(&socket).unwrap();
    assert_eq!(meta.mode() & 0o777, 0o600);
    // SAFETY: `geteuid` has no preconditions.
    assert_eq!(meta.uid(), unsafe { libc::geteuid() });

    // Shutdown ends the service and its shell.
    send(&control, &ToDaemon::Shutdown);
    let end = Instant::now() + Duration::from_secs(30);
    let daemon = &mut guard.children[0];
    loop {
        if daemon.try_wait().unwrap().is_some() {
            break;
        }
        assert!(Instant::now() < end, "the service did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
    eventually("the shell ends", || !alive(pid));
}
