#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Places the files of a package under <target-dir>/usr (common base for
# .deb, .rpm, AppImage and tarball).
#
# Usage: packaging/stage.sh <binary> <target-dir>
set -eu
umask 022

bin=${1:?Usage: stage.sh <binary> <target-dir>}
dest=${2:?Usage: stage.sh <binary> <target-dir>}
root=$(cd "$(dirname "$0")/.." && pwd)
app_id=io.github.chrweiss123.Patina

install -Dm755 "$bin" "$dest/usr/bin/patina"
install -Dm644 "$root/packaging/$app_id.desktop" "$dest/usr/share/applications/$app_id.desktop"
# Icons: scalable from the SVG, 16–32 px from the simplified PNGs, the rest from the large PNGs.
logo="$root/assets/logo"
install -Dm644 "$logo/patina-icon.svg" "$dest/usr/share/icons/hicolor/scalable/apps/$app_id.svg"
for size in 16 24 32 48 64 128 256 512; do
    install -Dm644 "$logo/png/patina-icon-$size.png" \
        "$dest/usr/share/icons/hicolor/${size}x${size}/apps/$app_id.png"
done
# The man pages (patina.1 and one for each subcommand; the tests in src/instance.rs keep them
# in step with `patina --help`) and the shell completions (the same tests; the file names are
# the ones the shells look for).
for page in patina patina-secret patina-run patina-plugin-tool; do
    install -Dm644 "$root/packaging/$page.1" "$dest/usr/share/man/man1/$page.1"
done
install -Dm644 "$root/packaging/completions/patina.bash" "$dest/usr/share/bash-completion/completions/patina"
install -Dm644 "$root/packaging/completions/_patina" "$dest/usr/share/zsh/site-functions/_patina"
install -Dm644 "$root/packaging/completions/patina.fish" "$dest/usr/share/fish/vendor_completions.d/patina.fish"
install -Dm644 "$root/README.md" "$dest/usr/share/doc/patina/README.md"
# The user documentation the README links to (docs/<topic>.md; not the plugin book below it).
for page in "$root"/docs/*.md; do
    install -Dm644 "$page" "$dest/usr/share/doc/patina/docs/${page##*/}"
done
install -Dm644 "$root/THIRDPARTY.md" "$dest/usr/share/doc/patina/THIRDPARTY.md"
install -Dm644 "$root/CHANGELOG.md" "$dest/usr/share/doc/patina/CHANGELOG.md"
install -Dm644 "$root/SECURITY.md" "$dest/usr/share/doc/patina/SECURITY.md"
# The commented example of /etc/patina/policy.toml (no package installs a policy).
install -Dm644 "$root/packaging/policy.example.toml" "$dest/usr/share/doc/patina/policy.example.toml"
# The AppArmor profile of the pane VPN (docs/vpn.md): the .deb and the .rpm install it as
# /etc/apparmor.d/patina; the copy here is for the tarball and the AppImage.
install -Dm644 "$root/packaging/apparmor/patina" "$dest/usr/share/doc/patina/apparmor/patina"
# The optional terminfo entry "patina" (TERM stays xterm-256color unless the user sets it),
# compiled, and its source for other systems (tic is part of ncurses on every build system).
mkdir -p "$dest/usr/share/terminfo"
tic -x -o "$dest/usr/share/terminfo" "$root/packaging/terminfo/patina.terminfo"
test -f "$dest/usr/share/terminfo/p/patina"
chmod 644 "$dest/usr/share/terminfo/p/patina"
install -Dm644 "$root/packaging/terminfo/patina.terminfo" "$dest/usr/share/doc/patina/patina.terminfo"
install -Dm644 "$root/assets/fonts/LICENSE-DejaVu.txt" "$dest/usr/share/doc/patina/LICENSE-DejaVu.txt"
install -Dm644 "$root/assets/fonts/LICENSE-Inter.txt" "$dest/usr/share/doc/patina/LICENSE-Inter.txt"
install -Dm644 "$root/assets/fonts/LICENSE-JetBrainsMono.txt" "$dest/usr/share/doc/patina/LICENSE-JetBrainsMono.txt"
install -Dm644 "$root/assets/icons/hugeicons/LICENSE.md" "$dest/usr/share/doc/patina/LICENSE-Hugeicons.md"
install -Dm644 "$root/LICENSE" "$dest/usr/share/licenses/patina/LICENSE"
