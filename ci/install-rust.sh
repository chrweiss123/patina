#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Installs the pinned Rust toolchain with a pinned rustup-init whose checksum is verified.
# Reads RUSTUP_VERSION, RUSTUP_INIT_SHA256 and RUST_TOOLCHAIN from the environment; the
# caller puts the cargo bin folder ($CARGO_HOME/bin, by default ~/.cargo/bin) on the PATH.
#
# Usage: ci/install-rust.sh
set -euo pipefail

dir=$(mktemp -d)
# rustup acts as the installer only under this file name.
init="$dir/rustup-init"
curl --proto '=https' --tlsv1.2 -fsSL -o "$init" \
  "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu/rustup-init"
echo "$RUSTUP_INIT_SHA256  $init" | sha256sum -c -
chmod +x "$init"
"$init" -y --no-modify-path --profile minimal --default-toolchain "$RUST_TOOLCHAIN"
rm -r "$dir"
