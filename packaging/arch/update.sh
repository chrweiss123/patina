#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Sets version and SHA-256 checksum in the PKGBUILD (AUR package patina-bin) for a release.
# Only the lines pkgver=, pkgrel= and sha256sums= may change; anything else stops the script
# and leaves the PKGBUILD as it was.
#
# Usage: packaging/arch/update.sh <version> [tarball]      (e.g. 0.8.0)
#   tarball: the release's patina-<version>-x86_64-linux.tar.gz. Without it, it is downloaded
#   from the GitHub release. The release job passes the file it has just signed and published.
set -eu

version=${1:?Usage: update.sh <version> [tarball]}
case "$version" in
    *[!0-9.]* | .* | *. | *..* | '')
        echo "update.sh: '$version' is not a plain version like 0.8.0" >&2
        exit 2
        ;;
esac
dir=$(cd "$(dirname "$0")" && pwd)
pkgbuild="$dir/PKGBUILD"
if [ $# -ge 2 ]; then
    sum=$(sha256sum "$2" | cut -d' ' -f1)
else
    url="https://github.com/chrweiss123/patina/releases/download/v$version/patina-$version-x86_64-linux.tar.gz"
    sum=$(curl -fsSL "$url" | sha256sum | cut -d' ' -f1)
fi
case "$sum" in
    *[!0-9a-f]* | '')
        echo "update.sh: no checksum" >&2
        exit 1
        ;;
esac
[ ${#sum} -eq 64 ] || { echo "update.sh: no checksum" >&2; exit 1; }

new=$(mktemp)
trap 'rm -f "$new"' EXIT
sed "s/^pkgver=.*/pkgver=$version/; s/^pkgrel=.*/pkgrel=1/; s/^sha256sums=.*/sha256sums=('$sum')/" \
    "$pkgbuild" > "$new"
# Every changed line must be one of the three keys.
if diff "$pkgbuild" "$new" | grep '^[<>]' | grep -Ev '^[<>] (pkgver|pkgrel|sha256sums)=' > /dev/null; then
    echo "update.sh: other lines would change; PKGBUILD left as it was" >&2
    exit 1
fi
cat "$new" > "$pkgbuild"
echo "PKGBUILD: version $version, SHA-256 $sum"
