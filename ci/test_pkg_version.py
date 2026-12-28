# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of packaging/pkg-version.sh: python3 -I -m unittest discover -s ci (standard library only).

The package jobs of CI also check the order with rpm and pacman's vercmp; dpkg is checked here
where it is installed (the lint job on Ubuntu)."""

import os
import shutil
import subprocess
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "packaging", "pkg-version.sh")
# Each version must sort below the next one in every package format (2.0.0 replaces 1.0.1 and
# every pre-release of it).
ORDER = ["1.0.0", "1.0.1", "2.0.0-alpha.1", "2.0.0-alpha.2", "2.0.0-beta.1", "2.0.0-beta.2",
         "2.0.0-rc.1", "2.0.0-rc.2", "2.0.0", "2.0.1-alpha.1", "2.0.1", "2.1.0", "10.0.0"]


def pkg_version(*args):
    done = subprocess.run(["sh", SCRIPT, *args], capture_output=True, text=True, check=False)
    return done.returncode, done.stdout.strip()


class PackageVersion(unittest.TestCase):
    def test_a_release_stays_as_it_is(self):
        for kind in ("deb", "rpm", "arch"):
            self.assertEqual(pkg_version(kind, "1.0.0"), (0, "1.0.0"))
            self.assertEqual(pkg_version(kind, "0.13.0"), (0, "0.13.0"))
            self.assertEqual(pkg_version(kind, "10.20.30"), (0, "10.20.30"))

    def test_a_release_candidate_loses_its_dash(self):
        self.assertEqual(pkg_version("deb", "1.0.0-rc.1"), (0, "1.0.0~rc.1"))
        self.assertEqual(pkg_version("rpm", "1.0.0-rc.1"), (0, "1.0.0~rc.1"))
        self.assertEqual(pkg_version("arch", "1.0.0-rc.1"), (0, "1.0.0rc.1"))
        self.assertEqual(pkg_version("deb", "1.0.0-rc.12"), (0, "1.0.0~rc.12"))

    def test_alpha_and_beta_lose_their_dash_too(self):
        self.assertEqual(pkg_version("deb", "2.0.0-alpha.1"), (0, "2.0.0~alpha.1"))
        self.assertEqual(pkg_version("rpm", "2.0.0-alpha.1"), (0, "2.0.0~alpha.1"))
        self.assertEqual(pkg_version("arch", "2.0.0-alpha.1"), (0, "2.0.0alpha.1"))
        self.assertEqual(pkg_version("deb", "2.0.0-beta.3"), (0, "2.0.0~beta.3"))
        self.assertEqual(pkg_version("rpm", "2.0.0-beta.3"), (0, "2.0.0~beta.3"))
        self.assertEqual(pkg_version("arch", "2.0.0-beta.3"), (0, "2.0.0beta.3"))

    def test_anything_else_is_refused(self):
        for version in ("1.0", "1.0.0.0", "v1.0.0", "1.0.0-rc1", "1.0.0-beta", "1.0.0-rc.",
                        "1.0.0-alpha1", "1.0.0-gamma.1", "1.0.0-Alpha.1", "1.0.0-alpha.1.2",
                        "1.0.0-alpha.x", "1.0.0-alpha.1-rc.1", "1.0.0+build", "1.0.0 ", "", "1.0.0\n2.0.0", "1.0.0-rc.1\nx", "../1.0.0"):
            for kind in ("deb", "rpm", "arch"):
                code, out = pkg_version(kind, version)
                self.assertEqual(code, 2, f"{kind} {version!r}")
                self.assertEqual(out, "", f"{kind} {version!r}")

    def test_bad_arguments(self):
        self.assertEqual(pkg_version("tar", "1.0.0")[0], 2)
        self.assertEqual(pkg_version("deb")[0], 2)
        self.assertEqual(pkg_version("deb", "1.0.0", "x")[0], 2)

    @unittest.skipUnless(shutil.which("dpkg"), "dpkg is not installed")
    def test_dpkg_sorts_the_candidate_between_the_releases(self):
        rc = pkg_version("deb", "1.0.0-rc.1")[1]
        rc2 = pkg_version("deb", "1.0.0-rc.2")[1]
        for low, high in (("0.13.0", rc), (rc, rc2), (rc2, "1.0.0")):
            done = subprocess.run(["dpkg", "--compare-versions", low, "lt", high], check=False)
            self.assertEqual(done.returncode, 0, f"{low} < {high}")

    @unittest.skipUnless(shutil.which("dpkg"), "dpkg is not installed")
    def test_dpkg_sorts_alpha_before_beta_before_rc_before_the_release(self):
        versions = [pkg_version("deb", version)[1] for version in ORDER]
        for low, high in zip(versions, versions[1:]):
            done = subprocess.run(["dpkg", "--compare-versions", low, "lt", high], check=False)
            self.assertEqual(done.returncode, 0, f"{low} < {high}")

    @unittest.skipUnless(shutil.which("rpm"), "rpm is not installed")
    def test_rpm_sorts_alpha_before_beta_before_rc_before_the_release(self):
        versions = [pkg_version("rpm", version)[1] for version in ORDER]
        for low, high in zip(versions, versions[1:]):
            done = subprocess.run(["rpm", "--eval", f'%{{lua:print(rpm.vercmp("{low}", "{high}"))}}'],
                                  capture_output=True, text=True, check=False)
            self.assertEqual(done.stdout.strip(), "-1", f"{low} < {high}")

    @unittest.skipUnless(shutil.which("vercmp"), "pacman's vercmp is not installed")
    def test_pacman_sorts_alpha_before_beta_before_rc_before_the_release(self):
        versions = [pkg_version("arch", version)[1] for version in ORDER]
        for low, high in zip(versions, versions[1:]):
            for suffix in ("", "-1"):
                done = subprocess.run(["vercmp", low + suffix, high + suffix],
                                      capture_output=True, text=True, check=False)
                self.assertEqual(done.stdout.strip(), "-1", f"{low}{suffix} < {high}{suffix}")


if __name__ == "__main__":
    unittest.main()
