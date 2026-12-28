# SPDX-License-Identifier: GPL-3.0-or-later
"""The workflow files agree: the pinned versions they share are the same, the required
checks of the rulesets keep their names as top-level jobs of workflows that run on pull
requests, and the path filters of the pushes to work branches skip nothing the checks
need. python3 -I -m unittest discover -s ci (standard library only)."""

import glob
import os
import re
import unittest

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
WORKFLOWS = os.path.join(ROOT, ".github", "workflows")
SHARED = ["RUST_TOOLCHAIN", "RUSTUP_VERSION", "RUSTUP_INIT_SHA256"]
# The required status checks of the ruleset for release/* (gh api repos/<repo>/rulesets).
REQUIRED = {
    "checks.yml": ["Formatting and clippy", "Tests", "Tests (German, bash as /bin/sh)"],
    "ci.yml": ["Packages"],
}


def read(name):
    with open(os.path.join(WORKFLOWS, name), encoding="utf-8") as file:
        return file.read()


def pins(text):
    return dict(re.findall(r"^  ([A-Z0-9_]+): '?([^'\n]+)'?$", text, re.M))


def glob_regex(pattern):
    """A filter pattern of GitHub Actions: ** matches across folders, * and ? within one."""
    out = ""
    i = 0
    while i < len(pattern):
        if pattern.startswith("**", i):
            out += ".*"
            i += 2
        elif pattern[i] == "*":
            out += "[^/]*"
            i += 1
        elif pattern[i] == "?":
            out += "[^/]"
            i += 1
        else:
            out += re.escape(pattern[i])
            i += 1
    return re.compile(out)


def push_filter(text):
    """The paths or paths-ignore filter of the push trigger: (kind, patterns) or None."""
    block = re.search(r"(?m)^  push:\n((?:    .*\n|\n)+)", text)
    if not block:
        return None
    lines = block.group(1)
    match = re.search(r"(?m)^    (paths|paths-ignore): \[(.*)\]$", lines)
    if match:
        return match.group(1), [p.strip().strip("'\"") for p in match.group(2).split(",")]
    match = re.search(r"(?m)^    (paths|paths-ignore):\n((?:      (?:- .*|#.*)\n)+)", lines)
    if match:
        found = re.findall(r"(?m)^      - '?([^'\n]+)'?$", match.group(2))
        return match.group(1), found
    return None


def push_runs(text, path):
    """Whether a push that changes only `path` starts the workflow (its path filter)."""
    kind, patterns = push_filter(text) or ("paths-ignore", [])
    if kind == "paths-ignore":
        return not any(glob_regex(p).fullmatch(path) for p in patterns)
    runs = False
    for pattern in patterns:
        negated = pattern.startswith("!")
        if glob_regex(pattern.lstrip("!")).fullmatch(path):
            runs = not negated
    return runs


def built_in_files():
    """The files of the repository compiled into the binaries (include_str!, include_bytes!)."""
    found = set()
    for crate in ("src", "relay", "link"):
        for path in glob.glob(os.path.join(ROOT, crate, "**", "*.rs"), recursive=True):
            with open(path, encoding="utf-8") as file:
                for rel in re.findall(r'include_(?:str|bytes)!\(\s*"([^"]+)"', file.read()):
                    full = os.path.normpath(os.path.join(os.path.dirname(path), rel))
                    found.add(os.path.relpath(full, ROOT))
    return found


def book_includes():
    """The files the two books include ({{#include}}), also from outside docs/."""
    found = set()
    for path in glob.glob(os.path.join(ROOT, "docs", "**", "*.md"), recursive=True):
        with open(path, encoding="utf-8") as file:
            for rel in re.findall(r"\{\{#(?:rustdoc_)?include ([^}:\s]+)", file.read()):
                full = os.path.normpath(os.path.join(os.path.dirname(path), rel))
                found.add(os.path.relpath(full, ROOT))
    return found


class Workflows(unittest.TestCase):
    def test_shared_pins_agree(self):
        seen = {}
        for name in sorted(os.listdir(WORKFLOWS)):
            for key, value in pins(read(name)).items():
                if key in SHARED:
                    seen.setdefault(key, {})[name] = value
        for key in SHARED:
            self.assertIn("ci.yml", seen.get(key, {}), key)
            self.assertEqual(len(set(seen[key].values())), 1, f"{key}: {seen[key]}")

    def test_required_checks_keep_their_names(self):
        for name, checks in REQUIRED.items():
            text = read(name)
            self.assertRegex(text, r"(?m)^  pull_request:", name)
            top = re.findall(r"(?m)^  [a-z0-9-]+:\n    name: (.+)$", text)
            for check in checks:
                self.assertIn(check, top, f"{name}: no top-level job named {check!r}")

    def test_a_push_runs_the_checks_for_every_file_built_into_the_binary(self):
        # CHANGELOG.md and some pages of docs/ are compiled in and checked by the tests: a
        # push that changes only one of them must still run them.
        checks = read("checks.yml")
        files = built_in_files()
        self.assertIn("CHANGELOG.md", files)
        for path in sorted(files):
            self.assertTrue(push_runs(checks, path), f"checks.yml skips a push of {path}")
        # Read by a test (src/formats_fixtures.rs).
        self.assertTrue(push_runs(checks, "testdata/formats/README.md"))
        # The documentation alone is left to docs.yml.
        self.assertFalse(push_runs(checks, "README.md"))
        self.assertFalse(push_runs(checks, "docs/install.md"))

    def test_a_push_builds_the_books_for_every_file_they_include(self):
        docs = read("docs.yml")
        files = book_includes()
        self.assertIn("examples/plugins/alarm-feed/src/lib.rs", files)
        for path in sorted(files | {"docs/install.md", "README.md"}):
            self.assertTrue(push_runs(docs, path), f"docs.yml skips a push of {path}")
        self.assertFalse(push_runs(docs, "src/main.rs"))

    def test_the_filter_patterns(self):
        self.assertTrue(glob_regex("**.md").fullmatch("docs/a/b.md"))
        self.assertTrue(glob_regex("*.md").fullmatch("README.md"))
        self.assertFalse(glob_regex("*.md").fullmatch("docs/a.md"))
        self.assertTrue(glob_regex("docs/**").fullmatch("docs/plugins/x.toml"))


if __name__ == "__main__":
    unittest.main()
