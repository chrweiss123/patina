#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Seconds each fuzz target of a shard may run, so that the shard ends within a budget:
# the targets run <cores> at a time, so a shard of <count> targets takes ceil(count / cores)
# rounds of one target's time. Adding targets shortens the time of each instead of
# overrunning the job (the nightly run once did: 21 targets, 6 rounds of 900 s, 90 minutes).
#
# Usage: ci/fuzz-seconds.sh <count> <cores> <budget seconds> <most seconds per target>
set -euo pipefail

count=$1 cores=$2 budget=$3 cap=$4
rounds=$(((count + cores - 1) / cores))
((rounds > 0)) || rounds=1
per=$((budget / rounds))
((per <= cap)) || per=$cap
# Below 30 s a target does not get past its seeds: better a failing check than a sham one.
((per >= 30)) || { echo "fuzz-seconds: $count targets on $cores cores in ${budget}s leave ${per}s per target" >&2; exit 1; }
echo "$per"
