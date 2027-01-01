# The files of the last 2.x release, for the test of the first start

Patina 3.0 reads no file of 2.x. At its first start it renames the old folders to
`<name>.vor-3.0` (`src/first_start.rs`, docs/upgrading-to-3.md). This folder holds what a user of
the last published 2.x release has on disk, for the test of that rename.

`2.4.x/config/`, `2.4.x/data/` and `2.4.x/state/` are the folders of a user of Patina 2.4.0
(2.4.x wrote the same files), every file from the writers of 2.4.0, run from the tag v2.4.0 with a
temporary home:

- `config/config.toml`: the settings of 2.3 changed from their defaults (shortcuts, profiles, …) and the
  keys of `[secrets]` too: `lock_after_minutes = 45`, `script_access = "confirm-touch"`, two
  `kdbx_files`, one with a key file.
- `data/secrets/vault` (and its empty `vault.lock`): the Secrets vault with the default Argon2id
  cost of 2.4 (512 MiB, 3 passes, 4 lanes), no security key, passphrase `fixture passphrase 2.4`
  and four invented entries.
- `data/plugin-data/alarm-list/store.json`: what the `alarm-list` example stored.
- `state/secrets-access.log`: five invented requests (allowed, denied, blocked, not found, locked).
- `state/session.json`: two windows, a tab with three panes and a pinned, named, coloured tab.

Two tests use it: `first_start::tests` (the folders are renamed with their files and modes, once
only) and the CI jobs "Upgrade from 2.5.0" (`ci/upgrade-check.sh`: the old package is installed, these
folders are put in place, the new package is installed over it and `patina --first-start` is run).
When the last published 2.x release changes, replace this folder with its files and change the
matrix `old` and `files` in `.github/workflows/ci.yml`.

Do not edit these files: they stand for what users have on disk.
