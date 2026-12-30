# Patina plugins

A plugin adds to Patina what only your team knows: your alarms, your hosts, your tickets, your
commands. It can put views in the sidebars, whole panes and tabs (with a terminal inside if it
wants), fields and buttons above and below a terminal, marks on terminal text, entries in menus
and the command palette, items in the top bar and the status bar, and a page in the settings.

A plugin is one of two things:

- a **WebAssembly component** (`plugin.wasm`) of the world `plugin` in
  [`wit/patina-plugin.wit`](https://github.com/chrweiss123/patina/blob/main/wit/patina-plugin.wit),
  written in Rust, JavaScript or any language that makes components, or
- a few **Lua files** (`main.lua`, optionally more), which see the same functions and get the
  same rights and limits ([Lua plugins](lua.md)).

Both run in a sandbox. There is no file, no socket, no program, no clock and no random number
unless Patina offers one as a [host function](host.md), and every host function sits behind a
[right](rights.md) the user grants, one by one, when the plugin is installed. Every single call
is checked again at run time: the user may take a right back, a policy may deny it. A trap, an
exhausted [limit](limits.md) or an answer Patina refuses ends the call, never the app.

## How it fits together

1. `plugin.toml` says who the plugin is, which [rights](rights.md) it asks for and why, which
   [dock points](docks.md) it uses with their ids, which network targets it needs and which
   settings it has.
2. Patina loads the code and calls `init`. The plugin registers what `plugin.toml` declared, no
   more and no less.
3. Patina calls the plugin when something happens: a view needs its [tree](ui-tree.md), the user
   clicks, a command runs, an [event](dock-data.md) arrives, a timer fires.
4. The plugin answers. Patina checks every answer before it draws it.

## Read next

- [Quick start](quick-start.md): a plugin in Lua, packed and installed in five minutes.
- [plugin.toml](plugin-toml.md) and [rights](rights.md): what you declare.
- [Dock points](docks.md): what you can add, one page each.
- [Examples](examples.md): `alarm-list` (Rust), a JavaScript and a Lua plugin.

Users who only want to install plugins need the handbook page
[Plugins](https://chrweiss123.github.io/patina/docs/plugins.html), not this book.
