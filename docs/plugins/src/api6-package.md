# The package and its signature (API 6)

A package is a plain ustar file, `<id>-<version>.patina-plugin`. It has no compression, so it
cannot unpack to something much larger than its own size.

| Member | Content |
| --- | --- |
| `plugin.toml` | the manifest |
| `plugin.wasm` or `main.lua` (+ `modules`) | the code, as named in the manifest |
| `l10n/<lang>.ftl` | the texts |
| `icon.png` | optional |
| `HASHES` | `<sha256>  <name>` for plugin.toml and every file it names, sorted |
| `plugin.pub`, `plugin.sig` | the signer's public key and the signature over `HASHES` |

Patina refuses a package with a member the manifest does not name, a missing one, a path with
`..` or a leading `/`, a link, a name twice, a file over its limit (component 8 MiB, script,
texts 256 KiB, icon 64 KiB, whole package 24 MiB) or a component that is not a WebAssembly
component. The same folder always packs to the same bytes (unsigned).

## Signature

The signature is hybrid: Ed25519 and ML-DSA-87 together, and both must verify. A package
signed today therefore still holds if one of the two algorithms is broken. The signature is
bound to its purpose, so a package signature is no list signature.

A key is identified by its **fingerprint**: the SHA-256 of the public key, 64 hex characters,
written in groups of four. Patina remembers the fingerprint of the first signature of a
plugin (trust on first use). An update signed by another key is refused unless the user
accepts the change. An unsigned package needs the same explicit acceptance.

```sh
patina --plugin-tool keygen my-plugins          # my-plugins.key (secret) and my-plugins.pub
patina --plugin-tool fingerprint my-plugins.pub # publish this next to your plugins
patina --plugin-tool pack . hello-1.0.0.patina-plugin --key my-plugins.key
patina --plugin-tool verify hello-1.0.0.patina-plugin
```

`keygen` never overwrites a file. Keep `my-plugins.key` private and out of the plugin's
repository. `pack` checks everything `verify` checks and refuses a plugin that would not
verify. `sign <file> --key <k.key>` replaces the signature of a packed file.

## What `verify` checks

- the signature, the hashes and the members (no network, no running of the plugin);
- the manifest rules and that `[docks]`, rights, `[net]`, `[settings]` and `[l10n]` agree;
- that a component imports only interfaces its rights open (the error names the right that
  is missing);
- that every message id the manifest uses exists in `l10n/en.ftl`;
- that a Lua file is source text, not compiled bytecode.
