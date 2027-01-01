# The files of earlier releases, for the upgrade tests

Do not edit these files: they stand for what users have on disk.

## `3.1.x/`: the files of Patina 3.1.0

What a user of 3.1.0 has, every file from the writers of 3.1.0 (3.1.x wrote the same files).
This is the folder of the CI job "Upgrade from <old>" (matrix `old` in `.github/workflows/ci.yml`;
the folder is named after `old` without the patch number):

- `config/config.toml`: the settings changed from their defaults (`secrets.lock_after_minutes = 45`,
  shortcuts, profiles, …), written by `config::save_to` of 3.1.0 from `scripts/upgrade-fixtures/input/config.toml`.
- `config/inventory.json`: a host inventory (hosts, labels, groups, notes, an info entry), written
  by `inventory_store::serialize` of 3.1.0 from `scripts/upgrade-fixtures/input/inventory.json`.
- `config/hosts.toml`, `snippets.toml`, `layouts.toml`, `rules.toml`, `tunnels.toml`,
  `broadcast-selections.json`: the pinned files of the tag v3.1.0 (`testdata/formats/pinned/`).
- `config/format-3`: the marker that `patina --first-start` of 3.1.0 writes in a new home.
- `data/secrets/vault2` and `data/secrets/<time>.pvault`: a vault with four entries (user, note,
  every approval) and its backup, made with the "Standard" protection preset (Argon2id 256 MiB,
  3 passes, 4 lanes). Passphrase `fixture passphrase 3.1`.
- `state/session.json`: the pinned session of the tag v3.1.0 (`pinned/recovery.json`, the same
  format): a tab with three panes, pinned, named and coloured.

Regenerate with a checkout of the tag (`git worktree add --detach <dir> v3.1.0`): follow the header of
`scripts/upgrade-fixtures/write_vault_3_1.rs`, then copy the results and the pinned files into the folders.

Three things use it:

- `ci/upgrade-check.sh` in the job: the old package is installed from the package repositories, the
  files are put in a home folder, `patina --check-config` of the old release reads them without a notice,
  the new package is installed over it, `patina --check-config` reads them again, two runs of
  `patina --first-start` follow, and no file changed by a byte or a mode.
- `src/upgrade_fixtures.rs` (every test run): this build reads the settings and lists without a
  notice, opens the vault and its backup with the passphrase and changes no file. The packages
  have no command that opens a vault, so this is where the vault is checked.
- `ci/upgrade_old.py` (`ci/test_upgrade_old.py`, every push): `old` is one of the two releases below
  the version in Cargo.toml (the package repositories keep the last three plain releases,
  `packaging/repo/publish.sh`: these two are there before and after that version is published),
  it is in CHANGELOG.md, and this folder exists.

### Changing the old release

When the release leaves the repositories, the test above goes red. Then: change `old` in the job
(one line), and for a new minor version add `testdata/upgrade/<major>.<minor>.x/` with the files
of that release (same steps as above, from its tag). A release that only fixes bugs (3.1.1) writes the
files of 3.1.x and needs no new folder.

## `2.4.x/`: the files of Patina 2.4.0

Patina 3.0 reads no file of 2.x. At its first start it renames the old folders to
`<name>.vor-3.0` (`src/first_start.rs`, docs/upgrading-to-3.md). `2.4.x/config/`, `2.4.x/data/` and
`2.4.x/state/` are the folders of a user of Patina 2.4.0 (2.4.x wrote the same files), every file from
the writers of 2.4.0, run from the tag v2.4.0 with a temporary home:

- `config/config.toml`: the settings of 2.3 changed from their defaults, the keys of `[secrets]` too.
- `data/secrets/vault` (and its empty `vault.lock`): the vault with the default Argon2id cost of 2.4
  (512 MiB, 3 passes, 4 lanes), passphrase `fixture passphrase 2.4`, four invented entries.
- `data/plugin-data/alarm-list/store.json`: what the `alarm-list` example stored.
- `state/secrets-access.log`, `state/session.json`.

No CI job uses it any more (no 2.x release is in the package repositories). Tests of the source do:
`first_start::tests` and `tests/first_start.rs` (the folders are renamed with their files and modes,
once only), the vault test of the upgrade page and a transfer test.
