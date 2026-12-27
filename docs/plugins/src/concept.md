# How plugins work

## A plugin is two files

A plugin is a `.patina-plugin` file: a small archive with

- `manifest.toml`: who the plugin is and what it asks for ([the manifest](manifest.md)),
- `plugin.wasm`: a WebAssembly module, the code,
- optionally a [minisign signature](signing.md) of both.

The user installs it in Settings → Plugins ("Install from file", or from a
[repository](repository.md)). Patina shows a review first: title, author, version, signature
and the rights as one list, each ticked, with a switch to untick it. Nothing is installed before
the user presses **Install**; that is the one confirmation, and nothing asks again later. Plugins
from a source the user marked as trusted install without the review (see Trust below).

## One request, one answer

A plugin does nothing on its own. Patina calls it, and it answers:

```text
   Patina                                   plugin.wasm
     │  request (JSON)                          │
     │  {"api":2,"call":"status","lang":"en"}   │
     │ ───────────────────────────────────────▶ │  handle(request)
     │                                          │
     │  answer (JSON)                           │
     │  {"actions":[{"status":{"text":"3 open alarms","secs":35}}]}
     │ ◀─────────────────────────────────────── │
     │                                          │
   checks the answer against the rights, then acts
```

Every call gets a **fresh instance** of the module: memory starts empty, nothing carries over
from one call to the next. A plugin gets what it needs in the request (see [Calls and
answers](calls.md)); an API 3 plugin also keeps what it wants in its own key-value store
([Storage](storage.md)).

When does Patina call?

| Call | When | Right |
|---|---|---|
| `command` | the user runs one of its palette commands | `palette` |
| `status` | every `status_interval` seconds | `status` |
| `refresh` | every `refresh_interval` seconds (API 2) | none of its own; the answer does what the other rights allow (fetch, publish, a hint) |
| `hosts` | when Patina loads its host sources | `hosts` |
| `snippets` | once after loading | `snippets` |
| `rules` | once after loading (API 2) | `rule.suggest` |
| `rule_event` | a rule of the user hands its event to the plugin (API 2) | `rule.events` |
| `fetched` | the responses to the requests of the previous answer (API 2) | `network` |
| `start` | once after loading (API 3) | none of its own |
| `timer` | at each tick of a timer the plugin started (API 3, [Timers](timers.md)) | none of its own |
| `panel` | the user opens one of its sidebars or does something in it (API 3, [Sidebars](panels.md)) | `panel` |
| `file` | the user chose a file in a save or open dialog the plugin asked for (API 3, [Files](files.md)) | none: the dialog is the confirmation |

## The sandbox

The module runs in [Wasmtime](https://wasmtime.dev/) without WASI and without host functions;
the only exception are the five functions of an API 3 plugin's own key-value store
([Storage](storage.md)). So a plugin has

- no files, no network, no programs,
- no clock of its own (API 3: the time and the time zone come in every request) and no
  randomness,
- 128 MiB of memory, a fuel budget and 2 seconds per call; an API 3 call with a large request
  (a big network answer) gets more of each in proportion.

A plugin that fails three times in a row (a trap, an invalid answer, a call over the time
limit) is suspended until the user switches it on again. All the [limits](limits.md) are on one
page.

## Rights

The manifest asks for rights; the user confirms them once, as a list, in the install review
(each one is ticked there and can be unticked) and can take any of them back at any time. There
are no further questions per function or per call. A plugin with `screen.read` and `pane.send`,
`screen.read` and `network`, or (API 3) `screen.read` and `channel.publish`, is marked
**powerful** everywhere. See [Rights](rights.md).

Patina checks every answer again against the format, the limits and the granted rights. An
answer that breaks the format (unknown action, a `send` outside a command, too large) is refused
as a whole and counts as a failure of the plugin. An action without its right is refused and
logged. A host or snippet that breaks a rule is left out.

## Network without network

A plugin with the right `network` still has no network. It answers with the requests it wants;
Patina checks each one (HTTPS, a server the user approved, a few allowed headers), makes it and
calls the plugin again with the responses. Patina adds the API token when the request asks for
it, so the plugin never sees it. See [Network](network.md) and [Secrets](secrets.md).

## Trust

- **Signatures.** A signed plugin is checked at install and at every load. Patina remembers the
  key at the first install (trust on first use). A later version signed with another key, or
  unsigned, needs the user's explicit confirmation. See [Signing](signing.md).
- **Repositories.** A plugin repository is a signed list on a web server. Patina pins its key
  when the user adds it and only contacts it when the user presses **Fetch**. Plugins from a
  repository must be signed. See [Your own repository](repository.md).
- **Trusted sources.** The user can mark a repository (a company's, say) or a signing key as
  trusted. Its plugins install and update without the review, with every right their manifest
  asks for; the rights stay visible on the plugin's tile. See [Your own
  repository](repository.md#a-repository-users-trust) and [Signing](signing.md).
- **Action log.** Every action of a plugin is logged: time, plugin, right, pane and outcome;
  for requests the server, status and size. Never any content.
- **Safe mode.** `patina --no-plugins` starts a Patina without any plugin.

## The security model in one table

| What could go wrong | What Patina does |
|---|---|
| A plugin reads your files or starts programs | impossible: the module has no imports (API 3: only its own store); a file reaches it only through a dialog the user confirms |
| A plugin sends screen text somewhere | `screen.read` only in commands the user starts; with `network` the plugin is marked powerful; channels are never filled from commands (API 3: a command may keep screen text in the store for a later publish, so `screen.read` with `channel.publish` is marked powerful too) |
| A plugin types a destructive command | `pane.send` only from commands the user starts; a live pane or a broadcast always asks, showing the whole text; never Enter by itself in snippets or sidebar input; control characters refused |
| A plugin talks to the wrong server | only servers of its manifest that the user approved one by one; HTTPS only; no redirects followed |
| A plugin leaks its token | it never sees it; Patina adds it only for its servers and replaces it in responses with `•••` |
| A plugin hangs or eats memory | fresh instance, 128 MiB, fuel and a 2 s limit per call (more only in proportion to a large request); suspended after 3 failures; generous limits on answers, sidebars and stores against endless lists |
| A tampered or swapped plugin file | signature checked at install and every load; key changes need the user's confirmation |
| A plugin runs commands through rules | suggested rules need the user's acceptance one by one and never run without asking |

An administrator can limit plugins further with a system policy (`/etc/patina/policy.toml`):
plugins off, only plugins signed with certain keys, rights that are never granted, the servers
plugins may reach, the repositories users may use, whether (and which) sources may be trusted,
the size of the plugins' stores. The defaults stay open; the policy is for those who want it
stricter. Write your plugin so it still does something
sensible when a right is missing.
