#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Installs a pinned CI tool from its release archive: downloads it, checks its SHA-256,
# unpacks one member into $RUNNER_TEMP/tools and puts that folder on the PATH of the
# following steps.
#
# Usage: ci/fetch-tool.sh <url> <sha256> <member in the archive> [<leading folders to strip>]
set -euo pipefail

url="$1"
sha256="$2"
member="$3"
strip="${4:-0}"

tools="$RUNNER_TEMP/tools"
archive="$RUNNER_TEMP/tool-archive.tar.gz"
# A failed download is tried again (a network hiccup must not fail the job); the checksum decides.
curl --retry 5 --retry-all-errors --retry-delay 5 --connect-timeout 30 -fsSL -o "$archive" "$url"
echo "$sha256  $archive" | sha256sum -c -
mkdir -p "$tools"
tar -xzf "$archive" -C "$tools" --strip-components="$strip" "$member"
rm "$archive"
echo "$tools" >> "$GITHUB_PATH"
