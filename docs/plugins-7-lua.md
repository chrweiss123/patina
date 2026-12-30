# Plugin API 7: Lua scripts

A plugin of API 7 may be a few Lua files instead of a WebAssembly component. It implements the
same exports, sees the same imports (as the table `patina`) and gets the same rights, limits and
checks. The host is `crates/patina-plugin-host/src/lua/`.

## The engine

**Lua 5.4 from source, through `mlua`** (features `lua54` and `vendored`; no `send`, `async`,
`serde` or `macros`), locked down as below. Licences: MIT (`mlua`, `lua-src`).

Why not a pure-Rust Lua? `piccolo` 0.3 is the one with a sandbox as its goal, and it was tried
first. It is not ready for plugins:

- its library has no `string.format`, `find`, `match`, `gsub`, `rep`, `byte`, `char`, no
  `tonumber`, `xpcall`, `table.insert`, `remove`, `concat`, `sort`, `load`; several functions it has
  allocate without a bound (`table.unpack(t, 1, 1e18)`);
- nothing in it limits memory: a `s = s .. s` loop allocates until the process dies, and a limit
  can only be checked between two steps of the VM;
- it is marked experimental, with breaking changes in every minor release.

Writing a standard library on top of it would have meant writing the interface that matters (the
limits) around an unfinished core. With `mlua` the allocator itself refuses past the limit, a count
hook ends runaway loops, and the part of the library that cannot be bounded from outside (the
pattern matcher) is replaced by Rust code. The price is a C interpreter in the process; the
mitigations are the whole list below, the fuzz target `lua_script_load` and the rule that **no
bytecode is ever loaded** (the loader is text-only, which closes the largest class of Lua
exploits).

## What a script can see

Only `string`, `table`, `math` and `utf8` are opened, and the script runs in a table built by the
host (`prelude.lua`), not in the real globals:

| Gone | Why |
|---|---|
| `io`, `os`, `debug`, `package`, `dofile`, `loadfile`, `loadstring`, `print`, `warn`, `collectgarbage` | files, processes, introspection, output, control of the collector |
| `coroutine` | an error raised in a coroutine could be caught where the limits cannot reach it |
| `string.dump`, `string.pack`, `string.unpack`, `string.packsize` | bytecode and binary formats |
| `math.random`, `math.randomseed` | WebAssembly plugins have no random numbers either |
| `__gc` in `setmetatable` | finalizers run with the instruction hook off |

`load(text, name, mode, env)` takes text only (at most 1 MiB, no bytecode, no reader function) and
compiles into the script's world. `require("name")` loads `name.lua` (dots are folders) from the
plugin's own files, held in memory; nothing else is ever read.

## Limits

Every call runs in a **fresh state** (as a WebAssembly call runs in a fresh instance): `main.lua`
runs again from the top, then the function of the call. Nothing lives on between calls except what
the script keeps in `patina.store`. Keep the top level of a script to definitions.

| Limit | How |
|---|---|
| Fuel (`Budget::fuel`, 2,000,000,000 by default) | a count hook every 100 Lua instructions; library functions add their cost (pattern steps, bytes made) |
| Time (`Budget::ticks` × 100 ms, 2 s) | the same hook, and the pattern matcher every 16,384 steps |
| Memory (`Budget::memory`, 128 MiB) | the allocator of the state refuses past it |
| Strings | `string.rep`, `gsub`, `load` stop at 16 MiB |
| Patterns | 20,000,000 matcher steps per call of `find`, `match`, `gmatch`, `gsub`; at most 200 levels |
| Tables | `table.sort` takes at most 1,000,000 entries, `table.move` moves at most 1,000,000 |
| Sources | at most 256 files, 1 MiB each, 4 MiB together |

**A limit cannot be caught.** The `pcall` and `xpcall` a script sees look at the call after every
caught error: when the call is out of fuel or time, or the error is an out-of-memory error, they
raise again, and the hook raises at every tick once a limit is hit. The call ends as
`CallError::OutOfFuel`, `TimeLimit` or `OutOfMemory`, never the app.

## Errors

A function of `patina.*` that is refused or fails raises an **error table**
`{code = "denied", message = "..."}` (a `tostring` of it reads `patina: denied: ...`). The codes are
those of the WIT file: `denied`, `needs-approval` (the user has to answer first), `not-found`,
`invalid`, `too-large`, `unavailable`, `failed`. A script may `pcall` and look at `e.code`.
A script that raises such a table itself ends its call with that error (`CallError::Plugin`); any
other error is a trap (`CallError::Trap`).

## The API

The names follow the WIT file (`wit/patina-plugin.wit`) in `snake_case`; a table has the fields of
the WIT record of the same name. Only the interfaces a plugin has the right for exist in `patina`;
any other one raises `{code = "denied"}` and names `plugin.toml`.

