// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

fn pane(n: u64) -> PaneId {
    PaneId(n)
}
fn module(s: &str) -> Subscriber {
    Subscriber::Module(ModuleId(s.into()))
}
fn plugin(s: &str) -> Subscriber {
    Subscriber::Plugin(PluginId(s.into()))
}
fn lua(s: &str) -> Subscriber {
    Subscriber::Lua(PluginId(s.into()))
}
fn output(p: u64, bytes: u32) -> Event {
    Event::Output {
        pane: pane(p),
        bytes,
    }
}

/// All events of the drain as (subscriber, event).
fn drained(bus: &mut Bus) -> Vec<(Subscriber, Event)> {
    let mut out = Vec::new();
    bus.drain(&mut |who, e| out.push((who.clone(), e.clone())));
    out
}

fn every_event() -> Vec<Event> {
    vec![
        Event::PaneOpened {
            pane: pane(1),
            kind: PaneKind::terminal(),
        },
        Event::PaneClosed { pane: pane(1) },
        Event::FocusChanged {
            pane: Some(pane(1)),
        },
        Event::FocusChanged { pane: None },
        Event::TitleChanged { pane: pane(1) },
        Event::HostConnected {
            pane: pane(1),
            host: HostKey("web".into()),
        },
        Event::HostDisconnected {
            pane: pane(1),
            host: HostKey("web".into()),
        },
        Event::BlockFinished {
            pane: pane(1),
            block: 3,
            exit: Some(1),
            millis: 40,
        },
        Event::CwdChanged {
            pane: pane(1),
            cwd: "/tmp".into(),
        },
        Event::PromptMark {
            pane: pane(1),
            mark: PromptMark::OutputStart,
        },
        output(1, 10),
        Event::SettingChanged { key: "a.b".into() },
        Event::ModuleToggled {
            module: ModuleId("ai".into()),
            on: true,
        },
        Event::custom("x.y", "{}").unwrap(),
    ]
}

#[test]
fn every_kind_has_a_name_that_parses_and_is_a_valid_right_part() {
    assert_eq!(EventKind::ALL.len(), 13);
    for k in EventKind::ALL {
        assert_eq!(EventKind::parse(k.name()), Some(k));
        assert!(valid_id(&k.right_name()), "{}", k.right_name());
        assert!(k.right_name().starts_with("events."));
    }
    let names: BTreeSet<_> = EventKind::ALL.iter().map(|k| k.name()).collect();
    assert_eq!(names.len(), 13);
    assert_eq!(EventKind::parse("nope"), None);
    // `kind()` covers every event, and ALL has each kind once.
    let kinds: BTreeSet<_> = every_event().iter().map(Event::kind).collect();
    assert_eq!(kinds.len(), 13);
}

#[test]
fn panes_of_events() {
    for e in every_event() {
        let want = match e.kind() {
            EventKind::SettingChanged | EventKind::ModuleToggled | EventKind::Custom => None,
            EventKind::FocusChanged if e == (Event::FocusChanged { pane: None }) => None,
            _ => Some(pane(1)),
        };
        assert_eq!(e.pane(), want, "{e:?}");
    }
}

#[test]
fn a_subscriber_gets_what_its_filter_wants() {
    let mut bus = Bus::new();
    let all = bus.subscribe(module("all"), Filter::all()).unwrap();
    let blocks = bus
        .subscribe(
            plugin("p"),
            Filter::kinds([EventKind::BlockFinished, EventKind::PaneClosed]),
        )
        .unwrap();
    let pane2 = bus
        .subscribe(lua("p"), Filter::all().on_panes([pane(2)]))
        .unwrap();
    for e in every_event() {
        bus.publish(e);
    }
    bus.publish(output(2, 5));
    assert_eq!(bus.pending(all), 15);
    assert_eq!(bus.pending(blocks), 2);
    // Only the pane 2 event: events of no pane and of other panes do not pass.
    assert_eq!(bus.pending(pane2), 1);
    let got = drained(&mut bus);
    let for_plugin: Vec<_> = got.iter().filter(|(w, _)| *w == plugin("p")).collect();
    assert_eq!(for_plugin.len(), 2);
    assert!(matches!(for_plugin[0].1, Event::PaneClosed { .. }));
    assert!(matches!(for_plugin[1].1, Event::BlockFinished { .. }));
    assert_eq!(bus.pending(all), 0);
}

