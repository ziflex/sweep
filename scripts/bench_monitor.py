#!/usr/bin/env python3
"""Measure Sweep's Criterion benchmarks and compare with matching observations."""

import argparse
import datetime
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import statistics
import subprocess
import sys
import time


TARGETS = ["engine", "finalize", "classify", "plan", "policy", "tui"]
if sys.platform == "darwin":
    TARGETS.append("darwin_scan")

# These groups live in a target with a different name.
GROUPS = {"overlapping_roots": "engine", "render_depth2": "finalize"}
OPTIONS = ["--warm-up-time", "0.25", "--measurement-time", "1",
           "--sample-size", "10", "--nresamples", "10000", "--noplot"]
QUICK = [
    "engine/workers/1", "engine/workers/4", "overlapping_roots/nested",
    "finalize/finish", "finalize/report_depth2_json", "render_depth2/json",
    "classify/100k/classify", "classify/400k/analysis",
    "policy/100k/assess_artifacts", "plan/workspace/build", "plan/workspace/json",
    "tui/100k/global_search_name", "tui/wide100k/open_dir",
    "tui/100k/cursor_move_and_frame_200x60", "tui/review/prepare_and_publish",
]


def target(name):
    group = name.split("/")[0]
    return GROUPS.get(group, group)


def environment():
    if sys.platform == "darwin":
        cpu = subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip()
        system = "macOS " + platform.mac_ver()[0].split(".")[0]
    else:
        fields = {}
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            key, _, value = line.partition(":")
            fields[key.strip()] = value.strip()
        cpu = fields.get("model name") or fields.get("Model")
        if not cpu:
            cpu = f"{fields['CPU implementer']} / {fields['CPU part']}"
        system = "Linux"
    return dict(system=system, arch=platform.machine(), cpu=cpu, cpus=os.cpu_count(),
                image=os.environ.get("ImageOS", "local"),
                rustc=subprocess.check_output(["rustc", "-V"], text=True).strip(),
                options=OPTIONS, method=1)


def inventory(listing, quick):
    names = [line.removesuffix(": benchmark") for line in listing.splitlines()
             if line.endswith(": benchmark")]
    if len(names) != len(set(names)):
        raise ValueError("duplicate Criterion benchmark titles")
    if quick:
        if set(names) != set(QUICK):
            raise ValueError(f"unexpected quick inventory: {sorted(set(names) ^ set(QUICK))}")
    elif {target(name) for name in names} != set(TARGETS):
        raise ValueError("missing or unrecognized benchmark target")
    return set(names)


def validate(row):
    lo, point, hi = (row[k] for k in ("low", "ns", "high"))
    finite = all(type(x) in (float, int) and math.isfinite(x) for x in (lo, point, hi))
    if not finite or not 0 < lo <= point <= hi:
        raise ValueError(f"invalid median or confidence bounds: {row}")


def collect(directory, expected):
    # Criterion can exit successfully after failing to save a measurement.
    # Require a fresh, complete result for every title from the release harness.
    rows = {}
    seen = set()
    for path in directory.glob("**/new/benchmark.json"):
        info = json.loads(path.read_text())
        name = info["full_id"]
        if name in rows or info["title"] in seen:
            raise ValueError(f"duplicate result for {name}")
        seen.add(info["title"])
        estimate = json.loads(path.with_name("estimates.json").read_text())["median"]
        interval = estimate["confidence_interval"]
        row = dict(ns=estimate["point_estimate"], low=interval["lower_bound"], high=interval["upper_bound"])
        validate(row)
        samples = json.loads(path.with_name("sample.json").read_text())
        if len(samples["iters"]) < 10 or len(samples["iters"]) != len(samples["times"]):
            raise ValueError(f"incomplete samples for {name}")
        rows[name] = row
    if not expected or seen != expected:
        raise ValueError(f"inventory mismatch: {sorted(seen ^ expected)}")
    return rows


def measure(out, quick):
    env = environment()
    out.mkdir(parents=True, exist_ok=False)
    command = ["cargo", "bench", "--locked"]
    for suite in TARGETS:
        command += ["--bench", suite]
    command += ["--"]
    if quick:
        command.append("^(" + "|".join(map(re.escape, QUICK)) + ")$")
    home = out.resolve() / "criterion"
    settings = dict(os.environ, CRITERION_HOME=str(home))
    start = time.monotonic()
    with (out / "cargo.log").open("w") as log:
        listing = subprocess.check_output(command + ["--list"], env=settings, stderr=log, text=True)
        (out / "inventory.txt").write_text(listing)
        expected = inventory(listing, quick)
        built = time.monotonic()
        print(f"Measuring {len(expected)} cases", flush=True)
        subprocess.run(command + OPTIONS, env=settings, stdout=log, stderr=log, check=True)
    return dict(sha=subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
                time=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
                run=os.environ.get("GITHUB_RUN_ID"), image_version=os.environ.get("ImageVersion"),
                environment=env, command=command + OPTIONS, quick=quick,
                build_and_list_s=round(built - start, 2), measurement_s=round(time.monotonic() - built, 2),
                suites={s: hashlib.sha256(Path(f"benches/{s}.rs").read_bytes()).hexdigest() for s in TARGETS},
                rows=collect(home, expected))


