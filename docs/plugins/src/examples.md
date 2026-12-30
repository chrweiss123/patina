# Examples

The folder [`examples/plugins`](https://github.com/chrweiss123/patina/tree/main/examples/plugins)
in Patina's repository has the Rust SDK and example plugins, with a README that says how to build,
pack and install them. They use invented data and no real server. They are licensed under
MIT OR Apache-2.0, so a plugin built from them can have any licence.

| Example | Language | Shows |
|---|---|---|
| `alarm-list` | Rust | the template for a real plugin: invented alarms in a sidebar view and in a pane with a terminal beside it |
| a JavaScript plugin | JavaScript | a plugin built with `jco` and `componentize-js` from the same WIT file |
| a Lua plugin | Lua | the same dock points without a toolchain |

Look at the README of the folder for the exact names and the commands: they are the single place
that stays in step with the code.

## A good way in

1. Build and install `alarm-list` as in its README.
2. Read its `plugin.toml` next to [plugin.toml](plugin-toml.md) and [Rights](rights.md): each
   right has a reason, each dock point an id.
3. Change something small (a colour, a column), pack, `verify`, install over the old one.
4. Copy the folder and make it yours: change `id`, `name`, the rights and the code.
