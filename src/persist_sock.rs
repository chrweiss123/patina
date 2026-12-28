// SPDX-License-Identifier: GPL-3.0-or-later
//! The socket between the window and the session service (`persist_daemon.rs`): a unix socket
//! of type `SOCK_SEQPACKET`, so every send is one whole frame and every receive gets one whole
//! frame (see `persist_proto.rs`). Peer credentials name the user on the other end; one file
//! descriptor (the PTY's master side) can travel with a frame.
//!
//! Sockets stay blocking; a call that must not wait says so (`MSG_DONTWAIT`), so the same socket
//! serves the terminal's event loop (never waits) and the window's resize or release (waits
//! up to its timeout). Every descriptor is close-on-exec.
//!
//! libc only, without `crate::` imports: the integration test (`tests/sessions.rs`) compiles
//! this file as it is.

use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

/// Longest path of a unix socket (`sun_path` without its NUL).
pub const MAX_SOCKET_PATH: usize = 107;

/// Most descriptors taken in from one frame (extra ones are closed at once).
const MAX_FDS: usize = 4;

/// A `SOCK_SEQPACKET` unix socket.
#[derive(Debug)]
pub struct SeqSocket(OwnedFd);

impl AsFd for SeqSocket {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl From<OwnedFd> for SeqSocket {
    fn from(fd: OwnedFd) -> Self {
        Self(fd)
    }
}

impl AsRawFd for SeqSocket {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn check_size(result: libc::ssize_t) -> io::Result<usize> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result as usize)
    }
}

/// The address of `path` (at most [`MAX_SOCKET_PATH`] bytes, no NUL).
fn address(path: &Path) -> io::Result<(libc::sockaddr_un, libc::socklen_t)> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_SOCKET_PATH || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unusable socket path",
        ));
    }
    // SAFETY: `sockaddr_un` is plain data; all zeros is a valid value.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (slot, &byte) in addr.sun_path.iter_mut().zip(bytes) {
        *slot = byte as libc::c_char;
    }
    let len = std::mem::size_of::<libc::sa_family_t>() + bytes.len() + 1;
    Ok((addr, len as libc::socklen_t))
}

fn new_socket() -> io::Result<OwnedFd> {
    // SAFETY: plain system call; the result is checked.
    let fd = check(unsafe {
        libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0)
    })?;
    // SAFETY: `fd` was just returned by `socket` and is owned by nobody else.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn timeval(limit: Option<Duration>) -> libc::timeval {
    let limit = limit.unwrap_or_default();
    libc::timeval {
        tv_sec: limit.as_secs().min(i32::MAX as u64) as libc::time_t,
        tv_usec: libc::suseconds_t::from(limit.subsec_micros() as i32),
    }
}

impl SeqSocket {
    /// A listening socket at `path` (which must not exist), readable and writable only by its
    /// owner.
    pub fn listen(path: &Path) -> io::Result<Self> {
        let (addr, len) = address(path)?;
        let fd = new_socket()?;
        // SAFETY: `addr` is a valid `sockaddr_un` of `len` bytes for the call.
        check(unsafe {
            libc::bind(
                fd.as_raw_fd(),
                (&raw const addr).cast::<libc::sockaddr>(),
                len,
            )
        })?;
        // The folder is private already (0700); the socket itself is the owner's only too.
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        // SAFETY: plain system call on a socket this function owns.
        check(unsafe { libc::listen(fd.as_raw_fd(), 64) })?;
        Ok(Self(fd))
    }

