# The module (other languages)

Any language that compiles to a WebAssembly core module without imports can make a Patina
plugin. The Rust SDK does all of this for you; this page is for everyone else.

## The rules

The module

- may **import nothing**: no WASI, no host functions (API 3: only the functions of its own
  [store](storage.md)),
- exports exactly these three (more exports are fine):

| Export | Type | What it does |
|---|---|---|
| `memory` | a 32-bit memory, not shared | where request and answer lie |
| `patina_alloc` | `(len: i32) -> i32` | returns the address of `len` free bytes for the request (0 if not possible) |
| `patina_call` | `(ptr: i32, len: i32) -> i64` | handles the request at `ptr` and returns where the answer lies: `(address << 32) \| length` |

One call goes like this:

1. Patina makes a fresh instance of the module.
2. It calls `patina_alloc(len)` and writes the request (UTF-8 JSON, [Calls and
   answers](calls.md)) at the address it got.
3. It calls `patina_call(ptr, len)` and reads `length` bytes of answer JSON at `address`.
4. It throws the instance away.

Since every call gets a fresh instance, memory never has to be freed: a simple bump allocator is
enough. The [limits](limits.md) per call: 128 MiB of memory, a fuel budget of 2 billion, 2
seconds, a request of at most 256 KiB and an answer of at most 256 KiB (API 3: an answer of up to
16 MiB, and a `fetched` request with large responses brings more memory, fuel and time with it).

## A minimal module in WebAssembly text

This module answers every call with `{}` (nothing to do). Save it as `minimal.wat`:

```wat
(module
  ;; 8 pages = 512 KiB: room for a request of 256 KiB after the answer and the data.
  (memory (export "memory") 8)
  ;; The answer: the two bytes "{}" at address 16.
  (data (i32.const 16) "{}")
  ;; A bump allocator: the next free byte.
  (global $next (mut i32) (i32.const 1024))
  (func (export "patina_alloc") (param $len i32) (result i32)
    (local $at i32)
    (local.set $at (global.get $next))
    (global.set $next (i32.add (global.get $next) (local.get $len)))
    (local.get $at))
  ;; (16 << 32) | 2: the answer at address 16, two bytes long.
  (func (export "patina_call") (param $ptr i32) (param $len i32) (result i64)
    (i64.or (i64.shl (i64.const 16) (i64.const 32)) (i64.const 2))))
```

Build it with [wabt](https://github.com/WebAssembly/wabt) and pack it with a manifest that asks
for no rights:

```sh
wat2wasm minimal.wat -o plugin.wasm
mkdir minimal && cat > minimal/manifest.toml <<'EOF'
api = 2
name = "minimal"
version = "0.1.0"
author = "Your Name"
description = "Answers every call with nothing to do."
EOF
patina --plugin-tool pack minimal plugin.wasm minimal.patina-plugin
patina --check-plugin minimal.patina-plugin
```

The check prints `module: loaded`: the module passed the rules above.

## Tips for other languages

- Build for `wasm32-unknown-unknown` (or the equivalent "freestanding" target). A WASI target
  imports functions and is refused.
- Many toolchains add imports for panics, logging or time even if you do not use them. Look at
  the imports of your module (for example with `wasm-objdump -x plugin.wasm`) and remove them.
- Keep the module small: Patina compiles it when it loads.
- Read the request as JSON and ignore members you do not know; answer with JSON.
