# Export and import

Settings → **Export & Import** takes your setup to another computer, or keeps
a copy of it.

**Export**: switch on the areas you want (Settings & shortcuts, Snippets,
Rules, Layouts, Host lists & notes, Saved broadcast selections, Own color schemes,
Plugins and their rights, SSH tunnels, Workspaces, VPN profiles (without keys)), check the file name (suggested:
`~/patina-export-<date>.patina-export`) and press "Export". The result is one
`.patina-export` file: a tar archive with plain text inside
(`patina-export.toml` first, then `config.toml`, `snippets.toml`,
`rules.toml`, `layouts.toml`, `hosts.toml` (the host lists, notes and connection types of the inventory, in the format of 2.x), `broadcast-selections.json`, `themes/<name>.toml`,
`plugins/<name>.patina-plugin`, `plugins/<name>.grants.toml`, `tunnels.toml`,
`workspaces.toml` and `vpn.toml`). It is
written with mode 600, never over an existing file and never through a link;
the folder must exist and is left as it is. An export is at most 64 MB.
The export gets the lowest format that holds its areas, so older versions can still read
it: 5 with VPN profiles, 4 with workspaces (both need Patina 2.0), 3 with SSH tunnels
(Patina 0.12), 2 with rules, else 1. All formats: [Files and formats](formats.md).

Never exported: the session, histories, secrets (also the keys of VPN profiles: import
their `.conf` file again on the other computer), host lists marked "Only on
this device" (and the notes of hosts only those lists hold), the signing keys
you trusted, the plugins' action log and data, the rule log, the settings of plugins,
the plugin repositories you added, paired devices and relays, the AI assistant's settings,
team libraries, serial consoles, evidence logs and case files, and the settings that belong
to this computer: font size, interface size, blur, software rendering, log level, evidence
log folder, IOC lists, dropdown screen, meter hardware and VPN interfaces, VPN names, the
switch of automatic rule runs (always written as off) and the environment variables of
profiles and of workspaces.
The hosts of lists marked "Only on this device" stay out of the other areas
too: a layout with a pane on such a host is left out, so is a rule that names
such a host or list and an SSH tunnel via such a host (as SSH host, jump host
or target), so is a workspace that names such a list or host, a snippet loses
those list and host names in where it is offered, and a saved broadcast
selection loses those hosts, also where a pattern names one (each is left out
if nothing else is left). The page says how many, and names a plugin that
cannot be read and is therefore left out.

**Import**: enter the path of an export file and press "Load" (on X11 you can
also drop the file on the window). Nothing changes yet. For each area the page
shows what an import would do (new, changed, removed, unchanged); "Show
changes" lists the entries, and settings worth a second look (the live host
pattern, the commands that ask before broadcast, keeping the broadcast
history after a restart, the plugins switch, the update check, desktop
notifications, the hosts whose evidence log starts by itself, what is
redacted from evidence by default and the own redaction patterns, how long
evidence logs are kept, where the input
editor keeps its history, keeping shells running in the background, shared ssh
connections and the hosts kept out of them, a profile's shell or arguments) are
marked "Check": they are
always listed, first, and the area shows how many there are. If "Replace"
would remove profiles that have environment variables, the page says so. Each
area can be switched off, and imported with:

* **Merge** (the default): entries of the file are added or replace the ones
  with the same name; everything else stays.
* **Replace**: the area becomes what the file holds; for the own color
  schemes this removes the files the export does not have.

A VPN profile that an import removes (with "Replace", or one whose name only
differs in case with "Merge") also loses its keys in the keyring, and the page
says for how many; a profile that stays keeps them. Going back to the saved
state later brings such a profile back without keys: import its `.conf` file
again.

In both modes the settings of this computer keep their values, and host lists
marked "Only on this device" stay, with their notes. An area the file holds
but this computer cannot take (an unreadable `inventory.json` or
`broadcast-selections.json`, no folder for it)
is shown as "Unusable" with the reason.

Import does exactly what the preview shows: if settings, snippets, layouts or
host lists on this computer changed since the file was loaded so that the
result would differ, nothing is imported, the preview is made again and you
import once more.

Before anything is changed, Patina saves the areas the import touches as an
export file in `~/.local/state/patina/backups/`
(`before-import-<time>.patina-export`; the newest five are kept, mode 600 in
a folder with mode 700). Import that file with "Replace" to go back. It also
holds all host notes, those of hosts in lists marked "Only on this device"
included. Like every export file it lacks the settings of this computer and
the environment variables of profiles, so when the settings are imported the
whole `config.toml` is saved next to it as `before-import-<time>.config.toml`
(also the newest five, mode 600). A backup never replaces an older one (a
second one in the same second gets `-2` after the time). If the backup cannot be written, nothing is
imported. Settings, snippets and layouts are then saved like any other change
in the settings. A color scheme file the backup does not hold (one Patina
cannot use, or a link) is never written over or removed; the preview and the
page name it.

SSH tunnels are compared by name; imported tunnels start only when you click
Start (see [SSH tunnels](tunnels.md)).

Workspaces are compared by name (see [Workspaces](workspaces.md)). An export
holds no environment variables of workspaces: an imported workspace without
any keeps those of the local workspace of the same name. The backup before an
import keeps them, so importing it brings them back; a workspace whose file
brings variables of its own is marked "Check".

Plugins are never installed by an import. Each plugin of the file that is new
or differs from the installed one opens the usual install review on the
Plugins page, one after another: the signature is checked, an unsigned plugin
needs "I trust this plugin", and the review is the one confirmation. The review
names the rights, servers and channels the other computer allowed, and those
are ticked (as far as they are ticked for an install here: an update from
another publisher starts with the low-risk rights and every server off). What
the other computer did not allow stays unticked. API
tokens are never exported: they stay in the keyring of each computer. "Cancel" leaves a plugin out,
and the next one follows. Opening another plugin file for review meanwhile
leaves the imported plugin out, with a notice.

An export file is read strictly: size limits for the file and each part, only
known names, no links or folders, every part checked by the reader of the file
it stands for. The reader is fuzzed in CI.
