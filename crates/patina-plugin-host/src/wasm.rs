// SPDX-License-Identifier: GPL-3.0-or-later
//! WebAssembly components as [`Guest`]s.
//!
//! A component gets nothing from the host that its manifest did not ask for and the user did not
//! grant: its imports are checked against the [`Allowed`] interfaces when it is loaded (a
//! component that imports an interface without the right fails to load with the interface and
//! the right named), only those interfaces are linked, and each function still asks the
//! [`RightGate`](crate::gate::RightGate) on every call. No WASI, no clock, no random numbers, no
//! files, no sockets: what is not in `wit/patina-plugin.wit` does not exist for the plugin.
//!
//! Every call runs in a fresh store and instance (so nothing builds up between calls and a
//! broken call cannot affect the next one) with fuel, a memory/table/instance limit and a
//! wall-clock deadline (epoch interruption, ticked by [`Clock`]). A trap, an exhausted budget or
//! a refused answer ends the call, never the app.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Config, Engine, ResourceLimiter, Store, Trap};

use crate::compat70;
use crate::gate::{Allowed, Gated, Iface};
use crate::guest::{CallError, CallResult, Guest};
use crate::limits::*;
use crate::wit::patina::plugin as w;
use crate::wit::patina::plugin::types::{
    Card, Error, Event, HoverCtx, Level, Mark, TreeChange, UiEvent, Value, ViewSize,
};
use crate::wit::{Plugin, PluginPre};

/// Why a component was not loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    TooLarge,
    /// Compiling took longer than the limit, or another component is still being compiled.
    CompileTooLong,
    CompileBusy,
    /// Not a valid component, or one that does not fit the world `plugin`.
    Invalid(String),
    /// It imports something the plugin may not have.
    Import {
        import: String,
        /// The right that would open the interface (`None`: Patina does not offer it at all).
        right: Option<&'static str>,
    },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::TooLarge => write!(f, "the component is larger than {} MiB", MAX_COMPONENT >> 20),
            LoadError::CompileTooLong => write!(
                f,
                "compiling the component took longer than {} seconds; the plugin is refused",
                COMPILE_LIMIT.as_secs()
            ),
            LoadError::CompileBusy => f.write_str(
                "another component is still being compiled; try again in a moment",
            ),
            LoadError::Invalid(e) => write!(f, "the plugin cannot be loaded: {e}"),
            LoadError::Import { import, right: Some(r) } => write!(
                f,
                "the plugin imports {import}, which needs the right “{r}” (not asked for in plugin.toml, or not granted)"
            ),
            LoadError::Import { import, right: None } => {
                write!(f, "the plugin imports {import}, which Patina does not offer")
            }
        }
    }
}

impl std::error::Error for LoadError {}

/// The engine: fuel and epoch deadlines on, bounded memory reservations, a small wasm stack, no
/// native unwind info (registered, it makes the process abort at exit), no WASI.
pub fn engine() -> wasmtime::Result<Engine> {
    let mut config = Config::new();
    config
        .consume_fuel(true)
        .epoch_interruption(true)
        .wasm_component_model(true)
        .max_wasm_stack(WASM_STACK)
        .memory_reservation(MEMORY_LIMIT as u64)
        .memory_guard_size(64 << 10)
        .native_unwind_info(false)
        .debug_info(false);
    Engine::new(&config)
}

