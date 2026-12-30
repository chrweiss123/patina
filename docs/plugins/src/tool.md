# patina --plugin-tool

`patina --plugin-tool` makes keys, packages and repositories. It works offline, applies the same
rules Patina applies when it installs, never touches the installed plugins, never runs a plugin
and never uses the network.

```text
patina --plugin-tool keygen <prefix>
patina --plugin-tool fingerprint <file.pub | file.patina-plugin>
patina --plugin-tool pack <plugin-dir> <out.patina-plugin> [--key <k.key>] [--component <file.wasm>]
patina --plugin-tool sign <file.patina-plugin> --key <k.key>
patina --plugin-tool index <repo-dir> --key <repo.key> [--name <text>] [--generated <unix seconds>]
patina --plugin-tool verify <file.patina-plugin | repo-dir> [--fingerprint <hex>]
```

Exit codes: `0` all is well, `1` verification found a problem, `2` wrong arguments or an error
(the message and the usage go to the error output).

| Command | What it does |
|---|---|
| `keygen` | makes a hybrid signing key (Ed25519 and ML-DSA-87): `<prefix>.key` (secret, mode 600) and `<prefix>.pub`. It never overwrites a file. |
| `fingerprint` | prints the fingerprint of a public key or of the signer of a package, in groups of four |
| `pack` | makes a package of `plugin.toml` and the files it names. With `--key` it is signed. It runs every check of `verify` and writes nothing if one fails. `--component` takes the code from another file than the manifest names (for example a build folder). |
| `sign` | replaces the signature of a packed file |
| `index` | writes `index.json` for the signed packages in `<repo-dir>/files/`, signs it and copies the public key to `repo.pub` ([repositories](repository.md)) |
| `verify` | checks a package or a repository folder |

## What `verify` checks

For a package:

- the signature, the hashes and the members;
- the manifest rules, and that `[docks]`, rights, `[net]`, `[[settings]]` and `[l10n]` agree;
- that a component imports only interfaces its rights open (the error names the right that is
  missing);
- that every message id the manifest names exists in `l10n/en.ftl`;
- that a Lua file is source text, not compiled bytecode.

For a repository folder: the list, its signature and its key, every package against its entry,
and that no package in `files/` is missing from the list. `--fingerprint` pins the key you expect
(`verify repo --fingerprint <hex>`); without it only the signature is checked, not who signed.

What `verify` cannot check is what the plugin does when it runs: that it registers what
`plugin.toml` declares is checked by Patina when the plugin starts ([plugin.toml](plugin-toml.md#docks)).
