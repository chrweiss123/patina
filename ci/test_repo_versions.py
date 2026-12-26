# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of ci/repo_versions.py: python3 -I -m unittest discover -s ci (standard library only)."""

import io
import unittest

import repo_versions


def run(tags, current, count):
    out, err = io.StringIO(), io.StringIO()
    code = repo_versions.main(["repo_versions.py", current, str(count)],
                              io.StringIO("\n".join(tags) + "\n"), out, err)
    return code, out.getvalue().split()


class Kept(unittest.TestCase):
    def test_versions_compare_as_numbers_not_as_text(self):
        code, tags = run(["v0.9.0", "v0.10.0", "v0.8.1", "v0.2.0"], "v0.10.0", 3)
        self.assertEqual(code, 0)
        self.assertEqual(tags, ["v0.10.0", "v0.9.0", "v0.8.1"])

    def test_pre_releases_and_other_tags_are_ignored(self):
        code, tags = run(["v1.0.0-alpha.1", "v0.9.0-rc.1", "v0.9.0-beta.2", "v0.9.0-rc1", "v0.8.1",
                          "0.8.0", "v0.8", "nightly", "v0.7.1", ""], "v0.9.0", 3)
        self.assertEqual(code, 0)
        self.assertEqual(tags, ["v0.9.0", "v0.8.1", "v0.7.1"])

    def test_the_current_tag_counts_before_the_listing_shows_it(self):
        code, tags = run(["v0.8.1", "v0.8.0", "v0.7.1"], "v0.9.0", 3)
        self.assertEqual(code, 0)
        self.assertEqual(tags, ["v0.9.0", "v0.8.1", "v0.8.0"])
        # Listed as well: not twice.
        code, tags = run(["v0.9.0", "v0.8.1"], "v0.9.0", 3)
        self.assertEqual(tags, ["v0.9.0", "v0.8.1"])

    def test_a_newer_release_is_reported_with_exit_code_3(self):
        code, tags = run(["v0.9.0", "v0.8.1", "v0.8.0", "v0.7.1"], "v0.8.1", 3)
        self.assertEqual(code, 3)
        # Still printed (a dry run builds them), never the newer one.
        self.assertEqual(tags, ["v0.8.1", "v0.8.0", "v0.7.1"])

    def test_fewer_releases_than_kept(self):
        code, tags = run([], "v0.9.0", 3)
        self.assertEqual((code, tags), (0, ["v0.9.0"]))
        code, tags = run(["v0.8.1"], "v0.9.0", 1)
        self.assertEqual((code, tags), (0, ["v0.9.0"]))

    def test_bad_arguments(self):
        for current, count in (("v0.9.0-rc1", 3), ("v0.9.0-rc.1", 3), ("v2.0.0-alpha.1", 3),
                               ("0.9.0", 3), ("v0.9.0", 0)):
            code, tags = run(["v0.8.1"], current, count)
            self.assertEqual((code, tags), (2, []), current)
        out, err = io.StringIO(), io.StringIO()
        self.assertEqual(repo_versions.main(["repo_versions.py"], io.StringIO(""), out, err), 2)
        self.assertEqual(
            repo_versions.main(["repo_versions.py", "v0.9.0", "x"], io.StringIO(""), out, err), 2)


if __name__ == "__main__":
    unittest.main()