/// The clock that ends long calls: advances the epoch of an engine every [`TICK`] until dropped.
pub struct Clock {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Clock {
    pub fn start(engine: &Engine) -> std::io::Result<Clock> {
        let stop = Arc::new(AtomicBool::new(false));
        let (flag, engine) = (stop.clone(), engine.clone());
        let thread = std::thread::Builder::new()
            .name("patina-plugin-clock".into())
            .spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    std::thread::sleep(TICK);
                    engine.increment_epoch();
                }
            })?;
        Ok(Clock {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The limits of one store. A refused growth traps the guest and is remembered, so the call can
/// be reported as out of memory.
struct Limiter {
    /// The most linear memory of the call, over all its memories together.
    memory: usize,
    /// What the memories hold now.
    used: usize,
    hit: bool,
}

impl ResourceLimiter for Limiter {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        _max: Option<usize>,
    ) -> wasmtime::Result<bool> {
        // Several memories (a component may have a few) share one budget.
        let used = self.used.saturating_add(desired.saturating_sub(current));
        if desired > self.memory || used > self.memory {
            self.hit = true;
            return Err(wasmtime::Error::msg("memory limit"));
        }
        self.used = used;
        Ok(true)
    }
    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _max: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > TABLE_ELEMENTS {
            self.hit = true;
            return Err(wasmtime::Error::msg("table limit"));
        }
        Ok(true)
    }
    fn instances(&self) -> usize {
        INSTANCES
    }
    fn memories(&self) -> usize {
        MEMORIES
    }
    fn tables(&self) -> usize {
        TABLES
    }
}

/// The data of a store: the checked host access of the plugin and the limits.
pub(crate) struct Ctx {
    pub(crate) gated: Arc<Gated>,
    limits: Limiter,
}

impl w::types::Host for Ctx {}

impl w::log::Host for Ctx {
    fn log(&mut self, level: Level, message: String) {
        self.gated.log(level, &message);
    }
}

impl w::net::Host for Ctx {
    fn fetch(&mut self, request: w::net::Request) -> Result<w::net::Response, Error> {
        self.gated.fetch(request)
    }
}

impl w::store::Host for Ctx {
    fn get(&mut self, key: String) -> Result<Option<Vec<u8>>, Error> {
        self.gated.store_get(&key)
    }
    fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), Error> {
        self.gated.store_set(&key, &value)
    }
    fn delete(&mut self, key: String) -> Result<bool, Error> {
        self.gated.store_delete(&key)
    }
    fn keys(&mut self, prefix: String) -> Result<Vec<String>, Error> {
        self.gated.store_keys(&prefix)
    }
    fn clear(&mut self) -> Result<(), Error> {
        self.gated.store_clear()
    }
}

impl w::secrets::Host for Ctx {
    fn has(&mut self, name: String) -> Result<bool, Error> {
        self.gated.secret_has(&name)
    }
    fn names(&mut self) -> Result<Vec<String>, Error> {
        self.gated.secret_names()
    }
}

impl w::panes::Host for Ctx {
    fn read_text(&mut self, pane: u64, lines: u32) -> Result<String, Error> {
        self.gated.pane_read_text(pane, lines)
    }
    fn selection(&mut self, pane: u64) -> Result<Option<String>, Error> {
        self.gated.pane_selection(pane)
    }
    fn cwd(&mut self, pane: u64) -> Result<Option<String>, Error> {
        self.gated.pane_cwd(pane)
    }
    fn send_text(&mut self, pane: u64, text: String) -> Result<(), Error> {
        self.gated.pane_send_text(pane, &text)
    }
    fn host(&mut self, pane: u64) -> Result<Option<w::types::PaneHost>, Error> {
        self.gated.pane_host(pane)
    }
}

impl w::commands::Host for Ctx {
    fn run(&mut self, id: String, args: Vec<(String, String)>) -> Result<(), Error> {
        self.gated.run_command(&id, &args)
    }
}

impl w::events::Host for Ctx {
    fn subscribe(&mut self, kinds: Vec<String>) -> Result<(), Error> {
        self.gated.events_subscribe(&kinds)
    }
    fn publish(&mut self, name: String, data: String) -> Result<(), Error> {
        self.gated.events_publish(&name, &data)
    }
}

impl w::toast::Host for Ctx {
    fn show(&mut self, level: Level, text: String) -> Result<(), Error> {
        self.gated.toast(level, &text)
    }
}

impl w::clipboard::Host for Ctx {
    fn write(&mut self, text: String) -> Result<(), Error> {
        self.gated.clipboard_write(&text)
    }
}

