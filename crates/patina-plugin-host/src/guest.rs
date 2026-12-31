// SPDX-License-Identifier: GPL-3.0-or-later
//! What a plugin is to the host: a [`Guest`]. WebAssembly components (`wasm.rs`) and Lua scripts
//! (`lua/`, later) both implement it, so the runtime, the validators and the app treat them
//! alike.

use std::fmt;

use crate::check;
use crate::wit::patina::plugin::types::{
    Card, Error, Event, HoverCtx, Mark, TreeChange, UiEvent, Value, ViewSize,
};

/// Why a call did not give an answer. None of these ends the app; only the call.
#[derive(Clone, Debug, PartialEq)]
pub enum CallError {
    /// The plugin answered with an error of its own.
    Plugin(Error),
    /// The computing budget (fuel) was used up.
    OutOfFuel,
    /// The wall-clock limit ended the call.
    TimeLimit,
    /// The call wanted more memory (or tables, instances) than the limit.
    OutOfMemory,
    /// A trap (unreachable, out-of-bounds access, a panic of the plugin, ...).
    Trap(String),
    /// The answer broke a rule (see `check`); it never reached the GUI.
    Invalid(String),
    /// The request or the component is larger than the limit.
    TooLarge,
    /// The queue of the worker is full.
    Busy,
    /// The call waited in the queue past its caller's patience and never ran.
    Queued,
    /// The caller stopped waiting.
    Timeout,
    /// The worker has ended.
    Stopped,
    /// The job crashed the worker thread (a bug; the next job works).
    Crashed,
    /// No such plugin is loaded.
    NoPlugin,
    /// The call is not offered by this plugin (a Lua script without a `view`, ...).
    Unsupported,
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::Plugin(e) => write!(f, "the plugin answered with an error: {}", e.message),
            CallError::OutOfFuel => f.write_str("the plugin used up its computing budget"),
            CallError::TimeLimit => f.write_str("the plugin ran past its time limit"),
            CallError::OutOfMemory => f.write_str("the plugin wanted more memory than allowed"),
            CallError::Trap(t) => write!(f, "the plugin trapped: {t}"),
            CallError::Invalid(p) => write!(f, "the plugin's answer was refused: {p}"),
            CallError::TooLarge => f.write_str("too large"),
            CallError::Busy => f.write_str("the plugin worker is busy"),
            CallError::Queued => f.write_str("the call waited too long and was dropped"),
            CallError::Timeout => f.write_str("no answer in time"),
            CallError::Stopped => f.write_str("the plugin worker has stopped"),
            CallError::Crashed => f.write_str("the plugin worker crashed on this call"),
            CallError::NoPlugin => f.write_str("no such plugin"),
            CallError::Unsupported => f.write_str("the plugin does not offer this call"),
        }
    }
}

impl std::error::Error for CallError {}

pub type CallResult<T> = Result<T, CallError>;

/// The entry points of a plugin, the same for WebAssembly and Lua (the world `plugin` of
/// `wit/patina-plugin.wit`). A guest keeps its host access (a [`Gated`](crate::gate::Gated))
/// from its construction; each method runs under the limits of its implementation.
///
/// The methods may be called from the worker thread only; the guest need not be `Sync`.
pub trait Guest: Send {
    /// Once, after loading: the plugin registers its contributions (`docks.register`).
    fn init(&mut self) -> CallResult<()>;
    fn on_event(&mut self, event: &Event) -> CallResult<()>;
    /// `id` is the command id without the plugin prefix.
    fn on_command(&mut self, id: &str, args: &[(String, String)]) -> CallResult<()>;
    /// A command that a plugin started with `commands.run`: no action of the user stands behind
    /// it, so it is not `interactive` (see `Gated::open_view`).
    fn on_plugin_command(&mut self, _id: &str, _args: &[(String, String)]) -> CallResult<()> {
        Err(CallError::Unsupported)
    }
    fn on_ui(&mut self, view: &str, event: &UiEvent) -> CallResult<()>;
    fn view(&mut self, id: &str, size: ViewSize) -> CallResult<TreeChange>;
    fn pane(&mut self, kind: &str, pane: u64, size: ViewSize) -> CallResult<TreeChange>;
    fn marks(&mut self, text: &str) -> CallResult<Vec<Mark>>;
    fn hover(&mut self, id: &str, ctx: &HoverCtx) -> CallResult<Card>;
    fn settings_changed(&mut self, key: &str, value: &Value) -> CallResult<()>;
}

