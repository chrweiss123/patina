# Plugin API 6: Lua scripts

A plugin of API 6 may be a few Lua files instead of a WebAssembly component. It implements the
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
