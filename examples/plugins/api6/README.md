# Plugins of API 6

Plugins of API 6 are WebAssembly components of the world `plugin`
([`wit/patina-plugin.wit`](../../../wit/patina-plugin.wit), explained in
[docs/plugins-6-wit.md](../../../docs/plugins-6-wit.md)).

| Folder | What |
|---|---|
| `sdk` | `patina-plugin-sdk` 1.0: the bindings (`Guest`, the host interfaces) and `Ui`, a builder for UI trees |
| `componentize` | wraps the module that `cargo build` makes into a component |
| `hello` | the smallest plugin: a sidebar view, a command and a status bar item |

```sh
./build.sh hello hello.wasm      # needs the target wasm32-unknown-unknown
```

A plugin implements `Guest`, calls `export_plugin!(MyType)` and is a `cdylib`; see `hello/src/lib.rs`
and `hello/plugin.toml` (the rights it asks for). The prebuilt `hello` that the host tests load is
`testdata/plugins/hello6.wasm`; rebuild it with `./build.sh hello ../../../testdata/plugins/hello6.wasm`
after a change of the WIT file, the SDK or the example.

This workspace is separate from `../` (the SDK and examples of API 1 to 5) until the app is wired
to API 6.
