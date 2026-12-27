// SPDX-License-Identifier: GPL-3.0-or-later
//! Opening a serial device and bridging it to a pane, without any external program (no
//! `screen`, no `minicom`).
//!
//! The device is opened with `O_NOCTTY` (it never becomes Patina's controlling terminal),
//! `O_NONBLOCK` (the open does not wait for a carrier) and `O_CLOEXEC`, then claimed with
//! `TIOCEXCL`: while Patina holds it, nobody else (but root) can open it, so two panes or a
//! `screen` never read each other's bytes. It is set to raw mode with the profile's speed,
//! framing and flow control (`CLOCAL`: modem lines are ignored). It stays non-blocking: the
//! bridge waits in `poll`, and a write the device takes nothing of (flow control held by the far
//! end) waits at most 30 seconds, or until the pane goes.
//!
//! The pane is a session without a process (`Session::virtual_pane`, as for tmux panes): one
//! thread per console copies the device's bytes to the pane and the typed bytes to the device.
//! The terminal's answers to queries are not sent to the device (the virtual pane drops them):
//! the far end can be anything (a boot loader, a switch), and an unasked answer would land in
//! its input as typed text. When the device goes away (unplugged, an I/O error), the thread
//! writes a line saying so into the pane and ends the session: the pane shows that the
//! connection ended, with Reconnect. When the pane goes away, the thread ends and the device is
//! closed (which releases `TIOCEXCL`).

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::hosts;
use crate::i18n::{fill, tr};
use crate::serial::{Flow, Parity, Profile};
use crate::session::VirtualPort;

/// Why a device could not be opened.
#[derive(Debug)]
pub enum OpenError {
    /// `EACCES`/`EPERM`: the user may not open it; `group` owns the device, if known.
    Permission {
        group: Option<String>,
    },
    /// `EBUSY`: another program holds it exclusively.
    Busy,
    /// The device does not exist (not plugged in).
    Missing,
    /// It is no terminal device (termios refused it).
    NotSerial,
    /// The speed has no termios constant.
    Speed,
    Other(io::Error),
}

impl OpenError {
    /// The message for the user, with what to do. The permission hint is text only: Patina
    /// never changes groups.
    pub fn message(&self, device: &str) -> String {
        let device = hosts::printable(device);
        match self {
            OpenError::Permission { group } => permission_text(&device, group.as_deref()),
            OpenError::Busy => fill(
                tr("{device} is in use by another program (or another pane)."),
                &[("device", &device)],
            ),
            OpenError::Missing => fill(
                tr("{device} does not exist: is the adapter plugged in?"),
                &[("device", &device)],
            ),
            OpenError::NotSerial => fill(
                tr("{device} is not a serial device."),
                &[("device", &device)],
            ),
            OpenError::Speed => tr("unsupported baud rate").to_owned(),
            OpenError::Other(err) => fill(
                tr("{device} could not be opened: {error}"),
                &[
                    ("device", &device),
                    ("error", &hosts::printable(&err.to_string())),
                ],
            ),
        }
    }
}

/// The hint for a device the user may not open: the group that owns it (on Arch usually
/// `uucp`, on Debian and Ubuntu `dialout`) and the command that adds the user to it.
pub fn permission_text(device: &str, group: Option<&str>) -> String {
    match group.filter(|group| valid_group(group)) {
        Some(group) => fill(
            tr("No permission to open {device}. It belongs to the group “{group}”: add yourself with “sudo usermod -aG {group} $USER”, then log out and in again."),
            &[("device", device), ("group", group)],
        ),
        None => fill(
            tr("No permission to open {device}. Add yourself to the group of serial devices (“uucp” on Arch, “dialout” on Debian and Ubuntu), for example “sudo usermod -aG uucp $USER”, then log out and in again."),
            &[("device", device)],
        ),
    }
}

