#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds a plugin repository from the raw example plugins (the artifact plugin-examples-raw:
# <name>/manifest.toml and <name>/plugin.wasm): every plugin packed and signed, index.json
# written and signed, everything checked with the public key, all with `patina --plugin-tool`.
# The release job builds the official repository with the release key; repo-build does the
# same with a throwaway key.
#
# Usage: ci/plugin-repo.sh <patina> <raw-dir> <out-dir> <secret key> <public key> <password file>
#   out-dir        created; must not exist yet
#   password file  its first line is the secret key's password (minisign reads it from a pipe)
# The list's time is the commit time of GITHUB_SHA (else HEAD), so a re-run gives the same list.
set -eu

usage='Usage: plugin-repo.sh <patina> <raw-dir> <out-dir> <secret key> <public key> <password file>'
patina=${1:?$usage}
raw=${2:?$usage}
out=${3:?$usage}
key=${4:?$usage}
pub=${5:?$usage}
pass=${6:?$usage}

die() {
    echo "plugin-repo.sh: $*" >&2
    exit 1
}

chmod +x "$patina"
[ ! -e "$out" ] || die "$out exists already"
mkdir -p "$out/files"
count=0
for dir in "$raw"/*/; do
    if [ ! -f "$dir/manifest.toml" ] || [ ! -f "$dir/plugin.wasm" ]; then
        die "$dir: manifest.toml or plugin.wasm missing"
    fi
    name=$(basename "$dir")
    version=$(sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p' "$dir/manifest.toml" | head -n 1)
    [ -n "$version" ] || die "$name has no plain version"
    "$patina" --plugin-tool pack "$dir" "$dir/plugin.wasm" \
        "$out/files/$name-$version.patina-plugin" \
        --key "$key" --pub "$pub" --password-file "$pass"
    count=$((count + 1))
done
[ "$count" -gt 0 ] || die "no plugins in $raw"
generated=$(git log -1 --format=%ct "${GITHUB_SHA:-HEAD}")
"$patina" --plugin-tool index "$out" --key "$key" --pub "$pub" --password-file "$pass" \
    --name "Patina examples" --generated "$generated"
# The public key must confirm every file (for the release: the key built into Patina).
"$patina" --plugin-tool verify "$out" --pub "$pub"
find "$out" -type f | sort
