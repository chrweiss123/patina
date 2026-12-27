# Patina plugins: examples and SDK

Patina plugins are small WebAssembly modules. They run in a sandbox without
any system interface (no files, no network, no programs) and can only do what
the user allows with the rights confirmed at install. A plugin of API 2 can
still use HTTPS: it asks Patina for the requests, and Patina makes them for it,
to the servers the user approved. API 3 (Patina 2.0.0-alpha.4) adds timers, the
clock, a key-value store, notices, a header element, desktop notifications,
sidebars with forms and files through Patina's dialog (see [API 3](#api-3)
below). The full reference is the plugin book (`docs/plugins` in Patina's
source). This folder is a Cargo workspace of its own (not part of Patina's
build):

| Folder            | What it is |
|-------------------|------------|
| `sdk/`            | `patina-plugin-sdk` 0.6: the request and answer types (API 1 to 3: settings fields, the pane's Git repository, timers, the store, notices, header element, sidebars, forms, files) and the `patina_plugin!` macro |
| `hosts-list/`     | a host source: three hosts for quick connect with subtitles and a badge, and a suggested rule for them (API 3; rights `hosts`, `rule.suggest`) |
| `send-selection/` | a palette command that types the selection into the next pane, or the active one as its settings field says; a notice when nothing is selected (API 3; rights `palette`, `screen.read`, `pane.send`; a *powerful* plugin) |
| `alarm-feed/`     | fetches the open alarms from a server on its own timer with an API token and publishes them in a channel; remembers the alarms it has seen in its store and announces new ones with a notice and a desktop notification; settings fields for the path, the severity, the hosts and the interval (API 3; rights `network`, `channel.publish`, `notify`) |
| `alarm-hint/`     | reads that channel: its own header element coloured by the worst alarm, and the hosts with alarms in quick connect with a badge; settings fields for when it shows (API 3; rights `channel.read`, `status`, `hosts`) |
| `github/`         | the pull request and CI status of the focused pane's branch from api.github.com in its own header element, with an optional token (API 3; rights `status`, `palette`, `network`, `pane.git`) |
| `alarm-list/`     | a template for real plugins of API 3: the open alarms of a server in a sidebar table with a filter editor, a poll timer, the store, a header element, notices, export and import (rights `network`, `panel`, `status`, `palette`; see its README) |
| `pack.sh`         | packs (and optionally signs) a plugin into a `.patina-plugin` file |

## Build

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cargo test                      # the handlers, natively
```

The modules are in `target/wasm32-unknown-unknown/release/` (`hosts_list.wasm`,
`send_selection.wasm`, `alarm_feed.wasm`, `alarm_hint.wasm`, `github.wasm`, `alarm_list.wasm`). The release profile keeps them small (`opt-level = "s"`,
LTO, `panic = "abort"`, stripped).

## Pack, sign, check

```sh
./pack.sh hosts-list target/wasm32-unknown-unknown/release/hosts_list.wasm hosts-list.patina-plugin
```

To sign, create a key pair once with [minisign](https://jedisct1.github.io/minisign/)
and pass both files:

```sh
minisign -G -p plugins.pub -s plugins.key
./pack.sh hosts-list target/wasm32-unknown-unknown/release/hosts_list.wasm \
    hosts-list.patina-plugin plugins.key plugins.pub
```

Patina shows the key at the first install and remembers it for that plugin; a
later version signed with another key, or an unsigned one, gets a clear warning
and needs the user's explicit confirmation (also after the signed plugin was
removed: the key stays remembered). Keep the secret key safe. With a password
on the key, minisign asks for it twice (manifest and module).

Check a file the way an install would (format, manifest, signature, module) and
call it once per call it offers, without installing anything:

```sh
patina --check-plugin hosts-list.patina-plugin
```

The check never sends a request: it reports the requests a plugin asks for
(and refuses the ones Patina would refuse), then calls it again as if every
request had failed. It reads no token.

## Install

Settings → Plugins → "Install from file": enter the path and press "Load" (on
X11 you can also drop the file on the window). The review shows the title,
author, version, signature and every right with a switch, each server the
plugin may contact (off at first) and each channel of another plugin it reads
(on at first); nothing is installed before you press "Install". A plugin that
needs a token gets it in its details afterwards. Plugins live in
`~/.local/share/patina/plugins/<name>/`.

## The plugin file

A `.patina-plugin` file is a plain `ustar` archive with exactly these members
(no folders, no other files):

| Member                  | |
|-------------------------|---|
| `manifest.toml`         | required |
| `plugin.wasm`           | required, a WebAssembly core module (at most 16 MiB) |
| `minisign.pub`          | optional; then also the two signatures below |
| `manifest.toml.minisig` | `minisign -S -m manifest.toml` |
| `plugin.wasm.minisig`   | `minisign -S -m plugin.wasm -t "patina-plugin manifest <line>"` |

The module's signature binds it to this manifest: its trusted comment must be
`patina-plugin manifest ` followed by the second line of
`manifest.toml.minisig` (the signature itself). A manifest and a module signed
for different versions or plugins therefore do not verify together, even with
the same key. `pack.sh` does all of this.

The whole file may be 32 MiB at most.

### manifest.toml

```toml
api = 1                                   # plugin API version
name = "send-selection"                   # [a-z0-9][a-z0-9-]{0,39}: id and folder name
version = "0.1.0"
title = "Send selection"                  # optional (default: name), at most 60 characters
title_de = "Auswahl senden"               # optional
author = "Jane Doe"
description = "Types the selection into the next pane."   # at most 200 characters
description_de = "…"                      # optional
rights = ["palette", "screen.read", "pane.send", "status"]
status_interval = 0                       # optional: 0, or a status call every 5 to 3600 s

[[command]]                               # at most 16; needs the right "palette"
id = "send-selection"
title = "Send selection to the next pane"
title_de = "Auswahl an das nächste Pane senden"
```

Unknown keys are an error. Texts are one line without control or invisible
characters.

API 2 adds these (an `api = 1` manifest with any of them is refused):

```toml
api = 2
rights = ["network", "channel.publish", "channel.read", "status"]   # also "rule.events", "rule.suggest", "pane.git"
refresh_interval = 60                     # optional: 0, or a refresh call every 30 to 86400 s
reads = ["alarm-feed.alarms"]             # channels of other plugins (at most 4); needs "channel.read"

[network]                                 # needs the right "network" (and the other way round)
hosts = ["alarms.example.com", "x.example:8443"]   # 1 to 8 DNS names, optional port; no IP addresses

[secret]                                  # optional: an API token from the system keyring
label = "API token"                       # what the user is asked for (at most 40 characters)
label_de = "API-Token"                    # optional
header = "Authorization"                  # the header it goes in
prefix = "Bearer "                        # optional, put before the token
hosts = ["alarms.example.com"]            # optional: the servers it goes to (default: all of [network])

[[channel]]                               # at most 4; needs the right "channel.publish" (and the other way round)
name = "alarms"                           # full name "<plugin>.alarms"
description = "Open alarms: count and affected hosts"   # at most 120 characters
description_de = "Offene Alarme: Anzahl und betroffene Hosts"   # optional
```

The token header may not be one that frames the request or carries something
else (`host`, `content-length`, `content-type`, `cookie`, `user-agent`,
`accept`, …).

## Rights

| Right         | What the plugin gets |
|---------------|----------------------|
| `palette`     | its `[[command]]`s in the command palette (always shown with the plugin's name) |
| `status`      | a short hint in the header (at most one per second, 80 characters, 1 to 300 s) |
| `hosts`       | a host source for quick connect (at most 1000 hosts) |
| `snippets`    | snippets in the palette (at most 50; they never press Enter) |
| `screen.read` | in command calls only: the visible text and the selection of the active pane (64 KiB each), whether it is live and its host |
| `pane.send`   | type text into the active or the next pane (at most 4 actions per call, 5 sends per 10 s) |
| `network`     | API 2: HTTPS requests to the servers of `[network]` the user approved (each one on its own) |
| `channel.publish` | API 2: publish JSON in its own channels for other plugins |
| `channel.read` | API 2: the channels of other plugins it lists in `reads` that the user approved |
| `rule.events` | API 2: events of the user's rules whose action names the plugin |
| `rule.suggest` | API 2: suggest rules (at most 8); the user accepts each one, and they never run without asking |
| `pane.git`    | API 2, Patina 2.0: in `command`, `status` and `refresh` calls the Git repository of the focused local pane (`git`: branch, upstream, remote host and path) |

`files` and `programs` may appear in a manifest but are always refused in this
version. `screen.read`, `pane.send`, `rule.events`, `pane.git` and every server start switched off at
install; with `screen.read` and `pane.send`, or `screen.read` and `network`,
the plugin is marked **powerful** everywhere. Text sent to a live pane, or to
several panes (broadcast), always waits for the user's confirmation. Every
action is written to the action log (time, plugin, right, pane and result; for
requests the server, status and size; never any content).

## The calls (JSON)

Patina sends one request and reads one answer:

```json
{"api":1,"call":"command","command":"send-selection","lang":"en",
 "pane":{"live":false,"host":null},"screen":"…","selection":"ls -l"}
```

`call` is `command`, `hosts`, `snippets` (once after loading) or `status`,
with API 2 also `refresh`, `fetched`, `rule_event` and `rules` (below); `api` is the manifest's;
`lang` is `en` or `de`. `pane`, `screen` and `selection` are only there in
command calls of a plugin with `screen.read`. Answers (unknown fields are
ignored):

```json
{"hosts":[{"name":"web-1.example.org","user":"ops","connect":"ssh"}]}
{"snippets":[{"name":"Uptime","description":"…","text":"uptime","hosts":["web-1.example.org"]}]}
{"actions":[{"send":{"to":"next","text":"ls -l"}},{"status":{"text":"Done","secs":5}}]}
{"error":"what went wrong"}
```

`to` is `active` (the pane active when the command started) or `next` (the
next pane of that tab). Text to send must not be empty, at most 4096 bytes,
without control characters except line break and tab (`patina_plugin_sdk::sendable` cleans
it). An answer with an unknown action, a `send` in the answer to anything but a
command, or a `publish` in the answer to a command is refused as a whole (and
counts as a failure of the plugin); hosts and snippets that break the rules
are left out.

### Network (API 2)

A plugin has no network of its own. To fetch something it answers a
`command`, `status` or `refresh` call with the requests it wants (at most 2)
and nothing else, plus a `state` it gets back (text, at most 8 KiB):

```json
{"fetch":[{"id":"alarms","method":"GET",
           "url":"https://alarms.example.com/api/v1/alarms?state=open",
           "headers":{"accept":"application/json"},"secret":true}],
 "state":"anything"}
```

Patina checks each request: HTTPS to an approved server and port only, `GET`
or `POST` (with a text `body` of at most 16 KiB), no user or fragment in the
URL (path and query at most 2048 bytes), at most 8 headers out of `accept`,
`accept-language`, `content-type`, `if-none-match`, `if-modified-since` and
`x-*`. It makes the allowed ones in the background and calls the plugin again:

```json
{"api":2,"call":"fetched","for":"refresh","lang":"en","state":"anything",
 "responses":[{"id":"alarms","status":200,"type":"application/json","body":"{…}"},
              {"id":"other","error":"timeout"}]}
```

The answer to `fetched` counts as the answer to the first call (`for`): it may
ask for requests once more, so there are at most two rounds. A response holds
`status`, `type`, `body` (text, at most 64 KiB) and `location` for a redirect,
which Patina never follows; or an `error`: `refused`, `rate-limited`,
`timeout`, `tls` (certificate), `connect`, `too-large`, `not-text`,
`secret-missing`, `secret-locked`, `secret-unavailable` or `failed`. Network
errors are answers for the plugin, never failures. Certificates are checked
against the system's CA bundle; cookies and compression are never used. A
plugin makes at most 10 requests a minute, and one call with its requests
takes at most 30 seconds.

`refresh` comes every `refresh_interval` seconds, for example to fetch a
status; like `status`, its answers never type anything.

### Token (API 2)

With `[secret]`, the user enters the token in the plugin's details and Patina
keeps it in the system keyring (Secret Service), never in a file. The plugin
never sees it: a request with `"secret": true` gets the header (`prefix` and
token) from Patina, only for the servers in `secret.hosts` that the user
approved, and Patina replaces the token with `•••` wherever a response repeats
it. The plugin may not set that header itself. Without a token (none saved, the
keyring locked or missing) the response says so in `error`. A token belongs to
the plugin and its signing key and goes when the plugin is removed.

### Settings fields (API 2, Patina 0.12)

A plugin can have up to 16 settings fields the user fills in on its page
(Settings → Plugins → Settings…). Each `[[setting]]` table is one field:

```toml
[[setting]]
key = "path"                              # [a-z0-9][a-z0-9-]{0,39}, unique
type = "text"                             # text | number | switch | choice | list | secret
label = "Path of the alarm list"          # at most 60 characters; label_de optional
description = "Where the open alarms are." # optional, at most 200; description_de optional
default = "/api/v1/alarms"                # must be valid itself
required = true                           # text and list: not empty (default false)
max_length = 100                          # text: 1 to 512 (default 200); list: per entry 1 to 256 (default 100)
pattern = "/[A-Za-z0-9/_.-]*"             # text and list entries: the whole value must match

[[setting]]
key = "min-count"
type = "number"                           # a whole number from min to max
label = "Show from"
default = 1
min = 1
max = 1000

[[setting]]
key = "severity"
type = "choice"
label = "Count from severity"
options = ["minor", "major", "critical"]  # 2 to 16 values
option_labels = ["Minor", "Major", "Critical"]   # optional, one per option; option_labels_de too
default = "minor"

[[setting]]
key = "hosts"
type = "list"                             # one entry per line; max_items 1 to 64 (default 16)
label = "Only these hosts"

[[setting]]
key = "ticket-token"
type = "secret"                           # at most 3; kept in the system keyring like [secret]
label = "Ticket system token"
header = "X-Api-Key"                      # as in [secret]: header, prefix, hosts
hosts = ["tickets.example.com"]
```

A `switch` has `default = true|false`. Every request of the plugin carries the
values of the fields that are not secrets in `settings` (the defaults until the
user saves others; Patina checks every value before it saves it):

```json
{"api":2,"call":"refresh","lang":"en",
 "settings":{"path":"/api/v1/alarms","min-count":1,"severity":"minor","hosts":[]}}
```

The SDK reads them with `setting_text`, `setting_number`, `setting_switch` and
`setting_list`. A secret field never appears there: a request with
`"secret": "ticket-token"` (SDK: `Fetch::secret_named`) carries its token in
its header, only to its servers, exactly like `"secret": true` does for
`[secret]`. The values are saved in
`~/.config/patina/plugin-settings/<plugin>.toml` (file 600), so an update of
the plugin keeps them; removing the plugin can delete them.

### Channels (API 2)

A plugin with `[[channel]]`s and the right `channel.publish` publishes JSON in
them from the answers to `status` and `refresh` (and their `fetched` calls),
never from a command, so what a pane shows cannot flow into a channel:

```json
{"actions":[{"publish":{"channel":"alarms","data":{"count":2,"hosts":["cam-7.example.org"]}}}]}
```

`channel` is the short name; the full name is `<plugin>.<channel>`. A value
may be at most 16 KiB of JSON, and each channel takes one value in 10 seconds.
Every request of an API 2 plugin except `fetched` carries the channels it may
read that hold data: its own, and the ones of other plugins from `reads` that
the user approved:

```json
{"api":2,"call":"status","lang":"en",
 "channels":{"alarm-feed.alarms":{"data":{"count":2,"hosts":["cam-7.example.org"]},"updated":1766500000}}}
```

`updated` is the time of the publish (Unix seconds). Channels live in memory
only: they are empty until their plugin publishes, and go when it stops. A
request that would be larger than 256 KiB leaves out its largest channels.

### Rule events (API 2)

A user's rule (Settings → Rules) can hand its event to a plugin with the right
`rule.events`:

```json
{"api":2,"call":"rule_event","lang":"en",
 "rule_event":{"rule":"Disk full","trigger":"output","host":"web-1","live":false,
               "exit":1,"command":"df -h","values":{"match":"100%","g1":"/var"}}}
```

`trigger` is `output`, `command_end`, `connection` (then `event`: `opened`,
`closed` or `failed`) or `channel`. `command` and `values` come from the screen
and are only there with `screen.read`. A channel rule adds `channel` and `data`,
but only for a channel the plugin may read (its own or an approved one from
`reads`); otherwise the call is not made. The answer may only show a `status`
hint: `send`, `publish` and `fetch` are refused. A plugin gets one event at a
time and at most 10 a minute. Like the other requests, it carries the
manifest's `api` and the channels the plugin may read.

### Suggesting rules (API 2)

A plugin with the right `rule.suggest` gets the `rules` call once after
loading (and when the right is switched on). It answers with up to 8 rules in
the keys of Patina's `rules.toml` (the SDK has `RuleSuggestion`):

```json
{"rules":[{"id":"disk-full",
  "name":"Disk full: suggest df -h", "name_de":"Platte voll: df -h vorschlagen",
  "description":"When a command reports a full disk, put df -h into the input line.",
  "trigger":"output", "pattern":"No space left on device",
  "panes":"ssh", "hosts":["*.example.org"],
  "action":"suggest", "command":"df -h"}]}
```

- `id`: unique for the plugin, `[a-z0-9][a-z0-9-]{0,39}`.
- `name` (at most 60 characters), `description` (one line): what the user sees;
  `name_de`, `description_de` optional.
- `trigger`: `output` (`pattern`, `regex`, `ignore_case`, `exit`,
  `command_match`), `command_end` (`exit`: `N`, `!=N` or `N-M`;
  `command_match`), `connection` (`event`: `opened`, `closed`, `failed`) or
  `channel` (`channel`: one of the plugin's own channels or one from `reads`
  the user approved; `pattern`).
- Scope, optional: `panes` (`all`, `local`, `ssh`), `hosts`, `groups`.
- `action`: `notice` (`message`), `mark` (`mark`: `block`, `pane`, `tab`),
  `host_note`, `suggest` (`command` or `snippet`), `run` (`command`, run after
  the user approves it) or `plugin` (calls the suggesting plugin itself; it
  needs `rule.events`).
- Placeholders in `command` (`{{host}}`, `{{g1}}`, …) must stand outside quotes,
  arithmetic, `[[ ]]`, `${ }` and the arguments of `let`, `declare`, `read`
  and the like. Patina quotes each value; a value with a backslash or a single
  quote is not put into a command at all.

What Patina does: the suggestions show up in Settings → Rules, where the user
accepts (optionally after changing it) or dismisses each one; a notice tells
about new ones. An accepted rule keeps the plugin as its origin. There is no
key for `enabled`, `automatic`, `cooldown`, `origin` or `plugin`: an unknown
key, or a rule Patina would not accept, drops that suggestion. A suggested rule
never runs without asking; only the user can allow that later, for a rule
whose command is on their allow list. An administrator's policy can turn rules
from plugins off.

### The pane's Git repository (API 2, Patina 2.0)

With the right `pane.git` (off at install), the `command`, `status` and
`refresh` calls carry the Git repository of the focused pane's folder, as
Patina read it with read-only git commands (the SDK has `Request::git`):

```json
"git":{"branch":"feature/x","upstream":"feature/x","remote":{"host":"github.com","path":"owner/repo"}}
```

`branch` is missing for a detached HEAD, `upstream` (the branch's name on its
remote, without the remote's name) without an upstream, `remote` (of the
upstream, else `origin`; host in lowercase without port and user, path without
`.git`) when there is none or Patina does not understand its URL. Credentials
never reach the plugin. The whole member is missing without the right, for a
remote (ssh) pane, outside a repository, when the user switched the Git info
off (Settings → Terminal), and always in `fetched`, `hosts`, `snippets`,
`rules` and `rule_event` calls. Older Patinas refuse a manifest with this
right.

### API 3

`api = 3` (Patina 2.0.0-alpha.4) adds, each described in its chapter of the
plugin book:

* timers: a `start` call once after loading, `{"timers":[{"name":"poll","every_secs":60}]}`
  in any answer, then `timer` calls (`timer_min_interval` in the manifest; no
  right needed); every request carries `now_ms` and `tz`;
* a key-value store per plugin (16 MiB, the functions of the import module
  `patina`; no right needed);
* `notice` actions (no right), a `header` element (right `status`) and
  `notify` desktop notifications (right `notify`);
* `subtitle`, `severity` and `badge` for hosts;
* sidebars and forms (`[[panel]]`, right `panel`, `panel` calls);
* files through Patina's save and open dialog (`file` in the answer, `file`
  calls);
* responses up to 16 MiB (64 MiB with `[network] max_response_mib`), gzip,
  own timeouts, 120 requests a minute, answers up to 16 MiB and up to 64
  actions.

Everything else above stays as it is. An answer of an API 1 or 2 plugin with
anything of API 3 in it is refused, as before.

## The module (ABI)

The module may not import anything (no WASI, no host functions; API 3: only
the store functions of the module `patina`) and exports:

* `memory`
* `patina_alloc(len: i32) -> i32`: memory for the request (0 if not possible)
* `patina_call(ptr: i32, len: i32) -> i64`: handles the request at `ptr` and
  returns where the answer lies: `(address << 32) | length`

Every call gets a fresh instance, so memory never has to be freed and nothing
carries over from one call to the next (API 3: except the store). Limits per
call: 128 MiB of memory, a fuel budget of 2 billion, a time limit of 2 seconds
(a call over it is stopped and counts as a failure), an answer of at most 256
KiB (16 MiB from API 3 on; a request is at most 256 KiB, more for the large
responses of API 3). A plugin that fails three
times in a row is stopped until it is switched on again. The SDK's
`patina_plugin!(handler)` writes both functions for a `fn(&Request) -> Response`;
`patina_plugin_sdk::limits` has the limits above.

## License

The SDK and the example plugins in this folder are licensed under either of
the MIT license (`LICENSE-MIT`) or the Apache License, Version 2.0
(`LICENSE-APACHE`), at your option (`MIT OR Apache-2.0`). A plugin built with
the SDK can therefore use any licence, including a proprietary one. Patina
itself stays under GPL-3.0-or-later; a plugin only talks to it through the
documented JSON interface.
