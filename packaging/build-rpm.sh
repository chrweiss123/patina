#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds patina-<package version>-1.x86_64.rpm from a finished binary. The package version is
# <version>, a pre-release X.Y.Z-rc.N (also alpha, beta) becomes X.Y.Z~rc.N
# (packaging/pkg-version.sh).
#
# Usage: packaging/build-rpm.sh <version> <binary> <output-dir>
set -eu
umask 022

version=${1:?Usage: build-rpm.sh <version> <binary> <output-dir>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
pkgver=$(sh "$root/packaging/pkg-version.sh" rpm "$version")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$root/packaging/stage.sh" "$bin" "$work/stage"
mkdir -p "$work/top" "$out"
# Separate (empty) RPM database so the system package set stays untouched.
if ! LC_ALL=C rpmbuild -bb "$root/packaging/rpm/patina.spec" \
    --define "_topdir $work/top" \
    --define "_dbpath $work/rpmdb" \
    --define "pkg_version $pkgver" \
    --define "stage_dir $work/stage" \
    --define "build_date $(LC_ALL=C date +'%a %b %d %Y')" >"$work/rpmbuild.log" 2>&1; then
    cat "$work/rpmbuild.log" >&2
    exit 1
fi
cp "$work"/top/RPMS/x86_64/patina-"$pkgver"-1.x86_64.rpm "$out/"
echo "$out/patina-$pkgver-1.x86_64.rpm"
