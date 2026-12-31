# Limits

The limits keep a plugin that is wrong or hostile from hanging or exhausting Patina. They are the
same for WebAssembly and Lua. A call that exceeds one ends; the app does not.

## Per call

Every call (`init`, `view`, `on-ui`, ...) starts in a fresh instance with:

| Limit | Value |
|---|---|
| Fuel (computing budget) | 2,000,000,000 (a few seconds of plugin code) |
| Time | 5 seconds of wall-clock time, host functions included |
| Memory | 128 MiB |
| Table elements | 100,000 |
| Instances of a component | 16 |
| Calls waiting for the worker of one plugin | 64; more are refused as busy (every plugin has its own worker thread, so a slow plugin delays no other) |
| Requests of one plugin waiting for the app (toasts, published events, refreshes, pane questions) | 1,024; more fail with `unavailable` until the app has taken them (it takes 256 every 100 ms) |
| Events waiting for a plugin that is still busy with the last ones | 256, in order; more are dropped. A plugin gets its events one batch at a time, so a slow plugin only misses events itself |
| Plugins running at once | 256 |

## What a plugin hands to Patina

| What | Limit |
|---|---|
| a store key or setting key, a command id, a secret name | 512 bytes |
| a store value | 1 MiB |
| a log line | 4 KiB |
| a toast | 1 KiB |
| text typed into a pane | 64 KiB |
| text for the clipboard | 1 MiB |
| lines read from a pane | 1000 |
| a request body, a response body | 4 MiB, 16 MiB |
| request headers, a path | 64, 2 KiB |
| arguments of a command | 32 |
| event kinds subscribed | 64 |
| a custom event's data | 16 KiB |
| timers | 8, at least 1000 ms |
| toasts and clipboard copies | 10 in 10 seconds |
| custom events (publishes) | 600 in 10 seconds |
| view refreshes | 200 in 10 seconds |
| subscriptions | 20 in 10 seconds |
| changed settings | 60 in 10 seconds |
| all requests together | 700 in 10 seconds |

## What a plugin returns

| What | Limit |
|---|---|
| nodes in a tree | 100,000, 24 levels deep |
| list items in a tree | 100,000 |
| spans in a text | 64 |
| options of a select | 1000 |
| operations of one update | 1000 |
| weight of a tree or update | 16 MiB (texts, ids and keys plus 64 bytes per node) |
| a text, label or badge | 8,192 bytes |
| a node id, an item key | 64, 512 bytes |
| a size in pixels | 0 to 4096 |
| marks of one `marks` call, text handed to `marks` | 1000, 64 KiB |
| lines, buttons of a card from `hover` | 100, 8 |
| entries in one list of `register` | 64 |

The limits of each dock point (views, commands, ...) are on the [overview](docks.md#limits-per-plugin).

## The package

A component is at most 16 MiB and must compile within 60 seconds (it is compiled on a thread of its own, on all cores, never on the worker of a plugin; two components compile at the same time, the others wait their turn; the offline check and the install review use the same limit; a component with a JavaScript engine in it, 13 MiB, takes about 5 seconds on four cores), a Lua file 256 KiB, a translation file 256 KiB, an icon 64 KiB, the
whole package 24 MiB, `plugin.toml` 64 KiB. Lua sources: at most 256 files, 4 MiB together.
See [the package](package.md) and [Lua plugins](lua.md#limits).
