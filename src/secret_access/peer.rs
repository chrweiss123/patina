// SPDX-License-Identifier: GPL-3.0-or-later
//! Who is at the other end of the socket.
//!
//! The kernel tells the user id and the process id (`SO_PEERCRED`); only the user id decides
//! (it must be ours). The program, its command line, its folder and the program that started
//! it are read from `/proc` for the approval card and the access log: they are informative,
//! not proof (a process can name itself anything, and the id may belong to another process by
//! the time `/proc` is read).

use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::Path;

/// Longest command line kept (characters, after cleaning).
pub const MAX_CMDLINE: usize = 300;
/// Longest path kept (characters).
pub const MAX_PATH: usize = 300;
/// Most bytes read from a `/proc` file.
const MAX_PROC_READ: u64 = 4096;

/// The credentials the kernel gives for the peer of `stream`.
pub fn peer_cred(stream: &UnixStream) -> Option<libc::ucred> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` are valid for writes of the sizes given; the descriptor is
    // owned by `stream` for the call.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &raw mut len,
        )
    };
    (result == 0 && len as usize == std::mem::size_of::<libc::ucred>()).then_some(cred)
}

/// Why a peer is not served.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The kernel gave no credentials.
    Unknown,
    /// Another user (root included).
    OtherUser,
}

/// Admits only a peer that runs as `uid` (ours). Returns its process id (0: not visible,
/// as for a process in another pid namespace).
pub fn admit(cred: Option<libc::ucred>, uid: u32) -> Result<u32, Refused> {
    let cred = cred.ok_or(Refused::Unknown)?;
    if cred.uid != uid {
        return Err(Refused::OtherUser);
    }
    Ok(u32::try_from(cred.pid).unwrap_or(0))
}

/// A process as `/proc` shows it (informative only).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// The program (`/proc/<pid>/exe`), if readable.
    pub exe: Option<String>,
    /// The command line, one line, capped (empty if unreadable).
    pub cmdline: String,
}

/// The requester: the process that connected, its folder and the one that started it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Requester {
    pub process: Process,
    pub cwd: Option<String>,
    /// The parent (the script that ran `patina secret get`), if visible.
    pub parent: Option<Process>,
}

impl Requester {
    /// Reads what `/proc` (at `proc_root`, `/proc` outside tests) shows about `pid`.
    pub fn read(proc_root: &Path, pid: u32) -> Requester {
        if pid == 0 {
            return Requester::default();
        }
        let dir = proc_root.join(pid.to_string());
        let parent = parent_pid(&dir)
            .filter(|ppid| *ppid > 1)
            .map(|ppid| process(&proc_root.join(ppid.to_string()), ppid));
        Requester {
            process: process(&dir, pid),
            cwd: link(&dir.join("cwd")),
            parent,
        }
    }

    /// The program for the log: its path, else the pid only.
    pub fn exe_label(&self) -> String {
        self.process.exe.clone().unwrap_or_else(|| "?".to_owned())
    }
}

fn process(dir: &Path, pid: u32) -> Process {
    Process {
        pid,
        exe: link(&dir.join("exe")),
        cmdline: read_capped(&dir.join("cmdline"))
            .map(|bytes| cmdline_text(&bytes))
            .unwrap_or_default(),
    }
}

/// The command line from `/proc/<pid>/cmdline`: the arguments with single spaces between
/// them, control and invisible characters removed, capped.
pub fn cmdline_text(bytes: &[u8]) -> String {
    let joined: Vec<u8> = bytes
        .split(|b| *b == 0)
        .filter(|arg| !arg.is_empty())
        .collect::<Vec<_>>()
        .join(&b' ');
    crate::cleantext::one_line_max(&String::from_utf8_lossy(&joined), MAX_CMDLINE)
}

fn link(path: &Path) -> Option<String> {
    let target = std::fs::read_link(path).ok()?;
    let text = crate::cleantext::one_line_max(&target.to_string_lossy(), MAX_PATH);
    (!text.is_empty()).then_some(text)
}

fn read_capped(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_PROC_READ).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// `PPid:` from `<dir>/status`.
fn parent_pid(dir: &Path) -> Option<u32> {
    let status = read_capped(&dir.join("status"))?;
    String::from_utf8_lossy(&status)
        .lines()
        .find_map(|line| line.strip_prefix("PPid:"))
        .and_then(|value| value.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::symlink;

    fn cred(pid: i32, uid: u32) -> Option<libc::ucred> {
        Some(libc::ucred { pid, uid, gid: 0 })
    }

    #[test]
    fn only_our_own_user_is_admitted() {
        let me = 1000;
        assert_eq!(admit(cred(4242, me), me), Ok(4242));
        assert_eq!(admit(cred(4242, 1001), me), Err(Refused::OtherUser));
        assert_eq!(
            admit(cred(1, 0), me),
            Err(Refused::OtherUser),
            "not even root"
        );
        assert_eq!(admit(cred(0, me), me), Ok(0), "pid not visible");
        assert_eq!(admit(cred(-5, me), me), Ok(0));
        assert_eq!(admit(None, me), Err(Refused::Unknown));
        // Root's own Patina admits root only.
        assert_eq!(admit(cred(7, 0), 0), Ok(7));
        assert_eq!(admit(cred(7, 1000), 0), Err(Refused::OtherUser));
    }

    #[test]
    fn the_peer_of_a_socket_pair_is_this_process() {
        let (a, _b) = UnixStream::pair().unwrap();
        let cred = peer_cred(&a).unwrap();
        assert_eq!(cred.uid, crate::shellint::effective_uid());
        assert_eq!(cred.pid as u32, std::process::id());
        let pid = admit(Some(cred), crate::shellint::effective_uid()).unwrap();
        let me = Requester::read(Path::new("/proc"), pid);
        assert!(me.process.exe.is_some());
        assert!(me.cwd.is_some());
        // A parent of pid 1 is not shown: in a container the test runner can be pid 1 itself.
        let ppid = parent_pid(Path::new("/proc/self")).unwrap();
        assert_eq!(me.parent.is_some(), ppid > 1);
    }

    #[test]
    fn proc_entries_are_cleaned_and_capped() {
        let root = TempDir::new();
        let dir = root.join("77");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("cmdline"),
            b"bash\0-c\0echo \x1b[31mred\n\xe2\x80\xaeevil\0\0",
        )
        .unwrap();
        std::fs::write(dir.join("status"), "Name:\tbash\nPPid:\t66\n").unwrap();
        symlink("/usr/bin/ba\nsh", dir.join("exe")).unwrap();
        symlink("/home/u/pro\tject", dir.join("cwd")).unwrap();
        let parent = root.join("66");
        std::fs::create_dir(&parent).unwrap();
        std::fs::write(parent.join("cmdline"), "x".repeat(10_000)).unwrap();
        let requester = Requester::read(&root, 77);
        assert_eq!(requester.process.exe.as_deref(), Some("/usr/bin/ba sh"));
        assert_eq!(requester.cwd.as_deref(), Some("/home/u/pro ject"));
        assert_eq!(requester.process.cmdline, "bash -c echo [31mred evil");
        let parent = requester.parent.unwrap();
        assert_eq!(parent.pid, 66);
        assert_eq!(parent.exe, None);
        assert_eq!(parent.cmdline.chars().count(), MAX_CMDLINE + 1);
        // A process that is gone: nothing but the pid.
        let gone = Requester::read(&root, 99);
        assert_eq!(gone.process.pid, 99);
        assert_eq!(gone.exe_label(), "?");
        assert_eq!(Requester::read(&root, 0), Requester::default());
    }
}
