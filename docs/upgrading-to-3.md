# Upgrading to 3.0

Patina 3.0 is a rebuild and keeps no backward compatibility: it reads no file, setting,
plugin or session of 2.x or 1.x. Nothing of yours is deleted: the first start renames the
old folders and begins with the defaults.

## What happens at the first start

If the folders of an earlier Patina exist and the marker `format-3` is not in the config folder yet,
Patina renames them, once:

| Old folder | Renamed to |
|---|---|
| `~/.config/patina` | `~/.config/patina.vor-3.0` |
| `~/.local/share/patina` | `~/.local/share/patina.vor-3.0` |
| `~/.local/state/patina` | `~/.local/state/patina.vor-3.0` |
| `~/.cache/patina` | `~/.cache/patina.vor-3.0` |

(`$XDG_CONFIG_HOME`, `$XDG_DATA_HOME`, `$XDG_STATE_HOME` and `$XDG_CACHE_HOME` count where you set
them; a folder that does not exist is skipped.) Then Patina makes new folders, writes `format-3` into
the new config folder and shows a notice that names the renamed folders. Later starts do nothing of
this. Details that matter:

- Nothing is deleted and nothing is copied: the rename keeps every file, with its content and mode
  (the vault, the keys). A second Patina that starts at the same moment waits for the first.
- If `patina.vor-3.0` exists already, it is not touched: the folder gets `patina.vor-3.0-2`, then `-3`, and so on.
- A link in place of a folder (for example to a dotfiles repository) is renamed as a link, never
  followed, and only if it lies in your home folder; its target stays where it is. A folder of
  another user is left alone.
- All or nothing: if a folder cannot be renamed (a read-only parent folder, a folder that is a mount
  point), Patina says which one and why, puts back what it had renamed already, and tries again at the
  next start. Nothing is renamed without an absolute `HOME`.
- While a Patina of an earlier version still runs (for example because you upgraded the package with
  its window open), nothing is renamed: it would write its files into the new folders again.
  A start of 3.0 then hands its request to that Patina and ends; close all its windows and start
  Patina again.
- `patina --first-start` does the same without opening a window (in the language of your system;
  exit code 1 when a folder could not be renamed or a Patina still runs); `patina --check-config` says
  when the first start is still to come.
- The session service (persistent shells) takes the same step before it writes its log.

## What 3.0 does not read

Everything in the old folders: the settings (`config.toml`), shortcuts, profiles, snippets, layouts, rules,
tunnels, workspaces, host lists, notes and host info, saved broadcast selections, the session and its
histories, installed plugins with their rights and stored data, the plugin repositories and keys you
trusted, team libraries, runbooks, own colour schemes, the logs and the encrypted
[secrets vault](secrets.md). Plugins of 2.x do not run: 3.0 has its own
plugin interface (see the [plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/)).

## What to set up again

Start with the defaults and set up what you use: your hosts (see [Hosts](hosts.md), the
inventory can read your `~/.ssh/config`), shortcuts, profiles and snippets, plugins (install them
again from a repository or a file), and the vault (below). Open the old file next to the new
page when you want to copy a value; the files are plain text.

- **Settings, snippets, rules, layouts, host lists:** an export made with 2.x
  (`.patina-export`, Settings → General → Export & Import) can still be loaded; the page shows what an
  import would change before anything is written. Take the export before you upgrade, or run 2.x again
  from its package.
- **The secrets vault:** the file is a format of its own. To keep using it, copy
  `~/.local/share/patina.vor-3.0/secrets/vault` to `~/.local/share/patina/secrets/vault` (mode 600);
  the password is the same.
- **Keys and tokens in the keyring** (the Secret Service of your desktop) are not in these folders
  and stay as they are.

## Going back

Rename the folders back. Close Patina first, then (shown for the config folder; do the same for the data,
state and cache folders that exist):

```sh
mv ~/.config/patina ~/.config/patina.3.0
mv ~/.config/patina.vor-3.0 ~/.config/patina
```

Install the 2.x package again (a 2.x Patina does not know the marker and reads the old files
as they were). The 3.0 folder you moved away stays as a copy; 3.0 does not read 2.x files back from
it, and 2.x cannot read the files of 3.0.
