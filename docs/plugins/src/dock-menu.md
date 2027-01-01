# Context menu

Entries in the context menu of a pane. Right: `dock.menu`. `[docks]` key: `menu`.

```toml
[[rights]]
id = "dock.menu"
why = "Adds Look up in tickets to the menu of selected text."

[docks]
menu = ["lookup"]
command = ["lookup"]
```

```lua
patina.docks.register{
  menu = {{id = "lookup", title = "menu-lookup", command = "lookup",
           applies = "selection", group = "selection"}},
  commands = {{id = "lookup", title = "cmd-lookup"}},
}
```

| Field | Meaning |
|---|---|
| `id` | the entry's id |
| `title` | message id of the entry's text |
| `command` | the id of the plugin's [command](dock-commands.md) it runs |
| `applies` | a [`when` expression](docks.md#applies): where the entry is offered |
| `group` | `selection`, `pane`, `link` or `other`: the section of the menu |

In the menu the entries stand in the group **Plugins**. An entry whose `applies` reads the
pane's host (`pane.host` or `pane.is_ssh`) stands in the section of the host instead, while the
menu has one. "Customize menu…" does not list them one by one.

An entry never runs code: it runs a command, and that goes through the rights check like every
other way to run it. At most 32 entries per plugin.
