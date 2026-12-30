#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Decides whether the release job builds the official plugin repository: it needs the secret
# PLUGIN_REPO_KEY and the public key file in the repository. Without either the repository is
# skipped with a warning (RELEASING.md, "The plugin repository key") and the rest of the release
# goes on; a pre-release publishes nothing anyway. Writes "skipped=true" to GITHUB_OUTPUT when
# skipping, nothing otherwise. Never sees the secret itself, only whether it is set.
#
# Usage: HAS_KEY=true|false ci/plugin-repo-key.sh <public key file>
set -eu

pub=${1:?Usage: plugin-repo-key.sh <public key file>}
if [ "${HAS_KEY:-}" = true ] && [ -f "$pub" ]; then
    echo "The official plugin repository is built."
    exit 0
fi
missing=
[ "${HAS_KEY:-}" = true ] || missing="the secret PLUGIN_REPO_KEY"
if [ ! -f "$pub" ]; then
    missing="${missing:+$missing and }the file $pub"
fi
echo "::warning::The official plugin repository is skipped: $missing is missing (RELEASING.md, \"The plugin repository key\"). The release goes on without it."
if [ -n "${GITHUB_OUTPUT:-}" ]; then
    echo "skipped=true" >> "$GITHUB_OUTPUT"
fi
