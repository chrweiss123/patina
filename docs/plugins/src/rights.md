# Rights

A plugin lists the rights it wants in `rights` of its manifest. At install the user confirms
them once, as a list (each one ticked, with a switch), and can take any of them back later.
There are no further questions per function or per call. Patina checks the granted rights at
every action: what the plugin was not granted, it does not get. An action without its right is
refused and written to the action log as "refused".

## All rights

| Right | API | Low-risk | What the plugin gets |
|---|---|---|---|
| `palette` | 1 | on | its `[[command]]`s in the command palette (always shown with the plugin's name) |
| `status` | 1 | on | a short hint in the header; with API 3 an element of its own there ([Notices, header element](display.md)) |
| `hosts` | 1 | on | a host source for quick connect and the host lists |
| `snippets` | 1 | on | snippets in the palette (they never press Enter) |
| `screen.read` | 1 | **off** | in command calls only: the visible text and the selection of the active pane, whether it is live and its host |
| `pane.send` | 1 | **off** | type text into the active or the next pane |
| `network` | 2 | **off** | HTTPS requests to the servers of `[network]` the user approved, each server on its own |
| `channel.publish` | 2 | on | publish JSON in its own channels |
| `channel.read` | 2 | on | the channels of other plugins it lists in `reads` that the user approved |
| `rule.events` | 2 | **off** | events of the user's rules whose action names the plugin |
| `rule.suggest` | 2 | on | suggest rules; the user accepts each one, and they never run without asking |
| `pane.git` | 2 (Patina 2.0) | **off** | the Git repository of the focused local pane: branch, upstream, remote host and path |
| `notify` | 3 | on | desktop notifications, named with the plugin ([Desktop notifications](display.md#desktop-notifications)) |
| `panel` | 3 | on | sidebars of its own (`[[panel]]`), drawn by Patina; see [Sidebars](panels.md) |
| `menu.pane` | 4 | on | entries of its own in a pane's context menu ([Menu entries](extensions.md#context-menu-entries)) |
| `menu.selection` | 4 | **off** | context menu entries for selected text; a click hands it the selection |
| `menu.host` | 4 | on | context menu entries for a host name; a click hands it the name |
| `hover.host` | 4 | **off** | the host name under the pointer, answered with a card ([Cards](extensions.md#cards-on-host-names)) |
| `pane.badge` | 4 | on | badges in the header row of panes to the hosts it names |
| `shortcut` | 4 | on | default shortcuts of its commands, which the user can change |
| `clipboard` | 4 | on | text to the clipboard from a sidebar, after a click ([Building blocks](blocks.md#actions)) |
| `status.bar` | 4 | on | up to two short entries in the header bar beside the meter ([Header bar](extensions.md#entries-in-the-header-bar)) |
| `ioc.enrich` | 6 | **off** | the indicators of compromise the user ticks in the IOC card, on the user's click, answered with verdicts ([IOC lookups](extensions.md#api-6-ioc-lookups)) |
| `files` | – | never | known, always refused in this version (a save or open dialog needs no right: [Files](files.md)) |
| `programs` | – | never | known, always refused in this version |

At install every right the manifest asks for, every server of `[network]` and every channel in
`reads` is ticked: the review is the one confirmation, and the user can untick anything before
pressing Install (and switch it off later). An update signed with the same key keeps what the
user switched off and ticks what is new. Only an update from another publisher (a changed key,
or unsigned where a signed version was) starts with the low-risk rights ("on" above) and every
server off. The system policy can deny rights and servers; those are never ticked.

From a **trusted source** (a repository or a signing key the user marked as trusted) a plugin
installs and updates without the review: it gets every right, server and channel its manifest
asks for, except what the policy denies and what the user switched off for the installed
version. The rights stay visible on its tile and its page, where the user can switch them off
as always. See [Your own repository](repository.md#a-repository-users-trust).

Some features of API 3 need no right at all, because they reach nothing outside the plugin or
the user confirms each use: timers and the clock, the key-value store, notices, host extras,
forms inside a sidebar and the save and open dialogs.

## The rights in detail

### `palette`

The commands of `[[command]]` appear in the palette with the plugin's name. Running one sends a
`command` call with the command's `id`. A command is the only call that may type into a pane.

### `status`

The answer may hold a `status` action: a hint in the header for 1 to 300 seconds, at most 80
characters, at most one per second. With `status_interval` the plugin also gets a `status` call
every N seconds. With API 3 the same right gives the plugin a [header element](display.md#header-element)
of its own (text, icon, colour, tooltip, a click).

```json
{"actions":[{"status":{"text":"3 open alarms","secs":35}}]}
```

### `hosts`

The plugin is a host source: it answers the `hosts` call with up to 1000 hosts. Patina drops any
host that ssh would not take as a host name, or with an invalid user.

```json
{"hosts":[{"name":"db-1.example.org","user":"postgres"},{"name":"web-1.example.org"}]}
```

`connect` may be `ssh` (the default) or `tsh`.

### `snippets`

The plugin answers the `snippets` call (once after loading) with up to 50 snippets. Plugin
snippets never press Enter: a one-line snippet waits on the command line. A snippet whose text
holds a line break is inserted only after the user confirmed it, into any pane: the question
shows the whole text and says that its line breaks can run each line (a shell without
bracketed paste runs each line as it arrives).

```json
{"snippets":[{"name":"Uptime","description":"Load and uptime","text":"uptime","hosts":["web-1.example.org"]}]}
```

Optional scopes as for the user's own snippets: `hosts`, `host_lists`, `profiles`, `local`.

### `screen.read`

Only in a `command` call (the user started it) the request holds `screen` and `selection` of the
active pane (at most 64 KiB each) and `pane` with `live` and `host`. Rule events also carry the
command line and pattern values with this right. Without it, these members are missing.

### `pane.send`

A command's answer may type text:

```json
{"actions":[{"send":{"to":"next","text":"ls -l"}}]}
```

- `to`: `active` (the pane that was active when the command started) or `next` (the next pane of
  that tab).
- `text`: not empty, at most 4096 bytes, no control characters except line break and tab, no
  characters that hide or reorder text. The SDK's `sendable()` cleans a text.
- `enter: true` presses Enter after it. Think twice: the user cannot review the line first.
- At most 4 actions per answer (API 3: 64) and 5 sends per 10 seconds.
- A live pane, or several panes (broadcast), always asks the user first, showing the whole text.

### `network`

See [Network](network.md). Needs `[network]` in the manifest (and `[network]` needs the right).

### `channel.publish` and `channel.read`

See [Data channels](channels.md).

### `rule.events` and `rule.suggest`

See [Rules](rules.md).

### `notify`

API 3: desktop notifications, with the plugin's title in front, at most 10 a minute. See
[Desktop notifications](display.md#desktop-notifications).

### `panel`

API 3: sidebars of its own, declared with `[[panel]]` (the right and the tables come together).
Patina draws them; their answers may open a pane to a host, put a line into the input editor,
run one of the plugin's commands (with that command's rights) or show another of its sidebars.
See [Sidebars](panels.md).

### `clipboard`

API 4: a sidebar's answer may put a text into the clipboard (`copy`), only after a click in the
sidebar: a button, a tile or badge with an `id`, a row action or a form submit. In the answer to
the sidebar's `open` (also one an `open_panel` led to), a selection, a filter text or typing it is
refused and logged. It goes through Patina's clipboard history, which keeps no secrets, and
presentation mode masks it.

### `pane.git`

`command`, `status` and `refresh` calls carry `git`: the Git repository of the focused pane's
folder, as Patina read it with read-only git commands (Patina 2.0; Rust: `request.git`).

```json
{"api":2,"call":"status","lang":"en",
 "git":{"branch":"feature/x","upstream":"feature/x","remote":{"host":"github.com","path":"owner/repo"}}}
```

| Member | What it is |
|---|---|
| `branch` | the local branch; missing when HEAD is detached |
| `upstream` | the name of the upstream branch on its remote, without the remote's name (`feature/x`, not `origin/feature/x`); missing without an upstream |
| `remote` | the remote of the upstream, else `origin`: `host` (a lowercase DNS name without port and user) and `path` (without leading or trailing `/` and without `.git`, such as `owner/repo`); missing when there is no such remote or its URL is not an http(s), ssh, scp-like or git URL |

Credentials in a remote's URL never reach the plugin. `git` is missing without the right, when
the focused pane is a remote (ssh) pane, when its folder is not in a repository, and when the
user switched Patina's Git info off (`git_info`, Settings → Terminal). It is never in
`fetched`, `hosts`, `snippets`, `rules` or `rule_event` calls: keep what you need in the
`state` of a request. Patina 1.0 and older refuse a manifest with this right; a repository
entry of such a plugin gets `min_patina` 2.0.0. See [github](examples/github.md).

Every hand-over is in the action log. With `network` the plugin can send the repository path
and branch to its servers; the review says so, but the combination is not marked powerful (no
screen text is involved).
`patina --check-plugin` hands such a plugin a sample repository (`github.com`,
`octocat/hello-world`, branch `main`), so the check shows the requests it would ask for.

## Powerful plugins

A plugin with `screen.read` and `pane.send` (it can read a terminal and type into one), with
`screen.read` and `network` (it can send what it read to its servers), or with API 3 with
`screen.read` and `channel.publish` (what a command read can stay in its
[store](storage.md) until a background call publishes it), is marked **powerful**
everywhere: in the review, on its tile and in its palette commands. From API 4 on,
`menu.selection` (the selection of a menu entry) and `hover.host` (the host names under the
pointer, without a click) count as reading here like `screen.read`; from API 6 on,
`ioc.enrich` (the values the user ticks) does too. Ask for this combination
only if your plugin cannot work without it; many users will not grant it.

## Design for missing rights

The user may switch any right off, and an administrator can deny rights for every plugin
(`deny_rights` in the system policy). Your plugin should still answer sensibly:

- No `screen.read`: `selection` and `screen` are missing. Say so in a hint instead of guessing.
- No `network`: requests are refused (`"error": "refused"`). Publish or show the problem.
- No `status`: a status action and the header element are refused. Do not rely on them to
  report errors from commands; `{"error": "…"}` always reaches the user, and with API 3 a
  `notice` does too (it needs no right).
- No `notify`: desktop notifications are refused; show a notice instead.
- No `panel`: the sidebars have no palette entry and their calls do not come; keep the
  plugin's commands useful without them.
