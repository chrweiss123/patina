# Saved layouts

A layout is a tab, a whole window or all windows kept under a name: its tabs, splits with
their ratios, and per pane the working directory, name and profile, plus the
tab names and tab options. Host panes keep only host, user and
[connection type](connection-types.md). A [file preview](file-preview.md) pane keeps its file (and
its host) and a plugin view pane keeps the plugin and the view; both open again as what they
were (a plugin view shows a notice while its plugin is off).

* Save one from the [command palette](command-palette.md): "Save tab as
  layout…", "Save window as layout…" or, with several windows, "Save all
  windows as layout…". The settings then show it under
  **Settings, General, Layouts & workspaces**, with the cursor in its name.
* Open one from the palette ("Open layout: …") or the menu at "+". Its tabs
  are added after the ones there are; the tabs of its other windows open in
  new windows. Host panes open disconnected and show
  "Connect"; nothing connects by itself.
* **Settings, General, Layouts & workspaces**: rename, delete (asks first), and choose what
  Patina opens **on start**: the last session (default), a start layout,
  or both (the start layout, then the other tabs of the last session). With
  both, the start layout's tabs open as saved at every start: changes in them
  are kept only by saving the layout again. Only the Patina that owns the
  [session](session.md) opens it, and not while
  [kept shells](persistent-sessions.md) come back.
* They live in `$XDG_CONFIG_HOME/patina/layouts.toml` (mode 600, written
  atomically; at most 100 layouts, 64 tabs and 256 panes each); the start
  layout is `general.on_start` and `general.start_layout` in `config.toml`.
  A layout with anything doubtful in it is left out with one notice, and the
  file is kept as `layouts.toml.bak` before Patina rewrites it.
* A pane with a profile starts that profile's program when the layout opens,
  so only use a `layouts.toml` from someone else after reading it.

```toml
version = 1                   # the file format, see Files and formats

[[layout]]
name = "Ops"
active = 0                    # the tab shown after opening

[[layout.tab]]
name = "api"                  # optional
color = "copper"              # optional: verdigris, copper, blue, red
pinned = true                 # optional; protected = true asks before closing
page = "{...}"                # the panes of the tab as one JSON text, see below
                              # (absent: one shell)

[[layout.tab]]
window = 2                    # only in layouts of several windows: 1, 2, … in order
shown = true                  # optional: the tab this window shows (else its first)
```

`page` is the JSON of a [layout page](layout-tree.md) (`"format": 1`): a tree of splits with
weights, the focused pane, and per pane `"kind": "terminal"` with its state: `cwd`, `name`,
`profile`, `excluded` and, for a host pane, `launch` (`host`, `user`, `connect` as `ssh`, `tsh`,
`mosh`, `telnet`, `telnet:2001`, `serial`). It is read strictly: a page that breaks a rule of
the layout crate, a pane that is not a terminal or a value that cleaning would change leaves
the layout out with a notice. Files of 2.x (`split` and `[[layout.tab.pane]]` tables) are not
read: their tabs have one shell.