impl w::settings::Host for Ctx {
    fn get(&mut self, key: String) -> Result<Option<Value>, Error> {
        self.gated.setting_get(&key)
    }
    fn set(&mut self, key: String, value: Value) -> Result<(), Error> {
        self.gated.setting_set(&key, value)
    }
}

impl w::timer::Host for Ctx {
    fn start(&mut self, id: String, interval_ms: u32, repeat: bool) -> Result<(), Error> {
        self.gated.timer_start(&id, interval_ms, repeat)
    }
    fn cancel(&mut self, id: String) -> Result<(), Error> {
        self.gated.timer_cancel(&id)
    }
}

impl w::docks::Host for Ctx {
    fn register(&mut self, contributions: w::types::Contributions) -> Result<(), Error> {
        self.gated.register(contributions)
    }
    fn refresh(&mut self, id: String) -> Result<(), Error> {
        self.gated.refresh(&id)
    }
    fn open_view(&mut self, id: String) -> Result<(), Error> {
        self.gated.open_view(&id)
    }
}

impl w::env::Host for Ctx {
    fn now(&mut self) -> w::env::Clock {
        self.gated.clock()
    }
    fn language(&mut self) -> String {
        self.gated.language()
    }
}

impl w::files::Host for Ctx {
    fn open(&mut self, id: String, title: String, extensions: Vec<String>) -> Result<(), Error> {
        self.gated.files_open(&id, &title, &extensions)
    }
    fn save(
        &mut self,
        id: String,
        title: String,
        suggested: String,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        self.gated.files_save(&id, &title, &suggested, &data)
    }
    fn take(&mut self, id: String) -> Result<Option<Vec<u8>>, Error> {
        self.gated.files_take(&id)
    }
}

/// Links only the interfaces `allowed`; the others stay out, so a component importing one
/// cannot be instantiated even if the pre-check were wrong.
fn linker(engine: &Engine, allowed: &Allowed) -> wasmtime::Result<Linker<Ctx>> {
    let mut l = Linker::new(engine);
    type D = HasSelf<Ctx>;
    w::types::add_to_linker::<Ctx, D>(&mut l, |c| c)?;
    for i in &allowed.0 {
        match i {
            Iface::Log => w::log::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Net => w::net::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Store => w::store::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Secrets => w::secrets::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Panes => w::panes::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Commands => w::commands::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Events => w::events::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Toast => w::toast::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Clipboard => w::clipboard::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Settings => w::settings::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Timer => w::timer::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Docks => w::docks::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Env => w::env::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
            Iface::Files => w::files::add_to_linker::<Ctx, D>(&mut l, |c| c)?,
        }
    }
    if !allowed.0.contains(&Iface::Env) {
        w::env::add_to_linker::<Ctx, D>(&mut l, |c| c)?;
    }
    Ok(l)
}

fn first_line(e: &wasmtime::Error) -> String {
    let s = format!("{e:#}");
    let line = s.lines().next().unwrap_or("");
    line.chars().take(200).collect()
}

/// What one call may use. The default is the limit of the product; tests use smaller ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// Computing budget (fuel).
    pub fuel: u64,
    /// Wall-clock limit in ticks of [`TICK`].
    pub ticks: u64,
    /// Linear memory in bytes.
    pub memory: usize,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            fuel: FUEL_PER_CALL,
            ticks: CALL_TICKS,
            memory: MEMORY_LIMIT,
        }
    }
}

/// Compiles `bytes` and checks its imports against `allowed` without running anything: the
/// check of [`WasmGuest::load`], also used by the package tool (`patina --plugin-tool verify`).
pub fn check_component(
    engine: &Engine,
    bytes: &[u8],
    allowed: &Allowed,
) -> Result<Component, LoadError> {
    if bytes.len() > MAX_COMPONENT {
        return Err(LoadError::TooLarge);
    }
    let component =
        Component::new(engine, bytes).map_err(|e| LoadError::Invalid(first_line(&e)))?;
    for (name, _) in component.component_type().imports(engine) {
        if name.starts_with("patina:plugin/types@7.") {
            continue;
        }
        match Iface::of_import(name) {
            Some(i) if allowed.contains(i) => {}
            Some(i) => {
                return Err(LoadError::Import {
                    import: name.to_owned(),
                    right: Some(i.family()),
                })
            }
            None => {
                return Err(LoadError::Import {
                    import: name.to_owned(),
                    right: None,
                })
            }
        }
    }
    Ok(component)
}