| Table | Functions |
|---|---|
| `patina.log` | `log(level, text)`, `debug`, `info`, `warn`, `error` (text) |
| `patina.net` | `fetch{target, method, path, headers, secret_headers, body}` → `{status, headers = {{name, value}, ...}, body}` |
| `patina.store` | `get(key)` → string or nil, `set(key, value)`, `delete(key)`, `keys(prefix)`, `clear()` |
| `patina.secrets` | `has(name)`, `names()` (never a value) |
| `patina.panes` | `read_text(pane, lines)`, `selection(pane)`, `cwd(pane)`, `send_text(pane, text)` |
| `patina.commands` | `run(id, {name = value})` |
| `patina.events` | `subscribe{kinds...}`, `publish(name, data)` |
| `patina.toast`, `patina.clipboard` | `show(level, text)`, `write(text)` |
| `patina.settings` | `get(key)`, `set(key, value)` (value: boolean, integer, number or string) |
| `patina.timer` | `start(id, interval_ms, repeat)`, `cancel(id)` |
| `patina.docks` | `register{views, pane_types, bar_items, marks, hovers, menu, commands, bindings, settings}` (in `init` only), `refresh(id)` |
| `patina.json` | `decode(text)` → value, or nil and a message; `encode(value)`; `null` (2 MiB, 64 levels) |

Levels are `"debug"`, `"info"`, `"warn"`, `"error"`. Each call goes through the same gate as a
WebAssembly import, with the same size limits; a refusal is the error table of the last section.

### Exports

The script defines global functions; a missing `init`, `on_event` and `settings_changed` do
nothing, a missing other one answers `Unsupported`.

| Function | Gets | Returns |
|---|---|---|
| `init()` | | nothing (it calls `patina.docks.register`) |
| `on_event(event)` | `{kind, data, pane}` | nothing |
| `on_command(id, args)` | args as `{name = value}` | nothing |
| `on_ui(view, event)` | `{kind = "click"/"remove"/"change"/"toggle", id, item = {list_id, key}, value, open}` | a tree answer or nil |
| `view(id, size)`, `pane(kind, pane, size)` | `size = {width, height}` | a tree answer |
| `marks(text)` | one row of terminal text | `{{from, to, ...style}}` |
| `hover(id, ctx)` | `{pane, text, data}` of the mark under the pointer | a card |
| `settings_changed(key, value)` | | nothing |

`from` and `to` of a mark are character positions as `string.find` gives them: first and last,
counting from 1 (the host turns them into the half-open range of the WIT file).

### Trees

`ui.row{...}`, `ui.column{...}`, `ui.grid{...}`, `ui.scroll(child)`, `ui.section{...}`, `ui.spacer{}`,
`ui.separator{}`, `ui.text("a", {bold = true})` (or spans: `ui.text{ui.span("a", {dim = true}), ...}`),
`ui.badge(text, color)`, `ui.chip{label = ...}`, `ui.tile{label, value}`, `ui.icon(name)`,
`ui.button(label)`, `ui.since{...}`, `ui.input{...}`, `ui.select{...}`, `ui.multi{...}`,
`ui.segment{...}`, `ui.list{items = ..., key = ...}`. The array part of a table holds the children;
the other fields are those of the WIT node. The host flattens the tree into the node list (parent
first, 64 levels, at most the node cap of the validator) and validates it like any other answer.
A view may also answer `ui.update{...}`, `ui.list_update{...}`, `ui.replace(node)` or
`ui.unchanged()`.

```lua
function init()
  patina.docks.register{views = {{id = "alarms", title = "Alarms", dock = "left"}}}
end

function view(id, size)
  local rows = {}
  for _, a in ipairs{"disk full", "link down"} do
    rows[#rows + 1] = ui.row{ui.badge("warn", "yellow"), ui.text(a)}
  end
  return ui.column(rows)
end
```

## More that a script should know

- `tostring` and `string.format` give no addresses (`table: 0x...` is `table`); `%p` is refused.
- `setmetatable` refuses `__gc`. A `__close` handler is allowed: it runs under the limits like any
  other code, because the hook raises through the C API of Lua and not through `mlua`, whose
  error path would run the handlers with the hook off.
- `table.insert`, `remove`, `move`, `string.rep`, `find`, `match`, `gmatch` and `gsub` are written
  by the host (so that every loop is counted); they behave as in Lua 5.4.
- Numbers: Lua 5.4 integers (64-bit) and floats; settings of kind `integer` and `number` take
  `{min, max, step}`.
- No clock and no random numbers (`os.time` does not exist), as in the WebAssembly world.
