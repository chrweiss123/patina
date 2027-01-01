#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# The fast checks of CI (.github/workflows/checks.yml, and docs.yml when the documentation
# changed) on this machine. Run it before every push; push only when it ends with "all green".
#
#   scripts/ci-local.sh          the fast checks
#   scripts/ci-local.sh --full   also the documentation (always), cargo-deny, cargo-audit and
#                                the example plugins (fmt, clippy, tests)
#   VM=~/projects/patina-wt/vmcargo.sh scripts/ci-local.sh
#                                clippy and the tests on the build VM (vmcargo.sh)
#
# The tests run with a temporary HOME (mktemp -d, removed at the end). Toolchain: the one CI
# pins (RUST_TOOLCHAIN in checks.yml). The tests run with cargo-nextest (.config/nextest.toml;
# with VM, vmcargo.sh must provide it). Needs python3, and mdbook when docs changed. Left to
# CI: the end-to-end tests with the real example plugins, the keyring tests on a private bus
# and the Arch Linux machine of "Tests (German, bash as /bin/sh)".
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
full=false
case "${1:-}" in
  '') ;;
  --full) full=true ;;
  *) echo "usage: $0 [--full]" >&2; exit 2 ;;
esac

toolchain=$(sed -n "s/^  RUST_TOOLCHAIN: '\(.*\)'$/\1/p" .github/workflows/checks.yml)
cargo_bin=$(command -v cargo)
cargo() { nice -n 10 "$cargo_bin" "+$toolchain" "$@"; }
step() { printf '\n== %s\n' "$*"; }
# Fuzz targets on stable over their seeds (fuzz/tests/seeds.rs); --config also reaches the VM.
fuzz_seeds=(--config 'build.rustflags=["--cfg","fuzzing"]' test --manifest-path fuzz/Cargo.toml)

tmp=()
cleanup() { if [ "${#tmp[@]}" -gt 0 ]; then rm -rf "${tmp[@]}"; fi; }
trap cleanup EXIT
# A new folder in $newtmp_dir, removed at the end. Not in a command substitution: the list
# would grow in that subshell only, and the folder would stay behind.
newtmp() { newtmp_dir=$(mktemp -d); tmp+=("$newtmp_dir"); }

# The tests with a fresh HOME (the XDG folders fall back into it); cargo and rustup stay.
run_tests() {
  newtmp
  env -u XDG_CONFIG_HOME -u XDG_DATA_HOME -u XDG_STATE_HOME -u XDG_CACHE_HOME \
    HOME="$newtmp_dir" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
    RUSTFLAGS='-D warnings' "$@"
}

step "1 · Formatting"
cargo fmt --all --check
cargo fmt --manifest-path fuzz/Cargo.toml --all --check

step "1 · CI scripts"
python3 -I -B -m unittest discover -s ci
if command -v tic >/dev/null; then tic -x -c packaging/terminfo/patina.terminfo; fi
# The shell scripts as the job "Package repositories" checks them (shellcheck, when installed).
if command -v shellcheck >/dev/null; then
  shellcheck packaging/repo/*.sh ci/*.sh packaging/pkg-version.sh
  git ls-files -z '*.sh' | xargs -0 shellcheck -S error
else
  echo "ci-local: shellcheck is not installed; CI runs it on the shell scripts" >&2
fi

if [ -n "${VM:-}" ]; then
  step "1 · Clippy (VM)"
  "$VM" "$root" clippy --locked --workspace --all-targets -- -D warnings
  step "2 · Tests (VM)"
  "$VM" "$root" nextest run --locked
  step "2 · Tests, German (VM)"
  VM_LANG=de "$VM" "$root" nextest run --locked
  step "2 · Fuzz targets over their seeds (VM)"
  "$VM" "$root" "${fuzz_seeds[@]}"
else
  step "1 · Clippy"
  cargo clippy --locked --all-targets -- -D warnings
  step "2 · Tests"
  cargo nextest --version >/dev/null ||
    { echo "cargo-nextest is missing: https://nexte.st (the version CI pins: NEXTEST_VERSION in checks.yml)" >&2; exit 1; }
  run_tests nice -n 10 "$cargo_bin" "+$toolchain" nextest run --locked
  step "2 · Tests, German"
  LANG=de_DE.UTF-8 LC_ALL=de_DE.UTF-8 LANGUAGE=de run_tests nice -n 10 "$cargo_bin" "+$toolchain" nextest run --locked
  step "2 · Fuzz targets over their seeds"
  cargo "${fuzz_seeds[@]}"
fi

# Documentation: what changed since the last push (or since main) and is not committed yet.
base=$(git merge-base HEAD '@{upstream}' 2>/dev/null || git merge-base HEAD origin/main)
changed=$( { git diff --name-only "$base"; git ls-files --others --exclude-standard; } |
  grep -E '^(docs/|examples/plugins/|ci/check_[^/]*\.py$|\.github/workflows/docs\.yml$)|\.md$' || true)
if $full || [ -n "$changed" ]; then
  step "2 · Documentation"
  python3 -I -B ci/check_md_links.py README.md SECURITY.md RELEASING.md ROADMAP.md \
    examples/plugins/README.md fuzz/README.md docs/*.md
  python3 -I -B ci/check_book.py docs
  newtmp
  site=$newtmp_dir
  # The same steps as docs.yml: both books into one site, the rustdoc of the plugin SDK under
  # plugins/api, then every link of the site.
  mdbook build docs --dest-dir "$site/docs" 2>&1 | tee "$site/log"
  if grep -q ' WARN ' "$site/log"; then echo "mdBook warned about the handbook (above)" >&2; exit 1; fi
  rm -rf "$site/docs/plugins" "$site/docs/book.toml"
  mdbook build docs/plugins --dest-dir "$site/docs/plugins" 2>&1 | tee "$site/log"
  if grep -q ' WARN ' "$site/log"; then echo "mdBook warned about the plugin book (above)" >&2; exit 1; fi
  if grep -rl '{{#include' "$site/docs"; then echo "an {{#include}} was not resolved" >&2; exit 1; fi
  (cd examples/plugins &&
    CARGO_TARGET_DIR="$site/sdk-target" RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps -p patina-plugin-sdk)
  cp -R "$site/sdk-target/doc" "$site/docs/plugins/api"
  printf '%s\n' '<!DOCTYPE html>' '<meta charset="utf-8">' \
    '<meta http-equiv="refresh" content="0; url=patina_plugin_sdk/index.html">' \
    > "$site/docs/plugins/api/index.html"
  python3 -I -B ci/check_links.py "$site/docs" --site-url /patina/docs/ \
    --no-fragments 'plugins/api/*' --no-fragments print.html \
    --no-fragments plugins/print.html --may-miss 'plugins/api/trait.impl/*'
fi

if $full; then
  step "1 · Dependencies"
  command cargo deny --locked check
  (cd examples/plugins && command cargo deny --locked check)
  command cargo audit
  step "3 · Example plugins"
  (cd examples/plugins && cargo fmt --all --check &&
    cargo clippy --locked --all-targets -- -D warnings && cargo test --locked)
fi

printf '\nci-local: all green\n'
