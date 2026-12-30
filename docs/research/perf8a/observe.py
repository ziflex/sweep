"""PERF.8a. Run from the checkout root on a Mac with the two research binaries."""

import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import zlib

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "perf8"))
import measure

CHECKPOINTS = {"0", "5", "10", "20", "idle", "after"}
CYCLES = 20


def vm_summary(pid):
    # Retain only numeric summary lines. Do not log paths, names or addresses.
    try:
        result = subprocess.run(
            ["/usr/bin/vmmap", "-summary", str(pid)],
            capture_output=True,
            timeout=15,
            text=True,
            errors="replace",
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return {"status": type(exc).__name__, "lines": []}
    rows = []
    for line in result.stdout.splitlines():
        line = " ".join(line.split())
        if re.match(
            r"^(MALLOC|VM_ALLOCATE|TOTAL|STACK|Stack|Physical footprint|DefaultMallocZone|MallocHelperZone|REGION TYPE)",
            line,
        ):
            if not any(part in line for part in ("/", "0x", "\\")):
                rows.append(line)
    return {"status": result.returncode, "lines": rows}


def native_sample(meter, code, index):
    with meter.open("ab") as f:
        f.write(code)
    output = meter.with_suffix(".out")
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if output.exists():
            raw = output.read_bytes()
            if raw.endswith(b"\n") and raw.count(b"\n") == index + 1:
                sample = json.loads(raw.splitlines()[-1])
                if sample["request"] != code[0] or sample["task_status"] or not sample["complete"]:
                    raise RuntimeError("incomplete native observation")
                return sample
        time.sleep(0.01)
    raise TimeoutError("native observation")


def session(home, root, case, mode, binary, diagnostic):
    home.mkdir()
    meter = home / "meter"
    meter.touch()
    stages = {}
    direct = mode == "direct"

    def capture(pid, label, pressure=False):
        rss, footprint = measure.memory(pid)
        row = {"rss": rss, "footprint": footprint}
        if diagnostic:
            row["native"] = native_sample(meter, b"R" if pressure else b"S", len(stages))
        if diagnostic and label in CHECKPOINTS:
            row["vmmap"] = vm_summary(pid)
        row["end_footprint"] = measure.memory(pid)[1]
        stages[label] = row

    def observe(pid, stage, reading):
        if stage == "first":
            label = "0"
        elif stage.startswith("rescan" if direct else "browse"):
            label = stage[6:]
        else:
            return
        if int(label) != len(stages):
            raise ValueError("unexpected rescan ordinal")
        capture(pid, label)
        if label == str(CYCLES):
            # Idle only after the last summary has returned. No further TUI input yet.
            time.sleep(30)
            capture(pid, "idle")
            if diagnostic:
                capture(pid, "relief", pressure=True)
                time.sleep(2)
                capture(pid, "after")

    files, width, depth, _ = measure.CASES[case]
    measure.explorer(binary, home, root, CYCLES, False, files, False, direct, 1.0, observe)
    if len(stages) != CYCLES + (4 if diagnostic else 2):
        raise RuntimeError("missing checkpoints")
    return dict(
        case=case,
        mode=mode,
        build="meter" if diagnostic else "release",
        files=files,
        dirs=1 + files // width * (depth + 1),
        stages=stages,
    )


def emit(record):
    # The saved payload contains only aggregate counters from this fixture.
    raw = json.dumps(record, separators=(",", ":")).encode()
    encoded = base64.b64encode(zlib.compress(raw, 9)).decode()
    print(
        "SUMMARY",
        record["case"],
        record["mode"],
        record["build"],
        {
            k: round(v["footprint"] / 2**20, 2)
            for k, v in record["stages"].items()
            if k in CHECKPOINTS
        },
    )
    print("PERF8A", hashlib.sha256(raw).hexdigest(), encoded, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", choices=("long", "large"))
    parser.add_argument("runs", nargs="+", choices=("release", "direct", "review"))
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("requires macOS")
    errors = []
    with tempfile.TemporaryDirectory(dir=".") as tmp:
        base = Path(tmp).resolve()
        root = base / "sample"
        measure.fixture(root, *measure.CASES[args.case])
        for index, run in enumerate(args.runs):
            diagnostic = run != "release"
            binary = Path("target/diag/perf8diag" if diagnostic else "target/release/sweep")
            mode = "review" if run == "review" else "direct"
            try:
                emit(
                    session(
                        base / f"home{index}", root, args.case, mode, binary.resolve(), diagnostic
                    )
                )
            except Exception as exc:
                errors.append((run, type(exc).__name__))
                print(
                    "FAILED",
                    run,
                    type(exc).__name__,
                    str(exc) if isinstance(exc, (TimeoutError, RuntimeError)) else "",
                    flush=True,
                )
    if errors:
        raise RuntimeError(errors)


if __name__ == "__main__":
    main()