def compare(row, previous):
    """Return the relative change and whether the slowdown warrants review."""
    for sample in previous:
        validate(sample)
    values = [sample["ns"] for sample in previous]
    center = statistics.median(values)
    deviation = statistics.median(abs(v - center) for v in values)
    separated = row["low"] > statistics.median(sample["high"] for sample in previous)
    change = (row["ns"] - center) / center
    alert = change >= 0.15 and separated and row["ns"] - center > 3 * deviation
    return center, change, alert


def duration(ns):
    for scale, unit in [(1e9, "s"), (1e6, "ms"), (1e3, "µs"), (1, "ns")]:
        if ns >= scale or scale == 1:
            return f"{ns / scale:.4g} {unit}"


def report(current, history, base=None):
    env = current["environment"]
    compatible = [r for r in history if r["environment"] == env and not r["quick"]]
    sources = [base] if base is not None else compatible[-5:]
    table = []
    warnings = []
    compared = 0
    for name, row in sorted(current["rows"].items()):
        suite = target(name)
        series = []
        for source in sources:
            matches = source["environment"] == env and source["suites"].get(suite) == current["suites"][suite]
            series.append(source["rows"].get(name) if matches else None)
        previous = [measurement for measurement in series if measurement is not None]
        reference = delta = "—"
        status = "No comparable baseline"
        if previous:
            compared += 1
            center, change, alert = compare(row, previous)
            reference = duration(center)
            delta = f"{change:+.1%}"
            status = "1 run" if len(previous) == 1 else f"{len(previous)} runs"
            if alert:
                status = "**Check slowdown**"
                warnings.append(f"{name} {delta} ({reference} → {duration(row['ns'])})")
        line = f"| `{name}` | {duration(row['ns'])} | {reference} | {delta} | {status} |"
        if len(sources) > 1:
            line += " " + " → ".join(duration(m["ns"]) if m else "—" for m in series) + " |"
        table.append(line)

    lines = [
        f"## Sweep performance · {env['system']} {env['arch']}",
        f"`{current['sha'][:12]}` · {current['time']} · {env['cpu']} ({env['cpus']} CPUs) · {env['rustc']}",
        f"{len(table)} measured, {compared} compared, **{len(warnings)} possible slowdowns**. "
        f"Build and discovery took {current['build_and_list_s']} s, measurements took {current['measurement_s']} s.",
    ]
    if sources:
        label = "Same-runner PR base" if base else "Recent matching main runs (oldest first)"
        lines.append(label + " — " + ", ".join(f"`{r['sha'][:12]}` ({r['time'][:10]})" for r in sources))
        removed = sorted(set(sources[-1]["rows"]) - set(current["rows"]))
        if removed:
            lines.append("Missing since the last reference — " + ", ".join(f"`{n}`" for n in removed))
    if not compared:
        lines.append("No comparable baseline. This run cannot establish a regression.")
    if warnings:
        lines.append("### Review these changes\n\n" + "\n".join(f"- {w}" for w in warnings))
    lines.append("Lower is faster. Review increases of at least 15% that clear the uncertainty and "
                 "historical variability checks. Timing is advisory.")
    header = "| Benchmark | Median | Reference | Change | Evidence |"
    alignment = "|---|---:|---:|---:|---|"
    if len(sources) > 1:
        header += " Prior medians, oldest first |"
        alignment += "---|"
    lines.append("\n".join([header, alignment, *table]))
    return "\n\n".join(lines) + "\n", warnings


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="fresh result directory")
    parser.add_argument("--quick", action="store_true", help="run the PR subset")
    reference = parser.add_mutually_exclusive_group()
    reference.add_argument("--history", type=Path, help="main observations in chronological JSON Lines order")
    reference.add_argument("--base", type=Path, help="same-runner PR base observation")
    args = parser.parse_args()
    current = measure(args.out, args.quick)
    history = [json.loads(line) for line in args.history.read_text().splitlines()] if args.history else []
    base = json.loads(args.base.read_text()) if args.base else None
    if args.base and (not base or base["quick"] != current["quick"]):
        raise ValueError("base and candidate must use the same selection")
    summary, warnings = report(current, history, base)
    (args.out / "summary.md").write_text(summary)
    (args.out / "observation.json").write_text(json.dumps(current, sort_keys=True) + "\n")
    print(summary)
    if warnings and os.environ.get("GITHUB_ACTIONS"):
        print(f"::warning::{len(warnings)} possible performance regressions. See the job summary.")


if __name__ == "__main__":
    main()
