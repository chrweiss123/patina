# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of ci/perf.py's rules: python3 -I -m unittest discover -s ci (standard library only)."""

import contextlib
import io
import os
import sys
import tempfile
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


class Targets(unittest.TestCase):
    def test_above_a_target_fails_and_a_missing_value_warns(self):
        bests = {metric: target for metric, target in perf.TARGETS.items()}
        self.assertEqual(perf.check_targets(bests), [])
        bests["cat_wall_s"] = 8.5
        del bests["key_ms_p90"]
        problems = perf.check_targets(bests)
        self.assertIn(("fail", "cat_wall_s 8.5 is above the target 8"), problems)
        self.assertIn(("warn", "key_ms_p90: no value (target 80)"), problems)
        self.assertEqual(len(problems), 2)

    def test_the_table_rows(self):
        rows = perf.target_rows({"start_ms": 20.1, "yes_wall_s": 7.0})
        self.assertIn("| start_ms | 20.1 | ≤ 150 | ok |", rows)
        self.assertIn("| yes_wall_s | 7 | ≤ 6 | fail |", rows)
        self.assertIn("| key_ms_median | – | ≤ 40 | – |", rows)

    def test_every_target_is_a_column(self):
        for metric in perf.TARGETS:
            self.assertIn(metric, perf.COLUMNS)
        for metric in perf.THRESHOLDS:
            self.assertIn(metric, perf.COLUMNS)


class NewThresholds(unittest.TestCase):
    def test_throughput_latency_and_memory_per_pane(self):
        self.assertEqual(perf.compare(5.2, 4.0, "cat_wall_s")[0], "fail")
        self.assertEqual(perf.compare(4.5, 4.0, "cat_wall_s")[0], "warn")
        self.assertEqual(perf.compare(4.2, 4.0, "cat_wall_s")[0], "ok")
        # Under the absolute floor of 0.3 s it is noise, whatever the percentage.
        self.assertEqual(perf.compare(1.25, 1.0, "yes_wall_s")[0], "ok")
        self.assertEqual(perf.compare(31.0, 20.0, "key_ms_median")[0], "fail")
        self.assertEqual(perf.compare(25.0, 20.0, "key_ms_median")[0], "warn")
        # 3 ms worse is under the floor of 5 ms.
        self.assertEqual(perf.compare(13.0, 10.0, "key_ms_median")[0], "ok")
        self.assertEqual(perf.compare(34.0, 32.0, "pane_full_mib")[0], "ok")
        self.assertEqual(perf.compare(42.0, 32.0, "pane_full_mib")[0], "fail")


class Latency(unittest.TestCase):
    def test_median_and_90th_percentile(self):
        self.assertEqual(perf.percentiles([]), (None, None))
        self.assertEqual(perf.percentiles([7.0]), (7.0, 7.0))
        values = [float(v) for v in range(1, 31)]
        median, p90 = perf.percentiles(values)
        self.assertEqual(median, 15.5)
        self.assertEqual(p90, 27.9)

    def test_without_wtype_only_a_note(self):
        with mock.patch.object(perf.shutil, "which", return_value=None):
            self.assertEqual(perf.latency(None, None, None),
                             {"note": "latency: wtype is not installed"})


class Phases(unittest.TestCase):
    def test_the_keys_of_a_phase(self):
        self.assertEqual(perf.phase_keys("flood"),
                         {"wall_s": "flood_wall_s", "cpu_s": "flood_cpu_s",
                          "ui_cpu_s": "flood_ui_cpu_s", "pty_cpu_s": "flood_pty_cpu_s"})
        self.assertEqual(perf.phase_keys("cat")["wall_s"], "cat_wall_s")

    def test_the_shell_ends_every_phase_with_its_title(self):
        shell = perf.PHASES_SH.format(lines=perf.LINES, yes_lines=perf.YES_LINES,
                                      marker=perf.MARKER)
        self.assertIn("seq 1 2000000", shell)
        self.assertIn("yes | head -n 5000000", shell)
        self.assertIn('cat "$PERF_BIG"', shell)
        self.assertIn("\\033]2;PATINA-PERF-DONE-%s\\007", shell)
        self.assertIn("LAT-0-", shell)
        # The last answer gets a frame of its own before the end title.
        lat = shell[shell.index("lat)"):]
        self.assertLess(lat.index("LAT-%d-"), lat.index("sleep 0.5"))
        self.assertLess(lat.index("sleep 0.5"), lat.index("PATINA-PERF-DONE"))


class BigText(unittest.TestCase):
    def test_deterministic_and_sized(self):
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "big.txt")
            size = perf.big_text(path, 4096, seed=1)
            self.assertEqual(size, os.path.getsize(path))
            self.assertGreaterEqual(size, 4096)
            self.assertLess(size, 4096 + 2048)
            # The same bytes every time (the numbers stay comparable across runs).
            self.assertEqual(perf.file_digest(path)[:16], "c31d681a16a79a7f")
            perf.big_text(path, 4096, seed=2)
            self.assertNotEqual(perf.file_digest(path)[:16], "c31d681a16a79a7f")
            perf.big_text(path, 200_000, seed=3)
            with open(path, encoding="utf-8") as f:
                text = f.read()
            self.assertIn("\033[38;2;", text)
            self.assertIn("\033[38;5;", text)
            self.assertTrue(any("\u4e00" <= c <= "\u9fff" for c in text))
            self.assertIn("\t", text)


