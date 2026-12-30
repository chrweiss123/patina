# Pane header and footer

Items above and below a pane: fields, badges, buttons, counters. They show on the panes where
their `applies` expression is true, for example `pane.is_ssh` for every ssh pane. Rights:
`dock.pane.header` and `dock.pane.footer`. `[docks]` keys: `pane_header` and `pane_footer`.

```toml
[[rights]]
id = "dock.pane.header"
why = "Shows the number of open alarms of the pane's host."

[docks]
pane_header = ["alarms"]
```

```lua
patina.docks.register{bar_items = {{
  id = "alarms", bar = "pane-header", title = "item-alarms",
  applies = "pane.is_ssh", default_on = true, order = 20,
  content = {counter = {label = "Alarms", value = 0, color = "warning"}},
}}}
```

| Field | Meaning |
|---|---|
| `id` | the item's id; unique over all four bars of the plugin |
| `bar` | `pane-header` or `pane-footer` (the item must be in the list of its own bar) |
| `title` | message id of the name shown in the customise list |
| `applies` | a [`when` expression](docks.md#applies) |
| `default-on` | whether the item shows before the user chose anything |
| `order` | position in the bar: smaller first, then by plugin and id |
| `content` | what it shows (below) |

## Content

One of:

| Content | What it shows |
|---|---|
| `text` | a short text |
| `badge` | a text with a colour |
| `button` | a button with a label that runs one of the plugin's commands (`command`) |
| `counter` | a label with a number and a colour |
| `view` | the [tree](ui-tree.md) the plugin answers for this item's id when Patina calls `view` |

A button runs a command; it runs no code of its own, and the command goes through the rights
check. Give the user the way to a larger view with a button that opens a
[sidebar view](dock-sidebar.md) or a [pane](dock-pane.md).

Update a `view` with `docks.refresh(id)` ([right](rights.md) `dock.refresh`). Update a `counter`
by publishing on the channel that has the item's id as its name: `events.publish("alarms", "7")`
([right](rights.md) `events.publish`). The text is a whole number, or a small JSON object with a
colour: `{"value": 7, "color": "danger"}`. The colours are `default`, `dim`, `accent`, `success`,
`warning`, `danger`, `info`, `yellow`, `orange`, `purple`; anything else (a fraction, a text of
more than 256 characters, a colour that is not one of these) is ignored and the counter keeps
what it shows. Only the plugin itself can set its own counters.

## The user decides

The user arranges the bars in customise mode: items from all plugins and Patina's own features
are dragged in, reordered and out again. `default-on` and `order` are only the start. An item
the user took out stays out; an item of a plugin that is switched off keeps its place for when it
comes back. The item is shown only where `applies` is true.
