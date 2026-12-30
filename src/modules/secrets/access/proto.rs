// SPDX-License-Identifier: GPL-3.0-or-later
//! The protocol of the secrets socket: one request, one answer, then the connection ends.
//!
//! Every frame starts with the magic `PSEC` and the protocol version (1). Sizes are checked
//! before anything is allocated; whatever does not fit exactly is refused.
//!
//! ```text
//! request:  "PSEC" version:u8 length:u16be  payload (length bytes, at most MAX_PAYLOAD)
//!           payload = op:u8 (1 = get) count:u8 (1..=MAX_NAMES) { len:u8 name }*count
//! answer:   "PSEC" version:u8 status:u8 detail:u8 count:u8
//!           status Ok: { len:u32be value }*count (each at most MAX_VALUE bytes)
//! ```
//!
//! Names are checked as vault names or entry names of password managers (`SecretRef::new`,
//! at most [`MAX_REF`] bytes); two vault names that differ only in case, or two equal names,
//! are refused. The answer to a request in another version is `Bad` in this version, so a
//! newer or older `patina` can say so. Values appear only in the answer to an approved request.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Instant;

use zeroize::Zeroizing;

use crate::modules::secrets::sources::{SecretRef, MAX_REF};
use crate::modules::secrets::vault::{SecretValue, MAX_VALUE};

pub const MAGIC: &[u8; 4] = b"PSEC";
pub const VERSION: u8 = 1;
/// Most names in one request (`patina run` with several variables asks once).
pub const MAX_NAMES: usize = 16;
/// The longest payload of a request.
pub const MAX_PAYLOAD: usize = 2 + MAX_NAMES * (1 + MAX_REF);

const OP_GET: u8 = 1;

/// A request: the names asked for (1 to [`MAX_NAMES`], no two alike).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub names: Vec<SecretRef>,
}

/// Why a frame was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtoError {
    /// The connection ended before anything came (a probe of another Patina).
    Empty,
    /// Not this protocol.
    Magic,
    /// Another version of this protocol.
    Version(u8),
    /// A size outside the limits.
    Size,
    /// Not well-formed (an unknown op, a bad name, two alike, bytes left over).
    Malformed,
    /// Not complete in time.
    Timeout,
    /// The other end closed the connection before the frame was complete.
    Closed,
    Io(io::ErrorKind),
}

impl From<io::Error> for ProtoError {
    fn from(err: io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => ProtoError::Timeout,
            io::ErrorKind::UnexpectedEof => ProtoError::Closed,
            kind => ProtoError::Io(kind),
        }
    }
}

/// The answer's status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    /// Refused (`detail`: a [`Denied`] reason).
    Denied,
    /// No secret of this name (`detail`: its index in the request).
    NotFound,
    /// The vault is locked and was not unlocked in time.
    Locked,
    /// Nobody answered in time (denied).
    Timeout,
    /// Too many requests at once (denied).
    Busy,
    /// The request was not understood (another version, malformed).
    Bad,
}

impl Status {
    fn code(self) -> u8 {
        match self {
            Status::Ok => 0,
            Status::Denied => 1,
            Status::NotFound => 2,
            Status::Locked => 3,
            Status::Timeout => 4,
            Status::Busy => 5,
            Status::Bad => 6,
        }
    }

    fn from_code(code: u8) -> Option<Status> {
        [
            Status::Ok,
            Status::Denied,
            Status::NotFound,
            Status::Locked,
            Status::Timeout,
            Status::Busy,
            Status::Bad,
        ]
        .into_iter()
        .find(|status| status.code() == code)
    }
}

/// Why a request was denied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denied {
    /// The user said no.
    User,
    /// The level is "blocked" (for this secret or for all scripts).
    Blocked,
    /// "Confirm and touch", but the vault has no security key.
    NoSecurityKey,
    /// The security key did not confirm.
    Touch,
}

