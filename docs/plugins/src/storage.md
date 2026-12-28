# Storage

A plugin of API 3 has a key-value store of its own: text values under text keys that stay
between calls and across restarts of Patina. Use it for what the user set up (filters, a
selection), for a cache of the last list, or for what the plugin has seen already. It needs no
right and asks the user nothing: every plugin of API 3 has one, and only that plugin can reach
it. What one call stores, a later call reads: screen text a command got may stay there, so a
plugin with `screen.read` and `channel.publish` is marked powerful ([Rights](rights.md#powerful-plugins)).

## In Rust

The SDK has the functions in [`store`](api-reference.md):

```rust
use patina_plugin_sdk::store;

// Text values
store::set("filter", "disk")?;
let filter: Option<String> = store::get("filter")?;

// JSON values (anything serde can write and read)
store::set_json("filters", &filters)?;
let filters: Vec<Filter> = store::get_json("filters")?.unwrap_or_default();

// Keys, deleting, clearing
for key in store::keys("cache/")? { /* sorted */ }
let was_there: bool = store::delete("cache/old")?;
store::clear()?;
```

Every function returns a `Result<_, StoreError>`: `BadKey`, `BadValue`, `Full`,
`Unavailable` (a system policy turned the store off, or Patina could not use the file),
`NoMemory` or `Json`. Outside WebAssembly (your plugin's own `cargo test`) the same functions
work on a store in memory with the same limits, one per test thread.

The manifest needs `api = 3`. A module of API 1 or 2 that uses the store is refused at
install ("imports functions from the host").

## How it behaves

- **Read your writes.** A call sees its own changes at once.
- **All or nothing per call.** Patina keeps the changes of a call only if the call ends
  without a trap (a panic, running out of time or fuel). A call that fails half-way changes
  nothing.
- **Written shortly after.** Patina writes the store to disk half a second after the first
  change (with every change made until then), off the UI, and once more when it quits. A
  crash of the whole machine may lose the last half second.
- **Fast with large values.** Values are not part of the request: a plugin reads only the keys
  it asks for, so a store of many megabytes costs nothing on calls that do not read it. A value
  of a megabyte goes straight into the plugin's memory.

## Limits

Limits are there against a broken plugin filling the disk or the memory, not to keep you
small:

| What | Limit |
|---|---|
| The whole store | 16 MiB (`MAX_STORE`): keys + values + 32 bytes per entry |
| A key | 1 to 1024 bytes of UTF-8 (`MAX_STORE_KEY`) |
| A value | UTF-8 text, as large as the store allows |

A change that makes the store no larger always works, also when it is full: overwrite a large
value with a smaller one or delete keys to make room. An administrator can lower the limit (or
turn stores off) with `store_mib` in the system policy (`/etc/patina/policy.toml`,
section `[plugins]`).

## Where it is

`~/.local/share/patina/plugin-data/<plugin>/store.json` (folder mode 700, file mode 600,
written atomically). Updates of the plugin keep the store (except an update from another
publisher, a changed key or an unsigned file where a signed one was: it starts empty);
removing the plugin removes it.
An export of Patina's settings (Settings → Transfer) does not contain stores: plugin data
stays on the machine.

A store file Patina cannot read (broken, edited by hand) is kept as
`store.json.corrupt-<time>` next to it and the plugin starts with an empty store; the log says
so. A store file of a newer Patina is left alone and the store is `Unavailable` until that
Patina is back.

## Other languages

The store is five functions the module imports from module `patina` (the only imports a
module may have, and only with `api = 3`). All numbers are `i32` unless noted; pointers and
lengths describe bytes in the module's memory.

| Import | Type | Returns |
|---|---|---|
| `store_get` | `(key, key_len) -> i64` | the value as `(address << 32) \| length`, `-1` if the key is not there |
| `store_set` | `(key, key_len, value, value_len) -> i32` | `0` |
| `store_delete` | `(key, key_len) -> i32` | `1` (it was there) or `0` |
| `store_keys` | `(prefix, prefix_len) -> i64` | a JSON array of the keys, sorted, as `(address << 32) \| length` |
| `store_clear` | `() -> i32` | `0` |

Patina puts the results of `store_get` and `store_keys` into memory it gets from your
`patina_alloc` (length 0: the result is `0`, nothing is allocated). Errors are negative:
`-2` bad key, `-3` `patina_alloc` gave no memory, `-4` the value is not UTF-8, `-5` the store
is full, `-6` no store. A pointer outside the module's memory ends the call with a trap.
