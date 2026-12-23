#!/usr/bin/env python3
"""Measures the scopes compared in the full local scan study (SCOPE.2) on
Linux. Every scan is read-only. Run it as root on a disposable machine: root
drops the filesystem cache between cold runs, and every scan runs as the
ordinary account given by --uid, without privileges.

usage: sudo measure.py --bin DIR --home DIR --uid N --case NAME [--append FILE]

DIR of --bin holds release builds of `sweep` and of the `full_scan` example.
Rows go to FILE as TSV, and a summary to stdout. They hold no paths.

A scan counts only if its entries and unique bytes equal those of an
independent lstat walk of the same roots, taken before and after all runs.
The script stops at the first difference, so nothing else may write to the
scanned filesystems meanwhile."""
import argparse
import json
import os
import signal
import statistics
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../scripts"))
from stats import summarise  # noqa: E402  one definition of the figures

WARM_RUNS = 5
COLD_RUNS = 3
# Shares of the median scan. Near the end only the result and the report are
# left to build, and there is no traversal to cancel.
CANCEL_AT = (0.1, 0.5, 0.75)
CANCEL_RUNS = 3
CANCEL_ATTEMPTS = 12
SCOPES = ("default", "home", "full")
COLUMNS = ("case", "cache", "scope", "measure", "wall_s", "user_s", "sys_s", "rss_bytes",
           "entries", "unique_bytes", "unreadable")

# Runs in its own process as the unprivileged account. It shares nothing with
# Sweep: names from scandir, metadata from lstat, mount points from the kernel.
WALK = r"""
import os, sys
points = set()
with open("/proc/self/mountinfo", "rb") as f:
    for line in f:
        point = line.split(b" ")[4]
        for code, byte in ((b"\\040", b" "), (b"\\011", b"\t"), (b"\\012", b"\n"), (b"\\134", b"\\")):
            point = point.replace(code, byte)
        points.add(point)
roots = [os.fsencode(p) for p in sys.argv[1:]]
seen, entries, unique, unreadable = set(), -len(roots), 0, 0
done = set()
for root in roots:
    stack = [root]
    while stack:
        path = stack.pop()
        if path in done:
            continue
        done.add(path)
        here = os.lstat(path)
        entries += 1
        if (here.st_dev, here.st_ino) not in seen:
            seen.add((here.st_dev, here.st_ino))
            unique += here.st_blocks * 512
        try:
            listing = list(os.scandir(path))
        except PermissionError:
            unreadable += 1
            continue
        for e in listing:
            if e.path in points:
                continue
            if e.is_dir(follow_symlinks=False):
                stack.append(e.path)
                continue
            s = os.lstat(e.path)
            entries += 1
            if s.st_nlink > 1:
                if (s.st_dev, s.st_ino) in seen:
                    continue
                seen.add((s.st_dev, s.st_ino))
            unique += s.st_blocks * 512
print(entries, unique, unreadable)
"""


class Runner:
    def __init__(self, options):
        self.bin = options.bin
        self.uid = options.uid
        self.env = {"PATH": "/usr/bin:/bin", "HOME": options.home, "LANG": "C.UTF-8"}

    def start(self, command, stdout):
        return subprocess.Popen(command, stdout=stdout, stderr=subprocess.DEVNULL, env=self.env,
                                user=self.uid, group=self.uid, extra_groups=[], cwd="/")

    def run(self, command, expect=(0,), interrupt_after=None):
        """One supervised child: ((wall, user, sys, rss), stdout), or the time
        from the interrupt to the exit in place of the wall time."""
        with tempfile.TemporaryFile() as out:
            t = time.perf_counter()
            child = self.start(command, out)

            if interrupt_after is not None:
                time.sleep(interrupt_after)
                t = time.perf_counter()
                child.send_signal(signal.SIGINT)

            _, status, usage = os.wait4(child.pid, 0)
            wall = time.perf_counter() - t
            child.returncode = os.waitstatus_to_exitcode(status)

            if child.returncode not in expect:
                sys.exit(f"{command[0]} exited with {child.returncode}")

            out.seek(0)
            return (wall, usage.ru_utime, usage.ru_stime, usage.ru_maxrss * 1024), out.read()

    def planned(self):
        _, out = self.run([f"{self.bin}/full_scan", "--print0"])
        return [os.fsdecode(p) for p in out.split(b"\0") if p]

    def scan(self, arguments, **options):
        command = [f"{self.bin}/sweep", "scan", *arguments, "--json", "--depth", "0", "--no-progress"]
        sample, out = self.run(command, **options)
        return sample, json.loads(out)

    def reference(self, roots):
        _, out = self.run([sys.executable, "-I", "-c", WALK, *roots])
        return tuple(int(n) for n in out.split())


