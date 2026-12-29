# A user's files of an older Patina, for upgrade tests

`1.0.1/config/` is a config folder (`~/.config/patina/`) and `1.0.1/data/` a data folder
(`~/.local/share/patina/`) as Patina 1.0.1 wrote them: every file comes from 1.0.1's own
writers, with unusual but valid values in every section.

- `config.toml`: every setting changed from its default where 1.0.1 allows it, two profiles,
  shortcuts (one of an unknown action), hidden menu entries, meter items and thresholds.
- `hosts.toml`, `snippets.toml`, `layouts.toml`, `rules.toml`, `tunnels.toml`,
  `broadcast-selections.json`, `plugin-repos.toml`: the files of `testdata/formats/1.0.0/`
  (1.0.1 writes them byte for byte the same).
- `data/plugins/alarm-feed/`: the API 2 example plugin of 1.0.1 (network, token, a secret
  settings field), unsigned, enabled, with a module that answers `{}`; its settings values in
  `config/plugin-settings/alarm-feed.toml`. Its tokens were in the keyring under the slots
  `alarm-feed` and `alarm-feed/api-key` with the key `unsigned`.
- `data/plugins/demo/` and `data/plugin-keys.toml`: a signed API 1 plugin and its remembered key.

`2.1.0/config/` and `2.1.0/data/` are the same folders as Patina 2.1.0 wrote them, again every
file from its own writers (settings through its config writer, plugins through its installer
from plugin files, the other files through their `save` functions):

- `config.toml`: the 1.0.1 settings with every setting 2.0 and 2.1 added changed from its
  default (among them `clipboard_history_minutes`, `time_hover`, `settings_width`/`height`/`x`/`y`,
  `tz:` meter items, a profile's `log_highlight`).
- `hosts.toml` with the connection types of 2.0 (mosh, telnet with a port, serial, tsh);
  `snippets.toml`, `layouts.toml`, `rules.toml`, `tunnels.toml`, `broadcast-selections.json`
  as in 1.0.1 (unchanged formats).
- `host-info.toml`, `workspaces.toml`, `serial.toml`, `ai-levels.toml`.
- `plugin-repos.toml`: the repositories of 1.0.1, the first one trusted (`[[trusted_repo]]`), and
  the signing key of `alarm-feed` trusted (`[[trusted_key]]`).
- `data/plugins/`: the API 3 examples `alarm-feed` (signed with the test key of seed 7, from the
  repository "team-tools", network, channel, notifications), `alarm-hint` (reads its channel),
  `alarm-list` (panel, network) and `github` (switched off), each with the module that answers
  `{}`; `data/plugin-keys.toml` remembers the key of `alarm-feed`. Their settings values in
  `config/plugin-settings/`.
- `data/plugin-data/alarm-list/store.json`: what `alarm-list` stored.
- `data/library/ops-team/library.json`: a team library with what was last synced (two snippets,
  one not yet published, and a shared store entry of `alarm-list`); its clone is not included.

`2.3.0/config/`, `2.3.0/data/` and `2.3.0/state/` (a state folder, `~/.local/state/patina/`) are
the folders of a user of Patina 2.3.0, every file again from 2.3.0's own writers (run from the
tag v2.3.0):

- `config.toml`: the 2.1.0 settings with every setting 2.2 and 2.3 added changed from its
  default (`hidden_plugins`, `agents`, `agent_quiet_secs`, `link_modifier`, `files_follow`).
- `data/plugins/alarm-list/`: the API 4 example of 2.3.0, installed by its installer from a
  plugin file (unsigned, network and every right of its manifest), with the module that answers
  `{}`; its settings values in `config/plugin-settings/alarm-list.toml`.
- `data/plugin-data/alarm-list/store.json`: what the 2.3.0 example kept after a fetch of three
  invented alarms and with a filter set saved (keys `cache`, `filters`, `seen`).
- `state/session.json`: two windows, a tab with three panes (a named one, a host pane, one left
  out of broadcast with a profile) and a pinned, named, coloured tab. No `sidebar-widths.json`
  (2.3.1 adds it).

The tests in `src/upgrade_fixtures.rs` and `src/upgrade_fixtures_230.rs` read these folders
with this version. The CI jobs
"Upgrade from <old>" install the last 1.x and the last 2.1 release from the package
repositories, put the files of that release into a home folder, upgrade to the package of the
run and run `patina --check-config`.

Do not edit these files: they stand for what users have on disk.
