# Installation

Packages are available under [Releases](https://github.com/chrweiss123/patina/releases)
(x86_64). They run on Ubuntu 22.04+, Debian 12+, current Fedora,
AlmaLinux 9+, Arch and CachyOS.

| System                    | Command                                                    |
|---------------------------|------------------------------------------------------------|
| Ubuntu, Debian            | `sudo apt install ./patina_<version>_amd64.deb`            |
| Fedora, AlmaLinux, RHEL   | `sudo dnf install ./patina-<version>-1.x86_64.rpm`         |
| Arch, CachyOS             | `sudo pacman -U ./patina-<version>-1-x86_64.pkg.tar.zst`   |
| Arch, CachyOS (AUR)       | `yay -S patina-bin`                                        |
| Anywhere (AppImage)       | `chmod +x Patina-<version>-x86_64.AppImage`, then run it   |

Or set up the [package repositories](#package-repositories): apt, dnf or pacman
then install and update Patina with the rest of the system.

After installation, start Patina from the application menu or with `patina`.
A graphics driver (Vulkan or OpenGL) and Wayland or X11 must be present.

| Command line | Effect |
|---|---|
| `patina` | Open a window (in the running Patina, if there is one) |
| `patina --toggle` | Show or hide the [dropdown window](windows.md#one-patina-dropdown-window) |
| `patina --new-instance` | Start a Patina of its own |
| `patina --no-plugins` | Start a Patina of its own without [plugins](plugins.md) (safe mode) |
| `patina --check-policy [file]` | Check the [system policy](policy.md) (or a draft file) and print what applies |
| `patina --check-config` | Read your settings and the other files of the config folder as a start does and print any problem; changes none of your files (exit code 1 with problems, and before the first start of 3.0, which has not yet renamed the old folders) |
| `patina --first-start` | Do the first start of 3.0 without a window: rename the folders of an earlier version to `<name>.vor-3.0` (see [Upgrading to 3.0](upgrading-to-3.md)); does nothing when it has been done (exit code 1 when a folder could not be renamed or a Patina of an earlier version still runs) |
| `patina --plugin-tool …` | Pack and sign plugins, build and check plugin repositories (see the [plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/)); uses no network |
| `patina secret get NAME` | Print a secret from the running Patina, after your approval if needed (see [Secrets](secrets.md#scripts)) |
| `patina run --env VAR=secret:NAME … -- PROGRAM` | Start a program with secrets in its environment, without a shell (see [Secrets](secrets.md#scripts)) |
| `patina --version`, `--help` | Print the version or the help |

The packages also install the manual pages (`man patina`, `man patina-secret`, `man patina-run`,
`man patina-plugin-tool`) and the completions of bash, zsh and fish for the commands above.

## Arch Linux and CachyOS

Download `patina-<version>-1-x86_64.pkg.tar.zst` and its `.minisig` from the
release, verify it (below), then run
`sudo pacman -U ./patina-<version>-1-x86_64.pkg.tar.zst`. Patina then updates
itself: after checking the signature it has the installed `patina` check the
package again as root and install it with `pacman -U` (system password prompt). CachyOS uses the same package. The package is signed with
minisign, not with a pacman key: if you set `LocalFileSigLevel = Required` in
`/etc/pacman.conf`, pacman refuses it; use the AUR package or the
[repository](#package-repositories) (signed for pacman) then.

Alternatively install `patina-bin` from the AUR; your AUR helper updates it,
Patina only shows a notice. The two packages conflict: use one of them.

## Package repositories

Repositories for apt, dnf and pacman on GitHub Pages hold the packages of the
last three releases (pacman's lists the newest). They are signed with a key of
their own, [`packaging/repo/patina-repo.asc`](https://github.com/chrweiss123/patina/blob/main/packaging/repo/patina-repo.asc),
also at <https://chrweiss123.github.io/patina/patina-repo.asc>. The commands
for each system and the key's fingerprint are in the
[README](https://github.com/chrweiss123/patina#package-repositories).

- apt (Ubuntu 22.04+, Debian 12+; `curl` may need installing first):
  `gpg --show-keys /etc/apt/keyrings/patina.asc` shows the fingerprint; apt
  trusts the key for this source only.
- dnf (Fedora, AlmaLinux 9+, RHEL) asks to import the key and shows its
  fingerprint: compare it.
- pacman (Arch Linux, CachyOS) trusts a locally signed key for every
  repository.

The package `patina` conflicts with the AUR's `patina-bin`: pacman offers to
remove it. Installed from a repository, Patina only shows a notice when a new
version is out (see [Updates](updates.md)). The rpm packages there are signed with
the repository key, so they differ from the release files and their `.minisig`.

## Verifying signatures

Every file has a signature (`.minisig`). Verify with [minisign](https://jedisct1.github.io/minisign/):

```bash
minisign -Vm <file> -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx
```
