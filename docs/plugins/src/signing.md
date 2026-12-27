# Signing

Sign every plugin you share. A signature tells users that an update comes from the same author
as the version they trust, and some administrators only allow plugins signed with known keys.
Plugins from a [repository](repository.md) must be signed.

Patina uses [minisign](https://jedisct1.github.io/minisign/) signatures (Ed25519).

## 1. Make a key pair (once)

```sh
minisign -G -p my-plugins.pub -s my-plugins.key
```

minisign asks for a password for the secret key. Keep `my-plugins.key` and its password safe
and private; publish `my-plugins.pub`. The second line of `my-plugins.pub` is your key as Patina
shows it, for example `RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3`.

## 2. Pack and sign

```sh
patina --plugin-tool pack . target/wasm32-unknown-unknown/release/my_plugin.wasm \
    my-plugin.patina-plugin --key my-plugins.key --pub my-plugins.pub
```

minisign asks for the password twice (once for the manifest, once for the module). The tool
then checks the result with `--pub`, so a secret key of another pair is noticed at once.

To sign a file you already packed (this replaces its signature):

```sh
patina --plugin-tool sign my-plugin.patina-plugin --key my-plugins.key --pub my-plugins.pub
```

In CI, `--password-file <file>` gives the password (its first line). Write that file with
`umask 077` and remove it afterwards.

Without Patina at hand, `examples/plugins/pack.sh` in Patina's repository packs and signs the
same way:

```sh
./pack.sh my-plugin target/wasm32-unknown-unknown/release/my_plugin.wasm \
    my-plugin.patina-plugin my-plugins.key my-plugins.pub
```

`patina --check-plugin` then shows `signature: valid, key RWQ…`.

## What is signed

A signed `.patina-plugin` file holds five members:

| Member | |
|---|---|
| `manifest.toml` | the manifest |
| `plugin.wasm` | the module |
| `minisign.pub` | your public key |
| `manifest.toml.minisig` | the signature of the manifest, trusted comment `patina-plugin manifest.toml` |
| `plugin.wasm.minisig` | the signature of the module, trusted comment `patina-plugin manifest <signature line of manifest.toml.minisig>` |

The module's signature names the manifest's signature, so a manifest and a module of different
versions never verify together, even with the same key. The file is a plain `ustar` archive
with exactly these members, at most 32 MiB.

## What users see

- **First install:** Patina shows the key and remembers it for that plugin name (trust on first
  use).
- **Update with the same key:** installs normally and keeps the approved servers and the saved
  token (if the token goes the same way).
- **Update with another key, or unsigned:** a clear warning; it installs only after the user
  ticks "I trust the new key" (or "I trust this plugin"). Approved servers start off again and
  the saved token is removed. From a repository it is refused.
- The key stays remembered after the plugin is removed, so a later unsigned file of the same
  name gets the warning too.
- **A trusted key:** the user can trust your key on a plugin's page ("Trust this key…"). Plugins
  signed with it then install and update without the rights review, from a file or a
  repository. A changed key or an unsigned file still gets the warning above.

## Keep your key

- One key for all your plugins is fine; administrators can then allow all of them with one
  line:

  ```toml
  # /etc/patina/policy.toml
  [[allowed_plugin]]
  key = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3"
  ```

- Changing the key costs your users a warning and their approvals. Do it only when the old key
  is lost or compromised, and announce the new key where users can check it.
- Never put the secret key into the plugin's repository or into a CI log.