    /// The next connection (blocks).
    pub fn accept(&self) -> io::Result<Self> {
        loop {
            // SAFETY: no address is asked for (null pointers are allowed); the result is checked.
            let fd = unsafe {
                libc::accept4(
                    self.as_raw_fd(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    libc::SOCK_CLOEXEC,
                )
            };
            match check(fd) {
                // SAFETY: `fd` was just returned by `accept4` and is owned by nobody else.
                Ok(fd) => return Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) })),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
    }

    pub fn connect(path: &Path) -> io::Result<Self> {
        let (addr, len) = address(path)?;
        let fd = new_socket()?;
        // SAFETY: `addr` is a valid `sockaddr_un` of `len` bytes for the call.
        check(unsafe {
            libc::connect(
                fd.as_raw_fd(),
                (&raw const addr).cast::<libc::sockaddr>(),
                len,
            )
        })?;
        Ok(Self(fd))
    }

    /// Two connected sockets.
    pub fn pair() -> io::Result<(Self, Self)> {
        let mut fds = [0; 2];
        // SAFETY: `fds` has room for the two descriptors `socketpair` writes.
        check(unsafe {
            libc::socketpair(
                libc::AF_UNIX,
                libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
                0,
                fds.as_mut_ptr(),
            )
        })?;
        // SAFETY: both were just returned by `socketpair` and are owned by nobody else.
        Ok(unsafe {
            (
                Self(OwnedFd::from_raw_fd(fds[0])),
                Self(OwnedFd::from_raw_fd(fds[1])),
            )
        })
    }

    /// The process on the other end (`SO_PEERCRED`: who connected, or who listens).
    pub fn peer_cred(&self) -> io::Result<libc::ucred> {
        let mut cred = libc::ucred {
            pid: 0,
            uid: u32::MAX,
            gid: u32::MAX,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: `cred` and `len` are valid for writes of the sizes given.
        check(unsafe {
            libc::getsockopt(
                self.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut cred).cast(),
                &mut len,
            )
        })?;
        if len as usize != std::mem::size_of::<libc::ucred>() {
            return Err(io::Error::other("short peer credentials"));
        }
        Ok(cred)
    }

    /// Every frame received from now on names the process that sent it (`SO_PASSCRED`, see
    /// [`SeqSocket::recv_with_sender`]).
    pub fn pass_credentials(&self) -> io::Result<()> {
        let on: libc::c_int = 1;
        // SAFETY: `on` is a valid `c_int` for the call.
        check(unsafe {
            libc::setsockopt(
                self.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PASSCRED,
                (&raw const on).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        })
        .map(|_| ())
    }

    /// How long a waiting receive or send may block (`None`: no limit).
    pub fn set_timeouts(&self, read: Option<Duration>, write: Option<Duration>) -> io::Result<()> {
        for (option, limit) in [(libc::SO_RCVTIMEO, read), (libc::SO_SNDTIMEO, write)] {
            let value = timeval(limit);
            // SAFETY: `value` is a valid `timeval` for the call.
            check(unsafe {
                libc::setsockopt(
                    self.as_raw_fd(),
                    libc::SOL_SOCKET,
                    option,
                    (&raw const value).cast(),
                    std::mem::size_of::<libc::timeval>() as libc::socklen_t,
                )
            })?;
        }
        Ok(())
    }

    /// Ends both directions: a receive blocked in another thread returns end of file.
    pub fn shutdown(&self) {
        // SAFETY: plain system call on a descriptor this socket owns.
        unsafe { libc::shutdown(self.as_raw_fd(), libc::SHUT_RDWR) };
    }

    /// No more frames from this side; the peer still reads what was sent (and sees no hang-up
    /// until this socket closes).
    pub fn shutdown_write(&self) {
        // SAFETY: plain system call on a descriptor this socket owns.
        unsafe { libc::shutdown(self.as_raw_fd(), libc::SHUT_WR) };
    }

    /// Whether the peer has closed its end (`POLLHUP`), without waiting.
    pub fn hung_up(&self) -> bool {
        let mut fd = libc::pollfd {
            fd: self.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `fd` is valid for the call; one entry, no waiting.
        let ready = unsafe { libc::poll(&mut fd, 1, 0) };
        ready > 0 && fd.revents & libc::POLLHUP != 0
    }

    fn flags(wait: bool) -> libc::c_int {
        libc::MSG_NOSIGNAL | if wait { 0 } else { libc::MSG_DONTWAIT }
    }

    /// Sends one whole frame (`ErrorKind::WouldBlock` when `!wait` and there is no room).
    pub fn send(&self, frame: &[u8], wait: bool) -> io::Result<()> {
        loop {
            // SAFETY: `frame` is valid for reads of its length for the call.
            let sent = unsafe {
                libc::send(
                    self.as_raw_fd(),
                    frame.as_ptr().cast(),
                    frame.len(),
                    Self::flags(wait),
                )
            };
            match check_size(sent) {
                Ok(_) => return Ok(()),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
    }

    /// Sends one whole frame with a copy of `fd` (waits for room).
    pub fn send_with_fd(&self, frame: &[u8], fd: BorrowedFd<'_>) -> io::Result<()> {
        let space = cmsg_space(1);
        let mut control = vec![0u8; space];
        let mut iov = libc::iovec {
            iov_base: frame.as_ptr() as *mut libc::c_void,
            iov_len: frame.len(),
        };
        // SAFETY: `msghdr` is plain data; all zeros is a valid value.
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &raw mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = space as _;
        // SAFETY: `msg` points at `control`, which has room for one header with one descriptor
        // (`CMSG_SPACE`); the first header exists because the buffer is that large.
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&msg);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as _;
            std::ptr::write_unaligned(libc::CMSG_DATA(header).cast::<RawFd>(), fd.as_raw_fd());
        }
        loop {
            // SAFETY: `msg` and everything it points at live for the call.
            let sent = unsafe { libc::sendmsg(self.as_raw_fd(), &msg, Self::flags(true)) };
            match check_size(sent) {
                Ok(_) => return Ok(()),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
    }

    /// One frame into `buf`; `Ok(0)` is end of file. A frame larger than `buf` is consumed and
    /// reported as `ErrorKind::InvalidData`.
    pub fn recv(&self, buf: &mut [u8], wait: bool) -> io::Result<usize> {
        self.recv_inner(buf, wait, false).map(|(len, _, _)| len)
    }

    /// Like [`SeqSocket::recv`], plus the descriptor that came with the frame, if any.
    pub fn recv_with_fd(&self, buf: &mut [u8], wait: bool) -> io::Result<(usize, Option<OwnedFd>)> {
        self.recv_inner(buf, wait, true)
            .map(|(len, fd, _)| (len, fd))
    }

    /// Like [`SeqSocket::recv_with_fd`], plus the id of the process that sent the frame (only
    /// after [`SeqSocket::pass_credentials`]; the kernel fills it in, a sender cannot choose it).
    pub fn recv_with_sender(
        &self,
        buf: &mut [u8],
        wait: bool,
    ) -> io::Result<(usize, Option<OwnedFd>, Option<libc::pid_t>)> {
        self.recv_inner(buf, wait, true)
    }

    fn recv_inner(
        &self,
        buf: &mut [u8],
        wait: bool,
        take_fd: bool,
    ) -> io::Result<(usize, Option<OwnedFd>, Option<libc::pid_t>)> {
        // SAFETY: CMSG_SPACE only computes a size.
        let space = cmsg_space(MAX_FDS)
            + unsafe { libc::CMSG_SPACE(std::mem::size_of::<libc::ucred>() as u32) as usize };
        let mut control = vec![0u8; space];
        let mut iov = libc::iovec {
            iov_base: buf.as_mut_ptr().cast(),
            iov_len: buf.len(),
        };
        // SAFETY: `msghdr` is plain data; all zeros is a valid value.
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &raw mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = space as _;
        let flags = libc::MSG_CMSG_CLOEXEC | if wait { 0 } else { libc::MSG_DONTWAIT };
        let len = loop {
            // SAFETY: `msg` and the buffers it points at live for the call.
            let got = unsafe { libc::recvmsg(self.as_raw_fd(), &mut msg, flags) };
            match check_size(got) {
                Ok(len) => break len,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        };
        // Every descriptor that came is owned here, so none leaks, whatever happens next.
        let mut fds = Vec::new();
        let mut sender = None;
        // SAFETY: the kernel filled `control` up to `msg_controllen`; the CMSG macros walk only
        // within it, each SCM_RIGHTS header holds `(cmsg_len - CMSG_LEN(0)) / 4` descriptors
        // that now belong to this process, and an SCM_CREDENTIALS header holds one `ucred`.
        unsafe {
            let mut header = libc::CMSG_FIRSTHDR(&msg);
            while !header.is_null() {
                if (*header).cmsg_level == libc::SOL_SOCKET
                    && (*header).cmsg_type == libc::SCM_RIGHTS
                {
                    let data = libc::CMSG_DATA(header).cast::<RawFd>();
                    let bytes = (*header).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                    for index in 0..bytes / std::mem::size_of::<RawFd>() {
                        let raw = std::ptr::read_unaligned(data.add(index));
                        fds.push(OwnedFd::from_raw_fd(raw));
                    }
                } else if (*header).cmsg_level == libc::SOL_SOCKET
                    && (*header).cmsg_type == libc::SCM_CREDENTIALS
                {
                    let cred =
                        std::ptr::read_unaligned(libc::CMSG_DATA(header).cast::<libc::ucred>());
                    sender = Some(cred.pid);
                }
                header = libc::CMSG_NXTHDR(&msg, header);
            }
        }
        if msg.msg_flags & libc::MSG_TRUNC != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "frame too large",
            ));
        }
        if msg.msg_flags & libc::MSG_CTRUNC != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "too many descriptors",
            ));
        }
        let fd = if take_fd && fds.len() == 1 {
            fds.pop()
        } else {
            None
        };
        Ok((len, fd, sender))
    }
}

