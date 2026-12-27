// SPDX-License-Identifier: GPL-3.0-or-later
//! The plugin sandbox: WebAssembly modules run by Wasmtime on one worker thread.
//!
//! A plugin gets nothing from the host: a module with any import is refused (no WASI, no host
//! functions), so all it can do is compute an answer from the request it is handed. Each call runs
//! in a fresh instance with a fuel budget and a memory limit, and the instance is dropped
//! afterwards, so nothing builds up between calls and a broken call cannot affect the next one.
//! Fuel counts instructions, not their cost (one `memory.fill` of many MiB is one instruction), so
//! each call also has a time limit: a clock thread advances the engine's epoch while the runtime
//! exists, and a call that runs past its deadline traps. A trap is an error, never a crash; the
//! worker survives panics of a job. The UI never waits for the worker: callers block on their own
//! threads with a timeout, and a call that is still waiting in the queue when its caller gives up
//! never runs.
//!
//! The call ABI (see examples/plugins/README.md): the host calls `patina_alloc(len) -> ptr`, writes
//! the request (JSON) there and calls `patina_call(ptr, len) -> i64`; the answer is at
//! `result >> 32` with the length `result & 0xffff_ffff` in the module's exported `memory`.
//!
//! Not part of the fuzz crate (only this file and `plugin_app.rs` name wasmtime).

use std::collections::HashMap;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::Duration;

use wasmtime::{
    Config, Engine, ExternType, InstancePre, Linker, Module, Store, StoreLimits,
    StoreLimitsBuilder, Trap, ValType,
};

use crate::i18n::{fill, tr};
use crate::plugin::{CallError, Caller};

/// The computing budget of one call (a few seconds of plugin code: the time limit below ends a
/// call first; enough to build an answer of `MAX_OUTPUT`).
pub const FUEL_PER_CALL: u64 = 2_000_000_000;
/// How often the clock that ends long calls ticks.
const TICK: Duration = Duration::from_millis(100);
/// How long one call may run, in ticks of [`TICK`] (two seconds; below the callers' timeouts).
pub const CALL_TICKS: u64 = 20;
/// The most linear memory one call may use with a request of at most `api::MAX_INPUT` (room for
/// an answer of [`MAX_OUTPUT`] and what it is built from; see [`Budget`] for larger requests).
pub const MEMORY_LIMIT: usize = 128 << 20;
/// The most linear memory any call may use, however large its request.
pub const MEMORY_CAP: usize = 1 << 30;
/// The largest answer that is read (that of an API 3 plugin; `api::parse_output` holds a plugin
/// of API 1 or 2 to its smaller limit).
pub const MAX_OUTPUT: usize = crate::plugin::api::MAX_OUTPUT_V3;
/// The largest request that is sent (`api::MAX_INPUT_V3`: the `fetched` request of an API 3
/// exchange with two answers at the largest limit; API 1 and 2 requests stay within
/// `api::MAX_INPUT`, as Patina builds them).
pub const MAX_INPUT: usize = crate::plugin::api::MAX_INPUT_V3;
/// Calls that may wait for the worker; more are refused as busy.
const QUEUE: usize = 64;
/// Wasm stack per call; the worker thread has far more.
const WASM_STACK: usize = 512 << 10;
const THREAD_STACK: usize = 8 << 20;

/// What one call may use. A request of at most `api::MAX_INPUT` (every API 1 and 2 request)
/// gets the fixed limits; each byte beyond it adds memory, fuel and time, so a plugin can read
/// and parse an API 3 answer of many MiB (memory up to [`MEMORY_CAP`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Budget {
    memory: usize,
    fuel: u64,
    ticks: u64,
}

/// Memory per byte of request beyond `api::MAX_INPUT`: the request itself, the plugin's parsed
/// copy of it and room to work.
const MEMORY_PER_BYTE: usize = 6;
/// Fuel per byte beyond it: parsing JSON costs tens of instructions a byte.
const FUEL_PER_BYTE: u64 = 64;
/// One more tick of time per this many bytes beyond it.
const BYTES_PER_TICK: usize = 512 << 10;

impl Budget {
    fn of(input: usize, fuel: u64, ticks: u64) -> Budget {
        let extra = input.saturating_sub(crate::plugin::api::MAX_INPUT);
        Budget {
            memory: MEMORY_LIMIT
                .saturating_add(extra.saturating_mul(MEMORY_PER_BYTE))
                .min(MEMORY_CAP),
            fuel: fuel.saturating_add((extra as u64).saturating_mul(FUEL_PER_BYTE)),
            ticks: ticks.saturating_add(extra.div_ceil(BYTES_PER_TICK) as u64),
        }
    }
}

