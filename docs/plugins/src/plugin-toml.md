# plugin.toml

`plugin.toml` is the manifest, at the top of the package. Patina reads it strictly: an unknown
key, a wrong type, a value over its limit or two lists that disagree is an error, and the message
says where and what to change. `patina --plugin-tool verify` shows the same errors before you
ship.

```toml
id = "alarm-list"              # a-z, 0-9 and "-", at most 40 characters; the folder name
name = "Alarm list"
version = "1.2.0"              # X.Y.Z, nothing else
api = 7                        # or "7.1" for a plugin that needs API 7.1 (see What is new)
authors = ["Jane Doe <jane@example.org>"]   # 1 to 8
license = "MIT OR Apache-2.0"
description = "The open alarms of a monitoring server"   # one line, at most 200 characters
component = "plugin.wasm"      # or: script = "main.lua"
# modules = ["util.lua"]       # more Lua files, only with script
# icon = "icon.png"            # a PNG, at most 64 KiB

[[rights]]                     # what the plugin asks for; the user grants each one
id = "net.fetch"
why = "Reads the alarm list from the monitoring server."   # shown to the user, one line

[[rights]]
id = "dock.sidebar"
why = "Adds the Alarms view."

[net]                          # targets of net.fetch: name = "host" or "host:port"
monitoring = "monitor.example.org"

[docks]                        # what init registers, by id (without the plugin's prefix)
sidebar = ["alarms"]

[[settings]]                   # a page of the settings window (see Settings pages)
id = "general"
title = "settings-general"     # a message id of l10n/en.ftl
# [[settings.items]] ...

[l10n]
files = ["l10n/en.ftl", "l10n/de.ftl"]
```

The code is either `component` (a WebAssembly component) or `script` (Lua), never both.

## `[[rights]]`

Each right is asked once, with a `why` of at most 160 characters. The list of rights is on the
[rights page](rights.md). A right Patina does not know is an error and the message names the
closest one.

## `[docks]`

Lists of ids per [dock point](docks.md): `sidebar`, `pane`, `pane_header`, `pane_footer`, `mark`,
`hover`, `menu`, `command`, `topbar`, `statusbar`. An id is `a-z`, `0-9`, `.`, `_` and `-`, at
most 64 characters, 64 per list. The ids are those the plugin gives; Patina adds the prefix
`plugin.<id>.` itself.

These rules tie the lists together:

- A list needs its right and a right needs its list: `sidebar` needs `dock.sidebar`, `pane` needs
  `dock.pane`, and so on (`dock.pane.header`, `dock.pane.footer`, `dock.mark`, `dock.hover`,
  `dock.menu`, `dock.command`, `dock.topbar`, `dock.statusbar`). `[[settings]]` needs
  `dock.settings`, and the other way round. `net.fetch` needs a `[net]` target (or a `net_target`
  setting) and the right
  `settings` a `[[settings]]` page, both ways too. `dock.refresh` needs no list.
- When the plugin starts, Patina compares what `init` registers with `[docks]` and the settings
  pages. More, less or other ids refuse the plugin, and the message lists every difference. The
  user decided about the rights on the strength of this file, so the plugin cannot add more later.

Since 7.1 (`api = "7.1"`): `code_marks = true` for marks decided by code, and `[docks.enabled_by]`
that maps `"<kind>.<id>"` to the key of a flag setting ([details](api-71.md)). `[commands]`
has `patina`, the list of Patina commands the plugin may start (at most 16) with the right
`commands.patina`.

## `[net]`

`net.fetch` needs a `[net]` target or a `net_target` setting, and the other way round.
`net.fetch` and `[net]` belong together. Each target is `name = "host"` or `name = "host:port"`:
a lower-case DNS name, no IP address, no wildcard, no scheme, no path. Requests go over https only,
and only to targets the user approved. The plugin names a target by its `name`
([`net.fetch`](host.md#net)). At most 8 targets. Since 7.1 a target can also be an address the user
types in a [`net_target` setting](api-71.md#an-address-the-user-types).

## `[[settings]]`

A page of the settings window ([Settings pages](dock-settings.md)):

```toml
[[settings]]
id = "general"
title = "settings-general"            # message ids of l10n/en.ftl

[[settings.items]]
key = "interval"                      # a-z, 0-9, . _ -
title = "setting-interval"
help = "setting-interval-help"        # optional
kind = "integer"                      # flag, integer, number, text, choice, color, net_target, button or tree
min = 5
max = 3600
step = 5                              # optional, default 1
default = 60
applies = ""                          # optional `when` expression; empty: always
restart = false                       # optional: a change needs a restart of the plugin
```

| `kind` | Extra keys | `default` |
|---|---|---|
| `flag` | | `true` or `false` |
| `integer` | `min`, `max`, `step` | a whole number inside the bounds |
| `number` | `min`, `max`, `step` | a number inside the bounds |
| `text` | `secret`, `multiline` | a short text (empty for a `secret`) |
| `choice` | `choices = [{ value = "a", label = "msg-id", color = "success" }, ...]`, 1 to 32; `color` (7.1) is `accent`, `success`, `warning`, `danger`, `info` or `purple` | the `value` of one choice |
| `color` | | a colour name such as `"accent"` |
| `button` (7.1) | `command` (one of `[docks] command`), `label` (message id, optional) | none |
| `tree` (7.1) | | none (the plugin writes the rows, [details](api-71.md#settings-pages-with-colours-buttons-and-rows)) |
| `net_target` (7.1) | `host`, `ports`, `ip`, `private` ([details](api-71.md#an-address-the-user-types)) | `""` (the user types the address; a default address is refused) |

An extra key on the wrong kind is an error. Limits: 8 pages, 32 items each, every key unique in
the plugin.

## `[l10n]`

`files` lists `l10n/<lang>.ftl` files (`en`, `de`, `pt-br`, at most 16). `l10n/en.ftl` is
required as soon as the plugin shows anything declared by id (a dock point or a settings page).
See [Texts and translations](l10n.md).

## Limits

`plugin.toml` is at most 64 KiB, with 48 rights and 16 Lua modules. Every text is one line without
control, invisible or direction-changing characters, so a manifest cannot dress itself up in the
review.
