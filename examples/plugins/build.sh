#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Builds a plugin of API 7 into a component:  ./build.sh hello hello.wasm
# (cargo build for wasm32-unknown-unknown, then `componentize` wraps the module).
set -eu
[ $# -eq 2 ] || { echo "usage: $0 <plugin crate> <out.wasm>" >&2; exit 2; }
cd "$(dirname "$0")"
cargo build --release --locked --target wasm32-unknown-unknown -p "$1"
cargo run --release --locked -p componentize -- \
    "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/$(echo "$1" | tr - _).wasm" "$2"
