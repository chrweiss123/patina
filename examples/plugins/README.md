# Plugins of API 7 (7.0 and 7.1): SDK and examples

Plugins of API 7 are WebAssembly components of the world `plugin`
([`wit/patina-plugin.wit`](../../wit/patina-plugin.wit), explained in
[docs/plugins/src/interface.md](../../docs/plugins/src/interface.md)), or a few Lua files
([docs/plugins/src/lua.md](../../docs/plugins/src/lua.md)). They run in a sandbox without any system
interface and can only do what the user allows with the rights confirmed at install. This
folder is a Cargo workspace of its own (not part of Patina's build); the JavaScript example has
its own `package.json`.

| Folder | What |
|---|---|
| `sdk` | `patina-plugin-sdk` 1.1 (Rust): the bindings of API 7.1 (`Guest`, the host interfaces, `env`, `files`) and `Ui`, a builder for UI trees (with `checkbox`; a `Span` has `strike`) |
| `componentize` | wraps the module that `cargo build` makes into a component |
| `hello` | the smallest plugin (Rust): a sidebar view, a command and a status bar item |
| `alarm-list` | **Rust**, invented data: an alarm list as a sidebar view (tiles, search, filter chips, a list whose items open in place and hold a button) and as a pane type with a terminal below the table, a status bar item, a pane header badge, commands with shortcuts, a settings page, l10n en and de |
| `status-counter` | **JavaScript** (jco): a counter in the status bar, a command with a toast, a setting |
| `board-71` | **Lua**, API 7.1: check boxes and struck text, several counters in one status bar item, `[docks.enabled_by]`, `docks.open_view`, `panes.host` and `commands.run` of a Patina command (`hosts.connect`, confirmed by the user), `env.now` |
| `ip-marks` | **Lua**, no build step: a mark rule for IPv4 addresses with a hover card, a command, a status bar item |

Every plugin folder has a `plugin.toml` (rights with a reason, `[docks]`, settings pages, l10n
files) and `l10n/en.ftl` and `de.ftl`. What `init` registers must be what `[docks]` declares,
and a component may import only what its rights open; `patina --plugin-tool verify` and the
tests check both.

## Rust

```sh
rustup target add wasm32-unknown-unknown
./build.sh alarm-list alarm-list.wasm      # cargo build, then componentize
cargo test                                  # the logic and the trees, natively
```

`testdata/plugins/hello7.wasm` is the prebuilt `hello` that the host tests load; rebuild it with
`./build.sh hello ../../testdata/plugins/hello7.wasm` after a change of the WIT file or the SDK.

A plugin implements `Guest`, calls `export_plugin!(MyType)` and is a `cdylib`; see
`hello/src/lib.rs`. `alarm-list` splits the same plugin into data, state (kept in the store,
because every call runs in a fresh instance), texts and trees (`view.rs`: pure functions that
the tests look at without a host).

A plugin is not told the language, and has no clock. What `init` registers carries message ids
that Patina translates; the trees carry ready text, so `alarm-list` and `ip-marks` have a
language setting of their own. `alarm-list` shows ages as text of its invented data; a plugin
that has real timestamps (a monitoring server answers with them) draws them with the node
`since`, which counts up by itself.

## JavaScript

```sh
cd status-counter
npm ci --ignore-scripts      # jco, pinned in package-lock.json
./build.sh plugin.wasm       # jco componentize, WASI switched off
```

jco puts a JavaScript engine into the component: the result is about 13 MiB. `index.js` shows
how the WIT types look in JavaScript (records, `{ tag, val }` variants, BigInt for 64-bit
numbers, a `result` that throws its error).

## Lua

`ip-marks` is `plugin.toml`, `main.lua` and the texts: pack the folder as it is. A script runs
in a fresh state for every call, so it defines functions and keeps what must live on in
`patina.store`.

## Pack, sign, check

```sh
patina --plugin-tool keygen my-key                      # my-key.key (secret), my-key.pub
cp alarm-list.wasm alarm-list/plugin.wasm               # the component next to plugin.toml
patina --plugin-tool pack alarm-list alarm-list-1.0.0.patina-plugin --key my-key.key
patina --plugin-tool verify alarm-list-1.0.0.patina-plugin
```

`pack --component <file.wasm>` takes the component from another place. The key is hybrid
(Ed25519 and ML-DSA-87); keep the `.key` file private and out of the repository. A repository
of packages is `index` and `verify` of a folder (see
[docs/plugins/src/repository.md](../../docs/plugins/src/repository.md)).

## Tests

`cargo test -p patina-plugin-host` loads `ip-marks` through the real host. The two components
are loaded by the tests that are marked `#[ignore]` because they need a build:

```sh
mkdir -p /tmp/components
./build.sh alarm-list /tmp/components/alarm-list.wasm
(cd status-counter && npm ci --ignore-scripts && ./build.sh /tmp/components/status-counter.wasm)
PATINA_EXAMPLES_WASM=/tmp/components cargo test -p patina-plugin-host --lib -- --ignored \
    --exact tests::examples::example_alarm_list
```

The app's own checks of the same two components (they pack, check imports against rights and
compare what `init` registers with `plugin.toml`) are `#[ignore]`d tests of the Patina crate:

```sh
PATINA_EXAMPLES_WASM=/tmp/components cargo test --bin patina -- --ignored \
    --exact plugin::examples_check::alarm_list      # and ::status_counter
```

CI runs all four in `checks.yml` (the first of the test parts) and packs all examples with a throwaway key
in `ci.yml`.
