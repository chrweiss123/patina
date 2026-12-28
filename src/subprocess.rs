// SPDX-License-Identifier: GPL-3.0-or-later
//! Short helper programs whose answer Patina reads (`gdbus`, `gsettings`, `tsh`): started
//! without a shell, stdin closed, stderr discarded, with a time limit and a cap on the output.
//! The child is killed and reaped when it runs out of either.

use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How a program ended, with everything it wrote to stdout.
pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
}

/// Why there is no [`Output`].
#[derive(Debug)]
pub enum RunError {
    /// The program could not be started (not installed, no permission, ...).
    Start(std::io::Error),
    /// It did not finish within the time limit.
    Timeout,
    /// It wrote more than the cap.
    TooLarge,
    /// Its output could not be read.
    Read,
}

/// Runs `command` (its arguments as given, no shell) and waits at most `timeout` for it to end;
/// more than `max` bytes on stdout end it as well. stdin, stdout and stderr are set here.
/// The output is read while the program runs, so a full pipe never stalls it.
pub fn run(command: &mut Command, timeout: Duration, max: u64) -> Result<Output, RunError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = spawn(command).map_err(RunError::Start)?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(RunError::Read);
    };
    let (tx, rx) = mpsc::channel();
    // The reader ends at EOF: when the child exits or is killed.
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = (&mut stdout)
            .take(max + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let deadline = Instant::now() + timeout;
    let outcome = loop {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Ok(bytes)) if bytes.len() as u64 > max => break Err(RunError::TooLarge),
            Ok(Ok(bytes)) => break Ok(bytes),
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => break Err(RunError::Read),
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                break Err(RunError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    let stdout = match outcome {
        Ok(stdout) => stdout,
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
    };
    // Output is complete; the child exits now or is made to.
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Output { status, stdout }),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Timeout);
            }
        }
    }
}

/// What a program that succeeded printed, as UTF-8; `None` for every failure (see [`run`]).
pub fn stdout_of(command: &mut Command, timeout: Duration, max: u64) -> Option<String> {
    let output = run(command, timeout, max).ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn spawn(command: &mut Command) -> std::io::Result<std::process::Child> {
    retry_busy(|| command.spawn())
}

/// Runs `start` (which starts a program) again while it fails with "Text file busy", for up to
/// about a second: the program is being written right now. That is an update replacing it, or
/// a file just written while another thread forked: the child holds the descriptor until its
/// exec.
pub fn retry_busy<T>(mut start: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 0..20 {
        match start() {
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(Duration::from_millis(50))
            }
            other => return other,
        }
    }
    start()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Long enough for every program here that is not meant to hang.
    const LONG: Duration = Duration::from_secs(5);

    fn sh(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_program_still_open_for_writing_is_started_once_it_is_closed() {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let dir = crate::test_dir::TempDir::new();
        let path = dir.0.join("busy");
        // As when another thread forked while the file was being written: the child holds the
        // descriptor until it reaches exec.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&path)
            .unwrap();
        file.write_all(b"#!/bin/sh\nexit 7\n").unwrap();
        let closer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(file);
        });
        let status = retry_busy(|| Command::new(&path).status()).unwrap();
        assert_eq!(status.code(), Some(7));
        closer.join().unwrap();
    }

    #[test]
    fn output_and_status_are_returned() {
        let output = run(&mut sh("echo a; exit 3"), LONG, 64).unwrap();
        assert_eq!(output.stdout, b"a\n");
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(
            stdout_of(&mut sh("echo ok"), LONG, 64).as_deref(),
            Some("ok\n")
        );
        assert_eq!(
            stdout_of(&mut sh("echo no; exit 1"), LONG, 64),
            None,
            "a failure has no answer"
        );
    }

    #[test]
    fn a_hanging_program_is_ended_in_time() {
        let started = Instant::now();
        let result = run(&mut sh("exec sleep 30"), Duration::from_millis(200), 64);
        assert!(matches!(result, Err(RunError::Timeout)));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn output_is_capped() {
        let started = Instant::now();
        let result = run(&mut sh("exec yes"), LONG, 4096);
        assert!(matches!(result, Err(RunError::TooLarge)));
        assert!(started.elapsed() < LONG);
        // Exactly the cap is fine.
        let output = run(&mut sh("printf 1234"), LONG, 4).unwrap();
        assert_eq!(output.stdout, b"1234");
    }

    #[test]
    fn a_missing_program_is_a_start_error() {
        let mut missing = Command::new("/nonexistent/patina-test-program");
        let result = run(&mut missing, LONG, 64);
        assert!(matches!(result, Err(RunError::Start(_))));
    }
}
