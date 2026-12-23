#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Performance of Patina release binaries, compared with each other (CI job `perf`).

Every binary runs in the same headless sway (software rendering: pixman in sway, tiny-skia in
Patina), each run with fresh temporary HOME and XDG folders. A run measures:

  start_ms        exec until sway reports the new window (Wayland maps it with its first frame)
  idle_cpu_s20    CPU seconds over 20 s of doing nothing (after 5 s to settle)
  rss_idle_mib    resident memory then; rss_idle_anon_mib / rss_idle_file_mib its heap, stacks
                  and written pages (relocated data of the binary included) / pages mapped from
                  files (the binary's code, fonts, libraries), idle_threads the thread count
  flood_wall_s    `seq 1 2000000` in the shell until the title printed right after it reaches sway
                  (the title is set only after every byte before it was parsed and drawn)
  flood_cpu_s     CPU seconds of the process meanwhile; flood_ui_cpu_s the main (UI) thread,
                  flood_pty_cpu_s the terminal reader threads ("PTY reader")
  rss_flood_mib   resident memory after the flood, hwm_mib the highest

Meter runs (only for binaries named with --meter) measure start and idle with the performance
meter at 2 s and 0.5 s. Binaries run interleaved, round by round; the best round of each binary
is compared (see best()).
The branch is checked against the --gate binary (warnings and failures) and the --warn-only
ones (warnings only), with the thresholds in THRESHOLDS.

Locally (any binary, also a debug build): python3 -I ci/perf.py --binary dbg=target/debug/patina
--rounds 1. Only temporary folders are used; nothing outside them is read or written.
Python standard library only.
"""

import argparse
import json
import os
import queue
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time

TICKS = os.sysconf("SC_CLK_TCK")
MARKER = "PATINA-PERF-DONE"
LINES = 2_000_000
SETTLE_S = 5
IDLE_S = 20
MAP_TIMEOUT_S = 15
FLOOD_TIMEOUT_S = 180

# metric: (warn if worse by %, fail if worse by %, and at least this much worse)
THRESHOLDS = {
    "start_ms": (15, 40, 40.0),
    "idle_cpu_s20": (20, 50, 0.10),
    "flood_wall_s": (10, 25, 0.25),
    "flood_cpu_s": (10, 25, 0.5),
    "rss_idle_mib": (10, 25, 15.0),
    "rss_flood_mib": (10, 25, 20.0),
}
# The meter's own cost (idle with the meter minus idle without), CPU seconds per 20 s:
# (warn above, fail above).
METER_LIMITS = {"idle_cpu_s20_meter2000": (0.10, 1.0), "idle_cpu_s20_meter500": (0.40, 2.0)}
COLUMNS = [
    "start_ms", "idle_cpu_s20", "rss_idle_mib", "flood_wall_s", "flood_cpu_s",
    "flood_ui_cpu_s", "flood_pty_cpu_s", "rss_flood_mib", "hwm_mib",
    "idle_cpu_s20_meter2000", "idle_cpu_s20_meter500",
    "rss_idle_anon_mib", "rss_idle_file_mib", "idle_threads",
]

FLOOD_SH = """#!/bin/sh
read _ < "$PERF_DIR/go"
date +%s%N > "$PERF_DIR/t0"
seq 1 {lines}
printf '\\033]2;{marker}\\007'
exec sleep 600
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
        for proc in (getattr(self, "watch", None), self.proc):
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


def memory(pid):
    values = status(pid)
    return values.get("VmRSS", 0), values.get("VmHWM", 0)


def version_of(binary):
    out = subprocess.run([binary, "--version"], capture_output=True, text=True, timeout=10)
    return out.stdout.split()[-1] if out.stdout.split() else "0.0.0"


def setup(work, binary, meter_ms):
    dirs = {}
    for name in ("home", "config", "state", "data", "cache"):
        dirs[name] = private_dir(work, name + "-")
    dirs["run"] = short_dir()
    os.makedirs(os.path.join(dirs["config"], "patina"), mode=0o700)
    config = 'version = 1\n\n[general]\nlanguage = "en"\ncheck_updates = false\nrestore_session = false\n'
    if meter_ms:
        config += f"\n[meter]\nenabled = true\ninterval_ms = {meter_ms}\n"
    with open(os.path.join(dirs["config"], "patina", "config.toml"), "w") as f:
        f.write(config)
    state = os.path.join(dirs["state"], "patina")
    os.makedirs(state, mode=0o700)
    seen = os.path.join(state, "last-seen-version")
    with open(seen, "w") as f:
        f.write(version_of(binary) + "\n")
    os.chmod(seen, 0o600)
    shell = os.path.join(work, "flood.sh")
    with open(shell, "w") as f:
        f.write(FLOOD_SH.format(lines=LINES, marker=MARKER))
    os.chmod(shell, 0o700)
    os.mkfifo(os.path.join(work, "go"), 0o600)
    return dirs, shell


def run_once(sway, binary, meter_ms=None):
    """One run of `binary`; the measurements, or an "error"."""
    work = private_dir(prefix="patina-run-")
    result = {}
    proc = None
    dirs = None
    try:
        dirs, shell = setup(work, binary, meter_ms)
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": dirs["home"],
            "XDG_CONFIG_HOME": dirs["config"],
            "XDG_STATE_HOME": dirs["state"],
            "XDG_DATA_HOME": dirs["data"],
            "XDG_CACHE_HOME": dirs["cache"],
            # A runtime folder of its own (single instance sockets); sway by absolute path.
            "XDG_RUNTIME_DIR": dirs["run"],
            "WAYLAND_DISPLAY": sway.display,
            "ICED_BACKEND": "tiny-skia",
            "PATINA_NO_UPDATE": "1",
            "LANG": "C.UTF-8",
            "SHELL": shell,
            "PERF_DIR": work,
        }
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
        tasks_before = threads(proc.pid)
        total_before = cpu_ticks(f"/proc/{proc.pid}/stat")
        go = os.path.join(work, "go")
        until = time.monotonic() + 10
        while True:
            try:
                fd = os.open(go, os.O_WRONLY | os.O_NONBLOCK)
                break
            except OSError:
                if time.monotonic() > until:
                    raise RuntimeError("the shell never waited for the start signal")
                time.sleep(0.05)
        os.write(fd, b"go\n")
        os.close(fd)
        done = sway.wait(proc.pid, lambda change, name: change == "title" and MARKER in name,
                         FLOOD_TIMEOUT_S)
        if done is None:
            raise RuntimeError(f"the flood did not finish within {FLOOD_TIMEOUT_S} s")
        with open(os.path.join(work, "t0")) as f:
            t0 = int(f.read().strip())
        tasks_after = threads(proc.pid)
        result["flood_wall_s"] = round((done - t0) / 1e9, 3)
        result["flood_cpu_s"] = round(
            (cpu_ticks(f"/proc/{proc.pid}/stat") - total_before) / TICKS, 2)

        def delta(pick):
            return round(sum(ticks - tasks_before.get(tid, (name, 0))[1]
                             for tid, (name, ticks) in tasks_after.items()
                             if pick(tid, name)) / TICKS, 2)

        result["flood_ui_cpu_s"] = delta(lambda tid, _: tid == str(proc.pid))
        result["flood_pty_cpu_s"] = delta(lambda _, name: name.startswith("PTY"))
        result["rss_flood_mib"], result["hwm_mib"] = memory(proc.pid)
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