impl Denied {
    pub fn code(self) -> u8 {
        match self {
            Denied::User => 0,
            Denied::Blocked => 1,
            Denied::NoSecurityKey => 2,
            Denied::Touch => 3,
        }
    }

    pub fn from_code(code: u8) -> Option<Denied> {
        [
            Denied::User,
            Denied::Blocked,
            Denied::NoSecurityKey,
            Denied::Touch,
        ]
        .into_iter()
        .find(|reason| reason.code() == code)
    }
}

/// What the running Patina answers.
#[derive(Debug)]
pub enum Answer {
    /// The values, in the order of the request's names.
    Values(Vec<SecretValue>),
    Denied(Denied),
    /// The index of the first unknown name.
    NotFound(usize),
    Locked,
    Timeout,
    Busy,
    Bad,
}

/// An answer as the client reads it: values in buffers that are wiped on drop.
#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    Values(Vec<Zeroizing<Vec<u8>>>),
    Denied(Option<Denied>),
    NotFound(usize),
    Locked,
    Timeout,
    Busy,
    Bad,
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// The request frame for `names` (1 to [`MAX_NAMES`], checked by the caller).
pub fn encode_request(names: &[SecretRef]) -> Vec<u8> {
    let mut payload = vec![OP_GET, names.len() as u8];
    for name in names {
        payload.push(name.as_str().len() as u8);
        payload.extend_from_slice(name.as_str().as_bytes());
    }
    let mut frame = Vec::with_capacity(7 + payload.len());
    frame.extend_from_slice(MAGIC);
    frame.push(VERSION);
    frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    frame.extend_from_slice(&payload);
    frame
}

/// Reads one request from `stream`, all of it before `until`.
pub fn read_request(stream: &UnixStream, until: Instant) -> Result<Request, ProtoError> {
    let mut head = [0u8; 7];
    let got = read_full(stream, &mut head, until)?;
    if got == 0 {
        return Err(ProtoError::Empty);
    }
    if got < head.len() {
        return Err(ProtoError::Malformed);
    }
    if &head[..4] != MAGIC {
        return Err(ProtoError::Magic);
    }
    if head[4] != VERSION {
        return Err(ProtoError::Version(head[4]));
    }
    let len = usize::from(u16::from_be_bytes([head[5], head[6]]));
    if !(4..=MAX_PAYLOAD).contains(&len) {
        return Err(ProtoError::Size);
    }
    let mut payload = vec![0u8; len];
    if read_full(stream, &mut payload, until)? != len {
        return Err(ProtoError::Malformed);
    }
    parse_payload(&payload)
}

/// The payload of a request, strictly.
pub fn parse_payload(payload: &[u8]) -> Result<Request, ProtoError> {
    let [op, count, rest @ ..] = payload else {
        return Err(ProtoError::Malformed);
    };
    if *op != OP_GET {
        return Err(ProtoError::Malformed);
    }
    let count = usize::from(*count);
    if !(1..=MAX_NAMES).contains(&count) {
        return Err(ProtoError::Size);
    }
    let mut names: Vec<SecretRef> = Vec::with_capacity(count);
    let mut rest = rest;
    for _ in 0..count {
        let [len, tail @ ..] = rest else {
            return Err(ProtoError::Malformed);
        };
        let len = usize::from(*len);
        if len == 0 || len > MAX_REF || tail.len() < len {
            return Err(ProtoError::Malformed);
        }
        let text = std::str::from_utf8(&tail[..len]).map_err(|_| ProtoError::Malformed)?;
        let name = SecretRef::new(text).map_err(|_| ProtoError::Malformed)?;
        if names.iter().any(|known| known.same(&name)) {
            return Err(ProtoError::Malformed);
        }
        names.push(name);
        rest = &tail[len..];
    }
    if !rest.is_empty() {
        return Err(ProtoError::Malformed);
    }
    Ok(Request { names })
}

