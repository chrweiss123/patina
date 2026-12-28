// SPDX-License-Identifier: GPL-3.0-or-later
//! Live sharing end to end: the PC and the laptop, paired for real, each with its hub, its
//! remote end and its `PathsLinks`, over a real relay on loopback (the `patina-relay` server in
//! this process).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use patina_link::TrustLevel;

use super::*;
use crate::remote::devices::book::tests::identities;
use crate::remote::paths::access::{AccessStore, MemoryStore};
use crate::remote::paths::outgoing::tests::paired;
use crate::remote::paths::policy::RemoteRules;
use crate::remote::paths::relay::tests::{join, start};
use crate::remote::paths::relay::RelayConnector;
use crate::remote::paths::relays::{Mode, Paths, Relay};
use crate::remote::paths::remote_end::RemoteEnd;
use crate::remote::share::hub::{Effect, Env, Hub};
use crate::remote::share::policy::SharePolicy;
use crate::remote::share::proto::Line;
use crate::remote::share::registry::RegistryDevices;
use crate::remote::share::screen::{Snapshot, Typed};

const PANE: crate::session::PaneId = 5;
const TAB: crate::session::PaneId = 40;

/// One device: its hub with the real transport and device store.
struct Side {
    hub: Hub,
    links: PathsLinks,
    devices: RegistryDevices,
    policy: SharePolicy,
    end: Option<RemoteEnd>,
}

impl Side {
    fn new(registry: Registry, relay: &Relay, store: Arc<MemoryStore>) -> Side {
        let table = Arc::new(Table::default());
        let paths = Paths {
            relays: vec![relay.clone()],
            reachable: true,
            ..Paths::default()
        };
        let end = RemoteEnd::start(
            &paths,
            &RemoteRules::unrestricted(),
            registry.clone(),
            Box::new(Mux::new(
                ShellService::new(PathBuf::from("/nonexistent")),
                Arc::clone(&table),
            )),
            true,
            true,
            Arc::new(RelayConnector),
            store as Arc<dyn AccessStore>,
        )
        .unwrap();
        table.set_dialer(Some(end.dialer()));
        Side {
            hub: Hub::default(),
            links: PathsLinks {
                table,
                registry: registry.clone(),
            },
            devices: RegistryDevices::new(registry),
            policy: SharePolicy::unrestricted(),
            end: Some(end),
        }
    }

    fn up(&self) -> bool {
        let end = self.end.as_ref().unwrap();
        end.dialer().running.pool.as_ref().is_some_and(|p| {
            p.status()
                .iter()
                .all(|(_, s)| matches!(s, RelayState::Connected { .. }))
        })
    }

