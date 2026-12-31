// SPDX-License-Identifier: GPL-3.0-or-later
//! Every limit of the host in one place.

use std::time::Duration;

/// Computing budget of one call (instructions, roughly): a few seconds of plugin code; the time
/// limit ends a call first.
pub const FUEL_PER_CALL: u64 = 2_000_000_000;
/// How often the clock that ends long calls ticks.
pub const TICK: Duration = Duration::from_millis(100);
/// How long one call may run, in ticks of [`TICK`].
pub const CALL_TICKS: u64 = 20;
/// The most linear memory one call may use.
pub const MEMORY_LIMIT: usize = 128 << 20;
/// Table elements one call may use.
pub const TABLE_ELEMENTS: usize = 100_000;
/// Core instances, memories and tables of one component instance (a component of a few
/// modules needs a handful).
pub const INSTANCES: usize = 16;
pub const MEMORIES: usize = 8;
pub const TABLES: usize = 8;
/// Wasm stack per call.
pub const WASM_STACK: usize = 512 << 10;
/// The largest component that is loaded.
pub const MAX_COMPONENT: usize = 16 << 20;
/// How long compiling one component may take. The compile cannot be interrupted; it runs on a
/// thread of its own (never on a worker) and a plugin that needs longer is refused. Measured: the
/// 13 MiB component of the JavaScript example (the size of one that carries a JavaScript engine)
/// takes 19 seconds on one fast core and about 5 seconds on four; the limit leaves a slow machine
/// room.
pub const COMPILE_LIMIT: Duration = Duration::from_secs(60);
/// Components that compile at the same time (one takes up to about a gigabyte); more wait.
pub const COMPILE_SLOTS: usize = 2;
/// Calls that may wait for the worker of one plugin; more are refused as busy.
pub const QUEUE: usize = 64;
/// Plugins that run at once, each on its own worker thread.
pub const MAX_WORKERS: usize = 256;
/// Stack of a worker thread.
pub const THREAD_STACK: usize = 8 << 20;

// What a plugin hands to the host, per field.
/// A key of the store or settings, a command id, a secret name.
pub const MAX_KEY: usize = 512;
/// A value of the store.
pub const MAX_VALUE: usize = 1 << 20;
/// One log line.
pub const MAX_LOG: usize = 4096;
/// A toast.
pub const MAX_TOAST: usize = 1024;
/// Text typed into a pane or put on the clipboard.
pub const MAX_SEND: usize = 64 << 10;
pub const MAX_CLIPBOARD: usize = 1 << 20;
/// Lines `read-text` may ask for.
pub const MAX_READ_LINES: u32 = 1000;
/// The body of a request, and the answer that is handed back.
pub const MAX_REQUEST_BODY: usize = 4 << 20;
pub const MAX_RESPONSE_BODY: usize = 16 << 20;
pub const MAX_HEADERS: usize = 64;
pub const MAX_PATH: usize = 2048;
pub const MAX_COMMAND_ARGS: usize = 32;
pub const MAX_EVENT_KINDS: usize = 64;
/// The file a plugin gets from, or hands to, a file dialog (7.1); the id of its request; the
/// extensions of a dialog; the file name offered in a save dialog.
pub const MAX_FILE: usize = 4 << 20;
pub const MAX_REQUEST_ID: usize = 64;
pub const MAX_FILE_EXTENSIONS: usize = 8;
pub const MAX_FILE_NAME: usize = 255;
/// The kind of the event that says the language of the interface changed (API 7.1); it needs no
/// right.
pub const LOCALE_EVENT: &str = "locale.changed";
/// The kind of the answer of a file dialog (7.1): the plugin gets it without asking, and it
/// never holds a path.
pub const FILE_EVENT: &str = "file.chosen";
/// Counters in one bar item, arguments of a card button (7.1).
pub const MAX_COUNTERS: usize = 16;
pub const MAX_BUTTON_ARGS: usize = 8;
pub const MAX_BUTTON_ARG_VALUE: usize = 1024;

// What a plugin returns, checked by `check`.
/// The text handed to `marks` and `hover`, and the data of an event.
pub const MAX_INPUT_TEXT: usize = 64 << 10;
/// Nodes of one tree (list item nodes too).
pub const MAX_NODES: usize = 100_000;
/// List items of one tree, all lists together.
pub const MAX_ITEMS: usize = 100_000;
/// How deep nodes may nest.
pub const MAX_DEPTH: usize = 24;
/// Spans of one text.
pub const MAX_SPANS: usize = 64;
/// Options of a select or multi.
pub const MAX_OPTIONS: usize = 1_000;
/// Operations of one update.
pub const MAX_PATCHES: usize = 1_000;
/// Weight of one tree or update: the bytes of all its texts, ids and keys, plus
/// [`NODE_WEIGHT`] for each node.
pub const MAX_WEIGHT: usize = 16 << 20;
pub const NODE_WEIGHT: usize = 64;
/// A node id.
pub const MAX_NODE_ID: usize = 64;
/// A list item key.
pub const MAX_ITEM_KEY: usize = 512;
/// A text of a span, label, badge, ...
pub const MAX_TEXT: usize = 8192;
/// The value of an input.
pub const MAX_INPUT_VALUE: usize = 64 << 10;
/// Marks of one `marks` call.
pub const MAX_MARKS: usize = 1_000;
/// Lines and buttons of a card.
pub const MAX_CARD_LINES: usize = 100;
pub const MAX_CARD_BUTTONS: usize = 8;
/// Items of each list of the contributions.
pub const MAX_CONTRIBUTIONS: usize = 64;
/// A title, an id of a contribution.
pub const MAX_TITLE: usize = 256;
pub const MAX_PATTERN: usize = 512;
/// Logical pixels.
pub const MAX_PIXELS: f32 = 4096.0;
pub const MAX_SPACING: f32 = 64.0;

/// Timers: at most this many per plugin, none faster than this.
pub const MAX_TIMERS: usize = 8;
pub const MIN_TIMER_MS: u32 = 1000;

// Lua scripts (`lua/`).
/// One source file of a Lua plugin, and all of them together; how many files.
pub const MAX_LUA_FILE: usize = 1 << 20;
pub const MAX_LUA_TOTAL: usize = 4 << 20;
pub const MAX_LUA_FILES: usize = 256;
/// The longest string a library function of the script makes (`rep`, `gsub`, `load`).
pub const MAX_LUA_STRING: usize = 16 << 20;
/// Steps of the pattern matcher for one call of `find`, `match`, `gmatch` or `gsub`.
pub const LUA_PATTERN_STEPS: u64 = 20_000_000;
/// The longest table `table.sort` takes.
pub const MAX_LUA_SORT: usize = 1_000_000;
/// The most elements `table.move` moves in one call.
pub const MAX_LUA_MOVE: i64 = 1_000_000;
/// Lua instructions between two looks at the budget (fuel, clock).
pub const LUA_HOOK_COUNT: u32 = 100;
/// Entries of a list the script hands over (nodes, items, options, marks ...).
pub const MAX_LUA_LIST: usize = 200_000;
/// How deep a table the script hands over may nest.
pub const MAX_LUA_DEPTH: usize = 64;
/// The longest JSON text `patina.json.decode` takes.
pub const MAX_LUA_JSON: usize = 2 << 20;
