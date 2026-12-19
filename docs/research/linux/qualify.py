#!/usr/bin/env python3
"""LINUX.1a qualification of the Linux provider on one filesystem.

Run as an ordinary (non-root) user, on the filesystem to qualify:

    cargo build --locked --release --example linux_scan --example mkfixture
    python3 -B docs/research/linux/qualify.py WORK [--runs 5] [--keep]

WORK must not exist. It is created on the filesystem under test, filled with
synthetic fixtures only (examples/mkfixture.rs and the `objects` fixture
below) and removed afterwards unless --keep is given. Nothing outside WORK
is written; outside it only the metadata of /proc and /dev/shm is read.

The record (stdout) prints WORK as `$WORK`. It contains:

* the host: distribution, kernel, glibc, filesystem type, birth-time support;
* accounting: `examples/linux_scan` totals against an independent `lstat`
  walk (exact equality required) and GNU du (`-s -B1`, `--count-links`,
  `--apparent-size`), which is used here only and never by a test;
* determinism: normalized JSON at 1, 4 and 8 workers;
* read-only: the fixture's metadata before and after every scan;
* timing: wall, CPU and peak RSS (scripts/runone.py, wait4), median of
  RUNS warm-cache runs after one warm-up, for 1/4/8 workers and `du -s`.

Exit status 1 if any required equality fails.
"""

import argparse
import json
import os
import shutil
import socket
import stat
import statistics
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
EXAMPLES = REPO / "target" / "release" / "examples"
HARNESS = EXAMPLES / "linux_scan"
MKFIXTURE = EXAMPLES / "mkfixture"
VOLATILE = {"generated_at", "started_at", "duration_ms", "workers", "accessed_at"}
FAILURES = []


def check(ok, what):
    print(f"  [{'ok' if ok else 'FAIL'}] {what}")
    if not ok:
        FAILURES.append(what)


def out(cmd):
    """The first line of a command's output (findmnt prints stacked mounts
    once each)."""
    try:
        text = subprocess.run(cmd, check=True, capture_output=True, text=True).stdout.strip()
        return text.splitlines()[0] if text else "unavailable"
    except (OSError, subprocess.CalledProcessError):
        return "unavailable"


def birth_time(path):
    """`stat -c %W`: 0 when the filesystem does not report a birth time."""
    value = out(["stat", "-c", "%W", str(path)])
    return "reported" if value not in ("0", "-", "unavailable") else "not reported"


def host(work):
    release = "unknown"
    try:
        for line in Path("/etc/os-release").read_text().splitlines():
            if line.startswith("PRETTY_NAME="):
                release = line.split("=", 1)[1].strip('"')
    except OSError:
        pass
    probe = work / "birth-probe"
    probe.write_bytes(b"")
    rows = [
        ("Distribution", release),
        ("Kernel", f"{os.uname().release} ({os.uname().machine})"),
        ("glibc", os.confstr("CS_GNU_LIBC_VERSION") or "unknown"),
        ("Filesystem under test", out(["findmnt", "-n", "-o", "FSTYPE", "--target", str(work)])),
        ("Birth time on the filesystem under test", birth_time(probe)),
        ("Birth time on /dev/shm", f"{birth_time('/dev/shm')} ({out(['findmnt', '-n', '-o', 'FSTYPE', '--target', '/dev/shm'])})"),
        ("Birth time on /proc", birth_time("/proc")),
        ("CPUs", str(os.cpu_count())),
        ("User", "root" if os.geteuid() == 0 else "unprivileged"),
        ("GNU du", out(["du", "--version"])),
    ]
    probe.unlink()
    print("## Host\n")
    for k, v in rows:
        print(f"| {k} | {v} |")
    print()


def objects(root):
    """Links, sparse, special files, symbolic links and hostile names."""
    root.mkdir()
    for size in (0, 1, 4095, 4096, 4097, 1 << 20):
        (root / f"f-{size}").write_bytes(b"s" * size)
    (root / "links").mkdir()
    (root / "other").mkdir()
    (root / "links" / "a").write_bytes(b"l" * 8192)
    os.link(root / "links" / "a", root / "links" / "b")
    os.link(root / "links" / "a", root / "other" / "c")
    with open(root / "sparse", "wb") as f:
        f.truncate(16 << 20)
        f.seek(8 << 20)
        f.write(b"x")
    os.mkfifo(root / "fifo")
    s = socket.socket(socket.AF_UNIX)
    s.bind(str(root / "sock"))
    s.close()
    os.symlink("f-4096", root / "ln-file")
    os.symlink("links", root / "ln-dir")
    os.symlink("ln-loop", root / "ln-loop")
    os.symlink("/proc", root / "ln-outside")
    raw = os.fsencode(root)
    for name in (b"raw-\xff", b"esc-\x1b", b"Case", b"case", b"n" * 255):
        with open(raw + b"/" + name, "wb") as f:
            f.write(name)
    (root / "empty").mkdir()
    deep = root / "deep"
    for _ in range(20):
        deep = deep / "d"
    deep.mkdir(parents=True)
    (deep / "leaf").write_bytes(b"leaf")


