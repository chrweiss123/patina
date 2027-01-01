# Repositories

A repository is a static folder on any web server (GitHub Pages works) with a signed list of
plugins. Users add its address once in Settings → Plugins & modules → Plugins and see its plugins under Available
plugins; they install them through the usual review and get updates when a newer version is
listed.

```text
repo.pub                   the repository's public key
index.json                 the list ("format": 7)
index.json.sig             its signature
files/<id>-<version>.patina-plugin
```

## Make one

```sh
patina --plugin-tool keygen my-repo                 # my-repo.key (secret), my-repo.pub
mkdir -p site/files
cp hello-1.0.0.patina-plugin site/files/            # each package signed with --key
patina --plugin-tool index site --key my-repo.key --name "My plugins"
patina --plugin-tool verify site
patina --plugin-tool fingerprint my-repo.pub        # publish this on a second channel
```

`index` lists every signed package in `files/`, signs the list with the same hybrid scheme and
copies the public key to `repo.pub`. An unsigned package, or two files for one plugin id, stops
it. Upload `site/` to the web server. The secret key `my-repo.key` stays off the server and out
of the repository.

Publish the repository's **fingerprint** somewhere else than the repository itself, for example
your web page. A user adds the repository with its address and that fingerprint (Patina never
takes the key from the server); from then on every list must be signed by that key.
`verify <folder> --fingerprint <hex>` checks it offline.

## What Patina checks

- The address is https, and a repository is contacted only when the user asks (Fetch, Install,
  Update), or once a day if the user switched that on for this repository (it fetches the list
  and nothing else).
- The list must be signed by the pinned key. A list signed by another key is refused, and so is a
  list older than the last one Patina accepted, so an old list cannot bring back an old version.
- A list that does not hold plugins of API 7 (`"format": 7`) is refused.
- A package must match its entry in size, SHA-256, signer and manifest before anything is
  written; then it goes through the same review as a file, and nothing is installed before the
  user presses Install. A plugin is never replaced by an older version from a list.

A user may also mark your repository, or your signing key, as **trusted**. Plugins from a trusted
source install and update without the review, except when a new version asks for something new
that is risky (a right the review marks, such as `pane.read` or `pane.send`, or a new server): then
the review opens as for any package. So an update that keeps its rights is installed unseen, and
one that wants more is not. Keep the rights of your plugin stable between versions to keep that
true for your users.

To raise the version of a plugin, change `version` in `plugin.toml`, pack, sign with the same key,
replace the old file in `files/` with the new one and run `index` again. The list has one version
per plugin; `index` refuses two files for one id.
