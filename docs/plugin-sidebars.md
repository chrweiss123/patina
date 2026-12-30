# Plugin sidebars

A [plugin](plugins.md) with the right `dock.sidebar` can add **views** to the sidebars: lists of
what it knows (alarms, tickets, servers), with filters, details and buttons. The plugin describes
what a view holds; Patina draws it in its own style, with your colours and fonts.

## Sidebars

There is a sidebar at the **left** and one at the **right** edge of the window. Each holds any
number of views, **stacked as tabs**; Patina's own panels (host cockpit, runbooks, file tree ...)
are views too and live in the same places.

- **Open a view:** from its entry in the command palette (the title of the view and the name of the
  plugin), from the tab bar of a sidebar, or from a button a plugin offers.
- **Width:** drag the **handle** on the inner edge of a sidebar. The width is remembered, also after
  a restart; a double click on the handle gives the sidebar its default width again. A view says how
  narrow it may get, and the terminal keeps its room.
- **Move a view** to the other sidebar, or make it a pane or a tab, in [customise
  mode](customize.md) (**Docks**). Where you put a view is remembered.
- **Hide** a sidebar with the same entry or shortcut that opened it.

## As a pane or tab

A plugin view can also be a pane or a tab of its own, as wide and high as you like, and a plugin
can bring a **pane type** of its own, which may hold a terminal beside its view. Open one from the
palette ("Open as pane", "Open as tab"), from a plugin's button or from the small buttons in a
view's title.

- The pane has a small header with the title and a close button. Move, split, close, maximise
  and swap work as for any pane.
- The same view may be open in several places at once; they show the same content, and each
  keeps its own scroll position, selection and typed text.
- The saved [session](session.md) keeps these panes and tabs.

## Using a view

- **Lists** with rows that unfold in place, a filter field, chips to switch filters on and off,
  tiles with a number, badges and buttons. A click does what its label says.
- **Forms** (text, numbers, switches, choices) send what you did to the plugin.

What a plugin may do from a view is limited by its rights: for example it types into a terminal
only with the right `pane.send`, and then every use asks you.

## Rights and limits

A view needs the right `dock.sidebar` (a pane type `dock.pane`). You confirm it with the other
rights when you install the plugin and can take it back in **Settings → Plugins**; the policy can
deny it. The limits are there against plugins that would hang Patina: at most 100,000 nodes, 24
levels of nesting and texts of 8,192 bytes per view; a view that is wrong is refused and the plugin
gets an error.

## For plugin authors

The plugin documentation describes the [sidebar views](https://chrweiss123.github.io/patina/docs/plugins/dock-sidebar.html),
[pane types](https://chrweiss123.github.io/patina/docs/plugins/dock-pane.html) and the
[UI tree](https://chrweiss123.github.io/patina/docs/plugins/ui-tree.html).
