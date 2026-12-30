#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds a plugin repository (API 7) from the raw example plugins (the artifact
# plugin-examples-raw: one folder per plugin with plugin.toml, l10n/ and plugin.wasm or main.lua):
# every plugin packed and signed, index.json written and signed, everything checked against the
# fingerprint of the public key, all with `patina --plugin-tool`. The release job builds the
# official repository with the release key; the job "Package repositories (build)" does the same
# with a throwaway key.
#
# Usage: ci/plugin-repo.sh <patina> <raw-dir> <out-dir> <secret key> <public key>
#   out-dir     created; must not exist yet
#   keys        the files of `patina --plugin-tool keygen <prefix>` (<prefix>.key, <prefix>.pub): a
#               hybrid Ed25519 + ML-DSA-87 key without a password
# The list's time is the commit time of GITHUB_SHA (else HEAD), so a re-run lists the same time.
set -eu

usage='Usage: plugin-repo.sh <patina> <raw-dir> <out-dir> <secret key> <public key>'
patina=${1:?$usage}
raw=${2:?$usage}
out=${3:?$usage}
key=${4:?$usage}
pub=${5:?$usage}

die() {
    echo "plugin-repo.sh: $*" >&2
    exit 1
}

chmod +x "$patina"
[ ! -e "$out" ] || die "$out exists already"
mkdir -p "$out/files"
count=0
for dir in "$raw"/*/; do
    [ -f "${dir}plugin.toml" ] || die "$dir: plugin.toml missing"
    if [ ! -f "${dir}plugin.wasm" ] && [ ! -f "${dir}main.lua" ]; then
        die "$dir: plugin.wasm or main.lua missing"
    fi
    name=$(basename "$dir")
    version=$(sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p' "${dir}plugin.toml" | head -n 1)
    [ -n "$version" ] || die "$name has no plain version"
    "$patina" --plugin-tool pack "$dir" "$out/files/$name-$version.patina-plugin" --key "$key"
    count=$((count + 1))
done
[ "$count" -gt 0 ] || die "no plugins in $raw"
generated=$(git log -1 --format=%ct "${GITHUB_SHA:-HEAD}")
"$patina" --plugin-tool index "$out" --key "$key" --name "Patina examples" --generated "$generated"
# The public key must confirm every file (for the release: the key whose fingerprint Patina
# pins for the official repository).
fingerprint=$("$patina" --plugin-tool fingerprint "$pub")
"$patina" --plugin-tool verify "$out" --fingerprint "$fingerprint"
find "$out" -type f | sort
