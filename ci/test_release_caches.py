# SPDX-License-Identifier: GPL-3.0-or-later
"""The release is built from a clean tree (RELEASING.md: "Tag builds use no cache"): every
cache step of a job whose artifacts reach the release job, directly or through another job,
is skipped on tag builds. python3 -I -m unittest discover -s ci (standard library only)."""

import glob
import os
import re
import unittest

WORKFLOWS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".github", "workflows")
NO_CACHE_ON_TAGS = "if: github.ref_type != 'tag'"
CACHES = ("actions/cache@", "Swatinem/rust-cache@")


def jobs(text):
    """The jobs of the workflow: name -> list of steps (each the text of its lines)."""
    found = {}
    lines = text.splitlines()
    in_jobs = False
    job = None
    step = None
    for line in lines:
        if line == "jobs:":
            in_jobs = True
            continue
        if not in_jobs:
            continue
        match = re.fullmatch(r"  ([A-Za-z0-9_-]+):", line)
        if match:
            job = match.group(1)
            found[job] = []
            step = None
            continue
        if job is None:
            continue
        if line.startswith("      - "):
            step = [line]
            found[job].append(step)
        elif step is not None and (line.startswith("        ") or not line.strip()):
            step.append(line)
        else:
            step = None
    return {name: ["\n".join(step) for step in steps] for name, steps in found.items()}


def artifact_names(steps, action):
    names = set()
    for step in steps:
        if f"actions/{action}@" in step:
            names.update(re.findall(r"^ {10}name: (\S+)$", step, re.M))
    return names


def feeding_release(all_jobs):
    """The jobs whose artifacts reach the release job, also through other jobs."""
    wanted = artifact_names(all_jobs["release"], "download-artifact")
    feeding = set()
    while True:
        more = {name for name, steps in all_jobs.items()
                if name not in feeding and artifact_names(steps, "upload-artifact") & wanted}
        if not more:
            return feeding
        feeding |= more
        for name in more:
            wanted |= artifact_names(all_jobs[name], "download-artifact")


class ReleaseCaches(unittest.TestCase):
    def setUp(self):
        # The jobs of every workflow file; the release job lives in release.yml (ci.yml only
        # calls it: a job without steps), its artifacts come from ci.yml and docs.yml.
        self.jobs = {}
        for path in sorted(glob.glob(os.path.join(WORKFLOWS, "*.yml"))):
            with open(path, encoding="utf-8") as file:
                for name, steps in jobs(file.read()).items():
                    if steps:
                        self.assertNotIn(name, self.jobs, f"job {name} in two workflow files")
                        self.jobs[name] = steps

    def test_the_jobs_that_feed_the_release_are_found(self):
        feeding = feeding_release(self.jobs)
        for job in ["build", "plugin-examples", "plugin-docs", "package", "arch-package"]:
            self.assertIn(job, feeding)
        self.assertNotIn("release", feeding)
        self.assertNotIn("test", feeding)

    def test_no_cache_feeds_a_release(self):
        caches = 0
        for job in sorted(feeding_release(self.jobs)):
            for step in self.jobs[job]:
                if not any(cache in step for cache in CACHES):
                    continue
                caches += 1
                self.assertIn(NO_CACHE_ON_TAGS, step,
                              f"job {job}: a cache step without `{NO_CACHE_ON_TAGS}`:\n{step}")
        # The build job's cache is one of them: the check sees cache steps at all.
        self.assertGreaterEqual(caches, 1)

    def test_a_cache_without_the_condition_is_caught(self):
        text = (
            "jobs:\n"
            "  build:\n"
            "    steps:\n"
            "      - uses: actions/cache@x\n"
            "        with:\n"
            "          path: target\n"
            "      - uses: actions/upload-artifact@x\n"
            "        with:\n"
            "          name: binary\n"
            "  release:\n"
            "    steps:\n"
            "      - name: Get it\n"
            "        uses: actions/download-artifact@x\n"
            "        with:\n"
            "          name: binary\n"
        )
        parsed = jobs(text)
        self.assertEqual(feeding_release(parsed), {"build"})
        self.assertNotIn(NO_CACHE_ON_TAGS, parsed["build"][0])


if __name__ == "__main__":
    unittest.main()
