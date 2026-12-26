#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds patina_<package version>_amd64.deb from a finished binary. The package version is
# <version>, a pre-release X.Y.Z-rc.N (also alpha, beta) becomes X.Y.Z~rc.N
# (packaging/pkg-version.sh).
#
# Usage: packaging/build-deb.sh <version> <binary> <output-dir>
set -eu
umask 022

version=${1:?Usage: build-deb.sh <version> <binary> <output-dir>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
pkgver=$(sh "$root/packaging/pkg-version.sh" deb "$version")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

pkg="$work/pkg"
"$root/packaging/stage.sh" "$bin" "$pkg"

# Debian expects the license at /usr/share/doc/<package>/copyright.
mv "$pkg/usr/share/licenses/patina/LICENSE" "$pkg/usr/share/doc/patina/copyright"
rm -r "$pkg/usr/share/licenses"

mkdir -p "$pkg/DEBIAN"
size=$(du -sk "$pkg/usr" | cut -f1)
cat > "$pkg/DEBIAN/control" <<CONTROL
Package: patina
Version: $pkgver
Section: utils
Priority: optional
Architecture: amd64
Maintainer: chrweiss123 <119042134+chrweiss123@users.noreply.github.com>
Installed-Size: $size
Depends: libc6 (>= 2.34), libgcc-s1, libwayland-client0, libxkbcommon0
Recommends: libvulkan1, mesa-vulkan-drivers, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon-x11-0, libglib2.0-bin
Homepage: https://github.com/chrweiss123/patina
Description: Lean terminal with split panes
 Patina is a modern, lean terminal for Linux with Terminator-style split
 panes. It runs natively on Wayland and falls back to X11 when needed.
CONTROL

# Checksums of all files
(cd "$pkg" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)

mkdir -p "$out"
dpkg-deb --root-owner-group -Zxz --build "$pkg" "$out/patina_${pkgver}_amd64.deb" >/dev/null
echo "$out/patina_${pkgver}_amd64.deb"