/// A component linked and checked, of API 7.1 or (frozen, see `compat70.rs`) 7.0.
enum Pre {
    V71(PluginPre<Ctx>),
    V70(compat70::Pre),
}

/// One instance of either.
enum Inst {
    V71(Plugin),
    V70(compat70::Instance70),
}

/// Links `component` against the interfaces of `allowed` and checks that it exports the world
/// `plugin`; nothing runs. A component whose imports carry the version 7.0.0 is linked as 7.0.
fn prepare(engine: &Engine, component: &Component, allowed: &Allowed) -> Result<Pre, LoadError> {
    let bad = |e: wasmtime::Error| LoadError::Invalid(first_line(&e));
    if compat70::Pre::is_70(engine, component) {
        let linker = compat70::linker(engine, allowed).map_err(bad)?;
        return linker
            .instantiate_pre(component)
            .and_then(compat70::Pre::new)
            .map(Pre::V70)
            .map_err(bad);
    }
    let linker = linker(engine, allowed).map_err(bad)?;
    linker
        .instantiate_pre(component)
        .and_then(PluginPre::new)
        .map(Pre::V71)
        .map_err(bad)
}

/// Everything [`WasmGuest::load`] checks, without making a guest: the size, the component, its
/// imports against `allowed`, and the exports of the world. Nothing runs.
pub fn check(engine: &Engine, bytes: &[u8], allowed: &Allowed) -> Result<(), LoadError> {
    let component = check_component(engine, bytes, allowed)?;
    prepare(engine, &component, allowed).map(|_| ())
}

/// [`check`] on a thread of its own with a wall-clock limit of `limit` (the offline check and the
/// install review: compiling cannot be interrupted, so a component that needs longer is refused
/// and the compile is left to end by itself). See [`bounded`].
pub fn check_bounded(bytes: Vec<u8>, allowed: Allowed, limit: Duration) -> Result<(), LoadError> {
    bounded_check(limit, move || {
        let engine = engine().map_err(|e| LoadError::Invalid(first_line(&e)))?;
        check(&engine, &bytes, &allowed)
    })
}

/// The thread and the clock of [`check_bounded`]; `run` is the check.
pub(crate) fn bounded_check(
    limit: Duration,
    run: impl FnOnce() -> Result<(), LoadError> + Send + 'static,
) -> Result<(), LoadError> {
    static COMPILES: std::sync::OnceLock<Arc<Compiles>> = std::sync::OnceLock::new();
    bounded(limit, COMPILES.get_or_init(Arc::default), run)
}

/// What the compiles of one runtime share: how many ran past their limit and still run, and how
/// many run now (a compile of a large component takes about a gigabyte: a start with many
/// plugins must not compile them all at once).
#[derive(Default)]
pub struct Compiles {
    abandoned: AtomicUsize,
    running: Mutex<usize>,
    freed: Condvar,
}

