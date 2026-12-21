#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Erzeugt THIRDPARTY.md: alle Abhängigkeiten im Linux-Baum mit Version und Lizenz.

Aufruf im Projektordner: python3 packaging/third-party.py > THIRDPARTY.md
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
    (p["name"], p["version"], p.get("license") or "siehe Quelltext", p.get("repository") or "")
    for p in meta["packages"]
    if (p["name"], p["version"]) in used and p["name"] != "patina"
)

print("# Drittanbieter-Software\n")
print("Patina steht unter GPL-3.0-or-later (siehe `LICENSE`). Es verwendet die folgenden")
print("Rust-Crates unter freien, mit der GPL-3.0 verträglichen Lizenzen. Bei Crates mit")
print("mehreren Lizenzen („OR“) gilt die jeweils frei wählbare Alternative; für")
print("`Apache-2.0 OR GPL-2.0-only` wird Apache-2.0 gewählt.\n")
print("Mitgeliefert wird außerdem die Schrift DejaVu Sans Mono (Bitstream-Vera-Lizenz,")
print("siehe `assets/fonts/LIZENZ-DejaVu.txt`).\n")
print("Das Logo (`assets/logo`) enthält den Schriftzug „Patina“ in Space Grotesk SemiBold")
print("(SIL Open Font License 1.1) als Pfade; die Schrift selbst wird nicht mitgeliefert.\n")
print("| Crate | Version | Lizenz |")
print("|-------|---------|--------|")
for name, version, lic, _repo in rows:
    print(f"| {name} | {version} | {lic} |")
