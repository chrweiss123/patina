# Pane types

A pane type is a whole pane or tab that the plugin draws, in place of a terminal. With
`embeds-terminal` it holds a terminal as well: the tree is drawn above a live shell.
Right: `dock.pane`. `[docks]` key: `pane`.

```toml
[[rights]]
id = "dock.pane"
why = "Opens the alarm board in a pane."

[docks]
pane = ["board"]
command = ["open-board"]       # the command that opens it, see below
```

```lua
patina.docks.register{
  pane_types = {{kind = "board", title = "pane-board", embeds_terminal = true,
                 opens_with = "open-board"}},
  commands   = {{id = "open-board", title = "cmd-open-board"}},
}
```

| Field | Meaning |
|---|---|
| `kind` | the pane type's id |
| `title` | message id of its title |
| `embeds-terminal` | the pane also holds a terminal |
| `opens-with` | optional: the id of one of the plugin's own [commands](dock-commands.md) that opens a pane of this type |

A pane of the type is opened by its `opens-with` command (from the palette, a shortcut or a
button) and is part of the saved layout.

## What Patina calls

- `pane(kind, pane, size)` returns the [UI tree](ui-tree.md) of one pane. `pane` is the pane's
  number, `size` its room: **the size comes from Patina**, whatever the user made it by
  splitting and dragging.
- `on-ui(view, event)` for what the user does in it, as in a [sidebar view](dock-sidebar.md).

## A pane with a terminal

With `embeds-terminal` the pane is a normal shell pane with the plugin's tree above it (mockup
"plugin pane with terminal"). The user drags the divider between the two; Patina keeps both at
least a few lines high. The terminal is any other terminal: it runs the user's shell (or an
`ssh` the user types), takes the keys when it has the focus, is part of broadcasts and rules,
and comes back as a shell after a restart. The plugin gets no input or output of it: it reads
or types into it only through `pane.read`, `pane.selection` and `pane.send`, which the user
grants as for every other pane. The same rights are how a plugin reads or types into the
terminals of other panes.
