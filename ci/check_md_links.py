#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Relative links of Markdown files (README.md, docs/*.md) point to something that exists.

Arguments: the Markdown files to check. For every relative link (Markdown `[text](target)`,
images, and `href`/`src`/`srcset` of inline HTML such as the logo's <picture>) the target file
or folder must exist, and an anchor (`page.md#part`, `#part`) must be a heading of that page,
named the way GitHub names it. Links inside code (fenced blocks, `spans`) are not links; web
addresses (`https:`, `mailto:` and the like) are not checked.

Exit codes: 0 every link resolves; 1 a link is broken (each one printed); 2 bad arguments.
Python standard library only.
"""

import os
import re
import sys

FENCE = re.compile(r"^\s*(```|~~~)")
HEADING = re.compile(r"^(#{1,6})\s+(.*?)\s*#*\s*$")
MD_LINK = re.compile(r"!?\[(?:[^\]\\]|\\.)*\]\(\s*<?([^)\s>]+)>?(?:\s+\"[^\"]*\")?\s*\)")
HTML_ATTR = re.compile(r"\b(?:href|src|srcset)\s*=\s*(?:\"([^\"]+)\"|'([^']+)')")
HTML_ID = re.compile(r"<a\s+(?:[^>]*\s)?(?:id|name)\s*=\s*\"([^\"]+)\"")
CODE_SPAN = re.compile(r"(`+)(?:(?!\1).)+?\1")
SCHEME = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*:")


def slug(text):
    """The anchor GitHub gives a heading: lower case, punctuation dropped, spaces to dashes."""
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    text = re.sub(r"<[^>]+>", "", text)
    text = re.sub(r"[^\w\- ]", "", text.strip().lower())
    return text.replace(" ", "-")


def prose_lines(text):
    """(line number, line) outside fenced code blocks."""
    fenced = None
    for number, line in enumerate(text.split("\n"), 1):
        match = FENCE.match(line)
        if match:
            if fenced is None:
                fenced = match.group(1)
            elif match.group(1) == fenced:
                fenced = None
            continue
        if fenced is None:
            yield number, line


def anchors(text):
    """Every anchor of a page: its headings (repeats get -1, -2, ...) and <a id/name>."""
    found, seen = set(), {}
    for _, line in prose_lines(text):
        found.update(HTML_ID.findall(line))
        match = HEADING.match(line)
        if not match:
            continue
        base = slug(match.group(2))
        count = seen.get(base, 0)
        seen[base] = count + 1
        found.add(base if count == 0 else f"{base}-{count}")
    return found


def paragraphs(text):
    """(first line number, the lines joined by spaces) of each paragraph outside code: blank
    lines and fences end one, so a link whose text wraps onto the next line is still seen."""
    first, lines, last = None, [], None
    for number, line in prose_lines(text):
        if not line.strip() or (last is not None and number != last + 1):
            if lines:
                yield first, " ".join(lines)
            first, lines = None, []
        if line.strip():
            if first is None:
                first = number
            lines.append(line)
        last = number
    if lines:
        yield first, " ".join(lines)


def links(text):
    """(line number, target) of every link in the prose; a paragraph's links get its first line."""
    for number, line in paragraphs(text):
        line = CODE_SPAN.sub("", line)
        for target in MD_LINK.findall(line):
            yield number, target
        for double, single in HTML_ATTR.findall(line):
            value = double or single
            # srcset: "a.png 1x, b.png 2x"
            for candidate in value.split(","):
                parts = candidate.split()
                if parts:
                    yield number, parts[0]


def problems(path, cache=None):
    """The broken links of one file, as printable lines."""
    cache = {} if cache is None else cache

    def page_anchors(page):
        if page not in cache:
            with open(page, encoding="utf-8") as handle:
                cache[page] = anchors(handle.read())
        return cache[page]

    with open(path, encoding="utf-8") as handle:
        text = handle.read()
    out = []
    base = os.path.dirname(os.path.abspath(path))
    for number, target in links(text):
        if SCHEME.match(target) or target.startswith("//"):
            continue
        file_part, _, anchor = target.partition("#")
        if target.startswith("/"):
            out.append(f"{path}:{number}: absolute link {target!r} (use a relative one)")
            continue
        page = os.path.normpath(os.path.join(base, file_part)) if file_part else os.path.abspath(path)
        if not os.path.exists(page):
            out.append(f"{path}:{number}: {target!r}: no such file or folder")
            continue
        if anchor:
            if not page.endswith(".md") or os.path.isdir(page):
                out.append(f"{path}:{number}: {target!r}: an anchor on something not Markdown")
            elif anchor not in page_anchors(page):
                out.append(f"{path}:{number}: {target!r}: no heading #{anchor} there")
    return out


def main(argv, stdout, stderr):
    if len(argv) < 2:
        print("Usage: check_md_links.py <file.md>...", file=stderr)
        return 2
    cache, broken, count = {}, [], 0
    for path in argv[1:]:
        if not os.path.isfile(path):
            print(f"{path}: not a file", file=stderr)
            return 2
        count += 1
        broken += problems(path, cache)
    for line in broken:
        print(line, file=stdout)
    if broken:
        print(f"{len(broken)} broken link(s) in {count} file(s)", file=stderr)
        return 1
    print(f"All relative links of {count} file(s) resolve", file=stdout)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv, sys.stdout, sys.stderr))
