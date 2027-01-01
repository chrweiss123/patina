# SPDX-License-Identifier: GPL-3.0-or-later
"""The workflow files agree: the pinned versions they share are the same, the required
checks of the rulesets keep their names as top-level jobs of workflows that run on pull
requests, and the path filters of the pushes to work branches skip nothing the checks
need. python3 -I -m unittest discover -s ci (standard library only)."""

import glob
import os
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
WORKFLOWS = os.path.join(ROOT, ".github", "workflows")
SHARED = ["RUST_TOOLCHAIN", "RUSTUP_VERSION", "RUSTUP_INIT_SHA256"]
# The required status checks of the ruleset for release/* (gh api repos/<repo>/rulesets).
REQUIRED = {
    "checks.yml": ["Formatting and clippy", "Tests", "Tests (German, bash as /bin/sh)"],
    "ci.yml": ["Packages"],
}


def read(name):
    with open(os.path.join(WORKFLOWS, name), encoding="utf-8") as file:
        return file.read()


def pins(text):
    return dict(re.findall(r"^  ([A-Z0-9_]+): '?([^'\n]+)'?$", text, re.M))


def glob_regex(pattern):
    """A filter pattern of GitHub Actions: ** matches across folders, * and ? within one."""
    out = ""
    i = 0
    while i < len(pattern):
        if pattern.startswith("**", i):
            out += ".*"
            i += 2
        elif pattern[i] == "*":
            out += "[^/]*"
            i += 1
        elif pattern[i] == "?":
            out += "[^/]"
            i += 1
        else:
            out += re.escape(pattern[i])
            i += 1
    return re.compile(out)


def push_filter(text):
    """The paths or paths-ignore filter of the push trigger: (kind, patterns) or None."""
    block = re.search(r"(?m)^  push:\n((?:    .*\n|\n)+)", text)
    if not block:
        return None
    lines = block.group(1)
    match = re.search(r"(?m)^    (paths|paths-ignore): \[(.*)\]$", lines)
    if match:
        return match.group(1), [p.strip().strip("'\"") for p in match.group(2).split(",")]
    match = re.search(r"(?m)^    (paths|paths-ignore):\n((?:      (?:- .*|#.*)\n)+)", lines)
    if match:
        found = re.findall(r"(?m)^      - '?([^'\n]+)'?$", match.group(2))
        return match.group(1), found
    return None


def push_runs(text, path):
    """Whether a push that changes only `path` starts the workflow (its path filter)."""
    kind, patterns = push_filter(text) or ("paths-ignore", [])
    if kind == "paths-ignore":
        return not any(glob_regex(p).fullmatch(path) for p in patterns)
    runs = False
    for pattern in patterns:
        negated = pattern.startswith("!")
        if glob_regex(pattern.lstrip("!")).fullmatch(path):
            runs = not negated
    return runs


def built_in_files():
    """The files of the repository compiled into the binaries (include_str!, include_bytes!)."""
    found = set()
    for crate in ("src", "relay", "link"):
        for path in glob.glob(os.path.join(ROOT, crate, "**", "*.rs"), recursive=True):
            with open(path, encoding="utf-8") as file:
                for rel in re.findall(r'include_(?:str|bytes)!\(\s*"([^"]+)"', file.read()):
                    full = os.path.normpath(os.path.join(os.path.dirname(path), rel))
                    found.add(os.path.relpath(full, ROOT))
    return found


def book_includes():
    """The files the two books include ({{#include}}), also from outside docs/."""
    found = set()
    for path in glob.glob(os.path.join(ROOT, "docs", "**", "*.md"), recursive=True):
        with open(path, encoding="utf-8") as file:
            for rel in re.findall(r"\{\{#(?:rustdoc_)?include ([^}:\s]+)", file.read()):
                full = os.path.normpath(os.path.join(os.path.dirname(path), rel))
                found.add(os.path.relpath(full, ROOT))
    return found


def job(text, name):
    """The lines of a top-level job of the workflow."""
    match = re.search(rf"(?ms)^  {re.escape(name)}:\n(.*?)(?=^  [a-z0-9-]+:\n|\Z)", text)
    assert match, name
    return match.group(1)