/// Per-store data: only the limits.
struct State {
    limits: StoreLimits,
}

type Reply<T> = SyncSender<T>;

enum Job {
    Validate {
        wasm: Vec<u8>,
        reply: Reply<Result<(), String>>,
    },
    Load {
        name: String,
        wasm: Vec<u8>,
        reply: Reply<Result<(), String>>,
    },
    Unload {
        name: String,
    },
    Call {
        name: String,
        input: Vec<u8>,
        reply: Reply<Result<Vec<u8>, CallError>>,
        /// `WAITING`, then `RUNNING` (the worker took it) or `GIVEN_UP` (the caller stopped
        /// waiting first; the worker skips it).
        state: Arc<AtomicU8>,
    },
    /// Tests: a job that panics inside the worker.
    #[cfg(test)]
    Panic,
}

/// Where a queued call stands (`Job::Call::state`).
const WAITING: u8 = 0;
const RUNNING: u8 = 1;
const GIVEN_UP: u8 = 2;

/// A handle to the worker thread; cheap to clone. The thread ends when the last handle is dropped
/// (after the call it runs, which its time limit ends).
#[derive(Clone, Debug)]
pub struct Runtime {
    jobs: SyncSender<Job>,
    /// How long one call may run, in ticks (without the extra time of a large request).
    ticks: u64,
    /// Tests: gone once the worker thread has ended.
    #[cfg(test)]
    alive: std::sync::Weak<()>,
}

impl Runtime {
    /// Starts the worker thread (the engine and its clock are made there).
    pub fn start() -> io::Result<Runtime> {
        Self::spawn(FUEL_PER_CALL, QUEUE, CALL_TICKS)
    }

    /// Tests: a runtime with another fuel budget, queue length and time limit (in ticks).
    #[cfg(test)]
    pub fn with_limits(fuel: u64, queue: usize, ticks: u64) -> io::Result<Runtime> {
        Self::spawn(fuel, queue, ticks)
    }

    fn spawn(fuel: u64, queue: usize, ticks: u64) -> io::Result<Runtime> {
        let (jobs, rx) = mpsc::sync_channel(queue);
        let alive = Arc::new(());
        #[cfg(test)]
        let watched = Arc::downgrade(&alive);
        std::thread::Builder::new()
            .name("patina-plugins".into())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                let _alive = alive;
                worker(rx, fuel, ticks);
            })?;
        Ok(Runtime {
            jobs,
            ticks,
            #[cfg(test)]
            alive: watched,
        })
    }

    /// Queues a job without waiting; a full queue is `Busy`, a gone worker `Stopped`.
    fn send(&self, job: Job) -> Result<(), CallError> {
        self.jobs.try_send(job).map_err(|err| match err {
            TrySendError::Full(_) => CallError::Busy,
            TrySendError::Disconnected(_) => CallError::Stopped,
        })
    }

    fn wait<T>(rx: &Receiver<T>, timeout: Duration) -> Result<T, CallError> {
        rx.recv_timeout(timeout).map_err(|err| match err {
            mpsc::RecvTimeoutError::Timeout => CallError::Timeout,
            // The job was dropped without an answer: it panicked in the worker.
            mpsc::RecvTimeoutError::Disconnected => CallError::Crashed,
        })
    }

    /// Compiles and checks a module without keeping it (the install review).
    pub fn validate(&self, wasm: Vec<u8>, timeout: Duration) -> Result<(), String> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send(Job::Validate { wasm, reply })
            .map_err(|err| err.message())?;
        Self::wait(&rx, timeout).map_err(|err| err.message())?
    }

    /// Compiles, checks and keeps the module of plugin `name` (replacing an older one).
    pub fn load(&self, name: &str, wasm: Vec<u8>, timeout: Duration) -> Result<(), String> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send(Job::Load {
            name: name.to_owned(),
            wasm,
            reply,
        })
        .map_err(|err| err.message())?;
        Self::wait(&rx, timeout).map_err(|err| err.message())?
    }

    /// Forgets the module of plugin `name`.
    pub fn unload(&self, name: &str) {
        let _ = self.send(Job::Unload {
            name: name.to_owned(),
        });
    }

    #[cfg(test)]
    fn panic_job(&self) {
        let _ = self.send(Job::Panic);
    }
}

