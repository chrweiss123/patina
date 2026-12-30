# plugin.toml (API 7)

Patina 3.0 reads only packages with `api = 7`. A plugin of Patina 2.x (`api` 1 to 6) is refused with "built for Patina 2.x"; it has to be
ported. Everything below is checked strictly: an unknown key, a wrong type, a value
over its limit or two lists that disagree is an error, and the message says what to fix.

```toml
id = "hello"                   # a-z, 0-9 and "-", at most 40 characters
name = "Hello"
version = "1.0.0"              # X.Y.Z, nothing else
api = 7
authors = ["The Patina authors"]   # 1 to 8
license = "MIT OR Apache-2.0"
description = "The smallest plugin of API 7"   # one line, at most 200 characters
component = "plugin.wasm"      # or: script = "main.lua"
# modules = ["util.lua"]       # more Lua files, only with script
# icon = "icon.png"            # a PNG, at most 64 KiB

[[rights]]                     # what the plugin asks for; the user grants each one
id = "dock.sidebar"
why = "Adds the Hello sidebar view."   # shown to the user, one line

[docks]                        # what init registers, by id (without the plugin's prefix)
sidebar = ["main"]

[l10n]
files = ["l10n/en.ftl", "l10n/de.ftl"]   # en.ftl is required once anything is shown
```

## Rules that tie the lists together

- Each dock point with an id list needs its right: `sidebar` needs `dock.sidebar`, `pane`
  needs `dock.pane`, and so on (`pane_header`, `pane_footer`, `mark`, `hover`, `menu`,
  `command`, `topbar`, `statusbar`). No right without its list, no list without its right.
- `[[settings]]` pages need `dock.settings`, and the other way round.
- `[net]` needs `net.fetch`, and the other way round. Each target is `name = "host[:port]"`:
  a host name, no IP address, no wildcard, no scheme, no path. Only https is used.
- A right appears once. A right that Patina does not know is an error; the message names the
  closest known one.
- When the plugin starts, Patina compares what `init` registers with `[docks]`. More, less or
  other ids than declared refuse the plugin, and the message lists every difference.

## Settings

```toml
[[settings]]
id = "general"
title = "settings-general"            # a message id in l10n/en.ftl

[[settings.items]]
key = "interval"                      # a-z, 0-9, "_" and "-"
title = "setting-interval"
help = "setting-interval-help"
kind = "integer"                      # flag, integer, number, text, choice or color
min = 5
max = 3600
default = 60
```

A default has to fit its kind and its bounds. `choices` belongs to `choice` only, `secret`
to `text` only (a secret has no default).

## Limits

plugin.toml 64 KiB, 48 rights, 8 settings pages with 32 items each, 16 Lua modules, 64 ids
per dock list. Every text is one line without hidden or direction-control characters.
`patina --plugin-tool verify` shows the same errors before you ship.