class RenderCheck(unittest.TestCase):
    def test_the_run_marker_is_read_like_patina_does(self):
        text = "patina-running 1\npid 12\nstarted 34\ndrawn 1\n"
        self.assertEqual(perf.parse_marker(text), {"pid": 12, "started": 34, "drawn": 1})
        self.assertEqual(perf.parse_marker("patina-running 1\nx y\npid 1\nstarted 2\ndrawn 0\n"),
                         {"pid": 1, "started": 2, "drawn": 0})
        for bad in ("", "patina-running 2\npid 1\nstarted 2\ndrawn 0\n",
                    "patina-running 1\npid 1\nstarted 2\n",
                    "patina-running 1\npid 1\nstarted 2\ndrawn 2\n"):
            self.assertIsNone(perf.parse_marker(bad), bad)

    def test_every_case_names_the_log_line_it_expects(self):
        logs = [case["log"] for case in perf.RENDER_CASES]
        self.assertIn("renderer: software (tiny-skia): no usable graphics adapter", logs)
        self.assertIn("renderer: software (tiny-skia): setting", logs)
        self.assertIn("renderer: software (tiny-skia): the last start drew nothing", logs)
        self.assertEqual(sum(1 for case in perf.RENDER_CASES if case.get("kill")), 1)

    def test_the_folders_and_settings_of_a_run_are_those_of_3_0(self):
        # Without the marker of the first start (src/first_start.rs) Patina 3.0 renames the
        # config and state folders aside, and its plain settings are read from settings.toml
        # only: the render check saw none of what it set up (CI run 52774811742).
        source = os.path.join(os.path.dirname(__file__), "..", "src", "first_start.rs")
        with open(source, encoding="utf-8") as f:
            self.assertIn(f'pub const MARKER: &str = "{perf.FIRST_START_MARKER}";', f.read())
        work = perf.private_dir(prefix="patina-test-")
        try:
            with mock.patch.object(perf, "version_of", return_value="3.0.0"):
                dirs, _ = perf.setup(work, "unused", 500, "\n[appearance]\nsoftware_rendering = true\n")
            config = os.path.join(dirs["config"], "patina")
            marker = os.path.join(config, perf.FIRST_START_MARKER)
            self.assertEqual(os.stat(marker).st_mode & 0o777, 0o600)
            # 3.0 reads the plain values from settings.toml, older releases from config.toml.
            for name in ("config.toml", "settings.toml"):
                with open(os.path.join(config, name), encoding="utf-8") as f:
                    text = f.read()
                for line in ("restore_session = false", "interval_ms = 500", "software_rendering = true"):
                    self.assertIn(line, text, name)
            self.assertTrue(os.path.isfile(os.path.join(dirs["state"], "patina", "last-seen-version")))
        finally:
            perf.shutil.rmtree(work, ignore_errors=True)
            if "dirs" in locals():
                perf.shutil.rmtree(dirs["run"], ignore_errors=True)

    def run_render(self, failing):
        def render_case(_sway, _binary, case):
            return ["no window"] if case["name"] == failing else []

        argv = ["perf.py", "--render-check", "--binary", "branch=b"]
        out = io.StringIO()
        with mock.patch.object(sys, "argv", argv), \
                mock.patch.object(perf, "Sway"), \
                mock.patch.object(perf, "render_case", render_case), \
                mock.patch.object(perf.os, "access", return_value=True), \
                contextlib.redirect_stdout(out):
            code = perf.main()
        return code, out.getvalue()

    def test_a_failed_case_fails_the_step(self):
        code, out = self.run_render(None)
        self.assertEqual(code, 0, out)
        self.assertIn("#### Render fallback", out)
        name = perf.RENDER_CASES[1]["name"]
        code, out = self.run_render(name)
        self.assertEqual(code, 1, out)
        self.assertIn(f"::error title=Render check::render check, {name}: no window", out)


class Errors(unittest.TestCase):
    def run_main(self, failing, values=None):
        """main() with every run of `failing` erroring; (exit code, output). `values`
        overrides the measurements of the other runs."""

        def run_once(_sway, path, _meter_ms, big=None, profile=None):
            if path == failing:
                return {"error": "no window"}
            result = {metric: 0.05 for metric in perf.COLUMNS}
            result.update(values or {})
            return result

        argv = ["perf.py", "--binary", "branch=b", "--binary", "gate=g",
                "--binary", "old=o", "--gate", "gate", "--warn-only", "old", "--rounds", "1"]
        out = io.StringIO()
        with mock.patch.object(sys, "argv", argv), \
                mock.patch.object(perf, "Sway"), \
                mock.patch.object(perf, "big_file", return_value="big"), \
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

    def test_a_missed_target_fails_the_run(self):
        code, out = self.run_main(None, {"yes_wall_s": 6.5})
        self.assertEqual(code, 1, out)
        self.assertIn("::error title=Performance::yes_wall_s 6.5 is above the target 6", out)
        self.assertIn("#### Targets (branch, best round)", out)

    def test_all_targets_met_passes(self):
        code, out = self.run_main(None)
        self.assertEqual(code, 0, out)
        self.assertIn("| cat_wall_s | 0.05 | ≤ 8 | ok |", out)


if __name__ == "__main__":
    unittest.main()