#[test]
fn custom_events_are_filtered_by_name() {
    let mut bus = Bus::new();
    let a = bus
        .subscribe(
            plugin("a"),
            Filter::custom_names(["alarm.new", "alarm.gone"]),
        )
        .unwrap();
    let all_custom = bus
        .subscribe(plugin("b"), Filter::kinds([EventKind::Custom]))
        .unwrap();
    let no_custom = bus
        .subscribe(plugin("c"), Filter::kinds([EventKind::Output]))
        .unwrap();
    for name in ["alarm.new", "alarm.other", "alarm.gone"] {
        bus.publish(Event::custom(name, "").unwrap());
    }
    assert_eq!(
        (
            bus.pending(a),
            bus.pending(all_custom),
            bus.pending(no_custom)
        ),
        (2, 3, 0)
    );
    // An empty name list is every name, with the custom kind only when the kinds say so.
    let none = Filter::custom_names([]);
    assert!(none.matches(&Event::custom("x", "").unwrap()));
    assert!(!none.matches(&output(1, 1)));
}

#[test]
fn delivery_is_fifo_per_subscriber() {
    let mut bus = Bus::new();
    bus.subscribe(module("one"), Filter::all()).unwrap();
    bus.subscribe(plugin("two"), Filter::kinds([EventKind::Output]))
        .unwrap();
    for i in 0..50 {
        bus.publish(output(1, i));
        bus.publish(Event::SettingChanged {
            key: format!("k{i}"),
        });
    }
    let got = drained(&mut bus);
    for who in [module("one"), plugin("two")] {
        let seq: Vec<u32> = got
            .iter()
            .filter(|(w, _)| *w == who)
            .filter_map(|(_, e)| match e {
                Event::Output { bytes, .. } => Some(*bytes),
                _ => None,
            })
            .collect();
        assert_eq!(seq, (0..50).collect::<Vec<_>>(), "{who:?}");
    }
    // Events of different kinds keep their publication order for the subscriber that gets both.
    let one: Vec<_> = got.iter().filter(|(w, _)| *w == module("one")).collect();
    assert!(matches!(one[0].1, Event::Output { bytes: 0, .. }));
    assert!(matches!(one[1].1, Event::SettingChanged { .. }));
    assert!(matches!(one[2].1, Event::Output { bytes: 1, .. }));
}

#[test]
fn subscribers_are_served_in_the_order_they_subscribed() {
    let mut bus = Bus::new();
    for who in [lua("c"), module("a"), plugin("b")] {
        bus.subscribe(who, Filter::all()).unwrap();
    }
    bus.publish(output(1, 1));
    let order: Vec<_> = drained(&mut bus).into_iter().map(|(w, _)| w).collect();
    assert_eq!(order, [lua("c"), module("a"), plugin("b")]);
}

#[test]
fn a_full_queue_loses_its_oldest_events_and_counts_them() {
    let mut bus = Bus::new();
    let slow = bus
        .subscribe_with(plugin("slow"), Filter::all(), 3)
        .unwrap();
    let fast = bus.subscribe(module("fast"), Filter::all()).unwrap();
    for i in 0..10 {
        bus.publish(output(1, i));
    }
    assert_eq!(bus.pending(slow), 3);
    assert_eq!(bus.dropped(slow), 7);
    assert_eq!(bus.dropped(fast), 0);
    assert_eq!(bus.stats().dropped, 7);
    let got = drained(&mut bus);
    let slow_bytes: Vec<u32> = got
        .iter()
        .filter(|(w, _)| *w == plugin("slow"))
        .map(|(_, e)| match e {
            Event::Output { bytes, .. } => *bytes,
            _ => unreachable!(),
        })
        .collect();
    // The newest three, still in order.
    assert_eq!(slow_bytes, [7, 8, 9]);
    assert_eq!(got.iter().filter(|(w, _)| *w == module("fast")).count(), 10);
    // The queue works again after a drain.
    bus.publish(output(1, 99));
    assert_eq!(bus.pending(slow), 1);
    assert_eq!(bus.dropped(slow), 7);
}

#[test]
fn queue_sizes_are_clamped() {
    let mut bus = Bus::new();
    let zero = bus.subscribe_with(module("z"), Filter::all(), 0).unwrap();
    bus.publish(output(1, 1));
    bus.publish(output(1, 2));
    assert_eq!((bus.pending(zero), bus.dropped(zero)), (1, 1));
    // A huge request is capped; the queue never holds more than the cap.
    let huge = bus
        .subscribe_with(module("h"), Filter::all(), usize::MAX)
        .unwrap();
    for i in 0..(MAX_QUEUE as u32 + 10) {
        bus.publish(output(1, i));
    }
    assert_eq!(bus.pending(huge), MAX_QUEUE);
    assert_eq!(bus.dropped(huge), 10);
}

