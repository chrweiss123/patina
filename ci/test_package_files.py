# SPDX-License-Identifier: GPL-3.0-or-later
"""The files of a package: stage.sh places the man pages and completions, the rpm file list
names them, and ci/check-package-files.sh (run on the package of every smoke cell) notices a
missing one. python3 -I -m unittest discover -s ci (standard library only)."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
CHECK = os.path.join(ROOT, "ci", "check-package-files.sh")


def check(listing):
    return subprocess.run([CHECK], input=listing, capture_output=True, text=True)


@unittest.skipUnless(shutil.which("tic"), "stage.sh compiles the terminfo entry with tic")
class StagedFiles(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.base = tempfile.mkdtemp()
        binary = os.path.join(cls.base, "patina")
        with open(binary, "w", encoding="utf-8") as file:
            file.write("#!/bin/sh\n")
        cls.stage = os.path.join(cls.base, "stage")
        subprocess.run([os.path.join(ROOT, "packaging", "stage.sh"), binary, cls.stage], check=True)
        found = subprocess.run(["find", ".", "-type", "f"], cwd=cls.stage, capture_output=True,
                               text=True, check=True)
        cls.files = sorted(found.stdout.split())

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.base)

    def test_the_staged_files_pass(self):
        run = check("\n".join(self.files))
        self.assertEqual((run.returncode, run.stderr), (0, ""))

    def test_a_missing_file_is_named(self):
        for needle in ("man1/patina-secret.1", "man1/patina-run.1", "man1/patina-plugin-tool.1",
                       "man1/patina.1", "_patina", "patina.fish", "completions/patina"):
            rest = [name for name in self.files if not name.endswith(needle)]
            self.assertLess(len(rest), len(self.files), needle)
            run = check("\n".join(rest))
            self.assertEqual(run.returncode, 1, needle)
            self.assertIn("missing", run.stderr)

    def test_compressed_man_pages_and_other_listing_formats_pass(self):
        # dpkg-deb -c: a mode, owner, size, date and the path with ./; pacman -Qlp: name and path.
        listing = "\n".join(
            "-rw-r--r-- root/root 10 2026-12-31 00:00 " + name + (".gz" if "/man1/" in name else "")
            for name in self.files)
        self.assertEqual(check(listing).returncode, 0)
        listing = "\n".join("patina " + name.lstrip(".") for name in self.files)
        self.assertEqual(check(listing).returncode, 0)

    def test_every_staged_page_and_completion_is_in_the_rpm_file_list(self):
        with open(os.path.join(ROOT, "packaging", "rpm", "patina.spec"), encoding="utf-8") as file:
            spec = file.read()
        listed = re.findall(r"(?m)^(/usr/share/(?:man|bash-completion|zsh|fish)\S*)$", spec)
        for name in self.files:
            if re.search(r"/usr/share/(man/|bash-completion/|zsh/|fish/)", name):
                path = name.lstrip(".")
                self.assertTrue(any(path == item.rstrip("*") for item in listed), path)


@unittest.skipUnless(shutil.which("groff"), "groff checks the man pages")
class ManPages(unittest.TestCase):
    def test_groff_has_nothing_to_say_about_them(self):
        pages = sorted(name for name in os.listdir(os.path.join(ROOT, "packaging"))
                       if name.endswith(".1"))
        self.assertEqual(pages, ["patina-plugin-tool.1", "patina-run.1", "patina-secret.1", "patina.1"])
        for page in pages:
            run = subprocess.run(["groff", "-man", "-ww", "-z", "-Tutf8", os.path.join(ROOT, "packaging", page)],
                                 capture_output=True, text=True)
            self.assertEqual((run.returncode, run.stderr), (0, ""), page)


class Debian(unittest.TestCase):
    def test_every_man_page_is_compressed(self):
        with open(os.path.join(ROOT, "packaging", "build-deb.sh"), encoding="utf-8") as file:
            script = file.read()
        self.assertIn('gzip -9n "$pkg"/usr/share/man/man1/*.1', script)


if __name__ == "__main__":
    unittest.main()
