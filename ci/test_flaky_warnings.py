# SPDX-License-Identifier: GPL-3.0-or-later
"""ci/flaky-warnings.sh: a test that passed only on nextest's second try becomes a warning.
python3 -I -m unittest discover -s ci (standard library only, no network)."""

import os
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "flaky-warnings.sh")

LOG = """\
        PASS [   0.010s] (1/3) patina::bin/patina a::passes
   DELAY 2/2 by   2.000s (───) patina::bin/patina config::tests::slow
  TRY 2 PASS [   0.300s] (2/3) patina::bin/patina config::tests::slow
────────────
     Summary [  12.006s] 3 tests run: 3 passed (1 flaky), 0 skipped
   \x1b[33mFLAKY\x1b[0m 2/2 [   0.300s] (2/3) patina::bin/patina config::tests::slow
"""


def run(log_text, summary=True):
    with tempfile.TemporaryDirectory() as tmp:
        log = os.path.join(tmp, "nextest.log")
        if log_text is not None:
            with open(log, "w", encoding="utf-8") as f:
                f.write(log_text)
        env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin")}
        summary_path = os.path.join(tmp, "summary.md")
        if summary:
            env["GITHUB_STEP_SUMMARY"] = summary_path
        out = subprocess.run(
            ["bash", SCRIPT, log], env=env, capture_output=True, text=True, check=True
        ).stdout
        text = ""
        if os.path.exists(summary_path):
            with open(summary_path, encoding="utf-8") as f:
                text = f.read()
        return out, text


class FlakyWarnings(unittest.TestCase):
    def test_a_test_passed_on_the_second_try_is_a_warning_and_a_summary_line(self):
        out, summary = run(LOG)
        self.assertEqual(
            out,
            "::warning title=Flaky test::patina::bin/patina config::tests::slow"
            " passed only on the second try\n",
        )
        self.assertIn("- `patina::bin/patina config::tests::slow`", summary)
        self.assertNotIn("a::passes", summary)

    def test_a_run_without_flaky_tests_or_without_a_log_says_nothing(self):
        self.assertEqual(run(LOG.replace("FLAKY", "PASS")), ("", ""))
        self.assertEqual(run(None), ("", ""))


if __name__ == "__main__":
    unittest.main()
