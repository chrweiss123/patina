# Layout (API 5)

With API 5 (Patina 2.3.1) a sidebar answer may carry a free **layout tree** instead of the
element list of API 3 and 4: rows, columns and grids that place texts, badges, chips, tiles,
buttons, inputs and keyed lists. Patina draws the tree in its own style and theme, keeps what
is the user's (typed text, open items, the scroll position) and sends what the user does back
as events. Later answers may carry **updates**: only the nodes and list items that changed.

It stays plain data: no HTML, no markup, no images, nothing loaded from the network; colours
and icons by name. The element list (`"panel"`) of [Sidebars](panels.md) keeps working for
API 5 plugins, and plugins of API 1 to 4 run unchanged (the new keys mean nothing to them).

## The answer

An API 5 answer to a `panel` call holds **one** of these keys (two of them refuse the answer):

| Key | What |
|---|---|
| `"panel": [...]` | the element list of API 3 and 4 |
| `"layout": {node}` | a whole new tree |
| `"update": [ops]` | changes to the tree the sidebar shows; without a tree shown it is refused ("update without a layout") |

Actions and timers come with any of them, as in API 4. Answer `open` with a whole `layout`.

```json
{"layout": {"type": "column", "children": [
  {"type": "text", "text": "Alarms", "bold": true},
  {"type": "list", "id": "alarms", "items": [
    {"key": "a-17", "node": {"type": "text", "text": "db-01.example.com"}}]}]}}
```

A tree that breaks a rule is refused whole, with the place in the message, and the sidebar
keeps what it showed: `layout.children[2].children[0].width: …`,
`update[1].upsert[17].node.spans[0].color: an unknown colour`.

## Nodes

Every node is an object with `type`. On every node:

- `id`: 1 to 64 bytes of `A-Za-z0-9-_.:`, unique in the tree outside list items. Inside one
  list item ids are unique within the item and may repeat in the next one (the events then
  name the item). Nodes that send events need one.
