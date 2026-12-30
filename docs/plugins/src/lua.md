# Lua plugins

A plugin may be a few Lua files instead of a WebAssembly component. It implements the same
[exports](interface.md), sees the same [host functions](host.md) (as the table `patina`) and gets
the same rights, limits and checks. In `plugin.toml` write `script = "main.lua"` and list more
files in `modules`.

## The engine

Lua 5.4, built from source into Patina (through `mlua`, MIT licence), locked down as below. The
loader reads text only: **no bytecode is ever loaded**, which closes the largest class of Lua
exploits. The rest of the sandbox is the list below.

## What a script can see

Only `string`, `table`, `math` and `utf8` are opened, and the script runs in a table built by the
host, not in the real globals:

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
| Fuel (2,000,000,000) | a count hook every 100 Lua instructions; library functions add their cost (pattern steps, bytes made) |
| Time (5 s) | the same hook, and the pattern matcher every 16,384 steps |
| Memory (128 MiB) | the allocator of the state refuses past it |
| Strings | `string.rep`, `gsub`, `load` stop at 16 MiB |
| Patterns | 20,000,000 matcher steps per call of `find`, `match`, `gmatch`, `gsub`; at most 200 levels |
| Tables | `table.sort` takes at most 1,000,000 entries, `table.move` moves at most 1,000,000 |
| Sources | at most 256 files, 4 MiB together; in a package a file is at most 256 KiB |

**A limit cannot be caught.** The `pcall` and `xpcall` a script sees look at the call after every
caught error: when the call is out of fuel or time, or the error is an out-of-memory error, they
raise again, and the hook raises at every tick once a limit is hit. The call ends (out of fuel,
time limit or out of memory), never the app.

## Errors

A function of `patina.*` that is refused or fails raises an **error table**
`{code = "denied", message = "..."}` (a `tostring` of it reads `patina: denied: ...`). The codes are
those of the WIT file: `denied`, `needs-approval` (the user has to answer first), `not-found`,
`invalid`, `too-large`, `unavailable`, `failed`. A script may `pcall` and look at `e.code`.
A script that raises such a table itself ends its call with that error; any other error is a
trap, which ends the call too.

## The API

The names follow the [WIT file](interface.md) in `snake_case`; a table has the fields of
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
`ui.button(label)`, `ui.since{...}`, `ui.fill(n)`, `ui.input{...}`, `ui.select{...}`, `ui.multi{...}`,
`ui.segment{...}`, `ui.list{items = ..., key = ...}`. The array part of a table holds the children;
the other fields are those of the WIT node. The host flattens the tree into the node list (parent
first, 64 levels, at most the node cap of the validator) and validates it like any other answer.
A view may also answer `ui.update{...}`, `ui.list_update{...}`, `ui.replace(node)` or
`ui.unchanged()`.

```lua
function init()
  patina.docks.register{views = {{id = "alarms", title = "view-alarms", dock = "left"}}}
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
