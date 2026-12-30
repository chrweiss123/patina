# Sidebar views

A view in the left or right dock; the view says which (`dock = "left"` or `"right"`, right is the
default). One plugin view is open at a time, in the sidebar of the window. Right: `dock.sidebar`.
`[docks]` key: `sidebar`.

```toml
[[rights]]
id = "dock.sidebar"
why = "Adds the Alarms view."

[docks]
sidebar = ["alarms"]
```

```lua
patina.docks.register{views = {
  {id = "alarms", title = "view-alarms", icon = "bell", dock = "left", min_width = 280},
}}
```

| Field | Meaning |
|---|---|
| `id` | the view's id |
| `title` | message id of the tab title |
| `icon` | optional icon name |
| `dock` / `default-dock` | `left` or `right`: where it starts (the user may move it) |
| `min-width` | the narrowest width the view needs, 120 to 1000 logical pixels (default 280) |

## What Patina calls

- `view(id, size)` returns the [UI tree](ui-tree.md). `size` is the width and height Patina has
  for it: the **width and the height come from Patina**, the user changes them with the handle.
  A view that lays out in fractions of the room (`fill`) fits any width.
- `on-ui(view, event)` when the user clicks, types, toggles or removes something in the tree.
  The answer may be a new tree, a list of patches, or `unchanged`.
- `docks.refresh(id)` asks Patina to call `view` again (needs the right `dock.refresh`). A plugin
  with a timer or an event handler uses it to redraw after the data changed.

The same view can be shown as a sidebar, as a pane or as a tab; the plugin draws one tree for
all of them and gets the room each has. See [pane types](dock-pane.md) for a view of its own
kind.

## Example

```lua
function view(id, size)
  return ui.column{
    spacing = 6, padding = 8,
    ui.text("Open alarms", {bold = true}),
    ui.list{id = "alarms", items = alarm_items(), empty = "No alarms"},
  }
end
```

[`alarm-list`](examples.md) is a full sidebar with tiles, filter chips and a list whose items
unfold in place.