/// Reads into all of `buf` unless the stream ends first; the bytes read. Fails when `until`
/// passes first (every read waits at most until then).
fn read_full(stream: &UnixStream, buf: &mut [u8], until: Instant) -> Result<usize, ProtoError> {
    let mut stream = stream;
    let mut got = 0;
    while got < buf.len() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ProtoError::Timeout);
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(read) => got += read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(got)
}

// ---------------------------------------------------------------------------
// Answers
// ---------------------------------------------------------------------------

/// Writes `answer`. Values go straight from their locked buffers to the socket (no copy).
pub fn write_answer(out: &mut impl Write, answer: &Answer) -> io::Result<()> {
    let (status, detail, count) = match answer {
        Answer::Values(values) => (Status::Ok, 0, values.len()),
        Answer::Denied(reason) => (Status::Denied, reason.code(), 0),
        Answer::NotFound(index) => (Status::NotFound, (*index).min(255) as u8, 0),
        Answer::Locked => (Status::Locked, 0, 0),
        Answer::Timeout => (Status::Timeout, 0, 0),
        Answer::Busy => (Status::Busy, 0, 0),
        Answer::Bad => (Status::Bad, 0, 0),
    };
    let mut head = Vec::with_capacity(8);
    head.extend_from_slice(MAGIC);
    head.extend_from_slice(&[VERSION, status.code(), detail, count.min(255) as u8]);
    out.write_all(&head)?;
    if let Answer::Values(values) = answer {
        for value in values {
            out.write_all(&(value.len() as u32).to_be_bytes())?;
            out.write_all(value.as_bytes())?;
        }
    }
    out.flush()
}