/// A group name that may be shown in a command line: what `useradd` accepts.
fn valid_group(group: &str) -> bool {
    !group.is_empty()
        && group.len() <= 32
        && !group.starts_with('-')
        && group
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// The name of group `gid` (`getgrgid_r`).
fn group_name(gid: u32) -> Option<String> {
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: an all-zero `group` is a valid value (null pointers, zero id).
    let mut entry: libc::group = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::group = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the call and `buffer.len()` is its real length; the
    // strings `entry` points to live in `buffer`, which outlives their use.
    let result = unsafe {
        libc::getgrgid_r(
            gid,
            &mut entry,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if result != 0 || found.is_null() || entry.gr_name.is_null() {
        return None;
    }
    // SAFETY: non-null and NUL-terminated inside `buffer`.
    let name = unsafe { std::ffi::CStr::from_ptr(entry.gr_name) };
    name.to_str().ok().map(str::to_owned)
}

/// The termios constant of a speed.
fn speed(baud: u32) -> Option<libc::speed_t> {
    Some(match baud {
        300 => libc::B300,
        600 => libc::B600,
        1200 => libc::B1200,
        1800 => libc::B1800,
        2400 => libc::B2400,
        4800 => libc::B4800,
        9600 => libc::B9600,
        19200 => libc::B19200,
        38400 => libc::B38400,
        57600 => libc::B57600,
        115200 => libc::B115200,
        230400 => libc::B230400,
        460800 => libc::B460800,
        500000 => libc::B500000,
        576000 => libc::B576000,
        921600 => libc::B921600,
        1000000 => libc::B1000000,
        1152000 => libc::B1152000,
        1500000 => libc::B1500000,
        2000000 => libc::B2000000,
        3000000 => libc::B3000000,
        4000000 => libc::B4000000,
        _ => return None,
    })
}

/// An open serial device, claimed exclusively; the claim is given up when it is dropped (a
/// pseudo terminal keeps the claim beyond the last close otherwise).
#[derive(Debug)]
pub struct Device(File);

impl Device {
    pub fn file(&self) -> &File {
        &self.0
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: plain ioctl on an fd we own.
        unsafe { libc::ioctl(self.0.as_raw_fd(), libc::TIOCNXCL) };
    }
}

/// Opens `device` (see the module text) with the settings of `profile`. The path is not
/// checked here (the profile is, see `serial::valid_device`): tests open a pseudo terminal.
pub fn open(device: &Path, profile: &Profile) -> Result<Device, OpenError> {
    let speed = speed(profile.baud).ok_or(OpenError::Speed)?;
    let path =
        std::ffi::CString::new(device.as_os_str().as_bytes()).map_err(|_| OpenError::Missing)?;
    // SAFETY: `path` is a valid NUL-terminated string for the call.
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let err = io::Error::last_os_error();
        return Err(match err.raw_os_error() {
            Some(libc::EACCES | libc::EPERM) => OpenError::Permission {
                group: std::fs::metadata(device)
                    .ok()
                    .and_then(|meta| group_name(meta.gid())),
            },
            Some(libc::ENOENT | libc::ENODEV | libc::ENXIO) => OpenError::Missing,
            Some(libc::EBUSY) => OpenError::Busy,
            _ => OpenError::Other(err),
        });
    }
    // SAFETY: `fd` was just opened and is owned by nobody else.
    let file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    // SAFETY: plain ioctl on an fd we own.
    if unsafe { libc::ioctl(fd, libc::TIOCEXCL) } != 0 {
        // Not claimed: closed without `TIOCNXCL` (which would end another's claim).
        let err = io::Error::last_os_error();
        return Err(match err.raw_os_error() {
            Some(libc::ENOTTY) => OpenError::NotSerial,
            Some(libc::EBUSY) => OpenError::Busy,
            _ => OpenError::Other(err),
        });
    }
    let device = Device(file);
    configure(device.file(), profile, speed)?;
    // Non-blocking stays: the bridge waits in `poll`, also for room to write (see `write_device`).
    Ok(device)
}

/// Raw mode with the profile's speed, framing and flow control.
fn configure(file: &File, profile: &Profile, speed: libc::speed_t) -> Result<(), OpenError> {
    let fd = file.as_raw_fd();
    // SAFETY: an all-zero termios is a valid value; `tcgetattr` fills it.
    let mut tio: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: `tio` is a valid termios for the call.
    if unsafe { libc::tcgetattr(fd, &mut tio) } != 0 {
        let err = io::Error::last_os_error();
        return Err(if err.raw_os_error() == Some(libc::ENOTTY) {
            OpenError::NotSerial
        } else {
            OpenError::Other(err)
        });
    }
    raw_for(&mut tio, profile);
    // SAFETY: `tio` is valid; the calls only read or change it and the fd we own.
    let ok = unsafe {
        libc::cfsetispeed(&mut tio, speed) == 0
            && libc::cfsetospeed(&mut tio, speed) == 0
            && libc::tcsetattr(fd, libc::TCSANOW, &tio) == 0
    };
    if !ok {
        return Err(OpenError::Other(io::Error::last_os_error()));
    }
    // Old bytes from before the open are not shown.
    // SAFETY: plain call on an fd we own.
    unsafe { libc::tcflush(fd, libc::TCIOFLUSH) };
    Ok(())
}

/// Raw mode with the profile's framing and flow control (the speed is set apart).
fn raw_for(tio: &mut libc::termios, profile: &Profile) {
    // SAFETY: `tio` is valid.
    unsafe { libc::cfmakeraw(tio) };
    tio.c_cflag |= libc::CLOCAL | libc::CREAD;
    tio.c_cflag &= !(libc::CSIZE | libc::PARENB | libc::PARODD | libc::CSTOPB | libc::CRTSCTS);
    tio.c_cflag |= match profile.data_bits {
        5 => libc::CS5,
        6 => libc::CS6,
        7 => libc::CS7,
        _ => libc::CS8,
    };
    match profile.parity {
        Parity::None => {}
        Parity::Even => tio.c_cflag |= libc::PARENB,
        Parity::Odd => tio.c_cflag |= libc::PARENB | libc::PARODD,
    }
    if profile.stop_bits == 2 {
        tio.c_cflag |= libc::CSTOPB;
    }
    tio.c_iflag &= !(libc::IXON | libc::IXOFF | libc::IXANY);
    match profile.flow {
        Flow::None => {}
        Flow::RtsCts => tio.c_cflag |= libc::CRTSCTS,
        Flow::XonXoff => tio.c_iflag |= libc::IXON | libc::IXOFF,
    }
    tio.c_cc[libc::VMIN] = 1;
    tio.c_cc[libc::VTIME] = 0;
}

/// How the bridge ended.
#[derive(Debug, PartialEq, Eq)]
pub enum BridgeEnd {
    /// The pane went away.
    PaneClosed,
    /// The device went away or failed; the text says why.
    DeviceGone(String),
}

/// Starts the thread that copies between `device` and the pane behind `port` (see the module
/// text). `device_name` is shown when the device goes away.
pub fn bridge(device: Device, port: VirtualPort, device_name: String) -> io::Result<()> {
    std::thread::Builder::new()
        .name("patina-serial".to_owned())
        .spawn(move || {
            let VirtualPort { peer, end, .. } = port;
            if let BridgeEnd::DeviceGone(reason) = copy(device.file(), &peer) {
                let line = fill(
                    tr("Serial device {device} disconnected: {reason}"),
                    &[
                        ("device", &hosts::printable(&device_name)),
                        ("reason", &reason),
                    ],
                );
                let _ = (&peer).write_all(format!("\r\n[{line}]\r\n").as_bytes());
            }
            // The device is released first, so a Reconnect right after the end finds it free;
            // closing `end` ends the pane's session (it shows "Connection ended").
            drop(device);
            drop(end);
        })
        .map(drop)
}

/// How long a write to the device may wait without a byte going out (the far end holds the
/// flow control) before the bridge ends as for a lost device.
const WRITE_STALL: Duration = Duration::from_secs(30);

/// The copy loop: device to pane and pane to device, until one side goes away.
pub fn copy(device: &File, peer: &UnixStream) -> BridgeEnd {
    copy_within(device, peer, WRITE_STALL)
}

/// [`copy`] with the longest wait for the device to take output.
fn copy_within(device: &File, peer: &UnixStream, stall: Duration) -> BridgeEnd {
    let mut buffer = [0u8; 4096];
    loop {
        let mut fds = [
            libc::pollfd {
                fd: device.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: peer.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: `fds` is a valid array of two pollfd for the call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if ready < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return BridgeEnd::DeviceGone(err.to_string());
        }
        if fds[1].revents != 0 {
            match (&*peer).read(&mut buffer) {
                Ok(0) => return BridgeEnd::PaneClosed,
                Ok(count) => {
                    if let Err(end) = write_device(device, peer, &buffer[..count], stall) {
                        return end;
                    }
                }
                Err(err) if retry(&err) => {}
                Err(_) => return BridgeEnd::PaneClosed,
            }
        }
        if fds[0].revents != 0 {
            match (&*device).read(&mut buffer) {
                Ok(0) => return BridgeEnd::DeviceGone(tr("hang-up").to_owned()),
                Ok(count) => {
                    if (&*peer).write_all(&buffer[..count]).is_err() {
                        return BridgeEnd::PaneClosed;
                    }
                }
                Err(err) if retry(&err) => {}
                Err(err) => return BridgeEnd::DeviceGone(err.to_string()),
            }
        }
    }
}

/// Writes all of `bytes` to the non-blocking `device`, waiting in `poll` while it takes nothing.
/// Ends the bridge when the pane goes meanwhile, or when nothing went out for `stall`: a write
/// never waits for good, so closing the pane always frees the device.
fn write_device(
    device: &File,
    peer: &UnixStream,
    mut bytes: &[u8],
    stall: Duration,
) -> Result<(), BridgeEnd> {
    let mut since = Instant::now();
    while !bytes.is_empty() {
        match (&*device).write(bytes) {
            Ok(0) => return Err(BridgeEnd::DeviceGone(tr("hang-up").to_owned())),
            Ok(count) => {
                bytes = &bytes[count..];
                since = Instant::now();
                continue;
            }
            Err(err) if retry(&err) => {}
            Err(err) => return Err(BridgeEnd::DeviceGone(err.to_string())),
        }
        let left = stall.saturating_sub(since.elapsed());
        if left.is_zero() {
            return Err(BridgeEnd::DeviceGone(
                tr("the device takes no output").to_owned(),
            ));
        }
        let mut fds = [
            libc::pollfd {
                fd: device.as_raw_fd(),
                events: libc::POLLOUT,
                revents: 0,
            },
            // No events asked: a closed pane still reports POLLHUP.
            libc::pollfd {
                fd: peer.as_raw_fd(),
                events: 0,
                revents: 0,
            },
        ];
        let wait = i32::try_from(left.as_millis()).unwrap_or(i32::MAX).max(1);
        // SAFETY: `fds` is a valid array of two pollfd for the call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, wait) };
        if ready < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(BridgeEnd::DeviceGone(err.to_string()));
            }
        }
        if fds[1].revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            return Err(BridgeEnd::PaneClosed);
        }
        if fds[0].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            return Err(BridgeEnd::DeviceGone(tr("hang-up").to_owned()));
        }
    }
    Ok(())
}

