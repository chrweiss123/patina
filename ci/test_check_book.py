# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of ci/check_book.py: python3 -I -m unittest discover -s ci (standard library only)."""

import io
import os
import tempfile
import unittest

import check_book

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)

SUMMARY = """# Summary

[Introduction](README.md)

# Part

- [One](one.md)
- [Two](two.md)
"""

README = """# Docs

- [One](one.md)
- [Two, a part of it](two.md#part)
- [Plugins](https://example.invalid/plugins/)
"""


def run(docs):
    out, err = io.StringIO(), io.StringIO()
    code = check_book.main(["check_book.py", docs], out, err)
    return code, out.getvalue(), err.getvalue()


class Book(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.docs = os.path.join(self.dir.name, "docs")
        os.makedirs(os.path.join(self.docs, "plugins", "src"))
        self.write("SUMMARY.md", SUMMARY)
        self.write("README.md", README)
        self.write("one.md", "# One\n\nSee [two](two.md).\n")
        self.write("two.md", "# Two\n\n## Part\n")
        # Pages of the nested plugin book are not pages of the handbook.
        self.write("plugins/src/SUMMARY.md", "# Summary\n")
        self.write("plugins/src/intro.md", "# Plugins\n")

    def tearDown(self):
        self.dir.cleanup()

    def write(self, name, text):
        with open(os.path.join(self.docs, name), "w", encoding="utf-8") as handle:
            handle.write(text)

    def test_a_complete_book_passes(self):
        code, out, _ = run(self.docs)
        self.assertEqual(code, 0, out)

    def test_a_page_missing_from_the_summary_and_the_index_is_reported(self):
        self.write("three.md", "# Three\n")
        code, out, _ = run(self.docs)
        self.assertEqual(code, 1)
        self.assertIn("three.md is not listed", out)
        self.assertIn("three.md is not linked", out)

    def test_a_page_only_in_the_summary_is_reported(self):
        self.write("three.md", "# Three\n")
        self.write("SUMMARY.md", SUMMARY + "- [Three](three.md)\n")
        code, out, _ = run(self.docs)
        self.assertEqual(code, 1)
        self.assertNotIn("three.md is not listed", out)
        self.assertIn("README.md:0: three.md is not linked", out)

    def test_a_summary_entry_without_a_page_is_reported(self):
        self.write("SUMMARY.md", SUMMARY + "- [Gone](gone.md)\n")
        code, out, _ = run(self.docs)
        self.assertEqual(code, 1)
        self.assertIn("gone.md: no such page", out)

    def test_a_page_listed_twice_is_reported(self):
        self.write("SUMMARY.md", SUMMARY + "- [One again](./one.md)\n")
        code, out, _ = run(self.docs)
        self.assertEqual(code, 1)
        self.assertIn("one.md is listed twice (first in line 7)", out)

    def test_a_page_of_a_subfolder_is_no_entry(self):
        self.write("SUMMARY.md", SUMMARY + "- [Plugins](plugins/src/intro.md)\n")
        code, out, _ = run(self.docs)
        self.assertEqual(code, 1)
        self.assertIn("plugins/src/intro.md: no such page", out)

    def test_the_introduction_must_be_listed(self):
        self.write("SUMMARY.md", SUMMARY.replace("[Introduction](README.md)\n", ""))
        code, out, _ = run(self.docs)
        self.assertEqual(code, 1)
        self.assertIn("README.md (the introduction) is not listed", out)

    def test_a_web_address_in_the_summary_is_reported(self):
        self.write("SUMMARY.md", SUMMARY + "- [Elsewhere](https://example.invalid/)\n")
        code, out, _ = run(self.docs)
        self.assertEqual(code, 1)
        self.assertIn("not a page of the book", out)

    def test_links_that_leave_the_book_are_reported(self):
        self.write("one.md", "# One\n\n[README](../README.md) and [key](/patina-repo.asc)\n"
                             "and [fine](https://github.com/x/y/blob/main/README.md).\n")
        code, out, _ = run(self.docs)
        self.assertEqual(code, 1)
        self.assertIn("one.md:3: '../README.md' leaves the book", out)
        self.assertIn("one.md:3: '/patina-repo.asc' leaves the book", out)
        self.assertNotIn("github.com", out)

    def test_links_in_code_do_not_count(self):
        self.write("one.md", "# One\n\n`[x](../a.md)`\n\n```md\n[y](../b.md)\n```\n")
        code, out, _ = run(self.docs)
        self.assertEqual(code, 0, out)

    def test_missing_summary_or_index_is_reported(self):
        os.remove(os.path.join(self.docs, "SUMMARY.md"))
        code, out, _ = run(self.docs)
        self.assertEqual(code, 1)
        self.assertIn("SUMMARY.md:0: missing", out)

    def test_bad_arguments(self):
        self.assertEqual(run(os.path.join(self.docs, "nothing"))[0], 2)
        out, err = io.StringIO(), io.StringIO()
        self.assertEqual(check_book.main(["check_book.py"], out, err), 2)

    def test_the_handbook_of_this_repository_passes(self):
        code, out, _ = run(os.path.join(ROOT, "docs"))
        self.assertEqual(code, 0, out)


if __name__ == "__main__":
    unittest.main()
