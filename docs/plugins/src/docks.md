# Dock points

A dock point is a place in Patina where a plugin can add something. Each has one right
(`dock.<point>`), one list in the `[docks]` table of [plugin.toml](plugin-toml.md), and one page
here.

| Dock point | `[docks]` key | Right | Page |
|---|---|---|---|
| Sidebar view | `sidebar` | `dock.sidebar` | [Sidebar views](dock-sidebar.md) |
| Pane type | `pane` | `dock.pane` | [Pane types](dock-pane.md) |
| Pane header item | `pane_header` | `dock.pane.header` | [Pane header and footer](dock-pane-bars.md) |
| Pane footer item | `pane_footer` | `dock.pane.footer` | [Pane header and footer](dock-pane-bars.md) |
| Mark | `mark` | `dock.mark` | [Marks and hover cards](dock-marks.md) |
| Hover card | `hover` | `dock.hover` | [Marks and hover cards](dock-marks.md#hover-cards) |
| Context menu entry | `menu` | `dock.menu` | [Context menu](dock-menu.md) |
| Command, shortcut | `command` | `dock.command` | [Commands and shortcuts](dock-commands.md) |
| Top bar item | `topbar` | `dock.topbar` | [Top bar and status bar](dock-bars.md) |
| Status bar item | `statusbar` | `dock.statusbar` | [Top bar and status bar](dock-bars.md) |
| Settings page | `[[settings]]` | `dock.settings` | [Settings pages](dock-settings.md) |
| Events, custom events | | `events.<kind>`, `events.publish` | [Data channels and events](dock-data.md) |

## How a plugin registers

In `init` the plugin calls `docks.register` once with everything it adds. Each kind in it needs
its right, or the whole call is refused. What it registers has to match `[docks]` and the
settings pages of `plugin.toml` exactly: the user decided about the rights from that file, so a
plugin cannot add a dock point it did not declare. Registering twice, or outside `init`, is an
error.

```lua
function init()
  patina.docks.register{
    views    = {{id = "alarms", title = "view-alarms", dock = "left"}},
    commands = {{id = "refresh", title = "cmd-refresh"}},
  }
end
```

In Rust the same is a `Contributions` value (the SDK has an empty one: `contributions()`), filled
and passed to `docks::register`. The fields are those of the records in the
[interface](interface.md); in Lua the names are the same with `_` for `-`.

## Ids and texts

- Ids are `a-z`, `0-9`, `.`, `_` and `-`. The plugin gives them without a prefix (`alarms`);
  Patina makes them global by adding `plugin.<plugin id>.`, so plugins cannot clash with each
  other or with Patina.
- A **title** in a contribution is a **message id** of the plugin's own
  [translation files](l10n.md), never display text. What a view draws at run time (trees, cards)
  is ready display text.
- A **colour** is a name of a design token (`default`, `dim`, `accent`, `success`, `warning`,
  `danger`, `info`, `yellow`, `orange`, `purple`), never RGB. A Lua script writes the same names.
- An **icon** is a name from a fixed list of Patina's icons.

## `applies`

Most contributions have an `applies` field: a `when` expression that says where it is offered.
An empty one means everywhere.

```text
pane.is_ssh
pane.is_ssh && selection
focus == "terminal"
!pane.at_password_prompt
```

An expression has `&&`, `||`, `!`, parentheses, `==` and `!=` and is at most 1024 characters. A
key that does not exist is false or empty, so a stale expression hides the item and never
breaks anything. The keys include `pane.kind` (`terminal`, `ssh`, `preview` or a plugin's pane type), `pane.is_ssh`, `pane.host`, `pane.command` (the program of the command running now), `focus`
(`terminal`, `input`, `sidebar` or `settings`), `selection` (something is selected) and
`module.<id>.enabled`. An expression that does not parse refuses the plugin.

## Limits per plugin

16 sidebar views, 16 pane types, 64 bar items over all four bars, 32 mark rules, 64 hover cards,
32 menu entries, 256 commands, 256 shortcuts and 8 settings pages ([plugin.toml](plugin-toml.md#settings)). More is refused.

## Switching off

A plugin is a module like Patina's own features. When the user switches it off, or takes a
right back, its contributions disappear from menus, palette, bars and settings, and its
background work and timers stop. Its store and settings stay.
