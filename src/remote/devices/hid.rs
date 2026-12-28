// SPDX-License-Identifier: GPL-3.0-or-later
//! The security keys on USB: FIDO's HID transport (CTAPHID) over Linux `/dev/hidraw*`, just
//! enough for U2F messages (`fido.rs`). A key is a hidraw device whose report descriptor has
//! FIDO's usage page; it is opened read-write (distributions grant that to the logged-in user
//! through udev rules for FIDO keys). Nothing else is ever opened or written to.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use super::fido::{KeyError, Keys, Token};

/// FIDO's HID usage page.
const FIDO_USAGE_PAGE: u32 = 0xf1d0;
/// Size of a HID report of a FIDO key.
const REPORT: usize = 64;
const BROADCAST: [u8; 4] = [0xff; 4];
const CMD_MSG: u8 = 0x83;
const CMD_INIT: u8 = 0x86;
const CMD_KEEPALIVE: u8 = 0xbb;
const CMD_ERROR: u8 = 0xbf;
/// Largest message CTAPHID can carry (one first and 128 following reports).
const MAX_MESSAGE: usize = REPORT - 7 + 128 * (REPORT - 5);
/// How long a key may take to answer one report (U2F answers at once; the touch is polled).
const ANSWER_WAIT: Duration = Duration::from_secs(3);
/// Largest report descriptor read.
const MAX_DESCRIPTOR: u64 = 4096;

/// Whether a HID report descriptor declares FIDO's usage page.
fn is_fido(descriptor: &[u8]) -> bool {
    let mut at = 0;
    while at < descriptor.len() {
        let prefix = descriptor[at];
        if prefix == 0xfe {
            // A long item: its data size is the next byte.
            let size = descriptor.get(at + 1).copied().unwrap_or(0) as usize;
            at += 3 + size;
            continue;
        }
        let size = [0, 1, 2, 4][(prefix & 0x03) as usize];
        let Some(data) = descriptor.get(at + 1..at + 1 + size) else {
            return false;
        };
        // Global item "Usage Page".
        if prefix & 0xfc == 0x04 {
            let page = data
                .iter()
                .rev()
                .fold(0u32, |page, byte| (page << 8) | u32::from(*byte));
            if page == FIDO_USAGE_PAGE {
                return true;
            }
        }
        at += 1 + size;
    }
    false
}

