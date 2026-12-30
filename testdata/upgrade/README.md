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

`2.4.x/config/`, `2.4.x/data/` and `2.4.x/state/` are the folders of a user of Patina 2.4.0
(2.4.x wrote the same files), run from the tag v2.4.0 with a temporary home:

- `config.toml`: the 2.3.0 settings with every key of `[secrets]` changed from its default
  (`lock_after_minutes = 45`, `script_access = "confirm-touch"`, two `kdbx_files`, one with a
  key file).
- `data/secrets/vault` (and its empty `vault.lock`): the Secrets vault with the default Argon2id
  cost of 2.4 (512 MiB, 3 passes, 4 lanes), no security key, passphrase `fixture passphrase 2.4`
  and four invented entries (names, values, user names, a two-line note with umlauts, each of the four
  approval levels, "where used" places).
- `state/secrets-access.log`: five invented requests (allowed, denied, blocked, not found, locked).
- `state/sidebar-widths.json`: the width of the `alarm-list` sidebar.
- The alarm-list plugin, its settings values and stored keys and `state/session.json` are the
  files of 2.3.0, which 2.4.0's writers write byte for byte the same.

`2.5.x/config/`, `2.5.x/data/` and `2.5.x/state/` are the folders of a user of Patina 2.5.0, made
from the 2.4.x folders with the writers of 2.5.0 (built from the commit before the test-budget
change of the release branch, with a temporary home; 2.5.x wrote the same files):

- `config.toml`: the 2.4.x settings with every key of `[checks]` changed from its default
  (`hosts`, `lists`, `interval_minutes = 15`, two keys in `off`).
- `hosts.toml`: the two host lists the checks opt in (`edge-switches`, `Lab racks`), a note and
  a telnet connection of invented hosts.
- `check-profiles/`: an own profile of an invented device (`examplenet-switch.toml`) and one that
  replaces the built-in `linux` profile. Patina does not write these files; they are hand-written.
- Everything else (vault, access log, plugin, session, sidebar widths) is the 2.4.x fixture.

The tests in `src/upgrade_fixtures.rs`, `src/upgrade_fixtures_230.rs`, `src/upgrade_fixtures_240.rs`
and `src/upgrade_fixtures_250.rs` read these folders with this version. The CI jobs
"Upgrade from <old>" install the last three releases from the package repositories (2.3.1, 2.4.0,
2.5.0), put the files of that release (2.3.1: those of 2.3.0, 2.4.0: those of 2.4.x, 2.5.0: those
of 2.5.x) into a home folder, upgrade to the package of the run and run `patina --check-config`;
the script `ci/upgrade-check.sh` also checks that no file was changed. The 1.0.1 and 2.1.0
folders stay for the tests only (2.2.0 has left the repositories).

Do not edit these files: they stand for what users have on disk.
