# Saved layouts

A layout is a tab, a whole window or all windows kept under a name: its tabs, splits with
their ratios, and per pane the working directory, name and profile, plus the
tab names and tab options. Host panes keep only host, user and
[connection type](connection-types.md).

* Save one from the [command palette](command-palette.md): "Save tab as
  layout…", "Save window as layout…" or, with several windows, "Save all
  windows as layout…". The settings then show it under
  **Settings, Layouts**, with the cursor in its name.
* Open one from the palette ("Open layout: …") or the menu at "+". Its tabs
  are added after the ones there are; the tabs of its other windows open in
  new windows. Host panes open disconnected and show
  "Connect"; nothing connects by itself.
* **Settings, Layouts**: rename, delete (asks first), and choose what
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
split = "beside 0.5 pane below 0.3 pane pane"

[[layout.tab.pane]]           # one per "pane", in order
cwd = "/srv/api"

[[layout.tab.pane]]
host = "web01"
user = "admin"
connect = "ssh"               # or tsh, mosh, telnet, telnet:2001, serial

[[layout.tab.pane]]
profile = "Work"

[[layout.tab]]
window = 2                    # only in layouts of several windows: 1, 2, … in order
shown = true                  # optional: the tab this window shows (else its first)
```