- Sizes: see [Sizes](#sizes).

**Containers**

| type | keys |
|---|---|
| `row` | `children`, `spacing` (0-64, default 8), `padding`, `align` (vertical: `start`, `center` (default), `end`), `wrap` (children flow onto further lines when the room runs out; with a `fill` spacer, what comes after it stays at the end of the line and the part before it flows), `frame` |
| `column` | `children`, `spacing` (default 8), `padding`, `align` (horizontal, default `start`), `frame` |
| `grid` | `children` (cells row by row), `columns` (1-12, default 2), `min_column_width` (40-1200: fewer columns when narrower), `spacing`, `frame` |
| `scroll` | `child` (one node), scrolled vertically |
| `section` | `title`, `children`, `collapsible`, `open` (the first state, default true), `toggle_events`; a collapsible section needs an `id` |
| `list` | see [Lists](#lists) |

`padding` is a number (every side) or `[vertical, horizontal]`, each 0-64. `frame`: `none`
(default), `card` (rounded, raised, a thin border) or `inset` (rounded, a little darker).

**Leaves**

| type | keys | events |
|---|---|---|
| `spacer` | sizes only (`"width": "fill"` pushes the rest aside) | – |
| `separator` | – (a line; a vertical one in a row) | – |
| `text` | `text`, or `spans` (1-64 of `{"text", "bold", "dim", "mono", "small", "large", "color"}`); the style keys on the node apply to `text`; `wrap`: `word` (default), `none` (one line, cut), `ellipsis` (one line, "…"); `max_lines` 1-100; `align` | – |
| `badge` | `text`, `color` | `click` with an `id` |
| `chip` | `label`, `color`, `active` (filled), `dashed` (an "add" chip), `removable` (shows ✕) | `click`; `remove` on the ✕ |
| `tile` | `label`, `value` (shown large), `color` (a dot before the label), `active`, `dim` | `click` with an `id` |
| `icon` | `name`, `color`, `size` (`small`, `normal`, `large`) | – |
| `button` | `label` (may be left out with an `icon`), `icon`, `style` (`secondary`, `primary`, `danger`), `color`, `variant` (`solid`, `soft`, `ghost`), `disabled` | `click` |
| `since` | `at` (Unix seconds), `prefix` (a space follows it), and `bold`, `dim`, `small`, `color` | – |
| `input` | `value`, `placeholder`, `icon`, `debounce_ms` (0-5000, default 300) | `change` |
| `select` | `options` (1-1000 of `{"value", "label", "color"}`), `value`, `placeholder` | `change` |
| `multi` | `options`, `value` (a list of option values; with `"tristate": true` an object `{"value": "on" or "off"}`, missing ones neutral); shown as a chip group | `change` |
| `segment` | `options` (2-12; with `color` a dot), `value` | `change` |
| `table` | a [table](panels.md) of API 4, plus the sizes | the table events |
| `form` | a [form](forms.md), plus the sizes | the form events |

- **`since`** shows the age of a moment ("12 s", "3 min", "1 h", "2 d"; German "2 T") and
  counts it up by itself while shown: once a second under a minute, else every 30 seconds.
  The tooltip shows the local date and time. No need to send a new tree for it.
- **`input`** keeps what the user typed while its id stays; a `value` replaces it only when it
  differs from the last `value` the plugin sent. So never answer a `change` by sending the
  field back.
- Tables and forms are not allowed inside list items, nor lists inside list items. Inputs are.

**Colours** (by name, light and dark theme): `default`, `dim`, `accent`, `success`, `warning`,
`danger`, `info`, `yellow`, `orange`, `purple`.

**Icons:** the [header icons](display.md#header-element) plus `refresh`, `close`, `plus`,
`chevron-down`, `terminal`, `copy`. Any other name is refused, never shown as a box.

## Sizes

`width` and `height`:

| Value | Meaning |
|---|---|
| `"fill"` | all the room left |
| `{"fill": n}` | a share of the room left, n 1-12 (two children with 1 and 2 get a third and two thirds) |
| `"content"` | as large as the content |
| a number | logical pixels, 0-4096 |

`min_width`, `max_width`, `min_height`, `max_height`: numbers 0-4096, min not above max.

Defaults: width `fill` for `row`, `column`, `grid`, `section`, `list`, `separator`, `input`,
`select`, `segment`, `multi`, `scroll`, `table` and `form`, `content` for the rest; height
`content`, except `scroll` and `list` (`fill`). Inside a vertical scroll a `fill` height
counts as `content`.

## Lists

A keyed, virtualised list: Patina builds only the items in view (and a few more), so lists of
many thousand items scroll smoothly.

```json
{"type": "list", "id": "alarms", "item_height": 56, "spacing": 6, "empty": "No alarms.",
 "items": [
   {"key": "a-17", "node": {...}, "expand": {...}, "open": false, "color": "danger"}]}
```

- `key`: 1-512 bytes, unique in the list. Events and updates name the item by it.
- `node`: what the item shows. `expand`: shown below it while the item is open; a click on the
  item (not on its buttons, chips or inputs) opens and closes it, right in Patina. `open` only
  sets the first state; afterwards the user's choice stays while the key stays.
- An item without `expand` sends `click` with the list's `id` and the item's `key`.
- `color`: a coloured stripe at the item's start. Every item is drawn as a card; an open one
  gets a highlighted border.
- `item_height` (24-400, default 56): the height of a closed item, used to place the items.
- `toggle_events`: opening and closing an item sends `toggle`.
- The scroll position, the open items and the keyboard focus stay when a tree or an update
  changes the list, as long as its id stays.

## Updates

`"update": [op, ...]`, at most 1,000 operations, applied in order. If one fails, the whole
answer is refused and the tree stays as it was. Afterwards every rule and limit of a tree is
checked again.

| Operation | What |
|---|---|
| `{"replace": {node with an id}}` | replaces the node with that id (outside list items) |
| `{"list": "alarms", "upsert": [items], "remove": ["k1"], "order": ["k3", "k1"]}` | first `remove`, then `upsert` (a known key is replaced in place and keeps its open state unless the item sets `open`; a new key is appended), then `order` if given (exactly the list's keys, each once; all orders of one update together name at most 100,000 keys) |

Patina rebuilds only what was replaced; everything else keeps its state. To send updates the
plugin must know what the sidebar shows: keep the keys you sent (the example keeps them with a
fingerprint of each item in its store) and answer `open` with a whole tree. When much changed,
a whole tree is simpler and just as good. To show new data from a timer, answer the timer with
`{"refresh_panel": {"id": "alarms"}}`: Patina sends the open sidebar a `refresh` event, and its
answer can be an update.

## Events

What the user does comes as the `event` of a `panel` call, like in API 3 and 4:

| event | keys | started by the user |
|---|---|---|
| `click` | `id`; `list` and `key` inside a list item (or for the list's own item click) | yes |
| `remove` | `id` (and `list`, `key`): the ✕ of a chip | yes |
| `change` | `id`, `value` (and `list`, `key`) | no |
| `toggle` | `id`, `open` (and `list`, `key` for a list item, then `id` is the list's id); only with `toggle_events` | no |

```json
{"event": "click", "id": "connect", "list": "alarms", "key": "a-17"}
{"event": "change", "id": "search", "value": "db-"}
```

A newer `change` of the same input (and item) replaces one that still waits, so does a newer
`toggle`; clicks and removes keep their order. Only events started by the user may answer with
`command`, `open_host`, `input`, `open_panel` and file dialogs; `copy` only after `click` or
`remove`. That is the rule of [Sidebars](panels.md#actions).

## Limits

| What | Limit |
|---|---|
| answer | 16 MiB |
| nodes of a tree, list item nodes and spans included | 100,000 |
| list items of a tree, all lists together | 100,000 |
| nesting | 24 levels |
| a text, label or value | 8,192 characters |
| spans of a text | 64 |
| options of a select or multi | 1,000; a segment 2-12 |
| update operations | 1,000 |
| grid columns | 1-12 |
| sizes | 0-4096 pixels; spacing and padding 0-64 |
| tables and forms in a tree | the limits of API 4, counted with the rest of the tree |
| weight of a tree, also after updates | 16 MiB: the bytes of its texts, ids and keys, plus 64 bytes for each part of a table or form (field, option, list entry and each value in it, column, row, cell, detail line, row action) |

A table or form is one node, so its parts count in the weight instead: a tree holds a table of
32 columns with about 7,500 short rows, or about 250,000 form fields in all.

A list item of a few lines with a grid of fields and some buttons is 30 to 40 nodes, so a list
of 2,000 such items fits easily. More than that: show the most important ones and offer a
search, as the example does. All limits: [Limits](limits.md#layout-api-5).

## Presentation mode

In presentation mode every text of a layout is masked like the
rest of the window: host names, users, addresses, tokens and the user's own patterns. A text
of several spans is masked as a whole, so a host name split across spans is masked too (then
the masked text is shown in the first span's style).

## With the Rust SDK

SDK 0.8 has the module [`layout`](api/patina_plugin_sdk/layout/index.html): `Node` with a
constructor per type and builder methods for its keys, `Span`, `Text`, `Choice`, `List`,
`Item`, `Width`, `Update`; `Response::layout` and `Response::update`; and the events in
`panel::PanelEvent` (`Click` with `list` and `key`, `Remove`, `Change`, `Toggle`).

```rust
use patina_plugin_sdk::layout::{Item, List, Node, Span, Update, Width};
use patina_plugin_sdk::panel::{Color, PanelEvent};
use patina_plugin_sdk::{Action, Call, Request, Response};

fn handle(request: &Request) -> Response {
    match (request.call(), request.panel_event()) {
        (Call::Panel("alarms"), Some(PanelEvent::Click { id, key: Some(key), .. }))
            if id == "connect" =>
        {
            Response::empty().with_actions(vec![Action::Input { text: format!("ssh {key}") }])
        }
        (Call::Panel("alarms"), Some(PanelEvent::Change { id, value, .. })) if id == "search" => {
            // Only the list changes: here the item of the one host found.
            let _ = value;
            Response::update(vec![Update::list("alarms").remove(["a-18"])])
        }
        (Call::Panel("alarms"), _) => Response::layout(tree()),
        _ => Response::empty(),
    }
}

fn tree() -> Node {
    let item = Node::row([
        Node::badge("4 · Critical", Color::Danger).width(Width::Px(100.0)),
        Node::column([
            Node::spans([Span::new("db-01.example.com").bold(), Span::new("  disk").dim()]),
            Node::text("/var is 97 % full").ellipsis(),
        ])
        .spacing(2)
        .width(Width::Fill),
        Node::since(1_767_225_600).dim().small(),
    ]);
    let open = Node::row([
        Node::button("connect", "Connect").primary(),
        Node::button("copy", "All fields"),
    ])
    .wrap();
    Node::column([
        Node::row([
            Node::text("Alarms").bold(),
            Node::spacer().width(Width::Fill),
            Node::icon_button("refresh", "refresh"),
        ]),
        Node::input("search").placeholder("Search").icon_name("search"),
        List::new("alarms")
            .item(Item::new("a-17", item).expand(open))
            .into(),
    ])
}
```

A method that does not fit the node's type (`.bold()` on a button) leaves the node as it is;
values with a range are clamped. The example [alarm-list](examples/alarm-list.md) builds a
whole sidebar this way and sends updates.
