#!/usr/bin/env python3
"""Summarises scripts/bench.sh runs: median, min, max, CV of wall time;
median user+sys CPU, CPU utilisation and peak RSS. Usage: stats.py runs.csv

scripts/bench_gdu.py imports `summarise` so that both benchmarks define
these figures the same way."""
import csv
import statistics
import sys
from collections import OrderedDict


def summarise(samples):
    """Figures for one case from (real, user, sys, rss) samples: seconds and
    bytes in, seconds, bytes and ratios out."""
    real = [s[0] for s in samples]
    cpu = statistics.median(s[1] + s[2] for s in samples)
    median = statistics.median(real)
    mean = statistics.mean(real)
    return {
        "median": median,
        "min": min(real),
        "max": max(real),
        "cv": statistics.pstdev(real) / mean if mean > 0 else 0.0,
        "cpu": cpu,
        "utilisation": cpu / median if median > 0 else 0.0,
        "rss": statistics.median(s[3] for s in samples),
    }


def main():
    rows = OrderedDict()
    with open(sys.argv[1]) as f:
        for r in csv.DictReader(f):
            sample = (float(r["real"]), float(r["user"]), float(r["sys"]), int(r["rss"]))
            rows.setdefault((r["case"], r["impl"]), []).append(sample)

    print("| case | impl | wall median (s) | min–max (s) | CV | CPU user+sys (s) | CPU % | peak RSS (MB) |")
    print("|---|---|---|---|---|---|---|---|")
    for (case, impl), samples in rows.items():
        s = summarise(samples)
        print(f"| {case} | {impl} | {s['median']:.3f} | {s['min']:.3f}–{s['max']:.3f} | {s['cv']:.0%} "
              f"| {s['cpu']:.3f} | {s['utilisation'] * 100:.0f} | {s['rss'] / 1048576:.1f} |")


if __name__ == "__main__":
    main()
