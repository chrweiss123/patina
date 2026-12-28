# Updates

On startup and every 24 hours after that (unless turned off in the settings),
Patina asks GitHub whether a newer version exists and shows a notice. Nothing is downloaded until you click
"Update now". Only packages carrying a valid signature from the key built into
Patina are installed. Running shells stay open; the new version takes effect
after a restart.

| Installation | Update                                                        |
|--------------|---------------------------------------------------------------|
| .deb         | `apt install` as root (system password prompt)                |
| .rpm         | `dnf install` as root (system password prompt)                |
| AppImage     | The file is replaced                                          |
| .pkg.tar.zst (Arch, CachyOS) | `pacman -U` as root (system password prompt)  |
| Arch (AUR)   | Notice only, update with your AUR helper                      |
| From the [Patina repository](install.md#package-repositories) (apt, dnf, pacman) | Notice only, update with your package manager |

For the .deb, .rpm and Arch package the password prompt asks to run
`/usr/bin/patina`: as root it reads the downloaded package once, checks its
signature, release and format again and installs exactly that copy from a fresh
folder owned by root.

A pre-release (an alpha such as `2.0.0-alpha.1`, a beta such as `2.0.0-beta.1` or a
release candidate such as `1.0.0-rc.1`: a GitHub pre-release with notes only,
tested from the CI artifacts; never signed and never in the package repositories)
is offered its release (`2.0.0`, `1.0.0`) and later ones; only plain
releases are ever offered, never a later alpha, beta or candidate.

Disable with the setting "Check for updates automatically" (Settings, General)
or with `PATINA_NO_UPDATE=1`.
"Check for updates now" (Settings, General) checks once at any time, also with
the setting off (not with `PATINA_NO_UPDATE=1`), and shows the result right
there. Patina's other network connections are listed under
[Security](security.md#network); there is no telemetry.

## Upgrading from 1.x

Your files stay as they are: Patina 2 reads the settings, host lists, snippets,
layouts, rules, tunnels and plugin files of 1.x without converting them (the
formats did not change, see [Files and formats](formats.md)). Plugins of API 1
and 2 keep working with the rights you granted, and their tokens stay in the
keyring under the same names. New settings start with their defaults. A plugin
this version cannot use stays off, and a notice names it and says what to do.
`patina --check-config` reads everything as a start does and prints any
problem, without writing anything.

From 2.1 to 2.2 the same holds: the settings (also those 2.1 added), host
info, workspaces, team libraries and the plugins with their rights, settings,
stored data and trusted repositories are taken over as they are, without a
conversion.

## What's new

After an update Patina shows a card once with the changes since the version you
used before (Esc or Enter closes it, the arrow keys, Page Up/Down, Home and End
scroll). Open it again any time from the command palette ("What's new"); it then
shows the current and the previous release. The notes are the built-in
[`CHANGELOG.md`](https://github.com/chrweiss123/patina/blob/main/CHANGELOG.md) (English only; nothing is fetched from the
network). The version it was last shown for is kept in `last-seen-version` in the
state folder (`$XDG_STATE_HOME/patina`, mode 600). A first start shows nothing,
since nothing is new.