fn cmsg_space(fds: usize) -> usize {
    // SAFETY: CMSG_SPACE only computes a size.
    unsafe { libc::CMSG_SPACE((fds * std::mem::size_of::<RawFd>()) as u32) as usize }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn one_send_is_one_frame() {
        let (a, b) = SeqSocket::pair().unwrap();
        a.send(b"first", true).unwrap();
        a.send(b"second frame", true).unwrap();
        let mut buf = [0u8; 64];
        assert_eq!(b.recv(&mut buf, true).unwrap(), 5);
        assert_eq!(&buf[..5], b"first");
        assert_eq!(b.recv(&mut buf, false).unwrap(), 12);
        assert_eq!(
            b.recv(&mut buf, false).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(a);
        assert_eq!(b.recv(&mut buf, true).unwrap(), 0, "end of file");
    }

    #[test]
    fn an_oversized_frame_is_refused_and_the_next_one_reads() {
        let (a, b) = SeqSocket::pair().unwrap();
        a.send(&[7u8; 100], true).unwrap();
        a.send(b"ok", true).unwrap();
        let mut buf = [0u8; 10];
        assert_eq!(
            b.recv(&mut buf, true).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(b.recv(&mut buf, true).unwrap(), 2);
        assert_eq!(&buf[..2], b"ok");
    }

    #[test]
    fn a_descriptor_travels_with_a_frame_and_is_close_on_exec() {
        let (a, b) = SeqSocket::pair().unwrap();
        let (mut reader, writer) = std::os::unix::net::UnixStream::pair().unwrap();
        a.send_with_fd(b"fd", writer.as_fd()).unwrap();
        drop(writer);
        let mut buf = [0u8; 8];
        let (len, fd) = b.recv_with_fd(&mut buf, true).unwrap();
        assert_eq!(&buf[..len], b"fd");
        let fd = fd.expect("a descriptor");
        // SAFETY: plain query of a descriptor owned here.
        let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
        assert_ne!(flags & libc::FD_CLOEXEC, 0);
        let mut copy = std::os::unix::net::UnixStream::from(fd);
        copy.write_all(b"through").unwrap();
        drop(copy);
        let mut got = String::new();
        reader.read_to_string(&mut got).unwrap();
        assert_eq!(got, "through");
        // A plain receive closes a descriptor it does not hand out.
        let (_r, w) = std::os::unix::net::UnixStream::pair().unwrap();
        a.send_with_fd(b"x", w.as_fd()).unwrap();
        assert_eq!(b.recv(&mut buf, true).unwrap(), 1);
    }

    #[test]
    fn the_peer_is_this_user() {
        let (a, _b) = SeqSocket::pair().unwrap();
        // SAFETY: plain system call.
        let uid = unsafe { libc::geteuid() };
        assert_eq!(a.peer_cred().unwrap().uid, uid);
    }

    #[test]
    fn a_full_socket_would_block() {
        let (a, _b) = SeqSocket::pair().unwrap();
        let frame = vec![1u8; 16 * 1024];
        let mut sent = 0;
        loop {
            match a.send(&frame, false) {
                Ok(()) => sent += 1,
                Err(err) => {
                    assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
                    break;
                }
            }
            assert!(sent < 100_000, "the socket never filled");
        }
        a.set_timeouts(None, Some(Duration::from_millis(50)))
            .unwrap();
        let err = a.send(&frame, true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock, "the send timeout");
    }

    #[test]
    fn listen_and_connect_with_a_private_socket() {
        let dir = std::env::temp_dir().join(format!("patina-seq-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("s.sock");
        let server = SeqSocket::listen(&path).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(&path).unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
        let client = SeqSocket::connect(&path).unwrap();
        let conn = server.accept().unwrap();
        client.send(b"hi", true).unwrap();
        let mut buf = [0u8; 4];
        assert_eq!(conn.recv(&mut buf, true).unwrap(), 2);
        assert_eq!(conn.peer_cred().unwrap().pid as u32, std::process::id());
        assert!(SeqSocket::listen(&path).is_err(), "the path is taken");
        assert!(SeqSocket::connect(&dir.join("x".repeat(200))).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
