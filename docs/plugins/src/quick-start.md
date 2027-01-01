# Quick start

A plugin that adds a view to the sidebar with a greeting counter. It is Lua, so it needs no
toolchain, only Patina.

## 1. The files

Make a folder `hello/` with three files.

`plugin.toml`:

```toml
id = "hello"
name = "Hello"
version = "1.0.0"
api = 7
authors = ["Your Name"]
license = "MIT OR Apache-2.0"
description = "A greeting counter in the sidebar"
script = "main.lua"

[[rights]]
id = "dock.sidebar"
why = "Adds the Hello view to the sidebar."

[[rights]]
id = "store"
why = "Remembers the number of greetings."

[docks]
sidebar = ["main"]

[l10n]
files = ["l10n/en.ftl"]
```

`main.lua`:

```lua
local function tree()
  local n = tonumber(patina.store.get("count")) or 0
  return ui.column{
    spacing = 8, padding = 8,
    ui.text("Hello from a plugin", {bold = true}),
    ui.text("Greetings: " .. n),
    ui.button("Say hello", {id = "greet"}),
  }
end

function init()
  patina.docks.register{views = {{id = "main", title = "view-main", dock = "left"}}}
end

function view(id, size)
  return tree()
end

function on_ui(view_id, event)
  if event.kind == "click" and event.id == "greet" then
    local n = tonumber(patina.store.get("count")) or 0
    patina.store.set("count", tostring(n + 1))
  end
  return tree()
end
```

`l10n/en.ftl`:

```text
view-main = Hello
```

The sidebar title is the *message id* `view-main`; Patina looks it up in the plugin's own
[translation files](l10n.md). What a view draws is plain text.

## 2. Pack, check, install

```sh
patina --plugin-tool keygen my-key                 # once: my-key.key (secret), my-key.pub
patina --plugin-tool pack hello hello-1.0.0.patina-plugin --key my-key.key
patina --plugin-tool verify hello-1.0.0.patina-plugin
```

`verify` reads the package like an install does (signature, hashes, manifest, that `init` can
only register what `[docks]` declares) and prints every problem. It never runs the plugin.
See [patina --plugin-tool](tool.md).

Then open **Settings → Plugins & modules → Plugins → Install from file**, choose the file and read the review: it
lists each right with your reason and a switch. Patina warns for an unsigned package, and for a
signature that is not the one it remembers for this plugin. Press **Install**. The view
**Hello** is in the sidebar list; the **Greetings** counter is kept in the plugin's store and
stays after a restart.

## 3. Change it

Edit, raise `version`, pack again, install over the old one. An update that asks for no new
right keeps your choices; one that asks for more asks you again.

## Next

- A plugin in Rust or JavaScript: the [examples](examples.md) (`alarm-list` is the template for
  a real plugin) and the [Rust SDK](api-reference.md).
- What else a plugin can add: [dock points](docks.md).
- What the tree can draw: [the UI tree](ui-tree.md).
