#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""The kitty keyboard protocol from a program's side (CI job `conformance`;
src/conformance/keyboard.rs holds the expected results).

Usage:
  keyprobe.py stack <out.jsonl>
      Pushes, pops and sets keyboard flags and asks for the active flags (`CSI ? u`) after
      each step. One JSON line per step: its name, the answer as hex and whether the status
      report after it came within the time limit.
  keyprobe.py keys <out.json> <tag> <setup-hex> <count>
      Sends the setup (hex: the pushes and sets the case needs), asks for the flags, prints
      "keyprobe ready <tag>" and records what the keys typed then send: until <count> bytes
      came (and a short while after that, for extra bytes) or nothing came for a while. Then
      pops every mode it pushed, prints "keyprobe done <tag>" and writes one JSON object.

The terminal is put into raw mode (no echo, no line editing, bytes as they come). Every
query is followed by a status report request (DSR 5, `CSI 5 n`) whose answer `CSI 0 n`
marks its end. Standard library only.
"""

import json
import os
import select
import sys
import termios
import time
import tty

SENTINEL = b"\x1b[5n"
END = b"\x1b[0n"
QUERY = b"\x1b[?u"
LIMIT = 5.0
# What every run ends with: pop whatever is left, and no flags without a stack entry either.
CLEANUP = b"\x1b[<999u\x1b[=0;1u"


def push(flags, times=1):
    return f"\x1b[>{flags}u" * times


def pop(count=1):
    return "\x1b[<u" if count == 1 else f"\x1b[<{count}u"


def set_flags(flags, how):
    """`how`: 1 replace, 2 add, 3 remove."""
    return f"\x1b[={flags};{how}u"


# (name, bytes sent before the query). The names are the cases of
# src/conformance/keyboard.rs. Every group leaves the stacks as it found them.
STEPS = [
    ("initial", ""),
    ("push-1", push(1)),
    ("push-8", push(8)),
    ("pop", pop()),
    ("push-31", push(31)),
    ("pop-2", pop(2)),
    ("set-replace", push(1) + set_flags(5, 1)),
    ("set-union", set_flags(2, 2)),
    ("set-difference", set_flags(1, 3)),
    ("set-pop", pop()),
    ("main-push-4", push(4)),
    ("alt-enter", "\x1b[?1049h"),
    ("alt-push-3", push(3)),
    ("alt-leave", "\x1b[?1049l"),
    ("main-pop", pop()),
    ("alt-pop", "\x1b[?1049h" + pop() + "\x1b[?1049l"),
    # The guard: 256 modes per screen, a push beyond is undone (src/kbd_guard.rs).
    ("guard-over-limit", push(1, 256) + push(2, 44)),
    ("guard-pop-255", pop(255)),
    ("guard-pop-1", pop()),
    ("guard-5000", push(4, 5000)),
    ("guard-pop-all", pop(9999)),
]


def flags_in(data):
    """The flags of the first `CSI ? flags u` in `data`, or None."""
    start = data.find(b"\x1b[?")
    while start >= 0:
        end = start + 3
        while end < len(data) and data[end : end + 1].isdigit():
            end += 1
        if end > start + 3 and data[end : end + 1] == b"u":
            return int(data[start + 3 : end])
        start = data.find(b"\x1b[?", start + 1)
    return None


def read_until_end(fd, limit):
    """Reads from `fd` until the end marker came; (data without it, whether it came)."""
    data = b""
    deadline = time.monotonic() + limit
    while END not in data:
        left = deadline - time.monotonic()
        if left <= 0:
            return data, False
        ready, _, _ = select.select([fd], [], [], left)
        if ready:
            chunk = os.read(fd, 4096)
            if not chunk:
                return data, False
            data += chunk
    index = data.find(END)
    return data[:index] + data[index + len(END) :], True


def ask(fd, out, before):
    """Sends `before`, the query and the sentinel; (answer, whether it was complete)."""
    termios.tcflush(fd, termios.TCIFLUSH)
    os.write(out, before + QUERY + SENTINEL)
    return read_until_end(fd, LIMIT)


def read_keys(fd, count, first, idle, extra):
    """Bytes from `fd`: until `count` came and then `extra` seconds more, or until nothing
    came for `first` seconds at the start or `idle` seconds later; (data, whether `count`
    bytes came)."""
    data = b""
    last = time.monotonic()
    while True:
        if len(data) >= count:
            wait = extra
        else:
            wait = (idle if data else first) - (time.monotonic() - last)
        if wait <= 0:
            return data, len(data) >= count
        ready, _, _ = select.select([fd], [], [], wait)
        if not ready:
            return data, len(data) >= count
        chunk = os.read(fd, 4096)
        if not chunk:
            return data, len(data) >= count
        data += chunk
        last = time.monotonic()


def stack(path, fd, out):
    results = []
    for name, before in STEPS:
        answer, complete = ask(fd, out, before.encode())
        results.append({"q": name, "a": answer.hex(), "complete": complete})
    with open(path, "w", encoding="utf-8") as file:
        for result in results:
            file.write(json.dumps(result) + "\n")


def keys(path, tag, setup, count, fd, out):
    answer, complete = ask(fd, out, setup)
    os.write(out, f"\r\nkeyprobe ready {tag}\r\n".encode())
    data, all_came = read_keys(fd, count, first=3 * LIMIT, idle=LIMIT, extra=0.5)
    os.write(out, CLEANUP + f"keyprobe done {tag}\r\n".encode())
    result = {
        "setup": answer.hex(),
        "setup_complete": complete,
        "keys": data.hex(),
        "complete": all_came,
    }
    with open(path, "w", encoding="utf-8") as file:
        file.write(json.dumps(result) + "\n")


def main(argv):
    if len(argv) == 3 and argv[1] == "stack":
        run = lambda fd, out: stack(argv[2], fd, out)  # noqa: E731
    elif len(argv) == 6 and argv[1] == "keys":
        setup = bytes.fromhex(argv[4])
        count = int(argv[5])
        run = lambda fd, out: keys(argv[2], argv[3], setup, count, fd, out)  # noqa: E731
    else:
        print(__doc__, file=sys.stderr)
        return 2
    fd = sys.stdin.fileno()
    out = sys.stdout.fileno()
    old = termios.tcgetattr(fd)
    try:
        tty.setraw(fd)
        run(fd, out)
    finally:
        os.write(out, CLEANUP)
        termios.tcsetattr(fd, termios.TCSADRAIN, old)
        os.write(out, b"\r\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
