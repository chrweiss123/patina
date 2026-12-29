# alarm-list: a template for a real plugin (API 4)

`alarm-list` shows the open alarms of a monitoring server in a sidebar and lets the user filter
them in a second sidebar. It is the example to copy when you write a plugin for your own system:
a large JSON answer from a server, a list with filters, background polling, and everything the
user sets up kept across restarts. `alarms.example.com` stands for your server.

**Shows:** a timer that polls, a request with a token, gzip and the manifest's larger limits,
the key-value store, a header element with coloured counters, notices, a sidebar with tiles
and a table (columns, sorting, a filter field, groups, badges and colours, rows that unfold
their details and row actions), a second sidebar with a form
(a filter editor with a list of rules, an eye and an invert toggle per rule), sidebar actions
(`open_host`, `input`, `command`, `open_panel`), export and import through Patina's file
dialog, and what API 4 adds to Patina's interface: an entry in the header bar, a card on host
names and a context menu entry on host names.
**Rights:** `network` (with its server), `panel`, `status`, `palette`, `status.bar`,
`hover.host` (off until the user ticks it in the install review; with it and `network` the
plugin is marked [powerful](../rights.md#powerful-plugins)), `menu.host`. API 3 and later
requests carry the time and the time zone, and the store needs no right.

## The manifest

```toml
{{#include ../../../../examples/plugins/alarm-list/manifest.toml}}
```

- `timer_min_interval = 15`: the plugin's timers may not tick more often (the settings field
  `interval` keeps the user within it, and the code clamps it as well).
- `[network]`: one server, answers up to 32 MiB (the default would be 16), 90 seconds per
  request. All of it is part of the network right: the user confirms it once at install.
- `[secret]`: the API token, kept in the keyring and added by Patina; the plugin never sees it.
- One `[[command]]` (`refresh`, "fetch now"), one `[[menu]]` on host names, two `[[panel]]`s
  and four settings fields: the
  path of the list, the poll interval, the ssh user for "Open host" and the command template
  for "Command to input".

## The source files

| File | What it holds | What you change |
|---|---|---|
| `src/alarms.rs` | the server's answer (`Wire`, `Alarm`, `Severity`) and the cache kept in the store | the fields and levels of your system |
| `src/filters.rs` | the filter set, its rules, the editor form, export and import | the fields a rule can look at |
| `src/view.rs` | the tiles and the table, the filter sidebar, the header element, the header bar entry, the card, the notice | columns, colours, texts |
| `src/lib.rs` | the flow: which call does what, the store keys | `SERVER`, `PATH` |
| `src/tests.rs` | the handler as Patina calls it, with JSON | your own cases |

## Walk-through

**Polling.** Patina sends `start` once after loading. The plugin answers it, a tick of its
timer `poll` and its palette command `refresh` all the same way: one request.

```rust
Call::Start | Call::Timer(TIMER) | Call::Command(REFRESH) => fetch(request),
```

An answer that asks for requests may hold nothing else, so the timer is (re)started in the
answer to the `fetched` call that follows. It sends the timer every time: the same interval
keeps its schedule, a new interval from the settings takes effect at once.

```rust
Response::actions(actions).timer(TIMER, interval(request))
```

**A large answer.** Patina asks the server for gzip and unpacks the answer; the plugin gets
plain JSON of up to 32 MiB (the manifest's `max_response_mib`). A request of more than 256 KiB
gives the plugin more memory and time in proportion, so a list of a megabyte or more is parsed
whole into typed structs (`alarms::parse`). Parse into your own structs, not into
`serde_json::Value`: it needs far less memory, and serde skips the fields you do not name.

**The store.** The `fetched` call keeps the list in the store (`cache`), together with the
time it was fetched or why the fetch failed. A failed fetch keeps the alarms of the last one,
so the sidebar and the header still show something. The ids of the open critical alarms go to
`seen`, so the notice names only alarms that are new, also after a restart of Patina. The
filters are kept under `filters`.

**Header, header bar and notice.** The answer to `fetched` sets the plugin's element in the
header (the critical and the major alarms the filters let through as counters in red and
orange, the tooltip says which is which, a click opens the sidebar), its entry in the header
bar (when the list was fetched, or that the fetch failed, with the reason in the tooltip) and
shows a notice for new critical alarms with a button that opens the list. The header belongs
to the right `status`, the header bar entry to `status.bar`, notices need no right.

**The sidebar `alarms`** opens from the store, without asking the server. It is a table that
Patina sorts (a click on a column title; severity and age sort by number through `Cell::sort`),
filters (the field above it, while the user types), groups (one group per severity, in the
order the rows come) and scrolls: only the rows in view are drawn, so thousands of rows are
fine. Above it, a tile per severity counts the alarms the filters let through. The table is
`expandable(2)`: a row unfolds in place, its `detail` in two columns and its actions below. The
row actions:

- **Open host** answers with `open_host`: Patina opens a pane the way of its host picker,
  live-host protection included. Patina refuses a whole answer with an invalid host name, so
  the plugin offers the action only for names it would accept (`view::host_ok`).
- **Command to input** answers with `input`: the template from the settings with the alarm's
  `{host}`, `{source}` and `{id}`, put into the input line of the focused pane. Enter is never
  pressed. The values come from the server, so a value with anything but letters, digits and
  `.-_@:` is not put into a command at all.

"Fetch now" asks the server from the sidebar itself: the `fetched` call says `"for": "panel"`
and its answer is a new table. A sidebar's answer carries only its tree and the four sidebar
actions, never a header or a notice; that is why the background path does those.

**The sidebar `filters`** is a form. The rules are a list field with `toggle` (an eye per
rule) and `invert` (contains / does not contain); each rule is an object of a select (host,
source or text) and a text. `FilterSet::form` writes the current filters into the fields'
values, `FilterSet::from_form` reads a `form_submit` back. On "Apply" the plugin keeps the
filters and answers with two actions: `open_panel` shows the list, `header` sets the header
element for the new filters (a sidebar's answer may hold notices, the header element and
timers like any other).

**Host names in panes.** With `hover.host`, Patina asks the plugin while the pointer rests on a
host name in a pane's output; `view::card` answers with that host's open alarms from the store,
worst first (`{}` for a host without alarms). The context menu entry "Alarms of this host"
(`[[menu]]` with `on = "host"`, right `menu.host`) answers with a notice that counts them and
opens the list. Neither call may make requests, so both read the store.

**Export and import.** "Export…" answers with `Response::save_text`, "Import…" with
`Response::open_file(&["json"], …)`. Both come from a click, so the user started them; the user
picks the file in Patina's dialog, and the plugin gets a `file` call with the file's name (never
its folder) and, for an import, its text. An import checks the file's `format` and `version`
before it reads the filters, and says why it refused one.

## Adapting it

1. Copy the folder, rename the crate and the plugin (`name` in `manifest.toml`, `Cargo.toml`).
2. Put your server into `[network]`, `[secret]` and `SERVER`; set `max_response_mib` and
   `timeout` to what your largest answer needs.
3. Change `Wire` and `Alarm` in `alarms.rs` to your server's fields, and `Severity` to its
   levels.
4. Change the columns and details in `view.rs`, and the fields a filter rule can look at in
   `filters.rs`.
5. Run `cargo test` (the store works in memory there), build, pack and check the plugin.

Test data: `examples/plugins/alarm-list/fixtures/alarms.json` is a small answer in the
expected format. Patina's own test suite serves about a megabyte of such alarms with gzip from a
local HTTPS server and runs the built plugin against it, through the store and the sidebar.

## The whole source

```rust
{{#include ../../../../examples/plugins/alarm-list/src/lib.rs}}
```

```rust
{{#include ../../../../examples/plugins/alarm-list/src/alarms.rs}}
```

```rust
{{#include ../../../../examples/plugins/alarm-list/src/filters.rs}}
```

```rust
{{#include ../../../../examples/plugins/alarm-list/src/view.rs}}
```