impl Caller for Runtime {
    /// Waits at most `timeout` for the call to start and answer. A call that is still queued
    /// then (behind other plugins' calls) is given up and never runs: `Queued`, not the plugin's
    /// fault. One that runs already is waited for until its own time limit ends it, so its
    /// answer, or the plugin's failure, is what counts.
    fn call(&self, plugin: &str, input: Vec<u8>, timeout: Duration) -> Result<Vec<u8>, CallError> {
        // `api::request_fitted` keeps requests within the limit; Patina built this one.
        if input.len() > MAX_INPUT {
            return Err(CallError::TooLarge);
        }
        let limit = Budget::of(input.len(), 0, self.ticks).ticks;
        let (reply, rx) = mpsc::sync_channel(1);
        let state = Arc::new(AtomicU8::new(WAITING));
        self.send(Job::Call {
            name: plugin.to_owned(),
            input,
            reply,
            state: state.clone(),
        })?;
        match Self::wait(&rx, timeout) {
            Err(CallError::Timeout) => {}
            answer => return answer?,
        }
        if state
            .compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return Err(CallError::Queued);
        }
        // Running: its deadline ends it within its limit (plus a little for the rest).
        Self::wait(&rx, TICK * u32::try_from(limit + 10).unwrap_or(u32::MAX))?
    }
}

/// The engine: fuel and epoch deadlines on, small memory reservations, a small wasm stack.
fn engine() -> wasmtime::Result<Engine> {
    let mut config = Config::new();
    config
        .consume_fuel(true)
        .epoch_interruption(true)
        .max_wasm_stack(WASM_STACK)
        .memory_reservation(MEMORY_LIMIT as u64)
        .memory_guard_size(64 << 10)
        // A memory that outgrows its reservation (only with a large API 3 request) moves once
        // into room for the largest one, not again for every step it grows.
        .memory_reservation_for_growth(MEMORY_CAP as u64)
        .debug_info(false);
    Engine::new(&config)
}

/// The rules for a plugin module: no imports at all; exports `memory`, `patina_alloc(i32) -> i32`
/// and `patina_call(i32, i32) -> i64`.
fn check_module(module: &Module) -> Result<(), String> {
    if module.imports().len() > 0 {
        return Err(
            tr("The plugin imports functions from the host, which plugins may not.").to_owned(),
        );
    }
    let func = |name: &str, params: &[fn(&ValType) -> bool], results: &[fn(&ValType) -> bool]| {
        let ok = match module.get_export(name) {
            Some(ExternType::Func(ty)) => {
                ty.params().len() == params.len()
                    && ty.params().zip(params).all(|(ty, ok)| ok(&ty))
                    && ty.results().len() == results.len()
                    && ty.results().zip(results).all(|(ty, ok)| ok(&ty))
            }
            _ => false,
        };
        if ok {
            Ok(())
        } else {
            Err(fill(
                tr("The plugin has no function “{name}” of the right kind."),
                &[("name", name)],
            ))
        }
    };
    let is_i32 = |ty: &ValType| matches!(ty, ValType::I32);
    let is_i64 = |ty: &ValType| matches!(ty, ValType::I64);
    func("patina_alloc", &[is_i32], &[is_i32])?;
    func("patina_call", &[is_i32, is_i32], &[is_i64])?;
    match module.get_export("memory") {
        Some(ExternType::Memory(memory)) if !memory.is_64() && !memory.is_shared() => Ok(()),
        _ => Err(tr("The plugin has no memory of the right kind.").to_owned()),
    }
}

fn compile(engine: &Engine, wasm: &[u8]) -> Result<Module, String> {
    let module = Module::new(engine, wasm).map_err(|err| {
        fill(
            tr("The plugin cannot be compiled: {error}"),
            &[("error", &first_line(&err))],
        )
    })?;
    check_module(&module)?;
    Ok(module)
}

fn first_line(err: &wasmtime::Error) -> String {
    crate::plugin::shown(&err.to_string(), 160)
}

fn call_error(err: wasmtime::Error) -> CallError {
    match err.downcast_ref::<Trap>() {
        // The time limit (epoch deadline) ended it: worked too long, like no fuel left.
        Some(Trap::OutOfFuel | Trap::Interrupt) => CallError::OutOfFuel,
        Some(trap) => CallError::Trap(trap.to_string()),
        None => CallError::Trap(first_line(&err)),
    }
}

