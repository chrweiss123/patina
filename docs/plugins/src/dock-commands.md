# Commands and shortcuts

A command has an id and shows in the command palette. A shortcut runs a command. Menus, the
palette, buttons, shortcuts, plugins and scripts all run the same commands. Right: `dock.command`
for both. `[docks]` key: `command` (shortcuts need no list of their own: each one names a
command of the plugin).

```toml
[[rights]]
id = "dock.command"
why = "Adds the command Refresh alarms and its shortcut."

[docks]
command = ["refresh"]
```

```lua
patina.docks.register{
  commands = {{id = "refresh", title = "cmd-refresh", category = "alarms",
               applies = "", args = {}}},
  bindings = {{chord = "ctrl+alt+r", command = "refresh"}},
}

function on_command(id, args)
  if id == "refresh" then reload() end
end
```

| Field of a command | Meaning |
|---|---|
| `id` | the command's id |
| `title` | message id of its name in the palette |
| `category` | the group in the palette |
| `args` | typed arguments: `{name, kind = text / number / host / choice, choices}` |
| `applies` | a [`when` expression](docks.md#applies): where it is offered |
| `right` | optional: a [right](rights.md) a caller must have when a script, the AI or another plugin runs it (never asked of the user) |

| Field of a shortcut | Meaning |
|---|---|
| `chord` | text form like `ctrl+shift+t` |
| `command` | one of the plugin's commands |
| `args` | optional fixed arguments |
| `applies` | a `when` expression: the shortcut works only there |

When the command runs, Patina calls `on-command(id, args)` with the plugin's id (no prefix) and
the arguments as text.

## Rules

- A shortcut chord that Patina reserves (bare letters, Ctrl plus a letter, which stay with the
  terminal, Escape, Enter) is refused; the rest of the registration goes on.
- The user's own shortcut beats a plugin's, and a plugin's beats Patina's default. Two shortcuts
  on one chord with overlapping `applies` are shown as a conflict in the settings; the user
  resolves it.
- A plugin runs commands with `commands.run` ([right](rights.md), resource: the command id); the
  command's own `right` is checked as well. A command of Patina needs `commands.patina` and the
  user's confirmation ([API 7.1](api-71.md#patina-commands)).
- Up to 256 commands and 256 shortcuts per plugin.