#[test]
fn unsubscribing_ends_delivery_and_discards_the_queue() {
    let mut bus = Bus::new();
    let a = bus.subscribe(plugin("a"), Filter::all()).unwrap();
    let a2 = bus.subscribe(plugin("a"), Filter::all()).unwrap();
    let l = bus.subscribe(lua("a"), Filter::all()).unwrap();
    let m = bus.subscribe(module("a"), Filter::all()).unwrap();
    bus.publish(output(1, 1));
    assert!(bus.unsubscribe(a));
    assert!(!bus.unsubscribe(a), "already gone");
    assert_eq!(bus.pending(a), 0);
    bus.unsubscribe_owner(&plugin("a"));
    assert_eq!(bus.pending(a2), 0);
    assert_eq!(bus.subscriptions(), 2);
    // Lua and module with the same text are other owners.
    assert_eq!(bus.pending(l), 1);
    assert_eq!(bus.pending(m), 1);
    bus.unsubscribe_plugin(&PluginId("a".into()));
    assert_eq!(bus.subscriptions(), 1, "the module stays");
    let got = drained(&mut bus);
    assert_eq!(got.len(), 1);
    // The ids are not reused.
    let again = bus.subscribe(plugin("a"), Filter::all()).unwrap();
    assert!(![a, a2, l, m].contains(&again));
}

#[test]
fn an_unsubscribed_owner_gets_nothing_published_later() {
    let mut bus = Bus::new();
    bus.subscribe(plugin("a"), Filter::all()).unwrap();
    bus.unsubscribe_owner(&plugin("a"));
    bus.publish(output(1, 1));
    assert!(drained(&mut bus).is_empty());
    assert_eq!(bus.stats().published, 1);
    assert_eq!(bus.stats().delivered, 0);
}

#[test]
fn subscriptions_are_bounded() {
    let mut bus = Bus::new();
    for _ in 0..MAX_SUBSCRIPTIONS_PER_OWNER {
        bus.subscribe(plugin("flood"), Filter::all()).unwrap();
    }
    assert_eq!(
        bus.subscribe(plugin("flood"), Filter::all()),
        Err(BusError::TooManyForOwner)
    );
    // Others are not hurt, up to the overall limit.
    let mut n = MAX_SUBSCRIPTIONS_PER_OWNER;
    let mut i = 0;
    while n < MAX_SUBSCRIPTIONS {
        bus.subscribe(plugin(&format!("p{i}")), Filter::all())
            .unwrap();
        n += 1;
        if n.is_multiple_of(MAX_SUBSCRIPTIONS_PER_OWNER) {
            i += 1;
        }
    }
    assert_eq!(
        bus.subscribe(module("late"), Filter::all()),
        Err(BusError::TooManySubscriptions)
    );
    // Removing the flood makes room again.
    bus.unsubscribe_owner(&plugin("flood"));
    bus.subscribe(module("late"), Filter::all()).unwrap();
    assert!(!BusError::TooManyForOwner.to_string().is_empty());
}

#[test]
fn hostile_events_are_rejected_and_counted() {
    let mut bus = Bus::new();
    let id = bus.subscribe(module("m"), Filter::all()).unwrap();
    let huge = "x".repeat(MAX_CUSTOM_DATA + 1);
    assert_eq!(Event::custom("ok", &huge), Err(EventError::DataTooLong));
    assert_eq!(Event::custom("", "x"), Err(EventError::BadName));
    assert_eq!(Event::custom("Upper", "x"), Err(EventError::BadName));
    assert_eq!(Event::custom("a b", "x"), Err(EventError::BadName));
    assert_eq!(Event::custom("ä", "x"), Err(EventError::BadName));
    assert_eq!(Event::custom("a..b", "x"), Err(EventError::BadName));
    assert_eq!(
        Event::custom(&"n".repeat(MAX_CUSTOM_NAME + 1), "x"),
        Err(EventError::BadName)
    );
    assert!(Event::custom(&"n".repeat(MAX_CUSTOM_NAME), &"x".repeat(MAX_CUSTOM_DATA)).is_ok());

    // Variants built by hand skip the constructor but not the bus.
    let hand = Event::Custom {
        name: "A B".into(),
        data: huge.clone(),
    };
    assert_eq!(bus.try_publish(hand), Err(EventError::BadName));
    bus.publish(Event::Custom {
        name: "ok".into(),
        data: huge,
    });
    bus.publish(Event::CwdChanged {
        pane: pane(1),
        cwd: "/".repeat(MAX_CWD + 1),
    });
    bus.publish(Event::SettingChanged {
        key: "k".repeat(MAX_SETTING_KEY + 1),
    });
    assert_eq!(bus.stats().rejected, 4);
    assert_eq!(bus.stats().published, 0);
    assert_eq!(bus.pending(id), 0);
    // The longest allowed ones pass.
    bus.publish(Event::CwdChanged {
        pane: pane(1),
        cwd: "/".repeat(MAX_CWD),
    });
    bus.publish(Event::custom("ok", &"x".repeat(MAX_CUSTOM_DATA)).unwrap());
    assert_eq!(bus.pending(id), 2);
}