# Jobs of ci.yml that only inform (and the release jobs after the gate): the release does not
# wait for them.
NOT_GATED = {"gate", "release", "release-dry-run", "coverage", "soak", "perf", "perf-profile"}


def gate(env):
    """Runs the script of the job "4 · All checks green" with `env`: True when it passes."""
    script = re.search(r"(?m)^        run: \|\n((?:          .*\n|\n)+)", job(read("ci.yml"), "gate"))
    full = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "GITHUB_REF_TYPE": "branch",
            "GITHUB_REF_NAME": "main", "DRY_RUN": "", "PLAIN": "true"}
    full.update(env)
    run = subprocess.run(["bash", "-e", "-c", script.group(1)], env=full,
                         stdout=subprocess.DEVNULL, check=False)
    return run.returncode == 0


def expression(text, github):
    """The value of a ${{ }} expression made of github.*, literals, ==, !=, !, && and ||."""
    code = re.sub(r"github\.([a-z_]+)", r"github['\1']", text)
    code = code.replace("&&", " and ").replace("||", " or ")
    code = re.sub(r"!(?!=)", " not ", code)
    return eval(code, {"__builtins__": {}}, {"github": github})


def concurrency(name, github):
    """(group, cancel-in-progress) of the workflow `name` for a run with the context `github`."""
    text = read(name)
    group = re.search(r"(?m)^  group: (.*)$", text).group(1)
    group = re.sub(r"\$\{\{(.*?)\}\}", lambda m: str(expression(m.group(1), github)), group)
    cancel = re.search(r"(?m)^  cancel-in-progress: (.*)$", text).group(1)
    cancel = re.sub(r"^\$\{\{(.*)\}\}$", lambda m: str(expression(m.group(1), github)), cancel)
    return group, cancel.lower() == "true"


