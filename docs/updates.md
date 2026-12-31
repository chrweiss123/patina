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

## Upgrading from 2.x

Patina 3.0 reads no file of 2.x or 1.x. At its first start it renames the old
folders (`~/.config/patina` to `~/.config/patina.vor-3.0`, the same for the
data, state and cache folders), deletes nothing and starts with the defaults.
What is renamed, what to set up again and how to go back is on the page
[Upgrading to 3.0](upgrading-to-3.md).

## What's new

After an update Patina opens the "What's new" window once, with the changes
since the version you used before. It is a resizable window inside Patina: on a
wide window a list of versions (newest first, the new ones marked) sits on the
left, on a narrow one two arrow buttons step through the versions. A version
that has highlights shows them as cards with an icon, a short text and a "Try it"
button that opens the settings page or runs the command the card is about;
below them every version lists its changes from the built-in
[`CHANGELOG.md`](https://github.com/chrweiss123/patina/blob/main/CHANGELOG.md)
(English; nothing is fetched from the network). The highlights are data in the
program (`src/whatsnew_data.rs`), in English and German.

Keys: Left / Right step to the older / newer version, Tab moves through the "Try it"
buttons, the switch and the link, Page Up/Down, Home and End scroll, Esc or
Enter closes. Open it again any time from the command palette ("What's new"),
or after "Show automatically after updates" (Settings > General, `general.whats_new`,
on by default) is off. With that switch off the window never opens by itself,
but the version is still remembered. "All changes on GitHub" opens the release
page, but only after you click it and through the usual link confirmation.

The version it was last shown for is kept in `last-seen-version` in the state
folder (`$XDG_STATE_HOME/patina`, mode 600). A first start shows nothing, since
nothing is new.