#[test]
fn a_big_event_is_shared_between_queues_not_copied() {
    let mut bus = Bus::new();
    for i in 0..60 {
        bus.subscribe(plugin(&format!("p{}", i / 30)), Filter::all())
            .unwrap();
    }
    // 60 queues x 16 KiB would be about 1 MB if copied; the queues hold one shared copy.
    bus.publish(Event::custom("big", &"x".repeat(MAX_CUSTOM_DATA)).unwrap());
    let first = bus.subs[0].queue[0].clone();
    assert!(bus.subs.iter().all(|s| Arc::ptr_eq(&s.queue[0], &first)));
    assert_eq!(drained(&mut bus).len(), 60);
}

#[test]
fn stats_add_up() {
    let mut bus = Bus::new();
    bus.subscribe_with(module("a"), Filter::all(), 10).unwrap();
    bus.subscribe_with(module("b"), Filter::kinds([EventKind::Output]), 10)
        .unwrap();
    for i in 0..25 {
        bus.publish(output(1, i));
    }
    bus.publish(Event::SettingChanged { key: "x".into() });
    let s = bus.stats();
    assert_eq!(s.published, 26);
    let got = drained(&mut bus);
    let s = bus.stats();
    // a: 10 of 26 kept, 16 dropped; b: 10 of 25 kept, 15 dropped.
    assert_eq!((s.delivered, s.dropped), (20, 31));
    assert_eq!(got.len() as u64, s.delivered);
    assert_eq!(s.delivered + s.dropped, 26 + 25);
}

#[test]
fn a_hundred_thousand_events_with_a_slow_and_a_fast_subscriber() {
    const N: u32 = 100_000;
    let mut bus = Bus::new();
    let fast = bus
        .subscribe_with(module("fast"), Filter::all(), MAX_QUEUE)
        .unwrap();
    let slow = bus
        .subscribe_with(plugin("slow"), Filter::all(), 100)
        .unwrap();
    let outputs = bus
        .subscribe_with(
            lua("out"),
            Filter::kinds([EventKind::Output]).on_panes([pane(7)]),
            256,
        )
        .unwrap();
    let mut seen_fast = Vec::new();
    let mut seen_slow = Vec::new();
    let mut seen_out = 0u64;
    let mut max_pending = 0;
    for i in 0..N {
        // A mix: mostly output, some of another pane, some without a pane.
        match i % 10 {
            0 => bus.publish(Event::SettingChanged {
                key: format!("k{i}"),
            }),
            1 | 2 => bus.publish(output(8, i)),
            _ => bus.publish(output(7, i)),
        }
        max_pending = max_pending
            .max(bus.pending(fast))
            .max(bus.pending(slow))
            .max(bus.pending(outputs));
        // The app drains once per frame: here every 5000 events.
        if i % 5000 == 4999 {
            bus.drain(&mut |who, e| {
                let n = match e {
                    Event::Output { bytes, .. } => *bytes,
                    Event::SettingChanged { key } => key[1..].parse().unwrap(),
                    _ => unreachable!(),
                };
                match who {
                    Subscriber::Module(_) => seen_fast.push(n),
                    Subscriber::Plugin(_) => seen_slow.push(n),
                    Subscriber::Lua(_) => seen_out += 1,
                }
            });
        }
    }
    // Nothing queued ever exceeded a bound.
    assert!(max_pending <= MAX_QUEUE);
    assert!(bus.pending(slow) == 0 && bus.pending(fast) == 0);
    // The fast one lost nothing and saw everything in order.
    assert_eq!(seen_fast.len(), N as usize);
    assert!(seen_fast.windows(2).all(|w| w[0] < w[1]));
    // The slow one kept the last 100 of each 5000 and counted the rest.
    assert_eq!(seen_slow.len(), 100 * (N as usize / 5000));
    assert!(seen_slow.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(bus.dropped(slow) as usize, N as usize - seen_slow.len());
    assert_eq!(bus.dropped(fast), 0);
    // The Lua script saw only pane 7 output, at most 256 per round.
    assert!(seen_out > 0 && seen_out <= 256 * (N as u64 / 5000));
    let s = bus.stats();
    assert_eq!(s.published, N as u64);
    assert_eq!(s.rejected, 0);
    assert_eq!(
        s.delivered,
        (seen_fast.len() + seen_slow.len()) as u64 + seen_out
    );
}

#[test]
fn a_drain_with_nothing_queued_is_a_no_op() {
    let mut bus = Bus::new();
    assert!(drained(&mut bus).is_empty());
    bus.subscribe(module("a"), Filter::all()).unwrap();
    assert!(drained(&mut bus).is_empty());
    assert_eq!(bus.stats(), Stats::default());
}
