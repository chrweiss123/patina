// SPDX-License-Identifier: GPL-3.0-or-later
//! The worker: all plugin code (WebAssembly and Lua) runs on one thread, so the UI never waits
//! for a plugin. Callers block on their own threads with a timeout; a call that is still queued
//! when its caller gives up never runs; the worker survives panics of a job; a clock thread
//! ends calls that run too long (see `wasm.rs`).
//!
//! Lessons of the 2.x sandbox (`src/plugin_rt.rs`) kept: a bounded queue (`Busy`, never
//! unbounded), the `WAITING/RUNNING/GIVEN_UP` hand-over, `catch_unwind` around every job, the
//! clock thread owned by the worker (it stops with it), no native unwind info.

use std::collections::HashMap;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::Duration;

use patina_ids::PluginId;
use wasmtime::{component::Component, Engine};

use crate::api::HostApi;
use crate::gate::{Allowed, Gated, RightGate};
use crate::guest::{dispatch, Call, CallError, Guest, Reply};
use crate::limits::*;
use crate::wasm::{self, Budget, Clock, LoadError, WasmGuest};

/// What it takes to load a WebAssembly plugin.
pub struct WasmPlugin {
    pub bytes: Vec<u8>,
    /// The interfaces its rights open (see [`Allowed::from_rights`]).
    pub allowed: Allowed,
    pub api: Arc<dyn HostApi>,
    pub gate: Arc<dyn RightGate>,
    pub budget: Budget,
}

/// What it takes to load a Lua plugin.
pub struct LuaPlugin {
    /// The source files of the package (`main.lua` and what it requires).
    pub files: crate::lua::Files,
    pub allowed: Allowed,
    pub api: Arc<dyn HostApi>,
    pub gate: Arc<dyn RightGate>,
    pub budget: Budget,
}

type Reply_<T> = SyncSender<T>;
type Make = Box<dyn FnOnce(&Engine) -> Result<Box<dyn Guest>, LoadError> + Send>;

enum Job {
    Load {
        id: PluginId,
        make: Make,
        reply: Reply_<Result<(), LoadError>>,
    },
    Unload(PluginId),
    Call {
        id: PluginId,
        call: Box<Call>,
        reply: Reply_<(Result<Reply, CallError>, Duration)>,
        /// `WAITING`, then `RUNNING` (the worker took it) or `GIVEN_UP` (the caller stopped
        /// waiting first; the worker skips it).
        state: Arc<AtomicU8>,
    },
    #[cfg(test)]
    Panic,
}

const WAITING: u8 = 0;
const RUNNING: u8 = 1;
const GIVEN_UP: u8 = 2;

/// A handle to the worker thread; cheap to clone. The thread ends when the last handle is dropped
/// (after the call it runs, which its time limit ends).
#[derive(Clone, Debug)]
pub struct Runtime {
    jobs: SyncSender<Job>,
    ticks: u64,
    engine: Engine,
    /// A component is being compiled (on its helper thread); one at a time.
    compiling: Arc<AtomicBool>,
}

impl Runtime {
    /// Starts the worker thread (the engine and its clock are made there).
    pub fn start() -> io::Result<Runtime> {
        Self::spawn(QUEUE, CALL_TICKS)
    }

    /// A runtime with another queue length and wait for a running call (in ticks).
    pub fn spawn(queue: usize, ticks: u64) -> io::Result<Runtime> {
        let (jobs, rx) = mpsc::sync_channel(queue);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("patina-plugins".into())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                let setup = wasm::engine()
                    .map_err(|e| io::Error::other(e.to_string()))
                    .and_then(|engine| Clock::start(&engine).map(|clock| (engine, clock)));
                match setup {
                    Ok((engine, clock)) => {
                        let _ = ready_tx.send(Ok(engine.clone()));
                        worker(&rx, &engine);
                        drop(clock);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })?;
        let engine = ready_rx
            .recv()
            .map_err(|_| io::Error::other("the plugin worker did not start"))??;
        Ok(Runtime {
            jobs,
            ticks,
            engine,
            compiling: Arc::new(AtomicBool::new(false)),
        })
    }

    fn send(&self, job: Job) -> Result<(), CallError> {
        self.jobs.try_send(job).map_err(|e| match e {
            TrySendError::Full(_) => CallError::Busy,
            TrySendError::Disconnected(_) => CallError::Stopped,
        })
    }

