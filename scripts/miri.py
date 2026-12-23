#!/usr/bin/env python3
"""Qualify the portable library tests listed in miri.txt. See docs/miri.md."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time


INVENTORY = Path(__file__).with_name("miri.txt")
# CI names one dated nightly. Elsewhere the installed nightly is used.
TOOLCHAIN = os.environ.get("SWEEP_NIGHTLY") or "nightly"
MIRI = [
    "cargo", f"+{TOOLCHAIN}", "miri", "test", "--locked", "--lib",
    "--target", "x86_64-unknown-linux-gnu", "--",
    "-Z", "unstable-options", "--format=json",
]


def inventory(text):
    """Each paragraph declares one family and its reason, then exact test IDs."""
    tests = {}
    for paragraph in text.strip().split("\n\n"):
        header, *names = paragraph.splitlines()
        category, family, reason = header.split(maxsplit=2)
        if category not in ("A", "B", "C", "native") or not names or not reason.strip():
            raise ValueError(f"invalid family: {header}")
        for name in names:
            if not all(part.isidentifier() for part in name.split("::")):
                raise ValueError(f"invalid test ID: {name!r}")
            if name in tests:
                raise ValueError(f"duplicate test ID: {name}")
            tests[name] = (category, family)
    if not selected_ids(tests):
        raise ValueError("empty Miri selection")
    return tests


def selected_ids(tests):
    return {name for name, (category, _) in tests.items() if category in ("A", "B")}


def require_ids(expected, names):
    seen = set()
    for name in names:
        if name in seen:
            raise ValueError(f"duplicate result: {name}")
        seen.add(name)
    if seen != expected:
        raise ValueError(f"missing: {sorted(expected - seen)}, unexpected: {sorted(seen - expected)}")


def check_native(expected, lines):
    # The unfiltered --all-targets run also contains binaries and integration suites.
    passed = []
    for line in lines:
        if line.startswith("test ") and line.rstrip().endswith(" ... ok"):
            passed.append(line.split()[1])
        if line.startswith("test result:"):
            if set(passed) == expected and line.startswith("test result: ok."):
                require_ids(expected, passed)
                return
            passed.clear()
    raise ValueError("no complete native library suite matched the inventory")


def check_discovery(expected, events):
    start, *rows, end = events
    if (start["type"] != "suite" or start["event"] != "discovery"
            or end["type"] != "suite" or end["event"] != "completed"
            or end["tests"] != len(expected) or end["ignored"] != 0):
        raise ValueError(f"incomplete discovery: {start}, {end}")
    for row in rows:
        if row["type"] != "test" or row["event"] != "discovered" or row["ignore"] is not False:
            raise ValueError(f"unexpected or ignored test: {row}")
    require_ids(expected, (row["name"] for row in rows))


def check_run(selected, events):
    start, *rows, end = events
    if (start["type"] != "suite" or start["event"] != "started"
            or start["test_count"] != len(selected)):
        raise ValueError(f"unexpected suite start: {start}")
    running = set()
    passed = []
    for row in rows:
        name = row["name"]
        if row["type"] != "test" or name not in selected:
            raise ValueError(f"unexpected test: {row}")
        if row["event"] == "started" and name not in running:
            running.add(name)
        elif row["event"] == "ok" and name in running:
            running.remove(name)
            passed.append(name)
        else:
            raise ValueError(f"unexpected test event: {row}")
    require_ids(selected, passed)
    if (running or end["type"] != "suite" or end["event"] != "ok"
            or end["passed"] != len(selected) or end["failed"] or end["ignored"] or end["measured"]):
        raise ValueError(f"incomplete suite: {end}, still running: {sorted(running)}")


def run(args, *, show=False):
    started = time.monotonic()
    lines = []
    with subprocess.Popen(MIRI + args, stdout=subprocess.PIPE, text=True) as process:
        for line in process.stdout:
            if show:
                print(line, end="", flush=True)
            lines.append(line)
        if process.wait():
            if not show:
                sys.stderr.writelines(lines)
            raise ValueError(f"cargo miri exited with {process.returncode}")
    print(f"{args[0]} wall time: {time.monotonic() - started:.2f}s", flush=True)
    return [json.loads(line) for line in lines]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--native-log", type=Path, help="check Linux cargo test --all-targets stdout")
    options.add_argument("--check", action="store_true", help="only reconcile Miri discovery")
    args = parser.parse_args()
    tests = inventory(INVENTORY.read_text(encoding="utf-8"))
    selected = selected_ids(tests)
    if args.native_log:
        with args.native_log.open(encoding="utf-8") as log:
            check_native(set(tests), log)
        print(f"Verified {len(tests)} native library passes")
        return
    check_discovery(set(tests), run(["--list"]))
    print(f"Verified {len(tests)} library IDs, selected {len(selected)} for Miri", flush=True)
    if not args.check:
        check_run(selected, run(["--exact", "--report-time", *sorted(selected)], show=True))


if __name__ == "__main__":
    try:
        main()
    except (KeyError, TypeError, ValueError, OSError) as error:
        sys.exit(f"Miri qualification failed: {error}")
