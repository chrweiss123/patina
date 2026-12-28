# Files and formats

Where Patina keeps its files, which format each one has, how a file moves to a newer format
and what stays stable.

## Where Patina keeps its files

| Folder | Path | Holds |
|---|---|---|
| config | `~/.config/patina/` (`$XDG_CONFIG_HOME`) | your settings and lists |
| state | `~/.local/state/patina/` (`$XDG_STATE_HOME`) | session, histories, log, crash reports |
| data | `~/.local/share/patina/` (`$XDG_DATA_HOME`) | installed plugins and their data, plugin keys, repository cache, team libraries |
| cache | `~/.cache/patina/` (`$XDG_CACHE_HOME`) | update downloads (emptied before and after) |
| runtime | `$XDG_RUNTIME_DIR/patina/` | the instance socket, temporary files |
| recording folder | `~/Documents/patina-protokolle/` or the folder set in the settings | evidence logs, scrollback saves, exports of the log |
| system | `/etc/patina/policy.toml` | the policy of your administrator (read only) |
| keyring | the Secret Service of your desktop | every secret: plugin tokens and secret plugin settings, API keys and tokens, saved passwords, VPN, relay and device keys |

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
| `hosts.toml` | config | host lists, host notes and connection types | `version = 1` | yes | yes | 0.5.0 |
| `snippets.toml` | config | snippets | `version = 1` | yes | yes | 0.6.0 |
| `layouts.toml` | config | saved layouts | `version = 1` | yes | yes | 0.7.0 |
| `rules.toml` | config | rules | `version = 1` | yes | yes | 0.11.0 |
| `tunnels.toml` | config | SSH tunnels | `version = 1` | yes | yes | 0.12.0 |
| `workspaces.toml` | config | workspaces (layout, hosts, snippets, environment) | `version = 1` | yes | yes | 2.0.0 |
| `serial.toml` | config | serial consoles (device, speed, framing) | `version = 1` | yes | no | 2.0.0 |
| `vpn.toml` | config | WireGuard profiles for the VPN of a pane, without keys (those are in the keyring) | `version = 1` | yes | yes | 2.0.0 |
| `relays.toml` | config | registered relays, the relays of each paired device, the direct path; no keys (those are in the keyring) | `version = 1` | yes | no | 2.0.0 |
| `host-info.toml` | config | host info: notes and documentation links per host, pattern or list | `version = 1` | yes | no | 2.1.0 |
| `devices.toml` | config | paired devices of the remote access and this device's public keys (the private keys and pair secrets are in the keyring) | `version = 1` | no | no | 2.0.0 |
| `broadcast-selections.json` | config | saved broadcast selections | `"version": 1` | yes | yes | 0.9.0 |
| `plugin-repos.toml` | config | registered plugin repositories | `version = 1` | yes | no | 0.12.0 |
| `plugin-settings/<plugin>.toml` | config | the settings of one plugin | `format_version = 1` | yes | no | 0.12.0 |
| `ai.toml` | config | the providers of the [AI assistant](ai-assistant.md), without keys | none | internal | no | 2.0.0 |
| `wiki.toml` | config | the BookStack wiki [documentation](ai-docs.md) is uploaded to, without the token | none | internal | no | 2.0.0 |
| `confluence.toml` | config | the Confluence site [documentation](ai-docs.md#confluence) is uploaded to, without the token | none | internal | no | 2.0.0 |
| `ai-levels.toml` | config | the [classification levels and redaction](ai-assistant.md#classification-levels) of the AI assistant | none | internal | no | 2.0.0 |
| `themes/<name>.toml` | config | your own colour schemes (Patina never writes them) | optional `version = 1` | yes | yes | 0.6.0 |
| `runbooks/<name>.md` | config | your [runbooks](runbooks.md) (Markdown) | none | – | no | 2.0.0 |
| `host-tags.txt` | config | the tags of the [host cockpit](host-cockpit.md) | first line `# Patina host tags` | internal | no | 2.0.0 |
| `/etc/patina/policy.toml` | system | the policy of your administrator | `version = 1` | yes | no | 0.11.0 |
| `<name>.patina-export` | where you save it | an export | `format = 1` to `5` | yes | – | 0.9.0 |
| `<label>-<time>.log` | recording folder | an evidence log (never rewritten) | first line `# Patina evidence log 1` | yes | no | 0.13.0 |
| `session.json` (+ `session.json.lock`) | state | windows, tabs, panes, folders of the last session | `"version": 1` | internal | no | 0.4.0 |
| `host-history.json` | state | recently used hosts | `"version": 1` | internal | no | 0.5.0 |
| `broadcast-history.json` | state | recently broadcast commands | `"version": 1` | internal | no | 0.9.0 |
| `input-history.json` | state | the history of the input editor | `"version": 1` | internal | no | 0.13.0 |
| `recovery.json` | state | windows, tabs, folders and hosts to offer after a crash when restoring the session is off (no output) | `"version": 1` | internal | no | 1.0.0 |
| `running` | state | the run marker of the Patina that owns the session (removed on a clean exit) | first line `patina-running 1` | internal | no | 1.0.0 |
| `last-seen-version`, `crash-acknowledged`, `rule-suggestions` | state | one value per line | by name | internal | no | 0.6.0, 0.6.0, 0.11.0 |
| `plugins/<plugin>/grants.toml` | data | the rights you granted a plugin | `version = 1` | internal | yes | 0.8.0 |
| `plugins/<plugin>/origin.toml` | data | where a plugin was installed from | `version = 1` | internal | no | 0.12.0 |
| `plugin-keys.toml` | data | the public keys of plugin authors you trusted | `version = 1` | internal | no | 0.8.0 |
| `repos/<id>/state.toml` (+ `index.json`) | data | the cache of a plugin repository | `version = 1` | internal | no | 0.12.0 |
| `plugin-data/<plugin>/store.json` | data | what a plugin stores between runs | `"version": 1` | internal | no | 2.0.0 |
| `library/<id>/library.json` (+ `repo.git/`) | data | a [team library](team-library.md): name, URL, branch, what was last synced, the bare clone | `"version": 1` | internal | no | 2.0.0 |
| `patina.log`, `plugins.log`, `rules.log`, `crash-<time>.txt` | state | logs and crash reports (text for people) | none | – | no | 0.6.0 to 0.11.0 |
| `ai-requests.log` | state | the [AI request log](ai-assistant.md#request-log): one tab-separated line per request, no content | none | – | no | 2.0.0 |
| `search/index.jsonl`, `search/vectors.f32` | state | the index of the [semantic search](semantic-search.md) (vectors and pointers, no text) | `"v": 1` in the head line | internal | no | 2.0.0 |

Plugin archives (`.patina-plugin`), plugin manifests and the repository `index.json` belong to
the [plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/), which describes
their formats and API levels. Shell integration scripts, scrollback temp files and update
downloads are written anew each time and are no data formats.

## Format versions

- TOML files have a line `version = 1` right after Patina's comment lines at the top, before
  the first table. Plugin settings use `format_version = 1`, because a plugin may have a
  setting called `version`. Export files have `format = N` in their `patina-export.toml`.
- JSON files have `"version": 1`.
- One-line state files are versioned by their name: a change that older versions cannot read
  gets a new file name.
- A file without the line was written before Patina had format versions (before 1.0): it is
  read as format 0 and read in full. `config.toml`, your colour schemes and the policy count as
  format 1 without the line.
- A file from a newer Patina (a higher number) is read as far as this version understands it.
  The notice bar says once: "… is from a newer Patina (format N); what this version does not
  know is ignored." For `hosts.toml` the page Settings → Hosts says it; for plugin files there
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
  without a notice (only a line in the log); the repository cache gets none (it is fetched
  again). The backups inside a plugin's folder (of `grants.toml` and `origin.toml`) go with the
  plugin when it is updated or removed. Removing a plugin with its settings deletes
  `plugin-settings/<plugin>.toml` but keeps its backups.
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
| 0.11.0 | `rules.toml`, `rule-suggestions`, `/etc/patina/policy.toml`, export format 2 |
| 0.12.0 | `tunnels.toml`, `plugin-repos.toml`, `plugin-settings/<plugin>.toml`, `origin.toml`, `repos/<id>/state.toml`, export format 3 |
| 0.13.0 | `input-history.json`; evidence logs (`# Patina evidence log 1`) replace the plain output logs, which are still read, never rewritten |
| 1.0.0 | format version lines in every TOML file Patina writes; `.format-<N>.bak` backups; `running` and `recovery.json` for the restore offer after a crash |
| 2.0.0 | the files marked 2.0.0 above; export formats 4 (workspaces) and 5 (VPN profiles); new keys in `config.toml` |

Every change from 0.4.0 to 2.0 added keys or files; nothing was renamed or removed, so every
older file is read in full. The test files in `testdata/formats/` hold what each version wrote
and are read by the tests of every build.

## Stable from 1.0

2.0 reads and writes every stable format of 1.x unchanged (still format version 1); what 2.0
added are new keys and files. These formats stay readable and writable within a major
version: `config.toml` (with the ids it
uses: shortcut actions, context menu entries, colour scheme ids, extras, meter items, redaction
categories), `hosts.toml`, `snippets.toml`, `layouts.toml`, `rules.toml`, `tunnels.toml`,
`workspaces.toml`, `serial.toml`, `vpn.toml`, `relays.toml`, `host-info.toml`, `broadcast-selections.json`,
`plugin-repos.toml`, `plugin-settings/<plugin>.toml`,
`themes/<name>.toml`, `/etc/patina/policy.toml`, export files (formats 1 to 5), evidence logs
(format 1 and the older plain logs), the keyring entries, and the plugin formats of the plugin
documentation. The command line options (`--toggle`, `--check-config`, `--plugin-tool`,
`--check-plugin` and the others in [Installation](install.md)) are stable too.

Internal files may change in any release: the session, the run marker `running`, the crash
recovery snapshot `recovery.json`, the histories, `last-seen-version`,
`crash-acknowledged`, `rule-suggestions`, `grants.toml`, `origin.toml`, `plugin-keys.toml`, the
repository cache, logs, crash reports, shell integration scripts, temporary files and the
socket protocol. A change that would lose something you see (session, histories, granted rights,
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
