# System policy (administrators)

An administrator can limit Patina for every user of a machine with
`/etc/patina/policy.toml`. Each section below covers one area: plugins and
their repositories, rules, updates, SSH tunnels, the input editor, evidence
logs, persistent sessions, shared ssh connections, tmux, the clipboard history, the AI assistant, the
pane VPN, remote access and team libraries. The policy wins over the user's
settings; what it holds is greyed out with "Set by the system policy", and
Settings → Policy shows what applies.

- Start from the commented example: `packaging/policy.example.toml`
  (installed as `/usr/share/doc/patina/policy.example.toml`). As it stands it
  changes nothing.
- The file must be owned by root and writable only by root (`chmod 644`), and
  so must `/etc` and `/etc/patina`; no symbolic links (on NixOS set
  `mode = "0644"` for the `environment.etc` entry, which copies the file).
  Otherwise Patina ignores it and says so.
- If the file cannot be read or a line cannot be parsed, every setting is at
  its strictest until it is fixed. A value that is not understood, or a key
  given twice, makes only that setting strictest; an unknown key is ignored.
  `patina --check-policy` reports each of them.
- Run `patina --check-policy` after every change: it prints what applies and
  every problem (exit code 1 if there is one). `patina --check-policy draft.toml`
  checks a draft before it goes to `/etc`.
