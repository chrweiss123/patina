# The manifest

`manifest.toml` says who a plugin is and what it asks for. Patina reads it strictly: an unknown
key, a value of the wrong type or a value out of range refuses the whole plugin, with the line
or key in the message. `patina --check-plugin` shows the same message.

## A complete example

```toml
api = 3                                   # plugin API version: 1, 2, 3 or 4
name = "alarm-feed"                       # id and folder name
version = "0.2.0"
title = "Alarm feed"                      # optional, default: name
title_de = "Alarm-Feed"                   # optional
author = "Patina examples"
description = "Fetches the open alarms every minute and publishes them for other plugins."
description_de = "Holt jede Minute die offenen Alarme und veröffentlicht sie für andere Plugins."
rights = ["network", "channel.publish"]
status_interval = 0                       # optional: a status call every N seconds
refresh_interval = 60                     # optional (API 2): a refresh call every N seconds

[network]                                 # API 2: the servers it may contact
hosts = ["alarms.example.com"]

[secret]                                  # API 2: one API token from the keyring
label = "API token"
header = "Authorization"
prefix = "Bearer "

[[channel]]                               # API 2: a channel it publishes
name = "alarms"
description = "Open alarms: count and affected hosts"
```

## Top-level keys

| Key | Required | Rules |
|---|---|---|
| `api` | yes | `1` to `4` (API 3: Patina 2.0, API 4: Patina 2.2). A higher number: "needs a newer Patina". |
| `name` | yes | `[a-z0-9][a-z0-9-]{0,39}`: letters, digits and `-`, starting with a letter or digit. It is the folder name and the id everywhere. |
| `version` | yes | at most 20 characters of `A-Z a-z 0-9 . + -`. A [repository](repository.md) needs a plain `X.Y.Z`. |
| `title` | no | at most 60 characters; default: the name |
| `title_de` | no | German title, at most 60 characters |
| `author` | yes | at most 80 characters |
| `description` | yes | at most 200 characters |
| `description_de` | no | German description, at most 200 characters |
| `rights` | no | right ids, each once (see [Rights](rights.md)); default: none |
| `status_interval` | no | `0` (default: never) or 5 to 3600 seconds; calls happen only with the right `status` |
| `refresh_interval` | no | API 2 and 3: `0` (default: never) or 30 to 86400 seconds |
| `timer_min_interval` | no | API 3: the shortest interval of the plugin's timers, 1 (default) to 31536000 seconds ([Timers](timers.md)) |
| `reads` | no | API 2: 1 to 4 channels of other plugins, `"<plugin>.<channel>"`; needs `channel.read` ([Data channels](channels.md)) |

**Texts** (titles, author, descriptions, labels) are one line, not empty, without white space at
either end and without control or invisible characters (such as bidi overrides or zero-width
spaces). Lengths count characters, not bytes. Patina shows German texts when the user's language
is German and falls back to the English ones.

## Tables

| Table | Count | API | What it is |
|---|---|---|---|
| `[[command]]` | at most 16 | all | a palette command: `id` (like a name), `title` (at most 60), `title_de`; shown only with the right `palette` |
| `[network]` | once | 2 | `hosts`: 1 to 8 servers ([Network](network.md)); needs the right `network`, and the right needs it. API 3 adds `max_response_mib`, `timeout` and `connect_timeout` ([Network in API 3](network-v3.md)) |
| `[secret]` | once | 2 | one API token ([Secrets](secrets.md)); needs `[network]` |
| `[[channel]]` | at most 4 | 2 | a channel it publishes: `name` (like a name), `description` (at most 120), `description_de`; needs `channel.publish`, and the right needs a channel |
| `[[setting]]` | at most 16 | 2 | a settings field ([Settings fields](settings.md)) |
| `[[panel]]` | at most 8 | 3 | a sidebar: `id` (like a name), `title` (at most 60), `title_de`; needs the right `panel`, and the right needs a sidebar ([Sidebars](panels.md)) |
| `[[menu]]` | at most 8 | 4 | a context menu entry: `id` (like a name), `title` (at most 60), `title_de`, `on` (`pane`, `selection` or `host`); needs the right of its kind, and the right needs an entry ([Menu entries](extensions.md)) |

API 4 adds `shortcut` to a `[[command]]`: its default shortcut (`ctrl+alt+j`; Ctrl with Shift
or Alt), with the right `shortcut`, and the right needs a command with one
([Shortcuts](extensions.md#shortcuts)).

A command:

```toml
[[command]]
id = "send-selection"
title = "Send selection to the next pane"
title_de = "Auswahl an das nächste Pane senden"
```

## Which API?

Use `api = 6` for a plugin that looks up indicators of compromise (the right `ioc.enrich`,
Patina 2.6.0, [IOC lookups](extensions.md#api-6-ioc-lookups)), `api = 5` for a plugin whose
sidebars use the free layout of Patina 2.3.1 ([Layout](layout.md)), `api = 4` for a plugin that needs what Patina 2.2 adds ([API versions](changes.md)), `api =
3` for new plugins that need Patina 2.0 anyway, and `api = 2` for a plugin that should also run
on older versions. An `api = 3` manifest with anything of API 4 (`[[menu]]`, `shortcut` in a
`[[command]]`, one of the rights `menu.pane`, `menu.selection`, `menu.host`, `hover.host`,
`pane.badge`, `shortcut`, `clipboard`, `status.bar`, settings sections or units, or more than 16
settings fields) is refused; what API 4 changes is in [Migration from API 3 to
API 4](migration-v4.md). An `api = 2` manifest with anything of API 3
(`timer_min_interval`, `[[panel]]`, the `[network]` keys `max_response_mib`, `timeout`,
`connect_timeout`, or one of the rights `notify`, `panel`) is refused; what API 3 changes is in
[Migration from API 2 to API 3](migration-v3.md).

An `api = 1` manifest with anything of API 2 (`[network]`, `[secret]`, `[[channel]]`, `reads`,
`[[setting]]`, `refresh_interval`, or one of the rights `channel.publish`, `channel.read`,
`rule.events`, `rule.suggest`, `pane.git`) is refused. A plugin with
`[[setting]]` needs Patina 0.12 or newer; older versions refuse it ("unknown entry"). The right
`pane.git` needs Patina 2.0 or newer.

## The TOML Patina reads

Patina reads a strict subset of TOML: `key = value` lines, `[table]` and `[[table]]` headers,
strings in double quotes, whole numbers, `true`/`false` and arrays of strings (which may span
lines). Comments with `#` are fine. Inline tables, dotted keys and multi-line strings are not
supported.

## Mistakes and their messages

| Manifest | Refused because |
|---|---|
| `name = "My Plugin"` | upper case and a space: not a valid name |
| `rights = ["network"]` without `[network]` | the right and the servers come together |
| `[network]` with `hosts = ["192.0.2.10"]` | IP addresses are not allowed, only DNS names |
| `api = 1` with `[[setting]]` | settings fields need API 2 |
| `api = 2` with `[[panel]]` | sidebars need API 3 |
| `rights = ["panel"]` without `[[panel]]` | the right and the sidebars come together |
| `api = 3` with `[[menu]]` | menu entries need API 4 |
| `colour = "blue"` | unknown key |
| `rights = ["palette", "palette"]` | a right twice |
