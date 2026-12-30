// SPDX-License-Identifier: MIT OR Apache-2.0
//! The limits Patina keeps to. Patina's own tests read this file, too, and check every value
//! against its own, so the two stay equal. Patina checks everything again on its side: the
//! limits are here to help a plugin stay within them, not to be trusted.

/// The most actions one answer may hold (API 1 and 2).
pub const MAX_ACTIONS: usize = 4;
/// The most actions one answer of a plugin of API 3 or later may hold.
pub const MAX_ACTIONS_V3: usize = 64;
/// The longest text one send action may type, in bytes.
pub const MAX_SEND: usize = 4096;
/// The most hosts Patina takes from one plugin.
pub const MAX_HOSTS: usize = 1000;
/// The most snippets Patina takes from one plugin.
pub const MAX_SNIPPETS: usize = 50;
/// The most rule suggestions Patina takes from one plugin.
pub const MAX_RULE_SUGGESTIONS: usize = 8;
/// The longest status hint Patina shows, in characters.
pub const MAX_STATUS_CHARS: usize = 80;
/// The largest answer Patina reads, in bytes (API 1 and 2).
pub const MAX_OUTPUT: usize = 256 << 10;
/// The largest answer Patina reads from a plugin of API 3 or later, in bytes.
pub const MAX_OUTPUT_V3: usize = 16 << 20;
/// The largest request Patina writes, in bytes (it leaves out the largest channels first).
pub const MAX_INPUT: usize = 256 << 10;

/// The most requests one answer may ask for (API 2).
pub const MAX_FETCHES: usize = 2;
/// The plugin's calls in one exchange: the first call and its `fetched` calls. The answer to the
/// last one may not ask for requests, so there are at most two rounds of requests.
pub const MAX_ROUNDS: usize = 3;
/// The most requests one plugin makes in a minute (refused ones count too).
pub const MAX_REQUESTS_PER_MINUTE: usize = 10;
/// The same for a plugin of API 3 or later.
pub const MAX_REQUESTS_PER_MINUTE_V3: usize = 120;
/// Path and query of a request, in bytes.
pub const MAX_URL: usize = 2048;
/// The body of a POST request, in bytes.
pub const MAX_REQUEST_BODY: usize = 16 << 10;
/// The most headers a request may set.
pub const MAX_HEADERS: usize = 8;
/// The most of a response body a plugin gets, in bytes (API 2).
pub const MAX_BODY: usize = 64 << 10;
/// API 3: the most of a response body a plugin gets without asking, in bytes; the manifest may
/// ask for up to [`MAX_RESPONSE_MIB`] MiB (`[network] max_response_mib`).
pub const MAX_BODY_V3: usize = 16 << 20;
pub const MAX_RESPONSE_MIB: u32 = 64;
/// API 3: the timeouts a manifest or a request may set, in seconds ([`crate::Fetch::timeout`]).
pub const MIN_TIMEOUT_SECS: u32 = 1;
pub const MAX_TIMEOUT_SECS: u32 = 300;
/// What a plugin keeps between the rounds of one exchange (`state`), in bytes.
pub const MAX_STATE: usize = 8 << 10;

/// The largest value of a channel, as JSON, in bytes.
pub const MAX_CHANNEL_DATA: usize = 16 << 10;
/// A channel takes one value in this many seconds.
pub const PUBLISH_SECONDS: u64 = 10;

