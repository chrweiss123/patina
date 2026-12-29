# Notices, header element and desktop notifications

From API 3 on (`api = 3` in the manifest), a plugin has three ways to show something besides
its commands. Patina draws all of them in its own style: a plugin names a level and an icon,
never a colour or an image, and every text is made one line without hidden characters and cut
to its limit. They are actions in the answer to any call (`command`, `status`, `refresh`,
`start`, `timer`, `file`, `fetched`, `rule_event`), next to `send`, `status` and `publish` (at
most 64 actions per answer in API 3), and in the answer to a sidebar's `panel` call next to its
own actions ([Sidebars](panels.md#actions); at most 8 actions there).

API 1 and 2 plugins keep working unchanged: for them these actions do not exist, and an answer
with one is refused as before.

## Notices

A short message at the bottom of the window, with the plugin's title above it, so it cannot pass
itself off as Patina's. It replaces the hint shown there and goes away after its time or on a
click.

```json
{"actions":[{"notice":{"text":"3 new alarms","level":"warning","secs":10,
  "action":{"label":"Show","command":"show"}}}]}
```

| Field | Required | Meaning |
|---|---|---|
| `text` | yes | at most 200 characters |
| `level` | no | `info` (default), `warning` or `error`: the colour and the mark |
| `secs` | no | 1 to 120 seconds, default 6 |
| `action` | no | a button: `label` (at most 24 characters) and either `command` (one of the plugin's commands, run as from the palette, so only with the right `palette`) or `panel` (the id of one of the plugin's sidebars) |

A notice needs no right. At most 10 notices a minute per plugin are shown; more are dropped.
Presentation mode masks host names, addresses and the like in them, as everywhere.

Errors stay errors: an answer with `error` to a command of an API 3 plugin shows as a notice
with the level `error`. Use `notice` for everything else instead of an error answer.

With the SDK:

```rust
use patina_plugin_sdk::display::{Level, Notice};

Response::notice(Notice::new("3 new alarms", Level::Warning).secs(10).command("Show", "show"))
```

## Header element

With the right `status`, a plugin has one element of its own in the header of every window.
Unlike the status hint (which all plugins share), it stays until the plugin changes it, its time
is up, the plugin stops or loses the right.

```json
{"actions":[{"header":{"text":"3 alarms","icon":"bell","level":"error",
  "tip":"Rack 4: 2, Rack 7: 1","click":{"panel":"alarms"}}}]}
```

| Field | Required | Meaning |
|---|---|---|
| `text` | `text` or `icon` | at most 120 characters; the header shows the first 48, the tooltip all |
| `icon` | `text` or `icon` | one of Patina's icons (below); an unknown name is left out |
| `level` | no | `ok`, `info` (default), `warning`, `error` or `neutral`: the theme's green, blue, copper, red or grey |
| `tip` | no | the tooltip (at most 300 characters), below the plugin's name |
| `click` | no | `{"command": "<id>"}` or `{"panel": "<id>"}`, as the button of a notice |
| `secs` | no | 1 to 86400: the element goes after this long; without it, it stays |
| `counters` | no | API 4: up to 4 numbers after the text, each in a colour of its own: `[{"count": 3, "color": "danger"}]` (colours as in [Sidebars](panels.md#elements)); enough without a text or icon. API 5: up to 8 |

`{"header": null}` takes the element away. The element may change twice a second at most.
Elements that do not fit into the header are left out (the tabs keep their room).

The icons: `alert`, `arrow-down`, `arrow-up`, `battery`, `bell`, `bolt`, `check`, `clock`, `cpu`,
`disk`, `eye`, `fan`, `gauge`, `gear`, `hourglass`, `keyboard`, `list`, `lock`, `memory`,
`pencil`, `pin`, `prompt`, `rule`, `search`, `server`, `shield`, `sparkle`, `swap`,
`thermometer`, `tunnel` (`display::ICONS` in the SDK).

```rust
use patina_plugin_sdk::display::{Click, Header, Tone};

Response::header(Some(
    Header::new("3 alarms", Tone::Error).icon("bell").click(Click::Panel("alarms".into())),
))
```

### API 5: more counters

A plugin of API 5 may show up to 8 counters (`display::MAX_COUNTERS_V5`; SDK:
`Header::counter_v5`). An API 4 plugin stays at 4: a fifth refuses the answer, as before. The
header measures the element with all its counters; when there is no room for all of it, the
element is left out whole, like one with a long text.

## The line at the foot of the settings page (API 5)

A plugin of API 5 may put one line at the foot of its page in Settings → Plugins, for example
when it last fetched:

```json
{"actions":[{"settings_footer":{"text":"last fetch 12:00:03 · 34 alarms","color":"success"}}]}
```

| Field | Required | Meaning |
|---|---|---|
| `text` | yes | one line of at most 200 characters (a longer one refuses the answer); hidden characters are removed, line breaks become spaces |
| `color` | no | a colour dot before the text, a colour name as in [Sidebars](panels.md#elements) (`default`: no dot) |

`{"settings_footer": null}` takes it away. It is allowed in every answer that may show a notice
(commands, menu entries, card buttons, background calls and sidebars), needs no right (only the
plugin's own page shows it) and is kept in memory until the plugin changes it or stops. In
presentation mode its text is masked like every other. The page shows Patina's own part on the
right ("Changed values are marked · Reset all") when there are values to reset. An older
plugin's answer with it is refused as an unknown action, as before. SDK:
`Action::SettingsFooter(Some(display::Footer::new("…").color(Color::Success)))`.

## Desktop notifications

With the right `notify` (API 3, confirmed with the other rights at install, on by default
there), a plugin can send desktop notifications. Patina sends them the way it sends its own
(`notify-send`, started without a shell), with the plugin's title in front of the title.

```json
{"actions":[{"notify":{"title":"Alarm","body":"Rack 4 is too hot"}}]}
```

`title` (required, at most 60 characters) and `body` (at most 200) lose the characters of
notification markup (`<`, `>`, `&`) and line breaks. At most 10 a minute per plugin. In
presentation mode their text is masked, since the desktop shows them on the shared screen too.
A system policy can deny the right (`deny_rights = ["notify"]`, see the policy page of the Patina docs).

## Limits and security

- No extra questions: notices need no right, the header element belongs to `status`, desktop
  notifications to `notify`. The limits only stop a plugin that runs amok.
- Every text is the plugin's: Patina always names the plugin beside it (title of a notice,
  tooltip of the header element, the start of a desktop notification).
- A click runs a command only as the palette would: with the right `palette` and only a command
  of the manifest.
