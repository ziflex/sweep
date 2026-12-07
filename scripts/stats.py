#!/usr/bin/env python3
"""Summarises scripts/bench.sh runs: median, min, max, CV of wall time;
median user+sys CPU, CPU utilisation and peak RSS. Usage: stats.py runs.csv"""
import csv
import statistics
import sys
from collections import OrderedDict

rows = OrderedDict()
with open(sys.argv[1]) as f:
    for r in csv.DictReader(f):
        rows.setdefault((r["case"], r["impl"]), []).append(r)

print("| case | impl | wall median (s) | min–max (s) | CV | CPU user+sys (s) | CPU % | peak RSS (MB) |")
print("|---|---|---|---|---|---|---|---|")
for (case, impl), rs in rows.items():
    real = [float(r["real"]) for r in rs]
    cpu = [float(r["user"]) + float(r["sys"]) for r in rs]
    rss = [int(r["rss"]) / 1048576 for r in rs]
    med = statistics.median(real)
    cv = statistics.pstdev(real) / statistics.mean(real) if statistics.mean(real) > 0 else 0.0
    cpu_med = statistics.median(cpu)
    util = cpu_med / med * 100 if med > 0 else 0.0
    print(f"| {case} | {impl} | {med:.3f} | {min(real):.3f}–{max(real):.3f} | {cv:.0%} | {cpu_med:.3f} | {util:.0f} | {statistics.median(rss):.1f} |")
