#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Baut Patina-<Version>-x86_64.AppImage aus einem fertigen Binary.
# Benötigt appimagetool (Aufruf in $APPIMAGETOOL, sonst im PATH).
#
# Aufruf: packaging/build-appimage.sh <Version> <Binary> <Ausgabeordner>
set -eu
umask 022

version=${1:?Aufruf: build-appimage.sh <Version> <Binary> <Ausgabeordner>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
tool=${APPIMAGETOOL:-appimagetool}
app_id=io.github.chrweiss123.Patina
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

appdir="$work/Patina.AppDir"
"$root/packaging/stage.sh" "$bin" "$appdir"
# Der AppImage-Standard erwartet Desktop-Datei und Icon im Wurzelverzeichnis.
cp "$appdir/usr/share/applications/$app_id.desktop" "$appdir/$app_id.desktop"
cp "$appdir/usr/share/icons/hicolor/scalable/apps/$app_id.svg" "$appdir/$app_id.svg"
# Dateimanager lesen .DirIcon als PNG.
cp "$appdir/usr/share/icons/hicolor/256x256/apps/$app_id.png" "$appdir/.DirIcon"
ln -s usr/bin/patina "$appdir/AppRun"

mkdir -p "$out"
file="$out/Patina-$version-x86_64.AppImage"
# $tool bewusst ohne Anführungszeichen: darf zusätzliche Optionen enthalten
# (z. B. "appimagetool.AppImage --appimage-extract-and-run" ohne FUSE).
# shellcheck disable=SC2086
ARCH=x86_64 $tool "$appdir" "$file" >/dev/null
chmod +x "$file"
echo "$file"
