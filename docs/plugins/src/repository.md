# Your own repository

A plugin repository is a plain folder on a web server (GitHub Pages works) with a signed list
of plugins. Users add it once in Settings → Plugins → **Repositories**; from then on they see
your plugins under **Available plugins**, install them with the usual review and get updates on
the plugin's tile (**Update to 0.2.0**). Patina 0.12 or newer.

Patina contacts a repository only when the user presses **Fetch** (or turns on **Check for
plugin updates once a day**, off by default; it fetches only the lists and installs nothing),
when the user **Check**s a new repository, and when the user installs or updates a plugin from
it. Never at start-up.

## The layout

```text
<base>/minisign.pub                          the repository key (a minisign public key file)
<base>/index.json                            the list of plugins (at most 1 MiB)
<base>/index.json.minisig                    its signature (at most 4 KiB)
<base>/files/<name>-<version>.patina-plugin  the plugin files (signed, at most 8 MiB each)
```

The base address is `https://`, a DNS name (no IP address, no user, optional port) and a path of
letters, digits and `. _ ~ / -` (no `..`, no query), at most 200 characters, for example
`https://example.github.io/team-plugins/`.

## Build it with `patina --plugin-tool`

You do not write `index.json` by hand. The tool packs, signs and lists with the same rules Patina
uses when it installs. It never uses the network; signing needs `minisign`.

```text
patina --plugin-tool pack   <plugin-dir> <module.wasm> <out.patina-plugin> [--key <minisign.key> --pub <minisign.pub>] [--password-file <file>]
patina --plugin-tool sign   <file.patina-plugin> --key <minisign.key> --pub <minisign.pub> [--password-file <file>]
patina --plugin-tool index  <repo-dir> --key <minisign.key> --pub <minisign.pub> [--name <text>] [--generated <unix seconds>] [--password-file <file>]
patina --plugin-tool verify <repo-dir> [--pub <minisign.pub>]
patina --plugin-tool --help
```

Exit codes: 0 all is well, 1 a problem, 2 wrong arguments. Files are written with mode 600.

### Step by step

1. A key pair for the repository (keep the secret key off the web server):

   ```sh
   minisign -G -p repo.pub -s repo.key
   ```

2. Pack and sign each plugin into `site/files/`. Each needs a plain `X.Y.Z` version:

   ```sh
   mkdir -p site/files
   patina --plugin-tool pack my-plugin target/wasm32-unknown-unknown/release/my_plugin.wasm \
       site/files/my-plugin-1.0.0.patina-plugin --key repo.key --pub repo.pub
   ```

   A plugin may also be signed with its author's own key; the list names each plugin's key.

3. Write and sign the list, then check everything:

   ```sh
   patina --plugin-tool index site --key repo.key --pub repo.pub --name "Team plugins"
   patina --plugin-tool verify site
   ```

   `index` reads every `site/files/*.patina-plugin`, writes `index.json` sorted by name, signs it
   and copies `repo.pub` to `site/minisign.pub`. `--name` defaults to "Plugins", `--generated` to
   now. With a fixed `--generated` (for example the commit time) the same input gives the same
   files.

4. Publish `site/` on a web server, for example with the [GitHub Pages
   template](github-pages.md).

5. Tell your users the address and the key line (the second line of `repo.pub`) on a channel
   they trust.

### Adding it in Patina

