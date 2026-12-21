#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Baut patina_<Version>_amd64.deb aus einem fertigen Binary.
#
# Aufruf: packaging/build-deb.sh <Version> <Binary> <Ausgabeordner>
set -eu
umask 022

version=${1:?Aufruf: build-deb.sh <Version> <Binary> <Ausgabeordner>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

pkg="$work/pkg"
"$root/packaging/stage.sh" "$bin" "$pkg"

# Debian erwartet die Lizenz unter /usr/share/doc/<Paket>/copyright.
mv "$pkg/usr/share/licenses/patina/LICENSE" "$pkg/usr/share/doc/patina/copyright"
rm -r "$pkg/usr/share/licenses"

mkdir -p "$pkg/DEBIAN"
size=$(du -sk "$pkg/usr" | cut -f1)
cat > "$pkg/DEBIAN/control" <<CONTROL
Package: patina
Version: $version
Section: utils
Priority: optional
Architecture: amd64
Maintainer: chrweiss123 <119042134+chrweiss123@users.noreply.github.com>
Installed-Size: $size
Depends: libc6 (>= 2.34), libgcc-s1, libwayland-client0, libxkbcommon0
Recommends: libvulkan1, mesa-vulkan-drivers, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon-x11-0
Homepage: https://github.com/chrweiss123/patina
Description: Schlankes Terminal mit Split-Panes
 Patina ist ein modernes, schlankes Terminal für Linux mit Split-Panes im
 Terminator-Stil. Es läuft unter Wayland nativ und fällt bei Bedarf auf X11
 zurück.
CONTROL

# Prüfsummen aller Dateien
(cd "$pkg" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)

mkdir -p "$out"
dpkg-deb --root-owner-group -Zxz --build "$pkg" "$out/patina_${version}_amd64.deb" >/dev/null
echo "$out/patina_${version}_amd64.deb"
