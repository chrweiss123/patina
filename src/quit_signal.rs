// SPDX-License-Identifier: GPL-3.0-or-later
//! Ending Patina by a signal takes the normal quit path: SIGTERM (`kill`, a logout, the
//! system shutting down) and SIGHUP (the terminal Patina was started from goes away) save
//! the session and finish the recordings, as closing the last window does.
//!
//! The handler only writes one byte to a pipe (`write` is async-signal-safe). A thread reads
//! the pipe and hands each signal to the app as a message ([`messages`]). A second signal
//! while the first is still being handled ends Patina at once (the default action), so a
//! Patina that hangs can still be stopped with another `kill`.
//!
//! SIGINT (Ctrl+C in the terminal Patina was started from) keeps its default: it ends
//! Patina at once, as a developer expects.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Mutex;

use iced::futures::channel::mpsc;
use iced::futures::stream::{self, Stream, StreamExt};

/// The signals that quit Patina cleanly.
const SIGNALS: [libc::c_int; 2] = [libc::SIGTERM, libc::SIGHUP];

/// The write end of the pipe (-1 before [`install`]); never closed while the process runs.
static WRITE_FD: AtomicI32 = AtomicI32::new(-1);
/// Set by the first signal; a second one gets the default action.
static RECEIVED: AtomicBool = AtomicBool::new(false);
/// The signals for the app, taken once by [`messages`].
static INBOX: Mutex<Option<mpsc::UnboundedReceiver<()>>> = Mutex::new(None);

/// Writes one byte to `fd` (a pipe). Async-signal-safe: one `write`, nothing else; a full
/// pipe (non-blocking write end) already holds a byte, which is enough.
fn notify(fd: libc::c_int) {
    if fd < 0 {
        return;
    }
    let byte = 1u8;
    // SAFETY: `byte` lives for the call and one byte is written from it; `write` is
    // async-signal-safe and touches nothing but the descriptor.
    unsafe {
        libc::write(fd, (&raw const byte).cast(), 1);
    }
}

extern "C" fn on_signal(signal: libc::c_int) {
    // SAFETY: `__errno_location` returns the calling thread's errno; it is saved and restored
    // around the handler, so the interrupted code sees its own value.
    let errno = unsafe { *libc::__errno_location() };
    if RECEIVED.swap(true, Ordering::SeqCst) {
        // SAFETY: `signal` and `raise` are async-signal-safe; the default action ends the
        // process.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    } else {
        notify(WRITE_FD.load(Ordering::SeqCst));
    }
    // SAFETY: as above.
    unsafe { *libc::__errno_location() = errno };
}

/// Reads the pipe until it is closed and sends `()` for every read that got bytes.
fn forward(read_fd: libc::c_int, tx: &mpsc::UnboundedSender<()>) {
    let mut buffer = [0u8; 16];
    loop {
        // SAFETY: `buffer` is valid for `buffer.len()` bytes for the whole call.
        let read = unsafe { libc::read(read_fd, buffer.as_mut_ptr().cast(), buffer.len()) };
        match read {
            0 => return,
            n if n > 0 => {
                if tx.unbounded_send(()).is_err() {
                    return;
                }
            }
            _ if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            _ => return,
        }
    }
}

/// A pipe: (read end, blocking; write end, non-blocking), both close-on-exec.
fn pipe() -> io::Result<(libc::c_int, libc::c_int)> {
    let mut fds = [-1; 2];
    // SAFETY: `fds` has room for the two descriptors `pipe2` writes.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fds[1]` is the write end just created; F_GETFL/F_SETFL only change its flags.
    let ok = unsafe {
        let flags = libc::fcntl(fds[1], libc::F_GETFL);
        flags >= 0 && libc::fcntl(fds[1], libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
    };
    if !ok {
        let err = io::Error::last_os_error();
        // SAFETY: both descriptors were created above and are not used elsewhere.
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
        return Err(err);
    }
    Ok((fds[0], fds[1]))
}

/// Installs the handlers (once, in the Patina that shows the windows). Errors leave the
/// default actions in place.
pub fn install() -> io::Result<()> {
    if WRITE_FD.load(Ordering::SeqCst) >= 0 {
        return Ok(());
    }
    let (read_fd, write_fd) = pipe()?;
    let (tx, rx) = mpsc::unbounded();
    *INBOX.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || forward(read_fd, &tx))?;
    WRITE_FD.store(write_fd, Ordering::SeqCst);
    for signal in SIGNALS {
        // SAFETY: `action` is fully initialised (zeroed, then the handler and an empty mask);
        // the handler only does async-signal-safe work (see `on_signal`).
        let result = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut())
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The signals that arrived, one `()` each (nothing without [`install`]).
pub fn messages() -> impl Stream<Item = ()> {
    match INBOX.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some(rx) => rx.left_stream(),
        None => stream::pending().right_stream(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_byte_on_the_pipe_becomes_one_message_and_closing_ends_the_reader() {
        let (read_fd, write_fd) = pipe().expect("pipe");
        let (tx, mut rx) = mpsc::unbounded();
        let reader = std::thread::spawn(move || forward(read_fd, &tx));
        notify(write_fd);
        let first = iced::futures::executor::block_on(rx.next());
        assert_eq!(first, Some(()));
        // A full pipe never blocks the writer (the handler must not hang).
        for _ in 0..100_000 {
            notify(write_fd);
        }
        // SAFETY: the write end belongs to this test and is closed once.
        unsafe { libc::close(write_fd) };
        let started = std::time::Instant::now();
        while !reader.is_finished() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "reader still runs"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        reader.join().unwrap();
        // SAFETY: the read end belongs to this test; the reader has ended.
        unsafe { libc::close(read_fd) };
        // Nothing is written to a descriptor that was never opened.
        notify(-1);
    }

    #[test]
    fn without_handlers_the_stream_stays_silent() {
        // `install` is never called in tests (a real SIGTERM would then quit the test run).
        let mut stream = Box::pin(messages());
        let waker = iced::futures::task::noop_waker();
        let mut cx = std::task::Context::from_waker(&waker);
        assert!(stream.as_mut().poll_next(&mut cx).is_pending());
    }
}