Settings → Plugins → Repositories → **Add repository…**: **Name** (optional: the list's name is
taken), **Address** and **Key** (optional, but best: the key line you publish). **Check** fetches
the key, the list and its signature and shows the key ("Compare this key with the one the owner
publishes."), the list's name and the number of plugins. If a key was typed, it must match.
**Add** pins the key: Patina never takes a new key from the server.

The plugins then appear under **Available plugins** (with a search and a repository filter) with
**Install**, **Update**, **Installed** or a reason why not ("Needs Patina 0.13.0", "Not allowed
by the system policy").

### A repository users trust

For a company repository, users can press **Trust…** on its row (one confirmation). From then on
its plugins install and update without the rights review: they get every right, server and
channel their manifest asks for (except what the system policy denies and what the user switched
off for the installed version), and each install is logged ("from trusted source …"). Nothing else
changes: the list must be signed with the pinned key and every file must match its entry. So
keep the list honest: a new right in an update reaches trusted users without a question. The
system policy can forbid trust or limit it to listed repositories (`[plugins] trusted_sources`,
`trusted_repos`). Users can also trust a signing key (on a plugin's page): every plugin signed
with it is then trusted, from any source.

## Publishing an update

1. Put the new file into `files/` and remove the old one (a list names each plugin once).
2. Run `index` again, with a newer `--generated` than before (or none: now), and `verify`.
3. Publish. Users get it with **Fetch**; the plugin's tile shows **Update to 0.2.0**. With the
   daily check on, Patina says "Plugin updates are available: … Settings → Plugins." The update
   review has a **Changes** block: "New rights", "New servers", "New channels to read", "New
   token fields", "No longer asked for", and a note when the settings fields changed. New rights
   and servers are ticked; the user can untick them before updating. From a repository the
   user trusts, the update installs at once (see above).

## index.json

```json
{
  "format": 1,
  "name": "Team plugins",
  "generated": 1767225600,
  "plugins": [
    {
      "name": "alarm-feed",
      "version": "0.2.0",
      "title": "Alarm feed",
      "title_de": "Alarm-Feed",
      "description": "Fetches the open alarms every minute.",
      "description_de": "Holt jede Minute die offenen Alarme.",
      "author": "Patina examples",
      "api": 2,
      "rights": ["network", "channel.publish"],
      "network": ["alarms.example.com"],
      "min_patina": "0.12.0",
      "file": "files/alarm-feed-0.2.0.patina-plugin",
      "size": 48213,
      "sha256": "…64 lower-case hex digits…",
      "key": "RWQ…the plugin's signing key…"
    }
  ]
}
```

- `format` 1. A higher format: "The plugin list needs a newer version of Patina."
- `name`: one line, at most 60 characters. `generated`: Unix seconds.
- At most 500 entries. A plugin name twice refuses the whole list.
- An entry that breaks a rule is skipped (and counted); the rest is used. Unknown members are
  ignored, so later formats can add some.
- `version` and `min_patina`: plain `X.Y.Z`. `index` writes `min_patina` from the manifest:
  0.12.0, or 2.0.0 for a plugin with `api = 3` or the right `pane.git`. A pre-release counts as
  its release (2.0.0-alpha.4 as 2.0.0), so set nothing by hand. Title, description and author
  follow the manifest's limits. A right this Patina does not know keeps the entry, shown as "needs a newer Patina".
- `file`: below the repository only (1 to 3 parts of `a-z 0-9 . _ -`, ending
  `.patina-plugin`). `size`: 1 byte to 32 MiB. `sha256`: of the whole file. `key`: the plugin's
  minisign key line.

The signature is a normal minisign signature with the trusted comment
`patina-repo index <generated>`, so it cannot be moved to another list.

## What Patina checks

On every fetch:

- the list is signed with the **pinned** key; otherwise the repository is blocked: "The
  repository is now signed with a different key. Patina does not use it. If its owner announced
  a new key, remove the repository and add it again.";
- the signature is valid and its trusted comment names this list's `generated`;
- `generated` is not older than the last list Patina accepted from this repository (no rollback).

On every install or update, before anything is written:

- the file has the size and the SHA-256 of its entry;
- it is a valid plugin archive and **signed**, with the key the entry names;
- its manifest says the same as the entry (name, version, titles, descriptions, author, API,
  rights, servers);
- this Patina is new enough (`min_patina`);
- the system policy allows the repository and the plugin;
- it is not older than the installed version (no downgrade);
- if the plugin was installed before with another key, it is refused (the user can still
  install a file and confirm the new key).

Updates are only offered from the repository a plugin was installed from.

## Network

HTTPS only, the system's trusted certificates, no redirects followed (a moved repository says
"The repository moved to …; add that address instead."), the proxy from the environment, no
cookies. Timeouts: 10 s to connect, 15 s per read, 30 s for a list or key, 120 s for a plugin
file. Every request is a line in the action log (repository, what, server, status, size,
outcome), never a path or body.

## A new repository key

Users never get a new key from the server: for them a new key means a new repository. They
remove it and add it again, checking the new key. Announce it where they can verify it, and
keep the old key's secret safe until everyone moved.

## The official repository

Patina comes with one repository, **Patina examples** (marked **Official**), at
`https://chrweiss123.github.io/patina/plugins/`, signed with the same key as Patina's releases.
It holds the current versions of the [example plugins](examples/index.md) and is updated with
every release. It is listed by default but fetched only after **Fetch**.

## For administrators

The system policy (`/etc/patina/policy.toml`) can switch repositories off, switch off the
official one, forbid users' own repositories, allow only repositories with certain keys and set
repositories for every user:

```toml
[plugin_repos]
enabled = true          # false: no repositories, plugins only from files
official = true         # false: the official repository is off
user_repos = true       # false: users cannot add repositories
# allowed_keys = ["RWQ…"]   # users may add only repositories with these keys

[[plugin_repo]]
name = "Company plugins"
url = "https://plugins.example.com/patina/"
key = "RWQ…the key of the repository…"
```

Plugins from a repository still need to pass `[[allowed_plugin]]` and `deny_rights`.
