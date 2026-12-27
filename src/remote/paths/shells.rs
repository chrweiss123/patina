// SPDX-License-Identifier: GPL-3.0-or-later
//! The kept shells of the session service (`persist_daemon.rs`) as a [`Service`] of the remote
//! end: a paired device lists them, attaches to one (it moves to that device, as when another
//! window attaches; the window gets it back by attaching again) or starts a new one, types,
//! resizes and detaches. Every request is checked against the rights the target granted
//! (`EXISTING_SESSIONS`, `NEW_SESSIONS`, `VIEW`, `TYPE`), checked anew for every message.
//! When a remote session ends, its shell is detached, never killed.
//!
//! The messages travel as session data (tags 0x30–0x3F of the range patina-link reserves for
//! sessions and sharing): a tag byte and big-endian fields.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use alacritty_terminal::event::WindowSize;
use patina_link::{Rights, SessionInfo};

use super::endpoint::Service;
use crate::persist_client::{HeldHandle, HeldPty, HeldReader, HeldWriter, Link, Release};
use crate::persist_proto::{SpawnRequest, Winsize};

/// Most output bytes sent per message (well below the 64 KiB a transport frame carries).
const OUTPUT_CHUNK: usize = 32 * 1024;
/// Most shells listed.
const MAX_LISTED: usize = 256;

/// A message of the shell service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellMsg {
    /// device → target: which shells are kept.
    List,
    /// target → device: the kept shells (id, columns, rows, start time, attached).
    Shells(Vec<(u64, u16, u16, u64, bool)>),
    /// device → target: attach to a kept shell.
    Attach {
        id: u64,
        cols: u16,
        rows: u16,
    },
    /// device → target: start the user's shell.
    Spawn {
        cols: u16,
        rows: u16,
    },
    /// target → device: attached to (or started) the shell `id`.
    Attached {
        id: u64,
    },
    /// target → device: output of the attached shell.
    Output(Vec<u8>),
    /// device → target: input for the attached shell.
    Input(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
    },
    /// device → target: let the shell go (it keeps running).
    Detach,
    /// target → device: the attached shell ended.
    Exit,
    /// target → device: refused (see [`Refusal`]).
    Refused(Refusal),
}

/// Why the shell service refused a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Refusal {
    /// The grant does not include this.
    Rights = 1,
    /// No such shell, or nothing attached.
    Unknown = 2,
    /// The session service could not do it.
    Unavailable = 3,
    /// A message that could not be read.
    Malformed = 4,
}

