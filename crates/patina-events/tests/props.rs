// SPDX-License-Identifier: GPL-3.0-or-later
//! The event bus against a model (a small deterministic generator, no extra crate): each
//! subscriber sees its matching events in order, a full queue loses its oldest events and counts
//! them, nothing hostile gets in, and the counters add up.

use patina_events::*;
use patina_ids::{HostKey, ModuleId, PaneId, PaneKind, PluginId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn flag(&mut self) -> bool {
        self.below(2) == 0
    }
}

fn pane(r: &mut Rng) -> PaneId {
    PaneId(1 + r.below(4) as u64)
}

fn event(r: &mut Rng) -> Event {
    match r.below(13) {
        0 => Event::PaneOpened {
            pane: pane(r),
            kind: PaneKind::terminal(),
        },
        1 => Event::PaneClosed { pane: pane(r) },
        2 => Event::FocusChanged {
            pane: r.flag().then(|| pane(r)),
        },
        3 => Event::TitleChanged { pane: pane(r) },
        4 => Event::HostConnected {
            pane: pane(r),
            host: HostKey("ssh.web".into()),
        },
        5 => Event::HostDisconnected {
            pane: pane(r),
            host: HostKey("ssh.web".into()),
        },
        6 => Event::BlockFinished {
            pane: pane(r),
            block: r.next(),
            exit: r.flag().then_some(-1),
            millis: 5,
        },
        7 => Event::CwdChanged {
            pane: pane(r),
            // sometimes too long: the bus refuses it
            cwd: "d".repeat(if r.below(8) == 0 { MAX_CWD + 1 } else { 5 }),
        },
        8 => Event::PromptMark {
            pane: pane(r),
            mark: PromptMark::PromptStart,
        },
        9 => Event::Output {
            pane: pane(r),
            bytes: r.next() as u32,
        },
        10 => Event::SettingChanged {
            key: "k".repeat(if r.below(8) == 0 {
                MAX_SETTING_KEY + 1
            } else {
                3
            }),
        },
        11 => Event::ModuleToggled {
            module: ModuleId("ai".into()),
            on: r.flag(),
        },
        _ => Event::Custom {
            name: ["a", "b", "A b", ""][r.below(4)].to_owned(),
            data: "x".repeat(if r.below(8) == 0 {
                MAX_CUSTOM_DATA + 1
            } else {
                4
            }),
        },
    }
}

fn filter(r: &mut Rng) -> Filter {
    let mut f = if r.flag() {
        Filter::all()
    } else {
        let kinds: Vec<EventKind> = EventKind::ALL
            .iter()
            .copied()
            .filter(|_| r.below(3) == 0)
            .collect();
        Filter::kinds(kinds)
    };
    if r.below(3) == 0 {
        f = f.on_panes((0..r.below(3)).map(|_| pane(r)));
    }
    if r.below(4) == 0 {
        f.custom = BTreeSet::from(["a".to_owned()]);
    }
    f
}

fn who(r: &mut Rng) -> Subscriber {
    let p = PluginId(["p", "q"][r.below(2)].to_owned());
    match r.below(3) {
        0 => Subscriber::Module(ModuleId("ai".into())),
        1 => Subscriber::Plugin(p),
        _ => Subscriber::Lua(p),
    }
}

struct Model {
    filter: Filter,
    who: Subscriber,
    cap: usize,
    queue: VecDeque<Event>,
    dropped: u64,
}

