#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Baut patina-<Version>-1.x86_64.rpm aus einem fertigen Binary.
#
# Aufruf: packaging/build-rpm.sh <Version> <Binary> <Ausgabeordner>
set -eu
umask 022

version=${1:?Aufruf: build-rpm.sh <Version> <Binary> <Ausgabeordner>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$root/packaging/stage.sh" "$bin" "$work/stage"
mkdir -p "$work/top" "$out"
# Eigene (leere) RPM-Datenbank, damit der Systembestand unberührt bleibt.
if ! LC_ALL=C rpmbuild -bb "$root/packaging/rpm/patina.spec" \
    --define "_topdir $work/top" \
    --define "_dbpath $work/rpmdb" \
    --define "pkg_version $version" \
    --define "stage_dir $work/stage" \
    --define "build_date $(LC_ALL=C date +'%a %b %d %Y')" >"$work/rpmbuild.log" 2>&1; then
    cat "$work/rpmbuild.log" >&2
    exit 1
fi
cp "$work"/top/RPMS/x86_64/patina-"$version"-1.x86_64.rpm "$out/"
echo "$out/patina-$version-1.x86_64.rpm"
