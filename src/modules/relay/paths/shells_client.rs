// SPDX-License-Identifier: GPL-3.0-or-later
//! This device's side of the kept shells of a paired device (the other side is `shells.rs`):
//! one outgoing connection per view, made on a thread of its own. It lists the shells first;
//! then it may carry one of them (or a new one) for a pane without a process
//! (`Session::virtual_pane`): the shell's output goes into the pane's terminal, what the pane
//! sends goes to the shell.
//!
//! What this device may do is the other device's decision (the rights it grants this device),
//! checked there for every message; this side only asks. Dropping [`RemoteShells`] detaches
//! the shell and closes the connection: the shell keeps running over there, it is never ended
//! from here.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::Duration;

use patina_link::{Fingerprint, Rights};

use super::outgoing::{DialError, Dialer, Outgoing};
use super::shell_proto::{Listed, Refusal, ShellMsg};
use crate::i18n::tr;
use crate::session::VirtualPort;

/// What a view asks the other device for; it grants at most what its level for this device
/// allows.
pub const WANTED: Rights = Rights::VIEW
    .union(Rights::TYPE)
    .union(Rights::EXISTING_SESSIONS)
    .union(Rights::NEW_SESSIONS);

/// What the connection tells the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Connected; the rights the other device granted.
    Connected(Rights),
    Shells(Vec<Listed>),
    Refused(Refusal),
    /// The connection could not be made, or it ended.
    Failed(DialError),
}

enum Cmd {
    List,
    /// Attach to the shell `id` (`None`: start a new one) for the pane at `port`.
    Open {
        id: Option<u64>,
        cols: u16,
        rows: u16,
        port: VirtualPort,
    },
    Resize(u16, u16),
}

/// A connection to the kept shells of a paired device.
pub struct RemoteShells {
    cmds: mpsc::Sender<Cmd>,
    events: mpsc::Receiver<Event>,
}

/// The text for a refusal of the other device.
pub fn refusal_text(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Rights => tr("The other device does not allow this device to do that."),
        Refusal::Unknown => tr("This shell is no longer there."),
        Refusal::Unavailable => {
            tr("The other device keeps no shells now (its session service is not running).")
        }
        Refusal::Malformed => tr("The other device did not understand the request."),
    }
}

impl RemoteShells {
    /// Connects to `device` and asks for its list of shells.
    pub fn connect(dialer: Dialer, device: Fingerprint) -> RemoteShells {
        let (cmds, rx) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        let _ = cmds.send(Cmd::List);
        let started = std::thread::Builder::new()
            .name("remote shells".into())
            .spawn(move || run(&dialer, &device, &rx, &tx));
        if started.is_err() {
            // No thread: the view hears it as a connection that failed.
            let (tx, failed) = mpsc::channel();
            let _ = tx.send(Event::Failed(DialError::NoPath));
            return RemoteShells {
                cmds,
                events: failed,
            };
        }
        RemoteShells { cmds, events }
    }

    /// Asks for the list again.
    pub fn list(&self) {
        let _ = self.cmds.send(Cmd::List);
    }

    /// Opens the shell `id` (`None`: a new one) in the pane whose far end is `port`.
    pub fn open(&self, id: Option<u64>, cols: u16, rows: u16, port: VirtualPort) {
        let _ = self.cmds.send(Cmd::Open {
            id,
            cols,
            rows,
            port,
        });
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.cmds.send(Cmd::Resize(cols, rows));
    }

    /// What happened since the last call, oldest first.
    pub fn events(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }
}

/// The pane a shell is shown in.
struct PaneEnd {
    peer: UnixStream,
    /// Kept open while the shell is shown (closing it ends the pane's terminal).
    _end: UnixStream,
    input: mpsc::Receiver<Vec<u8>>,
    attached: bool,
    /// The pane was told once that typing is not allowed.
    told_view_only: bool,
}

