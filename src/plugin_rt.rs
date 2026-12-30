// SPDX-License-Identifier: GPL-3.0-or-later
//! The plugin sandbox: WebAssembly modules run by Wasmtime on one worker thread.
//!
//! A plugin gets nothing from the host: a module with any import is refused (no WASI, no host
//! functions), so all it can do is compute an answer from the request it is handed. The one
//! exception is plugin API 3: its modules may import the functions of their own key-value store
//! (module `patina`, see [`HOST_FUNCS`] and `plugin/store.rs`), and nothing else. Each call runs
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
    Caller as WasmCaller, Config, Engine, Extern, ExternType, ImportType, InstancePre, Linker,
    Memory, Module, Store, StoreLimits, StoreLimitsBuilder, Trap, ValType,
};

use crate::i18n::{fill, tr};
use crate::plugin::store::{self as kv, StoreError};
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

/// Per-store data: the limits and, for a plugin of API 3, the call's changes of its key-value
/// store (committed when the call ends without a trap).
struct State {
    limits: StoreLimits,
    kv: Option<kv::Txn>,
}

type Reply<T> = SyncSender<T>;

enum Job {
    Validate {
        wasm: Vec<u8>,
        /// The manifest's API: from 3 on, the host functions may be imported.
        api: u32,
        reply: Reply<Result<(), String>>,
    },
    Load {
        name: String,
        wasm: Vec<u8>,
        api: u32,
        /// The plugin's key-value store (API 3; `None`: its functions answer `UNAVAILABLE`).
        kv: Option<Arc<kv::Store>>,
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
    /// Unloads that found the job queue full: never dropped, taken before the next job.
    unloads: mpsc::Sender<String>,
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

    /// Tests that run a real plugin on a loaded machine: the production fuel and queue, a time
    /// limit of a minute (the production limit is checked by its own tests).
    #[cfg(test)]
    pub fn start_for_slow_hosts() -> io::Result<Runtime> {
        Self::spawn(FUEL_PER_CALL, QUEUE, 600)
    }

    fn spawn(fuel: u64, queue: usize, ticks: u64) -> io::Result<Runtime> {
        let (jobs, rx) = mpsc::sync_channel(queue);
        let (unloads, unloaded) = mpsc::channel();
        let alive = Arc::new(());
        #[cfg(test)]
        let watched = Arc::downgrade(&alive);
        std::thread::Builder::new()
            .name("patina-plugins".into())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                let _alive = alive;
                worker(rx, unloaded, fuel, ticks);
            })?;
        Ok(Runtime {
            jobs,
            unloads,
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

    /// Tests: compiles and checks a module of an API 1 or 2 plugin without keeping it.
    #[cfg(test)]
    pub fn validate(&self, wasm: Vec<u8>, timeout: Duration) -> Result<(), String> {
        self.validate_api(wasm, timeout, 2)
    }

    /// Compiles and checks a module of a plugin with manifest API `api` without keeping it
    /// (the install review).
    pub fn validate_api(&self, wasm: Vec<u8>, timeout: Duration, api: u32) -> Result<(), String> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send(Job::Validate { wasm, api, reply })
            .map_err(|err| err.message())?;
        Self::wait(&rx, timeout).map_err(|err| err.message())?
    }

    /// Tests: compiles, checks and keeps the module of the API 1 or 2 plugin `name`.
    #[cfg(test)]
    pub fn load(&self, name: &str, wasm: Vec<u8>, timeout: Duration) -> Result<(), String> {
        self.load_with(name, wasm, timeout, 2, None)
    }

    /// Compiles, checks and keeps the module of plugin `name` with manifest API `api`, and
    /// from API 3 on its key-value store `kv` (replacing an older module).
    pub fn load_with(
        &self,
        name: &str,
        wasm: Vec<u8>,
        timeout: Duration,
        api: u32,
        kv: Option<Arc<kv::Store>>,
    ) -> Result<(), String> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.send(Job::Load {
            name: name.to_owned(),
            wasm,
            api,
            kv,
            reply,
        })
        .map_err(|err| err.message())?;
        Self::wait(&rx, timeout).map_err(|err| err.message())?
    }

