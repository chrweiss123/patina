#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Packs a plugin into a .patina-plugin file (a plain ustar archive), optionally signed with
# minisign.
#
#   ./pack.sh <plugin-dir> <module.wasm> <out.patina-plugin> [<secret key> <public key>]
#
# <plugin-dir> holds manifest.toml. With a key pair (minisign -G), manifest.toml and plugin.wasm
# are signed and minisign.pub goes into the archive; Patina remembers that key at the first
# install and warns if a later version is signed with another one. The module's signature names
# the manifest's in its trusted comment, so the two only verify together (minisign asks for the
# key's password twice, if it has one).
set -eu

usage() {
    echo "usage: $0 <plugin-dir> <module.wasm> <out.patina-plugin> [<secret key> <public key>]" >&2
    exit 2
}

[ $# -eq 3 ] || [ $# -eq 5 ] || usage
dir=$1
wasm=$2
out=$3
key=${4:-}
pub=${5:-}

[ -f "$dir/manifest.toml" ] || { echo "$0: $dir/manifest.toml not found" >&2; exit 1; }
[ -f "$wasm" ] || { echo "$0: $wasm not found" >&2; exit 1; }
case $out in
    /*) ;;
    *) out=$PWD/$out ;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp "$dir/manifest.toml" "$tmp/manifest.toml"
cp "$wasm" "$tmp/plugin.wasm"
members="manifest.toml plugin.wasm"

if [ -n "$key" ]; then
    [ -f "$key" ] && [ -f "$pub" ] || { echo "$0: key files not found" >&2; exit 1; }
    # One signature per file, same key. The module's trusted comment binds it to this manifest:
    # "patina-plugin manifest <the signature line of manifest.toml.minisig>".
    minisign -S -s "$key" -m "$tmp/manifest.toml" -t "patina-plugin manifest.toml"
    line=$(sed -n 2p "$tmp/manifest.toml.minisig")
    minisign -S -s "$key" -m "$tmp/plugin.wasm" -t "patina-plugin manifest $line"
    cp "$pub" "$tmp/minisign.pub"
    members="$members minisign.pub manifest.toml.minisig plugin.wasm.minisig"
fi

# Patina reads only plain ustar: no pax headers, no folders, fixed owner and time.
# shellcheck disable=SC2086 # the member names are fixed words
(cd "$tmp" && tar --format=ustar --owner=0 --group=0 --numeric-owner --mtime=@0 -cf "$out" $members)
echo "$out"
