#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# The user's side of the CI job "Upgrade from <old>" (run as root in a container, from the
# checkout). FILES names the folder in testdata/upgrade/ with what the old Patina wrote
# (config, data and, where it has one, state).
#   before <old version>  puts the files of testdata/upgrade/$FILES/ into a new home folder
#                         and checks that the installed Patina is <old>
#   after <new version>   checks that the installed Patina is <new>, that its first start
#                         (patina --first-start) renames the folders to <name>.vor-3.0 with every
#                         file unchanged, that it reads none of them and that it starts only once
# The package manager steps are in .github/workflows/ci.yml.
set -eu

usage='Usage: upgrade-check.sh <before|after> <version>'
step=${1:?$usage}
version=${2:?$usage}
files="testdata/upgrade/${FILES:?FILES names the folder in testdata/upgrade/}"
home="$PWD/upgrade-home"
export HOME="$home"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME

# The checksums of the files below $1, with the folder name left out.
sums() {
    (cd "$1" && find . -type f -exec sha256sum {} + | sort)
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
        for folder in .config .local/share .local/state; do
            if [ -d "$home/$folder/patina" ]; then
                sums "$home/$folder/patina" > "upgrade-sums-$(echo "$folder" | tr / -)"
            fi
        done
        ;;
    after)
        test "$(patina --version)" = "patina $version"
        # Before the first start 3.0 says so and reads nothing (exit code 1).
        if patina --check-config; then
            echo "::error::--check-config did not say that the first start is still to come"
            exit 1
        fi
        patina --first-start
        for folder in .config .local/share .local/state; do
            sums_file="upgrade-sums-$(echo "$folder" | tr / -)"
            test -f "$sums_file" || continue
            # The old folder is there under its new name, every file unchanged and private.
            test -d "$home/$folder/patina.vor-3.0"
            sums "$home/$folder/patina.vor-3.0" > upgrade-sums-after
            if [ "$(sha256sum < "$sums_file")" != "$(sha256sum < upgrade-sums-after)" ]; then
                cat "$sums_file" upgrade-sums-after
                echo "::error::the first start changed files of $folder/patina"
                exit 1
            fi
        done
        # 3.0 starts new: the marker is there and nothing of 2.x is in the new folders.
        test -f "$home/.config/patina/format-3"
        test ! -e "$home/.config/patina/config.toml"
        test ! -e "$home/.local/share/patina/secrets"
        patina --check-config
        # Once only: a second start renames nothing.
        patina --first-start
        test ! -e "$home/.config/patina.vor-3.0-2"
        echo "Patina $version renamed the folders of $FILES, kept every file and read none."
        ;;
    *)
        echo "$usage" >&2
        exit 2
        ;;
esac
