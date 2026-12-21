#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Baut patina-<Version>-x86_64-linux.tar.gz (Dateibaum ab /usr, Quelle für das
# Arch-Paket patina-bin).
#
# Aufruf: packaging/build-tarball.sh <Version> <Binary> <Ausgabeordner>
set -eu
umask 022

version=${1:?Aufruf: build-tarball.sh <Version> <Binary> <Ausgabeordner>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$root/packaging/stage.sh" "$bin" "$work/stage"
mkdir -p "$out"
file="$out/patina-$version-x86_64-linux.tar.gz"
# Reproduzierbar: feste Reihenfolge, Zeitstempel, Eigentümer
tar --sort=name --mtime='2000-01-01 00:00Z' --owner=0 --group=0 --numeric-owner \
    -C "$work/stage" -cf - usr | gzip -9n > "$file"
echo "$file"