    /// Forgets the module of plugin `name`; never lost, never waits (a full queue: the worker
    /// takes it before its next job).
    pub fn unload(&self, name: &str) {
        let job = Job::Unload {
            name: name.to_owned(),
        };
        if let Err(TrySendError::Full(_)) = self.jobs.try_send(job) {
            let _ = self.unloads.send(name.to_owned());
        }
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

/// The engine: fuel and epoch deadlines on, small memory reservations, a small wasm stack, no
/// native unwind info.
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
        // Only for outside unwinders. Registered, it is removed again by the worker when a
        // module goes: at the same time as the process exits, libgcc then aborts it.
        .native_unwind_info(false)
        .debug_info(false);
    Engine::new(&config)
}

/// The host functions a module of plugin API 3 may import from module `patina`: the name, the
/// number of `i32` parameters and whether the result is an `i64` (else an `i32`). See
/// `plugin/store.rs` for what they return; the SDK declares the same.
pub const HOST_FUNCS: [(&str, usize, bool); 5] = [
    // (key ptr, key len) -> the value's `ptr << 32 | len`, or a negative code
    ("store_get", 2, true),
    // (key ptr, key len, value ptr, value len) -> 0 or a negative code
    ("store_set", 4, false),
    // (key ptr, key len) -> 1 (was there), 0 (was not) or a negative code
    ("store_delete", 2, false),
    // (prefix ptr, prefix len) -> a JSON array of the keys as `ptr << 32 | len`, or a code
    ("store_keys", 2, true),
    // () -> 0 or a negative code
    ("store_clear", 0, false),
];

/// Whether `import` is one of [`HOST_FUNCS`] with its exact type.
fn host_import(import: &ImportType<'_>) -> bool {
    let ExternType::Func(ty) = import.ty() else {
        return false;
    };
    import.module() == "patina"
        && HOST_FUNCS.iter().any(|&(name, params, wide)| {
            name == import.name()
                && ty.params().len() == params
                && ty.params().all(|ty| matches!(ty, ValType::I32))
                && ty.results().len() == 1
                && ty.results().all(|ty| match ty {
                    ValType::I64 => wide,
                    ValType::I32 => !wide,
                    _ => false,
                })
        })
}

/// The rules for a plugin module: no imports at all (API 3: only [`HOST_FUNCS`]); exports
/// `memory`, `patina_alloc(i32) -> i32` and `patina_call(i32, i32) -> i64`.
fn check_module(module: &Module, api: u32) -> Result<(), String> {
    if api < 3 && module.imports().len() > 0 {
        return Err(
            tr("The plugin imports functions from the host, which plugins may not.").to_owned(),
        );
    }
    if let Some(import) = module.imports().find(|import| !host_import(import)) {
        return Err(fill(
            tr("The plugin imports “{name}”, which Patina does not offer."),
            &[(
                "name",
                &crate::plugin::shown(&format!("{}.{}", import.module(), import.name()), 80),
            )],
        ));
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

fn compile(engine: &Engine, wasm: &[u8], api: u32) -> Result<Module, String> {
    let module = Module::new(engine, wasm).map_err(|err| {
        fill(
            tr("The plugin cannot be compiled: {error}"),
            &[("error", &first_line(&err))],
        )
    })?;
    check_module(&module, api)?;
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
    (pre, kv): &(InstancePre<State>, Option<Arc<kv::Store>>),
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
    let mut store = Store::new(
        engine,
        State {
            limits,
            kv: kv.clone().map(kv::Txn::new),
        },
    );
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
    if let Some(txn) = store.into_data().kv {
        txn.commit();
    }
    Ok(out)
}

/// The module's memory, for a host function.
fn memory_of(caller: &mut WasmCaller<'_, State>) -> wasmtime::Result<Memory> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| wasmtime::Error::msg(tr("no memory")))
}

/// The `len` bytes at `ptr` of the module's memory (a place outside it ends the call).
fn guest_bytes(
    caller: &mut WasmCaller<'_, State>,
    ptr: i32,
    len: i32,
) -> wasmtime::Result<Vec<u8>> {
    let memory = memory_of(caller)?;
    let start = ptr as u32 as usize;
    memory
        .data(&*caller)
        .get(start..start.saturating_add(len as u32 as usize))
        .map(<[u8]>::to_vec)
        .ok_or_else(|| wasmtime::Error::msg(tr("the plugin passed memory outside the module")))
}

// A written `ptr` lies within the memory, at most `MEMORY_CAP`: below 2^31, so the packed
// result of `to_guest` stays positive and never looks like an error code.
const _: () = assert!(MEMORY_CAP <= i32::MAX as usize);

/// Puts `bytes` into memory from the module's `patina_alloc`: `ptr << 32 | len` (the memory
/// limit keeps it positive), 0 for nothing, `NO_MEMORY` when the module gave none.
fn to_guest(caller: &mut WasmCaller<'_, State>, bytes: &[u8]) -> wasmtime::Result<i64> {
    if bytes.is_empty() {
        return Ok(0);
    }
    let Ok(len) = i32::try_from(bytes.len()) else {
        return Ok(kv::NO_MEMORY.into());
    };
    let alloc = caller
        .get_export("patina_alloc")
        .and_then(Extern::into_func)
        .ok_or_else(|| wasmtime::Error::msg(tr("patina_alloc gave no memory")))?
        .typed::<i32, i32>(&*caller)?;
    let ptr = alloc.call(&mut *caller, len)?;
    if ptr == 0 {
        return Ok(kv::NO_MEMORY.into());
    }
    memory_of(caller)?
        .write(&mut *caller, ptr as u32 as usize, bytes)
        .map_err(|_| wasmtime::Error::msg(tr("patina_alloc gave memory outside the module")))?;
    Ok(((u64::from(ptr as u32) << 32) | bytes.len() as u64) as i64)
}

/// Runs `f` on the call's store changes, or gives the code that says the plugin has no store.
fn with_kv<R>(
    caller: &mut WasmCaller<'_, State>,
    f: impl FnOnce(&mut kv::Txn) -> Result<R, StoreError>,
) -> Result<R, i32> {
    match caller.data_mut().kv.as_mut() {
        Some(txn) => f(txn).map_err(StoreError::code),
        None => Err(kv::UNAVAILABLE),
    }
}

/// The key at `ptr` (`BAD_KEY` without reading it when it is too long).
fn key_at(
    caller: &mut WasmCaller<'_, State>,
    ptr: i32,
    len: i32,
) -> wasmtime::Result<Result<Vec<u8>, i32>> {
    if len as u32 as usize > kv::MAX_KEY {
        return Ok(Err(kv::BAD_KEY));
    }
    guest_bytes(caller, ptr, len).map(Ok)
}

/// Defines [`HOST_FUNCS`] in `linker`: every call works on the store of the plugin it runs for.
fn host_functions(linker: &mut Linker<State>) -> wasmtime::Result<()> {
    type C<'a> = WasmCaller<'a, State>;
    linker.func_wrap(
        "patina",
        "store_get",
        |mut caller: C<'_>, ptr: i32, len: i32| -> wasmtime::Result<i64> {
            let key = match key_at(&mut caller, ptr, len)? {
                Ok(key) => key,
                Err(code) => return Ok(code.into()),
            };
            match with_kv(&mut caller, |txn| txn.get(&key)) {
                Ok(Some(value)) => to_guest(&mut caller, value.as_bytes()),
                Ok(None) => Ok(kv::NOT_FOUND.into()),
                Err(code) => Ok(code.into()),
            }
        },
    )?;
    linker.func_wrap(
        "patina",
        "store_set",
        |mut caller: C<'_>, kptr: i32, klen: i32, vptr: i32, vlen: i32| -> wasmtime::Result<i32> {
            let key = match key_at(&mut caller, kptr, klen)? {
                Ok(key) => key,
                Err(code) => return Ok(code),
            };
            if vlen as u32 as usize > kv::MAX_TOTAL {
                return Ok(kv::FULL);
            }
            let value = guest_bytes(&mut caller, vptr, vlen)?;
            Ok(with_kv(&mut caller, |txn| txn.set(&key, value)).map_or_else(|code| code, |()| 0))
        },
    )?;
    linker.func_wrap(
        "patina",
        "store_delete",
        |mut caller: C<'_>, ptr: i32, len: i32| -> wasmtime::Result<i32> {
            let key = match key_at(&mut caller, ptr, len)? {
                Ok(key) => key,
                Err(code) => return Ok(code),
            };
            Ok(with_kv(&mut caller, |txn| txn.delete(&key)).map_or_else(|code| code, i32::from))
        },
    )?;
    linker.func_wrap(
        "patina",
        "store_keys",
        |mut caller: C<'_>, ptr: i32, len: i32| -> wasmtime::Result<i64> {
            let prefix = match key_at(&mut caller, ptr, len)? {
                Ok(prefix) => prefix,
                Err(code) => return Ok(code.into()),
            };
            match with_kv(&mut caller, |txn| txn.keys(&prefix)) {
                Ok(keys) => to_guest(&mut caller, &serde_json::to_vec(&keys).unwrap_or_default()),
                Err(code) => Ok(code.into()),
            }
        },
    )?;
    linker.func_wrap(
        "patina",
        "store_clear",
        |mut caller: C<'_>| -> wasmtime::Result<i32> {
            Ok(with_kv(&mut caller, kv::Txn::clear).map_or_else(|code| code, |()| 0))
        },
    )?;
    Ok(())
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

