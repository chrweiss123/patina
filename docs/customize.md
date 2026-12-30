# Customise the window

Four bars of the main window are made of items: the **head bar** (above the tabs' row: the
pills and buttons on the right), the **pane header** (the row above a terminal), the **pane
footer** (below it) and the **status bar** (at the bottom of the window). Every item belongs to
a module (or to Patina itself), and you choose which items stand in which bar and in which
order.

Open customise mode with the command **Customise the window** (command palette, or the context
menu of a pane). **Esc** or **Done** leaves it.

## What you see

- **Left**: the available items, grouped by what they come from (Patina, a module, a plugin),
  with a search field. An item that is in a bar is not listed.
- **Middle**: the four bars as drop targets. The head bar keeps the tabs, the pane header keeps
  the pane's name; everything else is yours.
- **Right**: the Modules page, the same switches as Settings → Modules. An item of a module that
  you switch off leaves the bars and the list at once and comes back in its place when the
  module is on again.
- **Sidebars** (under the status bar): every sidebar view of a plugin with its edge of the window,
  **Left** or **Right**.

## Moving items

| With the mouse | With the keyboard |
|---|---|
| Drag an item from the list into its bar | Pick it in the list (click, or Tab and Up/Down), **Enter** |
| Drag a chip within its bar | Pick it (Tab, Up/Down), **Left** or **Right** |
| Drag a chip out of its bar | Pick it, **Delete** |
| – | **Esc** ends a drag; **Esc** without one leaves the mode |

The three buttons under the header (Add, Move left/right, Take out) do the same. An item fits one
bar only (the bar it names in the list); a drop on another bar is refused. **Reset** brings back
the defaults of the modules and the sides the plugins ask for.

## What the defaults are

They are the bars as they were before: the tunnels and automatic-rules pills, the plugins'
items, the search button, the meter, and the buttons for presentation mode and broadcast in the
head bar; user and host, Git, badges and note in the pane header. The pane footer and the status
bar start empty: Patina offers the pane size (footer), and the broadcast targets, the running
tunnels and the state of the secret sources (status bar). Plugins add their own items through
the dock points ([top bar and status bar](plugins/src/dock-bars.md), [pane header and
footer](plugins/src/dock-pane-bars.md)).

Some things never leave: the pills that tell the state of the pane (live, recording, shared
connection, **Telnet – unencrypted**), the pane's name and the window buttons. Presentation mode
masks the texts of the mode as everywhere; the button of a running presentation mode shows even
when you took it out of the head bar.

A plugin's items in the pane header stand in a row above the terminal, the pane's own items in
the row of its name.

## The file

The choice is kept in `bars.toml` beside `config.toml`; the sides of the sidebars are in it too.

```toml
version = 1
top = ["tunnels:pill", "core:search", "core:meter"]
pane_header = ["core:user-host", "core:git"]
pane_footer = ["core:pane-size"]
status = ["secrets:state"]
removed = ["broadcast:button"]

[docks]
"plugin.alarm-list.panel" = "left"
```

An entry is `owner:item`. `removed` lists default items you took out, so they stay out. The file
is not trusted: at most 64 KiB, 64 items per bar and 256 removed ones, one entry per item. An
entry with a bad id or a repeat is dropped and counted in a notice. A file with bad syntax, of
another `version` or with too many entries is not read at all: it is renamed to
`bars.toml.broken` and Patina starts with the defaults. It is written atomically with mode 600.
