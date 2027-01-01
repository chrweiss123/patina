#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Turns every test that nextest ran twice and that passed the second time (a line
# "FLAKY 2/2 [time] (n/m) binary test" of its summary; .config/nextest.toml, profile ci) into a
# warning of the run and a line of the job summary: such a test does not fail the run, but it
# must not go unseen. A missing log (the build failed) is no warning.
set -euo pipefail
log=${1:?usage: flaky-warnings.sh nextest.log}
[ -f "$log" ] || exit 0
flaky=$(sed -E 's/\x1b\[[0-9;]*m//g' "$log" | grep -E '^ *FLAKY [0-9]+/[0-9]+ ' | sed -E 's/^ *FLAKY [0-9]+\/[0-9]+ +\[[^]]*\] +(\([^)]*\) +)?//' | sort -u || true)
[ -n "$flaky" ] || exit 0
while IFS= read -r test; do
  echo "::warning title=Flaky test::$test passed only on the second try"
done <<< "$flaky"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### Tests that passed only on the second try"
    echo
    while IFS= read -r test; do printf -- "- \`%s\`\n" "$test"; done <<< "$flaky"
  } >> "$GITHUB_STEP_SUMMARY"
fi
