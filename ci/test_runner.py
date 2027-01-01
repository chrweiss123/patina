# SPDX-License-Identifier: GPL-3.0-or-later
"""The self-hosted runner (ci/runner/): the hooks leave nothing of a job behind, even what a
job made unremovable, and the workflows never send a pull request, a tag or a secret to it.
python3 -I -m unittest discover -s ci (standard library only)."""

import glob
import os
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
HOOKS = os.path.join(ROOT, "ci", "runner", "hooks")
WORKFLOWS = os.path.join(ROOT, ".github", "workflows")


class Hooks(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="hooks-")
        self.addCleanup(self.cleanup)
        self.work = os.path.join(self.root, "work")
        self.tmp = os.path.join(self.root, "tmp")
        os.makedirs(self.tmp)
        # The checkout of the job: job-completed.sh empties it. Never the real one: on a GitHub
        # runner os.environ names it (GITHUB_WORKSPACE), and the hook would wipe the repository.
        self.workspace = os.path.join(self.root, "workspace")
        os.makedirs(self.workspace)
        with open(os.path.join(self.workspace, "checked-out"), "w") as file:
            file.write("x")

    def cleanup(self):
        subprocess.run(["chmod", "-R", "u+rwX", self.root], check=False)
        shutil.rmtree(self.root, ignore_errors=True)

    def plant(self):
        """What a hostile job leaves: a toolchain in a folder that cannot be removed or read."""
        for name in ("job/rustup/toolchains/x/bin", "job/cargo/bin", "home/.cache/a"):
            os.makedirs(os.path.join(self.work, name))
        for name in ("job/rustup/toolchains/x/bin/rustc", "job/cargo/bin/cargo", "home/.cache/a/f"):
            with open(os.path.join(self.work, name), "w") as file:
                file.write("#!/bin/sh\n")
        os.makedirs(os.path.join(self.work, "_work/_actions/o/r/v1"))
        os.chmod(os.path.join(self.work, "job/rustup/toolchains/x/bin"), 0o500)
        os.chmod(os.path.join(self.work, "job/rustup/toolchains/x"), 0o000)
        os.chmod(os.path.join(self.work, "job/cargo/bin"), 0o000)
        os.chmod(os.path.join(self.work, "home/.cache/a"), 0o500)
        with open(os.path.join(self.tmp, "t"), "w") as file:
            file.write("x")

    def run_hook(self, name):
        env = dict(
            os.environ, GHCI_WORK=self.work, GHCI_TMP=self.tmp, GITHUB_WORKSPACE=self.workspace
        )
        return subprocess.run(
            # the runner starts the hooks with -e
            ["bash", "-e", os.path.join(HOOKS, name)], env=env, capture_output=True, text=True
        )

    def test_a_job_starts_on_empty_folders_whatever_the_last_one_left(self):
        if os.geteuid() == 0:
            self.skipTest("root can remove what a user's mode bits protect")
        self.plant()
        done = self.run_hook("job-started.sh")
        self.assertEqual(done.returncode, 0, done.stderr)
        for name in ("job", "home"):
            left = []
            for base, dirs, files in os.walk(os.path.join(self.work, name)):
                left += [os.path.join(base, entry) for entry in dirs + files]
            self.assertEqual(
                sorted(os.path.relpath(p, self.work) for p in left),
                sorted(["job/tmp", "job/tool"] if name == "job" else []),
            )
        self.assertEqual(os.listdir(self.tmp), [])
        self.assertEqual(os.stat(os.path.join(self.work, "job")).st_mode & 0o777, 0o700)

    def test_a_tmp_folder_that_belongs_to_root_does_not_stop_the_hook(self):
        # On the runner /tmp is root's tmpfs: chmod on the folder itself fails, and the runner starts
        # the hook with `bash -e`. A stub chmod refuses exactly that folder.
        stub = os.path.join(self.root, "bin")
        os.makedirs(stub)
        with open(os.path.join(stub, "chmod"), "w") as file:
            file.write('#!/bin/sh\nfor a in "$@"; do [ "$a" = "$GHCI_TMP" ] && exit 1; done\n'
                       'exec /bin/chmod "$@"\n')
        os.chmod(os.path.join(stub, "chmod"), 0o755)
        with open(os.path.join(self.tmp, "t"), "w") as file:
            file.write("x")
        env = dict(os.environ, GHCI_WORK=self.work, GHCI_TMP=self.tmp,
                   PATH=stub + os.pathsep + os.environ["PATH"])
        done = subprocess.run(["bash", "-e", os.path.join(HOOKS, "job-started.sh")],
                              env=env, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(os.listdir(self.tmp), [])

    def test_the_end_of_a_job_removes_its_folders_and_the_downloaded_actions(self):
        if os.geteuid() == 0:
            self.skipTest("root can remove what a user's mode bits protect")
        self.plant()
        done = self.run_hook("job-completed.sh")
        self.assertEqual(done.returncode, 0, done.stderr)
        for name in ("job", "home", "_work/_actions"):
            self.assertFalse(os.path.exists(os.path.join(self.work, name)), name)
        self.assertEqual(os.listdir(self.workspace), [])

    def test_a_job_does_not_start_on_what_could_not_be_emptied(self):
        # A job folder that is a file system of its own cannot be removed: simulated by a
        # folder whose parent refuses (the hook must fail, not carry on).
        if os.geteuid() == 0:
            self.skipTest("root removes everything")
        os.makedirs(os.path.join(self.work, "job/a"))
        os.chmod(self.work, 0o500)  # nothing can be unlinked from it
        try:
            done = self.run_hook("job-started.sh")
        finally:
            os.chmod(self.work, 0o700)
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn("could not be emptied", done.stderr)


class Wiring(unittest.TestCase):
    def workflows(self):
        out = {}
        for path in glob.glob(os.path.join(WORKFLOWS, "*.yml")):
            with open(path, encoding="utf-8") as file:
                out[os.path.basename(path)] = file.read()
        return out

    def test_the_self_hosted_label_is_used_by_checks_alone_and_never_for_pull_requests_or_tags(self):
        for name, text in self.workflows().items():
            if name == "checks.yml":
                lines = [l for l in text.splitlines() if "vars.CI_RUNNER" in l and "runs-on" in l]
                self.assertEqual(len(lines), 3, "the three jobs of the fast checks")
                for line in lines:
                    self.assertIn("github.event_name == 'pull_request'", line)
                    self.assertIn("github.ref_type == 'tag'", line)
            else:
                self.assertNotIn("CI_RUNNER", text, name)
                self.assertNotIn("self-hosted", text, name)

    def test_no_trigger_gives_a_pull_request_the_rights_of_a_push(self):
        for name, text in self.workflows().items():
            for trigger in ("pull_request_target", "workflow_run", "issue_comment", "pull_request_review"):
                self.assertNotRegex(text, r"(?m)^  %s:" % trigger, name)

    def test_the_fast_checks_see_no_secret_and_only_read(self):
        text = self.workflows()["checks.yml"]
        self.assertNotIn("secrets.", text)
        self.assertNotIn("secrets:", text)
        self.assertRegex(text, r"(?m)^permissions:\n  contents: read\n")
        self.assertNotRegex(text, r"(?m)^\s+(contents|id-token|actions|packages): write")

    def test_the_container_keeps_its_limits(self):
        with open(os.path.join(ROOT, "ci/runner/ghci-runner@.service"), encoding="utf-8") as file:
            unit = file.read()
        for flag in (
            "--cap-drop ALL", "--security-opt no-new-privileges", "--read-only", "--pids-limit",
            "--memory ", "--memory-swap ", "--cpus ", "--network ghci-net",
            "/tmp:rw,noexec,nosuid,nodev", "/run:rw,noexec,nosuid,nodev",
        ):
            self.assertIn(flag, unit)
        for forbidden in ("--privileged", "docker.sock", "--cap-add", "--network host"):
            self.assertNotIn(forbidden, unit)
        self.assertNotRegex(unit, r"--(pid|ipc|userns|uts)[= ]")
        self.assertEqual(re.findall(r"(?m)^\s+-v (\S+)", unit), ["/srv/ghci/work%i:/work"])

    def test_the_nightly_restart_knows_the_runners_of_the_set_up_and_no_others(self):
        def read(name):
            with open(os.path.join(ROOT, "ci/runner", name), encoding="utf-8") as file:
                return file.read()
        runners = int(re.search(r"(?m)^runners=(\d+)$", read("setup.sh")).group(1))
        restart = read("ghci-restart.service")
        listed = re.search(r"for i in ([\d ]+); do", restart).group(1).split()
        self.assertEqual(listed, [str(n) for n in range(1, runners + 1)])
        # A runner that setup.sh turned off is skipped before anything restarts it.
        skip = restart.index("is-enabled --quiet ghci-runner@$i.service || continue")
        self.assertLess(skip, restart.index("systemctl restart"))


if __name__ == "__main__":
    unittest.main()