const T_LIST: u8 = 0x30;
const T_SHELLS: u8 = 0x31;
const T_ATTACH: u8 = 0x32;
const T_SPAWN: u8 = 0x33;
const T_ATTACHED: u8 = 0x34;
const T_OUTPUT: u8 = 0x35;
const T_INPUT: u8 = 0x36;
const T_RESIZE: u8 = 0x37;
const T_DETACH: u8 = 0x38;
const T_EXIT: u8 = 0x39;
const T_REFUSED: u8 = 0x3A;

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take::<2>().map(u16::from_be_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take::<8>().map(u64::from_be_bytes)
    }
    fn end(self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

impl ShellMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            ShellMsg::List => out.push(T_LIST),
            ShellMsg::Shells(list) => {
                out.push(T_SHELLS);
                let list = &list[..list.len().min(MAX_LISTED)];
                out.extend_from_slice(&(list.len() as u16).to_be_bytes());
                for (id, cols, rows, created, attached) in list {
                    out.extend_from_slice(&id.to_be_bytes());
                    out.extend_from_slice(&cols.to_be_bytes());
                    out.extend_from_slice(&rows.to_be_bytes());
                    out.extend_from_slice(&created.to_be_bytes());
                    out.push(u8::from(*attached));
                }
            }
            ShellMsg::Attach { id, cols, rows } => {
                out.push(T_ATTACH);
                out.extend_from_slice(&id.to_be_bytes());
                out.extend_from_slice(&cols.to_be_bytes());
                out.extend_from_slice(&rows.to_be_bytes());
            }
            ShellMsg::Spawn { cols, rows } => {
                out.push(T_SPAWN);
                out.extend_from_slice(&cols.to_be_bytes());
                out.extend_from_slice(&rows.to_be_bytes());
            }
            ShellMsg::Attached { id } => {
                out.push(T_ATTACHED);
                out.extend_from_slice(&id.to_be_bytes());
            }
            ShellMsg::Output(data) => {
                out.push(T_OUTPUT);
                out.extend_from_slice(data);
            }
            ShellMsg::Input(data) => {
                out.push(T_INPUT);
                out.extend_from_slice(data);
            }
            ShellMsg::Resize { cols, rows } => {
                out.push(T_RESIZE);
                out.extend_from_slice(&cols.to_be_bytes());
                out.extend_from_slice(&rows.to_be_bytes());
            }
            ShellMsg::Detach => out.push(T_DETACH),
            ShellMsg::Exit => out.push(T_EXIT),
            ShellMsg::Refused(r) => {
                out.push(T_REFUSED);
                out.push(*r as u8);
            }
        }
        out
    }

    /// Reads a message; `None` for anything malformed (unknown tag, wrong length, trailing
    /// bytes, a size of 0).
    pub fn decode(data: &[u8]) -> Option<Self> {
        let (&tag, rest) = data.split_first()?;
        let mut r = Reader(rest);
        let size = |r: &mut Reader| -> Option<(u16, u16)> {
            let (c, w) = (r.u16()?, r.u16()?);
            (c > 0 && w > 0).then_some((c, w))
        };
        let msg = match tag {
            T_LIST => ShellMsg::List,
            T_SHELLS => {
                let n = r.u16()? as usize;
                if n > MAX_LISTED {
                    return None;
                }
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    let id = r.u64()?;
                    let (cols, rows) = (r.u16()?, r.u16()?);
                    let created = r.u64()?;
                    let attached = match r.take::<1>()?[0] {
                        0 => false,
                        1 => true,
                        _ => return None,
                    };
                    list.push((id, cols, rows, created, attached));
                }
                ShellMsg::Shells(list)
            }
            T_ATTACH => {
                let id = r.u64()?;
                let (cols, rows) = size(&mut r)?;
                ShellMsg::Attach { id, cols, rows }
            }
            T_SPAWN => {
                let (cols, rows) = size(&mut r)?;
                ShellMsg::Spawn { cols, rows }
            }
            T_ATTACHED => ShellMsg::Attached { id: r.u64()? },
            T_OUTPUT => return Some(ShellMsg::Output(rest.to_vec())),
            T_INPUT => return Some(ShellMsg::Input(rest.to_vec())),
            T_RESIZE => {
                let (cols, rows) = size(&mut r)?;
                ShellMsg::Resize { cols, rows }
            }
            T_DETACH => ShellMsg::Detach,
            T_EXIT => ShellMsg::Exit,
            T_REFUSED => ShellMsg::Refused(match r.take::<1>()?[0] {
                1 => Refusal::Rights,
                2 => Refusal::Unknown,
                3 => Refusal::Unavailable,
                4 => Refusal::Malformed,
                _ => return None,
            }),
            _ => return None,
        };
        r.end()?;
        Some(msg)
    }
}

/// One shell a remote session is attached to.
struct Attached {
    pty: HeldPty,
    reader: HeldReader,
    writer: HeldWriter,
    handle: HeldHandle,
}

impl Attached {
    fn let_go(self) {
        self.handle.release(Release::Detach);
    }
}

fn winsize(cols: u16, rows: u16) -> Winsize {
    Winsize {
        cols,
        rows,
        cell_w: 0,
        cell_h: 0,
    }
}

/// The kept shells of the session service at `socket`, for remote sessions.
pub struct ShellService {
    socket: PathBuf,
    sessions: HashMap<u32, Option<Attached>>,
}

impl ShellService {
    pub fn new(socket: PathBuf) -> Self {
        Self {
            socket,
            sessions: HashMap::new(),
        }
    }

    fn link(&self) -> Option<Link> {
        Link::connect(&self.socket).ok()
    }

    fn hold(&mut self, session: u32, conn: crate::persist_client::HeldConn) -> ShellMsg {
        let id = conn.id;
        let Ok((mut pty, handle)) = HeldPty::new(conn, Arc::new(AtomicBool::new(false))) else {
            return ShellMsg::Refused(Refusal::Unavailable);
        };
        let Some(reader) = pty.take_reader() else {
            handle.release(Release::Detach);
            return ShellMsg::Refused(Refusal::Unavailable);
        };
        let writer = pty.writer();
        if let Some(Some(old)) = self.sessions.insert(
            session,
            Some(Attached {
                pty,
                reader,
                writer,
                handle,
            }),
        ) {
            old.let_go();
        }
        ShellMsg::Attached { id }
    }