def found(report):
    """What the reference counts. Sweep counts the entries below a root, not
    the root. Unreadable directories are among them, skipped ones are not."""
    t = report["totals"]
    return report["scan"]["entries"], t["unique_bytes"], t["unreadable"]


def drop_caches():
    os.sync()

    with open("/proc/sys/vm/drop_caches", "w", encoding="ascii") as f:
        f.write("3")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--bin", required=True)
    parser.add_argument("--home", required=True)
    parser.add_argument("--uid", type=int, required=True)
    parser.add_argument("--case", required=True)
    parser.add_argument("--append")
    options = parser.parse_args()

    if os.geteuid() != 0 or options.uid == 0:
        sys.exit("needs root to drop caches, and an ordinary --uid to scan as")

    runner = Runner(options)
    roots = runner.planned()
    arguments = {"default": [], "home": ["--home"], "full": roots}
    rows = []

    def record(cache, scope, measure, sample, counts=("-", "-", "-")):
        rows.append((options.case, cache, scope, measure, *sample, *counts))

    # The first scan of each scope warms the cache and is not timed.
    expected = {}

    for scope in SCOPES:
        _, report = runner.scan(arguments[scope])
        scanned = [r["path"] for r in report["roots"] if r["status"] == "scanned"]
        expected[scope] = (scanned, runner.reference(scanned))

    def timed(cache, scope):
        sample, report = runner.scan(arguments[scope])

        if found(report) != expected[scope][1]:
            sys.exit(f"{scope}: scan {found(report)}, walk {expected[scope][1]}")

        record(cache, scope, "scan", sample, found(report))

    # Rotated, so that no scope always follows the same one.
    for i in range(WARM_RUNS):
        for k in range(len(SCOPES)):
            timed("warm", SCOPES[(i + k) % len(SCOPES)])

    for _ in range(WARM_RUNS):
        record("warm", "full", "plan", runner.run([f"{options.bin}/full_scan"])[0])

    total = statistics.median(r[4] for r in rows if r[1:4] == ("warm", "full", "scan"))

    for share in CANCEL_AT:
        samples = []

        for _ in range(CANCEL_ATTEMPTS):
            sample, report = runner.scan(roots, expect=(0, 130), interrupt_after=share * total)

            # A scan can finish before a late interrupt reaches it.
            if report["scan"]["interrupted"]:
                samples.append(sample)

            if len(samples) == CANCEL_RUNS:
                break
        else:
            sys.exit(f"too few scans were still running at {share:.0%}")

        for sample in samples:
            record("warm", "full", f"cancel at {share:.0%}", sample)

    # Peak memory of a second scan while the first result is still held.
    for _ in range(WARM_RUNS):
        record("warm", "full", "scan twice", runner.run([f"{options.bin}/full_scan", "--rescan"])[0])

    for _ in range(COLD_RUNS):
        for scope in SCOPES:
            drop_caches()
            timed("cold", scope)

    for scope, (scanned, before) in expected.items():
        if runner.reference(scanned) != before:
            sys.exit(f"{scope}: the filesystem changed between the first and the last walk")

    if options.append:
        new = not os.path.exists(options.append)

        with open(options.append, "a", encoding="utf-8") as f:
            if new:
                print(*COLUMNS, sep="\t", file=f)

            for r in rows:
                cells = [f"{c:.4f}" if isinstance(c, float) else c for c in r]
                print(*cells, sep="\t", file=f)

    cases = {}

    for r in rows:
        cases.setdefault(r[1:4], []).append(r)

    print("| cache | scope | measure | wall median (s) | min–max | CPU (s) | peak RSS (MiB) | entries |")
    print("|---|---|---|---:|---:|---:|---:|---:|")

    for (cache, scope, measure), group in cases.items():
        s = summarise([r[4:8] for r in group])
        print(f"| {cache} | {scope} | {measure} | {s['median']:.3f} | {s['min']:.3f}–{s['max']:.3f} "
              f"| {s['cpu']:.2f} | {s['rss'] / 1048576:.0f} | {group[0][8]} |")


if __name__ == "__main__":
    main()