impl PaneEnd {
    fn new(port: VirtualPort) -> Option<PaneEnd> {
        let mut reader = port.peer.try_clone().ok()?;
        let (tx, input) = mpsc::channel();
        std::thread::Builder::new()
            .name("remote shell input".into())
            .spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(count @ 1..) = reader.read(&mut buffer) {
                    if tx.send(buffer[..count].to_vec()).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(PaneEnd {
            peer: port.peer,
            _end: port.end,
            input,
            attached: false,
            told_view_only: false,
        })
    }

    /// A line of Patina's own in the pane.
    fn say(&mut self, text: &str) {
        let _ = write!(self.peer, "\r\n[{text}]\r\n");
    }
}

fn send(link: &mut Outgoing, msg: &ShellMsg) -> Result<(), DialError> {
    link.send(&msg.encode())
}

fn run(
    dialer: &Dialer,
    device: &Fingerprint,
    cmds: &mpsc::Receiver<Cmd>,
    events: &mpsc::Sender<Event>,
) {
    let mut link = match dialer.connect(device, WANTED) {
        Ok(link) => link,
        Err(e) => {
            let _ = events.send(Event::Failed(e));
            return;
        }
    };
    let _ = events.send(Event::Connected(link.rights()));
    let mut pane: Option<PaneEnd> = None;
    let ended = loop {
        if let Err(e) = step(&mut link, cmds, events, &mut pane) {
            break e;
        }
    };
    match ended {
        // The view is gone: the shell is let go, the connection closed.
        None => {
            if pane.is_some_and(|p| p.attached) {
                let _ = send(&mut link, &ShellMsg::Detach);
            }
            link.close();
        }
        Some(e) => {
            if let Some(mut p) = pane.take() {
                p.say(e.message());
            }
            let _ = events.send(Event::Failed(e));
        }
    }
}

/// One round: the view's commands, the pane's input, then what came from the other device.
/// `Err(None)`: the view is gone; `Err(Some(_))`: the connection ended.
fn step(
    link: &mut Outgoing,
    cmds: &mpsc::Receiver<Cmd>,
    events: &mpsc::Sender<Event>,
    pane: &mut Option<PaneEnd>,
) -> Result<(), Option<DialError>> {
    loop {
        let msg = match cmds.try_recv() {
            Ok(Cmd::List) => ShellMsg::List,
            Ok(Cmd::Open {
                id,
                cols,
                rows,
                port,
            }) => {
                *pane = PaneEnd::new(port);
                if pane.is_none() {
                    continue;
                }
                match id {
                    Some(id) => ShellMsg::Attach { id, cols, rows },
                    None => ShellMsg::Spawn { cols, rows },
                }
            }
            Ok(Cmd::Resize(cols, rows)) if cols > 0 && rows > 0 => ShellMsg::Resize { cols, rows },
            Ok(Cmd::Resize(..)) => continue,
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => return Err(None),
        };
        send(link, &msg).map_err(Some)?;
    }
    // What the pane sends before the shell is attached waits for it.
    if let Some(p) = pane.as_mut().filter(|p| p.attached) {
        while let Ok(bytes) = p.input.try_recv() {
            if link.rights().contains(Rights::TYPE) {
                send(link, &ShellMsg::Input(bytes)).map_err(Some)?;
            } else if !p.told_view_only {
                p.told_view_only = true;
                p.say(tr(
                    "The other device does not allow typing here; you can only watch.",
                ));
            }
        }
    }
    let Some(data) = link.recv(Duration::from_millis(20)).map_err(Some)? else {
        return Ok(());
    };
    match ShellMsg::decode(&data) {
        Some(ShellMsg::Shells(list)) => {
            let _ = events.send(Event::Shells(list));
        }
        Some(ShellMsg::Output(bytes)) => {
            if let Some(p) = pane.as_mut() {
                let _ = p.peer.write_all(&bytes);
            }
        }
        Some(ShellMsg::Attached { .. }) => {
            if let Some(p) = pane.as_mut() {
                p.attached = true;
            }
        }
        Some(ShellMsg::Refused(refusal)) => match pane.as_mut() {
            // The shell could not be opened: said in the pane, which ends.
            Some(p) if !p.attached => {
                p.say(refusal_text(refusal));
                *pane = None;
            }
            // Input or a resize refused while it is shown (the rights narrowed meanwhile).
            Some(_) => {}
            None => {
                let _ = events.send(Event::Refused(refusal));
            }
        },
        Some(ShellMsg::Exit) => {
            if let Some(mut p) = pane.take() {
                p.say(tr("The shell on the other device ended."));
            }
        }
        // Messages only this side sends, or nothing readable: ignored.
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Instant;

    use patina_link::{Grant, TrustLevel};

    use super::*;
    use crate::remote::devices::book::tests::identities;
    use crate::remote::paths::outgoing::tests::{paired, up};
    use crate::remote::paths::policy::RemoteRules;
    use crate::remote::paths::pool::tests::{relays_with_keys, FakeConnector, FakeNet};
    use crate::remote::paths::relays::Paths;
    use crate::remote::paths::remote_end::RemoteEnd;
    use crate::remote::paths::shells::ShellService;

    /// Generous: the German CI job is slow.
    pub(crate) fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !done() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn end(
        net: &Arc<FakeNet>,
        registry: crate::remote::devices::access::Registry,
        reachable: bool,
        socket: &Path,
    ) -> RemoteEnd {
        let (relays, store) = relays_with_keys(&["a"]);
        let paths = Paths {
            relays,
            reachable,
            ..Paths::default()
        };
        RemoteEnd::start(
            &paths,
            &RemoteRules::unrestricted(),
            registry,
            Box::new(ShellService::new(socket.to_owned())),
            true,
            Arc::new(FakeConnector(Arc::clone(net))),
            store,
        )
        .unwrap()
    }

    /// The next event, within a minute.
    fn next(shells: &RemoteShells) -> Event {
        let mut got = None;
        wait("an event", || {
            got = shells.events.try_recv().ok();
            got.is_some()
        });
        got.unwrap()
    }

    /// A pane's far end as `Session::virtual_pane` makes it, and the pane's side of it.
    fn pane() -> (VirtualPort, UnixStream, UnixStream) {
        let (ours, peer) = UnixStream::pair().unwrap();
        let (our_end, end) = UnixStream::pair().unwrap();
        let port = VirtualPort {
            peer,
            end,
            restored: Arc::default(),
        };
        (port, ours, our_end)
    }

    /// Reads the pane's terminal side until `needle` shows.
    fn shows(terminal: &mut UnixStream, needle: &str) -> String {
        terminal
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let mut seen = Vec::new();
        let mut buffer = [0u8; 4096];
        while !String::from_utf8_lossy(&seen).contains(needle) {
            match terminal.read(&mut buffer) {
                Ok(0) | Err(_) => panic!("no {needle:?} in {:?}", String::from_utf8_lossy(&seen)),
                Ok(n) => seen.extend_from_slice(&buffer[..n]),
            }
        }
        String::from_utf8_lossy(&seen).into_owned()
    }

    /// The PC keeps shells and lets the laptop in (at `rights` of the level "own device"); the
    /// laptop dials once, so the relay knows both before a view connects.
    pub(crate) struct World {
        _tmp: crate::test_dir::TempDir,
        pub(crate) daemon: crate::persist_daemon::Handle,
        socket: std::path::PathBuf,
        pc_registry: crate::remote::devices::access::Registry,
        _pc: RemoteEnd,
        laptop: RemoteEnd,
    }

    impl World {
        pub(crate) fn new(rights: Rights) -> World {
            let (pc_registry, laptop_registry) = paired(TrustLevel::Own);
            World::of(pc_registry, laptop_registry, rights)
        }

        /// [`World::new`] on registries paired before.
        pub(crate) fn of(
            pc_registry: crate::remote::devices::access::Registry,
            laptop_registry: crate::remote::devices::access::Registry,
            rights: Rights,
        ) -> World {
            let (tmp, daemon, socket) = crate::persist_daemon::serve_for_test();
            let net = Arc::new(FakeNet::default());
            net.add("a", true);
            pc_registry
                .set_grant(
                    &identities()[1].fingerprint(),
                    Grant {
                        level: TrustLevel::Own,
                        rights,
                        expires_at: None,
                    },
                )
                .unwrap();
            let pc = end(&net, pc_registry.clone(), true, &socket);
            let laptop = end(&net, laptop_registry, false, Path::new("/nonexistent"));
            let dialer = laptop.dialer();
            wait("the relay", || up(&pc) && up(&laptop));
            wait("the paths", || {
                dialer
                    .connect(&identities()[0].fingerprint(), Rights::VIEW)
                    .map(Outgoing::close)
                    .is_ok()
            });
            World {
                _tmp: tmp,
                daemon,
                socket,
                pc_registry,
                _pc: pc,
                laptop,
            }
        }

        pub(crate) fn view(&self) -> RemoteShells {
            RemoteShells::connect(self.laptop.dialer(), identities()[0].fingerprint())
        }

        pub(crate) fn kept(&self) -> Vec<crate::persist_proto::ShellInfo> {
            crate::persist_client::Link::connect(&self.socket)
                .unwrap()
                .list()
                .unwrap()
        }
    }

    #[test]
    fn a_kept_shell_is_listed_opened_typed_into_detached_and_opened_again() {
        let world = World::new(TrustLevel::Own.max_rights());
        let view = world.view();
        assert!(matches!(next(&view), Event::Connected(r) if r == WANTED));
        assert_eq!(next(&view), Event::Shells(Vec::new()));
        // A new shell in a pane: what the pane sends is typed there, its output shows here.
        let (port, mut terminal, _end) = pane();
        view.open(None, 80, 24, port);
        wait("the shell", || world.kept().iter().any(|s| s.attached));
        terminal.write_all(b"echo pat''ina\n").unwrap();
        shows(&mut terminal, "patina");
        view.resize(100, 30);
        wait("the new size", || {
            world
                .kept()
                .iter()
                .any(|s| s.size.cols == 100 && s.size.rows == 30)
        });
        let id = world.kept()[0].id;
        // Closing the view lets the shell go; it keeps running on the PC.
        drop(view);
        wait("detached", || {
            world.kept().iter().any(|s| s.id == id && !s.attached)
        });
        let view = world.view();
        assert!(matches!(next(&view), Event::Connected(_)));
        let Event::Shells(list) = next(&view) else {
            panic!("a list");
        };
        assert!(list.iter().any(|s| s.id == id && !s.attached), "{list:?}");
        let (port, mut terminal, _end) = pane();
        view.open(Some(id), 80, 24, port);
        wait("attached again", || {
            world.kept().iter().any(|s| s.id == id && s.attached)
        });
        terminal.write_all(b"echo ag''ain\n").unwrap();
        shows(&mut terminal, "again");
        // The shell ends over there: the pane says so and ends.
        terminal.write_all(b"exit\n").unwrap();
        shows(&mut terminal, "ended");
        drop(view);
        world.daemon.shutdown();
    }

    #[test]
    fn without_the_rights_the_list_and_the_shells_stay_closed() {
        // Own device, but without "existing sessions": no list, no attaching; new ones only.
        let world = World::new(Rights::VIEW.union(Rights::TYPE).union(Rights::NEW_SESSIONS));
        let view = world.view();
        assert!(
            matches!(next(&view), Event::Connected(r) if !r.contains(Rights::EXISTING_SESSIONS))
        );
        assert_eq!(next(&view), Event::Refused(Refusal::Rights));
        let (port, mut terminal, _end) = pane();
        view.open(None, 80, 24, port);
        wait("the new shell", || world.kept().len() == 1);
        let id = world.kept()[0].id;
        terminal.write_all(b"echo n''ew\n").unwrap();
        shows(&mut terminal, "new");
        drop(view);
        wait("detached", || world.kept().iter().all(|s| !s.attached));
        let view = world.view();
        assert!(matches!(next(&view), Event::Connected(_)));
        assert_eq!(next(&view), Event::Refused(Refusal::Rights));
        let (port, mut terminal, _end) = pane();
        view.open(Some(id), 80, 24, port);
        shows(&mut terminal, refusal_text(Refusal::Rights));
        assert!(world.kept().iter().all(|s| !s.attached), "not attached");
        drop(view);
        // Watching only, without "new sessions": no new shell either; typing stays here.
        world
            .pc_registry
            .set_grant(
                &identities()[1].fingerprint(),
                Grant {
                    level: TrustLevel::Own,
                    rights: Rights::VIEW.union(Rights::EXISTING_SESSIONS),
                    expires_at: None,
                },
            )
            .unwrap();
        let view = world.view();
        assert!(matches!(next(&view), Event::Connected(r) if !r.contains(Rights::NEW_SESSIONS)));
        assert!(matches!(next(&view), Event::Shells(list) if list.len() == 1));
        let (port, mut terminal, _end) = pane();
        view.open(None, 80, 24, port);
        shows(&mut terminal, refusal_text(Refusal::Rights));
        assert_eq!(world.kept().len(), 1, "nothing started");
        let (port, mut terminal, _end) = pane();
        view.open(Some(id), 80, 24, port);
        wait("watching", || world.kept().iter().any(|s| s.attached));
        terminal.write_all(b"echo typed\n").unwrap();
        shows(&mut terminal, "only watch");
        drop(view);
        world.daemon.shutdown();
    }
}