    fn request(&mut self, session: u32, msg: ShellMsg, rights: Rights) -> Option<ShellMsg> {
        let may = |r: Rights| rights.contains(r);
        let refused = Some(ShellMsg::Refused(Refusal::Rights));
        match msg {
            ShellMsg::List => {
                if !may(Rights::EXISTING_SESSIONS) {
                    return refused;
                }
                let Some(shells) = self.link().and_then(|l| l.list().ok()) else {
                    return Some(ShellMsg::Refused(Refusal::Unavailable));
                };
                Some(ShellMsg::Shells(
                    shells
                        .iter()
                        .map(|s| (s.id, s.size.cols, s.size.rows, s.created, s.attached))
                        .collect(),
                ))
            }
            ShellMsg::Attach { id, cols, rows } => {
                if !may(Rights::EXISTING_SESSIONS) || !may(Rights::VIEW) {
                    return refused;
                }
                let Some(link) = self.link() else {
                    return Some(ShellMsg::Refused(Refusal::Unavailable));
                };
                match link.attach(id, winsize(cols, rows)) {
                    Ok(conn) => Some(self.hold(session, conn)),
                    Err(_) => Some(ShellMsg::Refused(Refusal::Unknown)),
                }
            }
            ShellMsg::Spawn { cols, rows } => {
                if !may(Rights::NEW_SESSIONS) || !may(Rights::VIEW) {
                    return refused;
                }
                let Some(link) = self.link() else {
                    return Some(ShellMsg::Refused(Refusal::Unavailable));
                };
                let req = SpawnRequest {
                    program: None,
                    args: Vec::new(),
                    cwd: None,
                    env: Vec::new(),
                    size: winsize(cols, rows),
                };
                match link.spawn(&req) {
                    Ok(conn) => Some(self.hold(session, conn)),
                    Err(_) => Some(ShellMsg::Refused(Refusal::Unavailable)),
                }
            }
            ShellMsg::Input(data) => {
                // Input without the right to type is dropped, and said so once per message.
                if !may(Rights::TYPE) {
                    return refused;
                }
                let Some(Some(a)) = self.sessions.get_mut(&session) else {
                    return Some(ShellMsg::Refused(Refusal::Unknown));
                };
                if a.writer.write_all(&data).is_err() {
                    return Some(ShellMsg::Refused(Refusal::Unavailable));
                }
                None
            }
            ShellMsg::Resize { cols, rows } => {
                if let Some(Some(a)) = self.sessions.get_mut(&session) {
                    a.pty.resize(WindowSize {
                        num_lines: rows,
                        num_cols: cols,
                        cell_width: 0,
                        cell_height: 0,
                    });
                }
                None
            }
            ShellMsg::Detach => {
                if let Some(slot) = self.sessions.get_mut(&session) {
                    if let Some(a) = slot.take() {
                        a.let_go();
                    }
                }
                None
            }
            // Messages only the target sends.
            _ => Some(ShellMsg::Refused(Refusal::Malformed)),
        }
    }
}

impl Service for ShellService {
    fn opened(
        &mut self,
        session: u32,
        _info: &SessionInfo,
        _rights: Rights,
        _conn: crate::remote::devices::access::ConnectionId,
        _via: &super::Via,
    ) {
        self.sessions.insert(session, None);
    }

    fn data(&mut self, session: u32, data: &[u8], rights: Rights) -> Vec<Vec<u8>> {
        if !self.sessions.contains_key(&session) {
            return Vec::new();
        }
        let answer = match ShellMsg::decode(data) {
            Some(msg) => self.request(session, msg, rights),
            None => Some(ShellMsg::Refused(Refusal::Malformed)),
        };
        answer.map(|m| vec![m.encode()]).unwrap_or_default()
    }

