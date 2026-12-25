# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of ci/check_md_links.py: python3 -I -m unittest discover -s ci (standard library only)."""

import io
import os
import tempfile
import unittest

import check_md_links

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)


def run(files):
    out, err = io.StringIO(), io.StringIO()
    code = check_md_links.main(["check_md_links.py"] + files, out, err)
    return code, out.getvalue(), err.getvalue()


class Links(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.root = self.dir.name
        os.makedirs(os.path.join(self.root, "docs"))
        os.makedirs(os.path.join(self.root, "assets"))
        self.write("assets/logo.png", "")
        self.write("docs/page.md", "# Page\n\n## What's new\n\n## user@host in the prompt\n\n"
                                   "## Twice\n\n## Twice\n\n<a id=\"custom\"></a>\n")

    def tearDown(self):
        self.dir.cleanup()

    def write(self, name, text):
        path = os.path.join(self.root, name)
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(text)
        return path

    def test_good_links_pass(self):
        readme = self.write("README.md", "\n".join([
            "# Title",
            "<img src=\"assets/logo.png\" srcset=\"assets/logo.png 1x, assets/logo.png 2x\">",
            "[a](docs/page.md) [b](docs/page.md#whats-new) [c](docs/page.md#userhost-in-the-prompt)",
            "[d](docs/page.md#twice-1) [e](docs/page.md#custom) [f](#title) [g](docs/)",
            "[web](https://example.org/x#y) [mail](mailto:a@example.org)",
            "Code is not a link: `[x](missing.md)`",
            "```",
            "[x](missing.md)",
            "```",
        ]))
        page_link = self.write("docs/other.md", "# Other\n\n[up](../README.md#title)\n")
        code, out, _ = run([readme, page_link])
        self.assertEqual(code, 0, out)

    def test_missing_files_and_anchors_are_reported(self):
        readme = self.write("README.md", "\n".join([
            "# Title",
            "[a](docs/gone.md)",
            "[b](docs/page.md#nope)",
            "[c](#nowhere)",
            "<img src=\"assets/missing.png\">",
            "[d](assets/logo.png#x)",
            "[e](/docs/page.md)",
            "[f](docs/page.md#twice-2)",
        ]))
        code, out, err = run([readme])
        self.assertEqual(code, 1)
        for needle in ["docs/gone.md", "#nope", "#nowhere", "assets/missing.png",
                       "not Markdown", "absolute link", "#twice-2"]:
            self.assertIn(needle, out)
        self.assertEqual(len(out.strip().split("\n")), 7, out)
        self.assertIn("7 broken link(s)", err)

    def test_wrapped_and_single_quoted_links_are_checked(self):
        readme = self.write("README.md", "\n".join([
            "# Title",
            "",
            "Some text with [the",
            "page](docs/gone.md) that wraps.",
            "",
            "<a href='docs/missing.md'>x</a> <img src='assets/logo.png'>",
            "",
            "[a",
            "",
            "](docs/apart.md) is no link: a blank line ends the paragraph.",
            "```",
            "[in",
            "```",
            "code](docs/fenced.md)",
        ]))
        code, out, _ = run([readme])
        self.assertEqual(code, 1)
        self.assertIn(":3: 'docs/gone.md'", out)
        self.assertIn(":6: 'docs/missing.md'", out)
        self.assertNotIn("logo.png", out)
        self.assertNotIn("apart.md", out)
        self.assertNotIn("fenced.md", out)
        self.assertEqual(len(out.strip().split("\n")), 2, out)

    def test_slugs_follow_github(self):
        self.assertEqual(check_md_links.slug("System policy (administrators)"),
                         "system-policy-administrators")
        self.assertEqual(check_md_links.slug("One Patina, dropdown window"),
                         "one-patina-dropdown-window")
        self.assertEqual(check_md_links.slug("Install / verify"), "install--verify")
        self.assertEqual(check_md_links.slug("`patina --toggle`"), "patina---toggle")

    def test_bad_arguments(self):
        self.assertEqual(run([])[0], 2)
        self.assertEqual(run([os.path.join(self.root, "nope.md")])[0], 2)

    def test_the_repository_readme_and_docs_resolve(self):
        docs = os.path.join(ROOT, "docs")
        files = [os.path.join(ROOT, "README.md")] + sorted(
            os.path.join(docs, name) for name in os.listdir(docs) if name.endswith(".md"))
        code, out, _ = run(files)
        self.assertEqual(code, 0, out)


if __name__ == "__main__":
    unittest.main()
