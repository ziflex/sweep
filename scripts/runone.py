#!/usr/bin/env python3
"""Runs one command (stdout/stderr discarded) and prints a CSV fragment
`real,user,sys,rss` measured with wait4(2): wall time from a monotonic clock,
user/system CPU and peak RSS (bytes on macOS) of the child. Exits non-zero
(and prints nothing) if the command fails, so a failed run is never timed as
a fast one. Usage: runone.py [--stdout FILE] [--stderr FILE] CMD [ARG...]

--stdout and --stderr keep the child's output in FILE, truncated first, so a
caller can check what was measured. The files are opened before the clock
starts. The child's own writes are part of its time."""
import os
import subprocess
import sys
import time

args = sys.argv[1:]
sinks = {"--stdout": subprocess.DEVNULL, "--stderr": subprocess.DEVNULL}
while len(args) > 2 and args[0] in sinks:
    sinks[args[0]] = open(args[1], "wb")
    args = args[2:]

t = time.perf_counter()
p = subprocess.Popen(args, stdout=sinks["--stdout"], stderr=sinks["--stderr"])
_, status, ru = os.wait4(p.pid, 0)
real = time.perf_counter() - t
code = os.waitstatus_to_exitcode(status)
if code != 0:
    print(f"command failed with exit status {code}: {' '.join(args)}", file=sys.stderr)
    sys.exit(1)
rss = ru.ru_maxrss if sys.platform == "darwin" else ru.ru_maxrss * 1024
print(f"{real:.4f},{ru.ru_utime:.4f},{ru.ru_stime:.4f},{rss}")