/// One call in a fresh store and instance, ended by a trap after `ticks` of the clock.
fn run_call(
    engine: &Engine,
    pre: &InstancePre<State>,
    input: &[u8],
    fuel: u64,
    ticks: u64,
) -> Result<Vec<u8>, CallError> {
    let Budget {
        memory: memory_limit,
        fuel,
        ticks,
    } = Budget::of(input.len(), fuel, ticks);
    let limits = StoreLimitsBuilder::new()
        .memory_size(memory_limit)
        .memories(1)
        .tables(4)
        .table_elements(10_000)
        .instances(1)
        .build();
    let mut store = Store::new(engine, State { limits });
    store.limiter(|state| &mut state.limits);
    store.set_fuel(fuel).map_err(call_error)?;
    store.set_epoch_deadline(ticks);
    store.epoch_deadline_trap();
    let instance = pre.instantiate(&mut store).map_err(call_error)?;
    let bad = |what: &'static str| CallError::BadOutput(tr(what).to_owned());
    let memory = instance
        .get_memory(&mut store, "memory")
        .ok_or_else(|| bad("no memory"))?;
    let alloc = instance
        .get_typed_func::<i32, i32>(&mut store, "patina_alloc")
        .map_err(call_error)?;
    let call = instance
        .get_typed_func::<(i32, i32), i64>(&mut store, "patina_call")
        .map_err(call_error)?;
    let len = i32::try_from(input.len()).map_err(|_| bad("the request is too large"))?;
    let ptr = alloc.call(&mut store, len).map_err(call_error)?;
    if ptr == 0 {
        return Err(bad("patina_alloc gave no memory"));
    }
    memory
        .write(&mut store, ptr as u32 as usize, input)
        .map_err(|_| bad("patina_alloc gave memory outside the module"))?;
    let packed = call.call(&mut store, (ptr, len)).map_err(call_error)? as u64;
    let out_ptr = (packed >> 32) as usize;
    let out_len = (packed & 0xffff_ffff) as usize;
    if out_len > MAX_OUTPUT {
        return Err(bad("the answer is too large"));
    }
    let mut out = vec![0; out_len];
    memory
        .read(&store, out_ptr, &mut out)
        .map_err(|_| bad("the answer lies outside the module's memory"))?;
    Ok(out)
}

/// The clock of `engine`'s call deadlines: a thread that advances its epoch every [`TICK`]
/// until the returned sender is dropped (when the worker ends).
fn start_clock(engine: &Engine) -> Result<mpsc::Sender<()>, String> {
    let (stop, stopped) = mpsc::channel::<()>();
    let engine = engine.clone();
    std::thread::Builder::new()
        .name("patina-plugin-clock".into())
        .spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(TICK) {
                engine.increment_epoch();
            }
        })
        .map_err(|err| err.to_string())?;
    Ok(stop)
}

