# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the pure parts of the conformance probes (ci/conformance/query.py, widths.py).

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


if __name__ == "__main__":
    unittest.main()
