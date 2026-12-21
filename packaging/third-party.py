#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Generates THIRDPARTY.md: all dependencies in the Linux tree with version and license.

Run in the project directory: python3 packaging/third-party.py > THIRDPARTY.md
"""
import json
import subprocess


def run(*args):
    return subprocess.run(args, capture_output=True, text=True, check=True).stdout


meta = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked"))
tree = run(
    "cargo", "tree", "--locked", "--prefix", "none", "--edges", "normal,build",
    "--target", "x86_64-unknown-linux-gnu", "--format", "{p}",
)
used = set()
for line in tree.splitlines():
    parts = line.replace(" (*)", "").replace(" (proc-macro)", "").split()
    if len(parts) >= 2:
        used.add((parts[0], parts[1].lstrip("v")))

rows = sorted(
    (p["name"], p["version"], p.get("license") or "see source", p.get("repository") or "")
    for p in meta["packages"]
    if (p["name"], p["version"]) in used and p["name"] != "patina"
)

print("# Third-party software\n")
print("Patina is licensed under GPL-3.0-or-later (see `LICENSE`). It uses the following")
print("Rust crates under free licenses compatible with GPL-3.0. For crates with")
print("several licenses (\"OR\"), the freely selectable alternative applies; for")
print("`Apache-2.0 OR GPL-2.0-only`, Apache-2.0 is chosen.\n")
print("Three font families are bundled in `assets/fonts` (static TrueType files):\n")
print("- Inter (UI font; Regular, Medium, SemiBold), version 4.1, Copyright (c) 2016 The Inter")
print("  Project Authors, SIL Open Font License 1.1, see `assets/fonts/LICENSE-Inter.txt`.")
print("- JetBrains Mono (default terminal font; Regular, Bold, Italic, Bold Italic), version 2.304,")
print("  Copyright 2020 The JetBrains Mono Project Authors, SIL Open Font License 1.1, see")
print("  `assets/fonts/LICENSE-JetBrainsMono.txt`.")
print("- DejaVu Sans Mono (selectable terminal font), Bitstream Vera license, see")
print("  `assets/fonts/LICENSE-DejaVu.txt`.\n")
print("The logo (`assets/logo`) contains the \"Patina\" wordmark in Space Grotesk SemiBold")
print("(SIL Open Font License 1.1) as outlines; the font itself is not bundled.\n")
print("| Crate | Version | License |")
print("|-------|---------|--------|")
for name, version, lic, _repo in rows:
    print(f"| {name} | {version} | {lic} |")
