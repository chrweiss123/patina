# Plugin sidebars

A [plugin](plugins.md) of plugin API 3 can bring its own sidebars: lists and tables of what it
knows (alarms, tickets, servers), with filters, groups, details and buttons, and editors for
its settings or filters. The plugin only describes what a sidebar holds; Patina draws it in
its own style at the right edge of the window, like the host cockpit or the runbooks.

## Opening a sidebar

- In the command palette, every sidebar of a running plugin has an entry with its title and
  "Plugin sidebar: " followed by the plugin's title. Choosing it again hides the sidebar.
- **Ctrl+Shift+Alt+G** hides a plugin sidebar that is shown, or shows the one you opened last
  (or the only one there is; with several, the palette lists them).
- A plugin's notice or header element can open one of its sidebars too.

**Width**: drag the left edge of a plugin sidebar to make it wider or narrower (the edge shows a
line under the pointer). Patina remembers the width for each plugin and sidebar, also after a
restart; a double click on the edge gives the sidebar the width its plugin prefers again (340 px
unless the plugin asks for another). It stays at least as wide as the plugin needs and leaves
the terminal at least 360 px. The built-in panels keep their width.

The sidebar takes the keyboard when it opens. **Esc** gives it back to the terminal (the
sidebar stays open), a click into the sidebar takes it again.

## Using it

- **Tables**: a click on a column's title sorts by it, a second click turns the order round.
  A filter field above the table (if the plugin offers one) narrows the rows down while you
  type; typing while the sidebar has the keyboard goes into it. Groups have a heading that
  folds them. **Up/Down**, **Page Up/Down**, **Home** and **End** choose a row; a click does
  too, and so does a right click. The selected row's details and its actions (for example
  "Connect" or "Acknowledge") show below the table; in a table whose rows unfold (plugin API
  4), the ▸ at a row's end shows them in place.
- **Tiles** and **badges** of plugins of API 4 may be clicked like buttons; a dimmed button
  does nothing.
- **Buttons** and **forms** (text, numbers, switches, choices, dates, lists with an eye and
  invert for filter rules) send what you did to the plugin; see the plugin's own description.
- **F5** or the clock button in the title reads the sidebar again.

What a plugin may do from its sidebar, only after something you did in the sidebar (opening
it, a button, a row action, submitting a form; never on a selection or while you type):

- open a pane to a host, the same way as the host picker: Patina checks the host name and
  the user again and starts ssh or tsh without a shell; the protection of live hosts applies
  to everything typed there;
- put one line into the input editor of the focused pane (the editor is switched on for it).
  It never presses Enter: nothing runs until you send it yourself, with the editor's checks;
- run one of its own palette commands, with the rights of that command;
- show another of its own sidebars;
- (API 4) open a host in a new tab or below the focused pane, and mark that pane as live (a
  plugin can add the live-host protection, never take it away);
- (API 4) open its own page in the settings, or copy a text to the clipboard (right
  "Copy text to the clipboard", `clipboard`), through the clipboard history, which keeps no
  secrets.

## As a pane or tab

A plugin sidebar can also be shown in a pane or a tab of its own, as wide and high as you
like: choose "Open “…” as pane" or "Open “…” as tab" in the command palette (there is a pair
for every sidebar of a running plugin), or the two small buttons in the sidebar's title.

- The pane has a small header with the sidebar's title, **F5**/the clock button to read it
  again and a button to close it. Drag the title to move the pane, as a terminal's name;
  split, close, maximise and swap work as for any pane.
- The same sidebar may be open in several places at once (the sidebar of each window, any
  number of panes and tabs). They all show the same content: what the plugin answers to one
  of them shows in all, an `update` of an API 5 layout too. Each keeps its own scroll
  position, selection, unfolded rows and typed filter text (in a layout: its own typed
  fields, open sections and list items). The plugin still gets one event at a time.
- A pane with a plugin sidebar has no terminal: keys go to the sidebar (only shortcuts pass;
  **Esc** gives the keyboard back to the terminal of the tab you used last),
  and it never takes part in a broadcast, search, recording or the input editor. When the
  plugin puts a line into the input editor or opens a host beside a pane, the terminal you
  used last gets it.
- The [session](session.md) keeps these panes and tabs and shows them again at the next
  start. It needs no right beyond `panel`.

## Rights and limits

Sidebars need the right "Sidebars of its own" (`panel`), which you confirm once with the other
rights when you install the plugin; nothing asks again. You can take it back in **Settings →
Plugins**; a system policy can deny it (`[plugins] deny_rights = ["panel"]` in the [system policy](policy.md#plugins)).

The limits are there only against plugins that would hang Patina: up to 100,000 rows in all
tables of a sidebar, 10,000 other elements, 16 levels of nesting and texts of up to 8,192
characters. A table only lays out the rows you can see, so thousands of rows scroll smoothly.
A sidebar the plugin describes wrongly shows the plugin's error with the place in its answer
and keeps what it showed before; repeated errors stop the plugin, as for every other call.

## Presentation mode

In [presentation mode](presentation-mode.md) everything a plugin shows in its sidebar is
masked like the rest of the window: host names, users, addresses, tokens and your own patterns.

## For plugin authors

The plugin book describes the tree, the events and the actions: chapters
[Sidebars](https://chrweiss123.github.io/patina/docs/plugins/panels.html) and
[Forms](https://chrweiss123.github.io/patina/docs/plugins/forms.html).
The free layout of plugin API 5 (rows, grids, chips, inputs, keyed lists, updates) is in
[Layout](https://chrweiss123.github.io/patina/docs/plugins/layout.html).
