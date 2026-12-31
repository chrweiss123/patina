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

- `target` is a name of `[net]` in `plugin.toml` or, since 7.1, the key of a `net_target`
  [setting](api-71.md#an-address-the-user-types) that holds an address now; `path` starts with `/`. Methods `get`, `post`,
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
| `host(pane)` | (7.1, right `pane.host`) host, user, protocol and port of the pane's connection, or nothing; masked while presenting |
| `send-text(pane, text)` | types the text into the pane's program as the user would (at most 64 KiB) |

Typing into a pane is the most powerful right: by default the rights engine asks the user at
every use, and the question shows the whole text.

## commands

Right `commands.run`, resource: the command id. `run(id, args)` runs a command by id with named
arguments (at most 32). The command goes through the rights check of its own `right` too.
Since 7.1 the id may also be a command of Patina, with the right `commands.patina`, an id of the
`[commands] patina` list and the user's confirmation of every run
([Patina commands](api-71.md#patina-commands)).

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
call `view` again for a view or a bar item (right `dock.refresh`). `open-view(id)` (7.1) opens
the plugin's own sidebar view: at most ten times a minute, only after something the user did, or
with the right `dock.open` ([details](api-71.md#own-sidebar-view)).

## env

(7.1, no right.) `now()` returns the Unix time, the offset to UTC in seconds and the name of the
time zone; `language()` returns `en` or `de`. A change of the language is the event `locale.changed`
([details](api-71.md#time-time-zone-and-language)).

## files

(7.1, right `files.dialog`.) The user picks the file in a dialog of Patina by typing its path; the
plugin never learns the path and never lists a folder ([details](api-71.md#files-the-user-picks)).

| Function | What it does |
|---|---|
| `open(id, title, extensions)` | asks the user for a file to read, at most 4 MiB; `extensions` (at most 8) filter the dialog |
| `save(id, title, suggested, data)` | asks the user where to save `data` (at most 4 MiB); an existing file is never overwritten |
| `take(id)` | the bytes of the opened file, once; gone after the call or after 60 s |

Both dialog calls return at once. The answer is an event of the kind `file.chosen` with
`{"id", "kind", "name", "size", "ok"}` (the file name without its folder); the plugin gets it
without asking for it. At most one dialog at a time and four a minute per plugin. A call that
finds another question open returns `unavailable`; the file name offered in `save` is a plain
name (no `/`, no control characters).

## Not available

Programs, sockets, files other than the one the user picks, and random numbers. A view that shows an age uses the
`since` node, which counts up by itself.
