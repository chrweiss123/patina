#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Sends queries to the terminal it runs in and records the answers (CI job `conformance`;
src/conformance/answers.rs holds the expected answers).

Usage: query.py <out.jsonl>

The terminal is put into raw mode. Each query is followed by a status report request
(DSR 5, `CSI 5 n`); its answer `CSI 0 n` marks the end of the query's answer, so a query the
terminal does not answer costs no time-out. One JSON line per query: its name, the answer as
hex and whether the end marker came within the time limit. Standard library only.
"""

import json
import os
import select
import sys
import termios
import time
import tty

# (name, query). Names are the cases of src/conformance/answers.rs.
QUERIES = [
    ("da1", "\x1b[c"),
    ("da2", "\x1b[>c"),
    ("dsr5", "\x1b[5n"),
    ("cpr", "\x1b[3;7H\x1b[6n"),
    ("decrqm-1", "\x1b[?1$p"),
    ("decrqm-7", "\x1b[?7$p"),
    ("decrqm-25", "\x1b[?25$p"),
    ("decrqm-1000", "\x1b[?1000$p"),
    ("decrqm-1004", "\x1b[?1004$p"),
    ("decrqm-1006", "\x1b[?1006$p"),
    ("decrqm-2004", "\x1b[?2004$p"),
    ("decrqm-2004-set", "\x1b[?2004h\x1b[?2004$p\x1b[?2004l"),
    ("decrqm-2026", "\x1b[?2026$p"),
    ("decrqm-unknown", "\x1b[?9999$p"),
    ("decrqm-ansi-4", "\x1b[4$p"),
    ("csi-14t", "\x1b[14t"),
    ("csi-18t", "\x1b[18t"),
    ("osc10", "\x1b]10;?\x1b\\"),
    ("osc11", "\x1b]11;?\x1b\\"),
    ("osc11-bel", "\x1b]11;?\x07"),
    ("osc12", "\x1b]12;?\x1b\\"),
    ("osc4-1", "\x1b]4;1;?\x1b\\"),
    ("osc52", "\x1b]52;c;?\x1b\\"),
    ("xtgettcap", "\x1bP+q544e\x1b\\"),
    ("xtversion", "\x1b[>0q"),
    ("decrqss", "\x1bP$qm\x1b\\"),
    ("decrqcra", "\x1b[1;1;1;1;1;1*y"),
    ("enq", "\x05"),
    ("xtwinops-resize", "\x1b[8;10;20t\x1b[18t"),
    ("xtwinops-move", "\x1b[3;10;10t\x1b[18t"),
    ("xtwinops-iconify", "\x1b[2t\x1b[18t"),
    ("xtwinops-maximise", "\x1b[9;1t\x1b[18t"),
    ("xtwinops-fullscreen", "\x1b[10;1t\x1b[18t"),
]

SENTINEL = b"\x1b[5n"
END = b"\x1b[0n"
LIMIT = 2.0


def ends_expected(query):
    """End markers that come back for `query`: one for the sentinel, one per DSR 5 in it."""
    return 1 + query.count(SENTINEL)


def strip_end(data):
    """`data` without its last end marker (the sentinel's answer)."""
    index = data.rfind(END)
    if index < 0:
        return data
    return data[:index] + data[index + len(END):]


def read_until(fd, ends, limit):
    """Reads from `fd` until `ends` end markers came; (data, whether they came in time)."""
    data = b""
    deadline = time.monotonic() + limit
    while data.count(END) < ends:
        left = deadline - time.monotonic()
        if left <= 0:
            return data, False
        ready, _, _ = select.select([fd], [], [], left)
        if ready:
            chunk = os.read(fd, 4096)
            if not chunk:
                return data, False
            data += chunk
    return data, True


def main(argv):
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    fd = sys.stdin.fileno()
    out = sys.stdout.fileno()
    old = termios.tcgetattr(fd)
    results = []
    try:
        tty.setraw(fd)
        for name, query in QUERIES:
            termios.tcflush(fd, termios.TCIFLUSH)
            raw = query.encode()
            os.write(out, raw + SENTINEL)
            data, complete = read_until(fd, ends_expected(raw), LIMIT)
            results.append({"q": name, "a": strip_end(data).hex(), "complete": complete})
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old)
        os.write(out, b"\r\n")
    with open(argv[1], "w", encoding="utf-8") as file:
        for result in results:
            file.write(json.dumps(result) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
