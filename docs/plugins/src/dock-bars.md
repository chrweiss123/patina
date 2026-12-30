# Top bar and status bar

Items in the head bar (counters, a short state) and in the bar at the bottom of the window.
Rights: `dock.topbar` and `dock.statusbar`. `[docks]` keys: `topbar` and `statusbar`.

They work as the items of the [pane header and footer](dock-pane-bars.md): the same record, with
`bar = "top-bar"` or `bar = "status-bar"`, the same `content` (`text`, `badge`, `button`,
`counter`, `view`), the same `applies`, `default-on` and `order`, the same customise mode where
the user drags items in and out and reorders them.

```toml
[[rights]]
id = "dock.statusbar"
why = "Shows the number of open alarms."

[docks]
statusbar = ["alarms"]
```

```lua
patina.docks.register{bar_items = {{
  id = "alarms", bar = "status-bar", title = "item-alarms",
  content = {badge = {text = "3 alarms", color = "warning"}},
}}}
```

An item that needs to change after `init` uses `content = {view = "<id>"}`: Patina calls
`view(id, size)` for a small [tree](ui-tree.md), and the plugin calls `docks.refresh` when the
data changed. The room of a bar item is small; keep the tree to a badge and a text.
