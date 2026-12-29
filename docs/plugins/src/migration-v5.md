# Migration from API 4 to API 5

API 5 (Patina 2.3.1) gives sidebars a free layout: rows, columns and grids of texts, badges,
chips, tiles, buttons, inputs and keyed lists, and answers that send only what changed.
**You do not have to migrate:** plugins of API 1 to 4 run unchanged, and an API 5 plugin may
keep answering with the element list of API 4. Move to API 5 when you want the layout.

## Step by step

1. **The manifest:** `api = 5`. Everything an API 4 manifest may hold stays valid; no new
   right is needed (sidebars still need `panel`).
2. **Answer `open` with a tree:** `{"layout": {...}}` instead of `{"panel": [...]}`. One answer
   holds one of `panel`, `layout` and `update`. Start with a `column` of what you had: a
   `text` for each text element, a `row` of `tile`s for tiles, a `row` of `button`s for
   buttons. [Layout](layout.md#nodes)
3. **Replace a long table by a list** where the rows should look like cards: a `list` with an
   item per row (`key` = the row key), the row's cells in a `row` node, its details and actions
   in `expand`. Tables stay available as a node (`{"type": "table", ...}`) where a table fits
   better. [Lists](layout.md#lists)
4. **Handle the new events:** `click` now may carry `list` and `key` (a button in a list item),
   `remove` comes from the ✕ of a chip, `change` from an input, select, multi or segment.
   Answer them with actions, a new tree or an update. [Events](layout.md#events)
5. **Send only what changed** (optional): `{"update": [...]}` with `replace` for nodes with an
   id and a list operation (`upsert`, `remove`, `order`) for lists. Keep the keys you sent so you
   know what the sidebar shows, and answer `open` with a whole tree. [Updates](layout.md#updates)
6. **SDK 0.8** (`patina-plugin-sdk`): bump the dependency; its `API` is 5. A `match` on
   `PanelEvent::Click { id }` needs `..` now (`Click { id, .. }`), because a click may name a
   list item. Nothing else changes for a plugin that stays on API 4. The module `layout` has
   the builder: `Node::row([...])`, `Node::text("db-01").bold()`, `List::new("alarms")`,
   `Response::layout(tree)`, `Response::update(vec![...])`. [With the Rust SDK](layout.md#with-the-rust-sdk)
7. **Check it:** `patina --check-plugin` and `patina --plugin-tool pack`/`index`/`verify` know
   API 5; test your trees with `cargo test` against the JSON (as the example does). A
   repository entry of an API 5 plugin gets `min_patina` 2.3.1, so older Patina versions do
   not offer it.

## What stays

Requests, rights, limits, the store, timers, the network, forms and every action work as in
API 4. The element list of [Sidebars](panels.md) and the [building blocks](blocks.md) of API 4
keep working, also in an API 5 plugin and next to a layout in another sidebar of it.

The example [alarm-list](examples/alarm-list.md) uses API 5: a header with counts, tiles, a
search field, the filters as chips and a list of alarms that unfold their fields and buttons,
updated with only what changed.