    fn wait<T>(rx: &Receiver<T>, timeout: Duration) -> Result<T, CallError> {
        rx.recv_timeout(timeout).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => CallError::Timeout,
            // The job was dropped without an answer: it panicked in the worker.
            mpsc::RecvTimeoutError::Disconnected => CallError::Crashed,
        })
    }

    /// Loads a guest made by `make` on the worker (a Lua script, a test double). Replaces a
    /// plugin of the same id.
    pub fn load_guest(
        &self,
        id: &PluginId,
        make: impl FnOnce(&Engine) -> Result<Box<dyn Guest>, LoadError> + Send + 'static,
        timeout: Duration,
    ) -> Result<(), LoadError> {
        let (reply, rx) = mpsc::sync_channel(1);
        let job = Job::Load {
            id: id.clone(),
            make: Box::new(make),
            reply,
        };
        self.send(job)
            .map_err(|e| LoadError::Invalid(e.to_string()))?;
        Self::wait(&rx, timeout).map_err(|e| LoadError::Invalid(e.to_string()))?
    }

    /// Loads a WebAssembly component; it fails when the component imports an interface its
    /// rights do not open.
    pub fn load_wasm(
        &self,
        id: &PluginId,
        plugin: WasmPlugin,
        timeout: Duration,
    ) -> Result<(), LoadError> {
        let WasmPlugin {
            bytes,
            allowed,
            api,
            gate,
            budget,
        } = plugin;
        let gated = Arc::new(Gated::new(id.clone(), api, gate));
        let for_check = allowed.clone();
        let component = self.compile_bounded(COMPILE_LIMIT, move |engine| {
            wasm::check_component(engine, &bytes, &for_check)
        })?;
        self.load_guest(
            id,
            move |engine| {
                WasmGuest::load_compiled(engine, &component, &allowed, gated, budget)
                    .map(|g| Box::new(g) as Box<dyn Guest>)
            },
            timeout,
        )
    }

    /// Runs `compile` on a thread of its own and waits `limit` for it. Compiling cannot be
    /// interrupted, so a compile that runs past the limit is left to end by itself, but it never
    /// holds the worker, and no second one starts until it has ended.
    pub(crate) fn compile_bounded(
        &self,
        limit: Duration,
        compile: impl FnOnce(&Engine) -> Result<Component, LoadError> + Send + 'static,
    ) -> Result<Component, LoadError> {
        if self.compiling.swap(true, Ordering::SeqCst) {
            return Err(LoadError::CompileBusy);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let (engine, flag) = (self.engine.clone(), self.compiling.clone());
        let started = std::thread::Builder::new()
            .name("patina-compile".into())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                let r = catch_unwind(AssertUnwindSafe(|| compile(&engine)))
                    .unwrap_or_else(|_| Err(LoadError::Invalid("compiling crashed".to_owned())));
                flag.store(false, Ordering::SeqCst);
                let _ = tx.send(r);
            });
        if let Err(e) = started {
            self.compiling.store(false, Ordering::SeqCst);
            return Err(LoadError::Invalid(e.to_string()));
        }
        match rx.recv_timeout(limit) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(LoadError::CompileTooLong),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(LoadError::Invalid("compiling crashed".to_owned()))
            }
        }
    }

    /// Loads a Lua plugin; it fails when a file is not valid Lua source text.
    pub fn load_lua(
        &self,
        id: &PluginId,
        plugin: LuaPlugin,
        timeout: Duration,
    ) -> Result<(), LoadError> {
        let LuaPlugin {
            files,
            allowed,
            api,
            gate,
            budget,
        } = plugin;
        let gated = Arc::new(Gated::new(id.clone(), api, gate));
        self.load_guest(
            id,
            move |_| {
                crate::lua::LuaGuest::load(files, allowed, gated, budget)
                    .map(|g| Box::new(g) as Box<dyn Guest>)
            },
            timeout,
        )
    }

    /// Forgets the plugin; never waits and never fails (a full queue: the worker is busy and
    /// the plugin is dropped with the runtime at the latest).
    pub fn unload(&self, id: &PluginId) {
        let _ = self.jobs.try_send(Job::Unload(id.clone()));
    }

    /// Waits at most `timeout` for the call to start and answer. A call that is still queued then
    /// is given up and never runs (`Queued`). One that runs already is waited for until its own
    /// time limit ends it.
    pub fn call(&self, id: &PluginId, call: Call, timeout: Duration) -> Result<Reply, CallError> {
        self.call_timed(id, call, timeout).0
    }

    /// [`call`](Self::call), and how long the plugin itself ran (zero when it never did): the
    /// time in the queue is not the plugin's, so the app can tell a plugin that holds the worker
    /// from one that waits behind it.
    pub fn call_timed(
        &self,
        id: &PluginId,
        call: Call,
        timeout: Duration,
    ) -> (Result<Reply, CallError>, Duration) {
        let none = Duration::ZERO;
        let (reply, rx) = mpsc::sync_channel(1);
        let state = Arc::new(AtomicU8::new(WAITING));
        if let Err(e) = self.send(Job::Call {
            id: id.clone(),
            call: Box::new(call),
            reply,
            state: state.clone(),
        }) {
            return (Err(e), none);
        }
        match Self::wait(&rx, timeout) {
            Err(CallError::Timeout) => {}
            Ok(answer) => return answer,
            Err(e) => return (Err(e), none),
        }
        if state
            .compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return (Err(CallError::Queued), none);
        }
        // Running: its deadline ends it within its limit (plus a little for the rest).
        match Self::wait(
            &rx,
            TICK * u32::try_from(self.ticks + 10).unwrap_or(u32::MAX),
        ) {
            Ok(answer) => answer,
            Err(e) => (Err(e), none),
        }
    }

    #[cfg(test)]
    pub(crate) fn panic_job(&self) {
        let _ = self.send(Job::Panic);
    }
}

fn worker(rx: &Receiver<Job>, engine: &Engine) {
    let mut guests: HashMap<PluginId, Box<dyn Guest>> = HashMap::new();
    while let Ok(job) = rx.recv() {
        // A panic inside a job (a bug of the host or a Lua binding) drops its reply sender, the
        // caller sees `Crashed`; the worker and the other plugins go on.
        let _ = catch_unwind(AssertUnwindSafe(|| match job {
            Job::Load { id, make, reply } => {
                let r = make(engine).map(|g| {
                    guests.insert(id, g);
                });
                let _ = reply.send(r);
            }
            Job::Unload(id) => {
                guests.remove(&id);
            }
            Job::Call {
                id,
                call,
                reply,
                state,
            } => {
                if state
                    .compare_exchange(WAITING, RUNNING, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return;
                }
                let started = std::time::Instant::now();
                let r = match guests.get_mut(&id) {
                    None => Err(CallError::NoPlugin),
                    Some(g) => dispatch(g.as_mut(), &call),
                };
                let _ = reply.send((r, started.elapsed()));
            }
            #[cfg(test)]
            Job::Panic => panic!("test: a job that panics"),
        }));
    }
}
