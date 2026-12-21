#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds Patina-<version>-x86_64.AppImage from a finished binary.
# Requires appimagetool (command in $APPIMAGETOOL, otherwise from PATH).
#
# Usage: packaging/build-appimage.sh <version> <binary> <output-dir>
set -eu
umask 022

version=${1:?Usage: build-appimage.sh <version> <binary> <output-dir>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
tool=${APPIMAGETOOL:-appimagetool}
app_id=io.github.chrweiss123.Patina
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

appdir="$work/Patina.AppDir"
"$root/packaging/stage.sh" "$bin" "$appdir"
# The AppImage standard expects the desktop file and icon in the root directory.
cp "$appdir/usr/share/applications/$app_id.desktop" "$appdir/$app_id.desktop"
cp "$appdir/usr/share/icons/hicolor/scalable/apps/$app_id.svg" "$appdir/$app_id.svg"
# File managers read .DirIcon as PNG.
cp "$appdir/usr/share/icons/hicolor/256x256/apps/$app_id.png" "$appdir/.DirIcon"
ln -s usr/bin/patina "$appdir/AppRun"

mkdir -p "$out"
file="$out/Patina-$version-x86_64.AppImage"
# $tool is intentionally unquoted: it may contain extra options
# (e.g. "appimagetool.AppImage --appimage-extract-and-run" without FUSE).
# shellcheck disable=SC2086
ARCH=x86_64 $tool "$appdir" "$file" >/dev/null
chmod +x "$file"
echo "$file"
