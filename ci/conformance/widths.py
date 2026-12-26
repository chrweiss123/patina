#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Compares the cursor advance of characters in the terminal it runs in with glibc's
`wcswidth` (CI job `conformance`; src/conformance/widths.rs reads the result).

Usage: widths.py <out.jsonl>

For each sample the line is cleared, the sample printed at the first column and the cursor
position asked for (CPR); the column it reports minus one is the advance. glibc is called
through ctypes under the C.UTF-8 locale. One JSON line per sample: name, code points, advance,
glibc's width (-1: glibc takes a character for unprintable). Standard library only.
"""

import ctypes
import json
import os
import re
import select
import sys
import termios
import time
import tty

# (name, text). Names are the cases of src/conformance/widths.rs and deviations.rs.
SAMPLES = [
    ("ascii", "A"),
    ("latin1", "\u00e9"),
    ("combining", "e\u0301"),
    ("cjk", "\u4e2d"),
    ("hangul", "\uac00"),
    ("jamo-lead", "\u1100"),
    ("jamo-vowel", "\u1100\u1161"),
    ("fullwidth", "\uff21"),
    ("box-drawing", "\u2500"),
    ("ambiguous-greek", "\u03b1"),
    ("emoji", "\U0001f600"),
    ("emoji-text-default", "\u2764"),
    ("emoji-vs16", "\u2764\ufe0f"),
    ("zwj-family", "\U0001f468\u200d\U0001f469\u200d\U0001f467"),
    ("regional-indicators", "\U0001f1e9\U0001f1ea"),
    ("private-use", "\ue000"),
    ("soft-hyphen", "\u00ad"),
    ("zero-width-space", "\u200b"),
    ("unicode-15-emoji", "\U0001fae8"),
    ("unicode-16-emoji", "\U0001fae9"),
]

CPR = re.compile(rb"\x1b\[(\d+);(\d+)R")
LIMIT = 2.0
LC_ALL = 6  # glibc


def code_points(text):
    return " ".join(f"U+{ord(c):04X}" for c in text)


def advance_of(answer):
    """The advance from a CPR answer after printing at column 1, None without one."""
    match = CPR.search(answer)
    if not match:
        return None
    return int(match.group(2)) - 1


def glibc_width():
    """glibc's `wcswidth` under C.UTF-8 as a function of a string."""
    libc = ctypes.CDLL("libc.so.6")
    libc.setlocale.restype = ctypes.c_char_p
    libc.setlocale.argtypes = [ctypes.c_int, ctypes.c_char_p]
    if not libc.setlocale(LC_ALL, b"C.UTF-8"):
        raise SystemExit("the locale C.UTF-8 is missing")
    libc.wcswidth.restype = ctypes.c_int
    libc.wcswidth.argtypes = [ctypes.c_wchar_p, ctypes.c_size_t]
    return lambda text: libc.wcswidth(text, len(text))


def read_cpr(fd, limit):
    data = b""
    deadline = time.monotonic() + limit
    while not CPR.search(data):
        left = deadline - time.monotonic()
        if left <= 0:
            break
        ready, _, _ = select.select([fd], [], [], left)
        if ready:
            chunk = os.read(fd, 4096)
            if not chunk:
                break
            data += chunk
    return data


def main(argv):
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    width = glibc_width()
    fd = sys.stdin.fileno()
    out = sys.stdout.fileno()
    old = termios.tcgetattr(fd)
    results = []
    try:
        tty.setraw(fd)
        for name, text in SAMPLES:
            termios.tcflush(fd, termios.TCIFLUSH)
            os.write(out, b"\r\x1b[K" + text.encode() + b"\x1b[6n")
            results.append({
                "name": name,
                "text": code_points(text),
                "advance": advance_of(read_cpr(fd, LIMIT)),
                "wcwidth": width(text),
            })
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old)
        os.write(out, b"\r\x1b[K\r\n")
    with open(argv[1], "w", encoding="utf-8") as file:
        for result in results:
            file.write(json.dumps(result) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
