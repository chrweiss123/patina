#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Prints the package version for Patina's version (Cargo.toml).
#
# A release X.Y.Z stays as it is. A pre-release X.Y.Z-P.N (P: alpha, beta or rc) cannot keep
# its "-": rpm and pacman refuse it in a version, and dpkg would sort X.Y.Z-rc.N above X.Y.Z.
# So it becomes
#   deb, rpm: X.Y.Z~P.N  (a "~" sorts before everything, also before the end: older than X.Y.Z)
#   arch:     X.Y.ZP.N   (pacman's vercmp knows no "~"; letters after the release number make
#                         it older than X.Y.Z)
# All three sort alpha < beta < rc < the release (the words compare as letters).
# Tarball and AppImage keep the Cargo version in their names. Anything else is refused.
#
# Usage: packaging/pkg-version.sh <deb|rpm|arch> <version>
set -eu

usage='Usage: pkg-version.sh <deb|rpm|arch> <version>'
if [ "$#" -ne 2 ]; then
    echo "$usage" >&2
    exit 2
fi
kind=$1
version=$2
case "$kind" in
    deb | rpm | arch) ;;
    *)
        echo "$usage" >&2
        exit 2
        ;;
esac
# One line only: grep would accept a version with a good line among others.
if [ "$(printf '%s\n' "$version" | wc -l)" -ne 1 ] ||
    ! printf '%s\n' "$version" | grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?'; then
    echo "pkg-version.sh: not a release (X.Y.Z) or pre-release (X.Y.Z-alpha.N, -beta.N, -rc.N): $version" >&2
    exit 2
fi

case "$version" in
    *-*)
        core=${version%%-*}
        pre=${version#*-}
        if [ "$kind" = arch ]; then
            printf '%s%s\n' "$core" "$pre"
        else
            printf '%s~%s\n' "$core" "$pre"
        fi
        ;;
    *) printf '%s\n' "$version" ;;
esac
