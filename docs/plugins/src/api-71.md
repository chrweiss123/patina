# What is new in API 7.1

API 7.1 adds to API 7.0 and takes nothing away. A plugin built for 7.0 (`api = 7`, a component
of `patina:plugin@7.0.0` or a Lua script) loads and runs as before: Patina adapts the old
component to the new interface when it loads it.

## Telling the version

| `plugin.toml` | Meaning |
|---|---|
| `api = 7` | API 7.0. The new rights and keys below are refused. |
| `api = "7.1"` | The plugin needs Patina with API 7.1 or newer. |

The text form is the minimum: a Patina that only knows 7.0 refuses `api = "7.1"` with "api must
be the number 7", so a store or repository can keep a plugin of 7.1 away from an older Patina by
the manifest alone. The new rights (`commands.patina`, `dock.open`, `pane.host`, `files.dialog`),
the key `[commands]`, `code_marks`, `[docks.enabled_by]` and the setting kinds `net_target`, `button` and `tree`, and
the `color` of a choice need `api = "7.1"`. The WIT package is
`patina:plugin@7.1.0`; the 7.0 file is kept as `wit/v7.0/patina-plugin.wit`.

## What a plugin can do now

| Gap | New in 7.1 | Right |
|---|---|---|
| Start a command of Patina | `commands.run` with an id of the `[commands] patina` list; the user confirms each run | `commands.patina` |
| Open the plugin's own sidebar view | `docks.open-view(id)` | `dock.sidebar` and a user action, or `dock.open` |
| Switch contributions off | `[docks.enabled_by]` ties a contribution to a flag setting | none |
| Marks decided by code | `[docks] code_marks = true` | `dock.mark`, `pane.read` |
| Buttons of a card with arguments | `args` of a card button | none |
| Several coloured counters in one status bar item | `counters` of a `counter` item | none |
| Struck text, a check box | `strike` span style, `checkbox` node | none |
| The host of a pane | `panes.host(pane)` | `pane.host` |
| Time, time zone, language | `env.now()`, `env.language()`, event `locale.changed` | none |
| A file the user picks | `files.open`, `files.save`, `files.take` | `files.dialog` |
| An address the user types | setting kind `net_target`, used as a `net.fetch` target | `net.fetch` |
| Coloured values, a button and rows on the settings page | `color` of a choice, setting kinds `button` and `tree` | `dock.settings` (`dock.command` for a button) |

## Patina commands

Right `commands.patina`. The manifest lists the commands the plugin may start:

```toml
[[rights]]
id = "commands.patina"
why = "Connects to the host of the selected row."

[commands]
patina = ["hosts.connect", "tab.new"]      # at most 16 ids of Patina's own commands
```

`commands.run(id, args)` with such an id does not run at once. Patina shows the question card of
the rights engine with the plugin, the command and every argument, and the call goes ahead only
after the user says yes. The call returns when the question is asked; the plugin learns the
outcome by what the command does. A command that is not in the list, a command the user alone
may start (`presentation.toggle`: it would show on a shared screen what presentation mode hides) and a plugin of a
policy that denies `commands.patina` are refused with `denied`. A plugin may start at most 20
commands in ten seconds, of Patina or of plugins (`unavailable` after that).

Arguments are typed by the schema of the command: a wrong name, a wrong type or a value out of
range is `invalid`. `hosts.connect` takes `host`: a host of the inventory (by key or name) or a
host as the quick connect line takes it (the same checks; a name that does not pass opens
nothing). Nothing goes through a shell.

