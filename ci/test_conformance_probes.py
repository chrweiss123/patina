# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the pure parts of the conformance probes (ci/conformance/query.py, widths.py,
keyprobe.py).

Run with: python3 -I -B -m unittest discover -s ci -v
"""

import importlib.util
import os
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name):
    path = os.path.join(HERE, "conformance", f"{name}.py")
    spec = importlib.util.spec_from_file_location(f"conformance_{name}", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


query = load("query")
widths = load("widths")
keyprobe = load("keyprobe")


class QueryTest(unittest.TestCase):
    def test_the_end_marker_is_counted_per_status_request(self):
        self.assertEqual(query.ends_expected(b"\x1b[c"), 1)
        self.assertEqual(query.ends_expected(b"\x1b[5n"), 2)

    def test_only_the_last_end_marker_is_removed(self):
        self.assertEqual(query.strip_end(b"\x1b[0n\x1b[0n"), b"\x1b[0n")
        self.assertEqual(query.strip_end(b"\x1b[?6c\x1b[0n"), b"\x1b[?6c")
        self.assertEqual(query.strip_end(b"late"), b"late")

    def test_names_are_unique_and_queries_are_bytes(self):
        names = [name for name, _ in query.QUERIES]
        self.assertEqual(len(names), len(set(names)))
        for _, text in query.QUERIES:
            text.encode("ascii")


class WidthsTest(unittest.TestCase):
    def test_the_advance_is_the_reported_column_minus_one(self):
        self.assertEqual(widths.advance_of(b"\x1b[24;3R"), 2)
        self.assertEqual(widths.advance_of(b"junk\x1b[1;1R"), 0)
        self.assertIsNone(widths.advance_of(b""))

    def test_code_points_are_written_out(self):
        self.assertEqual(widths.code_points("e\u0301"), "U+0065 U+0301")
        self.assertEqual(widths.code_points("\U0001f600"), "U+1F600")

    def test_names_are_unique(self):
        names = [name for name, _ in widths.SAMPLES]
        self.assertEqual(len(names), len(set(names)))


def stacks_after(steps):
    """The keyboard-mode stacks of both screens after `steps` (the protocol without a
    limit): pushes, pops and the 1049 switch; sets change no stack."""
    import re

    stacks = {"main": [], "alt": []}
    screen = "main"
    token = re.compile(r"\x1b\[(>|<|=|\?)([0-9;]*)([uhl])")
    for _, text in steps:
        for marker, params, final in token.findall(text):
            if marker == ">" and final == "u":
                stacks[screen].append(int(params or 0))
            elif marker == "<" and final == "u":
                count = int(params or 1)
                del stacks[screen][max(0, len(stacks[screen]) - count):]
            elif marker == "?" and params == "1049":
                screen = "alt" if final == "h" else "main"
    return stacks, screen


class KeyprobeTest(unittest.TestCase):
    def test_the_answer_is_found_among_other_bytes(self):
        self.assertEqual(keyprobe.flags_in(b"\x1b[?0u"), 0)
        self.assertEqual(keyprobe.flags_in(b"x\x1b[?6c\x1b[?31u"), 31)
        self.assertIsNone(keyprobe.flags_in(b"\x1b[?u"))
        self.assertIsNone(keyprobe.flags_in(b""))

    def test_names_are_unique_and_steps_are_ascii(self):
        names = [name for name, _ in keyprobe.STEPS]
        self.assertEqual(len(names), len(set(names)))
        for _, text in keyprobe.STEPS:
            text.encode("ascii")

    def test_the_steps_leave_both_stacks_empty_on_the_main_screen(self):
        stacks, screen = stacks_after(keyprobe.STEPS)
        self.assertEqual(stacks, {"main": [], "alt": []})
        self.assertEqual(screen, "main")

    def test_the_guard_steps_go_past_the_limit(self):
        steps = dict(keyprobe.STEPS)
        self.assertEqual(steps["guard-over-limit"].count("\x1b[>"), 300)
        self.assertEqual(steps["guard-5000"].count("\x1b[>"), 5000)

    def test_keys_are_read_until_the_count_and_a_little_more(self):
        read, write = os.pipe()
        try:
            os.write(write, b"abc")
            data, complete = keyprobe.read_keys(read, 2, first=1, idle=0.2, extra=0.05)
            self.assertEqual((data, complete), (b"abc", True))
            os.write(write, b"x")
            data, complete = keyprobe.read_keys(read, 3, first=1, idle=0.05, extra=0.05)
            self.assertEqual((data, complete), (b"x", False))
            data, complete = keyprobe.read_keys(read, 1, first=0.05, idle=0.05, extra=0.05)
            self.assertEqual((data, complete), (b"", False))
        finally:
            os.close(read)
            os.close(write)


if __name__ == "__main__":
    unittest.main()
