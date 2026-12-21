#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds patina-<version>-x86_64-linux.tar.gz (file tree from /usr, source for
# the Arch package patina-bin).
#
# Usage: packaging/build-tarball.sh <version> <binary> <output-dir>
set -eu
umask 022

version=${1:?Usage: build-tarball.sh <version> <binary> <output-dir>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$root/packaging/stage.sh" "$bin" "$work/stage"
mkdir -p "$out"
file="$out/patina-$version-x86_64-linux.tar.gz"
# Reproducible: fixed order, timestamps, ownership
tar --sort=name --mtime='2000-01-01 00:00Z' --owner=0 --group=0 --numeric-owner \
    -C "$work/stage" -cf - usr | gzip -9n > "$file"
echo "$file"
