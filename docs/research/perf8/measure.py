"""PERF.8. Run from the checkout root after building release. Requires pyte 0.8.2."""

import argparse
import ctypes
import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import struct
import sys
import tempfile
import termios
import time

import pyte

# files, files per leaf directory, extra path components, basename padding
CASES = {
    "small": (10000, 100, 0, 0),
    "medium": (100000, 100, 0, 0),
    "wide": (100000, 100000, 0, 0),
    "deep": (100000, 100, 16, 0),
    "long": (100000, 100, 0, 96),
    "stress": (800000, 800000, 0, 96),
    "extreme": (1000000, 1000000, 0, 200),
    "large": (400000, 100, 0, 0),
}


def fixture(root, files, width, depth, padding):
    root.mkdir()
    for group in range(files // width):
        path = root / f"group{group:05d}"
        for _ in range(depth):
            path /= "segment"
        path.mkdir(parents=True)
        for j in range(width):
            with (path / (f"leaf{j:06d}" + "x" * padding)).open("xb"):
                pass
    return 1 + files // width * (1 + depth)


def spawn(binary, args, home, meter, fixed, cache_off=False):
    pid, fd = pty.fork()
    if not pid:
        try:
            fcntl.ioctl(1, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 140, 0, 0))
            env = dict(
                HOME=str(home),
                PATH="/usr/bin:/bin",
                TERM="xterm-256color",
                NO_COLOR="1",
                LANG="en_US.UTF-8",
                METER=str(meter),
            )
            if fixed:
                env["MALLOC_MMAP_THRESHOLD_"] = "131072"
            if cache_off:
                env["MallocLargeCache"] = "0"
            os.execve(binary, ["sweep", *args], env)
        finally:
            os._exit(127)
    return pid, fd


if sys.platform == "darwin":
    proc_usage = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True).proc_pid_rusage
    proc_usage.argtypes = (ctypes.c_int, ctypes.c_int, ctypes.c_void_p)
    proc_usage.restype = ctypes.c_int


def memory(pid):
    if sys.platform == "darwin":
        # XNU sys/resource.h, rusage_info_v0: UUID followed by ten uint64_t fields.
        info = (ctypes.c_uint64 * 12)()
        if proc_usage(pid, 0, ctypes.byref(info)):
            raise OSError(ctypes.get_errno(), "proc_pid_rusage")
        return info[8], info[9]  # ri_resident_size, ri_phys_footprint
    # Current resident pages, in bytes.
    return int(Path(f"/proc/{pid}/statm").read_text().split()[1]) * os.sysconf("SC_PAGE_SIZE"), 0


def finish(pid, fd):
    try:
        end = time.monotonic() + 30
        while time.monotonic() < end:
            if select.select([fd], [], [], 0.1)[0]:
                try:
                    data = os.read(fd, 65536)
                except OSError as exc:
                    if exc.errno != errno.EIO:
                        raise
                    break
                if not data:
                    break
        else:
            os.kill(pid, 9)
            os.waitpid(pid, 0)
            raise TimeoutError("quit")
        _, status, usage = os.wait4(pid, 0)
        if status:
            raise RuntimeError(f"exit status {status}")
        return usage.ru_maxrss * (1024 if sys.platform == "linux" else 1)
    finally:
        os.close(fd)


