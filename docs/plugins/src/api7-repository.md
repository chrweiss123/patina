# Repositories and installing (API 7)

A repository is a static folder on any web server.

```text
repo.pub                   the repository's public key
index.json                 the list ("format": 6)
index.json.sig             its signature
files/<id>-<version>.patina-plugin
```

```sh
patina --plugin-tool keygen my-repo
cp hello-1.0.0.patina-plugin repo/files/
patina --plugin-tool index repo --key my-repo.key --name "My plugins"
patina --plugin-tool verify repo
```

`index` lists every signed package in `files/`, signs the list with the same hybrid scheme and
copies the public key to `repo.pub`. An unsigned package, or two files for one id and
version, stops it. Publish the repository's fingerprint (`fingerprint my-repo.pub`) on a
second channel, for example your web page: users pin the fingerprint when they add the
repository, and `verify repo --fingerprint <hex>` checks it offline.

Patina refuses a list that is signed by another key than the pinned one, a list older than
the last one it accepted, a list of 2.x packages (`"format": 1`) and any package that differs
from its entry in size, SHA-256, signer or manifest.

## Install, update, remove

A plugin lands in `plugins/<id>/` of the data folder. What the user granted is kept apart, in
`plugin-consent/<id>.toml`, so an update replaces the package and leaves the choices alone, and
a package cannot widen them.

- **New plugin:** the user sees every right with its reason and every network target, and
  chooses.
- **Update that asks for nothing new:** the granted rights stay.
- **Update that asks for a new right or target:** the user decides again.
- **Disable** keeps the files and the consent; **remove** deletes both.

Every start verifies the folder again. A changed file or a signer other than the remembered
one keeps the plugin from loading.
