"""Collect APP.0 native observations from newly generated fixtures only."""
import csv
import json
import os
from pathlib import Path
import platform
import signal
import stat
import subprocess
import sys
import tempfile
import time

import fixtures

HERE = Path(__file__).resolve().parent
TARGET = HERE.parents[2] / "target"
SWEEP = TARGET / "release/sweep"
MAC = sys.platform == "darwin"
KEYS = ["logical_bytes", "allocated_bytes", "unique_bytes"]
REPEATS = 6


def timed(command, home, body=None, fds=()):
    # The existing small launcher measures the child's peak, excluding this driver.
    start = time.perf_counter_ns()
    child = subprocess.Popen([TARGET / "app0-peak", *command],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             env={"HOME": str(home), "LC_ALL": "C", "TZ": "UTC"}, pass_fds=fds,
                             cwd=home.parent, start_new_session=True)
    try:
        output, errors = child.communicate(body, timeout=20)
    except BaseException:
        os.killpg(child.pid, signal.SIGKILL)
        child.wait()
        raise
    elapsed = time.perf_counter_ns() - start
    if child.returncode:
        raise RuntimeError(errors.decode(errors="replace"))
    document, marker, rss = output.rpartition(b"peak ")
    assert marker
    return document, elapsed, int(rss) * (1 if MAC else 1024)


def scan(fs, roots):
    paths = [fs / root[1:] for root in roots]
    raw, duration, peak = timed([SWEEP, "scan", "--no-progress", "--workers", "2",
                                 "--depth", "16", "--top", "0", "--json", *paths], fs / "home")
    start = time.perf_counter_ns()
    report = json.loads(raw)
    assert report["kind"] == "scan" and not report["scan"]["interrupted"]
    assert not report["scan"]["cross_devices"] and not report["scan"]["follow_symlinks"]
    assert [r["requested"] for r in report["roots"]] == list(map(str, paths))
    view = {}
    link_births = []
    for root in report["roots"]:
        assert root["status"] in ("scanned", "duplicate", "covered")
        if root["status"] != "scanned":
            continue
        todo = [root["entry"]]
        while todo:
            node = todo.pop()
            assert not node.get("children_omitted")
            path = "/" + str(Path(node["path"]).relative_to(fs))
            assert path not in view and ".." not in path.split("/")
            view[path] = {key: node[key] for key in ("state", "kind", "complete", *KEYS)}
            if node.get("nlink", 1) > 1:
                assert node["nlink"] == 2 and node.get("created_at")
                link_births.append(node["created_at"])
            todo.extend(node.get("children", []))
    assert len(link_births) in (1, 2) and len(set(link_births)) == 1
    accounting = {
        "entries": len(view), "link_paths": len(link_births),
        "sweep": [report["totals"][k] for k in KEYS],
        "complete": report["scan"]["complete"], "lower": report["totals"]["lower_bound"],
        "issues": report["issues"].get("by_class", {}),
        "overlap": [r["status"] for r in report["roots"] if r["status"] != "scanned"],
        "unreadable": sorted(k for k, v in view.items() if v["state"] == "unreadable"),
    }
    return accounting, view, [duration, peak, time.perf_counter_ns() - start]


def independent(fs, roots, view):
    # Stable generated trees only. Never follow links or consult answers.
    paths = set()
    objects = set()
    totals = [0, 0, 0]

    def visit(path):
        if path in paths:
            return
        paths.add(path)
        start_l, start_a, _ = totals
        entry = view["/" + str(path.relative_to(fs))]
        info = path.lstat()
        key = (info.st_dev, info.st_ino)
        totals[0] += info.st_size
        totals[1] += info.st_blocks * 512
        if key not in objects:
            totals[2] += info.st_blocks * 512
            objects.add(key)
        if stat.S_ISDIR(info.st_mode):
            try:
                children = list(path.iterdir())
            except PermissionError:
                assert entry["state"] == "unreadable"
                children = []
            for child in children:
                visit(child)
        assert entry["logical_bytes"] == totals[0] - start_l
        assert entry["allocated_bytes"] == totals[1] - start_a

    for root in roots:
        visit(fs / root[1:])
    assert {"/" + str(path.relative_to(fs)) for path in paths} == set(view)
    return totals