class Workflows(unittest.TestCase):
    def test_shared_pins_agree(self):
        seen = {}
        for name in sorted(os.listdir(WORKFLOWS)):
            for key, value in pins(read(name)).items():
                if key in SHARED:
                    seen.setdefault(key, {})[name] = value
        for key in SHARED:
            self.assertIn("ci.yml", seen.get(key, {}), key)
            self.assertEqual(len(set(seen[key].values())), 1, f"{key}: {seen[key]}")

    def test_required_checks_keep_their_names(self):
        for name, checks in REQUIRED.items():
            text = read(name)
            self.assertRegex(text, r"(?m)^  pull_request:", name)
            top = re.findall(r"(?m)^  [a-z0-9-]+:\n    name: (.+)$", text)
            for check in checks:
                self.assertIn(check, top, f"{name}: no top-level job named {check!r}")

    def test_a_push_runs_the_checks_for_every_file_built_into_the_binary(self):
        # CHANGELOG.md and some pages of docs/ are compiled in and checked by the tests: a
        # push that changes only one of them must still run them.
        checks = read("checks.yml")
        files = built_in_files()
        self.assertIn("CHANGELOG.md", files)
        for path in sorted(files):
            self.assertTrue(push_runs(checks, path), f"checks.yml skips a push of {path}")
        # Read by a test (src/formats_fixtures.rs).
        self.assertTrue(push_runs(checks, "testdata/formats/README.md"))
        # The documentation alone is left to docs.yml.
        self.assertFalse(push_runs(checks, "README.md"))
        self.assertFalse(push_runs(checks, "docs/install.md"))

    def test_a_push_builds_the_books_for_every_file_they_include(self):
        docs = read("docs.yml")
        # The books include no file of examples/ at the moment; whatever they include must trigger.
        files = book_includes()
        for path in sorted(files | {"docs/install.md", "README.md", "examples/plugins/alarm-list/src/lib.rs"}):
            self.assertTrue(push_runs(docs, path), f"docs.yml skips a push of {path}")
        self.assertFalse(push_runs(docs, "src/main.rs"))

    def test_the_plugin_tools_of_api_7_are_used_the_way_the_tool_takes_them(self):
        # `patina --plugin-tool` of API 7 has no --pub and no --password-file (a key is one
        # file without a password); the minisign script of the 2.x examples is gone.
        for name in sorted(os.listdir(WORKFLOWS)):
            text = read(name)
            for old in ("--password-file", "pack.sh", "minisign -G"):
                self.assertNotIn(old, text, f"{name}: {old}")
        for name in ("ci.yml", "release.yml"):
            self.assertIn("ci/plugin-repo.sh", read(name))

    def test_the_gate_waits_for_every_check(self):
        text = read("ci.yml")
        needs = re.search(r"(?m)^    needs: \[(.*)\]$", job(text, "gate")).group(1)
        needs = {name.strip() for name in needs.split(",")}
        jobs = set(re.findall(r"(?m)^  ([a-z0-9-]+):\n    name: ", text))
        # A job the gate does not name is skipped when it fails, and on a branch or in a
        # dry run a skipped job passes.
        self.assertEqual(jobs - NOT_GATED, needs)

    def test_the_gate_passes_only_when_every_check_did(self):
        self.assertTrue(gate({"RESULTS": "success success"}))
        for bad in ("failure", "cancelled"):
            self.assertFalse(gate({"RESULTS": f"success {bad}"}))
            self.assertFalse(gate({"RESULTS": bad, "GITHUB_REF_TYPE": "tag",
                                   "GITHUB_REF_NAME": "v2.1.0-rc.1", "PLAIN": "false"}))
        # A skipped job: fine on a branch and for a pre-release, not on a release tag.
        self.assertTrue(gate({"RESULTS": "success skipped"}))
        self.assertTrue(gate({"RESULTS": "skipped", "GITHUB_REF_TYPE": "tag",
                              "GITHUB_REF_NAME": "v2.1.0-rc.1", "PLAIN": "false"}))
        self.assertFalse(gate({"RESULTS": "skipped", "GITHUB_REF_TYPE": "tag",
                               "GITHUB_REF_NAME": "v2.1.0"}))
        # The release dry run tells what the tag would do: a skipped job fails it as well,
        # also when the job "Packages" itself was skipped (no version known).
        self.assertTrue(gate({"RESULTS": "success", "DRY_RUN": "true"}))
        self.assertFalse(gate({"RESULTS": "success skipped", "DRY_RUN": "true"}))
        self.assertFalse(gate({"RESULTS": "skipped", "DRY_RUN": "true", "PLAIN": ""}))
        self.assertTrue(gate({"RESULTS": "skipped", "DRY_RUN": "true", "PLAIN": "false"}))

    def test_main_and_tags_are_never_cancelled(self):
        # A group allows one running and one pending run: a third run cancels the pending one,
        # whatever cancel-in-progress says. Runs of main and of tags get a group of their own.
        for name, workflow, caller in (("ci.yml", "CI", "Nightly"), ("checks.yml", "Checks", "CI")):
            for ref, kind in (("refs/heads/main", "branch"), ("refs/tags/v2.1.0", "tag")):
                runs = [concurrency(name, {"workflow": workflow, "ref": ref, "ref_type": kind,
                                           "run_id": run_id}) for run_id in ("1", "2")]
                self.assertNotEqual(runs[0][0], runs[1][0], f"{name} {ref}")
            # Called (ci.yml by nightly.yml, checks.yml by ci.yml): a group of its own.
            caller = {"workflow": caller, "ref": "refs/heads/p27-x", "ref_type": "branch"}
            self.assertNotEqual(concurrency(name, {**caller, "run_id": "1"})[0],
                                concurrency(name, {**caller, "run_id": "2"})[0], name)
            # A new push to a pull request or work branch cancels the outdated run.
            for ref in ("refs/pull/7/merge", "refs/heads/p27-x"):
                runs = [concurrency(name, {"workflow": workflow, "ref": ref, "ref_type": "branch",
                                           "run_id": run_id}) for run_id in ("1", "2")]
                self.assertEqual(runs[0][0], runs[1][0], f"{name} {ref}")
                self.assertTrue(runs[1][1], f"{name} {ref}")

    def test_a_pipe_into_tee_keeps_the_status_of_the_command(self):
        # Without `shell:` a step runs `bash -e {0}` (no pipefail): `cmd | tee log` then ends
        # with tee's status and a failing cmd passes the step.
        for name in sorted(os.listdir(WORKFLOWS)):
            text = read(name)
            for step in re.split(r"(?m)^(?=\s+- (?:name|uses|run|if|id):)", text):
                if re.search(r"\|\s*tee\b", step):
                    self.assertTrue(
                        re.search(r"(?m)^\s+shell: bash\s*$", step) or "pipefail" in step,
                        f"{name}: {step.strip().splitlines()[0]}")
        # The check itself tells a bad step apart.
        bad = "      - name: x\n        run: cargo test | tee log\n"
        self.assertFalse(re.search(r"(?m)^\s+shell: bash\s*$", bad) or "pipefail" in bad)

    def test_the_filter_patterns(self):
        self.assertTrue(glob_regex("**.md").fullmatch("docs/a/b.md"))
        self.assertTrue(glob_regex("*.md").fullmatch("README.md"))
        self.assertFalse(glob_regex("*.md").fullmatch("docs/a.md"))
        self.assertTrue(glob_regex("docs/**").fullmatch("docs/plugins/x.toml"))


