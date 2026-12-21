#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Legt die Dateien eines Pakets unter <Zielordner>/usr ab (gemeinsame Basis für
# .deb, .rpm, AppImage und Tarball).
#
# Aufruf: packaging/stage.sh <Binary> <Zielordner>
set -eu
umask 022

bin=${1:?Aufruf: stage.sh <Binary> <Zielordner>}
dest=${2:?Aufruf: stage.sh <Binary> <Zielordner>}
root=$(cd "$(dirname "$0")/.." && pwd)
app_id=io.github.chrweiss123.Patina

install -Dm755 "$bin" "$dest/usr/bin/patina"
install -Dm644 "$root/packaging/$app_id.desktop" "$dest/usr/share/applications/$app_id.desktop"
# Icons: scalable aus dem SVG, 16–32 px aus den vereinfachten PNGs, der Rest aus den großen PNGs.
logo="$root/assets/logo"
install -Dm644 "$logo/patina-icon.svg" "$dest/usr/share/icons/hicolor/scalable/apps/$app_id.svg"
for size in 16 24 32 48 64 128 256 512; do
    install -Dm644 "$logo/png/patina-icon-$size.png" \
        "$dest/usr/share/icons/hicolor/${size}x${size}/apps/$app_id.png"
done
install -Dm644 "$root/README.md" "$dest/usr/share/doc/patina/README.md"
install -Dm644 "$root/THIRDPARTY.md" "$dest/usr/share/doc/patina/THIRDPARTY.md"
install -Dm644 "$root/assets/fonts/LIZENZ-DejaVu.txt" "$dest/usr/share/doc/patina/LIZENZ-DejaVu.txt"
install -Dm644 "$root/LICENSE" "$dest/usr/share/licenses/patina/LICENSE"
