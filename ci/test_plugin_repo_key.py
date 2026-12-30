# SPDX-License-Identifier: GPL-3.0-or-later
"""A release without the key of the official plugin repository: ci/plugin-repo-key.sh decides,
release.yml acts on it. No secret, no network.
python3 -I -m unittest discover -s ci (standard library only)."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
SCRIPT = os.path.join(ROOT, "ci", "plugin-repo-key.sh")
with open(os.path.join(ROOT, ".github", "workflows", "release.yml"), encoding="utf-8") as _file:
    RELEASE = _file.read()


def step(name):
    """The lines of the step with this name in release.yml."""
    match = re.search(rf"(?ms)^      - name: {re.escape(name)}\n(.*?)(?=^      - |\Z)", RELEASE)
    assert match, name
    return match.group(1)


class Decision(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp)
        self.pub = os.path.join(self.tmp, "plugin-repo.pub")
        self.output = os.path.join(self.tmp, "output")

    def run_script(self, has_key, with_pub):
        if with_pub:
            with open(self.pub, "w", encoding="utf-8") as file:
                file.write("public key\n")
        env = {"PATH": os.environ["PATH"], "GITHUB_OUTPUT": self.output}
        if has_key is not None:
            env["HAS_KEY"] = has_key
        done = subprocess.run(["sh", SCRIPT, self.pub], env=env, capture_output=True, text=True,
                              check=False)
        written = ""
        if os.path.exists(self.output):
            with open(self.output, encoding="utf-8") as file:
                written = file.read()
        return done, written

    def test_both_present_builds_the_repository(self):
        done, written = self.run_script("true", True)
        self.assertEqual((done.returncode, written), (0, ""))
        self.assertNotIn("::warning", done.stdout)

    def test_a_missing_part_skips_with_a_warning_and_does_not_fail(self):
        for has_key, with_pub, named in (
            ("false", True, ["PLUGIN_REPO_KEY"]),
            (None, True, ["PLUGIN_REPO_KEY"]),
            ("true", False, ["plugin-repo.pub"]),
            ("false", False, ["PLUGIN_REPO_KEY", "plugin-repo.pub"]),
        ):
            with self.subTest(has_key=has_key, with_pub=with_pub):
                if os.path.exists(self.output):
                    os.remove(self.output)
                if os.path.exists(self.pub):
                    os.remove(self.pub)
                done, written = self.run_script(has_key, with_pub)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertTrue(done.stdout.startswith("::warning::"), done.stdout)
                for text in named:
                    self.assertIn(text, done.stdout)
                self.assertEqual(written, "skipped=true\n")


class Workflow(unittest.TestCase):
    """release.yml must act on the decision, or the skip would be only a message."""

    def test_the_decision_sees_only_whether_the_secret_is_set(self):
        text = step("Is the official plugin repository built?")
        self.assertIn("id: plugins", text)
        self.assertIn("HAS_KEY: ${{ secrets.PLUGIN_REPO_KEY != '' }}", text)
        self.assertIn("sh ci/plugin-repo-key.sh assets/plugin-repo.pub", text)

    def test_the_repository_is_built_only_when_not_skipped_and_never_fails_on_the_key(self):
        text = step("Build the official plugin repository")
        self.assertIn("steps.plugins.outputs.skipped == ''", text)
        self.assertNotIn("exit 1", text)

    def test_the_notes_the_site_check_and_the_rest_follow_the_decision(self):
        notes = step("Release notes from the CHANGELOG")
        self.assertIn("PLUGINS_SKIPPED: ${{ steps.plugins.outputs.skipped }}", notes)
        self.assertIn("${PLUGINS_SKIPPED:+--no-plugin-repo}", notes)
        check = step("Check that the Pages site serves the official plugin repository")
        self.assertIn("steps.plugins.outputs.skipped == ''", check)
        # Nothing else of the release waits for the plugin repository.
        for name in ("Create release", "Update the package repositories (gh-pages)",
                     "Update the AUR PKGBUILD on main"):
            self.assertNotIn("steps.plugins", step(name), name)
        self.assertEqual(RELEASE.count("secrets.PLUGIN_REPO_KEY"), 2, "the secret is read in two steps only")


if __name__ == "__main__":
    unittest.main()