    fn run<R>(&mut self, f: impl FnOnce(&mut Hub, &mut Env<'_>) -> R) -> (R, Vec<Effect>) {
        let mut env = Env {
            links: &mut self.links,
            devices: &mut self.devices,
            policy: &self.policy,
            outer_pq_only: true,
            now: crate::clock::now_millis() / 1000,
            effects: Vec::new(),
        };
        let out = f(&mut self.hub, &mut env);
        (out, env.effects)
    }

    /// What the application's timer does: what arrived to the hub, then its step.
    fn step(&mut self, screen: &Snapshot) -> Vec<Effect> {
        let mut effects = Vec::new();
        for event in self.links.table.take_events() {
            effects.extend(match event {
                LinkEvent::Received(conn, bytes) => {
                    self.run(|hub, env| hub.receive(conn, &bytes, env)).1
                }
                LinkEvent::Closed(conn) => self.run(|hub, env| hub.closed(conn, env)).1,
            });
        }
        let screen = screen.clone();
        effects.extend(
            self.run(|hub, env| hub.tick(env, &mut |_| Some(screen.clone())))
                .1,
        );
        effects
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        if let Some(end) = self.end.take() {
            end.stop();
        }
    }
}

/// Steps both sides until `done` holds for what one step left (timeout: 30 s, the
/// triple-hybrid handshakes are slow in debug builds).
fn until(
    pc: &mut Side,
    laptop: &mut Side,
    screen: &Snapshot,
    what: &str,
    mut done: impl FnMut(&[Effect], &[Effect], &mut Side, &mut Side) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let a = pc.step(screen);
        let b = laptop.step(screen);
        if done(&a, &b, pc, laptop) {
            return;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_pane_is_shared_watched_typed_in_and_stopped_over_a_real_relay() {
    let relay = start("tls");
    let entry = relay.entry("one", Mode::Tls);
    let stores = [
        Arc::new(MemoryStore::default()),
        Arc::new(MemoryStore::default()),
    ];
    for store in &stores {
        join(&relay, &entry, store);
    }
    let (pc_registry, laptop_registry) = paired(TrustLevel::Own);
    let laptop_fp = identities()[1].fingerprint();
    let mut pc = Side::new(pc_registry.clone(), &entry, Arc::clone(&stores[0]));
    let mut laptop = Side::new(laptop_registry.clone(), &entry, Arc::clone(&stores[1]));
    let deadline = Instant::now() + Duration::from_secs(30);
    while !(pc.up() && laptop.up()) {
        assert!(Instant::now() < deadline, "timed out waiting for the relay");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut screen = Snapshot {
        cols: 20,
        lines: vec![Line::default(); 3],
        cursor: Some((0, 0)),
        modes: 0,
    };
    screen.lines[0].text = "$ hello".into();

    // The PC shares; the connection is dialed in the background, the offer waits for it.
    let (share, _) = pc.run(|hub, env| hub.share(PANE, "build", &[laptop_fp], None, false, env));
    let share = share.expect("shared");
    until(&mut pc, &mut laptop, &screen, "the offer", |_, b, _, _| {
        b.contains(&Effect::Attention)
    });
    let conn = pc.links.connections()[0];
    let facts = pc.links.facts(conn).expect("facts of the connection");
    assert_eq!(facts.peer, laptop_fp);
    assert_eq!(facts.path, PathKind::Relay("one".into()));
    assert!(matches!(
        facts.outer,
        Outer::Tls {
            post_quantum: true,
            ..
        }
    ));
    let laptop_conn = laptop.links.connections()[0];
    assert!(matches!(
        laptop.links.facts(laptop_conn).unwrap().outer,
        Outer::Tls {
            post_quantum: true,
            ..
        }
    ));

    // The laptop accepts; the read-only tab opens and gets the screen.
    let (_, effects) = laptop.run(|hub, env| hub.accept_offer(0, env));
    let view = effects
        .iter()
        .find_map(|e| match e {
            Effect::OpenView { view, title, .. } if title == "build" => Some(*view),
            _ => None,
        })
        .expect("a read-only tab");
    let (_, mut drawn) = laptop.run(|hub, env| hub.view_opened(view, TAB, env));
    until(&mut pc, &mut laptop, &screen, "the screen", |_, b, _, _| {
        drawn.extend_from_slice(b);
        drawn.iter().any(|e| {
            matches!(e, Effect::Draw { pane: TAB, bytes } if bytes.windows(7).any(|w| w == b"$ hello"))
        })
    });

    // View only: the laptop's keys go nowhere.
    assert!(!laptop.run(|hub, env| hub.view_input(TAB, b"ls\r", env)).0);
    // The PC lets it type; the keys arrive as input of the shared pane.
    pc.run(|hub, env| hub.set_typing(share, conn, true, env))
        .0
        .unwrap();
    until(
        &mut pc,
        &mut laptop,
        &screen,
        "the typing grant",
        |_, _, _, l| l.run(|hub, env| hub.view_input(TAB, b"ls\r", env)).0,
    );
    let mut typed = Vec::new();
    until(&mut pc, &mut laptop, &screen, "the keys", |a, _, _, _| {
        typed.extend(a.iter().filter_map(|e| match e {
            Effect::Input { pane: PANE, typed } => Some(typed.clone()),
            _ => None,
        }));
        !typed.is_empty()
    });
    assert_eq!(typed[0], Typed::Keys(b"ls\r".to_vec()));

    // Emergency stop on the PC: everything ends on both sides.
    pc.run(|hub, env| hub.emergency_stop(env));
    assert!(pc.links.connections().is_empty());
    assert!(!pc.hub.active());
    until(
        &mut pc,
        &mut laptop,
        &screen,
        "the end on the laptop",
        |_, _, p, l| {
            l.links.connections().is_empty()
                && laptop_registry.connections().is_empty()
                && pc_registry.connections().is_empty()
                && !p.hub.active()
        },
    );
    assert!(!laptop.run(|hub, env| hub.view_input(TAB, b"x", env)).0);
}

#[test]
fn a_connection_being_made_counts_until_it_is_stopped_and_then_never_comes_up() {
    let (pc, _) = paired(TrustLevel::Own);
    let laptop = identities()[1].public().clone();
    let fp = laptop.fingerprint();
    let id = pc.reserve_id(&fp);
    // The sharing may address it while it is dialed; another peer may not use its id.
    assert!(pc.sharing_allows(id, &fp, Rights::VIEW));
    assert!(!pc.sharing_allows(id, &identities()[2].fingerprint(), Rights::VIEW));
    // The emergency stop ends it: when the dial finishes, it is not let up.
    pc.end(None);
    assert!(!pc.sharing_allows(id, &fp, Rights::VIEW));
    assert_eq!(
        pc.outgoing_as(Some(id), &laptop, "one", Rights::VIEW, None),
        None
    );
    assert!(pc.connections().is_empty());
    // Given back after a failed dial: the same.
    let id = pc.reserve_id(&fp);
    pc.release(id);
    assert_eq!(
        pc.outgoing_as(Some(id), &laptop, "one", Rights::VIEW, None),
        None
    );
    // A reserved one comes up under its id.
    let id = pc.reserve_id(&fp);
    assert_eq!(
        pc.outgoing_as(Some(id), &laptop, "one", Rights::VIEW, None),
        Some(id)
    );
    assert!(pc.sharing_allows(id, &fp, Rights::VIEW));
}

#[test]
fn only_sharing_payloads_go_to_the_hub() {
    assert!(is_sharing(&[0x20]));
    assert!(is_sharing(&[0x2f, 1]));
    assert!(!is_sharing(&[0x30]));
    assert!(!is_sharing(&[0x1f]));
    assert!(!is_sharing(&[]));
}

#[test]
fn the_inbound_path_shown_follows_the_session_to_the_relay_it_failed_over_to() {
    use crate::remote::paths::pool::tests::{relays_with_keys, wait_for, FakeConnector, FakeNet};
    use crate::remote::paths::relays::DeviceRoute;

    let net = Arc::new(FakeNet::default());
    net.add("a", true);
    net.add("b", true);
    let (pc_registry, laptop_registry) = paired(TrustLevel::Own);
    let pc_fp = identities()[0].fingerprint();
    let start = |registry: Registry, reachable: bool, devices: Vec<DeviceRoute>| {
        let (relays, store) = relays_with_keys(&["a", "b"]);
        let table = Arc::new(Table::default());
        let paths = Paths {
            relays,
            devices,
            reachable,
            ..Paths::default()
        };
        let end = RemoteEnd::start(
            &paths,
            &RemoteRules::unrestricted(),
            registry.clone(),
            Box::new(Mux::new(
                ShellService::new(PathBuf::from("/nonexistent")),
                Arc::clone(&table),
            )),
            true,
            true,
            Arc::new(FakeConnector(Arc::clone(&net))),
            store,
        )
        .unwrap();
        (end, PathsLinks { table, registry })
    };
    let (pc, pc_links) = start(pc_registry, true, Vec::new());
    let route = DeviceRoute {
        device: pc_fp.0.iter().map(|b| format!("{b:02x}")).collect(),
        relays: vec!["a".into(), "b".into()],
        direct: None,
    };
    let (laptop, _) = start(laptop_registry, false, vec![route]);
    let dialer = laptop.dialer();
    let mut link = None;
    wait_for("a connection", || {
        link = dialer.connect(&pc_fp, Rights::ALL).ok();
        link.is_some()
    });
    let mut link = link.unwrap();
    let shown = |links: &PathsLinks| {
        links
            .connections()
            .first()
            .and_then(|c| links.facts(*c))
            .map(|f| f.path)
    };
    // Any shell message gets an answer (here: refused as malformed), so a round trip shows
    // the frame arrived.
    link.send(b"one").unwrap();
    assert!(link.recv(Duration::from_secs(10)).unwrap().is_some());
    assert_eq!(shown(&pc_links), Some(PathKind::Relay("a".into())));

    net.kill("a");
    wait_for("failover", || {
        link.send(b"two").is_ok() && link.recv(Duration::from_millis(500)).unwrap().is_some()
    });
    assert_eq!(link.route(), "b");
    assert_eq!(shown(&pc_links), Some(PathKind::Relay("b".into())));
    drop(link);
    pc.stop();
    laptop.stop();
}