impl Compiles {
    /// Waits at most `limit` for one of the [`COMPILE_SLOTS`] places.
    fn take(&self, limit: Duration) -> bool {
        let deadline = std::time::Instant::now() + limit;
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        while *running >= COMPILE_SLOTS {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return false;
            }
            running = self
                .freed
                .wait_timeout(running, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        *running += 1;
        true
    }

    fn give_back(&self) {
        *self.running.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        self.freed.notify_one();
    }
}

/// Runs `run` on a thread of its own and waits `limit` for it. Compiling cannot be interrupted:
/// one that runs past the limit is left to end by itself (`abandoned` counts those), and while
/// one is still running no new one starts, so a hostile package cannot pile up threads. Compiles
/// that are within their limit run side by side, [`COMPILE_SLOTS`] at a time; another waits for
/// a place (at most `limit`, then it is refused as busy).
pub(crate) fn bounded<T: Send + 'static>(
    limit: Duration,
    compiles: &Arc<Compiles>,
    run: impl FnOnce() -> Result<T, LoadError> + Send + 'static,
) -> Result<T, LoadError> {
    if compiles.abandoned.load(Ordering::SeqCst) > 0 || !compiles.take(limit) {
        return Err(LoadError::CompileBusy);
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    // Set by whoever of the two (the compile, the waiting caller) comes second.
    let left = Arc::new(AtomicBool::new(false));
    let theirs = left.clone();
    let count = compiles.clone();
    let started = std::thread::Builder::new()
        .name("patina-compile".into())
        .stack_size(THREAD_STACK)
        .spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
                .unwrap_or_else(|_| Err(LoadError::Invalid("compiling crashed".to_owned())));
            if theirs.swap(true, Ordering::SeqCst) {
                count.abandoned.fetch_sub(1, Ordering::SeqCst);
            }
            count.give_back();
            let _ = tx.send(r);
        });
    if let Err(e) = started {
        compiles.give_back();
        return Err(LoadError::Invalid(e.to_string()));
    }
    match rx.recv_timeout(limit) {
        Ok(r) => r,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            if !left.swap(true, Ordering::SeqCst) {
                compiles.abandoned.fetch_add(1, Ordering::SeqCst);
            }
            Err(LoadError::CompileTooLong)
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err(LoadError::Invalid("compiling crashed".to_owned()))
        }
    }
}

/// A loaded component: compiled once, instantiated for each call.
pub struct WasmGuest {
    engine: Engine,
    pre: Pre,
    gated: Arc<Gated>,
    budget: Budget,
}

impl WasmGuest {
    /// Compiles `bytes` (a component), refuses it when it imports an interface that is not in
    /// `allowed` or anything that is not in the world, and keeps it ready for calls.
    pub fn load(
        engine: &Engine,
        bytes: &[u8],
        allowed: &Allowed,
        gated: Arc<Gated>,
        budget: Budget,
    ) -> Result<WasmGuest, LoadError> {
        let component = check_component(engine, bytes, allowed)?;
        Self::load_compiled(engine, &component, allowed, gated, budget)
    }

    /// As [`WasmGuest::load`] for a component that [`check_component`] already compiled.
    pub fn load_compiled(
        engine: &Engine,
        component: &Component,
        allowed: &Allowed,
        gated: Arc<Gated>,
        budget: Budget,
    ) -> Result<WasmGuest, LoadError> {
        let pre = prepare(engine, component, allowed)?;
        Ok(WasmGuest {
            engine: engine.clone(),
            pre,
            gated,
            budget,
        })
    }

    /// Runs `f` on a fresh instance under the limits.
    fn run<R>(
        &mut self,
        f: impl FnOnce(&Inst, &mut Store<Ctx>) -> wasmtime::Result<R>,
    ) -> CallResult<R> {
        let mut store = Store::new(
            &self.engine,
            Ctx {
                gated: self.gated.clone(),
                limits: Limiter {
                    memory: self.budget.memory,
                    used: 0,
                    hit: false,
                },
            },
        );
        store.limiter(|c| &mut c.limits);
        let started = store.set_fuel(self.budget.fuel).map(|()| {
            store.set_epoch_deadline(self.budget.ticks);
            store.epoch_deadline_trap();
        });
        if let Err(e) = started {
            return Err(CallError::Trap(first_line(&e)));
        }
        let result = match &self.pre {
            Pre::V71(pre) => pre.instantiate(&mut store).map(Inst::V71),
            Pre::V70(pre) => pre.instantiate(&mut store).map(Inst::V70),
        }
        .and_then(|instance| f(&instance, &mut store));
        let hit = store.data().limits.hit;
        result.map_err(|e| classify(&e, hit))
    }
}