/// The reports of one message on channel `cid`.
fn reports(cid: [u8; 4], cmd: u8, data: &[u8]) -> io::Result<Vec<[u8; REPORT]>> {
    if data.len() > MAX_MESSAGE {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let mut first = [0u8; REPORT];
    first[..4].copy_from_slice(&cid);
    first[4] = cmd;
    first[5..7].copy_from_slice(&(data.len() as u16).to_be_bytes());
    let head = data.len().min(REPORT - 7);
    first[7..7 + head].copy_from_slice(&data[..head]);
    let mut out = vec![first];
    for (seq, chunk) in data[head..].chunks(REPORT - 5).enumerate() {
        let mut next = [0u8; REPORT];
        next[..4].copy_from_slice(&cid);
        next[4] = seq as u8;
        next[5..5 + chunk.len()].copy_from_slice(chunk);
        out.push(next);
    }
    Ok(out)
}

/// The next message on channel `cid` (keep-alives skipped), from `next` report by report.
fn message(
    cid: [u8; 4],
    mut next: impl FnMut() -> io::Result<[u8; REPORT]>,
) -> io::Result<(u8, Vec<u8>)> {
    let broken = || io::Error::from(io::ErrorKind::InvalidData);
    loop {
        let first = next()?;
        if first[..4] != cid || first[4] & 0x80 == 0 || first[4] == CMD_KEEPALIVE {
            continue;
        }
        let length = u16::from_be_bytes([first[5], first[6]]) as usize;
        if length > MAX_MESSAGE {
            return Err(broken());
        }
        let mut data = first[7..].to_vec();
        let mut seq = 0u8;
        while data.len() < length {
            let more = next()?;
            if more[..4] != cid {
                continue;
            }
            if more[4] != seq {
                return Err(broken());
            }
            data.extend_from_slice(&more[5..]);
            seq += 1;
        }
        data.truncate(length);
        return Ok((first[4], data));
    }
}

/// A key opened through hidraw, on its own channel.
struct Device {
    file: File,
    cid: [u8; 4],
}

impl Device {
    fn write(file: &mut File, cid: [u8; 4], cmd: u8, data: &[u8]) -> io::Result<()> {
        for report in reports(cid, cmd, data)? {
            // Report id 0 first: FIDO keys use no numbered reports.
            let mut out = [0u8; REPORT + 1];
            out[1..].copy_from_slice(&report);
            file.write_all(&out)?;
        }
        Ok(())
    }

    fn read(file: &mut File, deadline: Instant) -> io::Result<[u8; REPORT]> {
        let left = deadline.saturating_duration_since(Instant::now());
        // Also when reports keep coming: a device that never stops sending must not hold the
        // caller beyond the deadline.
        if left.is_zero() {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        let mut poll = libc::pollfd {
            fd: file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd for the duration of the call; the descriptor stays open.
        let ready = unsafe { libc::poll(&mut poll, 1, left.as_millis().min(10_000) as i32) };
        if ready < 0 {
            return Err(io::Error::last_os_error());
        }
        if ready == 0 {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        let mut report = [0u8; REPORT];
        let got = file.read(&mut report)?;
        if got == 0 {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        Ok(report)
    }

    fn call(file: &mut File, cid: [u8; 4], cmd: u8, data: &[u8]) -> io::Result<(u8, Vec<u8>)> {
        Self::write(file, cid, cmd, data)?;
        let deadline = Instant::now() + ANSWER_WAIT;
        message(cid, || Self::read(file, deadline))
    }

    /// Asks the key for a channel of its own.
    fn open(mut file: File) -> io::Result<Device> {
        let mut nonce = [0u8; 8];
        aws_lc_rs::rand::fill(&mut nonce).map_err(|_| io::Error::other("no random numbers"))?;
        Self::write(&mut file, BROADCAST, CMD_INIT, &nonce)?;
        let deadline = Instant::now() + ANSWER_WAIT;
        loop {
            let (cmd, data) = message(BROADCAST, || Self::read(&mut file, deadline))?;
            if cmd == CMD_INIT && data.len() >= 12 && data[..8] == nonce {
                let cid = [data[8], data[9], data[10], data[11]];
                return Ok(Device { file, cid });
            }
        }
    }
}

impl Token for Device {
    fn apdu(&mut self, request: &[u8]) -> Result<Vec<u8>, KeyError> {
        match Self::call(&mut self.file, self.cid, CMD_MSG, request) {
            Ok((CMD_MSG, data)) => Ok(data),
            Ok((CMD_ERROR, _)) | Ok(_) => Err(KeyError::Failed),
            Err(error) if error.raw_os_error() == Some(libc::ENODEV) => Err(KeyError::NoKey),
            Err(_) => Err(KeyError::Failed),
        }
    }
}

/// The FIDO keys among `/dev/hidraw*`.
pub struct Hid;

impl Keys for Hid {
    fn open(&self) -> Result<Vec<Box<dyn Token>>, KeyError> {
        let mut found: Vec<Box<dyn Token>> = Vec::new();
        let mut denied = false;
        let Ok(entries) = std::fs::read_dir("/sys/class/hidraw") else {
            return Err(KeyError::NoKey);
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let number = name.strip_prefix("hidraw").unwrap_or("");
            if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let mut descriptor = Vec::new();
            let read = File::open(entry.path().join("device/report_descriptor"))
                .and_then(|file| file.take(MAX_DESCRIPTOR).read_to_end(&mut descriptor));
            if read.is_err() || !is_fido(&descriptor) {
                continue;
            }
            match OpenOptions::new()
                .read(true)
                .write(true)
                .open(format!("/dev/{name}"))
            {
                Ok(file) => match Device::open(file) {
                    Ok(device) => found.push(Box::new(device)),
                    Err(error) => log::info!("security key {name}: no channel ({error})"),
                },
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => denied = true,
                Err(error) => log::info!("security key {name}: {error}"),
            }
        }
        if found.is_empty() {
            return Err(if denied {
                KeyError::NoAccess
            } else {
                KeyError::NoKey
            });
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fido_keys_are_found_by_their_usage_page() {
        // The start of a YubiKey's FIDO interface: Usage Page (0xF1D0), Usage (1), Collection.
        assert!(is_fido(&[0x06, 0xd0, 0xf1, 0x09, 0x01, 0xa1, 0x01]));
        // A keyboard (Generic Desktop), a long item before, a cut-off item.
        assert!(!is_fido(&[0x05, 0x01, 0x09, 0x06, 0xa1, 0x01]));
        assert!(is_fido(&[0xfe, 0x01, 0x00, 0xaa, 0x06, 0xd0, 0xf1]));
        assert!(!is_fido(&[0x06, 0xd0]));
        assert!(!is_fido(&[]));
    }

    #[test]
    fn messages_are_split_into_reports_and_put_together_again() {
        let cid = [1, 2, 3, 4];
        let data: Vec<u8> = (0..200u8).collect();
        let reports = reports(cid, CMD_MSG, &data).unwrap();
        assert_eq!(reports.len(), 4, "57 + 59 + 59 + 25 bytes");
        assert_eq!(&reports[0][..7], &[1, 2, 3, 4, CMD_MSG, 0, 200]);
        assert_eq!(&reports[2][..5], &[1, 2, 3, 4, 1]);
        // Reports of other channels and keep-alives are skipped.
        let mut other = reports[0];
        other[..4].copy_from_slice(&[9; 4]);
        let mut alive = [0u8; REPORT];
        alive[..5].copy_from_slice(&[1, 2, 3, 4, CMD_KEEPALIVE]);
        let mut feed = vec![alive, other];
        feed.extend(reports.iter().copied());
        let mut feed = feed.into_iter();
        let (cmd, back) = message(cid, || {
            feed.next().ok_or(io::ErrorKind::UnexpectedEof.into())
        })
        .unwrap();
        assert_eq!((cmd, back), (CMD_MSG, data));
        // A following report out of order is refused.
        let mut feed = vec![reports[0], reports[2]].into_iter();
        assert!(message(cid, || feed
            .next()
            .ok_or(io::ErrorKind::UnexpectedEof.into()))
        .is_err());
        assert!(super::reports(cid, CMD_MSG, &vec![0; MAX_MESSAGE + 1]).is_err());
    }

    #[test]
    fn a_device_that_keeps_sending_cannot_outlast_the_deadline() {
        use std::os::unix::net::UnixStream;
        // A device that sends report after report (keep-alives, other channels) without end.
        let (mut device, ours) = UnixStream::pair().unwrap();
        let mut alive = [0u8; REPORT];
        alive[..5].copy_from_slice(&[1, 2, 3, 4, CMD_KEEPALIVE]);
        for _ in 0..16 {
            device.write_all(&alive).unwrap();
        }
        ours.set_nonblocking(true).unwrap();
        let mut file = File::from(std::os::fd::OwnedFd::from(ours));
        let past = Instant::now();
        let error = message([1, 2, 3, 4], || Device::read(&mut file, past)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        // Nothing was read after the deadline.
        let mut left = [0u8; REPORT];
        assert_eq!(file.read(&mut left).unwrap(), REPORT);
    }
}
