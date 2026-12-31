#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Checks that a package holds the files every package of Patina must hold: the binary, the
# man pages (patina and one for each subcommand) and the completions of bash, zsh and fish.
# The file list of the package comes on standard input, as the tool of the format prints it
# (dpkg-deb -c, rpm -qlp, pacman -Qlp, tar -tzf, or find in a staged folder); compressed man
# pages count. The images of the smoke test leave man pages out when they install, so the
# list of the package file is the thing to check, not the installed system.
#
# Usage: dpkg-deb -c patina_*.deb | ci/check-package-files.sh
set -eu

list=$(cat)
missing=0
for pattern in \
    'usr/bin/patina' \
    'usr/share/man/man1/patina\.1(\.gz|\.zst|\.xz)?' \
    'usr/share/man/man1/patina-secret\.1(\.gz|\.zst|\.xz)?' \
    'usr/share/man/man1/patina-run\.1(\.gz|\.zst|\.xz)?' \
    'usr/share/man/man1/patina-plugin-tool\.1(\.gz|\.zst|\.xz)?' \
    'usr/share/bash-completion/completions/patina' \
    'usr/share/zsh/site-functions/_patina' \
    'usr/share/fish/vendor_completions\.d/patina\.fish'; do
    if ! printf '%s\n' "$list" | grep -Eq "(^|[ ./])$pattern\$"; then
        echo "check-package-files: missing: $pattern" >&2
        missing=1
    fi
done
exit "$missing"
