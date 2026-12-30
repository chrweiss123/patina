#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Performance of Patina release binaries, compared with each other (CI job `perf`).

Every binary runs in the same headless sway (software rendering: pixman in sway, tiny-skia in
Patina), each run with fresh temporary HOME and XDG folders, in a 1200x800 window. A run measures:

  start_ms        exec until sway reports the new window (Wayland maps it with its first frame)
  idle_cpu_s20    CPU seconds over 20 s of doing nothing (after 5 s to settle)
  rss_idle_mib    resident memory then; rss_idle_anon_mib / rss_idle_file_mib its heap, stacks
                  and written pages (relocated data of the binary included) / pages mapped from
                  files (the binary's code, fonts, libraries), idle_threads the thread count
  flood_wall_s    `seq 1 2000000` (13.9 MB, 2 M lines) in the shell until the title printed right
                  after it reaches sway (the title is set only after every byte before it was
                  parsed and drawn)
  flood_cpu_s     CPU seconds of the process meanwhile; flood_ui_cpu_s the main (UI) thread,
                  flood_pty_cpu_s the terminal reader threads ("PTY reader")
  rss_flood_mib   resident memory after the flood, hwm_mib the highest
  pane_full_mib   heap and stacks after the flood minus before it: one pane with a full
                  scrollback (10 000 lines, the default, of about 140 columns)
  cat_wall_s      `cat` of a generated 64 MiB text (words, SGR colours, wide characters, tabs,
                  box drawing; see big_text), measured like the flood
  yes_wall_s      `yes | head -n 5000000` (10 MB, 5 M short lines: line feed bound)
  key_ms_median   input latency: `wtype a` into the window until the title the shell prints when
  key_ms_p90      it read the key reaches sway (the title goes out with the next frame); 30
                  presses after 3 warm-up ones, 50 ms apart; the start of `wtype` is included
                  (the same for every binary). No wtype: no latency numbers, a warning.
Per phase (cat, yes) also <phase>_cpu_s, <phase>_ui_cpu_s and <phase>_pty_cpu_s (perf.jsonl only).

Targets (TARGETS; the branch's best round must stay at or below them, else the job fails):
start_ms 150, idle_cpu_s20 0.10, rss_idle_mib 80, flood_wall_s 2.0, cat_wall_s 8.0,
yes_wall_s 6.0, key_ms_median 40, key_ms_p90 80, pane_full_mib 48.

Meter runs (only for binaries named with --meter) measure start and idle with the performance
meter at 2 s and 0.5 s. Binaries run interleaved, round by round; the best round of each binary
is compared (see best()).
The branch is checked against the --gate binary (warnings and failures) and the --warn-only
ones (warnings only), with the thresholds in THRESHOLDS.
--profile DIR records each output phase with `perf record` (job perf-profile).

--render-check (step "Render check" of the job): the --branch binary only, without ICED_BACKEND
and with PATINA_LOG=info, must fall back to software rendering when wgpu finds no adapter
(WGPU_BACKEND=metal), draw in software when the setting asks for it, draw in software once after
a start that drew nothing (a run marker with "drawn 0") and mark its own first picture, end
cleanly on SIGTERM (no marker left), and leave the marker and recovery.json behind when killed.

Locally (any binary, also a debug build): python3 -I ci/perf.py --binary dbg=target/debug/patina
--rounds 1. Only temporary folders are used; nothing outside them is read or written.
Python standard library only.
"""

import argparse
import hashlib
import json
import os
import queue
import random
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time

TICKS = os.sysconf("SC_CLK_TCK")
# The file of Patina 3.0 that says the folders are its own (FIRST_START_MARKER in src/first_start.rs).
FIRST_START_MARKER = "format-3"
MARKER = "PATINA-PERF-DONE"
LINES = 2_000_000
YES_LINES = 5_000_000
BIG_BYTES = 64 << 20
SETTLE_S = 5
IDLE_S = 20
MAP_TIMEOUT_S = 15
PHASE_TIMEOUT_S = 180
# Input latency: presses measured, warm-up presses dropped before them, the pause between two;
# a press without an answer is repeated (at most LAT_TRIES times) and not measured.
PRESSES = 30
WARM_PRESSES = 3
PRESS_GAP_S = 0.05
LAT_TIMEOUT_S = 2
LAT_TRIES = 3

# metric: (warn if worse by %, fail if worse by %, and at least this much worse)
THRESHOLDS = {
    "start_ms": (15, 40, 40.0),
    "idle_cpu_s20": (20, 50, 0.10),
    "flood_wall_s": (10, 25, 0.25),
    "flood_cpu_s": (10, 25, 0.5),
    "rss_idle_mib": (10, 25, 15.0),
    "rss_flood_mib": (10, 25, 20.0),
    "cat_wall_s": (10, 25, 0.3),
    "yes_wall_s": (10, 25, 0.3),
    "key_ms_median": (20, 50, 5.0),
    "pane_full_mib": (10, 25, 4.0),
}
# Absolute ceilings for the branch's best round (see the module docs); above one the job fails.
TARGETS = {
    "start_ms": 150,
    "idle_cpu_s20": 0.10,
    "rss_idle_mib": 80,
    "flood_wall_s": 2.0,
    "cat_wall_s": 8.0,
    "yes_wall_s": 6.0,
    "key_ms_median": 40,
    "key_ms_p90": 80,
    "pane_full_mib": 48,
}
# The meter's own cost (idle with the meter minus idle without), CPU seconds per 20 s:
# (warn above, fail above).
METER_LIMITS = {"idle_cpu_s20_meter2000": (0.10, 1.0), "idle_cpu_s20_meter500": (0.40, 2.0)}
COLUMNS = [
    "start_ms", "idle_cpu_s20", "rss_idle_mib", "flood_wall_s", "flood_cpu_s",
    "flood_ui_cpu_s", "flood_pty_cpu_s", "rss_flood_mib", "hwm_mib", "pane_full_mib",
    "cat_wall_s", "yes_wall_s", "key_ms_median", "key_ms_p90",
    "idle_cpu_s20_meter2000", "idle_cpu_s20_meter500",
    "rss_idle_anon_mib", "rss_idle_file_mib", "idle_threads",
]

# The shell of every run: one phase per line written into the FIFO "go" ("<phase> <arg>"), each
# ended by a title with the phase's name. Everything happens in the shell, so old releases are
# measured the same way. `lat` reads single key presses in raw mode and answers each with a
# title (LAT-0- when it is ready for the first one).
PHASES_SH = """#!/bin/sh
while read cmd arg < "$PERF_DIR/go"; do
  date +%s%N > "$PERF_DIR/t0"
  case "$cmd" in
    seq) seq 1 {lines} ;;
    cat) cat "$PERF_BIG" ;;
    yes) yes | head -n {yes_lines} ;;
    lat) stty raw -echo; i=0
         printf '\\033]2;LAT-0-\\007'
         while [ "$i" -lt "$arg" ]; do
           dd bs=1 count=1 of=/dev/null 2>/dev/null; i=$((i+1)); printf '\\033]2;LAT-%d-\\007' "$i"
         done
         # Patina shows the latest title of a frame only: without the pause the last LAT title
         # and the end title below would reach sway as one.
         sleep 0.5; stty sane ;;
  esac
  printf '\\033]2;{marker}-%s\\007' "$cmd"
