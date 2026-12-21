#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Setzt Version und SHA-256-Prüfsumme im PKGBUILD anhand des GitHub-Releases.
#
# Aufruf: packaging/arch/update.sh <Version>      (z. B. 0.2.0)
set -eu

version=${1:?Aufruf: update.sh <Version>}
dir=$(cd "$(dirname "$0")" && pwd)
url="https://github.com/chrweiss123/patina/releases/download/v$version/patina-$version-x86_64-linux.tar.gz"
sum=$(curl -fsSL "$url" | sha256sum | cut -d' ' -f1)

sed -i "s/^pkgver=.*/pkgver=$version/; s/^pkgrel=.*/pkgrel=1/; s/^sha256sums=.*/sha256sums=('$sum')/" "$dir/PKGBUILD"
echo "PKGBUILD: Version $version, SHA-256 $sum"
