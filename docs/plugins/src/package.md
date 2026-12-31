# The package and its signature

A package is a plain ustar file, `<id>-<version>.patina-plugin`. It has no compression, so it
cannot unpack to something much larger than itself.

| Member | Content |
|---|---|
| `plugin.toml` | the [manifest](plugin-toml.md) |
| `plugin.wasm` or `main.lua` (+ `modules`) | the code, as named in the manifest |
| `l10n/<lang>.ftl` | the [texts](l10n.md) |
| `icon.png` | optional |
| `HASHES` | `<sha256>  <name>` for `plugin.toml` and every file it names, sorted |
| `plugin.pub`, `plugin.sig` | the signer's public key and the signature over `HASHES` |

Patina refuses a package with a member the manifest does not name, a missing one, a path with
`..` or a leading `/`, a link, a name twice, a file over its limit (component 16 MiB, script and
texts 256 KiB, icon 64 KiB, whole package 24 MiB) or a component that is not a WebAssembly
component. The same folder always packs to the same bytes (unsigned).

## Signature

The signature is hybrid: Ed25519 and ML-DSA-87 together, and **both** must verify. A package
signed today therefore still holds if one of the two algorithms is broken. The signature is
bound to its purpose, so a package signature is no signature of a repository list.

A key is identified by its **fingerprint**: the SHA-256 of the public key, 64 hex characters,
written in groups of four. Patina remembers the fingerprint of the first signature of a plugin
(trust on first use) and keeps it even when the plugin is removed. Then:

- An update signed by **another key** is refused unless the user accepts the change explicitly.
- An **unsigned** package is installed only after the same explicit yes, also when the plugin was
  signed before.
- Unsigned or signed with another key, a package is not the same author's update: it keeps none of
  the rights the user granted before, and every right is asked again.
- Every start verifies the installed files again (hashes, signature, signer). A changed file or
  another signer keeps the plugin from loading.

The user's consent is kept apart from the package, so an update replaces the package and cannot
widen what the user granted ([Rights](rights.md#consent)).

## Make and check one

```sh
patina --plugin-tool keygen my-plugins          # my-plugins.key (secret), my-plugins.pub
patina --plugin-tool fingerprint my-plugins.pub # publish this next to your plugins
patina --plugin-tool pack . hello-1.0.0.patina-plugin --key my-plugins.key
patina --plugin-tool verify hello-1.0.0.patina-plugin
```

Keep `my-plugins.key` private and out of the plugin's repository. The commands are on the page
[patina --plugin-tool](tool.md).