done
"""


def private_dir(parent=None, prefix="patina-perf-"):
    path = tempfile.mkdtemp(prefix=prefix, dir=parent)
    os.chmod(path, 0o700)
    return path


def short_dir():
    """A new private folder with a short path: socket paths must fit into 108 bytes."""
    base = tempfile.gettempdir()
    for _ in range(100):
        path = os.path.join(base, "pp" + os.urandom(2).hex())
        try:
            os.mkdir(path, 0o700)
            return path
        except FileExistsError:
            continue
    raise RuntimeError("no free temporary folder name")


WORDS = ("patina", "terminal", "pane", "the", "of", "output", "scrollback", "x", "grid",
         "render", "frame", "glyph", "42", "0x1f", "/usr/bin/env", "--help", "cargo", "café")
CJK = "漢字表示幅広文字端末画面"
BOX = "─│┼┌┐└┘├┤"


def big_text(path, size=BIG_BYTES, seed=1):
    """Writes at least `size` bytes (and at most one line more) of deterministic text lines of 20
    to 200 characters into `path`: ~70 % plain words, ~15 % with SGR colour runs (8, 256 and
    true colours), ~10 % with wide CJK characters, ~5 % with tabs and box drawing."""
    rng = random.Random(seed)
    written = 0
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        chunk = []
        while written < size:
            width = rng.randint(20, 200)
            kind = rng.random()
            parts = []
            length = 0
            while length < width:
                if kind < 0.70:
                    word = shown = rng.choice(WORDS)
                elif kind < 0.85:
                    shown = rng.choice(WORDS)
                    pick = rng.randrange(3)
                    if pick == 0:
                        start = f"\033[3{rng.randrange(8)}m"
                    elif pick == 1:
                        start = f"\033[38;5;{rng.randrange(256)}m"
                    else:
                        start = (f"\033[38;2;{rng.randrange(256)};{rng.randrange(256)};"
                                 f"{rng.randrange(256)}m")
                    word = start + shown + "\033[0m"
                elif kind < 0.95:
                    # Two columns each.
                    word = shown = "".join(rng.choice(CJK) for _ in range(rng.randint(1, 6)))
                    length += len(shown)
                else:
                    word = shown = rng.choice(("\t", BOX * rng.randint(1, 3), rng.choice(WORDS)))
                length += len(shown) + 1
                parts.append(word)
            line = " ".join(parts) + "\n"
            chunk.append(line)
            written += len(line.encode("utf-8"))
            if len(chunk) >= 4096:
                f.write("".join(chunk))
                chunk = []
        f.write("".join(chunk))
    return written


def big_file(folder):
    """The text of the cat phase, made once per run of this script in `folder` (private)."""
    path = os.path.join(folder, "big.txt")
    big_text(path)
    return path


def file_digest(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


class Sway:
    """One headless sway for all runs; its window events go into a queue."""

    def __init__(self):
        self.dir = short_dir()
        self.run = self.dir
        config = os.path.join(self.dir, "sway.conf")
        with open(config, "w") as f:
            f.write("output HEADLESS-1 resolution 1200x800\ndefault_border none\nxwayland disable\n")
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": self.dir,
            "XDG_RUNTIME_DIR": self.run,
            "WLR_BACKENDS": "headless",
            "WLR_LIBINPUT_NO_DEVICES": "1",
            "WLR_RENDERER": "pixman",
            "LANG": "C.UTF-8",
        }
        self.log = open(os.path.join(self.dir, "sway.log"), "w")
        self.proc = subprocess.Popen(["sway", "-c", config], env=env, stdout=self.log,
                                     stderr=subprocess.STDOUT, start_new_session=True)
        self.display = self.socket = None
        until = time.monotonic() + 15
        while time.monotonic() < until and not (self.display and self.socket):
            for name in os.listdir(self.run):
                path = os.path.join(self.run, name)
                if name.startswith("wayland-") and not name.endswith(".lock"):
                    self.display = path
                elif name.startswith("sway-ipc.") and name.endswith(".sock"):
                    self.socket = path
            time.sleep(0.1)
        if not (self.display and self.socket):
            self.log.flush()
            with open(self.log.name) as f:
                tail = f.read()[-2000:]
            self.stop()
            raise RuntimeError("sway did not start:\n" + tail)
        self.events = queue.Queue()
        self.watch = subprocess.Popen(
            ["swaymsg", "-s", self.socket, "-r", "-m", "-t", "subscribe", '["window"]'],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        threading.Thread(target=self._read, daemon=True).start()
        # A virtual keyboard that stays for the whole run (wtype only sleeping): without it the
        # seat has no keyboard between two key presses, and a press can reach a window before
        # it has taken the keyboard that just appeared (the press is lost).
        self.keyboard = None
        wtype = shutil.which("wtype")
        if wtype is not None:
            self.keyboard = subprocess.Popen(
                [wtype, "-s", "86400000"],
                env={"PATH": env["PATH"], "WAYLAND_DISPLAY": self.display,
                     "XDG_RUNTIME_DIR": self.run},
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(0.5)

    def _read(self):
        decoder = json.JSONDecoder()
        buffer = ""
        for line in self.watch.stdout:
            buffer += line
            while True:
                buffer = buffer.lstrip()
                try:
                    event, end = decoder.raw_decode(buffer)
                except ValueError:
                    break
                buffer = buffer[end:]
                box = event.get("container") or {}
                self.events.put((time.time_ns(), event.get("change"), box.get("pid"),
                                 box.get("name") or ""))

    def drain(self):
        while not self.events.empty():
            self.events.get_nowait()

    def wait(self, pid, test, timeout):
        """The time (ns) of the first window event of `pid` that `test(change, name)` accepts."""
        until = time.monotonic() + timeout
        while True:
            left = until - time.monotonic()
            if left <= 0:
                return None
            try:
                at, change, event_pid, name = self.events.get(timeout=left)
            except queue.Empty:
                return None
            if event_pid == pid and test(change, name):
                return at

    def stop(self):
        for proc in (getattr(self, "keyboard", None), getattr(self, "watch", None), self.proc):
            if proc and proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(5)
                except subprocess.TimeoutExpired:
                    proc.kill()
        self.log.close()
        shutil.rmtree(self.dir, ignore_errors=True)


def cpu_ticks(path):
    """utime + stime of a /proc/.../stat file (fields after the name in brackets)."""
    try:
        with open(path) as f:
            fields = f.read().rsplit(")", 1)[1].split()
        return int(fields[11]) + int(fields[12])
    except (OSError, IndexError, ValueError):
        return 0


def threads(pid):
    """CPU ticks per thread: {tid: (name, ticks)}."""
    out = {}
    base = f"/proc/{pid}/task"
    try:
        tids = os.listdir(base)
    except OSError:
        return out
    for tid in tids:
        try:
            with open(f"{base}/{tid}/comm") as f:
                name = f.read().strip()
        except OSError:
            continue
        out[tid] = (name, cpu_ticks(f"{base}/{tid}/stat"))
    return out


def status(pid):
    """VmRSS, VmHWM, RssAnon, RssFile (MiB) and Threads of /proc/<pid>/status."""
    values = {}
    try:
        with open(f"/proc/{pid}/status") as f:
            for line in f:
                key, _, rest = line.partition(":")
                if key in ("VmRSS", "VmHWM", "RssAnon", "RssFile"):
                    values[key] = round(int(rest.split()[0]) / 1024, 1)
                elif key == "Threads":
                    values[key] = int(rest.split()[0])
    except (OSError, ValueError):
        pass
    return values


def version_of(binary):
    out = subprocess.run([binary, "--version"], capture_output=True, text=True, timeout=10)
    return out.stdout.split()[-1] if out.stdout.split() else "0.0.0"


def setup(work, binary, meter_ms, extra_config=""):
    dirs = {}
    for name in ("home", "config", "state", "data", "cache"):
        dirs[name] = private_dir(work, name + "-")
    dirs["run"] = short_dir()
    os.makedirs(os.path.join(dirs["config"], "patina"), mode=0o700)
    plain = '[general]\nlanguage = "en"\ncheck_updates = false\nrestore_session = false\n'
    if meter_ms:
        plain += f"\n[meter]\nenabled = true\ninterval_ms = {meter_ms}\n"
    plain += extra_config
    folder = os.path.join(dirs["config"], "patina")
    # Releases before 3.0 read the plain values from config.toml, 3.0 from settings.toml (and
    # strips them from config.toml): both files get them.
    for name, text in (("config.toml", "version = 1\n\n" + plain), ("settings.toml", plain)):
        with open(os.path.join(folder, name), "w") as f:
            f.write(text)
    # The marker of Patina 3.0 (src/first_start.rs): without it the first start renames these
    # folders aside, and the config, the run marker and the last seen version are gone. Older
    # releases ignore the file.
    first_start = os.path.join(folder, FIRST_START_MARKER)
    with open(first_start, "w") as f:
        f.write("ci/perf.py: the folders are those of this run\n")
    os.chmod(first_start, 0o600)
    state = os.path.join(dirs["state"], "patina")
    os.makedirs(state, mode=0o700)
    seen = os.path.join(state, "last-seen-version")
    with open(seen, "w") as f:
        f.write(version_of(binary) + "\n")
    os.chmod(seen, 0o600)
    shell = os.path.join(work, "phases.sh")
    with open(shell, "w") as f:
        f.write(PHASES_SH.format(lines=LINES, yes_lines=YES_LINES, marker=MARKER))
    os.chmod(shell, 0o700)
    os.mkfifo(os.path.join(work, "go"), 0o600)
    return dirs, shell


def patina_env(sway, dirs, work, shell):
    """The environment of a Patina run: the folders of `setup`, the sway display, the phase
    shell and its folder."""
    return {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": dirs["home"],
        "XDG_CONFIG_HOME": dirs["config"],
        "XDG_STATE_HOME": dirs["state"],
        "XDG_DATA_HOME": dirs["data"],
        "XDG_CACHE_HOME": dirs["cache"],
        # A runtime folder of its own (single instance sockets); sway by absolute path.
        "XDG_RUNTIME_DIR": dirs["run"],
        "WAYLAND_DISPLAY": sway.display,
        "PATINA_NO_UPDATE": "1",
        "LANG": "C.UTF-8",
        "SHELL": shell,
        "PERF_DIR": work,
    }


def run_once(sway, binary, meter_ms=None, big=None, profile=None):
    """One run of `binary`; the measurements, or an "error". `big`: the file the cat phase
    shows; `profile`: a folder for `perf record` data of the output phases."""
    work = private_dir(prefix="patina-run-")
    result = {}
    proc = None
    dirs = None
    try:
        dirs, shell = setup(work, binary, meter_ms)
        env = patina_env(sway, dirs, work, shell)
        env.update({"ICED_BACKEND": "tiny-skia", "PERF_BIG": big or os.devnull})
        sway.drain()
        started = time.time_ns()
        with open(os.path.join(work, "patina.log"), "w") as log:
            proc = subprocess.Popen([os.path.abspath(binary)], env=env, cwd=dirs["home"],
                                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        mapped = sway.wait(proc.pid, lambda change, _: change == "new", MAP_TIMEOUT_S)
        if mapped is None:
            raise RuntimeError(f"no window within {MAP_TIMEOUT_S} s")
        start_ms = round((mapped - started) / 1e6, 1)
        result["start_ms_meter" if meter_ms else "start_ms"] = start_ms
        time.sleep(SETTLE_S)
        before = cpu_ticks(f"/proc/{proc.pid}/stat")
        time.sleep(IDLE_S)
        idle = round((cpu_ticks(f"/proc/{proc.pid}/stat") - before) / TICKS, 2)
        if meter_ms:
            result[f"idle_cpu_s20_meter{meter_ms}"] = idle
            return result
        result["idle_cpu_s20"] = idle
        idle_status = status(proc.pid)
        result["rss_idle_mib"] = idle_status.get("VmRSS", 0)
        result["rss_idle_anon_mib"] = idle_status.get("RssAnon", 0)
        result["rss_idle_file_mib"] = idle_status.get("RssFile", 0)
        result["idle_threads"] = idle_status.get("Threads", 0)
        result.update(phase(sway, proc, work, "seq", key="flood", profile=profile))
        flood_status = status(proc.pid)
        result["rss_flood_mib"] = flood_status.get("VmRSS", 0)
        result["hwm_mib"] = flood_status.get("VmHWM", 0)
        result["rss_flood_anon_mib"] = flood_status.get("RssAnon", 0)
        result["pane_full_mib"] = round(
            result["rss_flood_anon_mib"] - result["rss_idle_anon_mib"], 1)
        result.update(phase(sway, proc, work, "cat", profile=profile))
        result.update(phase(sway, proc, work, "yes", profile=profile))
        result.update(latency(sway, proc, work))
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        result["error"] = str(error)
        try:
            with open(os.path.join(work, "patina.log")) as f:
                result["log_tail"] = f.read()[-2000:]
        except OSError:
            pass
    finally:
        if proc is not None:
            stop(proc)
        if dirs:
            shutil.rmtree(dirs["run"], ignore_errors=True)
        shutil.rmtree(work, ignore_errors=True)
    return result


def send(work, line):
    """Writes one phase line into the FIFO the shell reads (waits until it reads)."""
    go = os.path.join(work, "go")
    until = time.monotonic() + 10
    while True:
        try:
            fd = os.open(go, os.O_WRONLY | os.O_NONBLOCK)
            break
        except OSError:
            if time.monotonic() > until:
                raise RuntimeError("the shell never waited for the next phase")
            time.sleep(0.05)
    try:
        os.write(fd, line.encode() + b"\n")
    finally:
        os.close(fd)


def phase_keys(key):
    """The result keys of an output phase."""
    return {name: f"{key}_{name}" for name in ("wall_s", "cpu_s", "ui_cpu_s", "pty_cpu_s")}


def title_is(text):
    return lambda change, name: change == "title" and text in name


def phase(sway, proc, work, cmd, key=None, profile=None):
    """Runs the output phase `cmd` in the shell; its wall time (from the shell's start mark to
    the title after it reaching sway) and CPU seconds: all, the main (UI) thread, the terminal
    reader threads. `key` names the results (default: `cmd`)."""
    keys = phase_keys(key or cmd)
    tasks_before = threads(proc.pid)
    total_before = cpu_ticks(f"/proc/{proc.pid}/stat")
    recorder = None
    if profile:
        recorder = subprocess.Popen(
            ["perf", "record", "-g", "-F", "499", "-p", str(proc.pid),
             "-o", os.path.join(profile, f"{cmd}.data")],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(0.5)
    try:
        send(work, cmd)
        done = sway.wait(proc.pid, title_is(f"{MARKER}-{cmd}"), PHASE_TIMEOUT_S)
    finally:
        if recorder is not None:
            recorder.send_signal(signal.SIGINT)
            try:
                recorder.wait(30)
            except subprocess.TimeoutExpired:
                recorder.kill()
                recorder.wait()
    if done is None:
        raise RuntimeError(f"the {cmd} phase did not finish within {PHASE_TIMEOUT_S} s")
    with open(os.path.join(work, "t0")) as f:
        t0 = int(f.read().strip())
    tasks_after = threads(proc.pid)

    def delta(pick):
        return round(sum(ticks - tasks_before.get(tid, (name, 0))[1]
                         for tid, (name, ticks) in tasks_after.items()
                         if pick(tid, name)) / TICKS, 2)

    return {
        keys["wall_s"]: round((done - t0) / 1e9, 3),
        keys["cpu_s"]: round((cpu_ticks(f"/proc/{proc.pid}/stat") - total_before) / TICKS, 2),
        keys["ui_cpu_s"]: delta(lambda tid, _: tid == str(proc.pid)),
        keys["pty_cpu_s"]: delta(lambda _, name: name.startswith("PTY")),
    }


def percentiles(values):
    """(median, 90th percentile) of the latencies `values` (ms), rounded."""
    if not values:
        return None, None
    median = statistics.median(values)
    p90 = statistics.quantiles(values, n=10)[8] if len(values) > 1 else values[0]
    return round(median, 1), round(p90, 1)


def latency(sway, proc, work, presses=PRESSES, warm=WARM_PRESSES):
    """Key presses into the window (wtype) until the shell's answer reaches sway as a title:
    {key_ms_median, key_ms_p90, key_lost}, or a "note" when that cannot be measured (no wtype,
    presses without an answer); a missing tool must never fail an old release's run. A press
    that got no answer is typed again and not measured (`key_lost` counts them)."""
    wtype = shutil.which("wtype")
    if wtype is None:
        return {"note": "latency: wtype is not installed"}
    env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "WAYLAND_DISPLAY": sway.display,
           "XDG_RUNTIME_DIR": sway.run}
    total = presses + warm
    send(work, f"lat {total}")
    if sway.wait(proc.pid, title_is("LAT-0-"), LAT_TIMEOUT_S * 3) is None:
        return {"note": "latency: the shell did not get ready for key presses"}
    times = []
    lost = 0
    retried = False
    for i in range(1, total + 1):
        for attempt in range(LAT_TRIES):
            start = time.time_ns()
            try:
                subprocess.run([wtype, "a"], env=env, timeout=LAT_TIMEOUT_S * 2, check=False,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            except subprocess.TimeoutExpired:
                return {"note": f"latency: wtype hung at press {i}"}
            seen = sway.wait(proc.pid, title_is(f"LAT-{i}-"), LAT_TIMEOUT_S)
            if seen is not None:
                break
            lost += 1
        else:
            return {"note": f"latency: press {i} got no answer in {LAT_TRIES} tries"}
        # After a repeated press the shell may have an extra key: the next answer is no
        # measurement either.
        if i > warm and attempt == 0 and not retried:
            times.append((seen - start) / 1e6)
        retried = attempt > 0
        time.sleep(PRESS_GAP_S)
    if sway.wait(proc.pid, title_is(f"{MARKER}-lat"), LAT_TIMEOUT_S * 3) is None:
        return {"note": "latency: the shell did not leave raw mode"}
    median, p90 = percentiles(times)
    return {"key_ms_median": median, "key_ms_p90": p90, "key_lost": lost}


def stop(proc):
    for sig, wait in ((signal.SIGTERM, 5), (signal.SIGKILL, 5)):
        if proc.poll() is not None:
            return
        try:
            os.killpg(proc.pid, sig)
        except ProcessLookupError:
            return
        try:
            proc.wait(wait)
        except subprocess.TimeoutExpired:
            pass


RENDER_WAIT_S = 30
# How long a render-check run stays up before it is ended: the run marker says "drawn 1" after
# the first picture and 3 s, at the next housekeeping tick (every 3 s).
RENDER_UP_S = 8
SOFTWARE_LOG = "renderer: software (tiny-skia): "


def parse_marker(text):
    """{"pid", "started", "drawn"} of a run marker text (see src/recovery.rs), or None."""
    lines = text.splitlines()
    if not lines or lines[0].strip() != "patina-running 1":
        return None
    values = {}
    for line in lines[1:]:
        key, _, value = line.strip().partition(" ")
        if key in ("pid", "started", "drawn") and value.isdigit():
            values[key] = int(value)
    if len(values) != 3 or values["drawn"] not in (0, 1):
        return None
    return values


def read_text(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read()
    except OSError:
        return None


def wait_for_text(path, text, timeout):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if text in (read_text(path) or ""):
            return True
        time.sleep(0.2)
    return False


def render_case(sway, binary, case):
    """One render-check run of `binary` (see RENDER_CASES); a list of problems (empty: ok)."""
    work = private_dir(prefix="patina-render-")
    proc = None
    dirs = None
    problems = []
    try:
        dirs, shell = setup(work, binary, None, case.get("config", ""))
        state = os.path.join(dirs["state"], "patina")
        marker_path = os.path.join(state, "running")
        if case.get("marker") is not None:
            with open(marker_path, "w") as f:
                f.write(case["marker"])
            os.chmod(marker_path, 0o600)
        env = patina_env(sway, dirs, work, shell)
        env["PATINA_LOG"] = "info"
        env.update(case.get("env", {}))
        sway.drain()
        with open(os.path.join(work, "out.log"), "w") as out:
            proc = subprocess.Popen([os.path.abspath(binary)], env=env, cwd=dirs["home"],
                                    stdout=out, stderr=subprocess.STDOUT, start_new_session=True)
        if sway.wait(proc.pid, lambda change, _: change == "new", RENDER_WAIT_S) is None:
            return [f"no window within {RENDER_WAIT_S} s"]
        log = os.path.join(state, "patina.log")
        if not wait_for_text(log, case["log"], RENDER_WAIT_S):
            lines = [line for line in (read_text(log) or "").splitlines() if "render" in line]
            problems.append(f"the log has no line with {case['log']!r} (render lines: {lines[-4:]})")
        time.sleep(RENDER_UP_S)
        marker = parse_marker(read_text(marker_path) or "")
        if marker is None or marker["pid"] != proc.pid or marker["drawn"] != 1:
            problems.append(f"the run marker is {marker} after {RENDER_UP_S} s, drawn 1 of pid {proc.pid} expected")
        if case.get("kill"):
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait(10)
            if parse_marker(read_text(marker_path) or "") is None:
                problems.append("no run marker after SIGKILL")
            recovery = read_text(os.path.join(state, "recovery.json")) or ""
            if '"tabs"' not in recovery:
                problems.append("no recovery.json with tabs after SIGKILL")
        else:
            stop(proc)
            if proc.returncode not in (0, None) and proc.returncode != -signal.SIGTERM:
                problems.append(f"exit code {proc.returncode} after SIGTERM")
            if os.path.lexists(marker_path):
                problems.append("the run marker is still there after a clean end (SIGTERM)")
            if os.path.lexists(os.path.join(state, "recovery.json")):
                problems.append("recovery.json is still there after a clean end (SIGTERM)")
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        problems.append(str(error))
    finally:
        if proc is not None:
            stop(proc)
        if dirs:
            shutil.rmtree(dirs["run"], ignore_errors=True)
        shutil.rmtree(work, ignore_errors=True)
    return problems


RENDER_CASES = [
    {"name": "no graphics adapter (WGPU_BACKEND=metal)", "env": {"WGPU_BACKEND": "metal"},
     "log": SOFTWARE_LOG + "no usable graphics adapter"},
    {"name": "setting software_rendering = true",
     "config": "\n[appearance]\nsoftware_rendering = true\n", "log": SOFTWARE_LOG + "setting"},
    {"name": "the last start drew nothing",
     "marker": "patina-running 1\npid 1\nstarted 1\ndrawn 0\n",
     "log": SOFTWARE_LOG + "the last start drew nothing"},
    {"name": "automatic, then killed (crash leftovers)", "log": "renderer: ", "kill": True},
]


def render_check(sway, binary):
    """The summary rows and problems of all RENDER_CASES."""
    rows, problems = [], []
    for case in RENDER_CASES:
        found = render_case(sway, binary, case)
        rows.append(f"| {case['name']} | {'ok' if not found else 'fail: ' + '; '.join(found)} |")
        problems += [("fail", f"render check, {case['name']}: {text}") for text in found]
    return rows, problems


def publish(text, summary):
    """Prints `text` and appends it to the markdown summary file `summary`, if there is one."""
    print(text)
    if summary:
        with open(summary, "a") as f:
            f.write(text)


def render_main(args, binaries):
    binary = binaries.get(args.branch)
    if binary is None:
        sys.exit(f"--render-check needs the binary {args.branch}")
    sway = Sway()
    try:
        rows, problems = render_check(sway, binary)
    finally:
        sway.stop()
    summary = "\n".join(["#### Render fallback", "", "| case | result |", "|---|---|"] + rows) + "\n"
    publish(summary, args.summary)
    for _, text in problems:
        print(f"::error title=Render check::{text}")
    return 1 if problems else 0


def best(runs, metric):
    """The lowest value of `metric` (every metric is better when lower). A shared CI runner only
    ever makes a run slower, never faster, and it does so in bursts: all binaries swung between
    about 0.6 s and 1.2-1.9 s in one run, so the median of three rounds failed the gate at random.
    The best round is what the binary can do."""
    values = values_of(runs, metric)
    return min(values) if values else None


def values_of(runs, metric):
    """The values of `metric` in the runs that have one."""
    return [run[metric] for run in runs if run.get(metric) is not None]


def spread(runs, metric):
    values = values_of(runs, metric)
    if not values:
        return "–"
    mid = statistics.median(values)
    if len(values) == 1:
        return f"{mid:g}"
    return f"{mid:g} ({min(values):g}–{max(values):g})"


def compare(branch, base, metric):
    """("ok"|"warn"|"fail", text) for branch against base on `metric`."""
    warn, fail, least = THRESHOLDS[metric]
    if branch is None or base is None:
        return "ok", "–"
    worse = branch - base
    if base:
        percent = worse / base * 100
        text = f"{base:g} → {branch:g} ({percent:+.1f} %)"
    else:
        # From nothing every increase is infinitely worse; the absolute floor `least` still
        # keeps noise out (idle CPU is counted in 0.01 s ticks and can be 0 for a baseline).
        percent = float("inf") if worse > 0 else 0.0
        text = f"{base:g} → {branch:g} (from 0)"
    if worse >= least and percent > fail:
        return "fail", text
    if worse >= least and percent > warn:
        return "warn", text
    return "ok", text


def check_targets(bests):
    """(level, text) for every target the branch's best round (`bests`) misses: "fail" above
    the ceiling, "warn" when there is no value (the phase failed or a tool is missing)."""
    problems = []
    for metric, target in TARGETS.items():
        value = bests.get(metric)
        if value is None:
            problems.append(("warn", f"{metric}: no value (target {target:g})"))
        elif value > target:
            problems.append(("fail", f"{metric} {value:g} is above the target {target:g}"))
    return problems


def target_rows(bests):
    """The rows of the targets table: | metric | value | target | result |."""
    rows = []
    for metric, target in TARGETS.items():
        value = bests.get(metric)
        result = "–" if value is None else ("fail" if value > target else "ok")
        shown = "–" if value is None else f"{value:g}"
        rows.append(f"| {metric} | {shown} | ≤ {target:g} | {result} |")
    return rows


def report_profile(profile, summary):
    """Appends the hottest symbols of each recorded phase to the summary (perf report)."""
    lines = ["", "#### Profile (perf record, branch, symbols by own share)", ""]
    for name in sorted(os.listdir(profile)):
        if not name.endswith(".data"):
            continue
        top = []
        # Who used the time (threads, libraries), then the hottest symbols without call chains.
        for sort, limit in (("comm,dso", "2"), ("comm,symbol", "0.7")):
            out = subprocess.run(
                ["perf", "report", "--stdio", "--no-children", "-g", "none", "--sort", sort,
                 "--percent-limit", limit, "-i", os.path.join(profile, name)],
                capture_output=True, text=True, timeout=600, check=False)
            top += [line for line in out.stdout.splitlines()
                    if line.strip() and not line.startswith("#")][:40]
            top.append("")
        lines += [f"<details><summary>{name[:-5]}</summary>", "", "```"] + top + ["```", "",
                                                                                  "</details>"]
    publish("\n".join(lines) + "\n", summary)


def error_problems(runs, branch, gate):
    """(level, text) for every run that failed: a failure for the branch and the gate, only a
    warning for a --warn-only baseline (an old release that misbehaves on a slow runner)."""
    return [("fail" if run["label"] in (branch, gate) else "warn",
             f"{run['label']} round {run['round']}: {run['error']}")
            for run in runs if "error" in run]


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--binary", action="append", required=True, metavar="LABEL=PATH")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--gate", help="label of the binary the branch must not fall behind")
    parser.add_argument("--warn-only", action="append", default=[], metavar="LABEL")
    parser.add_argument("--meter", action="append", default=[], metavar="LABEL",
                        help="also measure the performance meter (binaries that have it)")
    parser.add_argument("--branch", default="branch", help="label of the binary under test")
    parser.add_argument("--out", help="JSON lines, one per run")
    parser.add_argument("--summary", help="markdown summary (appended)")
    parser.add_argument("--profile", metavar="DIR",
                        help="record the output phases with `perf record` into DIR")
    parser.add_argument("--render-check", action="store_true",
                        help="check the software rendering fallback of the --branch binary")
    args = parser.parse_args()
    binaries = dict(item.split("=", 1) for item in args.binary)
    for label, path in binaries.items():
        if not os.access(path, os.X_OK):
            sys.exit(f"{label}: {path} is not an executable file")
    if args.render_check:
        return render_main(args, binaries)

    sway = Sway()
    big = big_file(sway.dir)
    if args.profile:
        os.makedirs(args.profile, mode=0o700, exist_ok=True)
    runs = {label: [] for label in binaries}
    meter = {label: [] for label in args.meter if label in binaries}
    out = open(args.out, "a") if args.out else None
    try:
        for round_no in range(1, args.rounds + 1):
            jobs = [(label, None) for label in binaries]
            jobs += [(label, ms) for label in meter for ms in (2000, 500)]
            for label, meter_ms in jobs:
                result = run_once(sway, binaries[label], meter_ms, big=big,
                                  profile=args.profile if meter_ms is None else None)
                result.update(label=label, round=round_no, meter_ms=meter_ms)
                print(json.dumps(result), flush=True)
                if out:
                    out.write(json.dumps(result) + "\n")
                (meter[label] if meter_ms else runs[label]).append(result)
    finally:
        sway.stop()
        if out:
            out.close()

    lines = ["### Performance of the release build", "",
             f"Headless sway, software rendering (tiny-skia), {args.rounds} round(s), "
             "median (min–max); the comparisons use the best round (min). Numbers are comparable "
             "only among themselves.", "",
             "| binary | " + " | ".join(COLUMNS) + " |",
             "|---|" + "---|" * len(COLUMNS)]
    bests = {}
    for label in binaries:
        all_runs = runs[label] + meter.get(label, [])
        bests[label] = {metric: best(all_runs, metric) for metric in COLUMNS}
        lines.append(f"| {label} | " + " | ".join(spread(all_runs, m) for m in COLUMNS) + " |")
    problems = error_problems(
        [run for label in binaries for run in runs[label] + meter.get(label, [])],
        args.branch, args.gate)  # (level, text)
    branch = bests.get(args.branch)
    baselines = ([args.gate] if args.gate else []) + args.warn_only
    for base in baselines:
        if branch is None or base not in bests:
            continue
        gate = base == args.gate
        lines += ["", f"#### {args.branch} against {base} "
                  f"({'gate: warnings and failures' if gate else 'warnings only'})", "",
                  "| metric | change | result |", "|---|---|---|"]
        for metric in THRESHOLDS:
            level, text = compare(branch[metric], bests[base][metric], metric)
            if level == "fail" and not gate:
                level = "warn"
            lines.append(f"| {metric} | {text} | {level} |")
            if level != "ok":
                problems.append((level, f"{metric} against {base}: {text}"))
    if branch is not None and branch.get("idle_cpu_s20") is not None:
        lines += ["", "#### The meter's own cost (idle CPU s / 20 s with it minus without)", "",
                  "| interval | cost | result |", "|---|---|---|"]
        for metric, (warn, fail) in METER_LIMITS.items():
            if branch.get(metric) is None:
                continue
            cost = round(branch[metric] - branch["idle_cpu_s20"], 2)
            level = "fail" if cost > fail else "warn" if cost > warn else "ok"
            lines.append(f"| {metric.rsplit('meter', 1)[1]} ms | {cost:g} s | {level} |")
            if level != "ok":
                problems.append((level, f"meter at {metric.rsplit('meter', 1)[1]} ms costs {cost:g} s / 20 s"))
    if branch is not None:
        lines += ["", f"#### Targets ({args.branch}, best round)", "",
                  "| metric | value | target | result |", "|---|---|---|---|"]
        lines += target_rows(branch)
        # Under `perf record` (one round, a cold profiling build) the numbers are no verdict.
        problems += [("warn" if args.profile else level, text)
                     for level, text in check_targets(branch)]
    notes = sorted({run["note"] for run in runs.get(args.branch, []) if run.get("note")})
    for note in notes:
        problems.append(("warn", note))
    if problems:
        lines += ["", "#### Findings", ""] + [f"- **{lvl}**: {text}" for lvl, text in problems]
    publish("\n".join(lines) + "\n", args.summary)
    if args.profile:
        report_profile(args.profile, args.summary)
    for level, text in problems:
        print(f"::{'error' if level == 'fail' else 'warning'} title=Performance::{text}")
    return 1 if any(level == "fail" for level, _ in problems) else 0


if __name__ == "__main__":
    sys.exit(main())
