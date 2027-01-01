#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Proves that a Patina 3.1.0 opens the vault and the backup this build writes with "Unlock with
# the vault" switched on (the keys of KeePass files are in a file beside the vault, never in the
# vault). Builds the tag v3.1.0 in a scratch checkout, so it takes a while and some disk (keep
# CARGO_TARGET_DIR_OLD; about 10 GB). Everything runs with a temporary HOME and no network.
#
#   scripts/compat-3.1.sh            # scratch checkout of v3.1.0 under a temporary folder
#   OLD=/path/to/checkout scripts/compat-3.1.sh   # a checkout of v3.1.0 you made yourself
set -euo pipefail

# The toolchain stays where it is while HOME is a temporary folder.
: "${CARGO_HOME:=$HOME/.cargo}" "${RUSTUP_HOME:=$HOME/.rustup}"
export CARGO_HOME RUSTUP_HOME
here=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME="$work/home" XDG_CONFIG_HOME="$work/home/cfg" XDG_DATA_HOME="$work/home/data" \
    XDG_CACHE_HOME="$work/home/cache" XDG_STATE_HOME="$work/home/state" TMPDIR="$work/tmp"
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME" "$TMPDIR"

files="$work/files"
mkdir "$files"
echo "== this build writes a vault and a backup with the feature on"
(cd "$here" && PATINA_COMPAT_DIR="$files" cargo test --bin patina write_the_compat_files -- --ignored)

old="${OLD:-}"
if [ -z "$old" ]; then
    old="$work/old"
    git -C "$here" worktree add --detach "$old" v3.1.0
    trap 'git -C "$here" worktree remove --force "$old" 2>/dev/null; rm -rf "$work"' EXIT
fi
[ "$(git -C "$old" describe --tags --exact-match 2>/dev/null)" = v3.1.0 ] || {
    echo "$old is not a checkout of v3.1.0" >&2
    exit 1
}
mod="$old/src/modules/secrets/vault2/mod.rs"
cp "$here/scripts/compat-3.1/open.rs" "$old/src/modules/secrets/vault2/compat_open.rs"
grep -q 'mod compat_open;' "$mod" || sed -i 's/^mod store;$/mod store;\n#[cfg(test)]\nmod compat_open;/' "$mod"
echo "== Patina 3.1.0 opens them"
(cd "$old" && CARGO_TARGET_DIR="${CARGO_TARGET_DIR_OLD:-$old/target}" PATINA_COMPAT_DIR="$files" \
    cargo test --bin patina compat_open -- --ignored --nocapture)
(cd "$old" && git checkout -- src/modules/secrets/vault2/mod.rs && rm -f src/modules/secrets/vault2/compat_open.rs)
