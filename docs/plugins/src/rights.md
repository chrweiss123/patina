# Rights

Every host function and every dock point is behind a right. A plugin lists the rights it wants in
`plugin.toml` with a reason each; the user decides about each one when the plugin is installed.
A component that imports an interface whose right it did not ask for does not load, and a Lua
script gets `denied` for it. Every call is checked again at run time.

## The rights

| Right | Resource | What it opens |
|---|---|---|
| `log` | | the plugin's log lines |
| `net.fetch` | the target (`[net]` name or `net_target` key) | https requests to the approved targets, and to the address the user typed in a `net_target` setting |
| `store` | | the plugin's own key-value store |
| `secrets.use` | the secret's name | naming a secret in a request; Patina adds the value, the plugin never sees it |
| `secrets.list` | | which secret names exist, never a value |
| `pane.read` | the pane | the last lines of a pane's screen and scrollback |
| `pane.selection` | the pane | the selected text of a pane |
| `pane.cwd` | the pane | a pane's working directory |
| `pane.send` | the pane | typing text into a pane (every use asks) |
| `commands.run` | the command id | running a command of another plugin |
| `commands.patina` | the command id | (7.1) running a command of Patina from the manifest list; every run is confirmed |
| `pane.host` | the pane | (7.1) the host, user, protocol and port of a pane's connection |
| `dock.open` | | (7.1) opening the plugin's own sidebar view without a user action |
| `files.dialog` | `open` or `save` | (7.1) one file the user picks in a dialog of Patina |
| `events.<kind>` | | receiving events of that kind ([events](dock-data.md)) |
| `events.publish` | | publishing events of its own (also asks the engine right `data.channel.publish`, so a policy can forbid it) |
| `ui.toast` | | a short notice |
| `clipboard.write` | | putting text on the clipboard |
| `settings` | the key | reading and changing its own settings |
| `timer` | | up to 8 timers per plugin, at least 1 s apart |
| `dock.sidebar` | | [sidebar views](dock-sidebar.md) |
| `dock.pane` | | [pane types](dock-pane.md) |
| `dock.pane.header`, `dock.pane.footer` | | [items above and below a pane](dock-pane-bars.md) |
| `dock.mark` | | [marks on terminal text](dock-marks.md) |
| `dock.hover` | | [hover cards](dock-marks.md#hover-cards) |
| `dock.menu` | | [context menu entries](dock-menu.md) |
| `dock.command` | | [commands and shortcuts](dock-commands.md) |
| `dock.topbar`, `dock.statusbar` | | [items in the top bar and status bar](dock-bars.md) |
| `dock.settings` | | [a settings page](dock-settings.md) |
| `dock.refresh` | | asking Patina to draw a view again |

A plugin that can read a pane (`pane.read`, `pane.selection`) and can also send (`pane.send`),
reach the network (`net.fetch`) or publish data is marked **powerful** in the install review,
the plugin list and the rights prompts, because what it reads could leave through the second
right. There is no right for programs, and none for files except `files.dialog`, where the user picks
the one file: a plugin never gets a path.

## Consent

At install the user sees every right with its reason and every network target, and ticks what
the plugin gets. Nothing is installed before that, and a right that is not ticked is never
granted. What the user decided is kept apart from the package, so an update cannot widen it:

- **New plugin:** every right is the user's choice.
- **Update that asks for nothing new:** the granted rights stay.
- **Update that asks for a new right or target:** the user decides again.
- **An unsigned package, or a signature other than the remembered one,** needs an explicit "yes"
  ([signature](package.md#signature)).

The user can switch a right off for a plugin later (Settings → Plugins & modules → Plugins); the next call gets
`denied`.

## How the rights engine asks

One engine decides for plugins, Lua scripts, the AI, scripts and relay roles. Each right has a
level: **allow**, **ask** (the user answers once, for the session or for good), **ask each time**
or **deny**. A plugin that was granted a right may use it; a right it was not granted, or that
needs an answer, returns an error: `denied`, or `needs-approval` while the user has not
answered yet (the plugin tries again later). Every check is logged with names and never with
values.

## Policy

The system policy (`/etc/patina/policy.toml`) is a wall above all of this and the stricter rule
always wins: `deny` refuses a right for everybody, `only` lists the resources a right may be used
on, `never` the ones it is never used on, a ceiling caps how open a right may be, and a lock
means the user's answers for that right do not count. A right can be named by a pattern
(`dock.*`). A right the policy denies is never ticked in the install review and is refused at
every call. See the handbook pages [Plugins](https://chrweiss123.github.io/patina/docs/plugins.html)
and [Policy](https://chrweiss123.github.io/patina/docs/policy.html).