"Always allow" is offered only for a command with no text or host argument and no right of its
own beyond starting a command. For every other command (the *risky* ones: a host to connect to, a
text to send, a command that needs a right of its own) the user answers each time, and the
question shows the arguments. The rights engine names them `commands.patina` and
`commands.patina.risky`; the [policy](https://chrweiss123.github.io/patina/docs/policy.html)
can lock, deny, or limit them like any right. `only` and `never` lines name the command id
(`never = ["commands.patina.risky=hosts.connect"]`) and hold whatever the arguments are; the
question card and a remembered answer for one run go by the id with its arguments. The card
shows every argument whole, so a value of more than 80 characters is refused (`invalid`).
An update that adds a command to `[commands] patina` asks for the right again, like a new right.

## Own sidebar view

`docks.open-view(id)` opens a sidebar view the plugin registered. It cannot open a view of
another plugin (`not-found`), and it is limited to ten calls a minute. It works while the plugin
handles something the user did (a command, a click in a view, a button of a card) with
`dock.sidebar`; at any other time (a timer, an event, a command that a plugin or a script started
with `commands.run`) the plugin needs `dock.open`, which is shown in the rights card.

## Switching contributions off

```toml
[docks.enabled_by]
"sidebar.board" = "show-board"      # "<kind>.<id>" = key of a flag setting
"command.go" = "show-board"
```

A contribution whose flag setting is off is not shown and has no shortcut or menu entry. The user
changes the flag on the plugin's settings page; Patina applies it at once. The kinds are the
lists of `[docks]`.

## Marks, cards and bars

- **Marks without placeholders.** `[docks] code_marks = true` (with `dock.mark` and `pane.read`)
  lets `marks` return marks for any text the plugin decides on, with no mark rule in
  `plugin.toml`. Every mark is still checked: the span lies inside the text, at most 1000.
- **Card button arguments.** A card button has `args`, at most 8 pairs, names `[a-z0-9_-]` up to
  32 characters, values up to 1024 bytes. They are handed to the command when the user clicks.
  The name `match` is Patina's alone: a plugin that sets it is refused, and Patina adds the real
  matched text itself only for a plugin with `pane.read`. A card declared in `plugin.toml` has no
  arguments; build it in `hover`.
- **Counters.** An item of the kind `counter` may carry `counters`: up to 16 coloured counters
  (`label`, `value`, `color`). The plugin updates them with `events.publish` on the item's channel;
  the data is a JSON list of numbers or `null` (unchanged), at most as long as the counters. A
  list with anything else changes nothing.

## Struck text and check boxes

A text span has `strike`. `checkbox` is a node with `label`, `checked` and an `id`; a click sends
a `change` event with the value `true` or `false`. The check box shows the state of the last tree:
the plugin answers with the new tree. In Lua:

```lua
ui.checkbox{id = "done-1", label = "Write the report", checked = false}
ui.text("done", {strike = true})
```

## The host of a pane

`panes.host(pane)` (right `pane.host`) returns the host name, user, protocol (`ssh`, `mosh`,
`telnet`) and port of the pane's connection, or nothing for a pane with no host (a local shell,
a serial line). It never returns a password, key or other secret. While presentation mode is on
the host and user are masked as everywhere else. The plugin learns that the active pane changed
by the event `focus.changed` (right `events.focus`).

## Time, time zone and language

`env.now()` returns the Unix time, the offset of the local time to UTC in seconds and the IANA
name of the zone (empty when Patina does not know it); `env.language()` is `en` or `de`. No right
is needed: the values are those any program gets. When the user changes the language Patina sends
the event `locale.changed` with `{"language":"de"}` to every plugin that subscribed to it
(`events.subscribe{"locale.changed"}`, no right).

## Files the user picks

Right `files.dialog`. See also [Host functions](host.md#files). The user alone chooses the path.
The plugin never learns it and never lists a folder.

- **Open.** `files.open(id, title, extensions)` opens a card that names the plugin, shows the
  plugin's `title` below as a line of its own, and asks for a path (a full path or one starting
  with `~/`). Patina reads the file: a regular file of at most 4 MiB (no folder, device or
  pipe), with an ending from `extensions` when the call gave some. The bytes wait in the
  plugin's API; `files.take(id)` hands them over once, within 60 seconds.
- **Save.** `files.save(id, title, suggested, data)` offers `data` (at most 4 MiB). The field
  starts with `~/<suggested>`, and the user may change all of it. `suggested` is a plain file
  name, not a path. Patina writes a new file with mode 600, complete or not at all. A file that
  exists is replaced only after the card asked and the user said yes; the old file stays whole
  until the new one is written. A link, a folder or a device is never written to.
- **The answer.** The event `file.chosen` (no subscription, no right) holds `id`, `kind`
  (`open` or `save`), `name` (the file name without its folder), `size` and `ok`. A cancelled
  dialog and a stopped plugin give `ok: false` and an empty name. A wrong choice (too large,
  wrong ending, no such file) is shown on the card and the user tries again: the plugin hears
  nothing until the dialog ends.
- **Limits.** One dialog at a time in all windows, and none while another question is open (the
  call returns `unavailable`; ask again later). Four calls a minute per plugin. The keyboard
  starts on Cancel, so a stray Enter cancels. Presentation mode masks the path and the name on
  the card and in the event. The path never goes into the event, a log or an error that the
  plugin sees.

There is no folder browser: the user types or pastes the path, as in every other dialog of
Patina that takes a path.

## An address the user types

Until 7.0 every network target stood in `plugin.toml`, so a plugin for a server the user runs
(a monitoring system, a wiki) could not know the address. A setting of the kind `net_target`
holds an address the user types, **inside a schema that `plugin.toml` declares and the user
approved at install**:

```toml
[[rights]]
id = "net.fetch"
why = "Reads the alarms of the monitoring server you enter."

[[settings.items]]
key = "server"                 # also the target name for net.fetch
title = "setting-server"
kind = "net_target"
host = "*.example.org"         # a name or *.suffix (two labels behind *.); omit with ip = true
ports = [443, 8443]            # 1 to 8 ports, default [443]
ip = false                     # accept IP address literals (default false)
private = false                # accept private and local addresses (default false)
default = ""                   # always empty: the user types the address
```

- **The user approves the schema at install.** With the right `net.fetch` the install review has
  a tick "May contact a server you type for *key*: *schema*" for each such setting, like the
  ticks of the `[net]` servers. Without the tick the typed address is no target. An update that
  changes the schema (another host, port, `ip` or `private`) asks again.
- **The user types it, the plugin cannot.** `settings.set` on the key is `denied`. The Plugins
  page stages the change and shows old and new value in the confirm bar; nothing is used until
  the user presses Apply.
- **What is accepted.** `host`, `host:port` or `https://host[:port][/]`, an IPv6 literal in
  brackets. No user name, path, query or fragment, no other scheme. The port must be one of
  `ports`. The name must match `host`. Patina stores the normal form (lower case, no scheme, no
  `:443`). Anything else is refused on the page and the old value stays.
- **Public addresses only, unless the schema says `private = true`.** A literal that is private,
  loopback, link-local, shared (CGNAT), documentation, multicast or reserved is refused, and so
  are `localhost` and `*.localhost`. When Patina connects it checks the addresses the name
  resolves to as well and drops the non-public ones (DNS rebinding); the connection fails if
  none is left. Behind a configured proxy the proxy would resolve the name again, after any
  check of Patina's, so a request to a name is refused there (an IP address is still allowed).
- **The same gate as a `[net]` target.** The key is the name for `net.fetch`; the right
  `net.fetch` is needed (a manifest with the setting and without the right is refused), and
  the key must not also be a `[net]` name. The rights engine and the policy see the address
  (`only = ["net.fetch=a.example.org:8443"]`, `never` too), not the key, and a changed or
  cleared address takes effect at once. Over https only, like every target. At most 8 `net_target`
  settings (besides the 8 `[net]` targets).
- **Presenting.** The field on the page is masked like every other text while presentation mode
  is on (names with dots and IP addresses; a one-word name only when it is a host Patina knows).
- **In `init`.** Register the item as `kind = "text"` in Lua (`text` in Rust); the manifest alone
  knows the schema. The plugin reads the value with `settings.get` (right `settings`).

## Settings pages with colours, buttons and rows

A plugin's settings page is built by Patina from `plugin.toml` ([Settings pages](dock-settings.md)).
API 7.1 adds three things to it. Everything stays inside the page's own look: a plugin names
**design tokens**, never a raw colour, and draws nothing itself.

- **Coloured choices.** `choices = [{ value = "ok", label = "state-ok", color = "success" }, ...]`.
  The colour is `accent`, `success`, `warning`, `danger`, `info` or `purple`; the page shows a dot
  of that colour before the choice in force. A choice without `color` looks as before.
- **A button.** `kind = "button"`, `command = "<id>"`, optional `label = "<message id>"` (without
  one the button says "Run"). `command` must be one of the plugin's own commands in
  `[docks] command`. Pressing the button does what choosing that command in the palette does,
  with the same checks and limits; a button needs no right of its own beyond `dock.command`, and
  it holds no value (`default` is left out, `settings.set` on it is `invalid`).
- **Rows to read.** `kind = "tree"` shows a list of up to three levels that the plugin writes
  with `settings.set(key, json)` (right `settings`) and the user only reads. The text is
  `[{"label":"web-01","value":"3 open","color":"danger","children":[{"label":"disk full"}]}]`:
  at most 200 rows, 120 characters a label or value, 32 KiB, no control or hidden characters,
  `color` as above. Anything else is refused as `invalid` and the old rows stay. The page shows
  the new rows at once. The rows are no setting the user can change: they never count as
  "changed" and "Reset" leaves them alone.

In `init`, register a button and a tree as `kind = "text"` with `default = ""` (the manifest knows
what they are), and a coloured choice with the same `color` as plugin.toml: what `init` registers
must still be what plugin.toml declares.

**Why not an embedded plugin view.** The page could have shown a view of the plugin (the UI tree
of API 5). That would put code-drawn content, its events and its size and focus rules inside the
settings window, and every plugin could then draw anything there. The three small kinds cover
what the plugins asked for (a state in colour, an action, a list to read), keep Patina's own
design, search and keyboard focus, and give the plugin nothing it cannot already do. A plugin
that needs more still has its own sidebar view ([Own sidebar view](#own-sidebar-view)), which a
button can open: the button's command calls `docks.open-view`.
