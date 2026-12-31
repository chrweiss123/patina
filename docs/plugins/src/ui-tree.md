# The UI tree

A view, a pane and a bar item draw a **tree** of nodes. The plugin describes it; Patina draws it
in its own style, with the colours, spacing and fonts of the user's theme. Width and height come
from Patina: a node uses `fill` shares of the room, not a fixed size, when it should adapt.

In WIT a tree is a flat list of nodes (`tree.nodes`) with child indexes and a `root`, because
WIT has no recursive types. The Rust SDK has a builder (`Ui`); in Lua you write nested tables
and the host flattens them.

## The nodes

| Node | What it is | Sends events |
|---|---|---|
| `row`, `column` | children side by side or below each other (`spacing`, `padding`, `align`, `frame`; a `row` may `wrap`) | |
| `grid` | children as cells, `columns`, optional `min-column-width` | |
| `scroll` | one child that scrolls | |
| `section` | a heading with children; `collapsible`, `open` | `toggle` |
| `spacer`, `separator` | empty room, a line | |
| `text` | styled `spans` (bold, dim, mono, small, large, `strike`, colour), `wrap`, `max-lines` | |
| `badge` | a short coloured text | |
| `chip` | a coloured label; may be `active`, `dashed`, `removable` | `click`, `remove` |
| `tile` | a label with a value, like a counter | |
| `icon` | a named icon, a size, a colour | |
| `button` | `label` and/or `icon`; style `secondary`, `primary`, `danger`; look `solid`, `soft`, `ghost` | `click` |
| `since` | a moment (unix seconds) shown as an age that counts up by itself | |
| `input` | a text field with `placeholder`, `icon`, `debounce-ms` | `change` |
| `checkbox` | (7.1) `label` and `checked`; needs an `id` | `change` (`true` or `false`) |
| `select`, `multi`, `segment` | one of, several of, or one of few options | `change` |
| `keyed-list` | a list of items by `key`; each item is a node, optionally with an expanded node | `click`, `toggle` |

Every node has an optional `id` (1 to 64 characters of `A-Za-z0-9-_.:`, unique in the tree
outside list items); a node that sends events needs one. `size` has `width` and `height`: `auto`,
`fill(1..12)` (a share of what is left), `content`, or `fixed(pixels)` (0 to 4096), and optional
minimum and maximum.

Colours are the names `default`, `dim`, `accent`, `success`, `warning`, `danger`, `info`,
`yellow`, `orange`, `purple`, never RGB. Icons are names from a fixed list.

## Events

When the user does something, Patina calls `on-ui(view, event)`:

| Event | Fields |
|---|---|
| `click` | `id`, and `item` (`list-id`, `key`) when it came from a list item |
| `remove` | the same, for a removable chip |
| `change` | the target and the new `value` (text, or the chosen option) |
| `toggle` | the target and `open` |

The answer is the new tree, patches, or `unchanged`.

## Answering cheaply

`view` answers one of:

- **the whole tree**: simple, right for small views;
- **patches**: `replace` a node by id, or `list-update` that removes, upserts and reorders the
  items of a keyed list by key, so a list of thousands of items can change one row;
- **`unchanged`**: nothing to redraw.

## What Patina checks

Before anything is drawn: the root exists, every node has exactly one parent (no cycles, no
sharing), at most 100,000 nodes and 24 levels, 64 spans per text, 1000 options per select, 1000
patches per update, texts of at most 8,192 bytes, ids of 64, keys of 512, and a total weight of 16
MiB. An answer that breaks a rule is refused as a whole and the call ends with an error.

## In Lua

```lua
ui.column{ spacing = 6, padding = 8,
  ui.row{ ui.badge("warn", "yellow"), ui.text("disk full", {bold = true}) },
  ui.button("Acknowledge", {id = "ack"}),
  ui.list{ id = "alarms", items = {
    {key = "a1", node = ui.text("link down")},
  }},
}
```

The array part of a table holds the children; the other fields are those of the WIT record.
More in [Lua plugins](lua.md#trees).
