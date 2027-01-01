# Pinned files of this version

`pinned/` holds what this Patina writes for each stable side file (`hosts.toml`,
`snippets.toml`, `layouts.toml`, `rules.toml`, `tunnels.toml`,
`broadcast-selections.json`), a state file of the session recovery (`recovery.json`, `running`)
and the ids these files use (`ids.txt`: shortcut actions, menu entries, colour schemes, choices,
meter items, …). The tests in `src/formats_fixtures.rs` fail when a deliberate or accidental
change alters what Patina writes. A deliberate format change updates the files with
`PATINA_BLESS=1 cargo test formats` (the failing test also shows the new text).

Patina 3.0 reads no file of an earlier version: at its first start it renames the old folders
(see `src/first_start.rs`), so there are no fixtures of old formats here. `testdata/upgrade/`
holds the files of an earlier 3.x release (the upgrade job) and the folders of 2.4 (the test of that rename).

Export files (`.patina-export`) are covered by the tests of `src/transfer/bundle.rs`.