fn worker(rx: Receiver<Job>, unloads: Receiver<String>, fuel: u64, ticks: u64) {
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
    let mut linker: Linker<State> = Linker::new(&engine);
    if let Err(err) = host_functions(&mut linker) {
        // Never expected; modules that import them then fail to load, the others work.
        log::error!(target: "patina::plugins", "no plugin host functions: {}", first_line(&err));
    }
    let mut plugins: HashMap<String, (InstancePre<State>, Option<Arc<kv::Store>>)> = HashMap::new();
    for job in rx {
        for name in unloads.try_iter() {
            plugins.remove(&name);
        }
        // A panic drops the job's reply sender: the caller sees `Crashed`, the worker goes on.
        let result = catch_unwind(AssertUnwindSafe(|| match job {
            Job::Validate { wasm, api, reply } => {
                let _ = reply.send(compile(&engine, &wasm, api).map(drop));
            }
            Job::Load {
                name,
                wasm,
                api,
                kv,
                reply,
            } => {
                let loaded = compile(&engine, &wasm, api).and_then(|module| {
                    linker
                        .instantiate_pre(&module)
                        .map_err(|err| first_line(&err))
                });
                let answer = loaded.map(|pre| {
                    plugins.insert(name, (pre, kv.filter(|_| api >= 3)));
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
        runtime
            .load("parser", fixtures::growing_wasm(12), T)
            .unwrap();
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

    /// Queues a call of `name` by hand and waits until the worker runs it (a fixed pause or a
    /// thread started first is too late on a busy machine); returns where its answer comes.
    fn start_slow(runtime: &Runtime, name: &str) -> Receiver<Result<Vec<u8>, CallError>> {
        let (reply, answer) = mpsc::sync_channel(1);
        let state = Arc::new(AtomicU8::new(WAITING));
        let call = Job::Call {
            name: name.into(),
            input: Vec::new(),
            reply,
            state: state.clone(),
        };
        runtime.send(call).unwrap();
        let until = std::time::Instant::now() + T;
        while state.load(Ordering::SeqCst) != RUNNING {
            assert!(std::time::Instant::now() < until, "the slow call never ran");
            std::thread::sleep(Duration::from_millis(10));
        }
        answer
    }

    /// Queues calls of `name` while the worker is busy, until the queue is full; their states.
    fn fill_queue(runtime: &Runtime, name: &str) -> Vec<Arc<AtomicU8>> {
        let until = std::time::Instant::now() + T;
        let mut queued = Vec::new();
        loop {
            assert!(
                std::time::Instant::now() < until,
                "the queue never got full ({} queued)",
                queued.len()
            );
            let (job, state) = job(name);
            match runtime.send(job) {
                Ok(()) => queued.push(state),
                Err(CallError::Busy) => return queued,
                Err(other) => panic!("queueing a call failed: {other:?}"),
            }
        }
    }

    #[test]
    fn a_full_queue_is_busy_and_a_gone_worker_is_stopped() {
        let runtime = Runtime::with_limits(FUEL_PER_CALL, 1, CALL_TICKS).unwrap();
        runtime
            .load("slow", module("", "(loop $l (br $l)) (i64.const 0)"), T)
            .unwrap();
        // The worker is busy with the first call (for a while), the second waits in the queue, the
        // third finds the queue full.
        let first = start_slow(&runtime, "slow");
        let queued = fill_queue(&runtime, "slow");
        assert_eq!(queued.len(), 1);
        // Nobody waits for the ones queued by hand: given up, they never run.
        for state in queued {
            let _ = state.compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst);
        }
        assert_eq!(Runtime::wait(&first, T).unwrap(), Err(CallError::OutOfFuel));
        // A runtime whose worker is gone.
        let (jobs, rx) = mpsc::sync_channel(1);
        drop(rx);
        let gone = Runtime {
            jobs,
            unloads: mpsc::channel().0,
            ticks: 1,
            alive: std::sync::Weak::new(),
        };
        assert_eq!(gone.call("p", Vec::new(), T), Err(CallError::Stopped));
        assert!(gone.load("p", fixtures::echo_wasm(), T).is_err());
    }

    #[test]
    fn an_unload_is_never_lost_when_the_queue_is_full() {
        let runtime = Runtime::with_limits(FUEL_PER_CALL, 1, CALL_TICKS).unwrap();
        runtime
            .load("slow", module("", "(loop $l (br $l)) (i64.const 0)"), T)
            .unwrap();
        runtime.load("echo", fixtures::echo_wasm(), T).unwrap();
        let first = start_slow(&runtime, "slow");
        let queued = fill_queue(&runtime, "echo");
        // The queue is full: the unload still reaches the worker.
        runtime.unload("echo");
        for state in queued {
            let _ = state.compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst);
        }
        assert_eq!(Runtime::wait(&first, T).unwrap(), Err(CallError::OutOfFuel));
        // The worker still works through the given-up jobs before the unload: wait while the
        // queue is full (a loaded machine takes a while), then the plugin is gone.
        let end = std::time::Instant::now() + Duration::from_secs(20);
        let answer = loop {
            match runtime.call("echo", Vec::new(), T) {
                Err(CallError::Busy) if std::time::Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                answer => break answer,
            }
        };
        assert_eq!(answer, Err(CallError::NotLoaded));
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
        let slow = start_slow(&runtime, "p");
        let waited = runtime.call("ok", Vec::new(), Duration::from_millis(100));
        assert_eq!(waited, Err(CallError::Queued));
        assert!(!CallError::Queued.is_plugin_failure());
        // The slow one ran into its own limit; the one given up never ran (nothing is in the way).
        assert_eq!(Runtime::wait(&slow, T).unwrap(), Err(CallError::OutOfFuel));
        assert_eq!(runtime.call("ok", Vec::new(), T).unwrap(), b"{}");
    }

    #[test]
    fn compiled_code_registers_no_native_unwind_info() {
        // Registered unwind info is removed again when a module goes; a worker that does that
        // while the process exits races libgcc's own clean-up, which then aborts the process.
        let engine = engine().unwrap();
        let code = compile(&engine, &memset_wasm(), 2)
            .unwrap()
            .serialize()
            .unwrap();
        assert!(!code.windows(9).any(|name| name == b".eh_frame"));
    }

    #[test]
    fn a_panicking_host_function_ends_the_call_and_does_not_abort() {
        // Without native unwind info the panic cannot unwind through wasm frames: Wasmtime
        // catches it at the host function and resumes it once the wasm frames are gone, where
        // the worker's `catch_unwind` turns it into `Crashed` for that call.
        let engine = engine().unwrap();
        let mut linker: Linker<()> = Linker::new(&engine);
        linker
            .func_wrap("patina", "boom", || -> i32 {
                panic!("test panic in a host function")
            })
            .unwrap();
        let wasm = wat::parse_str(
            r#"(module
                (import "patina" "boom" (func $boom (result i32)))
                (func (export "run") (result i32) (i32.add (call $boom) (i32.const 1))))"#,
        )
        .unwrap();
        let module = Module::new(&engine, wasm).unwrap();
        let mut store = Store::new(&engine, ());
        store.set_fuel(1_000_000).unwrap();
        store.set_epoch_deadline(1_000);
        let instance = linker.instantiate(&mut store, &module).unwrap();
        let run = instance
            .get_typed_func::<(), i32>(&mut store, "run")
            .unwrap();
        let outcome = catch_unwind(AssertUnwindSafe(|| run.call(&mut store, ())));
        assert!(outcome.is_err(), "the panic reaches the host side");
        // The engine goes on: another store runs a module.
        let mut store = Store::new(&engine, ());
        store.set_fuel(1_000_000).unwrap();
        store.set_epoch_deadline(1_000);
        let plain = Module::new(
            &engine,
            wat::parse_str(r#"(module (func (export "one") (result i32) (i32.const 1)))"#).unwrap(),
        )
        .unwrap();
        let one = Linker::new(&engine)
            .instantiate(&mut store, &plain)
            .unwrap()
            .get_typed_func::<(), i32>(&mut store, "one")
            .unwrap();
        assert_eq!(one.call(&mut store, ()).unwrap(), 1);
    }

    #[test]
    fn a_dropped_runtime_leaves_no_busy_worker_behind() {
        let runtime = loaded(memset_wasm());
        let alive = runtime.alive.clone();
        // One call runs, a few wait; then every handle goes (as on a reload of the plugins).
        let running = start_slow(&runtime, "p");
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
        assert_eq!(
            Runtime::wait(&running, T).unwrap(),
            Err(CallError::OutOfFuel)
        );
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
        // The resident memory of the whole process: in one of its own, so that no other test
        // allocates beside it.
        if !crate::test_env::alone("plugin_rt::tests::many_calls_do_not_grow_memory") {
            return;
        }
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

    /// A module of API 3 that imports the store functions; `body` is `patina_call`'s. Its
    /// `patina_alloc` grows the memory as needed. `$code` answers an i32 as four bytes.
    fn store_module(body: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
                (import "patina" "store_get" (func $get (param i32 i32) (result i64)))
                (import "patina" "store_set" (func $set (param i32 i32 i32 i32) (result i32)))
                (import "patina" "store_delete" (func $delete (param i32 i32) (result i32)))
                (import "patina" "store_keys" (func $keys (param i32 i32) (result i64)))
                (import "patina" "store_clear" (func $clear (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 16) "key")
                (global $next (mut i32) (i32.const 1024))
                (func (export "patina_alloc") (param $len i32) (result i32)
                    (local $p i32)
                    (drop (memory.grow (i32.add (i32.shr_u (local.get $len) (i32.const 16))
                                                (i32.const 1))))
                    (local.set $p (global.get $next))
                    (global.set $next (i32.add (global.get $next) (local.get $len)))
                    (local.get $p))
                (func $code (param i32) (result i64)
                    (i32.store (i32.const 0) (local.get 0))
                    (i64.const 4))
                (func (export "patina_call") (param $ptr i32) (param $len i32) (result i64)
                    {body}))"#
        ))
        .unwrap()
    }

    fn code(answer: Result<Vec<u8>, CallError>) -> i32 {
        i32::from_le_bytes(answer.unwrap().try_into().unwrap())
    }

    /// The request goes under "key"; the answer is what the store gives back for it.
    const SET_GET: &str = "(drop (call $set (i32.const 16) (i32.const 3) (local.get $ptr) \
                           (local.get $len))) (call $get (i32.const 16) (i32.const 3))";

    #[test]
    fn an_api_3_plugin_has_its_own_store() {
        let runtime = Runtime::start().unwrap();
        let mine = kv::Store::memory("p", kv::MAX_TOTAL);
        let other = kv::Store::memory("q", kv::MAX_TOTAL);
        let wasm = store_module(SET_GET);
        runtime
            .load_with("p", wasm.clone(), T, 3, Some(mine.clone()))
            .unwrap();
        runtime
            .load_with("q", wasm, T, 3, Some(other.clone()))
            .unwrap();
        assert_eq!(runtime.call("p", b"hello".to_vec(), T).unwrap(), b"hello");
        assert_eq!(runtime.call("q", b"other".to_vec(), T).unwrap(), b"other");
        assert_eq!(mine.get(b"key").unwrap().as_deref(), Some("hello"));
        assert_eq!(other.get(b"key").unwrap().as_deref(), Some("other"));
        // An empty value comes back as nothing at all.
        assert_eq!(runtime.call("p", Vec::new(), T).unwrap(), b"");

        // A value of megabytes reaches the plugin (its length, as the answer).
        mine.set(b"key", vec![b'v'; 3 << 19]).unwrap();
        runtime
            .load_with(
                "len",
                store_module(
                    "(call $code (i32.wrap_i64 (call $get (i32.const 16) (i32.const 3))))",
                ),
                T,
                3,
                Some(mine.clone()),
            )
            .unwrap();
        assert_eq!(code(runtime.call("len", Vec::new(), T)), 3 << 19);

        // The keys as JSON, delete and clear.
        mine.set(b"a/1", Vec::new()).unwrap();
        runtime
            .load_with(
                "keys",
                store_module("(call $keys (i32.const 0) (i32.const 0))"),
                T,
                3,
                Some(mine.clone()),
            )
            .unwrap();
        assert_eq!(
            runtime.call("keys", Vec::new(), T).unwrap(),
            br#"["a/1","key"]"#
        );
        runtime
            .load_with(
                "del",
                store_module("(call $code (call $delete (i32.const 16) (i32.const 3)))"),
                T,
                3,
                Some(mine.clone()),
            )
            .unwrap();
        assert_eq!(code(runtime.call("del", Vec::new(), T)), 1);
        assert_eq!(code(runtime.call("del", Vec::new(), T)), 0);
        runtime
            .load_with(
                "clear",
                store_module("(call $code (call $clear))"),
                T,
                3,
                Some(mine.clone()),
            )
            .unwrap();
        assert_eq!(code(runtime.call("clear", Vec::new(), T)), 0);
        assert_eq!(mine.keys(b""), Ok(Vec::new()));
    }

    #[test]
    fn store_errors_are_codes_and_bad_memory_is_a_trap() {
        let runtime = Runtime::start().unwrap();
        let small = kv::Store::memory("p", 100);
        let set = "(call $code (call $set (i32.const 16) (i32.const 3) (local.get $ptr) (local.get $len)))";
        runtime
            .load_with("p", store_module(set), T, 3, Some(small.clone()))
            .unwrap();
        assert_eq!(code(runtime.call("p", vec![b'x'; 200], T)), kv::FULL);
        assert_eq!(code(runtime.call("p", vec![0xff], T)), kv::BAD_VALUE);
        assert_eq!(code(runtime.call("p", b"ok".to_vec(), T)), 0);
        let missing = "(call $code (i32.wrap_i64 (call $get (i32.const 20) (i32.const 3))))";
        runtime
            .load_with("missing", store_module(missing), T, 3, Some(small.clone()))
            .unwrap();
        assert_eq!(code(runtime.call("missing", Vec::new(), T)), kv::NOT_FOUND);
        let long = "(call $code (i32.wrap_i64 (call $get (i32.const 0) (i32.const 1025))))";
        runtime
            .load_with("long", store_module(long), T, 3, Some(small.clone()))
            .unwrap();
        assert_eq!(code(runtime.call("long", Vec::new(), T)), kv::BAD_KEY);
        // A call that traps after a change changes nothing.
        let trap = "(drop (call $set (i32.const 16) (i32.const 3) (local.get $ptr) (local.get $len))) unreachable";
        runtime
            .load_with("trap", store_module(trap), T, 3, Some(small.clone()))
            .unwrap();
        assert!(matches!(
            runtime.call("trap", b"no".to_vec(), T),
            Err(CallError::Trap(_))
        ));
        assert_eq!(small.get(b"key").unwrap().as_deref(), Some("ok"));
        // Without a store (no data folder, the policy): every function says so.
        runtime
            .load_with("none", store_module(set), T, 3, None)
            .unwrap();
        assert_eq!(
            code(runtime.call("none", b"x".to_vec(), T)),
            kv::UNAVAILABLE
        );
        // A key outside the module's memory ends the call, as any bad access does.
        let outside = "(call $code (i32.wrap_i64 (call $get (i32.const -16) (i32.const 3))))";
        runtime
            .load_with("outside", store_module(outside), T, 3, Some(small))
            .unwrap();
        assert!(matches!(
            runtime.call("outside", Vec::new(), T),
            Err(CallError::Trap(_))
        ));
    }

    #[test]
    fn only_api_3_modules_may_import_and_only_the_store() {
        let runtime = Runtime::start().unwrap();
        let wasm = store_module(SET_GET);
        // API 1 and 2: refused exactly as before.
        for api in [1, 2] {
            let err = runtime.validate_api(wasm.clone(), T, api).unwrap_err();
            assert_eq!(
                err,
                "The plugin imports functions from the host, which plugins may not."
            );
            assert!(runtime.load_with("p", wasm.clone(), T, api, None).is_err());
        }
        assert!(runtime.validate(wasm.clone(), T).is_err());
        assert!(runtime.load("p", wasm.clone(), T).is_err());
        runtime.validate_api(wasm, T, 3).unwrap();
        // API 3: anything but the store functions with their exact types is refused.
        for import in [
            r#"(import "env" "f" (func))"#,
            r#"(import "patina" "store_open" (func (result i32)))"#,
            r#"(import "patina" "store_get" (func (param i32 i32) (result i32)))"#,
            r#"(import "patina" "store_clear" (func (param i32) (result i32)))"#,
            r#"(import "patina" "memory" (memory 1))"#,
        ] {
            let module = wat::parse_str(format!(
                r#"(module {import}
                    (memory (export "memory") 1)
                    (func (export "patina_alloc") (param i32) (result i32) (i32.const 8))
                    (func (export "patina_call") (param i32 i32) (result i64) (i64.const 0)))"#
            ))
            .unwrap();
            let err = runtime.validate_api(module, T, 3).unwrap_err();
            assert!(
                err.contains("which Patina does not offer"),
                "{import}: {err}"
            );
        }
        // The SDK declares exactly these.
        let sdk = include_str!("../examples/plugins/sdk/src/store.rs");
        for (name, params, wide) in HOST_FUNCS {
            let args = ["key: i32, key_len: i32", "prefix: i32, prefix_len: i32"];
            let result = if wide { "i64" } else { "i32" };
            let declared = sdk.lines().any(|line| {
                let line = line.trim();
                line.starts_with(&format!("fn {name}("))
                    && line.ends_with(&format!(") -> {result};"))
                    && line.matches("i32").count() - usize::from(!wide) == params
                    && (params != 2 || args.iter().any(|args| line.contains(args)))
            });
            assert!(declared, "{name}");
        }
        // An API 3 module without imports is fine, too.
        runtime.validate_api(fixtures::echo_wasm(), T, 3).unwrap();
    }
}
