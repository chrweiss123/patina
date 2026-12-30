# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of ci/check_links.py: python3 -I -m unittest discover -s ci (standard library only)."""

import io
import os
import tempfile
import unittest

import check_links


def write(root, path, text):
    full = os.path.join(root, path)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    with open(full, "w", encoding="utf-8") as file:
        file.write(text)


class Site(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = self.temp.name

    def tearDown(self):
        self.temp.cleanup()

    def problems(self, **options):
        return sorted(check_links.check(self.root, **options))

    def test_good_links_pass(self):
        write(self.root, "index.html", """<html><head>
            <link rel="stylesheet" href="css/book.css"><script src="book.js"></script></head>
            <body><h1 id="top">T</h1>
            <a href="#top">self</a> <a href="#">nothing</a> <a href="">empty</a>
            <a href="guide/page.html#part-1">page</a> <a href="guide/">folder</a>
            <a href="guide/page.html?x=1">query</a> <img src="img/a%20b.png">
            <a href="https://example.org/x.html#nope">web</a> <a href="mailto:a@b">mail</a>
            <a href="//cdn.example/x.js">protocol relative</a>
            <a href="javascript:void(0)">js</a> <a href="api/m/index.html#method.call">api</a>
            </body></html>""")
        write(self.root, "css/book.css", "")
        write(self.root, "book.js", "")
        write(self.root, "img/a b.png", "")
        write(self.root, "guide/index.html", '<a href="../index.html#top">up</a>')
        write(self.root, "guide/page.html",
              '<h2 id="part-1">P</h2><a name="old"></a><a href="page.html#old">x</a>')
        write(self.root, "api/m/index.html",
              '<span id="method.call"></span><a href="../static/s.css">s</a>')
        write(self.root, "api/static/s.css", "")
        self.assertEqual(self.problems(), [])

    def test_missing_files_fragments_and_escapes_are_problems(self):
        write(self.root, "index.html", """
            <a href="missing.html">a</a> <a href="page.html#nope">b</a>
            <a href="#also-nope">c</a> <a href="../outside.html">d</a>
            <a href="sub/">e</a> <script src="gone.js"></script>
            <a href="page.html#ok">fine</a>""")
        write(self.root, "page.html", '<h2 id="ok">x</h2>')
        os.makedirs(os.path.join(self.root, "sub"))
        self.assertEqual(self.problems(), [
            ("index.html", "#also-nope", "no such id in index.html"),
            ("index.html", "../outside.html", "points outside the site"),
            ("index.html", "gone.js", "no such file"),
            ("index.html", "missing.html", "no such file"),
            ("index.html", "page.html#nope", "no such id in page.html"),
            ("index.html", "sub/", "no such file"),
        ])

    def test_root_relative_links_and_base_follow_the_site_url(self):
        write(self.root, "404.html", """<head><base href="/patina/docs/plugins/"></head>
            <a href="index.html">home</a> <a href="guide/page.html#p">page</a>
            <a href="/patina/docs/plugins/">root</a> <a href="/patina/">site root</a>
            <a href="#here">same page</a><span id="here"></span>""")
        write(self.root, "index.html", "")
        write(self.root, "guide/page.html", '<p id="p"></p>')
        self.assertEqual(self.problems(site_url="/patina/docs/plugins/"), [
            ("404.html", "/patina/", "points outside the site"),
        ])
        # Without the site's address a root-relative <base> cannot be followed.
        self.assertIn(("404.html", "index.html", "the page's <base> points outside the site"),
                      self.problems())

    def test_fragments_can_be_skipped_on_generated_pages(self):
        write(self.root, "api/x.html", '<a href="y.html#line-5">src</a>')
        write(self.root, "api/y.html", "")
        write(self.root, "print.html", '<a href="#chapter">c</a>')
        self.assertEqual(len(self.problems()), 2)
        self.assertEqual(self.problems(no_fragments=["api/*", "print.html"]), [])
        # The file itself must still exist.
        write(self.root, "api/z.html", '<a href="gone.html#a">x</a>')
        self.assertEqual(self.problems(no_fragments=["api/*", "print.html"]),
                         [("api/z.html", "gone.html#a", "no such file")])

    def test_a_generated_file_may_be_missing_but_nothing_else(self):
        write(self.root, "api/t.html", '<script src="../trait.impl/a/t.js"></script><a href="gone.html">g</a>')
        self.assertEqual(len(self.problems()), 2)
        self.assertEqual(self.problems(may_miss=["trait.impl/*"]),
                         [("api/t.html", "gone.html", "no such file")])

    def test_main_reports_and_sets_the_exit_code(self):
        write(self.root, "index.html", '<a href="a.html">a</a><a href="b.html">b</a>')
        write(self.root, "a.html", "")
        out, err = io.StringIO(), io.StringIO()
        code = check_links.main(["check_links.py", self.root, "--site-url", "/x"], out, err)
        self.assertEqual(code, 1)
        self.assertEqual(out.getvalue().splitlines(), [
            "index.html: b.html: no such file",
            "2 pages checked, 1 problem(s).",
        ])
        write(self.root, "b.html", "")
        out = io.StringIO()
        self.assertEqual(check_links.main(["check_links.py", self.root], out, err), 0)
        self.assertEqual(out.getvalue(), "3 pages checked, 0 problem(s).\n")

    def test_bad_arguments(self):
        err = io.StringIO()
        for args in ([], ["--site-url"], ["/no/such/folder/here"], [self.root, "--what"],
                     [self.root, self.root]):
            self.assertEqual(check_links.main(["check_links.py", *args], io.StringIO(), err), 2,
                             args)


if __name__ == "__main__":
    unittest.main()