def reference(root):
    """An independent walk with Python's lstat: per-path and unique figures."""
    r = dict(logical=0, allocated=0, files=0, dirs=0, symlinks=0, others=0, dir_logical=0)
    unique = {}
    stack = [os.fsencode(root)]
    st = os.lstat(stack[0])
    r["logical"] += st.st_size
    r["dir_logical"] += st.st_size
    r["allocated"] += st.st_blocks * 512
    unique[(st.st_dev, st.st_ino)] = st.st_blocks * 512
    while stack:
        with os.scandir(stack.pop()) as it:
            for e in it:
                st = e.stat(follow_symlinks=False)
                r["logical"] += st.st_size
                r["allocated"] += st.st_blocks * 512
                unique[(st.st_dev, st.st_ino)] = st.st_blocks * 512
                if stat.S_ISDIR(st.st_mode):
                    r["dirs"] += 1
                    r["dir_logical"] += st.st_size
                    stack.append(e.path)
                elif stat.S_ISREG(st.st_mode):
                    r["files"] += 1
                elif stat.S_ISLNK(st.st_mode):
                    r["symlinks"] += 1
                else:
                    r["others"] += 1
    r["unique"] = sum(unique.values())
    return r


def snapshot(root):
    """Names and metadata that any write, including a utime, would change."""
    rows = []
    for d, dirs, files in os.walk(os.fsencode(root)):
        for name in [b"."] + dirs + files:
            st = os.lstat(os.path.join(d, name))
            rows.append((d, name, st.st_mode, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns))
    return sorted(rows)


def harness(path, workers):
    p = subprocess.run([str(HARNESS), "--workers", str(workers), str(path)], check=True, capture_output=True)
    return json.loads(p.stdout)


def normalized(report):
    if isinstance(report, dict):
        return {k: normalized(v) for k, v in report.items() if k not in VOLATILE}
    if isinstance(report, list):
        return [normalized(v) for v in report]
    return report


def difference(a, b, where="$"):
    """The first path at which two normalized reports differ, with values."""
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if a.get(k) != b.get(k):
                return difference(a.get(k), b.get(k), f"{where}.{k}")
    elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)):
            if x != y:
                return difference(x, y, f"{where}[{i}]")
    return f"{where}: {json.dumps(a)[:200]} != {json.dumps(b)[:200]}"


def du(path, *flags):
    p = subprocess.run(["du", "-s", "-B1", *flags, str(path)], check=True, capture_output=True, text=True)
    return int(p.stdout.split()[0])


def accounting(name, path):
    print(f"### {name}\n")
    rep = harness(path, 8)
    t = rep["totals"]
    ref = reference(path)
    du_unique = du(path)
    du_paths = du(path, "--count-links")
    du_apparent = du(path, "--apparent-size", "--count-links")
    print("| Figure | linux_scan | lstat walk | GNU du |")
    print("|---|---:|---:|---:|")
    print(f"| Logical | {t['logical_bytes']:,} | {ref['logical']:,} | {du_apparent:,} (apparent, links counted) |")
    print(f"| Per-path allocation | {t['allocated_bytes']:,} | {ref['allocated']:,} | {du_paths:,} (`--count-links`) |")
    print(f"| Unique allocation | {t['unique_bytes']:,} | — | {du_unique:,} |")
    print(f"| Files / dirs / symlinks / others | {t['files']:,} / {t['dirs']:,} / {t['symlinks']} / {t['others']} "
          f"| {ref['files']:,} / {ref['dirs']:,} / {ref['symlinks']} / {ref['others']} | |")
    print()
    check(rep["scan"]["complete"] and not t["lower_bound"], f"{name}: complete, no issues")
    check(t["warnings"] == 0 and t["errors"] == 0 and t["unreadable"] == 0, f"{name}: no warnings or errors")
    check(t["logical_bytes"] == ref["logical"], f"{name}: logical equals the lstat walk")
    check(t["allocated_bytes"] == ref["allocated"] == du_paths, f"{name}: per-path allocation equals lstat and du --count-links")
    check(t["unique_bytes"] == ref["unique"] == du_unique, f"{name}: unique allocation equals lstat (dev, ino) and du")
    check((t["files"], t["dirs"], t["symlinks"], t["others"]) ==
          (ref["files"], ref["dirs"], ref["symlinks"], ref["others"]), f"{name}: entry counts equal the lstat walk")
    gap = t["logical_bytes"] - du_apparent
    print(f"  logical − du apparent = {gap:,}; directory lengths in the walk = {ref['dir_logical']:,}")
    check(gap == ref["dir_logical"], f"{name}: du --apparent-size differs only by directory lengths")
    reports = [normalized(harness(path, w)) for w in (1, 4, 8)]
    for other in reports[1:]:
        if other != reports[0]:
            print(f"  difference: {difference(reports[0], other)}")
    check(reports[0] == reports[1] == reports[2], f"{name}: identical normalized JSON at 1, 4 and 8 workers")
    print()
    return rep


