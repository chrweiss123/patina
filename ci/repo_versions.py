#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""The releases kept in the package repositories (packaging/repo/publish.sh).

stdin: release tags, one per line (gh release list). Arguments: the current tag and N.
Prints the current tag and the N - 1 highest plain releases below it, one per line, current
first. Only plain versions count (v1.2.3, no -alpha/-beta/-rc, no drafts); they are compared as
numbers, so v0.10.0 is higher than v0.9.0. The current tag counts even when the listing does not
show it yet.

Exit codes: 0 printed; 2 bad arguments (the current tag is not a plain version, N < 1);
3 printed as well, but a plain release higher than the current tag exists (publishing it
would take the repositories back to an older version).
Python standard library only.
"""

import re
import sys

PLAIN = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")


def version(tag):
    """The numbers of a plain version tag, None for anything else."""
    match = PLAIN.match(tag.strip())
    return tuple(int(part) for part in match.groups()) if match else None


def kept(tags, current, count):
    """(the kept tags, current first; whether a higher release than the current exists)."""
    now = version(current)
    if now is None or count < 1:
        raise ValueError(f"not a plain version or no count: {current!r} {count}")
    plain = {}
    for tag in tags:
        numbers = version(tag)
        if numbers is not None:
            plain[numbers] = tag.strip()
    newer = any(numbers > now for numbers in plain)
    older = sorted((numbers for numbers in plain if numbers < now), reverse=True)
    return [current.strip()] + [plain[numbers] for numbers in older[: count - 1]], newer


def main(argv, stdin, stdout, stderr):
    if len(argv) != 3 or not argv[2].isdigit():
        print("Usage: repo_versions.py <current-tag> <count> < tags", file=stderr)
        return 2
    try:
        tags, newer = kept(stdin.read().splitlines(), argv[1], int(argv[2]))
    except ValueError as err:
        print(f"repo_versions.py: {err}", file=stderr)
        return 2
    for tag in tags:
        print(tag, file=stdout)
    return 3 if newer else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv, sys.stdin, sys.stdout, sys.stderr))
