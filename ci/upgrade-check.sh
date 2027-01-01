#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# The user's side of the CI job "Upgrade from <old>" (run as root in a container, from the
# checkout). The files of an earlier 3.x release, written by that release, are in
# testdata/upgrade/<major>.<minor>.x/ (see its README); <old> names the release.
#   before <old version>  puts the files into a new home folder, checks that the installed
#                         Patina is <old> and reads them (patina --check-config, no notice)
#   after <new version>   checks that the installed Patina is <new>, that it reads the same
#                         files (no notice), that two runs of patina --first-start (the start of
#                         a 3.x Patina that finds its folders) change and rename nothing, and
#                         that every file is unchanged byte for byte and keeps its mode
# The vault and its backup: the tests of the source open the same files with the password
# (secrets::vault2::upgrade_tests); a package carries no command that opens a vault.
# The package manager steps are in .github/workflows/ci.yml.
set -eu

usage='Usage: upgrade-check.sh <before|after> <version>'
step=${1:?$usage}
version=${2:?$usage}
old=${OLD:?OLD names the release installed first}
files="testdata/upgrade/${old%.*}.x"
home="$PWD/upgrade-home"
export HOME="$home"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME

# The checksums, modes and names of everything below the three folders of Patina.
snapshot() {
    (
        cd "$home"
        find .config/patina .local/share/patina .local/state/patina -exec stat -c '%a %n' {} + | sort
        find .config/patina .local/share/patina .local/state/patina -type f -exec sha256sum {} + | sort
    )
}

# patina --check-config must say that it found nothing to report.
check_config() {
    if ! out=$(patina --check-config 2>&1); then
        echo "$out"
        echo "::error::patina --check-config reported a problem with the files of $old"
        exit 1
    fi
}

case "$step" in
    before)
        rm -rf "$home" upgrade-snapshot
        mkdir -p "$home/.config" "$home/.local/share" "$home/.local/state"
        cp -r "$files/config" "$home/.config/patina"
        cp -r "$files/data" "$home/.local/share/patina"
        cp -r "$files/state" "$home/.local/state/patina"
        chmod -R go-rwx,u+rw "$home"
        test "$(patina --version)" = "patina $version"
        check_config
        snapshot > upgrade-snapshot
        test "$(wc -l < upgrade-snapshot)" -gt 20
        ;;
    after)
        test "$(patina --version)" = "patina $version"
        test "$version" != "$old"
        for round in 1 2; do
            check_config
            patina --first-start
            check_config
            snapshot > upgrade-snapshot-after
            # No diff: the minimal images of fedora, almalinux and arch do not have it.
            if [ "$(cat upgrade-snapshot)" != "$(cat upgrade-snapshot-after)" ]; then
                cat upgrade-snapshot upgrade-snapshot-after
                echo "::error::Patina $version changed the files of $old (round $round)"
                exit 1
            fi
        done
        # Nothing was renamed or added beside the folders.
        test -z "$(find "$home/.config" "$home/.local/share" "$home/.local/state" -maxdepth 1 -name 'patina.*')"
        echo "Patina $version read the files of $old, changed none and started the same way twice."
        ;;
    *)
        echo "$usage" >&2
        exit 2
        ;;
esac