def explorer(
    binary,
    home,
    root,
    cycles,
    diagnostic,
    files,
    fixed,
    direct,
    settle,
    observe=None,
    cache_off=False,
):
    meter = home / "meter"
    screen = pyte.Screen(140, 24)
    stream = pyte.ByteStream(screen)
    pid, fd = spawn(binary, ["explore", "--workers", "2", str(root)], home, meter, fixed, cache_off)
    stages = {}
    startup = {}

    def step(name, key, expected):
        offset = meter.stat().st_size if diagnostic and meter.exists() else 0
        if key:
            os.write(fd, key)
        limit = time.monotonic() + 90
        peak = footprint_peak = 0
        matched = None
        saw_progress = False
        while time.monotonic() < limit:
            if select.select([fd], [], [], 0.005)[0]:
                chunk = os.read(fd, 65536)
                if not chunk:
                    raise EOFError(name)
                if not startup:
                    resident, physical = memory(pid)
                    startup["rss"] = resident
                    if sys.platform == "darwin":
                        startup["footprint"] = physical
                stream.feed(chunk)
                frame = "\n".join(screen.display)
                if "INCOMPLETE" in frame or "PARTIAL:" in frame:
                    raise ValueError("incomplete scan")
                observed = expected in frame
                if direct and name.startswith("rescan"):
                    saw_progress |= "rescan:" in frame
                    observed = observed and saw_progress and "rescan:" not in frame
                if observed:
                    if matched is None:
                        matched = time.monotonic()
                else:
                    matched = None
            current, footprint = memory(pid)
            footprint_peak = max(footprint_peak, footprint)
            peak = max(peak, current)
            if matched is not None and time.monotonic() - matched >= (
                0.08 if name.startswith(("review", "prompt")) else settle
            ):
                stages[name] = dict(peak=peak, end=current)
                if sys.platform == "darwin":
                    stages[name].update(footprint=footprint, footprint_peak=footprint_peak)
                if diagnostic:
                    with meter.open("rb") as samples:
                        samples.seek(offset)
                        live = [v for v, in struct.iter_unpack("<Q", samples.read())]
                        stages[name].update(live=live[-1], live_peak=max(live))
                if observe is not None:
                    observe(pid, name, stages[name])
                return
        raise TimeoutError(name)

    try:
        step("first", b"", "Space select")
        for n in range(1, cycles + 1):
            if direct:
                step(f"rescan{n}", b"r", "Space select")
                continue
            step(f"review{n}", b"7", "No matching candidates")
            step(f"rescan{n}", b"r", "new scan installed")
            step(f"browse{n}", b"2", "Space select")
        step("mark", b" ", "1 selected")
        step("prompt", b"F", "Type to search")
        step("search", b"leaf", f"{files:,} matches")
        step("results", b"\r", "Enter go to")
        hwm = None
        if sys.platform == "linux":
            hwm = 1024 * int(
                re.search(r"VmHWM:\s+(\d+)", Path(f"/proc/{pid}/status").read_text())[1]
            )
        os.write(fd, b"q")
    except BaseException:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
        os.close(fd)
        raise
    peak = finish(pid, fd)
    if diagnostic:
        meter.unlink()
    return dict(startup=startup, stages=stages, session_peak=hwm or peak)


def run(args):
    for case in args.cases or ["medium", "large", "small", "wide", "deep", "long"]:
        with tempfile.TemporaryDirectory(dir=".") as tmp:
            base = Path(tmp).resolve()
            root = base / "sample"
            home = base / "home"
            home.mkdir()
            files = CASES[case][0]
            dirs = fixture(root, *CASES[case])
            for trial in range(1, args.trials + 1):
                binary = args.binary.resolve()
                row = dict(
                    case=case,
                    trial=trial,
                    files=files,
                    dirs=dirs,
                    fixed=args.fixed,
                    direct=args.direct,
                )
                if not args.diagnostic:
                    capture = base / "timings"
                    with capture.open("wb") as output:
                        cmd = [
                            "peak",
                            str(binary),
                            "scan",
                            "--workers",
                            "2",
                            "--depth",
                            "0",
                            "--timings",
                            "--no-progress",
                            str(root),
                        ]
                        pid = os.posix_spawn(
                            "target/perf8-peak",
                            cmd,
                            {"HOME": str(home), "PATH": "/usr/bin:/bin"},
                            file_actions=[
                                (os.POSIX_SPAWN_DUP2, output.fileno(), i) for i in (1, 2)
                            ],
                        )
                        _, status = os.waitpid(pid, 0)
                    timings = capture.read_bytes()
                    if (
                        status
                        or b"(complete)" not in timings
                        or f"; {files + dirs} entries;".encode() not in timings
                    ):
                        raise ValueError("unexpected scan status or entry count")
                    row["scan_peak"] = int(re.search(rb"^peak (\d+)$", timings, re.M)[1]) * (
                        1024 if sys.platform == "linux" else 1
                    )
                    row["timings"] = (
                        timings.split(b"timings: ")[-1].splitlines()[0].decode().strip()
                    )
                row.update(
                    explorer(
                        binary,
                        home,
                        root,
                        args.cycles,
                        args.diagnostic,
                        files,
                        args.fixed,
                        args.direct,
                        args.settle,
                    )
                )
                print(json.dumps(row), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/sweep"))
    parser.add_argument(
        "--direct",
        action="store_true",
        help="rescan in Explorer, requiring visible progress then completion",
    )
    parser.add_argument("--diagnostic", action="store_true")
    parser.add_argument(
        "--fixed",
        action="store_true",
        help="diagnostic only: fix glibc mmap threshold for explorer at 128 KiB",
    )
    parser.add_argument("--settle", type=float, default=0.30, help="seconds after matching a frame")
    parser.add_argument("--cycles", type=int, default=5)
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("cases", nargs="*")
    args = parser.parse_args()
    if (
        not 0 < args.settle < 90
        or args.trials < 1
        or args.cycles < 1
        or any(case not in CASES for case in args.cases)
    ):
        parser.error(
            "settle in (0, 90) and positive trials and cycles required, cases: " + ", ".join(CASES)
        )
    if args.fixed and sys.platform != "linux":
        parser.error("--fixed is a Linux glibc control")
    run(args)
