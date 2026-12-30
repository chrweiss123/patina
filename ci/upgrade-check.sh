#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# The user's side of the CI job "Upgrade from <old>" (run as root in a container, from the
# checkout). FILES names the folder in testdata/upgrade/ with what the old Patina wrote
# (config, data and, where it has one, state).
#   before <old version>  puts the files of testdata/upgrade/$FILES/ into a new home folder
#                         and checks that the installed Patina is <old>
#   after <new version>   checks that the installed Patina is <new>, that it reads those files
#                         without a problem (patina --check-config) and that it changed none
# The package manager steps are in .github/workflows/ci.yml.
set -eu

usage='Usage: upgrade-check.sh <before|after> <version>'
step=${1:?$usage}
version=${2:?$usage}
files="testdata/upgrade/${FILES:?FILES names the folder in testdata/upgrade/}"
home="$PWD/upgrade-home"
export HOME="$home"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME

sums() {
    (cd "$home" && find . -type f -exec sha256sum {} + | sort)
}

case "$step" in
    before)
        rm -rf "$home"
        mkdir -p "$home/.config" "$home/.local/share"
        cp -r "$files/config" "$home/.config/patina"
        cp -r "$files/data" "$home/.local/share/patina"
        if [ -d "$files/state" ]; then
            mkdir -p "$home/.local/state"
            cp -r "$files/state" "$home/.local/state/patina"
        fi
        chmod -R go-rwx "$home"
        test "$(patina --version)" = "patina $version"
        sums > upgrade-sums
        ;;
    after)
        test "$(patina --version)" = "patina $version"
        patina --check-config
        # Without diff (not in every image): the lists, shown when they differ.
        sums > upgrade-sums-after
        if [ "$(sha256sum < upgrade-sums)" != "$(sha256sum < upgrade-sums-after)" ]; then
            cat upgrade-sums upgrade-sums-after
            echo "::error::the upgrade or the check changed the user's files"
            exit 1
        fi
        echo "Patina $version reads the files of $FILES without a problem and left them alone."
        ;;
    *)
        echo "$usage" >&2
        exit 2
        ;;
esac
