# Host functions

What a plugin can call. Each interface has a right; a call without it fails with `denied` and a
component that imports the interface without the right does not load. Every call is checked
again when it happens and every argument has a size limit ([limits](limits.md)). Names below
are WIT; Lua has the same as `patina.<interface>.<function>` with `_` for `-`
([Lua plugins](lua.md#the-api)).

## log

Right `log`. `log(level, message)`; levels `debug`, `info`, `warn`, `error`; a line is at most
4 KiB. Lines go to Patina's log with the plugin's name.

## net

Right `net.fetch`, resource: the target. `fetch(request)` sends an https request to a target the
user approved and returns `{status, headers, body}`.

```lua
local r = patina.net.fetch{
  target = "monitoring", method = "GET", path = "/api/alarms?state=open",
  headers = {{"Accept", "application/json"}},
  secret_headers = {{secret = "monitoring-token", header = "Authorization", prefix = "Bearer "}},
}
if r.status == 200 then local alarms = patina.json.decode(r.body) end
```

- `target` is a name of `[net]` in `plugin.toml`; `path` starts with `/`. Methods `get`, `post`,
  `put`, `delete`. At most 64 headers, 2 KiB path, 4 MiB request body, 16 MiB response.
- **Secrets**: `secret-headers` names a secret (right `secrets.use`, resource: the name), the
  header and a prefix. Patina adds the value to the request; it never reaches the plugin.
- The call waits for the answer, within the [time limit](limits.md). Without a network it fails
  with `unavailable`.

## store

Right `store`. The plugin's own key-value store, never another plugin's: `get`, `set`, `delete`,
`keys(prefix)`, `clear`. Values are bytes (Lua: strings) of at most 1 MiB, keys at most 512
bytes. Removing the plugin removes its store. Use it for anything that has to outlive a call.

## secrets

Rights `secrets.use` and `secrets.list`. `has(name)` and `names()` tell whether a secret exists.
A value is never returned: name the secret in a request instead (`net`).

## panes

Rights `pane.read`, `pane.selection`, `pane.cwd`, `pane.send`, one per function; the resource is
the pane.

| Function | Returns |
|---|---|
| `read-text(pane, lines)` | the last `lines` lines (at most 1000) of the screen and scrollback |
| `selection(pane)` | the selected text, or nothing |
| `cwd(pane)` | the working directory the program reported, or nothing (the program of the pane said it: check it before you use it) |
| `send-text(pane, text)` | types the text into the pane's program as the user would (at most 64 KiB) |

Typing into a pane is the most powerful right: by default the rights engine asks the user at
every use, and the question shows the whole text.

## commands

Right `commands.run`, resource: the command id. `run(id, args)` runs a command by id with named
arguments (at most 32). The command goes through the rights check of its own `right` too.

## events

`subscribe(kinds)` needs `events.<kind>` for each kind; `publish(name, data)` needs
`events.publish`. See [Data channels and events](dock-data.md).

## toast

Right `ui.toast`. `show(level, text)` shows a short notice (at most 1 KiB). A notice of Patina
itself is never pushed out by one of a plugin: the plugin's notice waits until it is gone.

## clipboard

Right `clipboard.write`. `write(text)` puts text on the clipboard (at most 1 MiB).

## settings

Right `settings`. `get(key)` and `set(key, value)` for the keys of the plugin's own
[settings pages](dock-settings.md). A value is a boolean, an integer, a number or a text, checked
against the item's kind and bounds.

## timer

Right `timer`. `start(id, interval-ms, repeat)` (re)starts a timer, `cancel(id)` stops it. The
timer wakes the plugin with `on-event` of the kind `timer`; the data is the timer id. At most 8
timers per plugin, at least 1000 ms apart. `repeat = false` fires once. Timers stop when the
plugin is switched off.

## docks

`register(contributions)` in `init` only ([overview](docks.md)); `refresh(id)` asks Patina to
call `view` again for a view or a bar item (right `dock.refresh`).

## Not available

Files, programs, sockets, the clock and random numbers. A view that shows an age uses the
`since` node, which counts up by itself.
