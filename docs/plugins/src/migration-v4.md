# Migration from API 3 to API 4

API 4 (Patina 2.2) lets a plugin add to Patina's own interface and gives sidebars and forms
more building blocks. **You do not have to migrate:** plugins of API 1 to 3 run unchanged.
Move to API 4 when you want one of its parts.

## Step by step

1. **The manifest:** `api = 4`. Everything an API 3 manifest may hold stays valid.
2. **Rights for what you add** (each one is shown in the install review and can be switched
   off; without it the plugin gets nothing of it):

   | You want | Manifest | Right |
   |---|---|---|
   | a context menu entry | `[[menu]]` with `on = "pane"`, `"selection"` or `"host"` | `menu.pane`, `menu.selection`, `menu.host` |
   | a card on host names under the pointer | – | `hover.host` |
   | badges in pane headers | – | `pane.badge` |
   | entries in the header bar beside the meter | – | `status.bar` |
   | a default shortcut for a command | `shortcut = "ctrl+alt+j"` in a `[[command]]` | `shortcut` (and `palette`) |
   | `copy` into the clipboard | – | `clipboard` |

   Each right comes with its parts and each part with its right: a `[[menu]]` without its
   right, or the right without an entry, refuses the manifest. A default shortcut needs Ctrl
   together with Shift or Alt (`ctrl+shift+…` or `ctrl+alt+…`); any other refuses the
   manifest, so a plugin cannot take keys the shell or the terminal programs use.
   [Menu entries, host cards, badges and shortcuts](extensions.md)
3. **Answer the new calls:** `menu` (a click on your entry; answer as for a command) and
   `hover` (answer `{"card": …}`, or `{}` for none). Neither may make requests: answer from
   your store or channels. With the Rust SDK: `Call::Menu(id)`, `Call::Hover(host)`,
   `Response::card`, `Response::pane_badges`, `Response::status_bar`.
4. **Use the building blocks** where they help: tiles, coloured and dimmed buttons, cell
   styles and second lines, unfolding rows, multiple choice, segments, inline fields, header
   counters, settings sections and units, the actions `open_settings`, `copy` and `publish`,
   and `target` and `live` of `open_host`. [Sidebar and form building blocks](blocks.md)
5. **SDK 0.7** (`patina-plugin-sdk`): bump the dependency; its `API` is 4. Nothing of the SDK
   changes for a plugin that stays on API 3.
6. **Check it:** `patina --check-plugin` and `patina --plugin-tool pack`/`index`/`verify` know
   API 4. A repository entry of an API 4 plugin gets `min_patina` 2.2.0, so older Patina
   versions do not offer it.

## What stays

Requests, limits, the store, timers, the network and the existing actions work as in API 3.
A sidebar of an API 3 plugin looks as before; the new keys mean nothing to it.

The example [alarm-list](examples/alarm-list.md) uses API 4: tiles, unfolding rows, header
counters, a header bar entry, a card and a menu entry on host names.
