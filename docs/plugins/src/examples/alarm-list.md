# alarm-list: a template for a real plugin (API 5)

`alarm-list` shows the open alarms of a monitoring server in a sidebar and lets the user filter
them in a second sidebar. It is the example to copy when you write a plugin for your own system:
a large JSON answer from a server, a list with filters, background polling, and everything the
user sets up kept across restarts. `alarms.example.com` stands for your server.

**Shows:** a timer that polls, a request with a token, gzip and the manifest's larger limits,
the key-value store, a header element with coloured counters, notices, a sidebar in the
[layout](../layout.md) of API 5 (a header with counts and an age that counts up, tiles, a
search field, the filters as chips, a keyed list of alarms that unfold their fields and
buttons in place, and answers that send only what changed), a second sidebar with a form
(a filter editor with a list of rules, an eye and an invert toggle per rule), sidebar actions
(`open_host`, `input`, `copy`, `open_settings`, `open_panel`), export and import through
Patina's file dialog, and what API 4 adds to Patina's interface: an entry in the header bar, a
card on host names and a context menu entry on host names.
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
  path of the list, the poll interval, the ssh user for "Connect" and the command template
  for "Command".

## The source files

| File | What it holds | What you change |
|---|---|---|
| `src/alarms.rs` | the server's answer (`Wire`, `Alarm`, `Severity`) and the cache kept in the store | the fields and levels of your system |
| `src/filters.rs` | the filter set, its rules, the editor form, export and import | the fields a rule can look at |
| `src/sidebar.rs` | the layout of the sidebar `alarms`, its list items and the updates (what changed since the last answer) | what an item shows, the fields, the buttons |
| `src/view.rs` | the filter sidebar, the header element, the header bar entry, the card, the notice, times | colours, texts |
| `src/lib.rs` | the flow: which call does what, the events, the store keys | `SERVER`, `PATH` |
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

The same answer holds `Action::RefreshPanel` for the sidebar `alarms`: where it is open, Patina
sends it a `refresh` event, and the plugin answers that with an `update` of what changed since
its last answer (nothing is asked while the sidebar is closed).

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
header (the emergencies, the critical and the major alarms the filters let through as
counters in purple, red and orange, the tooltip says which is which, a click opens the sidebar), its entry in the header
bar (when the list was fetched, or that the fetch failed, with the reason in the tooltip) and
shows a notice for new critical alarms with a button that opens the list. The header belongs
to the right `status`, the header bar entry to `status.bar`, notices need no right.

**The sidebar `alarms`** opens from the store, without asking the server. It is a layout tree
(`sidebar.rs`), top to bottom:

```text
column
├─ column [head]    row: "Alarms" (bold), "34 of 1,840 · updated 12 s" (dim, the age counts up),
│                   spacer, icon buttons refresh and settings; a line when the fetch failed
├─ row [tiles]      five tiles, emergency to info, the last one dimmed
├─ row [toolbar]    input [search] with a magnifier (fill), select [set] "Set: …" (content)
├─ row [chips]      wrapping: the filters in force as chips with ✕, a dashed "+ Filter",
│                   spacer, select [group] "Group: …"
└─ list [alarms]    item: badge "4 · Critical" (fixed width, the severity's colour),
                      host (bold), check (dim), "· state" (small, dim) / the message on one line,
                      the age (right)
                    unfolded: a grid of three columns (team, assignee, escalated to,
                      monitoring, site, since), buttons Connect (primary), Insert host,
                      Insert message, Command, All fields
```

Patina builds only the list items in view, so a long list scrolls smoothly; an item unfolds
and folds on a click without asking the plugin. A list item is about 35 nodes, so the plugin
lists the worst 2,000 alarms and says so when there are more (a tree may hold 100,000 nodes):
the search and the filters find the rest.

**Events.** A click on a button in an item names the item (`list`, `key`):

- **Connect** answers with `open_host`: Patina opens a pane the way of its host picker,
  live-host protection included. Patina refuses a whole answer with an invalid host name, so
  the plugin offers the button only for names it would accept (`view::host_ok`).
- **Insert host** and **Insert message** answer with `input`: the text goes into the input line
  of the focused pane; Enter is never pressed. **Command** puts the template from the settings
  there, with the alarm's `{host}`, `{source}` and `{id}`; a value with anything but letters,
  digits and `.-_@:` is not put into a command at all.
- **All fields** answers with `copy`: every field of the alarm, one per line.

The ✕ of a chip (`remove`) turns that filter off and keeps it so; "+ Filter" opens the filter
editor; the settings button answers with `open_settings`. Typing in the search field, the
filter set and the grouping come as `change` events, kept in the store under `view`.

**Only what changed.** After the tree of an `open`, the answers to these events and to
"refresh" are updates: the header, the tiles and the chips replaced, and one list operation
with the alarms that are new or changed (`upsert`), gone (`remove`) and, if needed, the new
order. To know what the sidebar shows, the plugin keeps the keys it sent with a fingerprint of
each item under `sent` in the store. When most of the list changed it sends the whole tree
again, which is just as good. The search field is never sent back, so what the user types
stays.

"Refresh" asks the server from the sidebar itself: the `fetched` call says `"for": "panel"`
and its answer is the update. A sidebar's answer carries only its tree and the sidebar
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
4. Change what an item shows and its fields in `sidebar.rs`, and the fields a filter rule can
   look at in `filters.rs`.
5. Run `cargo test` (the store works in memory there), build, pack and check the plugin.

Test data: `examples/plugins/alarm-list/fixtures/alarms.json` is a small answer in the
expected format. Patina's own test suite serves about a megabyte of such alarms with gzip from a
local HTTPS server and runs the built plugin against it, through the store and the sidebar.
The tests of the example build trees of 600 and more alarms (`view::tests::many`) and check the
updates against them.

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
{{#include ../../../../examples/plugins/alarm-list/src/sidebar.rs}}
```

```rust
{{#include ../../../../examples/plugins/alarm-list/src/view.rs}}
```
