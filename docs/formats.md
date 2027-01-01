# Files and formats

Where Patina keeps its files, which format each one has, how a file moves to a newer format
and what stays stable.

## Where Patina keeps its files

| Folder | Path | Holds |
|---|---|---|
| config | `~/.config/patina/` (`$XDG_CONFIG_HOME`) | your settings and lists, and `format-3`, the marker that these folders are those of 3.0 |
| state | `~/.local/state/patina/` (`$XDG_STATE_HOME`) | session, histories, log, crash reports, the caches of relay teams |
| data | `~/.local/share/patina/` (`$XDG_DATA_HOME`) | installed plugins and their data, plugin keys, repository cache, team libraries, the encrypted secrets vault |
| cache | `~/.cache/patina/` (`$XDG_CACHE_HOME`) | update downloads (emptied before and after) |
| runtime | `$XDG_RUNTIME_DIR/patina/` | the instance socket, temporary files |
| recording folder | `~/Documents/patina-protokolle/` or the folder set in the settings | evidence logs, scrollback saves, exports of the log |
| system | `/etc/patina/policy.toml` | the policy of your administrator (read only) |
| keyring | the Secret Service of your desktop | plugin tokens and secret plugin settings, API keys and tokens, saved passwords, VPN, relay and device keys (the [secrets vault](#secrets-vault) is a file of its own) |

The folders of an earlier Patina stay beside them as `patina.vor-3.0` (see
[Upgrading to 3.0](upgrading-to-3.md)); Patina 3.0 reads nothing in them.

Patina's folders get mode 700 and its files mode 600. Patina never follows a link when it
writes a file, reads every file with a size limit and writes nowhere else unless you choose
the place (an export, a download). On remote hosts it changes files only when you upload,
rename or delete one (see [Drag and drop](drag-and-drop.md) and the
[file browser](file-browser.md)).

## All files

"Stable" means the format is kept within a major version (see [Stable from 1.0](#stable-from-10)).
"Exported" means [Export and import](export-import.md) can carry it to another computer.

| File | Folder | What it holds | Format version | Stable | Exported | Since |
|---|---|---|---|---|---|---|
| `config.toml` | config | settings, shortcuts, profiles | `version = 1` | yes | yes | 0.4.0 |
| `settings.toml` | config | the plain settings of the settings window: only the values that differ from the default; a key Patina does not know is kept | none | yes | yes (with `config.toml`, as the settings of an export) | 3.0.0 |
| `modules.toml` | config | the modules you switched on or off (only those that differ from what the module brings) | `version = 1` | yes | no | 3.0.0 |
| `bars.toml` | config | the items of the head bar, pane header, pane footer and status bar, the places of the sidebar views and the widths of the docks ([customise mode](customize.md#the-file)) | `version = 1` | yes | no | 3.0.0 |
| `rights.toml` | config | the answers "Always" and the levels of the [Rights & log page](rights.md) | `version = 1` | yes | no | 3.0.0 |
| `check-profiles/<name>.toml` | config | your own [check profiles](check-profiles.md) | none | yes | no | 2.5.0 |
| `triage/<name>.toml` | config | your own [triage sets](soc-timeline-triage.md) | none | yes | no | 2.6.0 |
| `inventory.json` | config | the [host inventory](hosts.md#the-host-inventory): typed-in hosts, tags and groups, host notes, connection types and host info | `"version": 1` | yes | partly (host lists, notes and connection types) | 3.0.0 |
| `snippets.toml` | config | snippets | `version = 1` | yes | yes | 0.6.0 |
| `layouts.toml` | config | saved layouts | `version = 1` | yes | yes | 0.7.0 |
| `rules.toml` | config | rules | `version = 1` | yes | yes | 0.11.0 |
| `tunnels.toml` | config | SSH tunnels | `version = 1` | yes | yes | 0.12.0 |
| `workspaces.toml` | config | workspaces (layout, hosts, snippets, environment) | `version = 1` | yes | yes | 2.0.0 |
| `serial.toml` | config | serial consoles (device, speed, framing) | `version = 1` | yes | no | 2.0.0 |
| `vpn.toml` | config | WireGuard profiles for the VPN of a pane, without keys (those are in the keyring) | `version = 1` | yes | yes | 2.0.0 |
| `relays.toml` | config | registered relays, the relays of each paired device, the direct path; no keys (those are in the keyring) | `version = 1` | yes | no | 2.0.0 |
| `devices.toml` | config | paired devices of the remote access and this device's public keys (the private keys and pair secrets are in the keyring) | `version = 1` | no | no | 2.0.0 |
| `broadcast-selections.json` | config | saved broadcast selections | `"version": 1` | yes | yes | 0.9.0 |
| `plugin-repos.toml` | config | registered plugin repositories (key fingerprints), the newest list accepted from each, the repositories looked at once a day and the trusted sources (repositories and signing keys); every choice is off until you make it | `version = 1` | yes | no | 0.12.0 |
| `ai.toml` | config | the providers of the [AI assistant](ai-assistant.md), without keys | none | internal | no | 2.0.0 |
| `wiki.toml` | config | the BookStack wiki [documentation](ai-docs.md) is uploaded to, without the token | none | internal | no | 2.0.0 |
| `confluence.toml` | config | the Confluence site [documentation](ai-docs.md#confluence) is uploaded to, without the token | none | internal | no | 2.0.0 |
| `ai-levels.toml` | config | the [classification levels and redaction](ai-assistant.md#classification-levels) of the AI assistant | none | internal | no | 2.0.0 |
| `themes/<name>.toml` | config | your own colour schemes (Patina never writes them) | optional `version = 1` | yes | yes | 0.6.0 |
| `runbooks/<name>.md` | config | your [runbooks](runbooks.md) (Markdown) | none | – | no | 2.0.0 |
| `/etc/patina/policy.toml` | system | the policy of your administrator | `version = 1` | yes | no | 0.11.0 |
| `<name>.patina-export` | where you save it | an export | `format = 1` to `5` | yes | – | 0.9.0 |
| `<label>-<time>.log` | recording folder | an evidence log (never rewritten) | first line `# Patina evidence log 1` | yes | no | 0.13.0 |
| `session.json` (+ `session.json.lock`) | state | windows, tabs, panes (a layout page per tab), folders of the last session | `"version": 2` | internal | no | 0.4.0 |
| `secrets-access.log` | state | the [access log](secrets.md) of script requests to the secrets socket, three files of 256 KiB, never a value | none | – | no | 2.4.0 |
| `host-history.json` | state | recently used hosts | `"version": 1` | internal | no | 0.5.0 |
| `broadcast-history.json` | state | recently broadcast commands | `"version": 1` | internal | no | 0.9.0 |
| `input-history.json` | state | the history of the input editor | `"version": 1` | internal | no | 0.13.0 |
| `recovery.json` | state | windows, tabs, folders and hosts to offer after a crash when restoring the session is off (no output) | `"version": 2` | internal | no | 1.0.0 |
| `running` | state | the run marker of the Patina that owns the session (removed on a clean exit) | first line `patina-running 1` | internal | no | 1.0.0 |
| `last-seen-version`, `crash-acknowledged` | state | one value per line | by name | internal | no | 0.6.0 |
| `plugin-keys.toml` | data | the key fingerprints of plugin authors you trusted | `version = 1` | internal | no | 0.8.0 |
| `plugin-consent/<plugin>.toml` | data | what you decided about an installed plugin: switched on, the rights and servers you granted, and what it had asked for (a missing or broken file means off, nothing granted) | none | internal | no | 3.0.0 |
| `plugin-settings/<plugin>.toml` | data | the values of a plugin's settings page; secret values are in the keyring, never here | none | internal | no | 3.0.0 |
| `plugin-data/<plugin>/store.json` | data | what a plugin stores between runs | `"version": 1` | internal | no | 2.0.0 |
| `secrets/vault` | data | the [secrets vault](#secrets-vault), encrypted as a whole (names too) | first line `PATINA-SECRETS-VAULT 1` | yes | no | 2.4.0 |
| `secrets/vault2` (+ `vault2.lock`) | data | the secrets vault of 3.1, [format 2](vault-format.md); the file of 3.0 is imported once and kept (`vault.vor-3.1`) | magic and version in the preamble | yes | no | 3.1.0 |
| `secrets/vault2.kdbx-keys` | data | the keys of the KeePass files that [unlock with the vault](secrets.md#unlock-with-the-vault), encrypted and bound to the vault ([format](vault-format.md#key-file-of-the-keepass-files)); not part of backups; a rekey writes `.next` beside it until the file has the new key | `PTNKKEYS` and a version in the header | yes | no | 3.2.0 |
| `library/<id>/library.json` (+ `repo.git/`) | data | a [team library](team-library.md): name, URL, branch, what was last synced, the bare clone | `"version": 1` | internal | no | 2.0.0 |
| `patina.log`, `plugins.log`, `rules.log`, `crash-<time>.txt` | state | logs and crash reports (text for people) | none | – | no | 0.6.0 to 0.11.0 |
| `ai-requests.log` | state | the [AI request log](ai-assistant.md#request-log): one tab-separated line per request, no content | none | – | no | 2.0.0 |
| `sessions/patina.log`, `sessions/crash-<time>.txt` | state | the log and crash reports of the [session service](persistent-sessions.md) (text for people) | none | – | no | 2.0.0 |
| `team/<relay>.log` | state | the team log of a relay with [management](relay-management.md), as the relay sent it; verified again in full on every load, a cache that is fetched again when it does not verify | first bytes `PATINA-TEAM-CACHE-1` | internal | no | 2.3.0 |
| `team/<relay>.objects` | state | the shared objects of a relay ([sharing](relay-sharing.md)) exactly as the relay sent them, still end-to-end encrypted (no keys, no names), and since 3.3 the last version seen of objects the relay no longer lists (records starting with `GONE`, skipped by older versions); what does not decode is fetched again | first bytes `PATINA-TEAM-OBJECTS-1` | internal | no | 2.3.0 |
| relay team item | keyring | per relay with management (schema `io.github.chrweiss123.Patina.RelayTeam`): the pinned start (genesis) and newest verified head of its team log, and the seed of this device's storage key at that relay | lines `genesis=`, `head=`, `storage_seed=` | internal | no | 2.3.0 |
| `search/index.jsonl`, `search/vectors.f32` | state | the index of the [semantic search](semantic-search.md) (vectors and pointers, no text) | `"v": 1` in the head line | internal | no | 2.0.0 |

`<relay>` is the relay's fingerprint without the colons. The `team/` folder has mode 700 like
the others; deleting it costs only a new download (the pins in the keyring still refuse a
rolled back or forked log).

Plugin archives (`.patina-plugin`), plugin manifests (`plugin.toml`) and the repository `index.json` belong to
the [plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/), which describes
their formats and API levels. Shell integration scripts, scrollback temp files and update
downloads are written anew each time and are no data formats.

## Secrets vault

`secrets/vault` in the data folder (folder 700, file 600, written to a temporary file, flushed
and renamed into place, never through a link; writers take turns through the empty lock file
`secrets/vault.lock`) holds the secrets of Patina Secrets. Everything
but the header is encrypted; numbers are big-endian.

| Part | Bytes | Content |
|---|---|---|
| magic line | 23 | `PATINA-SECRETS-VAULT 1` and a line feed |
| KDF | 1 + 12 | `1` = Argon2id version 0x13 (RFC 9106); memory in KiB, passes, lanes (`u32` each) |
| salt | 32 | random from the kernel, new for every password |
| cipher | 1 + 24 | `1` = XChaCha20-Poly1305; the nonce, random from the kernel, new for every write |
| second factor | 1 (+ …) | `0` none; `1` FIDO2 `hmac-secret`: credential id length (`u16`), credential id (1 to 1024 bytes), `hmac-secret` salt (32), credential public key (P-256, uncompressed, 65) |
| length | 4 | length of the ciphertext with its 16-byte tag |
| ciphertext | rest | the entries; nothing may follow |

The key (256 bits) is HKDF-SHA-512 over the Argon2id output of the password and, with a
security key, its `hmac-secret` answer: both are needed. The whole header is the associated
data of the encryption, so changing any byte of it, or of the ciphertext, makes the file not
open; Patina then says the same as for a wrong password. Argon2id needs at least 256 MiB and 3
passes; Patina writes 512 MiB, 3 passes, 4 lanes. A vault written with weaker parameters than
the current ones is encrypted again with them when it is unlocked (a later version can raise
them); one with parameters below the minimum is refused like a wrong password. One above 1 GiB,
6 passes or 8 lanes (twice what Patina writes, about four times its work) is refused before any
key work, with its own message that says the file asks for more memory or time than Patina allows:
a damaged or hostile file must not make Patina allocate gigabytes or compute for minutes. A
version that writes stronger parameters raises this limit first.

The plaintext is the number of entries (`u32`), then per entry, sorted by name: name (`u8`
length), value (`u32` length), user name (flag `u8`, then `u16` length), note (`u32` length),
approval level (`u8`: 0 free, 1 confirm, 2 confirm and touch, 3 blocked), created and changed
(`i64` Unix seconds), the places where it is used (`u16` count, each `u16` length and UTF-8
text). Zero bytes pad it to a multiple of 1 KiB, so the file size tells little about the
content. The file is at most 16 MiB.

## patina-relay

The [relay](relay.md) reads its config file and writes only into the state folder named there
(`state_dir`, mode 700, owned by the user that runs it); its files have mode 600, are written to
a temporary file and renamed into place (the team log is appended and synced), and it follows no
link.

| File | Folder | What it holds | Format version | Stable | Since |
|---|---|---|---|---|---|
| `relay.toml` | `/etc/patina-relay/` or `$PATINA_RELAY_CONFIG` | the config, written by you (the relay never writes it); unknown keys are refused | none | yes | 2.0.0 |
| `identity.key` | state | the relay's identity key, the fingerprint Patina pins (secret; never in a backup) | first line `patina-relay identity v1` | yes | 2.0.0 |
| `store.json` (+ `store.lock`) | state | open invitations (SHA-384 of the code; `team`: the log entry of an invitation made in Patina, 2.3), redeemed access keys (only a hash of their public half), `admin_code`: the hash of the unused one-time admin code (2.3) | none (fields are added with defaults) | internal | 2.0.0 |
| `team/log.bin` | state | the signed, append-only team log: each entry its length (`u32`, big-endian) and its bytes, kept byte for byte (the signatures cover them) | per entry, by the team protocol of relay protocol 2 | yes | 2.3.0 |
| `team/objects/<folder>/<object>` | state | one end-to-end encrypted object per file (32 hex digits each), exactly as a member sealed it | by the team protocol of relay protocol 2 | yes | 2.3.0 |
| `team/pending.json` | state | the access keys that wait for approval (verifier, invitation name, since when) | none | internal | 2.3.0 |
| `<file>` of `patina-relay backup` | where you save it | `store.json`, the team log, the approval queue and the objects (not the identity key), with a SHA-384 checksum against damage | `PATINA-RELAY-BACKUP` and version `1` at the start | yes | 2.3.0 |

"Stable" means a newer patina-relay of the same major version reads it: the identity key and
the config file since 2.0, the team log, the objects and backups of version 1 since 2.3.
`store.json` and `team/pending.json` are internal; a relay of 2.2 or older ignores the fields of
2.3 in `store.json` and drops them on its next write, and refuses a `relay.toml` with the
`[storage]` limits of 2.3. Patina and patina-relay of 2.3 speak relay protocol 2 and refuse
2.0–2.2 both ways, so a relay that holds a team is not taken back to 2.2.

## Format versions

- TOML files have a line `version = 1` right after Patina's comment lines at the top, before
  the first table. Export files have `format = N` in their `patina-export.toml`.
- JSON files have `"version": 1`.
- One-line state files are versioned by their name: a change that older versions cannot read
  gets a new file name.
- A file without the line was written before Patina had format versions (before 1.0): it is
  read as format 0 and read in full. `config.toml`, your colour schemes and the policy count as
  format 1 without the line.
- A file from a newer Patina (a higher number) is read as far as this version understands it.
  The notice bar says once: "… is from a newer Patina (format N); what this version does not
  know is ignored." For plugin files there
  is only a line in the log. Before Patina rewrites such a file, or one whose format version it
  cannot read, it keeps a copy as `<file>.bak`.

Files are moved to the new format only when Patina saves them anyway (you change a host list,
a snippet, a layout …), never just because Patina starts. A file Patina never rewrites keeps
its old form, which every version reads.

## Backups

Patina keeps a copy before a rewrite drops anything:

- `<file>.bak` – written when a rewrite would drop something: lines Patina does not
  understand, unknown settings, comments of your own, a file from a newer Patina. It holds the
  file as it was before the most recent such rewrite: a backup from the current run is never
  overwritten (if another one would be needed, the save is refused with a notice until you fix
  the file or move the backup away), one from an earlier run is replaced. The `.bak` of a
  plugin file is never replaced: when it holds something else, the rewrite is refused until you
  move it away.
- `<file>.format-<N>.bak` – written before Patina saves a file of an older format `N` in the
  current format for the first time, for example `hosts.toml.format-0.bak`. The notice bar
  says: "hosts.toml now uses the file format of this Patina version; the previous file was kept
  as …". Such a backup is never overwritten and never deleted by Patina: a second one for the
  same format gets `-2` to `-9` (`hosts.toml.format-0-2.bak`); when all nine names are taken the
  save is refused ("the backups of the older file format are all taken") until you delete old
  backups. Delete them yourself once you no longer need them. Plugin files get the same backup
  without a notice (only a line in the log).
- `session.json.bak` in the state folder – written when a restored session could not start
  every pane (the pane limit, a shell that fails), before Patina saves the session again. It
  is a new file; an existing `session.json.bak` with other content is never replaced, and then
  `session.json` stays unchanged while this Patina runs (see
  [Session](session.md)).
- `backups/before-import-<time>.patina-export` in the state folder – written before an import
  replaces anything (see [Export and import](export-import.md)).

All backups have mode 600, stay in the folder of their file, never follow a link and are never
exported.

## History

| Version | Change |
|---|---|
| 0.2.0, 0.3.0 | no lasting files (only the update download) |
| 0.4.0 | `config.toml` (`version = 1`), `session.json` |
| 0.5.0 | `hosts.toml`, `host-history.json` |
| 0.6.0 | `snippets.toml`, colour scheme files `themes/<name>.toml`, `last-seen-version`, `crash-acknowledged`, the log, crash reports, plain output logs (times in UTC) |
| 0.7.0 | `layouts.toml` |
| 0.8.0 | plugins: `grants.toml`, `plugin-keys.toml`, `session.json.lock`; plain output logs with local times; the VPN interface list of the performance meter gets `vpn*` (an unchanged 0.8.0 default list is read as today's default) |
| 0.9.0 | `broadcast-selections.json`, `broadcast-history.json`, export format 1 |
| 0.11.0 | `rules.toml`, `/etc/patina/policy.toml`, export format 2 |
| 0.12.0 | `tunnels.toml`, `plugin-repos.toml`, `plugin-settings/<plugin>.toml`, `origin.toml`, `repos/<id>/state.toml`, export format 3 |
| 0.13.0 | `input-history.json`; evidence logs (`# Patina evidence log 1`) replace the plain output logs, which are still read, never rewritten |
| 1.0.0 | format version lines in every TOML file Patina writes; `.format-<N>.bak` backups; `running` and `recovery.json` for the restore offer after a crash |
| 2.0.0 | the files marked 2.0.0 above; export formats 4 (workspaces) and 5 (VPN profiles); new keys in `config.toml` |
| 2.1.0 | `host-info.toml`; new keys in `config.toml` |
| 2.2.0 | new keys in `config.toml` |
| 2.3.0 | `team/<relay>.log`, `team/<relay>.objects` and the relay team item in the keyring; in `config.toml` the keys `[notifications] agents` and `agent_quiet_secs`, `[terminal] files_follow` and `link_modifier`; in `session.json` the optional `agent` of a pane (the coding agent to offer to resume) |
| 2.4.0 | `secrets/vault`, `secrets-access.log`; the `[secrets]` keys |
| 2.5.0 | `check-profiles/<name>.toml`; the `[checks]` keys |
| 2.6.0 | `triage/<name>.toml`; the key `mark_iocs` |
| 3.0.0 | `format-3` (the marker of the first start, in the config folder); `settings.toml` (the plain settings), `modules.toml`, `bars.toml` and `rights.toml`; `session.json` and `recovery.json` (`"version": 2`) keep a layout page per tab instead of a tree of splits; `layouts.toml` has a `page` per tab instead of `split` and `[[layout.tab.pane]]`. Files of 2.x are not read, their folders are renamed to `<name>.vor-3.0`; `inventory.json` holds the hosts, tags, groups, notes, connection types and host info, and `hosts.toml`, `host-info.toml` and `host-tags.txt` are not read (a host list is a group); plugins of API 7: `plugin-consent/<plugin>.toml` and `plugin-settings/<plugin>.toml` in the data folder (what 2.x kept in `grants.toml` and in the config folder is not read), and `plugin-repos.toml` gets the repositories looked at daily and the trusted sources |
| 3.1.0 | `secrets/vault2` (vault format 2); in `config.toml` the `[secrets]` keys for the lock rules, quick unlock, pending accesses, clipboard and rotation |

Keyring items of 2.x (plugin tokens, relay access and team keys, remote identities, pair secrets, VPN keys) keep their schema and are read as they are; items of a plugin or relay nobody registers again stay in the keyring until you remove them there.

Every change from 0.4.0 to 2.6 added keys or files. 3.0 has no backward compatibility: it reads no
file of 2.x or 1.x, and at its first start it renames the old folders (see
[Upgrading to 3.0](upgrading-to-3.md)). The test files in `testdata/formats/pinned/` hold what this version
writes; a change of them is made on purpose.

## Stable from 1.0

2.0 reads and writes every stable format of 1.x unchanged (still format version 1); what 2.0
added are new keys and files. These formats stay readable and writable within a major
version: `config.toml` (with the ids it
uses: shortcut actions, context menu entries, colour scheme ids, extras, meter items, redaction
categories), `inventory.json`, `snippets.toml`, `layouts.toml`, `rules.toml`, `tunnels.toml`,
`workspaces.toml`, `serial.toml`, `vpn.toml`, `relays.toml`, `broadcast-selections.json`,
`plugin-repos.toml`,
`themes/<name>.toml`, `/etc/patina/policy.toml`, export files (formats 1 to 5), evidence logs
(format 1 and the older plain logs), the keyring entries (except the relay team item of 2.3,
which is internal), and the plugin formats of the plugin
documentation. The command line options (`--toggle`, `--check-config`, `--plugin-tool`
and the others in [Installation](install.md)) are stable too.

Internal files may change in any release: the session, the run marker `running`, the crash
recovery snapshot `recovery.json`, the histories, `last-seen-version`,
`crash-acknowledged`, `plugin-keys.toml`, `plugin-consent/<plugin>.toml`,
`plugin-settings/<plugin>.toml`, `plugin-data/<plugin>/store.json`, the
caches of relay teams and the relay team item, logs, crash reports, shell integration scripts, temporary files and the
socket protocol. A change that would lose something you see (session, histories,
trusted plugin keys) still comes with a migration.

## How a format changes

1. **Additive** (a new key, table or field with a default, a new id): the format version stays.
   An older 1.x version reports the unknown key and backs the file up before it rewrites it.
   Plugin files are the exception: an older 1.x version drops the keys it does not know when it
   rewrites them, without a notice or a backup (it keeps a `.bak` only of a newer format
   version).
2. **Incompatible** (a key renamed or removed, a changed meaning or type): the format version
   goes up by one, and Patina gets a step from the old to the new version that the reader
   applies to older files (steps chain, so every older version stays readable). The migration
   backup is written on the next save. For a stable format this happens only in a major
   version; a removed key is first read and ignored for at least one minor version.
3. Patina's comment lines at the top of a file may get new lines; existing lines are never
   removed or reworded.
4. A new file gets a format version (a JSON or TOML `version`, or a versioned name), mode 600
   in Patina's own folder, no link following and a size limit, and an entry on this page.
5. Your documents (evidence logs, exports, scrollback saves) are never rewritten to migrate
   them; Patina keeps reading every version of them.

## Going back to an older version

Going back from 2.0 to 1.x works the same way: 1.x reports the keys of 2.0 it does not know
and keeps a `.bak` copy before it rewrites the file. A file in the 1.0 format is read by 0.13 and older too: they may report the `version` line as an
unknown setting and keep a `.bak` copy before they rewrite the file (the same holds for the
files inside an export of 1.0, see [Export and import](export-import.md)). Plugin files are
the exception: 0.13 and older rewrite them without a backup, and an older 1.x version backs a
plugin file up only when its format version is newer (see above). To get back
exactly the file you had before the format update, copy the migration backup over it, for
example `cp hosts.toml.format-0.bak hosts.toml`, while Patina is not running.