fn retry(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A pseudo terminal standing in for a serial device: the master is "the device's far
    /// end", the slave's path is what Patina opens. The master is close-on-exec from the start
    /// (`posix_openpt`), so no program another test starts can keep it open (its end is the
    /// "unplugging"); the slave is only ever opened by the code under test.
    pub(crate) fn pty_pair() -> (File, std::path::PathBuf) {
        // SAFETY: plain calls; the fd is checked and then owned by the `File`.
        let master = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };
        assert!(master >= 0, "posix_openpt");
        // SAFETY: `master` was just opened and is owned by nobody else.
        let file = File::from(unsafe { OwnedFd::from_raw_fd(master) });
        let mut name = [0 as libc::c_char; 128];
        // SAFETY: valid fd; `name` holds `name.len()` bytes.
        unsafe {
            assert_eq!(libc::grantpt(master), 0);
            assert_eq!(libc::unlockpt(master), 0);
            assert_eq!(libc::ptsname_r(master, name.as_mut_ptr(), name.len()), 0);
        }
        // SAFETY: `ptsname_r` wrote a NUL-terminated name.
        let name = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) };
        (file, std::path::PathBuf::from(name.to_str().unwrap()))
    }

    fn read_until(file: &mut impl Read, wanted: &[u8]) -> Vec<u8> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut got = Vec::new();
        let mut buffer = [0u8; 256];
        while !got.windows(wanted.len()).any(|w| w == wanted) {
            assert!(Instant::now() < deadline, "timed out, got {got:?}");
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => got.extend_from_slice(&buffer[..count]),
                Err(err) if retry(&err) => std::thread::sleep(Duration::from_millis(10)),
                Err(err) => panic!("{err}"),
            }
        }
        got
    }

    fn profile() -> Profile {
        Profile {
            name: "pty".to_owned(),
            device: "/dev/ttyUSB0".to_owned(),
            baud: 9600,
            data_bits: 7,
            parity: Parity::Even,
            stop_bits: 2,
            flow: Flow::XonXoff,
        }
    }

    #[test]
    fn opens_raw_exclusive_with_the_profiles_settings() {
        let (_master, path) = pty_pair();
        let device = open(&path, &profile()).unwrap();
        // SAFETY: an all-zero termios is valid; tcgetattr fills it.
        let mut tio: libc::termios = unsafe { std::mem::zeroed() };
        let device = device.file();
        // SAFETY: valid fd and termios.
        assert_eq!(unsafe { libc::tcgetattr(device.as_raw_fd(), &mut tio) }, 0);
        // (A pseudo terminal always keeps 8 data bits without parity: see `raw_settings`.)
        assert_ne!(tio.c_cflag & libc::CSTOPB, 0);
        assert_ne!(tio.c_iflag & libc::IXON, 0);
        assert_eq!(tio.c_lflag & (libc::ICANON | libc::ECHO), 0, "raw mode");
        // SAFETY: valid termios.
        assert_eq!(unsafe { libc::cfgetospeed(&tio) }, libc::B9600);
        // Non-blocking (the bridge waits in poll, see `write_device`), and close-on-exec.
        // SAFETY: fcntl on a valid fd.
        let flags = unsafe { libc::fcntl(device.as_raw_fd(), libc::F_GETFL) };
        assert_ne!(flags & libc::O_NONBLOCK, 0);
        // SAFETY: as above.
        let fd_flags = unsafe { libc::fcntl(device.as_raw_fd(), libc::F_GETFD) };
        assert_ne!(fd_flags & libc::FD_CLOEXEC, 0);
        // Exclusive: a second open fails (unless the tests run as root).
        // SAFETY: plain call.
        if unsafe { libc::geteuid() } != 0 {
            assert!(matches!(open(&path, &profile()), Err(OpenError::Busy)));
        }
    }

    #[test]
    fn raw_settings() {
        // SAFETY: an all-zero termios is valid for cfmakeraw.
        let mut tio: libc::termios = unsafe { std::mem::zeroed() };
        tio.c_lflag = libc::ICANON | libc::ECHO;
        raw_for(&mut tio, &profile());
        assert_eq!(tio.c_cflag & libc::CSIZE, libc::CS7);
        assert_ne!(tio.c_cflag & libc::PARENB, 0);
        assert_eq!(tio.c_cflag & libc::PARODD, 0);
        assert_ne!(tio.c_cflag & libc::CSTOPB, 0);
        assert_ne!(tio.c_cflag & libc::CLOCAL, 0);
        assert_eq!(tio.c_cflag & libc::CRTSCTS, 0);
        assert_ne!(tio.c_iflag & libc::IXON, 0);
        assert_eq!(tio.c_lflag & (libc::ICANON | libc::ECHO), 0);
        let odd = Profile {
            data_bits: 8,
            parity: Parity::Odd,
            stop_bits: 1,
            flow: Flow::RtsCts,
            ..profile()
        };
        raw_for(&mut tio, &odd);
        assert_eq!(tio.c_cflag & libc::CSIZE, libc::CS8);
        assert_ne!(tio.c_cflag & libc::PARODD, 0);
        assert_eq!(tio.c_cflag & libc::CSTOPB, 0);
        assert_ne!(tio.c_cflag & libc::CRTSCTS, 0);
        assert_eq!(tio.c_iflag & libc::IXON, 0);
        for baud in crate::serial::BAUD_RATES {
            assert!(speed(baud).is_some(), "{baud}");
        }
        assert_eq!(speed(12345), None);
    }

    #[test]
    fn bridges_both_ways_and_reports_the_device_gone() {
        let (mut master, path) = pty_pair();
        let device = open(
            &path,
            &Profile {
                flow: Flow::None,
                ..profile()
            },
        )
        .unwrap();
        let (mut ours, peer) = UnixStream::pair().unwrap();
        let (end_ours, end) = UnixStream::pair().unwrap();
        let port = VirtualPort {
            peer,
            end,
            restored: Default::default(),
        };
        bridge(device, port, "/dev/ttyUSB9".to_owned()).unwrap();
        ours.set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        // Device to pane.
        master.write_all(b"login: ").unwrap();
        read_until(&mut ours, b"login: ");
        // Pane to device, unchanged (raw mode: no echo, no CR/LF translation).
        ours.write_all(b"root\r").unwrap();
        read_until(&mut master, b"root\r");
        // The device goes away: a line in the pane, then the session's end.
        drop(master);
        let got = read_until(&mut ours, b"]\r\n");
        let text = String::from_utf8_lossy(&got);
        assert!(
            text.contains("Serial device /dev/ttyUSB9 disconnected"),
            "{text}"
        );
        end_ours
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        assert_eq!((&end_ours).read(&mut [0u8; 1]).unwrap(), 0, "end closed");
    }

    #[test]
    fn the_device_is_released_when_the_pane_goes() {
        let (_master, path) = pty_pair();
        let device = open(&path, &profile()).unwrap();
        let (ours, peer) = UnixStream::pair().unwrap();
        let (end_ours, end) = UnixStream::pair().unwrap();
        let port = VirtualPort {
            peer,
            end,
            restored: Default::default(),
        };
        bridge(device, port, "x".to_owned()).unwrap();
        drop(ours);
        end_ours
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        assert_eq!((&end_ours).read(&mut [0u8; 1]).unwrap(), 0);
        // Released: no longer claimed. Only the claim counts; reconfiguring a reopened pseudo
        // terminal fails with EINVAL on some kernels (as on the CI runners).
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Err(OpenError::Busy) = open(&path, &profile()) {
            assert!(Instant::now() < deadline, "still held");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_device_that_takes_no_output_never_holds_the_bridge() {
        // XOFF from the far end stops the output: a write to the device waits for an XON.
        let start = |stall| {
            let (mut master, path) = pty_pair();
            let device = open(&path, &profile()).unwrap();
            master.write_all(&[0x13]).unwrap();
            // The XOFF takes effect a moment later: until then the device has room for output.
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let mut fds = [libc::pollfd {
                    fd: device.file().as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                }];
                // SAFETY: a valid array of one pollfd for the call.
                unsafe { libc::poll(fds.as_mut_ptr(), 1, 0) };
                if fds[0].revents & libc::POLLOUT == 0 {
                    break;
                }
                assert!(Instant::now() < deadline, "output not stopped");
                std::thread::sleep(Duration::from_millis(10));
            }
            let (ours, peer) = UnixStream::pair().unwrap();
            let (end_ours, end) = UnixStream::pair().unwrap();
            std::thread::spawn(move || {
                let end_of = copy_within(device.file(), &peer, stall);
                drop(device);
                drop(end);
                end_of
            });
            (&ours).write_all(&[b'x'; 8192]).unwrap();
            end_ours
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            (master, path, ours, end_ours)
        };
        // The pane goes while the write waits: the bridge ends and lets the device go.
        let (_master, path, ours, end_ours) = start(Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(200));
        drop(ours);
        assert_eq!((&end_ours).read(&mut [0u8; 1]).unwrap(), 0, "bridge ended");
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Err(OpenError::Busy) = open(&path, &profile()) {
            assert!(Instant::now() < deadline, "still held");
            std::thread::sleep(Duration::from_millis(20));
        }
        // The device takes nothing for the whole wait: the bridge ends as for a lost device.
        let (_master, _path, _ours, end_ours) = start(Duration::from_millis(300));
        assert_eq!((&end_ours).read(&mut [0u8; 1]).unwrap(), 0, "bridge ended");
    }

    #[test]
    fn errors_say_what_to_do() {
        let temp = crate::test_dir::TempDir::new();
        assert!(matches!(
            open(&temp.0.join("ttyUSB0"), &profile()),
            Err(OpenError::Missing)
        ));
        // A plain file is no terminal.
        let file = temp.0.join("plain");
        std::fs::write(&file, "").unwrap();
        assert!(matches!(open(&file, &profile()), Err(OpenError::NotSerial)));
        // No permission: the hint names the group and the command (as text only).
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        // SAFETY: plain call.
        if unsafe { libc::geteuid() } != 0 {
            match open(&file, &profile()) {
                Err(error @ OpenError::Permission { .. }) => {
                    let text = error.message("/dev/ttyUSB0");
                    assert!(text.contains("sudo usermod -aG"), "{text}");
                }
                other => panic!("{other:?}"),
            }
        }
        let text = permission_text("/dev/ttyUSB0", Some("uucp"));
        assert!(
            text.contains("“uucp”") && text.contains("sudo usermod -aG uucp $USER"),
            "{text}"
        );
        let text = permission_text("/dev/ttyUSB0", Some("dialout"));
        assert!(text.contains("sudo usermod -aG dialout $USER"), "{text}");
        // A group that could not be shown safely: the general hint.
        let text = permission_text("/dev/ttyUSB0", Some("a;b"));
        assert!(
            text.contains("uucp") && text.contains("dialout") && !text.contains("a;b"),
            "{text}"
        );
        assert!(matches!(
            open(
                &file,
                &Profile {
                    baud: 12345,
                    ..profile()
                }
            ),
            Err(OpenError::Speed)
        ));
    }
}