def observe(fs, view, inputs):
    start = time.perf_counter_ns()
    body = json.dumps(dict(view=view, **inputs)).encode()
    fd = os.open(fs, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        raw, elapsed, peak = timed([sys.executable, "-I", "-B", "-S", HERE / "lookup.py", str(fd)],
                                   fs / "home", body, (fd,))
    finally:
        os.close(fd)
    inner, facts = json.loads(raw)
    return facts, [time.perf_counter_ns() - start - elapsed, elapsed, peak, inner]


def one_case(base, case):
    fs, roots, inputs, denied = fixtures.generate(base, MAC, case)
    try:
        account, view, _ = scan(fs, roots)
        facts, _ = observe(fs, view, inputs)
        account["walk"] = independent(fs, roots, view)
        assert account["walk"] == account["sweep"], (case, account)
        assert account["unreadable"] == sorted(denied)
        # The external manifest is only consumed by the driver, after discovery exits.
        answers = json.loads((base / "answers.json").read_text())
        for path, length in answers["paths"].items():
            if path in view:
                assert length == view[path]["logical_bytes"]
        for path, identity in answers["objects"].items():
            if path in view:
                node = (fs / path[1:]).lstat()
                assert identity == [node.st_dev, node.st_ino]
        for app_id, _, _, target in facts["refs"].values():
            if target and app_id in answers:
                assert target in answers[app_id]
        # Keep the underlying scan measurement independent of the helper's response.
        account["measured"] = {path: [view[path][k] for k in ("logical_bytes", "allocated_bytes", "complete")]
                               for path in facts["payloads"]}
        assert account["measured"] == facts["payloads"]
        for path, record in facts["data"].items():
            assert record[2:] == [view[path][k] for k in ("logical_bytes", "allocated_bytes", "complete")]
        assert all(path in view and view[path]["kind"] == "file" for path in facts["reads"])
        assert not any(path.startswith("/unselected/") for path in view)
        row = {"case": case, "scan": account, "evidence": facts}
        if case == "bad-image":
            row["rejected_file_bytes"] = view["/opt/Atlas.AppImage"]["logical_bytes"]
        if inputs["env"]:
            row["env"] = inputs["env"]
        if case in ("one", "other-writer"):
            row["truth"] = answers["data"]
        if case == "one":
            row["roots"] = roots
            row["selection"] = {}
            cache, profile, suite = list(answers["data"])[:3]
            combined = [cache, cache + "/tiles", cache, profile, suite]
            for key, selected in [("cache", [cache]), ("combined", combined)]:
                part, subset, _ = scan(fs, selected)
                part["walk"] = independent(fs, selected, subset)
                assert part["walk"] == part["sweep"]
                part["whole_scan_cache_unique"] = view[cache]["unique_bytes"]
                row["selection"][key] = part
        return row
    finally:
        for name in denied:
            (fs / name[1:]).chmod(0o700)


def benchmark(base, extra, writer):
    fs, roots, inputs, _ = fixtures.generate(base, MAC, "one", extra)
    warm, reference, _ = scan(fs, roots)
    expected, _ = observe(fs, reference, inputs)
    assert warm["complete"] and warm["sweep"] == independent(fs, roots, reference)
    for trial in range(1, REPEATS + 1):
        for plus in ((False, True) if trial % 2 else (True, False)):
            account, view, (wall, rss, decode) = scan(fs, roots)
            assert (account, view) == (warm, reference)
            cost = [""] * 4
            reads = amount = failures = 0
            if plus:
                facts, cost = observe(fs, view, inputs)
                assert facts == expected
                reads, amount = len(facts["reads"]), sum(facts["reads"].values())
                failures = len(facts["gaps"])
            writer.writerow([extra, trial, "plus" if plus else "base", account["entries"],
                             *account["sweep"], wall, rss, decode, *cost, reads, amount,
                             sum(account["issues"].values()), failures])


def main():
    if not __debug__ or os.geteuid() == 0 or sys.platform not in ("darwin", "linux"):
        raise SystemExit("Use ordinary permissions and enabled assertions on macOS or Linux")
    out = Path(sys.argv[1]).resolve()
    out.mkdir(mode=0o700)
    cases = fixtures.COMMON + (fixtures.MAC if MAC else fixtures.LINUX)
    print(sys.platform, platform.machine(), platform.python_version())
    # Check at the location of the fixtures, not at the repository or home.
    if MAC:
        assert platform.machine() == "arm64"
        subprocess.run(["/bin/df", "-T", "apfs", out], check=True)
    else:
        fs = subprocess.check_output(["findmnt", "-no", "FSTYPE", "-T", out], text=True).strip()
        print(platform.release(), platform.libc_ver(), fs)
        assert fs == "ext4" and platform.libc_ver()[0] == "glibc"
    with (out / "cases.jsonl").open("x") as results:
        for case in cases:
            with tempfile.TemporaryDirectory(dir=out) as directory:
                print(json.dumps(one_case(Path(directory), case), sort_keys=True, separators=(",", ":")),
                      file=results, flush=True)
    with (out / "cost.tsv").open("x") as raw:
        writer = csv.writer(raw, delimiter="\t", lineterminator="\n")
        writer.writerow("extra trial mode entries logical allocated unique scan_ns scan_rss_B decode_ns "
                        "bridge_ns process_ns process_rss_B lookup_ns reads bytes scan_errors gaps".split())
        for extra in (0, 3000):
            with tempfile.TemporaryDirectory(dir=out) as directory:
                benchmark(Path(directory), extra, writer)


if __name__ == "__main__":
    main()