    fn poll(&mut self) -> Vec<(u32, Vec<u8>)> {
        let mut out = Vec::new();
        for (session, slot) in &mut self.sessions {
            let Some(a) = slot else { continue };
            let mut buf = vec![0u8; OUTPUT_CHUNK];
            match a.reader.read(&mut buf) {
                Ok(0) => {
                    out.push((*session, ShellMsg::Exit.encode()));
                    *slot = None;
                }
                Ok(n) => {
                    buf.truncate(n);
                    out.push((*session, ShellMsg::Output(buf).encode()));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => {
                    out.push((*session, ShellMsg::Exit.encode()));
                    *slot = None;
                }
            }
        }
        out
    }

    fn closed(&mut self, session: u32) {
        if let Some(Some(a)) = self.sessions.remove(&session) {
            a.let_go();
        }
    }

    fn rights_changed(&mut self, session: u32, rights: Rights) {
        // Without the right to watch, no more output: the shell is let go (as on attach).
        if !rights.contains(Rights::VIEW) {
            if let Some(a) = self.sessions.get_mut(&session).and_then(Option::take) {
                a.let_go();
            }
        }
    }
}

impl Drop for ShellService {
    fn drop(&mut self) {
        for (_, slot) in self.sessions.drain() {
            if let Some(a) = slot {
                a.let_go();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn messages_round_trip_and_junk_is_refused() {
        let msgs = [
            ShellMsg::List,
            ShellMsg::Shells(vec![(1, 80, 24, 5, true), (2, 100, 30, 6, false)]),
            ShellMsg::Attach {
                id: 7,
                cols: 80,
                rows: 24,
            },
            ShellMsg::Spawn { cols: 1, rows: 1 },
            ShellMsg::Attached { id: 9 },
            ShellMsg::Output(b"out".to_vec()),
            ShellMsg::Input(b"in".to_vec()),
            ShellMsg::Resize { cols: 3, rows: 4 },
            ShellMsg::Detach,
            ShellMsg::Exit,
            ShellMsg::Refused(Refusal::Rights),
        ];
        for m in msgs {
            let e = m.encode();
            assert_eq!(ShellMsg::decode(&e), Some(m));
        }
        assert_eq!(ShellMsg::decode(&[]), None);
        assert_eq!(ShellMsg::decode(&[T_LIST, 0]), None);
        assert_eq!(ShellMsg::decode(&[T_SPAWN, 0, 0, 0, 1]), None);
        assert_eq!(ShellMsg::decode(&[T_REFUSED, 9]), None);
        assert_eq!(ShellMsg::decode(&[0x01]), None);
        assert_eq!(ShellMsg::decode(&[0x05]), None);
    }

    fn wait_output(service: &mut ShellService, session: u32, needle: &[u8]) -> Vec<u8> {
        let end = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while Instant::now() < end {
            for (s, m) in service.poll() {
                if s == session {
                    if let Some(ShellMsg::Output(d)) = ShellMsg::decode(&m) {
                        seen.extend_from_slice(&d);
                    }
                }
            }
            if seen.windows(needle.len()).any(|w| w == needle) {
                return seen;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no {needle:?} in {:?}", String::from_utf8_lossy(&seen));
    }

    #[test]
    fn a_remote_session_starts_types_into_and_detaches_from_a_kept_shell() {
        let (_tmp, handle, socket) = crate::persist_daemon::serve_for_test();
        let mut service = ShellService::new(socket.clone());
        service.sessions.insert(1, None);
        let ask = |service: &mut ShellService, msg: ShellMsg, rights: Rights| {
            service
                .data(1, &msg.encode(), rights)
                .first()
                .and_then(|m| ShellMsg::decode(m))
        };
        // Without the rights: refused.
        assert_eq!(
            ask(
                &mut service,
                ShellMsg::Spawn { cols: 80, rows: 24 },
                Rights::VIEW
            ),
            Some(ShellMsg::Refused(Refusal::Rights))
        );
        assert_eq!(
            ask(&mut service, ShellMsg::List, Rights::VIEW),
            Some(ShellMsg::Refused(Refusal::Rights))
        );
        let all = Rights::ALL;
        let Some(ShellMsg::Attached { id }) =
            ask(&mut service, ShellMsg::Spawn { cols: 80, rows: 24 }, all)
        else {
            panic!("not started");
        };
        // Watching only: typing is refused.
        assert_eq!(
            ask(
                &mut service,
                ShellMsg::Input(b"echo no\n".to_vec()),
                Rights::VIEW
            ),
            Some(ShellMsg::Refused(Refusal::Rights))
        );
        assert_eq!(
            ask(
                &mut service,
                ShellMsg::Input(b"echo pat''ina\n".to_vec()),
                all
            ),
            None
        );
        wait_output(&mut service, 1, b"patina");
        // Detached, the shell keeps running in the service and can be attached again.
        assert_eq!(ask(&mut service, ShellMsg::Detach, all), None);
        let Some(ShellMsg::Shells(list)) = ask(&mut service, ShellMsg::List, all) else {
            panic!()
        };
        assert!(list.iter().any(|s| s.0 == id), "{list:?}");
        assert_eq!(
            ask(
                &mut service,
                ShellMsg::Attach {
                    id,
                    cols: 80,
                    rows: 24
                },
                all
            ),
            Some(ShellMsg::Attached { id })
        );
        // The right to watch taken away: the shell is let go at once, no more output.
        service.rights_changed(1, Rights::ALL.without(Rights::VIEW));
        assert!(matches!(service.sessions.get(&1), Some(None)));
        assert_eq!(
            ask(&mut service, ShellMsg::Input(b"x".to_vec()), all),
            Some(ShellMsg::Refused(Refusal::Unknown))
        );
        assert_eq!(
            ask(
                &mut service,
                ShellMsg::Attach {
                    id,
                    cols: 80,
                    rows: 24
                },
                all
            ),
            Some(ShellMsg::Attached { id })
        );
        // The end of the remote session lets the shell go, it is not killed.
        service.closed(1);
        let link = Link::connect(&socket).unwrap();
        crate::remote::paths::pool::tests::wait_for("detached", || {
            link.list()
                .unwrap()
                .iter()
                .any(|s| s.id == id && !s.attached)
        });
        drop(service);
        handle.shutdown();
    }
}
