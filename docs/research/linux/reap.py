"""Run a test command with an orphan reaper in a container without a reaping init."""
import ctypes
import os
import sys

if len(sys.argv) < 2:
    sys.exit("usage: python3 reap.py COMMAND [ARG...]")
libc = ctypes.CDLL(None, use_errno=True)
PR_SET_CHILD_SUBREAPER = 36
if libc.prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0):
    raise OSError(ctypes.get_errno(), "prctl(PR_SET_CHILD_SUBREAPER)")
child = os.posix_spawnp(sys.argv[1], sys.argv[1:], os.environ)
orphans = 0
while True:
    try:
        pid, status = os.wait()
    except ChildProcessError:
        break
    if pid == child:
        code = os.waitstatus_to_exitcode(status)
    else:
        orphans += 1
print(f"reaper collected {orphans} orphans, command status {code}", file=sys.stderr)
sys.exit(code if code >= 0 else 128 - code)
