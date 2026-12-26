# Files of older Patina versions

Each folder holds files exactly as that Patina version wrote them: the bytes its writer
produced (header comments, key order, blank lines, quoting), with made-up but realistic
content. A folder only has the files whose format changed in that version; a version
without a folder for a file wrote the same bytes as the version before it.

The tests in `src/formats_fixtures.rs` check that this version

- reads every file without a notice and keeps what it holds,
- migrates the side files once, with a `.format-0.bak` backup of the old bytes and no
  second backup,
- saves an old `config.toml` without a backup (it never migrates).

The table `COVERAGE` in that file lists each file, the first version that had it and the
versions that changed it; the test fails for a file here that the table does not list.

Notes:

- Patina 0.2.0, 0.2.1 and 0.3.0 wrote no data files.
- `policy.toml` is written by admins: the files are the example of that version
  (`packaging/policy.example.toml`) with a few settings switched on.
- `theme-plum.toml` is the documented example of 0.10.0; the keys of a colour scheme file
  have not changed since 0.6.0.
- Flattened names: `plugin-grants.toml` is `plugins/<plugin>/grants.toml`,
  `plugin-origin.toml` is `plugins/<plugin>/origin.toml`, `plugin-settings-demo.toml` is
  `plugin-settings/demo.toml`, `repo-state.toml` is `repos/<id>/state.toml`, `output.log`
  is a log of "Record output" (before 0.13).
- Export files (`.patina-export`) are covered by the tests of `src/transfer/bundle.rs`.

`1.0.0/` holds what this version writes for the newest old file of each stable side file and
plugin file: the 1.0 format, which later versions keep reading. `1.0.0/plugin-settings-demo.toml`
is written from fixed values (reading a settings file needs the plugin's manifest). A deliberate format change
updates it with `PATINA_BLESS=1 cargo test formats` (the failing test also shows the new text).
`1.0.0/ids.txt` lists the ids these files use (shortcut actions, menu entries, colour schemes,
choices, meter items, rights, …): none of them may go away in 1.x; new ones are added with
`PATINA_BLESS=1`.

Do not edit these files: they stand for what users have on disk. A new format version adds
a new folder.