/// The largest file a plugin may save or open through Patina's dialog, in bytes (API 3; the
/// answer and request limits above apply on top).
pub const MAX_FILE: usize = 64 << 20;
/// What the `file` call gets back (`state` of a file request), in bytes (API 3).
pub const MAX_FILE_STATE: usize = 64 << 10;
/// The longest notice Patina shows, in characters (API 3).
pub const MAX_NOTICE_CHARS: usize = 200;
/// The longest label of a notice's button, in characters (API 3).
pub const MAX_LABEL_CHARS: usize = 24;
/// The longest text of a header element, in characters (API 3; the header shows the first 48,
/// the tooltip all of it).
pub const MAX_HEADER_CHARS: usize = 120;
/// The longest tooltip of a header element, in characters (API 3).
pub const MAX_TIP_CHARS: usize = 300;
/// The longest title and body of a desktop notification, in characters (API 3).
pub const MAX_NOTIFY_TITLE: usize = 60;
pub const MAX_NOTIFY_BODY: usize = 200;
/// The most counters of a header element of a plugin of API 5 (API 4: 4).
pub const MAX_COUNTERS_V5: usize = 8;
/// The longest line at the foot of a plugin's settings page, in characters (API 5).
pub const MAX_SETTINGS_FOOTER: usize = 200;
/// The most buttons of a card on a host name (API 5), and the longest label shown, in
/// characters.
pub const MAX_CARD_ACTIONS: usize = 4;
pub const MAX_CARD_ACTION_LABEL: usize = 24;
/// The shortest interval of a timer, in seconds (API 3); the manifest's `timer_min_interval` may
/// ask for a longer one.
pub const MIN_TIMER_SECS: u32 = 1;
/// The longest interval of a timer, in seconds (a year).
pub const MAX_TIMER_SECS: u32 = 31_536_000;
/// The most timers one plugin may have at a time.
pub const MAX_TIMERS: usize = 32;
/// The most a plugin's key-value store holds (API 3): keys, values and
/// [`STORE_ENTRY_COST`] per entry, in bytes. A system policy may allow less.
pub const MAX_STORE: usize = 16 << 20;
/// The longest key of the store, in bytes.
pub const MAX_STORE_KEY: usize = 1024;
/// What every entry of the store counts on top of its key and value, in bytes.
pub const STORE_ENTRY_COST: usize = 32;
/// The sidebars one manifest may declare (`[[panel]]`, API 3).
pub const MAX_PANELS: usize = 8;
/// The largest answer to a `panel` call Patina reads, in bytes (API 3).
pub const MAX_PANEL_ANSWER: usize = 16 << 20;
/// Elements of one sidebar, each badge and property of a property list counted too (rows and
/// cells of tables not counted).
pub const MAX_PANEL_ELEMENTS: usize = 10_000;
/// How deep rows and sections may nest.
pub const MAX_PANEL_DEPTH: usize = 16;
/// Rows of all tables of one sidebar together.
pub const MAX_PANEL_ROWS: usize = 100_000;
/// Columns of one table.
pub const MAX_PANEL_COLUMNS: usize = 32;
/// Characters of one text in a sidebar.
pub const MAX_PANEL_TEXT: usize = 8_192;
/// Actions of one answer to a `panel` call.
pub const MAX_PANEL_ACTIONS: usize = 8;

/// Nodes of one layout tree (API 5), list item nodes, text spans and the options of selects,
/// multis and segments counted too.
pub const MAX_LAYOUT_NODES: usize = 100_000;
/// List items of one layout tree, all lists together.
pub const MAX_LAYOUT_ITEMS: usize = 100_000;
/// How deep the nodes of a layout tree may nest (a list item's nodes are one level below the
/// list).
pub const MAX_LAYOUT_DEPTH: usize = 24;
/// Spans of one text node.
pub const MAX_LAYOUT_SPANS: usize = 64;
/// Options of a select or multi.
pub const MAX_LAYOUT_OPTIONS: usize = 1_000;
/// Options of a segment.
pub const MIN_SEGMENT_OPTIONS: usize = 2;
pub const MAX_SEGMENT_OPTIONS: usize = 12;
/// Operations of one `update`.
pub const MAX_LAYOUT_UPDATES: usize = 1_000;
/// Columns of a grid (at least 1).
pub const MAX_GRID_COLUMNS: u16 = 12;
/// The narrowest column a grid may ask for (`min_column_width`), in logical pixels.
pub const MIN_COLUMN_WIDTH: u16 = 40;
pub const MAX_COLUMN_WIDTH: u16 = 1200;
/// A size (`width`, `height`, `min_width` …) in logical pixels, at most.
pub const MAX_LAYOUT_PIXELS: u32 = 4096;
/// Spacing and padding in logical pixels, at most.
pub const MAX_LAYOUT_SPACING: u32 = 64;
/// The most lines a text may be cut to (`max_lines`).
pub const MAX_TEXT_LINES: u16 = 100;
/// The longest pause after typing before an input sends `change`, in milliseconds.
pub const MAX_DEBOUNCE_MS: u32 = 5_000;
/// The height of a closed list item (`item_height`), in logical pixels.
pub const MIN_ITEM_HEIGHT: u16 = 24;
pub const MAX_ITEM_HEIGHT: u16 = 400;
/// The weight of one layout tree, also after updates: the bytes of all its texts, ids and keys,
/// plus [`LAYOUT_PART_WEIGHT`] for each part of a table or form.
pub const MAX_LAYOUT_TEXT_BYTES: usize = 16 << 20;
/// What each part of a table or form in a layout weighs besides its texts (a form field, an
/// option, a list entry and each value in it, a table column, row, cell, detail line, row action).
pub const LAYOUT_PART_WEIGHT: usize = 64;
/// The longest key of a list item and the longest option value, in bytes.
pub const MAX_LAYOUT_KEY: usize = 512;
/// The longest id of a node, in bytes (letters, digits and `-_.:`).
pub const MAX_LAYOUT_ID: usize = 64;
/// Values one `enrich` call carries at most (API 6); an answer names at most these.
pub const MAX_ENRICH_VALUES: usize = 50;
/// Characters of an enrichment's text that Patina shows (API 6).
pub const MAX_ENRICH_TEXT: usize = 120;
