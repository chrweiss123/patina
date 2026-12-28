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

The tests in `src/upgrade_fixtures.rs` read these folders with this version. The CI job
"Upgrade from 1.x" installs the last 1.x release from the package repositories, puts these files
into a home folder, upgrades to the package of the run and runs `patina --check-config`.

Do not edit these files: they stand for what users have on disk.