/// One call to a guest, as data (what the app sends through the runtime).
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Init,
    Event(Event),
    Command {
        id: String,
        args: Vec<(String, String)>,
    },
    /// A command that a plugin ran with `commands.run` (its own or another's).
    PluginCommand {
        id: String,
        args: Vec<(String, String)>,
    },
    Ui {
        view: String,
        event: UiEvent,
    },
    View {
        id: String,
        size: ViewSize,
    },
    Pane {
        kind: String,
        pane: u64,
        size: ViewSize,
    },
    Marks(String),
    Hover {
        id: String,
        ctx: HoverCtx,
    },
    SettingsChanged {
        key: String,
        value: Value,
    },
}

/// The answer to a [`Call`], checked.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Done,
    Tree(TreeChange),
    Marks(Vec<Mark>),
    Card(Card),
}

impl Call {
    /// The size of what the call carries (the input limit).
    fn input_len(&self) -> usize {
        match self {
            Call::Event(e) => e.data.len() + e.kind.len(),
            Call::Marks(t) => t.len(),
            Call::Hover { ctx, .. } => ctx.text.len() + ctx.data.as_ref().map_or(0, String::len),
            Call::Ui {
                event: UiEvent::Change(c),
                ..
            } => c.value.len(),
            Call::Command { args, .. } | Call::PluginCommand { args, .. } => {
                args.iter().map(|(k, v)| k.len() + v.len()).sum()
            }
            Call::SettingsChanged {
                value: Value::Text(t),
                ..
            } => t.len(),
            _ => 0,
        }
    }
}

/// Runs `call` on `guest` and checks the answer with [`check`]: whatever the guest is, a value
/// that breaks a rule is turned into [`CallError::Invalid`] here and goes no further.
pub fn dispatch(guest: &mut dyn Guest, call: &Call) -> CallResult<Reply> {
    if call.input_len() > crate::limits::MAX_INPUT_TEXT * 4 {
        return Err(CallError::TooLarge);
    }
    let invalid = |p: String| Err(CallError::Invalid(p));
    Ok(match call {
        Call::Init => guest.init().map(|()| Reply::Done)?,
        Call::Event(e) => guest.on_event(e).map(|()| Reply::Done)?,
        Call::Command { id, args } => guest.on_command(id, args).map(|()| Reply::Done)?,
        Call::PluginCommand { id, args } => {
            guest.on_plugin_command(id, args).map(|()| Reply::Done)?
        }
        Call::Ui { view, event } => guest.on_ui(view, event).map(|()| Reply::Done)?,
        Call::SettingsChanged { key, value } => {
            guest.settings_changed(key, value).map(|()| Reply::Done)?
        }
        Call::View { id, size } => {
            let c = guest.view(id, *size)?;
            if let Err(p) = check::check_change(&c) {
                return invalid(p);
            }
            Reply::Tree(c)
        }
        Call::Pane { kind, pane, size } => {
            let c = guest.pane(kind, *pane, *size)?;
            if let Err(p) = check::check_change(&c) {
                return invalid(p);
            }
            Reply::Tree(c)
        }
        Call::Marks(text) => {
            let m = guest.marks(text)?;
            if let Err(p) = check::check_marks(&m, text) {
                return invalid(p);
            }
            Reply::Marks(m)
        }
        Call::Hover { id, ctx } => {
            let c = guest.hover(id, ctx)?;
            if let Err(p) = check::check_card(&c) {
                return invalid(p);
            }
            Reply::Card(c)
        }
    })
}