fn worker(rx: Receiver<Job>, fuel: u64, ticks: u64) {
    let setup = engine()
        .map_err(|err| first_line(&err))
        .and_then(|engine| start_clock(&engine).map(|clock| (engine, clock)));
    // `_clock` keeps the clock thread running as long as this worker.
    let (engine, _clock) = match setup {
        Ok(setup) => setup,
        Err(message) => {
            log::error!(target: "patina::plugins", "no plugin runtime: {message}");
            for job in rx {
                match job {
                    Job::Validate { reply, .. } | Job::Load { reply, .. } => {
                        let _ = reply.send(Err(message.clone()));
                    }
                    Job::Call { reply, .. } => {
                        let _ = reply.send(Err(CallError::Stopped));
                    }
                    _ => {}
                }
            }
            return;
        }
    };
    let linker: Linker<State> = Linker::new(&engine);
    let mut plugins: HashMap<String, InstancePre<State>> = HashMap::new();
    for job in rx {
        // A panic drops the job's reply sender: the caller sees `Crashed`, the worker goes on.
        let result = catch_unwind(AssertUnwindSafe(|| match job {
            Job::Validate { wasm, reply } => {
                let _ = reply.send(compile(&engine, &wasm).map(drop));
            }
            Job::Load { name, wasm, reply } => {
                let loaded = compile(&engine, &wasm).and_then(|module| {
                    linker
                        .instantiate_pre(&module)
                        .map_err(|err| first_line(&err))
                });
                let answer = loaded.map(|pre| {
                    plugins.insert(name, pre);
                });
                let _ = reply.send(answer);
            }
            Job::Unload { name } => {
                plugins.remove(&name);
            }
            Job::Call {
                name,
                input,
                reply,
                state,
            } => {
                // Given up while it waited: its caller is gone, it never runs.
                if state
                    .compare_exchange(WAITING, RUNNING, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return;
                }
                let answer = match plugins.get(&name) {
                    Some(pre) => run_call(&engine, pre, &input, fuel, ticks),
                    None => Err(CallError::NotLoaded),
                };
                let _ = reply.send(answer);
            }
            #[cfg(test)]
            Job::Panic => panic!("test panic in the plugin worker"),
        }));
        if result.is_err() {
            log::error!(target: "patina::plugins", "a plugin job panicked; the worker goes on");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::fixtures;

    const T: Duration = Duration::from_secs(60);

    /// A module with the plugin exports around `body` (the body of `patina_call`).
    fn module(extra: &str, body: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
                (memory (export "memory") 4)
                (global $next (mut i32) (i32.const 1024))
                (func (export "patina_alloc") (param $len i32) (result i32)
                    (local $p i32)
                    (local.set $p (global.get $next))
                    (global.set $next (i32.add (global.get $next) (local.get $len)))
                    (local.get $p))
                {extra}
                (func (export "patina_call") (param $ptr i32) (param $len i32) (result i64)
                    {body}))"#
        ))
        .unwrap()
    }

    fn loaded(wasm: Vec<u8>) -> Runtime {
        let runtime = Runtime::start().unwrap();
        runtime.load("p", wasm, T).unwrap();
        runtime
    }

    #[test]
    fn a_fixed_answer_and_an_echo() {
        let runtime = loaded(fixtures::answer_wasm(r#"{"hosts":[]}"#));
        assert_eq!(
            runtime.call("p", b"{}".to_vec(), T).unwrap(),
            br#"{"hosts":[]}"#
        );
        runtime.load("echo", fixtures::echo_wasm(), T).unwrap();
        // The largest request of API 1 and 2 (the module has 512 KiB of memory).
        let input = vec![b'x'; crate::plugin::api::MAX_INPUT];
        assert_eq!(runtime.call("echo", input.clone(), T).unwrap(), input);
        // Zeroed and never touched: refused before it is sent.
        assert!(matches!(
            runtime.call("echo", vec![0; MAX_INPUT + 1], T),
            Err(CallError::TooLarge)
        ));
        assert_eq!(
            runtime.call("missing", Vec::new(), T),
            Err(CallError::NotLoaded)
        );
        runtime.unload("echo");
        assert_eq!(
            runtime.call("echo", Vec::new(), T),
            Err(CallError::NotLoaded)
        );
    }

    #[test]
    fn a_large_api_3_request_gets_the_memory_to_parse_it() {
        let _large = fixtures::LARGE_MEMORY
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let runtime = Runtime::start().unwrap();
        runtime.load("p", fixtures::growing_wasm(4), T).unwrap();
        // A 16 MiB answer in a `fetched` request, with room for its JSON around it: with twelve
        // times its size to parse it (some 210 MiB) it needs more than the base budget.
        runtime.load("parser", fixtures::growing_wasm(12), T).unwrap();
        let mut input = vec![b'x'; (16 << 20) + (64 << 10)];
        *input.last_mut().unwrap() = b'!';
        assert_eq!(runtime.call("parser", input, T).unwrap(), b"!");
        // API 1 and 2 requests keep the base memory: four times 256 KiB fits, 128 MiB not.
        assert_eq!(
            runtime.call("p", vec![b'y'; crate::plugin::api::MAX_INPUT], T),
            Ok(b"y".to_vec())
        );
        runtime.load("big", fixtures::growing_wasm(512), T).unwrap();
        assert!(matches!(
            runtime.call("big", vec![b'z'; crate::plugin::api::MAX_INPUT], T),
            Err(CallError::Trap(_))
        ));
    }

    #[test]
    fn the_budget_grows_with_the_request_beyond_api_2s_largest() {
        let small = Budget::of(crate::plugin::api::MAX_INPUT, FUEL_PER_CALL, CALL_TICKS);
        assert_eq!(
            small,
            Budget {
                memory: MEMORY_LIMIT,
                fuel: FUEL_PER_CALL,
                ticks: CALL_TICKS
            },
            "API 1 and 2: unchanged"
        );
        let large = Budget::of(
            crate::plugin::api::MAX_INPUT + (16 << 20),
            FUEL_PER_CALL,
            CALL_TICKS,
        );
        assert_eq!(large.memory, MEMORY_LIMIT + 6 * (16 << 20));
        assert_eq!(large.fuel, FUEL_PER_CALL + 64 * (16 << 20));
        assert_eq!(large.ticks, CALL_TICKS + 32);
        assert_eq!(
            Budget::of(MAX_INPUT, FUEL_PER_CALL, CALL_TICKS).memory,
            MEMORY_CAP
        );
    }

    #[test]
    fn a_trap_is_an_error_and_the_next_call_works() {
        let runtime = loaded(module("", "unreachable"));
        assert!(matches!(
            runtime.call("p", Vec::new(), T),
            Err(CallError::Trap(_))
        ));
        runtime.load("ok", fixtures::answer_wasm("{}"), T).unwrap();
        assert_eq!(runtime.call("ok", Vec::new(), T).unwrap(), b"{}");
    }

    #[test]
    fn an_endless_loop_runs_out_of_fuel() {
        let runtime = Runtime::with_limits(5_000_000, 4, CALL_TICKS).unwrap();
        runtime
            .load("p", module("", "(loop $l (br $l)) (i64.const 0)"), T)
            .unwrap();
        assert_eq!(runtime.call("p", Vec::new(), T), Err(CallError::OutOfFuel));
        assert!(CallError::OutOfFuel.is_plugin_failure());
    }

    #[test]
    fn deep_recursion_is_a_trap_not_a_crash() {
        let runtime = loaded(module(
            "(func $deep (param i32) (result i32) (call $deep (i32.add (local.get 0) (i32.const 1))))",
            "(drop (call $deep (i32.const 0))) (i64.const 0)",
        ));
        assert!(matches!(
            runtime.call("p", Vec::new(), T),
            Err(CallError::Trap(_))
        ));
    }

    #[test]
    fn memory_cannot_grow_past_the_limit() {
        // The module has 4 pages and asks for more than the limit: memory.grow gives -1.
        let pages = MEMORY_LIMIT / 65536;
        let runtime = loaded(module(
            "",
            &format!("(if (i32.eq (memory.grow (i32.const {pages})) (i32.const -1)) (then unreachable)) (i64.const 0)"),
        ));
        assert!(matches!(
            runtime.call("p", Vec::new(), T),
            Err(CallError::Trap(_))
        ));
        // Growing within the limit works.
        runtime
            .load(
                "small",
                module("", "(drop (memory.grow (i32.const 100))) (i64.const 0)"),
                T,
            )
            .unwrap();
        assert_eq!(runtime.call("small", Vec::new(), T).unwrap(), b"");
        // A module that starts with more memory than the limit cannot even be instantiated.
        let big = wat::parse_str(format!(
            r#"(module (memory (export "memory") {})
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 8))
                (func (export "patina_call") (param i32 i32) (result i64) (i64.const 0)))"#,
            pages + 1
        ))
        .unwrap();
        runtime.load("big", big, T).unwrap();
        assert!(matches!(
            runtime.call("big", Vec::new(), T),
            Err(CallError::Trap(_))
        ));
    }

    #[test]
    fn answers_outside_the_memory_or_too_large_are_refused() {
        let runtime = loaded(module("", "(i64.const 0x0003fff000001000)"));
        assert!(matches!(
            runtime.call("p", Vec::new(), T),
            Err(CallError::BadOutput(_))
        ));
        runtime
            .load("large", module("", "(i64.const 0x0000000001000001)"), T)
            .unwrap();
        assert!(matches!(
            runtime.call("large", Vec::new(), T),
            Err(CallError::BadOutput(_))
        ));
        let zero = wat::parse_str(
            r#"(module (memory (export "memory") 1)
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "patina_call") (param i32 i32) (result i64) (i64.const 0)))"#,
        )
        .unwrap();
        runtime.load("zero", zero, T).unwrap();
        assert!(matches!(
            runtime.call("zero", b"x".to_vec(), T),
            Err(CallError::BadOutput(_))
        ));
        let outside = wat::parse_str(
            r#"(module (memory (export "memory") 1)
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 65530))
                (func (export "patina_call") (param i32 i32) (result i64) (i64.const 0)))"#,
        )
        .unwrap();
        runtime.load("outside", outside, T).unwrap();
        assert!(matches!(
            runtime.call("outside", vec![0; 64], T),
            Err(CallError::BadOutput(_))
        ));
    }

    #[test]
    fn an_answer_of_the_largest_size_is_read() {
        let pages = MAX_OUTPUT / 65536 + 1;
        let wasm = wat::parse_str(format!(
            r#"(module (memory (export "memory") {pages})
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 8))
                (func (export "patina_call") (param i32 i32) (result i64)
                    (memory.fill (i32.const 0) (i32.const 120) (i32.const {MAX_OUTPUT}))
                    (i64.const {MAX_OUTPUT})))"#
        ))
        .unwrap();
        let runtime = loaded(wasm);
        let answer = runtime.call("p", Vec::new(), T).unwrap();
        assert_eq!(answer.len(), MAX_OUTPUT);
        assert!(answer.iter().all(|&b| b == b'x'));
    }

    /// Rust's wasm32-unknown-unknown target turns these on by default (bulk memory, sign
    /// extension, saturating float conversion, multi-value, mutable globals, reference types
    /// with two function tables): plugins built with it must load without extra flags.
    #[test]
    fn modules_with_the_features_rust_emits_load_and_run() {
        let runtime = Runtime::start().unwrap();
        let wasm = wat::parse_str(
            r#"(module
                (type $pair (func (result i32 i32)))
                (memory (export "memory") 2)
                (global $next (mut i32) (i32.const 1024))
                (table $a 1 funcref)
                (table $b 1 funcref)
                (elem (table $a) (i32.const 0) func $two)
                (elem declare func $two)
                (data $answer "{\"actions\":[]}")
                (func $two (type $pair) (i32.const 14) (i32.const -1))
                (func (export "patina_alloc") (param $len i32) (result i32)
                    (local $p i32)
                    (local.set $p (global.get $next))
                    (global.set $next (i32.add (global.get $next) (local.get $len)))
                    (local.get $p))
                (func (export "patina_call") (param $ptr i32) (param $len i32) (result i64)
                    (local $n i32)
                    (table.set $b (i32.const 0) (ref.func $two))
                    (drop (i32.trunc_sat_f32_s (f32.const 1e20)))
                    (drop (i32.extend8_s (i32.const 255)))
                    (call_indirect $b (type $pair) (i32.const 0))
                    (drop)
                    (local.set $n)
                    (memory.init $answer (i32.const 4096) (i32.const 0) (local.get $n))
                    (memory.copy (i32.const 8192) (i32.const 4096) (local.get $n))
                    (memory.fill (i32.const 4096) (i32.const 0) (local.get $n))
                    (i64.or (i64.shl (i64.const 8192) (i64.const 32))
                        (i64.extend_i32_u (local.get $n)))))"#,
        )
        .unwrap();
        runtime.load("rusty", wasm, T).unwrap();
        assert_eq!(
            runtime.call("rusty", b"{}".to_vec(), T).unwrap(),
            br#"{"actions":[]}"#
        );
    }

    #[test]
    fn modules_that_break_the_rules_are_refused() {
        let runtime = Runtime::start().unwrap();
        let import = wat::parse_str(
            r#"(module (import "env" "f" (func))
                (memory (export "memory") 1)
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 8))
                (func (export "patina_call") (param i32 i32) (result i64) (i64.const 0)))"#,
        )
        .unwrap();
        let err = runtime.validate(import.clone(), T).unwrap_err();
        assert!(err.contains("import"), "{err}");
        assert!(runtime.load("p", import, T).is_err());
        let no_call = wat::parse_str(
            r#"(module (memory (export "memory") 1)
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 8)))"#,
        )
        .unwrap();
        assert!(runtime
            .validate(no_call, T)
            .unwrap_err()
            .contains("patina_call"));
        let wrong_type = wat::parse_str(
            r#"(module (memory (export "memory") 1)
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 8))
                (func (export "patina_call") (param i32 i32) (result i32) (i32.const 0)))"#,
        )
        .unwrap();
        assert!(runtime.validate(wrong_type, T).is_err());
        let no_memory = wat::parse_str(
            r#"(module
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 8))
                (func (export "patina_call") (param i32 i32) (result i64) (i64.const 0)))"#,
        )
        .unwrap();
        assert!(runtime
            .validate(no_memory, T)
            .unwrap_err()
            .contains("memory"));
        assert!(runtime
            .validate(b"\0asm\x01\0\0\0garbage".to_vec(), T)
            .is_err());
        assert!(runtime.validate(fixtures::echo_wasm(), T).is_ok());
    }

    #[test]
    fn a_panicking_job_does_not_stop_the_worker() {
        let runtime = loaded(fixtures::answer_wasm("{}"));
        runtime.panic_job();
        assert_eq!(runtime.call("p", Vec::new(), T).unwrap(), b"{}");
    }

    /// A call of `name` for `send` (queued by hand), and its state.
    fn job(name: &str) -> (Job, Arc<AtomicU8>) {
        let (reply, _rx) = mpsc::sync_channel(1);
        let state = Arc::new(AtomicU8::new(WAITING));
        let job = Job::Call {
            name: name.into(),
            input: Vec::new(),
            reply,
            state: state.clone(),
        };
        (job, state)
    }

    #[test]
    fn a_full_queue_is_busy_and_a_gone_worker_is_stopped() {
        let runtime = Runtime::with_limits(FUEL_PER_CALL, 1, CALL_TICKS).unwrap();
        runtime
            .load("slow", module("", "(loop $l (br $l)) (i64.const 0)"), T)
            .unwrap();
        // The worker is busy with the first call (for a while), the second waits in the queue, the
        // third finds the queue full.
        let worker = runtime.clone();
        let first = std::thread::spawn(move || worker.call("slow", Vec::new(), T));
        let mut busy = false;
        let mut queued = Vec::new();
        for _ in 0..200 {
            let (job, state) = job("slow");
            if runtime.send(job) == Err(CallError::Busy) {
                busy = true;
                break;
            }
            queued.push(state);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(busy);
        // Nobody waits for the ones queued by hand: given up, they never run.
        for state in queued {
            let _ = state.compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst);
        }
        // Runs out of fuel, or (on a loaded machine) found the queue taken by a job above first.
        let first = first.join().unwrap();
        assert!(
            matches!(first, Err(CallError::OutOfFuel | CallError::Busy)),
            "{first:?}"
        );
        // A runtime whose worker is gone.
        let (jobs, rx) = mpsc::sync_channel(1);
        drop(rx);
        let gone = Runtime {
            jobs,
            ticks: 1,
            alive: std::sync::Weak::new(),
        };
        assert_eq!(gone.call("p", Vec::new(), T), Err(CallError::Stopped));
        assert!(gone.load("p", fixtures::echo_wasm(), T).is_err());
    }

    /// Clears 31 MiB per loop: a few instructions each, so fuel lasts for days of it.
    fn memset_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (memory (export "memory") 496)
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 1024))
                (func (export "patina_call") (param i32 i32) (result i64)
                    (loop $l
                        (memory.fill (i32.const 0) (i32.const 0) (i32.const 0x1f00000))
                        (br $l))
                    (i64.const 0)))"#,
        )
        .unwrap()
    }

    #[test]
    fn a_call_ends_at_its_time_limit_even_with_fuel_left() {
        let runtime = loaded(memset_wasm());
        runtime.load("ok", fixtures::answer_wasm("{}"), T).unwrap();
        let started = std::time::Instant::now();
        assert_eq!(
            runtime.call("p", Vec::new(), Duration::from_secs(10)),
            Err(CallError::OutOfFuel)
        );
        let took = started.elapsed();
        assert!(took < Duration::from_secs(6), "{took:?}");
        assert!(took >= Duration::from_millis(1500), "{took:?}");
        // The worker is free again at once.
        let started = std::time::Instant::now();
        assert_eq!(runtime.call("ok", Vec::new(), T).unwrap(), b"{}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_call_queued_behind_another_plugin_is_given_up_and_not_the_plugins_fault() {
        let runtime = loaded(memset_wasm());
        runtime.load("ok", fixtures::answer_wasm("{}"), T).unwrap();
        let worker = runtime.clone();
        let slow = std::thread::spawn(move || worker.call("p", Vec::new(), T));
        // Wait until the slow call runs.
        std::thread::sleep(Duration::from_millis(300));
        let waited = runtime.call("ok", Vec::new(), Duration::from_millis(100));
        assert_eq!(waited, Err(CallError::Queued));
        assert!(!CallError::Queued.is_plugin_failure());
        // The slow one ran into its own limit; the one given up never ran (nothing is in the way).
        assert_eq!(slow.join().unwrap(), Err(CallError::OutOfFuel));
        assert_eq!(runtime.call("ok", Vec::new(), T).unwrap(), b"{}");
    }

    #[test]
    fn a_dropped_runtime_leaves_no_busy_worker_behind() {
        let runtime = loaded(memset_wasm());
        let alive = runtime.alive.clone();
        // One call runs, a few wait; then every handle goes (as on a reload of the plugins).
        let worker = runtime.clone();
        let running = std::thread::spawn(move || worker.call("p", Vec::new(), T));
        std::thread::sleep(Duration::from_millis(200));
        let waiting: Vec<_> = (0..3)
            .map(|_| {
                let worker = runtime.clone();
                std::thread::spawn(move || worker.call("p", Vec::new(), Duration::from_millis(50)))
            })
            .collect();
        for waiter in waiting {
            assert_eq!(waiter.join().unwrap(), Err(CallError::Queued));
        }
        drop(runtime);
        assert_eq!(running.join().unwrap(), Err(CallError::OutOfFuel));
        // The worker ends after the call it ran; the given-up ones do not run.
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while alive.upgrade().is_some() {
            assert!(std::time::Instant::now() < until, "the worker still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Resident memory in pages, from /proc/self/statm.
    fn resident_pages() -> u64 {
        let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
        statm.split_whitespace().nth(1).unwrap().parse().unwrap()
    }

    #[test]
    fn many_calls_do_not_grow_memory() {
        let _large = fixtures::LARGE_MEMORY
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let runtime = loaded(fixtures::echo_wasm());
        let input = vec![b'y'; 4096];
        for _ in 0..200 {
            runtime.call("p", input.clone(), T).unwrap();
        }
        let before = resident_pages();
        for _ in 0..1000 {
            assert_eq!(runtime.call("p", input.clone(), T).unwrap().len(), 4096);
        }
        let grown = resident_pages().saturating_sub(before) * 4096;
        assert!(grown < 16 << 20, "grew by {grown} bytes");
    }
}
