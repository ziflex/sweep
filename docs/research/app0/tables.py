"""Verify saved observations and print Markdown. No fixture or native tools needed."""
import csv
import json
from pathlib import Path
from statistics import median
import sys

from fixtures import ATLAS, BEACON, OTHER, COMMON, MAC, LINUX

EXPECTED = {
    "absent": "none here", "elsewhere": "none here", "denied": "incomplete",
    "lost-root": "one visible", "duplicate": "two paths", "namesake": "one visible",
    "missing-target": "unknown size", "bad-image": "unknown size", "priority": "unknown size",
    "escape": "unresolved", "complex": "unknown size", "hidden": "masked",
    "partial": "one visible", "conflict": "one visible", "suffix": "one visible",
    "one": "one visible", "other-writer": "one visible", "restored": "one visible",
    "system": "one visible", "two-refs": "one visible", "override": "one visible",
    "relative": "one visible",
}
BAD = {"missing", "malformed", "oversized", "changed", "fifo", "symlink"}


def decision(facts, scan):
    # Same evidence, same answer. No case, fixture truth or history as inputs.
    refs = [v for v in facts["refs"].values() if v[0] == ATLAS]
    if any(v[2] == "hidden" for v in refs):
        return "masked"
    paths = {v[3] for v in refs if v[3]}
    if any(v[3] is None and v[2] != "shadowed" for v in refs):
        return "unknown size"
    if paths:
        return "one visible" if len(paths) == 1 else "two paths"
    if not scan["complete"]:
        return "incomplete"
    if facts["gaps"] or set(facts["payloads"]) - {v[3] for v in facts["refs"].values()}:
        return "unresolved"
    return "none here"


def expected_refs(case, mac, first, second, beacon, info):
    # Independently spell out which declarations survive and what each must bind.
    duplicate = case in ("duplicate", "namesake", "lost-root")
    other = OTHER if case == "namesake" else ATLAS
    no_record = BAD | {"absent", "elsewhere", "denied", "lost-root"}
    if mac:
        plist = "/Contents/Info.plist"
        refs = {beacon + plist: [BEACON, "Beacon", "binary", beacon]}
        if case not in no_record | {"escape"}:
            refs[info] = [ATLAS, "Atlas", "XML", None if case == "missing-target" else first]
        if duplicate:
            refs[second + plist] = [other, "Atlas", "binary", second]
        if case == "system":
            clock = "/System/Applications/Clock.app"
            refs[clock + plist] = ["org.example.Clock", "Clock", "XML", clock]
        return refs

    user = "/redirect/data/applications" if case == "override" else "/home/.local/share/applications"
    refs = {f"{user}/{BEACON}.desktop": [BEACON, "Beacon", "no-display", beacon]}
    if case not in no_record:
        shadow = case in ("duplicate", "hidden", "priority")
        unresolved = case in ("missing-target", "bad-image", "escape", "complex")
        refs[info] = [ATLAS, "Atlas", "shadowed" if shadow else "first", None if unresolved else first]
    if duplicate:
        refs[f"{user}/{other}.desktop"] = [other, "Atlas", "first", second]
    if case == "two-refs":
        refs[f"{user}/{ATLAS}.Edit.desktop"] = [ATLAS + ".Edit", "Atlas Editor", "first", first]
    if case == "hidden":
        refs[f"{user}/{ATLAS}.desktop"] = [ATLAS, "Atlas", "hidden", first]
    if case == "priority":
        refs[f"{user}/{ATLAS}.desktop"] = [ATLAS, "Atlas", "first", None]
    return refs


