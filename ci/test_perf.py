# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of ci/perf.py's rules: python3 -I -m unittest discover -s ci (standard library only)."""

import contextlib
import io
import sys
import unittest
from unittest import mock

import perf


class Best(unittest.TestCase):
    def test_the_best_round_counts_not_a_slow_burst(self):
        # CI run 51371300913, flood_wall_s: the runner was slow in two of three rounds.
        branch = [{"flood_wall_s": v} for v in (1.149, 0.657, 1.188)]
        gate = [{"flood_wall_s": v} for v in (1.929, 0.584, 0.666)]
        level, _ = perf.compare(perf.best(branch, "flood_wall_s"),
                                perf.best(gate, "flood_wall_s"), "flood_wall_s")
        self.assertNotEqual(level, "fail")
        self.assertEqual(perf.best(branch, "flood_wall_s"), 0.657)
        self.assertIsNone(perf.best([{"flood_wall_s": None}], "flood_wall_s"))


class Compare(unittest.TestCase):
    def test_a_zero_baseline_still_fails_past_the_floor(self):
        self.assertEqual(perf.compare(0.40, 0.0, "idle_cpu_s20")[0], "fail")
        self.assertIn("from 0", perf.compare(0.40, 0.0, "idle_cpu_s20")[1])
        # Below the absolute floor it is noise.
        self.assertEqual(perf.compare(0.05, 0.0, "idle_cpu_s20")[0], "ok")
        self.assertEqual(perf.compare(0.0, 0.0, "idle_cpu_s20")[0], "ok")

    def test_percent_thresholds(self):
        self.assertEqual(perf.compare(1.0, 1.0, "idle_cpu_s20")[0], "ok")
        self.assertEqual(perf.compare(1.3, 1.0, "idle_cpu_s20")[0], "warn")
        self.assertEqual(perf.compare(1.6, 1.0, "idle_cpu_s20")[0], "fail")
        self.assertEqual(perf.compare(None, 1.0, "idle_cpu_s20")[0], "ok")


class Errors(unittest.TestCase):
    def run_main(self, failing):
        """main() with every run of `failing` erroring; (exit code, output)."""

        def run_once(_sway, path, _meter_ms):
            if path == failing:
                return {"error": "no window"}
            return {metric: 1.0 for metric in perf.COLUMNS}

        argv = ["perf.py", "--binary", "branch=b", "--binary", "gate=g",
                "--binary", "old=o", "--gate", "gate", "--warn-only", "old", "--rounds", "1"]
        out = io.StringIO()
        with mock.patch.object(sys, "argv", argv), \
                mock.patch.object(perf, "Sway"), \
                mock.patch.object(perf, "run_once", run_once), \
                mock.patch.object(perf.os, "access", return_value=True), \
                contextlib.redirect_stdout(out):
            code = perf.main()
        return code, out.getvalue()

    def test_an_error_of_a_warn_only_baseline_only_warns(self):
        code, out = self.run_main("o")
        self.assertEqual(code, 0, out)
        self.assertIn("::warning title=Performance::old round 1: no window", out)

    def test_an_error_of_the_branch_or_the_gate_fails(self):
        for path, label in (("b", "branch"), ("g", "gate")):
            code, out = self.run_main(path)
            self.assertEqual(code, 1, out)
            self.assertIn(f"::error title=Performance::{label} round 1: no window", out)


if __name__ == "__main__":
    unittest.main()
