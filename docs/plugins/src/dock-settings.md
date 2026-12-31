# Settings pages

A plugin can have a page in the settings window. Patina builds the page from the description in
`plugin.toml`, so it has the same look, search, checks and "Reset" as Patina's own pages. Right:
`dock.settings`. The pages are `[[settings]]` in `plugin.toml`; there is no key in `[docks]`.

```toml
[[rights]]
id = "dock.settings"
why = "A page for the poll interval."

[[settings]]
id = "general"
title = "settings-general"

[[settings.items]]
key = "interval"
title = "setting-interval"
help = "setting-interval-help"
kind = "integer"
min = 5
max = 3600
step = 5
default = 60
```

The kinds are `flag`, `integer`, `number`, `text` (`secret`, `multiline`), `choice`, `color` and (7.1) `net_target`, `button` and `tree`;
every field is in [plugin.toml](plugin-toml.md#settings). All texts are message ids. Since 7.1 a
choice can have a colour, a `button` runs a command of the plugin and a `tree` shows rows the
plugin writes ([details](api-71.md#settings-pages-with-colours-buttons-and-rows)).

`init` registers the pages exactly as `plugin.toml` defines them (titles, keys, kinds, bounds
and defaults must be the same): in Rust as `settings` of the contributions, in Lua as `settings`
of `register`, with the items of a page in its `settings` list.

```lua
patina.docks.register{settings = {{
  id = "general", title = "settings-general",
  settings = {{key = "interval", title = "setting-interval", help = "setting-interval-help",
               kind = {integer = {min = 5, max = 3600, step = 5}}, default = 60}},
}}}
```

## Reading and changing a value

With the right `settings` the plugin reads and writes its own values
([`settings`](host.md#settings): `get`, `set`; boolean, integer, number or text). Patina checks
every value against the item's kind and bounds, so a plugin never sees a value its page would
not accept. When the user changes one, Patina calls `settings-changed(key, value)`. An item with
`restart = true` says the change needs the plugin to be started again.

An item's `applies` hides it where the `when` expression is false.

At most 8 pages and 32 items on a page.
