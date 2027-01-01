#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Builds the plugin into a component:  ./build.sh plugin.wasm
# Needs `npm ci --ignore-scripts` in this folder first (jco, pinned in package-lock.json). The
# WIT package is wit/v7.0/patina-plugin.wit of the repository (the frozen API 7.0: this plugin
# says `api = 7`, so it also shows that a 7.0 component still loads) plus wit/world.wit (the world of this
# plugin, with only the imports it uses). The WASI features are switched off: Patina offers no
# WASI, a component that imports it is refused.
set -eu
[ $# -eq 1 ] || { echo "usage: $0 <out.wasm>" >&2; exit 2; }
cd "$(dirname "$0")"
out=$1
case $out in /*) ;; *) out=$PWD/$out ;; esac
wit=$(mktemp -d)
trap 'rm -rf "$wit"' EXIT
cp ../../../wit/v7.0/patina-plugin.wit wit/world.wit "$wit/"
./node_modules/.bin/jco componentize index.js \
    --wit "$wit" --world-name status-counter \
    --disable all --out "$out"
