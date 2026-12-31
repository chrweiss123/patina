# Data channels and events

Patina publishes **events** (a pane opened, a block of commands finished, a host connected ...)
and a plugin may subscribe to the kinds it has the right for. A plugin may also publish events of
its own, which other plugins and Patina's modules receive: that is how data goes between them.
While the presentation mode is on, the host, the folder and the text of a custom event in the data are masked like everything else on the screen (the plugin gets the masked names, never the real ones). Events carry copied data; a slow subscriber never blocks the terminal (the oldest events of a full
queue are dropped).

## Receiving

Ask for the right of each kind in `plugin.toml` (`events.<kind>`), then subscribe in `init`:

```toml
[[rights]]
id = "events.block"
why = "Shows the result of the last command."
```

```lua
function init()
  patina.events.subscribe{"block.finished"}
end

function on_event(event)       -- {kind, data, pane}
  if event.kind == "block.finished" then ... end
end
```

| Kind | When |
|---|---|
| `pane.opened`, `pane.closed` | a pane opens, closes (a plugin is told when a pane of its own closes, subscribed or not) |
| `focus.changed` | the focus moves to another pane |
| `title.changed` | a pane's title changes |
| `host.connected`, `host.disconnected` | a pane's connection comes and goes |
| `block.finished` | a command ends (shell integration, OSC 133); the data has its exit code and duration |
| `cwd.changed` | the working directory changes (OSC 7) |
| `prompt.mark` | a prompt mark (OSC 133 A, B, C); the data says which (`prompt-start`, `input-start`, `output-start`) |
| `output` | output arrived: the **number of bytes** only, never the text. Needs `events.output` **and** `pane.read`. At most one event per pane every quarter of a second, with the sum since the last |
| `setting.changed` | a setting of Patina changed; the data names the setting (`section.key`), never its value. One event per setting, at most 32 for one change |
| `module.toggled` | a module went on or off (the module and the new state) |
| `custom` | an event another plugin or module published, and `rule.fired`: a rule of the user handed its firing to this plugin (the data names the rule, trigger, host, exit code and channel; the command and matched values only with `pane.read`) |
| `timer` | a [timer](host.md#timer) of the plugin fires; the data is the timer id |

While an event waits for the plugin, further `output`, `title.changed`, `cwd.changed` and
`focus.changed` events of the same pane are merged into one (the last value wins).

The `data` of the other kinds is a JSON text. `pane` is the pane's number, when the event belongs to one. To read what a pane shows, a plugin
needs `pane.read`: events never carry terminal text. Up to 64 kinds per plugin. Every kind
has its own right (`events.<kind>`, for example `events.prompt` for `prompt.mark`); nothing is
counted or collected for a kind while no plugin with that right listens for it.

## Publishing

With `events.publish` a plugin sends an event of its own: a name and data (JSON text by
convention, at most 16 KiB):

```lua
patina.events.publish("alarms-changed", patina.json.encode({count = 3}))
```

The name is made global as `plugin.<plugin id>.<name>`. The user's [rules](https://chrweiss123.github.io/patina/docs/rules.html) can
watch the same data: a rule with the trigger "channel" and the channel `<plugin id>.<name>` fires
when the plugin publishes there. Receivers subscribe to the kind
`custom`, so a plugin that reads a channel of another plugin needs the right `events.custom`.
What a plugin does with data it receives is limited by its other rights as before: reading adds
no way out.
