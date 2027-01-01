# Customise the window

Four bars of the main window are made of items: the **head bar** (above the tabs' row: the
pills and buttons on the right), the **pane header** (the row above a terminal), the **pane
footer** (below it) and the **status bar** (at the bottom of the window). Every item belongs to
a module (or to Patina itself), and you choose which items stand in which bar and in which
order.

Open customise mode with the command **Customise the window** (command palette) or with the
entry of the same name at the end of the pane menu. **Esc** or **Done** leaves it.

## What you see

- **Left**: the available items, grouped by what they come from (Patina, a module, a plugin),
  with a search field. An item that is in a bar is not listed. An item that fits several bars
  (the clock for the head bar and for the status bar) is one row with the bars named at its
  right; drop it on the bar you want, or press Enter to put it into the first one. When one of
  them is in a bar the row stays for the other.
- **Middle**: the four bars as dashed drop zones, with a sample terminal between the pane header
  and footer. While you drag, the zone under the pointer shows **drop here**. A chip has the
  colour of its role (a warning is orange, an alarm red). The pane header reads "for all ssh
  panes" and the head bar "left · centre · right": the tabs stay in the centre.
- **Docks** (under the status bar): every sidebar view with its place, see below.
- **Right**: the Modules page, the same switches as Settings → Plugins & modules → Modules. Each module is one line;
  the chevron shows what it adds and what it needs. An item of a module that you switch off
  leaves the bars and the list at once and comes back in its place when the module is on again.
  Plugins are listed as cards with the dock points they use.

## Docks

Every sidebar view has a place: **Left** or **Right** dock, or, for a plugin view, a **Pane** (a
leaf of the layout, split off the focused pane) or a **Tab** of its own. The built-in panels
(runbooks, hosts, files, AI, agent, search, relay) take the left or right dock only.

- Views in the same dock are tabs: the sidebar shows a row of tabs above the open view as soon as
  two views stand at its edge. One view is open at a time per dock; the left and the right dock
  can be open together (the files at the left and the alarms at the right, as in the mockups). Each
  dock has its own close button; a click into a dock gives it the keyboard; Esc gives the keyboard
  back to the terminal and leaves both docks open. A window shows at most one plugin view at a
  time, and with both docks open each takes at most two fifths of the window.
- The files start in the left dock, everything else in the right one, until you move a view.
- The handle on the inner edge of a dock sets its width: drag it. The width is kept per side
  (240 to 1200 pixels; a small window leaves the panes their room). A double click gives the
  usual width back.
- A view that is a pane or a tab opens as that when you open it (palette, shortcut) and not in
  the sidebar; when it is open already (in any tab of the window) it is shown instead of opening
  another one; the plugin draws the same view for all places. The place of an open pane is
  kept with the session.
- Not every view has a sidebar: the clipboard history is an overlay, so it has no place.

## Moving items

| With the mouse | With the keyboard |
|---|---|
| Drag an item from the list into its bar | Pick it in the list (click, or Tab and Up/Down), **Enter** |
| Drag a chip within its bar | Pick it (Tab, Up/Down), **Left** or **Right** |
| Drag a chip out of its bar | Pick it, **Delete** |
| – | **Esc** ends a drag; **Esc** without one leaves the mode |

The three buttons under the header (Add, Move left/right, Take out) do the same. An item fits one
bar only (the bar it names in the list); a drop on another bar is refused. **Reset** brings back
the defaults of the modules and the places and widths of the docks.

## What the defaults are

They are the bars as they were before: the tunnels and automatic-rules pills, the plugins'
items, the search button, the meter, and the buttons for presentation mode and broadcast in the
head bar; user and host, Git, badges and note in the pane header. The pane footer and the status
bar start empty: Patina offers the pane size (footer), and the broadcast targets, the running
tunnels, the state of the secret sources and a clock (status bar). The clock can also stand in
the head bar; it is off by default and shows the time in the zone of the meter's clock. Plugins add their own items through
the dock points ([top bar and status bar](https://chrweiss123.github.io/patina/docs/plugins/dock-bars.html), [pane header and
footer](https://chrweiss123.github.io/patina/docs/plugins/dock-pane-bars.html)).

Some things never leave: the pills that tell the state of the pane (live, recording, shared
connection, **Telnet – unencrypted**), the pane's name and the window buttons. Presentation mode
masks the texts of the mode as everywhere; the button of a running presentation mode shows even
when you took it out of the head bar.

The pane header asks for no room when nothing is in it: take out user and host, Git, badges and
note and the terminal gets the row. A plugin's items in the pane header stand in the same row as
the pane's own items; with none of those they keep a row of their own.

## The file

The choice is kept in `bars.toml` beside `config.toml`; the places of the views and the widths
of the docks are in it too.

```toml
version = 1
top = ["tunnels:pill", "core:search", "core:meter"]
pane_header = ["core:user-host", "core:git"]
pane_footer = ["core:pane-size"]
status = ["secrets:state"]
removed = ["broadcast:button"]

[docks]
"plugin.alarm-list.alarms" = "pane"
"hosts.cockpit" = "left"

[dock_width]
left = 320
right = 480
```

`[docks]` maps a view to `left`, `right`, `pane` or `tab`; `[dock_width]` holds the width of
each dock in pixels.

An entry is `owner:item`. `removed` lists default items you took out, so they stay out. The file
is not trusted: at most 64 KiB, 64 items per bar, 256 removed ones and 128 places, one entry per
item. A width is clamped to 240–1200; one that is no whole number is dropped. An
entry with a bad id or a repeat is dropped and counted in a notice. A file with bad syntax, of
another `version` or with too many entries is not read at all: it is renamed to
`bars.toml.broken` and Patina starts with the defaults. It is written atomically with mode 600.
