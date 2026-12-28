# SPDX-License-Identifier: GPL-3.0-or-later
"""The workflow files agree: the pinned versions they share are the same, and the required
checks of the rulesets keep their names as top-level jobs of workflows that run on pull
requests. python3 -I -m unittest discover -s ci (standard library only)."""

import os
import re
import unittest

WORKFLOWS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".github", "workflows")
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


if __name__ == "__main__":
    unittest.main()
