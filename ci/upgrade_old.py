#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Checks the old release of the CI job "Upgrade from <old>" (matrix `old` in ci.yml).

The package repositories keep the last three plain releases (packaging/repo/publish.sh). Before
the version in Cargo.toml is published they hold the three releases below it, after that the
version itself and the two below it; the job runs before and after (the tag, then every night
until the next version), so `old` must be one of the two releases below the version, known in
CHANGELOG.md, and have the files that release wrote in testdata/upgrade/<major>.<minor>.x/. Otherwise the job would break on the day the release leaves
the repositories; this check (ci/test_upgrade_old.py, run with every push) breaks earlier.
Usage: upgrade_old.py   (from anywhere; reads the files of the checkout, no network)
Python standard library only.
"""

import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import repo_versions  # noqa: E402

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
KEPT = 3


def read(*parts):
    with open(os.path.join(ROOT, *parts), encoding="utf-8") as file:
        return file.read()


def matrix_old(workflow):
    """The values of `old: [...]` in the job `upgrade`."""
    job = re.search(r"(?ms)^  upgrade:\n(.*?)(?=^  \S)", workflow)
    found = re.findall(r"(?m)^\s+old: \[(.*?)\]", job.group(1)) if job else []
    return [v.strip().strip("'\"") for line in found for v in line.split(",") if v.strip()]


def changelog_tags(changelog):
    return ["v" + v for v in re.findall(r"(?m)^## \[(\d+\.\d+\.\d+)\]", changelog)]


def cargo_version(cargo):
    match = re.search(r'(?m)^version = "(\d+\.\d+\.\d+)', cargo)
    return match.group(1) if match else None


def problems(olds, tags, current, fixture_exists):
    """What is wrong with the `old` versions (a list of texts, empty: fine)."""
    if not olds:
        return ["the matrix `old` of the job `upgrade` was not found or is empty"]
    # The releases below the current version that the repositories hold before and after it is
    # published: kept() gives the current one and KEPT - 1 more, what publish.sh keeps with it.
    window, _ = repo_versions.kept(tags, "v" + current, KEPT)
    window = [tag[1:] for tag in window[1:]]
    out = []
    for old in olds:
        if not re.fullmatch(r"\d+\.\d+\.\d+", old):
            out.append(f"old {old!r} is not a plain version")
        elif old not in window:
            out.append(
                f"old {old} is not among the releases below {current} that the repositories "
                f"hold before and after it is published ({', '.join(window)}): change `old` in "
                "ci.yml"
            )
        elif not fixture_exists("testdata/upgrade/" + old.rsplit(".", 1)[0] + ".x"):
            out.append(f"old {old} has no folder testdata/upgrade/{old.rsplit('.', 1)[0]}.x")
    return out


def main():
    current = cargo_version(read("Cargo.toml"))
    found = problems(
        matrix_old(read(".github", "workflows", "ci.yml")),
        changelog_tags(read("CHANGELOG.md")),
        current,
        lambda path: os.path.isdir(os.path.join(ROOT, path)),
    ) if current else ["no version in Cargo.toml"]
    for text in found:
        print(f"upgrade_old.py: {text}", file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