def best(runs, metric):
    """The lowest value of `metric` (every metric is better when lower). A shared CI runner only
    ever makes a run slower, never faster, and it does so in bursts: all binaries swung between
    about 0.6 s and 1.2-1.9 s in one run, so the median of three rounds failed the gate at random.
    The best round is what the binary can do."""
    values = [run[metric] for run in runs if run.get(metric) is not None]
    return min(values) if values else None


def spread(runs, metric):
    values = [run[metric] for run in runs if run.get(metric) is not None]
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
    args = parser.parse_args()
    binaries = dict(item.split("=", 1) for item in args.binary)
    for label, path in binaries.items():
        if not os.access(path, os.X_OK):
            sys.exit(f"{label}: {path} is not an executable file")

    sway = Sway()
    runs = {label: [] for label in binaries}
    meter = {label: [] for label in args.meter if label in binaries}
    out = open(args.out, "a") if args.out else None
    try:
        for round_no in range(1, args.rounds + 1):
            jobs = [(label, None) for label in binaries]
            jobs += [(label, ms) for label in meter for ms in (2000, 500)]
            for label, meter_ms in jobs:
                result = run_once(sway, binaries[label], meter_ms)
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
    if problems:
        lines += ["", "#### Findings", ""] + [f"- **{lvl}**: {text}" for lvl, text in problems]
    summary = "\n".join(lines) + "\n"
    print(summary)
    if args.summary:
        with open(args.summary, "a") as f:
            f.write(summary)
    for level, text in problems:
        print(f"::{'error' if level == 'fail' else 'warning'} title=Performance::{text}")
    return 1 if any(level == "fail" for level, _ in problems) else 0


if __name__ == "__main__":
    sys.exit(main())