def verify_case(row, mac):
    case, s, f = row["case"], row["scan"], row["evidence"]
    expected = "unresolved" if case in BAD else EXPECTED[case]
    if not mac and case == "escape":
        expected = "unknown size"
    assert decision(f, s) == expected, (case, expected, decision(f, s))
    assert s["sweep"] == s["walk"] and s["overlap"] == ["covered", "covered", "duplicate"]
    assert s["lower"] == (not s["complete"]) == (case in ("partial", "denied", "lost-root"))
    assert sum(s["issues"].values()) == len(s["unreadable"])
    assert f["opens"] == sum(p.count("/") for p in f["reads"])
    assert s["link_paths"] == 2
    assert set(f) == {"claims", "data", "refs", "reads", "gaps", "opens", "payloads", "non_utf8_plists"}
    assert set(f["non_utf8_plists"]) == {p for p, v in f["refs"].items() if v[2] == "binary"}

    first = "/Applications/Atlas.app" if mac else "/opt/Atlas.AppImage"
    second = "/home/Applications/Renamed.app" if mac else "/home/bin/Renamed.AppImage"
    beacon = "/home/Applications/Beacon.app" if mac else "/home/bin/beacon"
    info = first + "/Contents/Info.plist" if mac else "/usr/share/applications/org.example.Atlas.desktop"
    absent = {"absent", "elsewhere", "denied", "missing-target", "bad-image"}
    if mac:
        absent |= BAD | {"lost-root", "escape"}
    files = {beacon}
    if case not in absent:
        files.add(first)
    if case in ("duplicate", "namesake", "lost-root"):
        files.add(second)
    if case == "system":
        files.add("/System/Applications/Clock.app")
    assert set(f["payloads"]) == files, case
    if f["payloads"] != s["measured"]:
        raise ValueError(f"{case} measurement mismatch")
    if f["refs"] != expected_refs(case, mac, first, second, beacon, info):
        raise ValueError(f"{case} reference mismatch")
    if second in files:
        assert f["payloads"][second][0] >= 24577
    if case == "bad-image":
        assert row["rejected_file_bytes"] == 0 and f["gaps"][first] == "no type 2 marker"
    if case in ("oversized", "fifo", "symlink", "changed", "missing"):
        assert info not in f["reads"]
    if case in BAD and (mac or case != "missing"):
        why = {"fifo": "wrong kind", "symlink": "wrong kind",
               "malformed": "invalid plist" if mac else "invalid desktop"}.get(case, case)
        assert f["gaps"][info] == why
    if case == "suffix":
        assert f["gaps"] == {"/Applications/Empty.app/Contents/Info.plist": "missing"}
    if case == "conflict":
        assert f["claims"] == {first: ["installer", "cask"] if mac else ["dpkg", "flatpak", "snap"]}
    elif case == "system":
        assert f["claims"] == {"/System/Applications/Clock.app": ["system scope"]}
    else:
        assert not f["claims"]
    if case == "partial":
        assert any(not v[4] for v in f["data"].values())
        assert f["payloads"][first][2] == (not mac)
    if case == "override":
        for key in ("cache", "config", "data", "state"):
            assert row["env"][f"XDG_{key.upper()}_HOME"] == f"/redirect/{key}"
            assert f"/redirect/{key}/{ATLAS}" in f["data"]
        assert f"/redirect/data/applications/{BEACON}.desktop" in f["refs"]
    if case == "relative":
        for key in ("CACHE", "CONFIG", "DATA", "STATE"):
            assert row["env"][f"XDG_{key}_HOME"] == "invalid/relative"
    return expected


def verify_links(row, mac):
    data = row["evidence"]["data"]
    assert len(data) == 8
    actual = {(p, v[1]) for p, v in data.items() if v[1]}
    expected = {
        (f"/home/Library/Caches/{ATLAS}", ATLAS),
        (f"/home/Library/Caches/{BEACON}", BEACON),
        (f"/home/Library/Application Support/{ATLAS}", ATLAS),
        (f"/home/Library/Preferences/{ATLAS}.plist", ATLAS),
        (f"/home/Library/Containers/{ATLAS}", ATLAS),
    } if mac else {(f"/home/.var/app/{ATLAS}/cache", ATLAS)}
    if actual != expected:
        raise ValueError(f"association mismatch: {sorted(actual ^ expected)}")
    if "truth" not in row:
        return
    truth = row["truth"]
    assert set(data) == set(truth)
    wanted = {(p, app) for p, apps in truth.items() for app in apps}
    assert len(wanted) == (8 if row["case"] == "one" else 7)
    assert len(actual) == (5 if mac else 1)
    return (len(wanted), len(actual & wanted), len(wanted - actual), len(actual - wanted),
            len(data) - len(actual))


