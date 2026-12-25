# Your first plugin in 15 minutes

You will write a plugin with one palette command, **Say hello**, that shows a greeting in the
header. Its text comes from a settings field the user can change. On the way you use every step
of a real plugin: manifest, code, tests, build, pack, check, install.

The finished plugin is in Patina's repository under
[`docs/plugins/tutorial/hello-plugin`](https://github.com/chrweiss123/patina/tree/main/docs/plugins/tutorial/hello-plugin);
CI builds and tests it, so the code on this page works.

## 1. Tools (2 minutes)

You need Rust (from [rustup](https://rustup.rs/)) and Patina 0.12 or newer. Add the WebAssembly
target once:

```sh
rustup target add wasm32-unknown-unknown
```

## 2. A new crate (2 minutes)

```sh
cargo new --lib hello-plugin
cd hello-plugin
```

Replace `Cargo.toml` with this:

```toml
{{#include ../tutorial/hello-plugin/Cargo.toml}}
```

- `cdylib` makes the WebAssembly module, `rlib` lets `cargo test` run the code natively.
- `patina-plugin-sdk` is the [Rust SDK](api-reference.md): the request and answer types and a
  macro for the two functions Patina calls. It lives in Patina's repository (it is not on
  crates.io); the tag pins the version.
- The release profile keeps the module small.

## 3. The manifest (3 minutes)

Create `manifest.toml` next to `Cargo.toml`. It tells Patina who the plugin is and what it
asks for:

```toml
{{#include ../tutorial/hello-plugin/manifest.toml}}
```

- `api = 2`: the plugin API version (settings fields need API 2).
- `name` is the plugin's id and folder name: `[a-z0-9][a-z0-9-]{0,39}`.
- `rights`: `palette` for the command, `status` for the hint in the header. Both start switched
  on at install; the user can take them back.
- `[[command]]`: one palette command. Its `id` is what the plugin gets when the user runs it.
- `[[setting]]`: one text field. Patina builds the plugin's settings page from it, checks every
  value and sends the saved value in every request.

The [manifest reference](manifest.md) lists every key.

## 4. The code (3 minutes)

Replace `src/lib.rs` with this:

```rust
{{#include ../tutorial/hello-plugin/src/lib.rs}}
```

- `handle` gets one request and returns one answer. `request.call()` says what Patina wants.
- `Call::Command("say-hello")` is the user running the command.
- `request.setting_text("greeting")` reads the settings field. Patina only saves valid values,
  but a plugin should still have a fallback.
- `Response::status(text, 5)` asks for a hint in the header for 5 seconds.
- `patina_plugin!(handle)` exports `patina_alloc` and `patina_call`, the two functions Patina
  calls. You never write them yourself.

## 5. Test it (1 minute)

The handler is plain Rust, so it is tested natively, without Patina:

```sh
cargo test
```

## 6. Build and pack (1 minute)

```sh
cargo build --release --target wasm32-unknown-unknown
patina --plugin-tool pack . target/wasm32-unknown-unknown/release/hello_plugin.wasm hello-plugin.patina-plugin
```

`pack` reads `manifest.toml` of the folder (`.`), checks it and the module, and writes the
plugin file. It is not signed yet: [Signing](signing.md) shows how.

## 7. Check it (1 minute)

```sh
patina --check-plugin hello-plugin.patina-plugin
```

This checks the file the way an install would and makes each call the plugin offers once,
without installing anything. The report looks like this:

```text
plugin: hello-plugin 0.1.0 (Hello)
rights: palette, status
setting: greeting “Greeting” (text, default "Hello from my first plugin")
warning: not signed
module: loaded
status: 0 action(s)
command say-hello: 1 action(s)
result: ok
```

The exit code is 0 when all is well. [Testing locally](testing.md) explains the report.

## 8. Install and run it (2 minutes)

1. In Patina open Settings (**Ctrl+Comma**) → **Plugins** → **Install from file**, enter the
   path of `hello-plugin.patina-plugin` and press **Load**.
2. The review shows the plugin, its rights and a warning that it is not signed. Tick "I trust
   this plugin" and press **Install**.
3. Open the command palette (**Ctrl+Shift+P**), type "hello" and run **Say hello**. The header
   shows "Hello from my first plugin".

## 9. Change the greeting

On the plugin's tile in Settings → Plugins press **Settings…**. The page shows the field
**Greeting** with its description. Type another text and press **Save**. Run **Say hello**
again: the new text shows.

Try an empty value: Patina says the field is required and does not save it. That is the
`required = true` of the manifest at work.

## What next

- Give your plugin [network](network.md) access, a [token](secrets.md) or more
  [settings fields](settings.md).
- [Sign](signing.md) it, so users can tell your updates from someone else's file.
- Read the [security checklist](checklist.md) before you share it.
- Look at the [example plugins](examples/index.md) for complete, tested code.
