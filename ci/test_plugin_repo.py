# SPDX-License-Identifier: GPL-3.0-or-later
"""ci/plugin-repo.sh: builds a plugin repository from the raw examples with
`patina --plugin-tool`. Tested with a stand-in for patina that records its calls.
python3 -I -m unittest discover -s ci (standard library only)."""

import os
import shutil
import subprocess
import tempfile
import unittest

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
SCRIPT = os.path.join(ROOT, "ci", "plugin-repo.sh")

FAKE = """#!/bin/sh
# Records every call; `fingerprint` answers like the tool.
echo "$@" >> "$FAKE_LOG"
[ "$1" = "--plugin-tool" ] || exit 2
case $2 in
    fingerprint) echo "abcd 1234" ;;
    pack) printf 'package' > "$4" ;;
    index) printf '{}' > "$3/index.json" ;;
esac
"""


class PluginRepo(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp)
        self.raw = os.path.join(self.tmp, "raw")
        self.out = os.path.join(self.tmp, "out")
        self.log = os.path.join(self.tmp, "log")
        self.patina = os.path.join(self.tmp, "patina")
        with open(self.patina, "w", encoding="utf-8") as file:
            file.write(FAKE)
        os.chmod(self.patina, 0o755)

    def plugin(self, name, version="1.2.0", entry="plugin.wasm"):
        folder = os.path.join(self.raw, name)
        os.makedirs(folder)
        with open(os.path.join(folder, "plugin.toml"), "w", encoding="utf-8") as file:
            file.write(f'id = "{name}"\nversion = "{version}"\n')
        if entry:
            with open(os.path.join(folder, entry), "w", encoding="utf-8") as file:
                file.write("x")

    def run_script(self, *extra):
        env = {**os.environ, "FAKE_LOG": self.log, "GITHUB_SHA": "HEAD"}
        return subprocess.run(
            ["sh", SCRIPT, self.patina, self.raw, self.out, "k.key", "k.pub", *extra],
            cwd=ROOT, env=env, capture_output=True, text=True)

    def calls(self):
        with open(self.log, encoding="utf-8") as file:
            return [line.split() for line in file.read().splitlines()]

    def test_every_plugin_is_packed_signed_and_listed_and_the_fingerprint_is_checked(self):
        self.plugin("alpha")
        self.plugin("beta", "2.0.1", "main.lua")
        done = self.run_script()
        self.assertEqual(done.returncode, 0, done.stderr)
        calls = self.calls()
        packs = [c for c in calls if c[1] == "pack"]
        self.assertEqual([c[3:] for c in packs],
                         [[f"{self.out}/files/alpha-1.2.0.patina-plugin", "--key", "k.key"],
                          [f"{self.out}/files/beta-2.0.1.patina-plugin", "--key", "k.key"]])
        index = next(c for c in calls if c[1] == "index")
        self.assertEqual(index[2:6], [self.out, "--key", "k.key", "--name"])
        self.assertIn("--generated", index)
        # The last call checks the repository against the fingerprint of the public key.
        # (The stand-in writes the fingerprint with a space; a shell passes it as one word.)
        verify = next(c for c in calls if c[1] == "verify")
        self.assertEqual(verify[:3], ["--plugin-tool", "verify", self.out])
        self.assertEqual(verify[3], "--fingerprint")
        self.assertEqual(" ".join(verify[4:]), "abcd 1234")
        # Nothing of the old tool: no password, no --pub.
        self.assertFalse(any("--password-file" in c or "--pub" in c for c in calls))

    def test_a_plugin_without_its_code_or_manifest_or_version_stops_it(self):
        self.plugin("alpha", entry=None)
        done = self.run_script()
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("plugin.wasm or main.lua missing", done.stderr)

    def test_a_version_that_is_not_plain_stops_it(self):
        self.plugin("alpha", version="1.0.0-beta.1")
        done = self.run_script()
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("alpha has no plain version", done.stderr)

    def test_an_existing_output_folder_and_an_empty_raw_folder_stop_it(self):
        os.makedirs(self.raw)
        os.makedirs(self.out)
        done = self.run_script()
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("exists already", done.stderr)
        os.rmdir(self.out)
        done = self.run_script()
        self.assertNotEqual(done.returncode, 0)


if __name__ == "__main__":
    unittest.main()
