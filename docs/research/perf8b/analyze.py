"""Validate the job logs and summarize paired trials. Uses only the standard library."""

import argparse
import base64
import csv
import hashlib
import json
import math
from statistics import median
import sys
import zlib

ORDERS = ("ABC", "CBA", "BCA", "ACB", "CAB", "BAC")
TREES = {"long": 101001, "large": 404001}
MIB = 1 << 20
HEADER = (
    "tree block arm cycle rescan_us status_us down_us during up_us peak settled rss "
    "start_nodes start_names pre_nodes pre_names final_nodes final_names"
).split()


def decode(host, stream):
    expected = [(t, b, a) for t in TREES for b, order in enumerate(ORDERS, 1) for a in order]
    sessions = []
    for line in stream:
        if "PERF8B " not in line:
            continue
        digest, encoded = line.split("PERF8B ", 1)[1].split()
        raw = zlib.decompress(base64.b64decode(encoded, validate=True))
        if hashlib.sha256(raw).hexdigest() != digest:
            raise ValueError("digest mismatch")
        row = json.loads(raw)
        tree, block, arm = row["tree"], row["block"], row["arm"]
        if row["host"] != host or not expected or (tree, block, arm) != expected.pop(0):
            raise ValueError("wrong host, tree, order or duplicate session")
        trace = row["trace"]
        if len(row["samples"]) != 11 or len(trace) != (11 if arm == "C" else 0):
            raise ValueError("incomplete session")
        for i, values in enumerate(row["samples"]):
            elapsed, status, down, during, up, peak, settled, rss = values
            if not 0 < settled <= peak or rss <= 0 or (host == "linux" and rss != settled):
                raise ValueError("invalid memory measurement")
            if i:
                if min(elapsed, status, down, up) <= 0 or status >= elapsed or during not in (0, 1):
                    raise ValueError("invalid terminal measurement")
            elif any(values[:5]):
                raise ValueError("unexpected navigation on first view")
            caps = trace[i] if trace else ["-"] * 6
            if trace:
                nodes, names, before_nodes, before_names, count, size = caps
                if count != TREES[tree] or not 0 < size <= before_names or count > before_nodes:
                    raise ValueError("inconsistent final capacity")
                if nodes * 88 + names > 48 * MIB or min(caps) < 0:
                    raise ValueError("spare capacity outside bound")
            sessions.append([tree, block, arm, i, *values, *caps])
    if expected:
        raise ValueError("missing sessions")
    writer = csv.writer(sys.stdout, delimiter="\t", lineterminator="\n")
    writer.writerows([HEADER, *sessions])


def p95(samples):
    return sorted(samples)[math.ceil(0.95 * len(samples)) - 1] if samples else math.nan


def summarize(path):
    with open(path, newline="") as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    expected = [
        (t, str(b), a, str(i))
        for t in TREES
        for b, order in enumerate(ORDERS, 1)
        for a in order
        for i in range(11)
    ]
    if [tuple(r[k] for k in HEADER[:4]) for r in rows] != expected:
        raise ValueError("invalid table order or missing data")
    print(path)
    memory, timing = [], []
    for tree in ("large", "long"):
        for arm in "ABC":
            runs = [
                [r for r in rows if (r["tree"], r["block"], r["arm"]) == (tree, str(b), arm)]
                for b in range(1, 7)
            ]
            scans = [r for run in runs for r in run[1:]]
            times = [median(int(r["rescan_us"]) for r in run[1:]) / 1000 for run in runs]
            down = [int(r["down_us"]) / 1000 for r in scans if r["during"] == "1"]
            up = [int(r["up_us"]) / 1000 for r in scans]
            retained = [[int(run[i]["settled"]) / MIB for run in runs] for i in (0, 1, 10)]
            peak = [max(int(r["peak"]) for r in run[1:]) / MIB for run in runs]
            if arm == "A":
                base, last = times, retained[-1]
            ratios = [100 * (t / ref - 1) for t, ref in zip(times, base)]
            savings = [ref - x for x, ref in zip(retained[-1], last)]
            growth = [r10 - r1 for r10, r1 in zip(retained[2], retained[1])]
            label = {"A": "Stock", "B": "Setting", "C": "Reuse"}[arm]
            prefix = f"| {tree.title()} | {label} | "
            sizes = [*retained, peak, growth]
            memory.append(prefix + " | ".join(f"{median(x):.2f}" for x in sizes) + " |")
            change = "Reference"
            if arm != "A":
                change = (
                    f"{median(ratios):+.1f}% ({min(ratios):+.1f}% to {max(ratios):+.1f}%)"
                ).replace("-", "−")
            timing.append(
                prefix + f"{median(times):.1f} | {change} | {p95(down):.2f} | {p95(up):.2f} |"
            )
            print(
                f"{tree} {arm}   busy {len(down)}/{len(scans)}   "
                f"faster {sum(r < 0 for r in ratios)}/6   "
                f"paired R10 saving {median(savings):.2f} MiB "
                f"({min(savings):.2f} to {max(savings):.2f})"
            )
    print("\n| Tree | Arm | First | R1 | R10 | Peak | R10 − R1 |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: |")
    print(*memory, sep="\n")
    print("\n| Tree | Arm | Rescan | Paired time change (range) | Busy key p95 | Idle key p95 |")
    print("| --- | --- | ---: | ---: | ---: | ---: |")
    print(*timing, sep="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--decode", choices=("darwin", "linux"))
    parser.add_argument("tables", nargs="*")
    args = parser.parse_args()
    if args.decode:
        decode(args.decode, sys.stdin)
    elif args.tables:
        for path in args.tables:
            summarize(path)
    else:
        parser.error("supply --decode or one or more tables")
