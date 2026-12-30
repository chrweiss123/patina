# Plugin API 6: the WIT interface

Plugins of API 6 are WebAssembly components of the world `plugin` in
[`wit/patina-plugin.wit`](https://github.com/chrweiss123/patina/blob/main/wit/patina-plugin.wit)
(package `patina:plugin@6.0.0`). The host is the crate `crates/patina-plugin-host`.

## What a plugin exports

| Export | Called when |
|---|---|
| `init` | once after loading; the plugin registers its contributions with `docks.register` |
| `on-event` | an event it subscribed to |
| `on-command` | one of its commands runs |
| `on-ui` | the user clicks, types or opens something in its tree |
| `view` / `pane` | Patina needs the tree of a sidebar view, bar item or pane |
| `marks` / `hover` | marks on terminal text, the card over a mark |
| `settings-changed` | one of its settings changed |

A tree is a flat list of nodes with child indexes (`tree.nodes`, `tree.root`); it maps one to one
to the free layout of API 5 (rows, columns, grids, texts, badges, chips, tiles, buttons, inputs,
keyed lists). An answer is the whole tree, a list of patches, or `unchanged`. Patina checks every
answer before drawing it: one parent per node, no cycles, at most 100,000 nodes and 24 levels,
size limits on texts, ids and keys, icons from a fixed list.

## What a plugin imports

Each interface has a right; a component that imports an interface whose right it did not ask for
(plugin.toml) or the user did not grant does not load. Every call is checked again.

| Interface | Right (resource) |
|---|---|
| `log` | `log` |
| `net` | `net.fetch` (target); secrets named in a request need `secrets.use` (name) and never reach the plugin |
| `store` | `store` |
| `secrets` | `secrets.use` (name), `secrets.list` |
| `panes` | `pane.read`, `pane.selection`, `pane.cwd`, `pane.send` (pane id) |
| `commands` | `commands.run` (command id) |
| `events` | `events.<kind>`, `events.publish` |
| `toast` | `ui.toast` |
| `clipboard` | `clipboard.write` |
| `settings` | `settings` (key) |
| `timer` | `timer` (at most 8 per plugin, at least 1 s; fires as `on-event` of kind `timer`, `data` = the timer id) |
| `docks` | `dock.sidebar`, `dock.pane`, `dock.pane.header`, `dock.pane.footer`, `dock.mark`, `dock.hover`, `dock.menu`, `dock.command`, `dock.topbar`, `dock.statusbar`, `dock.settings`, `dock.refresh` |

There is no WASI: no clock, files, sockets or random numbers.

## Limits per call

A fresh instance for every call. 2,000,000,000 fuel, 2 seconds of wall-clock time (a clock thread
advances the epoch), 128 MiB of memory, 100,000 table elements, 16 instances. A trap, an
exhausted budget or a refused answer ends the call, never the app.

## For the app and the Lua host

`Guest` (`guest.rs`) is what a WebAssembly component and a Lua script both implement. `HostApi`
(`api.rs`) is what the app implements; each method takes a `Permit` that only `Gated`
(`gate.rs`) can make, after `RightGate::check` said `Allow`. `Runtime` runs all guests on one
worker thread; `dispatch` validates every answer (`check.rs`) whatever the guest is.