/// The calls of a guest, whichever API its component was built for.
macro_rules! calls {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        impl Inst {
            $(fn $name(&self, s: &mut Store<Ctx>, $($arg: $ty),*) -> wasmtime::Result<Result<$ret, Error>> {
                match self {
                    Inst::V71(p) => p.$name(s, $($arg),*),
                    Inst::V70(p) => p.$name(s, $($arg),*),
                }
            })*
        }
    };
}

calls! {
    call_init() -> ();
    call_on_event(e: &Event) -> ();
    call_on_command(id: &str, args: &[(String, String)]) -> ();
    call_on_ui(view: &str, e: &UiEvent) -> ();
    call_view(id: &str, size: ViewSize) -> TreeChange;
    call_pane(kind: &str, pane: u64, size: ViewSize) -> TreeChange;
    call_marks(text: &str) -> Vec<Mark>;
    call_hover(id: &str, ctx: &HoverCtx) -> Card;
    call_settings_changed(key: &str, value: &Value) -> ();
}

fn classify(e: &wasmtime::Error, memory_hit: bool) -> CallError {
    match e.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => CallError::OutOfFuel,
        Some(Trap::Interrupt) => CallError::TimeLimit,
        _ if memory_hit => CallError::OutOfMemory,
        _ => CallError::Trap(first_line(e)),
    }
}

fn plugin_err<T>(r: Result<T, Error>) -> CallResult<T> {
    r.map_err(CallError::Plugin)
}

impl WasmGuest {
    /// `on-command`; `interactive`: the user started it (see `Gated::open_view`).
    fn command(
        &mut self,
        id: &str,
        args: &[(String, String)],
        interactive: bool,
    ) -> CallResult<()> {
        self.gated.set_interactive(interactive);
        let r = self.run(|p, s| p.call_on_command(s, id, args));
        self.gated.set_interactive(false);
        plugin_err(r?)
    }
}

impl Guest for WasmGuest {
    fn init(&mut self) -> CallResult<()> {
        self.gated.set_registering(true);
        let r = self.run(|p, s| p.call_init(s));
        self.gated.set_registering(false);
        plugin_err(r?)
    }

    fn on_event(&mut self, event: &Event) -> CallResult<()> {
        // A one-shot timer that fired is not counted any more.
        if event.kind == "timer" {
            self.gated.timer_fired(&event.data);
        }
        plugin_err(self.run(|p, s| p.call_on_event(s, event))?)
    }

    fn on_command(&mut self, id: &str, args: &[(String, String)]) -> CallResult<()> {
        // A command is something the user did (or a rule the user made).
        self.command(id, args, true)
    }

    fn on_plugin_command(&mut self, id: &str, args: &[(String, String)]) -> CallResult<()> {
        self.command(id, args, false)
    }

    fn on_ui(&mut self, view: &str, event: &UiEvent) -> CallResult<()> {
        self.gated.set_interactive(true);
        let r = self.run(|p, s| p.call_on_ui(s, view, event));
        self.gated.set_interactive(false);
        plugin_err(r?)
    }

    fn view(&mut self, id: &str, size: ViewSize) -> CallResult<TreeChange> {
        plugin_err(self.run(|p, s| p.call_view(s, id, size))?)
    }

    fn pane(&mut self, kind: &str, pane: u64, size: ViewSize) -> CallResult<TreeChange> {
        plugin_err(self.run(|p, s| p.call_pane(s, kind, pane, size))?)
    }

    fn marks(&mut self, text: &str) -> CallResult<Vec<Mark>> {
        plugin_err(self.run(|p, s| p.call_marks(s, text))?)
    }

    fn hover(&mut self, id: &str, ctx: &HoverCtx) -> CallResult<Card> {
        plugin_err(self.run(|p, s| p.call_hover(s, id, ctx))?)
    }

    fn settings_changed(&mut self, key: &str, value: &Value) -> CallResult<()> {
        plugin_err(self.run(|p, s| p.call_settings_changed(s, key, value))?)
    }
}
