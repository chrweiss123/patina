// SPDX-License-Identifier: GPL-3.0-or-later
//! The kept shells of the session service (`persist_daemon.rs`) as a [`Service`] of the remote
//! end: a paired device lists them, attaches to one (it moves to that device, as when another
//! window attaches; the window gets it back by attaching again) or starts a new one, types,
//! resizes and detaches. Every request is checked against the rights the target granted
//! (`EXISTING_SESSIONS`, `NEW_SESSIONS`, `VIEW`, `TYPE`), checked anew for every message.
//! When a remote session ends, its shell is detached, never killed.
//!
//! The messages are those of `shell_proto.rs`.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use alacritty_terminal::event::WindowSize;
use patina_link::{Rights, SessionInfo};

use super::endpoint::Service;
pub use super::shell_proto::{Listed, Refusal, ShellMsg};
use crate::persist_client::{HeldHandle, HeldPty, HeldReader, HeldWriter, Link, Release};
use crate::persist_proto::{SpawnRequest, Winsize};

/// Most output bytes sent per message (well below the 64 KiB a transport frame carries).
const OUTPUT_CHUNK: usize = 32 * 1024;

/// One shell a remote session is attached to.
struct Attached {
    pty: HeldPty,
    reader: HeldReader,
    writer: HeldWriter,
    handle: HeldHandle,
    /// Started by this session (`NEW_SESSIONS`), not an existing one it opened.
    spawned: bool,
}

impl Attached {
    fn let_go(self) {
        self.handle.release(Release::Detach);
    }

    /// Whether `rights` still allow holding this shell: watching, and the right it was opened
    /// with (a shell this session started counts as an existing one too).
    fn allowed(&self, rights: Rights) -> bool {
        rights.contains(Rights::VIEW)
            && (rights.contains(Rights::EXISTING_SESSIONS)
                || (self.spawned && rights.contains(Rights::NEW_SESSIONS)))
    }
}

/// When the terminal of the shell `pid` last had input or output: the times of its terminal
/// device (as `w` shows idle times; the kernel keeps them to a few seconds). 0: unknown.
fn last_active(pid: u32) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(format!("/proc/{pid}/fd/0"))
        .map(|m| m.atime().max(m.mtime()).max(0) as u64)
        .unwrap_or(0)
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

    fn hold(
        &mut self,
        session: u32,
        conn: crate::persist_client::HeldConn,
        spawned: bool,
    ) -> ShellMsg {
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
                spawned,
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
                let Some(link) = self.link() else {
                    return Some(ShellMsg::Refused(Refusal::Unavailable));
                };
                let Ok(shells) = link.list() else {
                    return Some(ShellMsg::Refused(Refusal::Unavailable));
                };
                let labels = link
                    .layout()
                    .ok()
                    .flatten()
                    .map(|json| crate::persist_app::kept_labels(&json))
                    .unwrap_or_default();
                Some(ShellMsg::Shells(
                    shells
                        .iter()
                        .map(|s| {
                            let (name, host) = labels.get(&s.id).cloned().unwrap_or_default();
                            Listed {
                                id: s.id,
                                cols: s.size.cols,
                                rows: s.size.rows,
                                created: s.created,
                                last_active: last_active(s.pid),
                                attached: s.attached,
                                name,
                                host,
                            }
                        })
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
                    Ok(conn) => Some(self.hold(session, conn, false)),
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
                    Ok(conn) => Some(self.hold(session, conn, true)),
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
        // The rights of this very message count, also before the change itself arrives.
        self.rights_changed(session, rights);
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
                // The end of the shell comes as the child event, not as the end of the output.
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if a.pty.next_child_event().is_some() {
                        out.push((*session, ShellMsg::Exit.encode()));
                        *slot = None;
                    }
                }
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
        // Without the right to watch, or the right the shell was opened with, the shell is let
        // go at once (the same rights as on attach): no more output, no more input.
        if let Some(slot) = self.sessions.get_mut(&session) {
            if slot.as_ref().is_some_and(|a| !a.allowed(rights)) {
                if let Some(a) = slot.take() {
                    a.let_go();
                }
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
                all.without(Rights::TYPE)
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
        let listed = list.iter().find(|s| s.id == id).expect("listed");
        // Its terminal was just used; no window named it.
        let now = crate::clock::now_secs();
        assert!(
            listed.last_active + 120 > now && listed.last_active <= now + 1,
            "{listed:?}"
        );
        assert_eq!((listed.name.as_str(), listed.host.as_str()), ("", ""));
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
        // The right to open existing shells taken away: an opened shell is let go too (at
        // once, and with the first message under the narrower rights), a shell this session
        // started stays while it may start new ones.
        let narrower = Rights::ALL.without(Rights::EXISTING_SESSIONS);
        service.rights_changed(1, narrower);
        assert!(matches!(service.sessions.get(&1), Some(None)));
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
        assert_eq!(
            ask(&mut service, ShellMsg::Input(b"x".to_vec()), narrower),
            Some(ShellMsg::Refused(Refusal::Unknown))
        );
        let Some(ShellMsg::Attached { id: started }) =
            ask(&mut service, ShellMsg::Spawn { cols: 80, rows: 24 }, all)
        else {
            panic!("not started");
        };
        assert_ne!(started, id);
        service.rights_changed(1, narrower);
        assert!(matches!(service.sessions.get(&1), Some(Some(_))));
        service.rights_changed(1, narrower.without(Rights::NEW_SESSIONS));
        assert!(matches!(service.sessions.get(&1), Some(None)));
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