#[test]
fn the_bus_equals_the_queue_model() {
    let mut r = Rng(1);
    for n in 0..400 {
        let mut bus = Bus::new();
        let mut subs: BTreeMap<SubId, Model> = BTreeMap::new();
        let (mut published, mut rejected, mut delivered, mut dropped) = (0u64, 0u64, 0u64, 0u64);
        for step in 0..120 {
            let at = format!("#{n}/{step}");
            match r.below(10) {
                0 | 1 => {
                    let (w, f, cap) = (who(&mut r), filter(&mut r), 1 + r.below(6));
                    let owned = subs.values().filter(|m| m.who == w).count();
                    match bus.subscribe_with(w.clone(), f.clone(), cap) {
                        Ok(id) => {
                            assert!(owned < MAX_SUBSCRIPTIONS_PER_OWNER, "{at}");
                            subs.insert(
                                id,
                                Model {
                                    filter: f,
                                    who: w,
                                    cap,
                                    queue: VecDeque::new(),
                                    dropped: 0,
                                },
                            );
                        }
                        Err(e) => {
                            assert_eq!(e, BusError::TooManyForOwner, "{at}");
                            assert_eq!(owned, MAX_SUBSCRIPTIONS_PER_OWNER, "{at}");
                        }
                    }
                }
                2 => {
                    if let Some(&id) = subs.keys().nth(r.below(subs.len().max(1))) {
                        assert!(bus.unsubscribe(id), "{at}");
                        subs.remove(&id);
                    }
                    assert!(!bus.unsubscribe(SubId(u64::MAX)), "{at}");
                }
                3 => {
                    let w = who(&mut r);
                    if r.flag() {
                        bus.unsubscribe_owner(&w);
                        subs.retain(|_, m| m.who != w);
                    } else if let Subscriber::Plugin(p) | Subscriber::Lua(p) = &w {
                        bus.unsubscribe_plugin(p);
                        subs.retain(|_, m| {
                            !matches!(&m.who, Subscriber::Plugin(x) | Subscriber::Lua(x) if x == p)
                        });
                    }
                }
                4 | 5 => {
                    // drain: subscribers in the order they subscribed, each one's events in order
                    let mut got: Vec<(Subscriber, Event)> = Vec::new();
                    bus.drain(&mut |s, e| got.push((s.clone(), e.clone())));
                    let want: Vec<(Subscriber, Event)> = subs
                        .values_mut()
                        .flat_map(|m| {
                            let w = m.who.clone();
                            m.queue.drain(..).map(move |e| (w.clone(), e))
                        })
                        .collect();
                    delivered += want.len() as u64;
                    assert_eq!(got, want, "{at}");
                }
                _ => {
                    let e = event(&mut r);
                    let ok = e.validate().is_ok();
                    let res = bus.try_publish(e.clone());
                    assert_eq!(res.is_ok(), ok, "{at}: {e:?}");
                    if ok {
                        published += 1;
                        for m in subs.values_mut().filter(|m| m.filter.matches(&e)) {
                            if m.queue.len() >= m.cap {
                                m.queue.pop_front();
                                m.dropped += 1;
                                dropped += 1;
                            }
                            m.queue.push_back(e.clone());
                        }
                    } else {
                        rejected += 1;
                    }
                }
            }
            for (id, m) in &subs {
                assert_eq!(bus.pending(*id), m.queue.len(), "{at}");
                assert_eq!(bus.dropped(*id), m.dropped, "{at}");
                assert!(bus.pending(*id) <= m.cap, "{at}");
            }
            assert_eq!(bus.subscriptions(), subs.len(), "{at}");
            let s = bus.stats();
            assert_eq!(
                (s.published, s.rejected, s.delivered, s.dropped),
                (published, rejected, delivered, dropped),
                "{at}"
            );
        }
    }
}

#[test]
fn the_limits_of_the_bus_hold() {
    let mut bus = Bus::new();
    let w = Subscriber::Module(ModuleId("ai".into()));
    for _ in 0..MAX_SUBSCRIPTIONS_PER_OWNER {
        bus.subscribe(w.clone(), Filter::all()).unwrap();
    }
    assert_eq!(
        bus.subscribe(w.clone(), Filter::all()),
        Err(BusError::TooManyForOwner)
    );
    // other owners fill the bus up to the overall limit, and not beyond
    let mut i = 0;
    let err = loop {
        let o = Subscriber::Module(ModuleId(format!("m{}", i / MAX_SUBSCRIPTIONS_PER_OWNER)));
        match bus.subscribe(o, Filter::all()) {
            Ok(_) => i += 1,
            Err(e) => break e,
        }
    };
    assert_eq!(err, BusError::TooManySubscriptions);
    assert_eq!(bus.subscriptions(), MAX_SUBSCRIPTIONS);
    // a huge queue request is cut, a zero one is one
    let mut bus = Bus::new();
    let a = bus
        .subscribe_with(w.clone(), Filter::all(), usize::MAX)
        .unwrap();
    let b = bus.subscribe_with(w, Filter::all(), 0).unwrap();
    for k in 0..3 {
        bus.publish(Event::TitleChanged { pane: PaneId(k) });
    }
    assert_eq!((bus.pending(a), bus.dropped(a)), (3, 0));
    assert_eq!((bus.pending(b), bus.dropped(b)), (1, 2));
}