def show_cases(directory, mac):
    with (directory / "cases.jsonl").open() as raw:
        rows = [json.loads(line) for line in raw]
    assert [r["case"] for r in rows] == COMMON + (MAC if mac else LINUX)
    by_case = {r["case"]: r for r in rows}
    scores = {r["case"]: verify_links(r, mac) for r in rows}
    assert scores["one"] and scores["other-writer"]
    for left, right in [("one", "restored"), ("one", "other-writer"), ("absent", "elsewhere")]:
        for key in ["scan", "evidence"]:
            assert by_case[left][key] == by_case[right][key], (left, right, key)
    if not mac:
        assert by_case["one"]["evidence"] == by_case["relative"]["evidence"]
    reads = by_case["one"]["evidence"]["reads"]
    print("\n| Case | Expected Atlas result | Observed payloads · reads | Decision | Evidence or gap | Scan coverage |")
    print("|---|---|---|---|---|---|")
    for row in rows:
        expected = verify_case(row, mac)
        s, f = row["scan"], row["evidence"]
        case = row["case"]
        refs = [f"{v[0]} {v[2]}" for v in f["refs"].values() if v[0] != BEACON]
        gaps = list(f["gaps"].values())
        claims = [claim for claims in f["claims"].values() for claim in claims]
        if case == "missing" and not mac:
            gaps.append("image only")
        why = ", ".join(refs + gaps + claims) or "no Atlas record"
        scope = ", ".join(s["unreadable"]) or "complete"
        print(f"| {case} | {expected} | {len(f['payloads'])} · {len(f['reads'])} | "
              f"{decision(f, s)} | {why} | {scope} |")

    print("\n### Identifier candidates\n")
    print("| History | True links | Correct | Missed | False | Paths with no candidate |")
    print("|---|---:|---:|---:|---:|---:|")
    for row in rows[:2]:
        print("|", row["case"], "|", " | ".join(map(str, scores[row["case"]])), "|")
    one = rows[0]
    print("\n| Observed path in the first fixture | Scope or identifier hint | Logical B | Allocated B |")
    print("|---|---|---:|---:|")
    for p, (logical, alloc, _) in sorted(one["evidence"]["payloads"].items()):
        kind = "bundle subtree" if mac else ("image candidate" if p.endswith(".AppImage") else "target file")
        print(f"| `{p}` | {kind} | {logical} | {alloc} |")
    for p, (kind, app, logical, alloc, _) in one["evidence"]["data"].items():
        print(f"| `{p}` | {kind} · {app or 'unassigned'} | {logical} | {alloc} |")
    print("\n### Accounting\n")
    print("| Scope | Entries | Logical B | Allocated B | Unique B |")
    print("|---|---:|---:|---:|---:|")
    for name, part in [("all roots", one["scan"]), *one["selection"].items()]:
        assert part["walk"] == part["sweep"] and part["complete"]
        assert part["link_paths"] == (1 if name == "cache" else 2)
        assert (part["sweep"][1] > part["sweep"][2]) == (name != "cache")
        print(f"| {name} | {part['entries']} |", " | ".join(map(str, part["sweep"])), "|")
    print("\nCache unique in the full scan was", one["selection"]["cache"]["whole_scan_cache_unique"], "B.")
    return len(reads), sum(reads.values())


def show_cost(directory, expected_reads):
    with (directory / "cost.tsv").open() as raw:
        rows = list(csv.DictReader(raw, delimiter="\t"))
    assert len(rows) == 24
    print("\n### Paired cost\n")
    print("| Extra files | Entries | Allocated B | Scan ms (base / plus) | Scan peak MiB (base / plus) | "
          "Decode + bridge ms | Helper ms | Within helper ms | Helper peak MiB | Reads / B | Full plus ms |")
    print("|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for extra in ("0", "3000"):
        group = [r for r in rows if r["extra"] == extra]
        assert [(int(r["trial"]), r["mode"]) for r in group] == [
            (i, mode) for i in range(1, 7)
            for mode in (("base", "plus") if i % 2 else ("plus", "base"))]
        for key in ("entries", "logical", "allocated", "unique"):
            assert len({r[key] for r in group}) == 1
        assert all(r["scan_errors"] == r["gaps"] == "0" for r in group)
        plus = [r for r in group if r["mode"] == "plus"]
        base = [r for r in group if r["mode"] == "base"]
        assert all(r["reads"] == r["bytes"] == "0" for r in base)
        assert {(int(r["reads"]), int(r["bytes"])) for r in plus} == {expected_reads}

        def med(records, *keys):
            unit = 1 << 20 if keys[0].endswith("_B") else 1_000_000
            return f"{median(sum(int(r[k]) for k in keys) for r in records) / unit:.3f}"

        first = plus[0]
        print(f"| {extra} | {first['entries']} | {first['allocated']} | "
              f"{med(base, 'scan_ns')} / {med(plus, 'scan_ns')} | "
              f"{med(base, 'scan_rss_B')} / {med(plus, 'scan_rss_B')} | "
              f"{med(plus, 'decode_ns', 'bridge_ns')} | {med(plus, 'process_ns')} | "
              f"{med(plus, 'lookup_ns')} | {med(plus, 'process_rss_B')} | "
              f"{first['reads']} / {first['bytes']} | "
              f"{med(plus, 'scan_ns', 'decode_ns', 'bridge_ns', 'process_ns')} |")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Enable assertions")
    root = Path(sys.argv[1])
    print("# APP.0 fixture results\n")
    print("See the [study](README.md) for scope, measurement definitions and limitations.")
    for name, mac in [("macos", True), ("linux", False)]:
        print("\n##", "macOS" if mac else "Linux")
        expected_reads = show_cases(root / name, mac)
        show_cost(root / name, expected_reads)