/// Reads the answer to a request for `expected` names.
pub fn read_answer(input: &mut impl Read, expected: usize) -> Result<Received, ProtoError> {
    let mut head = [0u8; 8];
    input.read_exact(&mut head)?;
    if &head[..4] != MAGIC {
        return Err(ProtoError::Magic);
    }
    if head[4] != VERSION {
        return Err(ProtoError::Version(head[4]));
    }
    let status = Status::from_code(head[5]).ok_or(ProtoError::Malformed)?;
    let (detail, count) = (head[6], usize::from(head[7]));
    if status != Status::Ok && count != 0 {
        return Err(ProtoError::Malformed);
    }
    Ok(match status {
        Status::Ok => {
            if count != expected || count > MAX_NAMES {
                return Err(ProtoError::Malformed);
            }
            let mut values = Vec::with_capacity(count);
            for _ in 0..count {
                let mut len = [0u8; 4];
                input.read_exact(&mut len)?;
                let len = u32::from_be_bytes(len) as usize;
                if len > MAX_VALUE {
                    return Err(ProtoError::Size);
                }
                // The exact size at once: the buffer never grows (no copy left unwiped).
                let mut value = Zeroizing::new(vec![0u8; len]);
                input.read_exact(&mut value)?;
                values.push(value);
            }
            Received::Values(values)
        }
        Status::Denied => Received::Denied(Denied::from_code(detail)),
        Status::NotFound => {
            let index = usize::from(detail);
            if index >= expected {
                return Err(ProtoError::Malformed);
            }
            Received::NotFound(index)
        }
        Status::Locked => Received::Locked,
        Status::Timeout => Received::Timeout,
        Status::Busy => Received::Busy,
        Status::Bad => Received::Bad,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn names(list: &[&str]) -> Vec<SecretRef> {
        list.iter().map(|n| SecretRef::new(n).unwrap()).collect()
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(2)
    }

    fn request_from(bytes: &[u8]) -> Result<Request, ProtoError> {
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(bytes).unwrap();
        drop(client);
        read_request(&server, soon())
    }

    #[test]
    fn a_request_reads_back() {
        let list = names(&["db-prod.password", "GITHUB_TOKEN", "a"]);
        let request = request_from(&encode_request(&list)).unwrap();
        assert_eq!(request.names, list);
        let full = names(&[
            "a0", "a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9", "b0", "b1", "b2", "b3",
            "b4", "b5",
        ]);
        assert_eq!(request_from(&encode_request(&full)).unwrap().names, full);
        let long = "x".repeat(64); // the longest vault name
        assert_eq!(
            request_from(&encode_request(&names(&[&long])))
                .unwrap()
                .names
                .len(),
            1
        );
        // Entries of password managers, up to the longest name, sixteen of them.
        let entries = names(&["kdbx:work/Servers/web01", "bw:GitHub token", "keyring:Mail"]);
        assert_eq!(
            request_from(&encode_request(&entries)).unwrap().names,
            entries
        );
        let longest: Vec<String> = (0..MAX_NAMES)
            .map(|i| format!("bw:{i:02}{}", "x".repeat(MAX_REF - 5)))
            .collect();
        let longest: Vec<&str> = longest.iter().map(String::as_str).collect();
        let full = names(&longest);
        assert_eq!(request_from(&encode_request(&full)).unwrap().names, full);
        // Entry names are exact: other cases are other names; an equal one twice is refused.
        assert_eq!(
            parse_payload(b"\x01\x02\x04bw:a\x04bw:A")
                .unwrap()
                .names
                .len(),
            2
        );
        assert_eq!(
            parse_payload(b"\x01\x02\x04bw:a\x04bw:a"),
            Err(ProtoError::Malformed)
        );
        assert_eq!(
            parse_payload(b"\x01\x01\x06bw:a\nb"),
            Err(ProtoError::Malformed),
            "a line break"
        );
        assert_eq!(
            parse_payload(b"\x01\x01\x05xx:ab"),
            Err(ProtoError::Malformed),
            "unknown source"
        );
    }

    #[test]
    fn bad_requests_are_refused_without_panic() {
        let good = encode_request(&names(&["one", "two"]));
        assert_eq!(request_from(b""), Err(ProtoError::Empty));
        assert_eq!(request_from(b"PSE"), Err(ProtoError::Malformed));
        assert_eq!(request_from(b"XSEC\x01\x00\x05"), Err(ProtoError::Magic));
        assert_eq!(
            request_from(b"PSEC\x02\x00\x05\x01\x01\x01a"),
            Err(ProtoError::Version(2))
        );
        // Sizes outside the limits are refused before anything is read or allocated.
        assert_eq!(request_from(b"PSEC\x01\xff\xff"), Err(ProtoError::Size));
        assert_eq!(request_from(b"PSEC\x01\x00\x00"), Err(ProtoError::Size));
        let too_big = (MAX_PAYLOAD as u16 + 1).to_be_bytes();
        assert_eq!(
            request_from(&[b'P', b'S', b'E', b'C', 1, too_big[0], too_big[1]]),
            Err(ProtoError::Size)
        );
        // Cut off anywhere: malformed (or empty), never a panic.
        for cut in 1..good.len() {
            let result = request_from(&good[..cut]);
            assert!(
                matches!(result, Err(ProtoError::Malformed) | Err(ProtoError::Size)),
                "{cut}: {result:?}"
            );
        }
        // Every single byte changed: refused or a valid other request, never a panic.
        for index in 0..good.len() {
            for byte in [0u8, 1, 0x2e, 0x41, 0x7f, 0x80, 0xff] {
                let mut bad = good.clone();
                bad[index] = byte;
                let _ = request_from(&bad);
            }
        }
        let payload = |p: &[u8]| parse_payload(p);
        assert_eq!(
            payload(b"\x02\x01\x01a"),
            Err(ProtoError::Malformed),
            "unknown op"
        );
        assert_eq!(payload(b"\x01\x00"), Err(ProtoError::Size), "no names");
        assert_eq!(payload(b"\x01\x11"), Err(ProtoError::Size), "too many");
        assert_eq!(
            payload(b"\x01\x01\x00"),
            Err(ProtoError::Malformed),
            "empty name"
        );
        assert_eq!(
            payload(b"\x01\x01\x02a"),
            Err(ProtoError::Malformed),
            "short"
        );
        assert_eq!(
            payload(b"\x01\x01\x01ab"),
            Err(ProtoError::Malformed),
            "left over"
        );
        assert_eq!(
            payload(b"\x01\x02\x01a\x01A"),
            Err(ProtoError::Malformed),
            "case twins"
        );
        assert_eq!(
            payload(b"\x01\x01\x01/"),
            Err(ProtoError::Malformed),
            "bad name"
        );
        assert_eq!(
            payload(b"\x01\x01\x02\xc3\x28"),
            Err(ProtoError::Malformed),
            "utf-8"
        );
        assert_eq!(
            payload(b"\x01\x01\x04$(x)"),
            Err(ProtoError::Malformed),
            "shell"
        );
        let long = [&[1u8, 1, 65][..], &[b'x'; 65][..]].concat();
        assert_eq!(payload(&long), Err(ProtoError::Malformed), "too long");
    }

    #[test]
    fn a_slow_request_times_out() {
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(b"PSEC\x01").unwrap();
        let started = Instant::now();
        let result = read_request(&server, Instant::now() + Duration::from_millis(200));
        assert_eq!(result, Err(ProtoError::Timeout));
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(client);
    }

    #[test]
    fn answers_read_back() {
        let round = |answer: Answer, expected: usize| {
            let mut bytes = Vec::new();
            write_answer(&mut bytes, &answer).unwrap();
            read_answer(&mut bytes.as_slice(), expected)
        };
        let values = vec![
            SecretValue::new(b"s3cr$(et) \"q\"\nline"),
            SecretValue::new(&[0xffu8; MAX_VALUE]),
        ];
        let Ok(Received::Values(got)) = round(Answer::Values(values), 2) else {
            panic!("values");
        };
        assert_eq!(got[0].as_slice(), b"s3cr$(et) \"q\"\nline");
        assert_eq!(got[1].len(), MAX_VALUE);
        assert_eq!(
            round(Answer::Denied(Denied::Touch), 1),
            Ok(Received::Denied(Some(Denied::Touch)))
        );
        assert_eq!(round(Answer::NotFound(1), 2), Ok(Received::NotFound(1)));
        assert_eq!(round(Answer::NotFound(2), 2), Err(ProtoError::Malformed));
        assert_eq!(round(Answer::Locked, 1), Ok(Received::Locked));
        assert_eq!(round(Answer::Timeout, 1), Ok(Received::Timeout));
        assert_eq!(round(Answer::Busy, 1), Ok(Received::Busy));
        assert_eq!(round(Answer::Bad, 1), Ok(Received::Bad));
        // A count that does not match the request.
        assert_eq!(
            round(Answer::Values(vec![SecretValue::new(b"x")]), 2),
            Err(ProtoError::Malformed)
        );
    }

    #[test]
    fn bad_answers_are_refused_without_panic() {
        let read = |bytes: &[u8]| read_answer(&mut &bytes[..], 1);
        assert_eq!(read(b""), Err(ProtoError::Closed));
        assert_eq!(read(b"PSEC\x01"), Err(ProtoError::Closed));
        assert_eq!(read(b"XSEC\x01\x00\x00\x01"), Err(ProtoError::Magic));
        assert_eq!(read(b"PSEC\x09\x00\x00\x01"), Err(ProtoError::Version(9)));
        assert_eq!(read(b"PSEC\x01\x07\x00\x00"), Err(ProtoError::Malformed));
        assert_eq!(read(b"PSEC\x01\x01\x00\x01"), Err(ProtoError::Malformed));
        // A value larger than any secret: refused before it is allocated.
        assert_eq!(
            read(b"PSEC\x01\x00\x00\x01\xff\xff\xff\xff"),
            Err(ProtoError::Size)
        );
        assert_eq!(
            read(b"PSEC\x01\x00\x00\x01\x00\x00\x00\x05abc"),
            Err(ProtoError::Closed)
        );
        assert_eq!(read(b"PSEC\x01\x01\x09\x00"), Ok(Received::Denied(None)));
    }
}
