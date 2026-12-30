# Rust SDK

The Rust SDK `patina-plugin-sdk` has the bindings of the [WIT interface](interface.md)
(`Guest`, the host interfaces and their types), the macro `export_plugin!` and `Ui`, a builder
for [UI trees](ui-tree.md). Its full reference is generated from the source with rustdoc and
published with this book:

**[→ patina_plugin_sdk API reference](api/patina_plugin_sdk/index.html)**

The SDK lives in Patina's repository (folder `examples/plugins`); it is not published on
crates.io. Depend on it with a path or pin the Patina release whose SDK you want:

```toml
[dependencies]
patina-plugin-sdk = { git = "https://github.com/chrweiss123/patina", tag = "v3.0.0" }
```

The SDK is licensed under MIT OR Apache-2.0.

## The shape of a plugin

```rust
use patina_plugin_sdk::*;

struct Hello;

impl Guest for Hello {
    fn init() -> Result<(), Error> {
        let mut c = contributions();
        c.views.push(SidebarView {
            id: "main".into(), title: "view-main".into(), icon: None,
            default_dock: DockSide::Left, min_width: 240,
        });
        docks::register(&c)
    }
    fn view(id: String, _: ViewSize) -> Result<TreeChange, Error> {
        let mut ui = Ui::new();
        let text = ui.text("Hello from Patina");
        let root = ui.column(vec![text]);
        Ok(TreeChange::Full(ui.finish(root)))
    }
    // The other exports (on_event, on_command, on_ui, pane, marks, hover,
    // settings_changed) are implemented the same way; see the examples.
}

export_plugin!(Hello);
```

The crate is a `cdylib`. `cargo build --release --target wasm32-unknown-unknown` makes a
core module and the `componentize` tool of the examples folder wraps it into a component
(`plugin.wasm`). The README of that folder has the script.

## Other languages

Any language that produces a component of the world `plugin` works: generate bindings from
[`wit/patina-plugin.wit`](https://github.com/chrweiss123/patina/blob/main/wit/patina-plugin.wit)
(`wit-bindgen`, `jco`, `componentize-py` ...), implement the exports and ask for the rights in
`plugin.toml`. A component must not import anything outside that file.
