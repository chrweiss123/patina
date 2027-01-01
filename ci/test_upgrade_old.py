# SPDX-License-Identifier: GPL-3.0-or-later
"""ci/upgrade_old.py: the old release of the upgrade job stays one the repositories hold.
python3 -I -m unittest discover -s ci (standard library only, no network)."""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import upgrade_old  # noqa: E402

TAGS = ["v2.5.0", "v3.0.0", "v3.1.0", "v3.2.0", "v3.3.0"]
WORKFLOW = """\
  other:
    old: ['9.9.9']
  upgrade:
    strategy:
      matrix:
        image: ['a']
        old: ['3.1.0']
  next:
    old: ['8.8.8']
"""


def fixtures(*folders):
    return lambda path: path in folders


class UpgradeOld(unittest.TestCase):
    def test_reads_the_matrix_of_the_job_only(self):
        self.assertEqual(upgrade_old.matrix_old(WORKFLOW), ["3.1.0"])
        self.assertEqual(upgrade_old.matrix_old("  upgrade:\n    x: 1\n"), [])

    def test_reads_versions(self):
        self.assertEqual(
            upgrade_old.changelog_tags("## [Unreleased]\n## [3.2.0] - x\n## [3.1.0] - y\n"),
            ["v3.2.0", "v3.1.0"],
        )
        self.assertEqual(upgrade_old.cargo_version('[package]\nversion = "3.3.0-rc.1"\n'), "3.3.0")

    def test_one_of_the_two_below_the_current_version_passes(self):
        have = fixtures("testdata/upgrade/3.1.x", "testdata/upgrade/3.2.x")
        self.assertEqual(upgrade_old.problems(["3.1.0"], TAGS, "3.3.0", have), [])
        self.assertEqual(upgrade_old.problems(["3.2.0"], TAGS, "3.3.0", have), [])
        # The current version is not in CHANGELOG.md yet: the same two.
        self.assertEqual(upgrade_old.problems(["3.1.0"], TAGS[:-1], "3.3.0", have), [])

    def test_a_release_that_leaves_the_repositories_with_the_current_one_fails(self):
        # publish.sh of 3.3.0 keeps 3.3.0, 3.2.0 and 3.1.0: 3.0.0 is there for the tag's run,
        # gone for every run after it.
        have = fixtures("testdata/upgrade/3.0.x", "testdata/upgrade/3.1.x")
        found = upgrade_old.problems(["3.0.0"], TAGS, "3.3.0", have)
        self.assertEqual(len(found), 1)
        self.assertIn("change `old` in ci.yml", found[0])
        found = upgrade_old.problems(["3.1.0"], TAGS + ["v3.4.0"], "3.4.0", have)
        self.assertEqual(len(found), 1)

    def test_the_current_and_unknown_releases_fail(self):
        have = fixtures("testdata/upgrade/3.3.x", "testdata/upgrade/3.7.x")
        self.assertEqual(len(upgrade_old.problems(["3.3.0"], TAGS, "3.3.0", have)), 1)
        self.assertEqual(len(upgrade_old.problems(["3.7.0"], TAGS, "3.3.0", have)), 1)

    def test_a_missing_folder_or_matrix_fails(self):
        self.assertIn("no folder", upgrade_old.problems(["3.1.0"], TAGS, "3.3.0", fixtures())[0])
        self.assertEqual(len(upgrade_old.problems([], TAGS, "3.3.0", fixtures())), 1)
        self.assertEqual(len(upgrade_old.problems(["3.1"], TAGS, "3.3.0", fixtures())), 1)

    def test_this_checkout_is_fine(self):
        self.assertEqual(upgrade_old.main(), 0)  # also: the folder of the files exists


if __name__ == "__main__":
    unittest.main()
