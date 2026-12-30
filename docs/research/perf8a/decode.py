"""Read PERF8A lines from the measurement jobs or local replay, emit aggregate JSON or TSV."""

import argparse
import base64
import csv
import hashlib
import json
import sys
import zlib


def decode(line):
    digest, payload = line.split("PERF8A ", 1)[1].split()
    raw = zlib.decompress(base64.b64decode(payload, validate=True))
    if hashlib.sha256(raw).hexdigest() != digest:
        raise ValueError("record digest mismatch")
    row = json.loads(raw)
    paired = "trial" in row
    diagnostic = row["build"] == "meter"
    expected = [str(i) for i in range(11 if paired else 21)]
    if not paired:
        expected.append("idle")
    if diagnostic:
        expected.extend(("relief", "after"))
    if list(row["stages"]) != expected:
        raise ValueError("missing or reordered observation")
    for label, stage in row["stages"].items():
        if stage["footprint"] <= 0 or stage["rss"] <= 0:
            raise ValueError("missing process memory")
        if ("native" in stage) != diagnostic:
            raise ValueError("wrong build for native counters")
        if diagnostic:
            n = stage["native"]
            if n["request"] != ord("R" if label == "relief" else "S"):
                raise ValueError("unexpected allocator request")
            if n["task_status"] or not n["complete"] or not n["tags"]:
                raise ValueError("incomplete native census")
    return row


def validate_campaign(rows):
    expected = set()
    for case in ("large", "long"):
        expected.add((case, "release", "direct", None))
        for mode in ("direct", "review"):
            expected.add((case, "meter", mode, None))
        for trial in range(1, 5):
            expected.add((case, "release", "direct", trial))
    for row in rows:
        trial = row.get("trial")
        key = (row["case"], row["build"], row["mode"], trial)
        if key not in expected:
            raise ValueError(f"unexpected or duplicate session {key}")
        expected.remove(key)
        if trial and row["cache_off"] != (trial in (2, 3)):
            raise ValueError(f"wrong allocator control {key}")
        if row["build"] == "meter":
            maps = {k: v["vmmap"] for k, v in row["stages"].items() if "vmmap" in v}
            if set(maps) != {"0", "5", "10", "20", "idle", "after"}:
                raise ValueError(f"missing vmmap checkpoint {key}")
            for m in maps.values():
                if m["status"] or not any(x.startswith("MALLOC_LARGE ") for x in m["lines"]):
                    raise ValueError(f"missing vmmap summary {key}")
    if expected:
        raise ValueError(f"missing sessions {expected}")


def samples(rows, writer):
    counters = "live in_use reserved blocks physical compressed reusable relief".split()
    tags = ("3", "6")
    metrics = ("count", "mapped", "resident", "dirty")
    writer.writerow(
        "tree build mode trial setting stage footprint rss end_footprint".split()
        + counters
        + [f"tag{tag}_{metric}" for tag in tags for metric in metrics]
    )
    for r in rows:
        setting = "MallocLargeCache=0" if r.get("cache_off") else "default"
        for label, s in r["stages"].items():
            n = s.get("native", {})
            fields = [r["case"], r["build"], r["mode"], r.get("trial", "-"), setting, label]
            fields.extend([s["footprint"], s["rss"], s.get("end_footprint", "-")])
            fields.extend(n.get(k, "-") for k in counters)
            for tag in tags:
                fields.extend(n["tags"].get(tag, [0] * 4)[:4] if n else ["-"] * 4)
            writer.writerow(fields)


def regions(rows, writer):
    # Keep the displayed units and rounding of the Apple tool.
    writer.writerow("tree mode stage region virtual resident dirty count".split())
    for r in rows:
        for label, s in r["stages"].items():
            for line in s.get("vmmap", {}).get("lines", []):
                if line.startswith(("MALLOC_LARGE ", "MALLOC_REALLOC ")):
                    parts = line.split(" see ")[0].split()
                    region = " ".join(parts[:-8])
                    writer.writerow([r["case"], r["mode"], label, region, *parts[-8:-5], parts[-1]])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--table", choices=("samples", "regions"), help="requires both job logs")
    args = parser.parse_args()
    records = [decode(line) for line in sys.stdin if "PERF8A " in line]
    if not records:
        parser.error("no PERF8A records")
    if args.table:
        validate_campaign(records)
        emit = samples if args.table == "samples" else regions
        emit(records, csv.writer(sys.stdout, delimiter="\t", lineterminator="\n"))
    else:
        for record in records:
            print(json.dumps(record, separators=(",", ":")))
