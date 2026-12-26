#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds patina-<package version>-1-x86_64.pkg.tar.zst with makepkg (Arch Linux, CachyOS). The
# package version is <version>, a pre-release X.Y.Z-rc.N (also alpha, beta) becomes X.Y.Zrc.N
# (packaging/pkg-version.sh).
# Runs as a normal user (makepkg refuses root); needs makepkg and fakeroot (base-devel).
#
# Usage: packaging/build-arch.sh <version> <binary> <output-dir>
set -eu
umask 022

version=${1:?Usage: build-arch.sh <version> <binary> <output-dir>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
pkgver=$(sh "$root/packaging/pkg-version.sh" arch "$version")
mkdir -p "$out"
out=$(cd "$out" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

sh "$root/packaging/stage.sh" "$bin" "$work/stage"
sed "s/@VERSION@/$pkgver/" "$root/packaging/arch/PKGBUILD.release" > "$work/PKGBUILD"
cd "$work"
# Fixed timestamps in the package; no download, nothing installed (--nodeps).
SOURCE_DATE_EPOCH=946684800 PKGDEST="$out" SRCDEST="$work" BUILDDIR="$work/build" \
    PKGEXT=.pkg.tar.zst PACKAGER="Patina CI" makepkg --nodeps --noconfirm --clean
file="$out/patina-$pkgver-1-x86_64.pkg.tar.zst"
test -f "$file"
echo "$file"