def measure(cmd):
    """One run through scripts/runone.py: wall (monotonic), user+system CPU
    and peak RSS via wait4. A fresh, small measuring process matters on
    Linux: a child's ru_maxrss keeps the high-water mark of the image it
    replaced at exec, so measuring from this (large) process would report
    this process's peak for every command."""
    p = subprocess.run([sys.executable, "-B", str(REPO / "scripts" / "runone.py"), *cmd],
                       check=True, capture_output=True, text=True)
    real, user, system, rss = p.stdout.strip().split(",")
    return float(real), float(user) + float(system), int(rss)


def timing(cases, runs):
    print(f"## Timing (warm cache, one warm-up, median of {runs})\n")
    floor = statistics.median(measure(["true"])[2] for _ in range(3)) / 1048576
    print(f"Peak RSS cannot be measured below the measuring process's own size: "
          f"`true` reports {floor:.1f} MB, so a value near it means at most that.\n")
    print("| Case | Implementation | Wall (s) | min–max | CPU (s) | Peak RSS (MB) |")
    print("|---|---|---:|---:|---:|---:|")
    for name, path, entries in cases:
        impls = [("du -s", ["du", "-s", str(path)])]
        impls += [(f"linux_scan, {w} worker{'s' if w > 1 else ''}", [str(HARNESS), "--workers", str(w), str(path)])
                  for w in (1, 4, 8)]
        for label, cmd in impls:
            measure(cmd)
            samples = [measure(cmd) for _ in range(runs)]
            wall = [s[0] for s in samples]
            print(f"| {name} ({entries:,}) | {label} | {statistics.median(wall):.3f} | "
                  f"{min(wall):.3f}–{max(wall):.3f} | {statistics.median(s[1] for s in samples):.2f} | "
                  f"{statistics.median(s[2] for s in samples) / 1048576:.1f} |")
    print()


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("work", type=Path)
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--keep", action="store_true")
    args = ap.parse_args()
    if os.geteuid() == 0:
        sys.exit("qualify.py: run as an ordinary user (root bypasses permission checks)")
    for exe in (HARNESS, MKFIXTURE):
        if not exe.is_file():
            sys.exit(f"qualify.py: build the examples first ({exe.name} not found)")
    work = args.work.absolute()
    work.mkdir()  # refuses an existing path
    try:
        print("# LINUX.1a provider qualification record\n")
        host(work)
        objects(work / "objects")
        fixtures = [("tree", []), ("wide", []), ("deep", []), ("hardlink", []), ("sparse", [])]
        for kind, extra in fixtures:
            subprocess.run([str(MKFIXTURE), kind, str(work / kind), *extra], check=True, capture_output=True)
        before = snapshot(work)
        print("## Accounting and determinism\n")
        entries = {}
        for name in ["objects"] + [k for k, _ in fixtures]:
            rep = accounting(name, work / name)
            entries[name] = rep["scan"]["entries"]
        timing([(k, work / k, entries[k]) for k, _ in fixtures], args.runs)
        print("## Read-only\n")
        check(snapshot(work) == before, "names, modes, inodes, sizes, mtime and ctime unchanged by every scan")
        print()
        print(f"Result: {'PASS' if not FAILURES else 'FAIL'} ({len(FAILURES)} failed checks)")
    finally:
        if not args.keep:
            shutil.rmtree(work, ignore_errors=True)
    sys.exit(1 if FAILURES else 0)


if __name__ == "__main__":
    main()
