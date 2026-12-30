"""PERF.8b paired terminal experiment. Run from a disposable build directory."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import select
import sys
import tempfile
import time
import zlib

import pyte

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "perf8"))
import measure

ORDERS = ("ABC", "CBA", "BCA", "ACB", "CAB", "BAC")
CLOCK = time.monotonic_ns
MAC = sys.platform == "darwin"


class Screen:
    def __init__(self, pid, fd):
        self.pid = pid
        self.fd = fd
        self.screen = pyte.Screen(140, 24)
        self.stream = pyte.ByteStream(self.screen)
        self.lines = self.screen.display

    def send(self, key):
        now = CLOCK()
        os.write(self.fd, key)
        return now

    def poll(self, start):
        if CLOCK() - start > 90_000_000_000:
            raise TimeoutError("terminal checkpoint")
        if select.select([self.fd], [], [], 0.005)[0]:
            chunk = os.read(self.fd, 65536)
            if not chunk:
                raise EOFError("explorer exited early")
            self.stream.feed(chunk)
            self.lines = self.screen.display
            if any("INCOMPLETE" in s or "PARTIAL:" in s for s in self.lines):
                raise ValueError("incomplete scan")
        return CLOCK()

    def highlighted(self, index):
        i = self.lines[index].find("group")
        return i >= 0 and self.screen.buffer[index][i].reverse

    def wait_for(self, key, match):
        start = self.send(key)
        while True:
            now = self.poll(start)
            if match():
                return (now - start) // 1000

    def view(self, first, settle_ns):
        # Detect replacement with a busy-to-browsing transition. Time a real
        # cursor move on the old tree while replacement is in progress.
        start = CLOCK() if first else self.send(b"r")
        sent = moved = installed = 0
        peak = 0
        during = False
        while True:
            now = self.poll(start)
            busy = "rescan:" in self.lines[22]
            if not first and busy and not sent:
                sent = self.send(b"j")
            if sent and not moved and self.highlighted(4):
                moved = now
                during = busy
            ready = not busy and "Space select" in self.lines[23]
            if ready and (first or sent) and not installed:
                installed = now
            rss, physical = measure.memory(self.pid)
            memory = physical if MAC else rss
            peak = max(peak, memory)
            if installed and now - installed >= settle_ns and (first or moved):
                break

        if not ready or not self.highlighted(3 if first else 4):
            raise RuntimeError("unexpected Explorer cursor or status")
        # No extra scan commands or search while measuring. Restore the cursor
        # only after taking the settled reading.
        up = 0 if first else self.wait_for(b"k", lambda: self.highlighted(3))
        return [
            (installed - start) // 1000 if not first else 0,
            (sent - start) // 1000 if sent else 0,
            (moved - sent) // 1000,
            int(during),
            up,
            peak,
            memory,
            rss,
        ]

    def check_results(self, files):
        self.wait_for(b" ", lambda: "1 selected" in "\n".join(self.lines))
        self.wait_for(b"F", lambda: "Type to search" in "\n".join(self.lines))
        self.wait_for(b"leaf", lambda: f"{files:,} matches" in "\n".join(self.lines))
        self.wait_for(b"\r", lambda: "Enter go to" in "\n".join(self.lines))

    def trace(self):
        data = b""
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline and len(data) < 65536:
            if select.select([self.fd], [], [], 0.1)[0]:
                data += os.read(self.fd, 8192)
                _, sep, rest = data.partition(b"PERF8B_TRACE ")
                if sep and b"\n" in rest:
                    return json.loads(rest.splitlines()[0])
        raise TimeoutError("missing prototype capacity trace")


def session(home, root, arm, cycles, files, settle_ns):
    home.mkdir()
    binary = Path("target/release", "reuse" if arm == "C" else "stock").resolve()
    pid, fd = measure.spawn(
        binary,
        ["explore", "--workers", "2", str(root)],
        home,
        home / "meter",
        fixed=arm == "B" and not MAC,
        cache_off=arm == "B" and MAC,
    )
    try:
        screen = Screen(pid, fd)
        samples = [screen.view(i == 0, settle_ns) for i in range(cycles + 1)]
        screen.check_results(files)
        screen.send(b"q")
        trace = screen.trace() if arm == "C" else []
        if arm == "C" and len(trace) != len(samples):
            raise ValueError("unexpected number of finalized results")
    except BaseException:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
        os.close(fd)
        raise
    measure.finish(pid, fd)
    return samples, trace


def emit(row):
    raw = json.dumps(row, separators=(",", ":")).encode()
    payload = base64.b64encode(zlib.compress(raw, 9)).decode()
    print("PERF8B", hashlib.sha256(raw).hexdigest(), payload, flush=True)


def campaign(case, orders=ORDERS, cycles=10, settle_ns=1_000_000_000):
    files, width, _, _ = measure.CASES[case]
    with tempfile.TemporaryDirectory(dir=".") as tmp:
        base = Path(tmp).resolve()
        root = base / "sample"
        count = measure.fixture(root, *measure.CASES[case])
        if count != 1 + files // width:
            raise ValueError("unexpected fixture")
        # Warm the fixture and both executables before the balanced blocks.
        for arm in "AC":
            session(base / arm, root, arm, 2, files, settle_ns)
        for block, order in enumerate(orders, 1):
            for arm in order:
                samples, trace = session(
                    base / f"{block}{arm}", root, arm, cycles, files, settle_ns
                )
                print("DONE", sys.platform, case, block, arm, samples[-1][6], flush=True)
                emit(
                    dict(
                        host=sys.platform,
                        tree=case,
                        block=block,
                        arm=arm,
                        samples=samples,
                        trace=trace,
                    )
                )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tree", choices=("large", "long"))
    campaign(parser.parse_args().tree)
