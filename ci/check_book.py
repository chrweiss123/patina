#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Checks that the handbook (docs/, an mdBook) and its index agree.

Usage: check_book.py <docs dir>

- Every page `<docs dir>/*.md` other than README.md and SUMMARY.md is listed in SUMMARY.md (the
  book's table of contents) and linked from README.md (the index read on GitHub and offline).
- Every page SUMMARY.md names exists, is a top-level page of <docs dir> and is named only once;
  README.md is in it (the introduction).
- No link of a page leaves <docs dir> (`../README.md`): such a link works on GitHub but not in
  the book, which only holds <docs dir>. Use the address on GitHub instead.

Links inside code (fenced blocks, `spans`) do not count; web addresses are not checked here
(ci/check_md_links.py checks every relative link and anchor, ci/check_links.py the built book).
Prints each problem as "<file>:<line>: <why>". Exit codes: 0 no problem, 1 problems, 2 bad
arguments. Python standard library only.
"""

import os
import posixpath
import re
import sys

FENCE = re.compile(r"^\s*(```|~~~)")
MD_LINK = re.compile(r"!?\[(?:[^\]\\]|\\.)*\]\(\s*<?([^)\s>]+)>?(?:\s+\"[^\"]*\")?\s*\)")
CODE_SPAN = re.compile(r"(`+)(?:(?!\1).)+?\1")
SCHEME = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*:")
OWN_PAGES = ("README.md", "SUMMARY.md")


def links(text):
    """(line number, target) of every Markdown link outside code."""
    fenced = None
    for number, line in enumerate(text.split("\n"), 1):
        match = FENCE.match(line)
        if match:
            if fenced is None:
                fenced = match.group(1)
            elif match.group(1) == fenced:
                fenced = None
            continue
        if fenced is not None:
            continue
        for target in MD_LINK.findall(CODE_SPAN.sub("", line)):
            yield number, target


def local(target):
    """The file part of a link into the book, or None for web addresses and pure anchors."""
    if SCHEME.match(target) or target.startswith("//"):
        return None
    part = target.partition("#")[0]
    return posixpath.normpath(part) if part else None


def read(path):
    with open(path, encoding="utf-8") as handle:
        return handle.read()


def check(docs):
    """The problems of the book in <docs>, as printable lines."""
    out = []
    pages = sorted(
        name for name in os.listdir(docs)
        if name.endswith(".md") and os.path.isfile(os.path.join(docs, name))
    )
    for name in OWN_PAGES:
        if name not in pages:
            out.append(f"{os.path.join(docs, name)}:0: missing")
    if out:
        return out
    summary_path = os.path.join(docs, "SUMMARY.md")
    readme_path = os.path.join(docs, "README.md")

    listed = {}
    for number, target in links(read(summary_path)):
        page = local(target)
        if page is None:
            out.append(f"{summary_path}:{number}: {target!r}: not a page of the book")
            continue
        if page in listed:
            out.append(f"{summary_path}:{number}: {page} is listed twice (first in line {listed[page]})")
            continue
        listed[page] = number
        if "/" in page or page not in pages:
            out.append(f"{summary_path}:{number}: {page}: no such page in {docs}")
    if "README.md" not in listed:
        out.append(f"{summary_path}:0: README.md (the introduction) is not listed")

    linked = {local(target) for _, target in links(read(readme_path))}
    for page in pages:
        if page in OWN_PAGES:
            continue
        if page not in listed:
            out.append(f"{summary_path}:0: {page} is not listed")
        if page not in linked:
            out.append(f"{readme_path}:0: {page} is not linked")

    for page in pages:
        path = os.path.join(docs, page)
        for number, target in links(read(path)):
            part = local(target)
            if part is not None and (part.startswith("/") or part.split("/")[0] == ".."):
                out.append(f"{path}:{number}: {target!r} leaves the book (use the address on GitHub)")
    return out


def main(argv, stdout=sys.stdout, stderr=sys.stderr):
    if len(argv) != 2 or not os.path.isdir(argv[1]):
        print("Usage: check_book.py <docs dir>", file=stderr)
        return 2
    found = check(argv[1])
    for line in found:
        print(line, file=stdout)
    if found:
        print(f"{len(found)} problem(s) in the handbook", file=stderr)
        return 1
    print("The handbook lists and links every page.", file=stdout)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