class FuzzBudget(unittest.TestCase):
    """A shard of fuzz targets never outruns its job: the time per target follows the count."""

    SCRIPT = os.path.join(ROOT, "ci", "fuzz-seconds.sh")

    def seconds(self, count, cores, budget, cap):
        run = subprocess.run([self.SCRIPT, str(count), str(cores), str(budget), str(cap)],
                             capture_output=True, text=True)
        return run.returncode, run.stdout.strip()

    def test_a_shard_fits_its_budget_however_many_targets_there_are(self):
        for count in (1, 4, 5, 20, 21, 81, 120):
            code, out = self.seconds(count, 4, 3600, 900)
            self.assertEqual(code, 0, count)
            rounds = -(-count // 4)
            self.assertLessEqual(rounds * int(out), 3600, count)
            self.assertLessEqual(int(out), 900, count)

    def test_the_cap_stays_when_the_budget_is_ample(self):
        self.assertEqual(self.seconds(21, 4, 3600, 120), (0, "120"))
        self.assertEqual(self.seconds(0, 4, 3600, 900), (0, "900"))

    def test_too_many_targets_for_the_budget_fail_loudly(self):
        self.assertEqual(self.seconds(1000, 4, 3600, 900)[0], 1)

    def test_the_workflow_fuzzes_with_the_budget_of_the_job(self):
        job_text = job(read("ci.yml"), "fuzz")
        budget = int(re.search(r"(?m)^      FUZZ_BUDGET: (\d+)$", job_text).group(1))
        minutes = int(re.search(r"(?m)^    timeout-minutes: (\d+)$", job_text).group(1))
        self.assertIn("ci/fuzz-seconds.sh", job_text)
        # What is left for the set-up, the cache and the crash report.
        self.assertGreaterEqual(minutes * 60 - budget, 15 * 60)
        # The shards split the targets as the script does (index modulo 4): the largest.
        targets = len(glob.glob(os.path.join(ROOT, "fuzz", "fuzz_targets", "*.rs")))
        largest = -(-targets // 4)
        code, out = self.seconds(largest, 4, budget, 900)
        self.assertEqual(code, 0, f"{targets} targets: {out}")


class CiLocal(unittest.TestCase):
    def test_its_temporary_folders_are_removed(self):
        with open(os.path.join(ROOT, "scripts", "ci-local.sh"), encoding="utf-8") as file:
            script = file.read()
        self.assertNotIn("$(newtmp)", script)
        start = script.index("tmp=()")
        end = script.index("\n", script.index("newtmp() {"))
        base = tempfile.mkdtemp()
        try:
            run = subprocess.run(
                ["bash", "-euo", "pipefail", "-c",
                 script[start:end] + '\nnewtmp; echo "$newtmp_dir"; newtmp; echo "$newtmp_dir"'],
                env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "TMPDIR": base},
                capture_output=True, text=True, check=True)
            made = run.stdout.split()
            self.assertEqual(len(set(made)), 2)
            self.assertTrue(all(path.startswith(base) for path in made), made)
            self.assertEqual(os.listdir(base), [])
        finally:
            shutil.rmtree(base)


if __name__ == "__main__":
    unittest.main()
