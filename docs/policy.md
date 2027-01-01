# System policy (administrators)

An administrator can limit Patina for every user of a machine with
`/etc/patina/policy.toml`. The policy is a set of rules about **rights** (see
[Rights of 3.0](rights.md)) and a few settings that are not rights. It wins over every
setting and every answer of the user, for every subject: the user, plugins, Lua scripts, the
AI, scripts that read secrets and the roles of a relay. What it holds is greyed out with "Set
by the system policy", and Settings → Security & privacy → Policy shows what applies.

- Start from the commented example: `packaging/policy.example.toml` (installed as
  `/usr/share/doc/patina/policy.example.toml`). As it stands it changes nothing.
- The file must be owned by root and writable only by root (`chmod 644`), and so must `/`,
  `/etc` and `/etc/patina`; no symbolic links (on NixOS set `mode = "0644"` for the
  `environment.etc` entry, which copies the file). Otherwise Patina ignores it and says so.
- The format is new in 3.0 and has no connection to the 2.x format. The file must begin with
  `version = 3`. A file without it (every 2.x file) is not used: Patina takes its strictest
  settings and says why, so that an old file never loosens anything by being misread. Write
  the file again from the example.
- If the file cannot be read, or a line or a rule in it cannot be understood, every setting
  is at its strictest until it is fixed. A value of a setting that is not a rule (see
  [Settings that are not rights](#settings-that-are-not-rights)) that is not understood, or
  such a key given twice, makes only that setting strictest; an unknown key is ignored.
  `patina --check-policy` reports each of them.
- Run `patina --check-policy` after every change: it prints what applies and every problem
  (exit code 1 if there is one). `patina --check-policy draft.toml` checks a draft before it
  goes to `/etc`.
- Patina reads the policy when it starts: changes apply from the next start (only the service
  for kept shells reads it again while it runs).
- It limits Patina, not the user (see
  [SECURITY.md](https://github.com/chrweiss123/patina/blob/main/SECURITY.md#system-policy)).

## Rules

The section `[rights]` has five keys. Each may be given once (a key given twice makes the
whole file unusable: two lists of one kind cannot be merged safely), and each holds a list of
strings.

```toml
version = 3

[rights]
deny = ["tunnel.*", "ai.agent.autonomous"]
lock = ["clipboard.history"]
ceiling = ["pane.send=ask_each"]
only = ["net.fetch=api.example.com:443"]
never = ["remote.relay.connect=relay.other.example"]
```

| Key | Entry | Meaning |
|---|---|---|
| `deny` | right pattern | Nobody gets the right, whatever the user allows. |
| `lock` | right pattern | The user cannot change grants for the right in Settings → Security & privacy → Rights & log ("set by policy"). |
| `ceiling` | `pattern=level` | The most open level the right may have: `allow`, `ask`, `ask_each` or `deny`. |
| `only` | `pattern=resource` | The right works only on these resources. `pattern=` with nothing after it: on none. |
| `never` | `pattern=resource` | The right never works on this resource. |

A **right pattern** is an exact id (`net.fetch`), everything below a word (`tunnel.*`, but not
`tunnel` itself) or `*` for all rights. A **resource** is written exactly (ASCII case does not
matter) or as `*.example.com` (any name below it, not `example.com` itself) or `*`. Where a
request has a port, write it into the entry (`api.example.com:443`).

Address literals are compared as addresses, not as text: `::ffff:10.0.0.1`, `[::ffff:10.0.0.1]`,
`010.0.0.1`, `0xa.1` and `167772161` all name `10.0.0.1`, so a `never` line cannot be passed by
another spelling. A relay host whose last part is a number is refused (write an address as a
name or leave it to DNS).

- **The strictest rule wins.** Any `deny`, any `never`, any `only` list that does not name the
  resource and any ceiling below the level refuses or tightens. Nothing in the file switches a
  right on.
- Of several ceilings for one right the strictest applies. `only` lists of one right are
  added up (all entries count); an `only` list that exists but is empty allows nothing.
- A rule that names no right of this Patina (a typo, or a right of a module that is not
  installed) is kept and reported by `patina --check-policy`.
- A rule that cannot be read (`deny = "x"` instead of a list, `ceiling` without `=level`, a
  level that is not one of the four, a right pattern that is not a pattern) makes the file
  unusable. At most 512 entries per key.

## What the rights are

The id of every right and what it permits. A plugin or script can only ask for rights from
this list; a policy with `deny = ["net.*"]` refuses `net.fetch` and `net.token`.

| Right | What it permits |
|---|---|
| `dock.sidebar` | Show a sidebar |
| `dock.pane` | Show its own pane |
| `dock.pane.header` | Add to the pane header |
| `dock.pane.footer` | Add to the pane footer |
| `dock.mark` | Mark text in the terminal |
| `dock.hover` | Show hover cards |
| `dock.menu` | Add context menu entries |
| `dock.command` | Add commands and shortcuts |
| `dock.topbar` | Add to the top bar |
| `dock.statusbar` | Add to the status bar |
| `dock.settings` | Add a settings page |
| `data.channel.publish` | Publish data on a channel |
| `events.pane` | Learn when panes open and close |
| `events.focus` | Learn which pane has the focus |
| `events.host` | Learn which host a pane connects to |
| `events.block` | Learn when a command block ends |
| `events.cwd` | Learn the working folder of a pane |
| `events.prompt` | Learn when the shell shows its prompt |
| `events.output` | Learn that a pane produced output |
| `events.setting` | Learn when a setting changes |
| `events.module` | Learn when a module is switched on or off |
| `events.custom` | Receive events of other modules |
| `pane.read` | Read the text of a pane |
| `pane.selection` | Read the selected text |
| `pane.host` | Read the host of a pane |
| `pane.send` | Type into a pane |
| `commands.invoke` | Run a command of Patina |
| `commands.patina` | Run a command of Patina after you confirm it |
| `commands.patina.risky` | Run a risky command of Patina after you confirm it |
| `files.dialog` | Open or save one file that you choose |
| `dock.open` | Open its own sidebar view |
| `clipboard.write` | Copy to the clipboard |
| `clipboard.history` | Keep a clipboard history |
| `notify.toast` | Show messages in the window |
| `store.use` | Keep its own data |
| `net.fetch` | Reach a server on the network |
| `net.token` | Send a stored token to a server |
| `rules.suggest` | Suggest rules |
| `rules.auto` | Run rule commands without asking |
| `rules.plugin` | Run rules that came from a plugin |
| `fs.read` | Read a file |
| `exec.run` | Start a program |
| `secrets.read` | Read a secret |
| `secrets.list` | List the names of secrets |
| `ai.chat` | Send requests to an AI provider |
| `ai.agent.read` | Let the agent read panes and run commands that only read (see [AI agent](ai-agent.md#rights)) |
| `ai.agent.suggest` | Let the agent suggest commands |
| `ai.agent.confirm` | Let the agent run commands you confirm |
| `ai.agent.allowlist` | Let the agent run allow-listed commands |
| `ai.agent.autonomous` | Let the agent run every command on its own (autonomous mode) |
| `plugin.install` | Install plugins |
| `plugin.run` | Run plugins |
| `plugin.trust.repo` | Trust a plugin repository |
| `plugin.trust.key` | Trust a signing key |
| `plugin.repo.use` | Use a plugin repository |
| `plugin.repo.add` | Add a plugin repository |
| `updates.check` | Check for new versions |
| `updates.install` | Install updates |
| `tunnel.start` | Start an SSH tunnel |
| `tunnel.listen` | Listen on an address for a tunnel |
| `vpn.import` | Import a VPN profile |
| `vpn.start` | Start a VPN for a pane |
| `vpn.endpoint` | Connect to a VPN server |
| `input.history.file` | Keep the input history on disk |
| `input.history.memory` | Keep the input history in memory |
| `evidence.record` | Record evidence logs |
| `session.persist` | Keep shells running in the background |
| `ssh.share` | Share ssh connections |
| `ssh.state` | Read the system state of a host over ssh |
| `tmux.connect` | Connect with tmux |
| `library.use` | Use a team library |
| `remote.relay.connect` | Connect to a relay |
| `remote.direct` | Connect directly to a device |
| `remote.pair` | Pair a device |
| `remote.view` | Watch panes remotely |
| `remote.type` | Type into panes remotely |
| `remote.sessions.existing` | Use the open sessions remotely |
| `remote.sessions.new` | Start new sessions remotely |
| `remote.files` | Reach files remotely |
| `share.start` | Share a pane |
| `share.guest` | Invite guests to a shared pane |
| `share.flagged` | Share a flagged pane |
| `share.view` | Watch a shared pane |
| `share.type` | Type into a shared pane |
| `relay.admin.roles` | Change roles on the relay |
| `relay.admin.settings` | Change the settings of the relay |
| `relay.admin.features` | Switch features of the relay |
| `relay.admin.invite` | Invite people to the relay |
| `relay.admin.remove` | Remove people from the relay |
| `relay.approve` | Approve new people on the relay |
| `relay.block` | Block people on the relay |
| `relay.use.remote` | Use remote access over the relay |
| `relay.use.session` | Use shared sessions over the relay |
| `relay.use.storage` | Use the storage of the relay |
| `relay.folder.read` | Read a folder on the relay |
| `relay.folder.write` | Write to a folder on the relay |
| `relay.folder.manage` | Manage a folder on the relay |

## From the 2.x keys to rules

| 2.x | 3.0 |
|---|---|
| `[plugins] enabled = false` | `deny = ["plugin.install", "plugin.run"]` |
| `deny_rights = [..]` | `deny` the new ids (`screen.read` is `pane.read`, `network` is `net.fetch`, `pane.send` is `pane.send`, …; see the table above) |
| `allowed_servers` | `only = ["net.fetch=host:443"]`, one entry per server, with its port |
| `trusted_sources = false` | `deny = ["plugin.trust.*"]` |
| `trusted_repos`, `trusted_keys` | `only` on `plugin.trust.repo`, `plugin.trust.key` |
| `[rules] allow_automatic = false` | `deny = ["rules.auto", "ai.agent.allowlist", "ai.agent.autonomous"]` |
| `allow_plugin_rules = false` | `deny = ["rules.suggest", "rules.plugin"]` |
| `[updates] mode = "notice"` / `"off"` | `deny = ["updates.install"]` / `["updates.*"]` |
| `[tunnels] enabled = false` | `deny = ["tunnel.*"]` |
| `allowed_kinds` | `only` on `tunnel.start` (`local`, `socks`, `remote`) |
| `loopback_only = true` | `only` on `tunnel.listen` (`127.0.0.1`, `::1`) |
| `[input_editor] history = "memory"` / `"off"` | `deny = ["input.history.file"]` / `["input.history.*"]` |
| `[recording] enabled = false` | `deny = ["evidence.record"]` |
| `[sessions] persistent = false` | `deny = ["session.persist"]` |
| `[ssh] connection_sharing = false` | `deny = ["ssh.share"]` |
| `[tmux] enabled = false` | `deny = ["tmux.connect"]` |
| `[clipboard] history = false` | `deny = ["clipboard.history"]` |
| `[plugin_repos] enabled = false` | `deny = ["plugin.repo.*"]` |
| `user_repos = false` | `deny = ["plugin.repo.add"]` |
| `allowed_keys` | `only` on `plugin.repo.add` (the key is the resource) |
| `[ai] enabled = false` | `deny = ["ai.*"]` |
| `agent = false` | `deny = ["ai.agent.*"]` |
| `agent_forbid = [..]` | `deny` `ai.agent.<level>` for each; `read` forbids the agent |
| `providers` | `only` on `ai.chat`, each provider with its port (`ai.example.org:443`) |
| `[vpn] enabled = false` | `deny = ["vpn.*"]` |
| `profiles`, `endpoints` | `only` on `vpn.import` and `vpn.start` (profile name), `vpn.endpoint` |
| `[remote] enabled = false` | `deny = ["remote.*", "share.*", "relay.*"]` |
| `relays` / `forbidden_relays` | `only` / `never` on `remote.relay.connect` |
| `direct_path = false` | `deny = ["remote.direct"]` |
| `max_trust_level` | `only` on `remote.pair` (the levels `own`, `trusted`, `guest` up to it; `none`: `remote.pair=`) |
| `sharing = false` | `deny = ["share.*"]` |
| `guest_sharing = false` | `deny = ["share.guest"]` |
| `share_flagged = false` | `deny = ["share.flagged"]` |
| `[library] enabled = false` | `deny = ["library.*"]` |
| `urls` | `only` on `library.use` |

## Settings that are not rights

A few settings are numbers, lists of data or switches of a check, not things a subject asks
for. They keep their own keys.

```toml
[plugins]
store_mib = 16

[remote]
max_guest_minutes = 10080
require_security_key = false
preset_relays = ["office=patina-relay://relay.corp.example:7443?mode=tls&fp=ab12..."]

[ai]
levels = true
level_names = ["public", "internal", "confidential", "secret"]
redact = true
redact_categories = ["ip", "host", "user", "secret", "email", "custom"]

[secrets]
max_idle_minutes = 240
max_unlocked_hours = 24
force_screen_lock = false
max_pending_minutes = 30
quick_unlock = "any"
# max_clipboard_seconds = 300   # a limit; leave it out for none
```

- `[plugins] store_mib`: the most one plugin's key-value store holds, 0 to 16 MiB (the default
  and the most). 0: plugins store nothing.
- `[remote] max_guest_minutes`: a guest's access ends after this many minutes at the latest;
  0 allows no guests (and `guest` drops out of the device levels); at most 10080.
- `[remote] require_security_key`: only devices with a security key (YubiKey or another FIDO
  key) connect, either way.
- `[remote] preset_relays`: relays every user gets, `name=` and the invitation line without its
  code (at most 16). Each user still needs an access key for them. Where `only` limits
  `remote.relay.connect`, the hosts and fingerprints of the preset relays are added to it.
- `[ai] levels`, `level_names`: the classification levels of the AI assistant, held on or off,
  with these names (lowest first). `redact`, `redact_categories`: the redaction before sending,
  held on or off, and what it replaces. The policy can hold redaction on; it cannot switch it
  off for the user.

- `[secrets]`: limits on the vault's lock rules. They only tighten: the user's own value stays
  where it is stricter, and the page shows which rules the policy holds.
  `max_idle_minutes` (1 to 240) and `max_unlocked_hours` (4, 8, 12 or 24) cap the idle time and
  the time until a full unlock is needed again; `force_screen_lock = true` keeps "lock with the
  screen" on; `max_pending_minutes` (1 to 30) caps how long accesses wait for an unlock;
  `quick_unlock` is `"any"`, `"tpm"` (keyring unlock is not allowed) or `"off"`;
  `max_clipboard_seconds` (5 to 300) forces a copied secret off the clipboard after at most
  that long (also when the user chose "never"). A value at the top of the range of the other
  keys is no limit; for `max_clipboard_seconds` leave the line out for no limit. A value that
  cannot be read counts as the strictest one.

## Allowed plugins and repositories

Both kinds of table go below `version = 3`, like the rest of the file.

With one or more `[[allowed_plugin]]` tables only the plugins they match are allowed (none if
the list is empty because no table is valid). Each entry has a `key` (the fingerprint of the
plugin's signing key: 64 hex digits, printed by `patina --plugin-tool fingerprint`), a `name`, or
both. Key alone: every plugin signed with
that key. Name and key: that plugin, signed with that key. Name alone: any plugin of that name,
signed or not (weak: anyone can choose a name). At most 64 entries.

```toml
[[allowed_plugin]]
key = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"

[[allowed_plugin]]
name = "jira-status"
key = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0"
```

`[[plugin_repo]]` tables list repositories every user gets; users cannot remove or change them
(Settings marks them as set by the policy). `plugin.repo.use` and `plugin.repo.add` are checked
before every request; a repository the policy does not allow stays in the list, greyed out with the
reason. Users may mark a repository or a signing key as a trusted source (Settings → Plugins & modules → Plugins):
its plugins then install and update without the review, unless they ask for something new that is
risky. `plugin.trust.repo` and `plugin.trust.key` decide whether they may (`deny` them to switch
trusting off, or `only` them to name the repositories and keys that may be trusted); a policy that
takes the right away makes a trusted source an ordinary one again at once.
Each has `name`, `url` (HTTPS) and `key` (the fingerprint of the repository's key, 64 hex digits). At most 16; an address given twice is left out.

```toml
[[plugin_repo]]
name = "Company plugins"
url = "https://plugins.example.com/patina/"
key = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
```

## Where the rules are checked

- The engine checks a request when the feature is used, not only when a page is drawn. A
  right the policy denies is greyed out in Settings (read-only, "Set by the system policy"),
  missing from menus and the palette, and refused if it is asked for anyway.
- A right the policy `lock`s can still be at its default; what is locked is the user's power to
  change it. Settings → Security & privacy → Rights & log marks it "set by policy" and does not offer a grant.
- Settings → Security & privacy → Rights & log lists the grants the user has given, lets the user revoke each of them and
  shows the audit log (the last 2000 decisions: time, subject, right, outcome; names of
  resources only for rights whose resource is a name, never a secret value or the text of a
  command).

## Examples

No SSH tunnels, no AI agent that runs commands on its own, plugins only from your team:

```toml
version = 3

[rights]
deny = ["tunnel.*", "ai.agent.allowlist", "ai.agent.autonomous"]

[[allowed_plugin]]
key = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
```

Plugins may reach two servers only, and the AI only your own provider:

```toml
version = 3

[rights]
only = ["net.fetch=api.example.com:443", "ai.chat=ai.corp.example:443"]
```

No kept shells, no tmux, no clipboard history, no shared ssh connections:

```toml
version = 3

[rights]
deny = ["session.persist", "tmux.connect", "clipboard.history", "ssh.share"]
```
