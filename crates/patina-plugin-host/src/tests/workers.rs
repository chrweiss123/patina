// SPDX-License-Identifier: GPL-3.0-or-later
//! One worker thread per plugin: a slow plugin delays nobody else, each queue is bounded on its
//! own, an unloaded plugin's thread ends.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::support::pid;
use crate::guest::{Call, CallError, CallResult, Guest, Reply};
use crate::limits::MAX_WORKERS;
use crate::runtime::Runtime;
use crate::wasm::LoadError;
use crate::wit::patina::plugin::types::*;

const WAIT: Duration = Duration::from_secs(60);

/// A guest whose `init` waits until the test lets it go, and says when it started.
struct Gated {
    started: Sender<()>,
    go: Arc<Mutex<Receiver<()>>>,
}

impl Guest for Gated {
    fn init(&mut self) -> CallResult<()> {
        let _ = self.started.send(());
        let _ = self.go.lock().unwrap().recv_timeout(WAIT);
        Ok(())
    }
    fn on_event(&mut self, _: &Event) -> CallResult<()> {
        Ok(())
    }
    fn on_command(&mut self, _: &str, _: &[(String, String)]) -> CallResult<()> {
        Ok(())
    }
    fn on_ui(&mut self, _: &str, _: &UiEvent) -> CallResult<()> {
        Ok(())
    }
    fn view(&mut self, _: &str, _: ViewSize) -> CallResult<TreeChange> {
        Err(CallError::Unsupported)
    }
    fn pane(&mut self, _: &str, _: u64, _: ViewSize) -> CallResult<TreeChange> {
        Err(CallError::Unsupported)
    }
    fn marks(&mut self, _: &str) -> CallResult<Vec<Mark>> {
        Ok(vec![])
    }
    fn hover(&mut self, _: &str, _: &HoverCtx) -> CallResult<Card> {
        Err(CallError::Unsupported)
    }
    fn settings_changed(&mut self, _: &str, _: &Value) -> CallResult<()> {
        Ok(())
    }
}

struct Handle {
    started: Receiver<()>,
    go: Sender<()>,
}

fn load_gated(rt: &Runtime, name: &str) -> Handle {
    let (started_tx, started) = mpsc::channel();
    let (go, go_rx) = mpsc::channel();
    let guest = Gated {
        started: started_tx,
        go: Arc::new(Mutex::new(go_rx)),
    };
    rt.load_guest(&pid(name), move |_| Ok(Box::new(guest)), WAIT)
        .unwrap();
    Handle { started, go }
}

#[test]
fn a_plugin_that_is_busy_delays_no_other_plugin() {
    let rt = Runtime::start().unwrap();
    let slow = load_gated(&rt, "slow");
    let fast = load_gated(&rt, "fast");
    let caller = {
        let rt = rt.clone();
        std::thread::spawn(move || rt.call(&pid("slow"), Call::Init, WAIT))
    };
    // The slow plugin is inside its call now and stays there until it is let go.
    slow.started.recv_timeout(WAIT).unwrap();
    // The other plugin answers meanwhile (its `init` is let go beforehand).
    fast.go.send(()).unwrap();
    assert_eq!(rt.call(&pid("fast"), Call::Init, WAIT), Ok(Reply::Done));
    slow.go.send(()).unwrap();
    assert_eq!(caller.join().unwrap(), Ok(Reply::Done));
}

#[test]
fn the_queue_is_bounded_for_each_plugin_on_its_own() {
    let rt = Runtime::spawn(2, 3).unwrap();
    let slow = load_gated(&rt, "slow");
    load_gated(&rt, "other").go.send(()).unwrap();
    let first = {
        let rt = rt.clone();
        std::thread::spawn(move || rt.call(&pid("slow"), Call::Init, WAIT))
    };
    slow.started.recv_timeout(WAIT).unwrap();
    // Calls that nobody waits for stay in the queue (and never run); the next one is refused.
    let mut queued = 0;
    loop {
        match rt.call(&pid("slow"), Call::Init, Duration::ZERO) {
            Err(CallError::Queued) => queued += 1,
            Err(CallError::Busy) => break,
            other => panic!("{other:?}"),
        }
        assert!(queued <= 2, "the queue of 2 took more");
    }
    assert_eq!(queued, 2);
    // … while the other plugin has a queue of its own.
    assert_eq!(rt.call(&pid("other"), Call::Init, WAIT), Ok(Reply::Done));
    slow.go.send(()).unwrap();
    first.join().unwrap().unwrap();
}

#[test]
fn unloading_ends_the_thread_of_the_plugin_and_only_that() {
    let rt = Runtime::start().unwrap();
    load_gated(&rt, "a").go.send(()).unwrap();
    load_gated(&rt, "b").go.send(()).unwrap();
    assert_eq!(rt.workers(), 2);
    rt.unload(&pid("a"));
    assert_eq!(rt.workers(), 1);
    assert_eq!(
        rt.call(&pid("a"), Call::Init, WAIT),
        Err(CallError::NoPlugin)
    );
    assert_eq!(rt.call(&pid("b"), Call::Init, WAIT), Ok(Reply::Done));
    // The same id can come back.
    load_gated(&rt, "a").go.send(()).unwrap();
    assert_eq!(rt.call(&pid("a"), Call::Init, WAIT), Ok(Reply::Done));
}

#[test]
fn a_plugin_that_does_not_load_leaves_no_worker_and_the_old_one_stays_when_a_new_one_fails() {
    let rt = Runtime::start().unwrap();
    let r = rt.load_guest(&pid("bad"), |_| Err(LoadError::Invalid("no".into())), WAIT);
    assert!(r.is_err());
    assert_eq!(rt.workers(), 0);
    load_gated(&rt, "good").go.send(()).unwrap();
    let r = rt.load_guest(&pid("good"), |_| Err(LoadError::Invalid("no".into())), WAIT);
    assert!(r.is_err());
    assert_eq!(rt.workers(), 1);
    assert_eq!(rt.call(&pid("good"), Call::Init, WAIT), Ok(Reply::Done));
}

#[test]
fn the_number_of_workers_is_limited() {
    let rt = Runtime::start().unwrap();
    for i in 0..MAX_WORKERS {
        rt.load_guest(
            &pid(&format!("p{i}")),
            |_| {
                let (started, _) = mpsc::channel();
                let (_, go) = mpsc::channel();
                Ok(Box::new(Gated {
                    started,
                    go: Arc::new(Mutex::new(go)),
                }))
            },
            WAIT,
        )
        .unwrap();
    }
    let r = rt.load_guest(
        &pid("one-too-many"),
        |_| Err(LoadError::Invalid("not reached".into())),
        WAIT,
    );
    assert!(matches!(r, Err(LoadError::Invalid(m)) if m.contains("more than")));
    assert_eq!(rt.workers(), MAX_WORKERS);
}

#[test]
fn a_panic_in_one_worker_leaves_the_others_alone() {
    let rt = Runtime::start().unwrap();
    load_gated(&rt, "a").go.send(()).unwrap();
    load_gated(&rt, "b").go.send(()).unwrap();
    rt.panic_job(&pid("a"));
    assert_eq!(rt.call(&pid("a"), Call::Init, WAIT), Ok(Reply::Done));
    assert_eq!(rt.call(&pid("b"), Call::Init, WAIT), Ok(Reply::Done));
}