- Patina reads the policy when it starts: changes apply from the next start
  (only the service for [kept shells](#persistent-sessions) reads it again
  while it runs: `[sessions]` and `[remote]` apply to it within seconds).
- It limits Patina, not the user (see [SECURITY.md](https://github.com/chrweiss123/patina/blob/main/SECURITY.md#system-policy)).

## Plugins

The section `[plugins]` limits what plugins may do, for every user. Without
it plugins are open: users confirm a plugin's rights once when they install
it.

```toml
[plugins]
enabled = true            # false: no plugin is installed or loaded
# Rights no plugin gets, whatever the user allows. Known rights: palette,
# status, hosts, snippets, screen.read, pane.send, network, channel.publish,
# channel.read, rule.events, rule.suggest, pane.git, notify, panel, files,
# programs, menu.pane, menu.selection, menu.host, hover.host, pane.badge,
# shortcut, clipboard, status.bar
deny_rights = ["screen.read"]
# Servers plugins may reach (without the line: any the user approves)
allowed_servers = ["api.example.com", "*.corp.example.com"]
trusted_sources = true    # see Trusted plugin sources below
# trusted_repos = [...]
# trusted_keys = [...]
store_mib = 16            # see Plugin stores below

# With one [[allowed_plugin]] or more, only the plugins they match are allowed:
[[allowed_plugin]]
key = "RWQ..."
```

| Key | What it does |
|---|---|
| `enabled` | `false` switches plugins off (also repositories and trusted sources) |
| `deny_rights` | rights no plugin gets; a denied right is never ticked in the review and never granted from a trusted source. Includes the rights of plugin API 3: `notify` (desktop notifications) and `panel` ([plugin sidebars](plugin-sidebars.md)); `status` covers the header element too. The rights of plugin API 4: `menu.pane`, `menu.selection`, `menu.host`, `hover.host`, `pane.badge`, `shortcut`, `status.bar` ([extensions](plugins.md#plugin-api-4)), `clipboard` (copying from a sidebar). `files` and `programs` are refused in this version anyway; a plugin's save or open dialog needs no right (the user picks each file) |
| `allowed_servers` | the servers plugins may reach; an empty list allows none |
| `trusted_sources`, `trusted_repos`, `trusted_keys` | whether and which repositories and signing keys users may trust ([below](#trusted-plugin-sources)) |
| `store_mib` | the size of the plugins' key-value stores ([below](#plugin-stores)) |
| `[[allowed_plugin]]` | only plugins that match an entry: `key` alone (every plugin signed with it), `name` and `key`, or `name` alone (weak) |

A right id that is not known (a typo) denies every right, until it is fixed.

## Plugin stores

Plugins of API 3 have a key-value store of their own (at most 16 MiB each, in
`~/.local/share/patina/plugin-data/<plugin>/`). `[plugins] store_mib` lowers
that limit for every plugin:

```toml
[plugins]
store_mib = 4   # 0 to 16 MiB; 0: plugins store nothing. More than 16 is 16.
```

A value that is not understood (not a whole number, negative) turns the stores
off. Stores that already hold more keep what they hold; they only cannot grow.

## Plugin repositories and SSH tunnels

```toml
[plugin_repos]
enabled = true        # false: no plugin repositories, plugins only from files
official = true       # false: the official repository is off
user_repos = true     # false: users cannot add repositories of their own
# Users may add only repositories with one of these keys (line 2 of the
# repository's minisign.pub). Without this line: any key; empty: none.
# allowed_keys = ["RWQ..."]

# Repositories every user gets; users cannot remove or change them.
[[plugin_repo]]
name = "Company plugins"
url = "https://plugins.example.com/patina/"
key = "RWQ...the key of the repository..."

[tunnels]
enabled = true                                # false: no SSH tunnels at all
allowed_kinds = ["local", "socks", "remote"]  # the kinds that may start
loopback_only = false                         # true: listen on 127.0.0.1 or ::1 only
```

- `[plugins] enabled = false` switches the repositories off as well.
  `allowed_servers` does not apply to repositories; plugins installed from a
  repository still need to pass `[[allowed_plugin]]` and `deny_rights`.
- A `[[plugin_repo]]` without a valid name (one line, at most 60
  characters), `https://` address and key, or with an address given before, is
  left out and reported. At most 16 are used.
- `loopback_only` decides the listen address Patina asks for. For remote
  tunnels the SSH server decides in the end: with `GatewayPorts yes` it
  listens on all its addresses anyway. To rule out listeners on SSH hosts,
  leave `"remote"` out of `allowed_kinds`.
- A value that is not understood makes that setting strictest (repositories
  off, no tunnel kind allowed, loopback only).

### Trusted plugin sources

Users can mark plugin repositories and signing keys as trusted (Settings →
Plugins); plugins from them install and update without the rights review.
This is open by default; the policy can switch it off or limit it:

```toml
[plugins]
trusted_sources = true   # false: nothing can be trusted, every install shows the review
# Only these repositories (address) and signing keys (key line) may be trusted.
# Without the line: any; an empty list: none.
# trusted_repos = ["https://plugins.example.com/patina/"]
# trusted_keys = ["RWQ..."]
```

- The check applies at every install: a source the user marked before the
  policy forbade it is no longer trusted (the mark stays but has no effect).
- `[plugins] enabled = false` switches trusted sources off as well;
  `deny_rights` and `allowed_servers` still apply to plugins from trusted
  sources (they never get a denied right or a server that is not allowed).
- A value that is not understood makes that setting strictest (nothing
  trusted, no repository, no key).

More in [Plugins](plugins.md#trusted-sources) and
[SSH tunnels](tunnels.md#system-policy).

## Rules and updates

```toml
[rules]
allow_automatic = true      # false: rules never run a command without asking
allow_plugin_rules = true   # false: plugins cannot suggest rules; rules from a plugin do not run

[updates]
mode = "auto"               # "auto", "notice" (shown; the administrator installs) or "off"
```

- `allow_automatic = false` holds every rule run behind its question, whatever
  the user chose ([Rules](rules.md)). The [AI agent](ai-agent.md#rights) then
  does not offer its rights levels "Allow list" and "Autonomous" either: no command
  runs without asking.
- `mode = "notice"` shows new versions but Patina installs nothing; `"off"`
  does not check at all ([Updates](updates.md)).
- A value that is not understood counts as `false` (rules) or `"off"`
  (updates).

## Input editor

```toml
[input_editor]
history = "file"      # "file", "memory" (this session only) or "off"
```

- `history` is the most the [input editor](input-editor.md)'s history may
  keep. `"memory"` keeps it off the disk (the user can still choose "off"),
  `"off"` keeps nothing. Patina then neither reads nor writes
  `input-history.json`, and the [semantic search](semantic-search.md) index
  leaves the history out; a file left from before stays until the user also
  picks "this session only" or off (or deletes the whole history).
- A value that is not understood means `"off"`.
- The input editor itself stays available; its text goes the same way as
  typed input.

## Evidence logs

```toml
[recording]
enabled = true        # false: no evidence logs can be started (by hand or automatically)
```

- With `enabled = false` the context menu and the command palette offer no
  "Start evidence log", Ctrl+Shift+Alt+L only says that the policy turned
  evidence logs off, and no log starts automatically ("Start automatically for
  hosts" shows "Set by the system policy"). Logs written before stay where they
  are, and users can still search, read and export them.
- A value that is not understood counts as `false`. The policy can only switch
  evidence logs off, never force them on.
- The record of remote access (`remote-access-<time>.log`, who connected and
  shared what, never screen contents) is written whatever this key says.

More in [Evidence log](evidence-log.md).

## Persistent sessions

```toml
[sessions]
persistent = true     # false: Patina never keeps shells running in the background
```

- With `persistent = false` the setting "Keep shells running in the
  background" (Settings → General) is off and shows "Set by the system policy";
  every shell ends with its window as usual. A session service that still runs
  re-reads the policy at every connection and every few seconds, and ends
  itself and its shells when the policy forbids them. A policy file that
  cannot be used for a moment (a typo, being saved) only refuses new kept
  shells: the running ones stay until it is fixed or forbids them.
- A value that is not understood counts as `false`. The policy can only forbid
  kept shells, never force them on.

More in [Persistent sessions](persistent-sessions.md).

## Shared ssh connections

```toml
[ssh]
connection_sharing = true   # false: Patina never shares one ssh connection between panes
```

- With `connection_sharing = false` Patina adds no `ControlMaster` options to
  host panes: every pane logs in on its own, and the rows under "Shared ssh
  connections" in Settings → Hosts & Broadcast show "Set by the system policy".
- It only governs Patina's own options. Sharing set up in an ssh configuration
  file (the user's `~/.ssh/config` or `/etc/ssh/ssh_config`) is ssh's business;
  to forbid that too, use ssh's own configuration.
- A value that is not understood counts as `false`. The policy can only switch
  sharing off, never force it on.

More in [Shared ssh connections](ssh-sharing.md).

## tmux

```toml
[tmux]
enabled = true        # false: no "Connect with tmux"
```

- With `enabled = false` the command palette offers none of the tmux commands
  and no tmux connection starts.
- A value that is not understood counts as `false`. The policy can only switch
  the integration off, never force it on.

More in [tmux](tmux.md).

## Clipboard history

```toml
[clipboard]
history = true        # false: Patina keeps no history of its copies
```

- With `history = false` Patina keeps none of its copies in memory, and the
  setting "Clipboard history" in Settings → Terminal shows "Set by the system
  policy". Copying itself works as always.
- A value that is not understood counts as `false`. The policy can only switch
  the history off, never force it on.

More in [Clipboard history](clipboard-history.md).

## AI assistant

```toml
[ai]
enabled = true        # false: the AI assistant sends no request
agent = true          # false: no agent mode (the chat stays)
agent_forbid = ["autonomous", "allowlist"]   # rights levels of the agent not offered
providers = ["ai.example.org", "localhost:11434", "*.corp.example"]
levels = true         # classification levels held on (false: held off)
level_names = ["public", "internal", "confidential", "secret"]   # lowest first
redact = true         # redaction before sending held on (false: held off)
redact_categories = ["ip", "host", "user", "secret", "email", "custom"]
```

- With `enabled = false` the assistant sends nothing to any provider, whatever
  the user set up; the settings page and the chat say so.
- With `agent = false` the [agent mode](ai-agent.md) cannot start and sends
  nothing; the chat is not affected. Without the assistant there is no agent
  mode either.
- `agent_forbid`: the [rights levels](ai-agent.md#rights) of the agent that
  cannot be chosen (`read`, `suggest`, `confirm`, `allowlist`, `autonomous`); the
  agent uses the next lower allowed level. `"read"` forbids the agent mode. A
  value that is not understood forbids every level but `read`.
- A value that is not understood counts as `false`. The policy can only switch
  the assistant off, never force it on.
- `providers`: requests go only to providers whose URL has one of these hosts:
  `name`, `name:port`, `*.suffix` (as `allowed_servers`) or an IP address
  (`127.0.0.1:11434`, `[::1]:11434`); without a port, 443. The list matches the
  URL, not the provider's name, which the user can change. An empty list allows
  none.
- `levels`, `redact`: `true` holds the [classification levels or redaction](ai-assistant.md#classification-levels)
  on, `false` off; the settings page shows them locked. `level_names` (2 to 8
  different names) replaces the user's names; `redact_categories` (`ip`,
  `host`, `user`, `secret`, `email`, `custom`) what redaction replaces.
- A value that is not understood: no provider (`providers`), levels on
  (`levels`, `level_names`), redaction of everything (`redact`,
  `redact_categories`).

More in [AI assistant](ai-assistant.md).

## VPN for panes

```toml
[vpn]
enabled = true                       # false: no VPN for any pane, no import
profiles = ["office"]                # only profiles with these names
endpoints = ["vpn.corp.example"]     # only peers at these hosts (exact, any port)
```

- With `enabled = false` the context menu and the palette offer no VPN, the
  VPN settings page imports nothing and no tunnel starts.
- `profiles` and `endpoints` are checked when a profile is imported and again
  each time a tunnel starts. Leave them out to allow any.
- A value that is not understood makes that setting as strict as possible (no
  VPN, no profile, no endpoint).

More in [VPN for a pane](vpn.md).

## Remote access

```toml
[remote]
enabled = true                # false: no remote access at all (no relay, no direct path)
preset_relays = ["office=patina-relay://relay.corp.example:7443?mode=tls&fp=ab12…"]
relays = ["ab12…", "relay.corp.example"]   # only relays with these fingerprints or hosts
forbidden_relays = ["relay.other.example"] # never these
direct_path = false           # false: no direct path and no pairing directly
max_trust_level = "trusted"   # own, trusted, guest or none (no device is let in)
max_guest_minutes = 60        # a guest's access ends after this at the latest (0: no guests)
require_security_key = true   # only devices with a security key connect, either way
sharing = true                # false: no pane can be shared, offers from others are declined
guest_sharing = true          # false: no one-time codes for guests
share_flagged = true          # false: panes on hosts of the hint patterns or with a VPN cannot be shared
```

- Preset relays (at most 16, `name=` followed by an invitation line without the code) appear
  in every user's relay list and cannot be edited or removed there; each user still needs an
  access key (an invitation) for them.
- `relays` allows only the relays it names (preset relays are always allowed);
  `forbidden_relays` names relays that are never contacted, presets included. Both take
  fingerprints or hosts.
- A device whose level is above `max_trust_level` counts as a device of that level: it needs
  that level's confirmation and gets at most its rights. Its own level counts again once the
  policy allows it. Pairing and "Change" offer only allowed levels. With `none`, no paired
  device is answered and running connections end.
- `max_guest_minutes` is at most 7 days (10080).
- With `share_flagged = false` a pane with a VPN counts as flagged even if the user switched
  the VPN hint off, and a shared pane that becomes flagged (it connects to a host of the hint
  patterns, gets a VPN) stops being shared at once. The hint patterns are the user's.
- With `require_security_key = true`, a device without a security key gets no answer, is not
  dialled and its running connections end; "Change" → "Security key" sets one up.
- A value that is not understood makes that setting as strict as possible: no remote access,
  no relay, no direct path, level `none`, no guests, a security key required, no sharing.
- The outer TLS layer of relay connections is always post-quantum; an `outer_pq_only` key of
  older policies is accepted and ignored.
- The emergency stop is always available, whatever the policy says.

More in [Remote access: pairing and devices](remote-devices.md),
[relays and the direct path](remote-paths.md) and [Live sharing](sharing.md).

## Team libraries

```toml
[library]
enabled = true                                       # false: no team library at all
urls = ["https://git.corp.example/ops/library.git"]  # only these URLs
```

- With `enabled = false` the "Team library" settings page adds, fetches and
  publishes nothing; items already taken from a library stay as the user's own.
- `urls` allows only these URLs (compared exactly). The page offers each of them
  with one click, so the list also presets the libraries of a team. Leave it out
  to allow any.
- A value that is not understood makes that setting as strict as possible (no
  library, no URL).

More in [Team library](team-library.md).
