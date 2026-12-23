#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Markdown summary of a cargo-llvm-cov JSON report (`--json --summary-only`) for the CI job
# summary: the totals, then every file listed in the floors file with its line and function
# coverage. A file below its floor gets a GitHub warning annotation. Coverage never fails the
# job: this script always exits 0.
#
# Usage: ci/coverage-summary.sh cov.json .github/coverage-floors.txt >> "$GITHUB_STEP_SUMMARY"
# Floors file: one "<path relative to the repository> <minimum line %>" per line; "#" starts
# a comment.
set -u

report="${1:-}"
floors="${2:-}"

echo '### Coverage'
echo
if [ -z "$report" ] || [ ! -s "$report" ]; then
    echo "No coverage report (\`${report}\`) was written."
    exit 0
fi
if ! command -v jq > /dev/null; then
    echo 'jq is missing: no summary.'
    exit 0
fi

# Paths in the report are absolute; the table and the floors use repository paths.
root="$(pwd)/"
files="$(jq -r --arg root "$root" '
    .data[0].files[]
    | [(.filename | ltrimstr($root)),
       (.summary.lines.percent * 10 | round / 10),
       (.summary.lines.covered), (.summary.lines.count),
       (.summary.functions.percent * 10 | round / 10)]
    | @tsv' "$report" 2> /dev/null)" || files=''
totals="$(jq -r '
    .data[0].totals
    | "| lines | \(.lines.percent * 10 | round / 10) % (\(.lines.covered) of \(.lines.count)) |",
      "| functions | \(.functions.percent * 10 | round / 10) % (\(.functions.covered) of \(.functions.count)) |",
      "| regions | \(.regions.percent * 10 | round / 10) % (\(.regions.covered) of \(.regions.count)) |"
    ' "$report" 2> /dev/null)" || totals=''

if [ -z "$totals" ]; then
    echo "The report \`${report}\` could not be read."
    exit 0
fi
echo '| total | covered |'
echo '|---|---|'
echo "$totals"
echo

if [ -z "$floors" ] || [ ! -f "$floors" ]; then
    echo "No floors file (\`${floors}\`)."
    exit 0
fi

echo '| file | lines % | lines | functions % | floor % | |'
echo '|---|---|---|---|---|---|'
below=0
while read -r path floor _; do
    case "$path" in '' | '#'*) continue ;; esac
    line="$(printf '%s\n' "$files" | awk -F '\t' -v p="$path" '$1 == p { print; exit }')"
    if [ -z "$line" ]; then
        echo "| \`$path\` | – | – | – | $floor | not in the report |"
        echo "::warning file=$path::not in the coverage report (floor $floor %)" >&2
        continue
    fi
    IFS=$'\t' read -r _ lines covered count functions <<< "$line"
    mark=''
    if awk -v x="$lines" -v min="$floor" 'BEGIN { exit !(x < min) }'; then
        mark='below the floor'
        below=$((below + 1))
        # Annotations go to the log (stderr), where GitHub reads them.
        echo "::warning file=$path::line coverage $lines % is below the floor $floor %" >&2
    fi
    echo "| \`$path\` | $lines | $covered / $count | $functions | $floor | $mark |"
done < "$floors"
echo
echo "Files below their floor: $below."
exit 0
