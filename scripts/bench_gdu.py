#!/usr/bin/env python3
"""Opt-in comparison of Sweep with a pinned gdu binary on disposable trees.

    python3 scripts/bench_gdu.py --gdu PATH [--gdu-sha256 HEX]

Both tools scan the same explicit root without crossing filesystems. A time
is reported only if every run of both tools agreed with an independent lstat
walk: the same entries and allocation for the full tree, the same unique
allocated bytes for the summary, and no error from either. gdu exits 0 and
prints nothing when an export misses a directory, so each run's output is
kept and checked before the next run starts.

Fixtures come from examples/mkfixture.rs, in a fresh directory that is removed
afterwards. Existing data cannot be selected. The output directory receives

    record.json   host, limits, builds, commands, fixtures and verdicts
    trials.tsv    every run in order, warm-ups included
    summary.md    tables derived from the other two

with $WORK, $SWEEP and $GDU in place of local paths. Exit status: 0 if every
requested comparison is valid, 1 if any is invalid, 2 if nothing was measured.

Method, results and limits: docs/performance.md#sweep-and-gdu."""

import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import stat
import struct
import subprocess
import sys
import tempfile

import stats


ROOT = Path(__file__).resolve().parents[1]
RUNONE = ROOT / "scripts" / "runone.py"
SYSTEM_CONFIG = Path("/etc/gdu.yaml")
TOOLS = ("sweep", "gdu")
MODES = ("full", "summary")
TITLES = {"full": "Full tree", "summary": "Summary"}

# kind: (arguments, --smoke arguments, shape)
FIXTURES = {
    "tree": (("8", "5", "5"), ("3", "2", "2"), "nested directories, fanout 8, depth 5, 5 small files each"),
    "wide": (("200000",), ("300",), "one directory of 1-byte files"),
    "deep": (("400",), ("20",), "one chain of nested directories, a file in each"),
    "hardlink": (("2000", "4"), ("20", "4"), "10 kB files with 4 links each across 4 directories"),
    "sparse": (("200", "64"), ("4", "1"), "sparse files of 64 MiB, one written block each"),
}

SWEEP_ARGS = {
    "full": ["scan", "ROOT", "--json", "--no-progress", "--depth", "100000", "--top", "0"],
    "summary": ["scan", "ROOT", "--json", "--no-progress", "--depth", "0"],
}
GDU_COMMON = ["--config-file", "/dev/null", "--no-cross", "--no-progress"]
GDU_ARGS = {
    "full": [*GDU_COMMON, "--output-file", "-", "ROOT"],
    "summary": [*GDU_COMMON, "--non-interactive", "--no-color", "--no-prefix", "--summarize", "ROOT"],
}

BUILD_INPUTS = ("src", "build.rs", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "examples/mkfixture.rs")
TRIAL_FIELDS = ("fixture", "mode", "phase", "round", "position", "tool", "status", "wall_s", "user_s", "system_s",
                "peak_rss_bytes", "output_bytes", "unique_bytes", "reason")


class Refused(Exception):
    """The comparison cannot start."""


class Mismatch(Exception):
    """A run's output is unusable or disagrees with the reference."""


# Reference: what both tools must find.


class Reference:
    """An lstat walk of one fixture, independent of both tools."""

    def __init__(self, root):
        self.entries = {}
        self.unique = 0
        self.counts = {"dir": 0, "file": 0, "other": 0}
        rows = hashlib.sha256()
        links = set()
        device = os.lstat(root).st_dev
        stack = [("", os.fspath(root))]
        while stack:
            rel, path = stack.pop()
            st = os.lstat(path)
            if st.st_dev != device:
                raise Mismatch(f"{rel} is on another filesystem")
            kind = "dir" if stat.S_ISDIR(st.st_mode) else "file" if stat.S_ISREG(st.st_mode) else "other"
            allocated = st.st_blocks * 512
            self.entries[rel] = (kind, allocated)
            self.counts[kind] += 1
            if kind == "dir" or st.st_nlink == 1 or st.st_ino not in links:
                self.unique += allocated
            if kind != "dir" and st.st_nlink > 1:
                links.add(st.st_ino)
            rows.update(repr((rel, st.st_ino, st.st_mode, st.st_nlink, st.st_size, st.st_blocks,
                              st.st_mtime_ns, st.st_ctime_ns)).encode())
            if kind == "dir":
                names = sorted(os.listdir(path), reverse=True)
                stack.extend((f"{rel}/{name}", f"{path}/{name}") for name in names)
        self.digest = rows.hexdigest()

    def check_unique(self, unique):
        if unique != self.unique:
            raise Mismatch(f"unique allocation is {unique} bytes, expected {self.unique}")

    def check_entries(self, found):
        """`found` maps each path to its kind and, for a non-directory, its
        allocation. Directory allocation is covered by the unique total."""
        for what, paths in (("missing", self.entries.keys() - found.keys()),
                            ("unexpected", found.keys() - self.entries.keys())):
            if paths:
                raise Mismatch(f"{len(paths)} {what} entries, first {min(paths)!r}")
        for rel, (kind, allocated) in found.items():
            expected = self.entries[rel]
            if kind != expected[0]:
                raise Mismatch(f"{rel!r} is reported as {kind}, expected {expected[0]}")
            if kind != "dir" and allocated != expected[1]:
                raise Mismatch(f"{rel!r} has {allocated} allocated bytes, expected {expected[1]}")


# Output checks: each returns the unique allocated bytes the run reported.


def check_sweep(mode, output, ref):
    doc = load(output)
    if doc.get("schema_version") != 1 or doc.get("kind") != "scan":
        raise Mismatch("not a schema v1 scan report")
    scan, totals = doc["scan"], doc["totals"]
    flagged = [key for key in ("unreadable", "not_scanned", "skipped", "warnings", "errors") if totals[key]]
    if not scan["complete"] or scan["interrupted"] or totals["lower_bound"] or flagged or doc["issues"]["total"]:
        raise Mismatch(f"incomplete scan ({', '.join(flagged) or 'see scan and issues'})")
    if [root["status"] for root in doc["roots"]] != ["scanned"]:
        raise Mismatch("expected one scanned root")
    # Sweep counts what lies below the root. The reference includes the root.
    counts = {"dir": totals["dirs"] + 1, "file": totals["files"], "other": totals["symlinks"] + totals["others"]}
    if counts != ref.counts:
        raise Mismatch(f"entry counts are {counts}, expected {ref.counts}")
    if mode == "full":
        found = {}
        stack = [("", doc["roots"][0]["entry"])]
        while stack:
            rel, entry = stack.pop()
            if entry["state"] != "scanned" or not entry["complete"] or entry.get("children_omitted"):
                raise Mismatch(f"{rel!r} is incomplete")
            kind = entry["kind"] if entry["kind"] in ("dir", "file") else "other"
            add(found, rel, kind, entry["allocated_bytes"])
            stack.extend((f"{rel}/{child['name']}", child) for child in entry.get("children", ()))
        ref.check_entries(found)
    ref.check_unique(totals["unique_bytes"])
    return totals["unique_bytes"]


def check_gdu(mode, output, ref):
    if mode == "summary":
        fields = output.decode(errors="replace").split(maxsplit=1)
        if len(fields) != 2 or not fields[0].isdigit():
            raise Mismatch("not a gdu total")
        ref.check_unique(int(fields[0]))
        return int(fields[0])

    doc = load(output)
    if not isinstance(doc, list) or len(doc) != 4 or not isinstance(doc[3], list):
        raise Mismatch("not a gdu export")
    unique = doc[3][0].get("gdu_dsize")
    if unique is None:
        raise Mismatch("the export has no gdu_dsize total (gdu 6.0.0 or later is required)")
    found = {}
    stack = [("", doc[3])]
    while stack:
        rel, item = stack.pop()
        info = item[0] if isinstance(item, list) else item
        if info.get("read_error"):
            raise Mismatch(f"{rel!r} could not be read in full")
        if isinstance(item, list):
            add(found, rel, "dir", None)
            for child in item[1:]:
                name = (child[0] if isinstance(child, list) else child)["name"]
                stack.append((f"{rel}/{name}", child))
        else:
            add(found, rel, "other" if info.get("notreg") else "file", info.get("dsize", 0))
    ref.check_entries(found)
    ref.check_unique(unique)
    return unique


CHECKS = {"sweep": check_sweep, "gdu": check_gdu}


def load(output):
    try:
        return json.loads(output)
    except ValueError as err:
        raise Mismatch(f"invalid JSON: {err}") from None


def add(found, rel, kind, allocated):
    if rel in found:
        raise Mismatch(f"{rel!r} is listed twice")
    found[rel] = (kind, allocated)


# Runs.


class Bench:
    """Runs the tools in one work directory and hides local paths."""

    def __init__(self, work, binaries, cores=None):
        self.work = work
        self.binaries = binaries
        self.cores = cores
        for name in ("home", "tmp", "out"):
            (work / name).mkdir()
        # Neither tool may pick up settings, limits or a cache from the caller.
        self.env = {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": str(work / "home"),
                    "TMPDIR": str(work / "tmp"), "LC_ALL": "C"}
        names = ((binaries["sweep"], "$SWEEP"), (binaries["gdu"], "$GDU"), (work, "$WORK"),
                 (ROOT, "$REPO"), (Path.home(), "$HOME"))
        # Longest first: a binary may lie below another hidden directory.
        self.hidden = sorted(((str(path), name) for path, name in names if len(path.parts) > 1),
                             key=lambda pair: -len(pair[0]))

    def hide(self, text):
        for path, name in self.hidden:
            text = text.replace(path, name)
        return text

    def command(self, tool, mode, root):
        args = {"sweep": SWEEP_ARGS, "gdu": GDU_ARGS}[tool][mode]
        caps = {"sweep": "--workers", "gdu": "--max-cores"}
        cap = [caps[tool], str(self.cores)] if self.cores else []
        head = [str(self.binaries[tool])] + (cap if tool == "gdu" else [])
        tail = cap if tool == "sweep" else []
        return head + [str(root) if arg == "ROOT" else arg for arg in args] + tail

    def measure(self, argv):
        """One timed run. The small runone.py process stays the parent: on
        Linux a child's peak RSS includes the image that exec replaced, and
        this process holds whole reports."""
        out, err = self.work / "out" / "stdout", self.work / "out" / "stderr"
        run = subprocess.run([sys.executable, "-I", str(RUNONE), "--stdout", str(out), "--stderr", str(err), *argv],
                             env=self.env, cwd=self.work / "home", stdin=subprocess.DEVNULL,
                             capture_output=True, text=True)
        output, errors = out.read_bytes(), err.read_text(errors="replace")
        # Drop the pages before writeback can overlap the next run.
        out.unlink()
        err.unlink()
        if run.returncode != 0:
            detail = run.stderr.partition(": ")[0] or "the measuring process failed"
            return None, output, f"{detail}: {errors or 'no diagnostics'}"
        return run.stdout.strip().split(","), output, f"stderr: {errors}" if errors else ""

    def trial(self, tool, mode, root, ref):
        """Runs and checks one command. Never raises for a bad result."""
        figures, output, reason = self.measure(self.command(tool, mode, root))
        row = dict.fromkeys(TRIAL_FIELDS, "")
        row.update(tool=tool, mode=mode, output_bytes=len(output))
        if figures:
            row.update(zip(("wall_s", "user_s", "system_s", "peak_rss_bytes"), figures))
        if not reason:
            try:
                row["unique_bytes"] = CHECKS[tool](mode, output, ref)
            except Mismatch as err:
                reason = str(err)
            except (KeyError, IndexError, TypeError, AttributeError) as err:
                reason = f"unexpected report structure: {err!r}"
        row["reason"] = " ".join(self.hide(reason).split())[:300]
        row["status"] = "invalid" if reason else "ok"
        return row


def schedule(runs):
    """One warm-up per tool, then rounds in which the tools take turns going
    first: (phase, round, position, tool)."""
    for position, tool in enumerate(TOOLS, 1):
        yield "warmup", 0, position, tool
    for number in range(1, runs + 1):
        order = TOOLS if number % 2 else TOOLS[::-1]
        for position, tool in enumerate(order, 1):
            yield "trial", number, position, tool


def compare(bench, fixture, mode, root, ref, runs):
    """All runs of one fixture and mode. The first bad run ends it: nothing
    after it could make the comparison valid."""
    trials = []
    for phase, number, position, tool in schedule(runs):
        row = bench.trial(tool, mode, root, ref)
        row.update(fixture=fixture, phase=phase, round=number, position=position)
        trials.append(row)
        if row["status"] != "ok":
            reason = f"{tool} {phase} {number}: {row['reason']}"
            return {"fixture": fixture, "mode": mode, "status": "invalid", "reason": reason}, trials
    return {"fixture": fixture, "mode": mode, "status": "valid", "reason": ""}, trials


def run_fixture(bench, mkfixture, name, smoke, runs):
    """Creates, measures and rechecks one fixture."""
    args = FIXTURES[name][1 if smoke else 0]
    root = bench.work / name
    about = {"arguments": list(args), "shape": FIXTURES[name][2]}
    made = subprocess.run([str(mkfixture), name, str(root), *args], capture_output=True, text=True)
    if made.returncode != 0:
        reason = " ".join(bench.hide(f"fixture not created: {made.stderr}").split())
        return about, [{"fixture": name, "mode": m, "status": "invalid", "reason": reason} for m in MODES], []
    # Allocation can be provisional until the filesystem writes it back.
    os.sync()
    ref = Reference(root)
    about.update(entries=len(ref.entries), files=ref.counts["file"], dirs=ref.counts["dir"], unique_bytes=ref.unique)

    verdicts, trials = [], []
    for mode in MODES:
        note(f"{name}, {TITLES[mode].lower()}")
        verdict, rows = compare(bench, name, mode, root, ref, runs)
        verdicts.append(verdict)
        trials.extend(rows)
    if not unchanged(root, ref):
        for verdict in verdicts:
            verdict.update(status="invalid", reason=verdict["reason"] or "the fixture changed during the runs")
    shutil.rmtree(root)
    return about, verdicts, trials


def unchanged(root, ref):
    try:
        return Reference(root).digest == ref.digest
    except (OSError, Mismatch):
        return False


# Environment.


def architecture(path):
    """The CPU a native executable is built for, None for anything else."""
    with open(path, "rb") as f:
        head = f.read(20)
    if head[:4] == b"\x7fELF" and len(head) == 20:
        machine, = struct.unpack("<H" if head[5] == 1 else ">H", head[18:20])
        return {62: "x86_64", 183: "aarch64"}.get(machine)
    if head[:4] == b"\xcf\xfa\xed\xfe":
        cpu, = struct.unpack("<I", head[4:8])
        return {0x01000007: "x86_64", 0x0100000C: "aarch64"}.get(cpu)
    return None


def sha256(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def text_of(cmd, **kwargs):
    try:
        return subprocess.run(cmd, check=True, capture_output=True, text=True, **kwargs).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return ""


def read(path):
    try:
        return Path(path).read_text().strip()
    except OSError:
        return ""


def field(text, key, separator):
    """The value of the first `key<separator>value` line."""
    for line in text.splitlines():
        name, found, value = line.partition(separator)
        if found and name.strip() == key:
            return value.strip().strip('"')
    return ""


def describe_host(bench):
    host = {"kernel": f"{platform.system()} {platform.release()}", "machine": platform.machine(),
            "logical_cpus": os.cpu_count(),
            "memory_bytes": os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE"),
            "python": platform.python_version()}
    if sys.platform == "darwin":
        host.update(os=f"macOS {platform.mac_ver()[0]}",
                    cpu=text_of(["/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"]),
                    power=text_of(["/usr/bin/pmset", "-g", "batt"]).partition("\n")[0])
    else:
        # A virtual machine may report "-" for the model and still name the vendor.
        lscpu = text_of(["lscpu"])
        model, vendor = field(lscpu, "Model name", ":"), field(lscpu, "Vendor ID", ":")
        host.update(os=field(read("/etc/os-release"), "PRETTY_NAME", "="),
                    cpu=model if model not in ("", "-") else f"{vendor or 'unknown'} CPU, model not reported",
                    virtualization=text_of(["systemd-detect-virt"]) or "none detected")
    volumes = json.loads(text_of([str(bench.binaries["sweep"]), "disk", str(bench.work), "--json"], env=bench.env)
                         or "{}").get("volumes") or [{}]
    host["filesystem"] = volumes[0].get("fs_type", "unknown")
    return host


def describe_limits():
    def shown(value):
        return "unlimited" if value == resource.RLIM_INFINITY else value

    limits = {name.lower(): [shown(v) for v in resource.getrlimit(getattr(resource, f"RLIMIT_{name}"))]
              for name in ("NOFILE", "NPROC", "AS", "DATA", "STACK", "CPU")}
    limits["nice"] = os.getpriority(os.PRIO_PROCESS, 0)
    if hasattr(os, "sched_getaffinity"):
        limits["affinity_cpus"] = len(os.sched_getaffinity(0))
        group = field(read("/proc/self/cgroup"), "0", "::")
        for name in ("cpu.max", "memory.max"):
            # A limit on any ancestor applies. Report them without the paths.
            levels = [Path("/sys/fs/cgroup") / group.lstrip("/"), *(Path("/sys/fs/cgroup") / group.lstrip("/")).parents]
            values = [read(level / name) for level in levels if level.is_relative_to("/sys/fs/cgroup")]
            limits[f"cgroup_{name}"] = [v for v in values if v and not v.startswith("max")] or "unlimited"
    return limits


def describe_builds(binaries, supplied):
    builds = {tool: {"sha256": sha256(path), "architecture": architecture(path)} for tool, path in binaries.items()}
    builds["sweep"]["version"] = text_of([str(binaries["sweep"]), "version"])
    if supplied:
        builds["sweep"]["source"] = "supplied with --sweep"
    else:
        changed = text_of(["git", "status", "--porcelain", "--", *BUILD_INPUTS], cwd=ROOT)
        builds["sweep"].update(source="cargo build --locked --release", build_inputs_modified=bool(changed),
                               commit=text_of(["git", "rev-parse", "HEAD"], cwd=ROOT) or "unknown")
    version = text_of([str(binaries["gdu"]), "--config-file", "/dev/null", "--version"])
    # The third line names the user who built it.
    builds["gdu"].update(version=field(version, "Version", ":"), built=field(version, "Built time", ":"))
    return builds


# Report.


def summarise(verdict, trials):
    """Figures per tool over the timed rounds. Warm-ups never count."""
    figures = {}
    for tool in TOOLS:
        rows = [t for t in trials if (t["fixture"], t["mode"], t["tool"], t["phase"])
                == (verdict["fixture"], verdict["mode"], tool, "trial")]
        figures[tool] = stats.summarise([(float(t["wall_s"]), float(t["user_s"]), float(t["system_s"]),
                                          int(t["peak_rss_bytes"])) for t in rows])
        figures[tool]["output"] = max(t["output_bytes"] for t in rows)
    return figures


def render(record, trials):
    host, builds, floor = record["host"], record["builds"], record["rss_floor_bytes"]
    lines = ["# Sweep and gdu", ""]
    if record["smoke"]:
        lines += ["**Smoke run on tiny fixtures. These are not measurements.**", ""]
    lines += [
        "| | |", "|---|---|",
        f"| Host | {host['cpu']}, {host['logical_cpus']} logical CPUs, {host['memory_bytes'] / 2**30:.0f} GiB |",
        f"| System | {host['os']}, {host['kernel']}, {host['filesystem']} |",
        f"| Sweep | {builds['sweep']['version']} |",
        f"| gdu | {builds['gdu']['version']}, {builds['gdu']['architecture']} |",
        f"| Concurrency | Sweep {record['concurrency']['sweep']}, gdu {record['concurrency']['gdu']} |",
        f"| Runs | {record['runs']} per tool after one warm-up each, alternating which tool goes first |", ""]

    observed = {}
    for t in trials:
        observed.setdefault((t["fixture"], t["mode"], t["tool"]), set()).add(t["unique_bytes"])
    for mode in MODES:
        lines += [f"## {TITLES[mode]}", "",
                  "| Fixture (entries) | Tool | Wall median (ms) | min–max (ms) | CV | CPU (ms) "
                  "| Peak RSS (MiB) | Output (bytes) |", "|---|---|---:|---:|---:|---:|---:|---:|"]
        for v in (v for v in record["comparisons"] if v["mode"] == mode):
            if v["status"] != "valid":
                lines.append(f"| {v['fixture']} | **{v['status']}, not compared:** {v['reason']} | | | | | | |")
                continue
            entries = record["fixtures"][v["fixture"]]["entries"]
            for tool, s in summarise(v, trials).items():
                bound = "≤ " if s["rss"] <= floor else ""
                lines.append(f"| {v['fixture']} ({entries:,}) | {tool} | {s['median'] * 1000:.1f} "
                             f"| {s['min'] * 1000:.1f}–{s['max'] * 1000:.1f} | {s['cv']:.0%} | {s['cpu'] * 1000:.1f} "
                             f"| {bound}{max(s['rss'], floor if bound else 0) / 2**20:.1f} | {s['output']:,} |")
        lines.append("")

    lines += ["## Unique allocated bytes", "",
              "| Fixture | lstat reference | Sweep full | Sweep summary | gdu full | gdu summary |",
              "|---|---:|---:|---:|---:|---:|"]
    for name, about in record["fixtures"].items():
        cells = [f"{about['unique_bytes']:,}" if "unique_bytes" in about else "–"]
        for tool in TOOLS:
            for mode in MODES:
                values = observed.get((name, mode, tool), {""})
                cells.append(" / ".join(f"{v:,}" if v != "" else "–" for v in sorted(values, key=str)))
        lines.append(f"| {name} | {' | '.join(cells)} |")
    if sys.platform != "darwin":
        lines += ["", f"The measuring process itself peaks at {floor / 2**20:.1f} MiB. Linux counts it in every "
                  "child, so ≤ marks a peak RSS that may be lower."]
    return "\n".join(lines) + "\n"


def write_results(out, record, trials):
    out.mkdir(parents=True)
    (out / "record.json").write_text(json.dumps(record, indent=2, ensure_ascii=False) + "\n")
    rows = ["\t".join(TRIAL_FIELDS)] + ["\t".join(str(t[f]) for f in TRIAL_FIELDS) for t in trials]
    (out / "trials.tsv").write_text("\n".join(rows) + "\n")
    (out / "summary.md").write_text(render(record, trials))


# Command line.


def note(message):
    print(f"bench_gdu: {message}", file=sys.stderr)


def now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")


def parse(argv):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--gdu", type=Path, required=True, help="gdu executable (6.0.0 or later)")
    ap.add_argument("--gdu-sha256", help="refuse a gdu with another digest")
    ap.add_argument("--sweep", type=Path, help="measure this build instead of building the checkout")
    ap.add_argument("--runs", type=int, default=10, help="timed runs per tool, even (default 10)")
    ap.add_argument("--cores", type=int, help="pass --workers N and --max-cores N (default: each tool's own)")
    ap.add_argument("--fixtures", default=",".join(FIXTURES), help="comma-separated subset (default: all)")
    ap.add_argument("--work", type=Path, default=Path(tempfile.gettempdir()),
                    help="existing directory on the filesystem to measure (default: the temporary directory)")
    ap.add_argument("--out", type=Path, help="new directory for the results (default: bench-out/gdu-TIME)")
    ap.add_argument("--smoke", action="store_true", help="tiny fixtures and two runs, to check the setup")
    args = ap.parse_args(argv)
    args.fixtures = [name for name in args.fixtures.split(",") if name]
    unknown = [name for name in args.fixtures if name not in FIXTURES]
    if unknown or not args.fixtures:
        ap.error(f"--fixtures takes {', '.join(FIXTURES)}")
    if args.smoke:
        args.runs = 2
    if args.runs < 2 or args.runs % 2:
        ap.error("--runs must be even, so that each tool goes first equally often")
    if args.cores is not None and args.cores < 1:
        ap.error("--cores must be positive")
    if not args.out:
        args.out = ROOT / "bench-out" / f"gdu-{now().replace(':', '').partition('+')[0]}"
    return args


def build(supplied):
    """The Sweep to measure and the fixture generator."""
    targets = ["--example", "mkfixture"] + ([] if supplied else ["--bin", "sweep"])
    if subprocess.run(["cargo", "build", "--locked", "--release", "--quiet", *targets], cwd=ROOT).returncode:
        raise Refused("the release build failed")
    # Cargo's own answer honors CARGO_TARGET_DIR and configuration files.
    metadata = text_of(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT)
    release = Path(json.loads(metadata)["target_directory"]) / "release"
    return supplied or release / "sweep", release / "examples" / "mkfixture"


def check_binaries(binaries, digest):
    if SYSTEM_CONFIG.exists():
        raise Refused(f"{SYSTEM_CONFIG} exists and gdu has no option to ignore it")
    host = {"arm64": "aarch64"}.get(platform.machine(), platform.machine())
    for tool, path in binaries.items():
        if not path.is_file():
            raise Refused(f"no {tool} executable at {path}")
        built = architecture(path)
        if built != host:
            raise Refused(f"{tool} is built for {built or 'an unrecognized format'}, this host is {host}")
    if digest and sha256(binaries["gdu"]) != digest.lower():
        raise Refused(f"gdu has SHA-256 {sha256(binaries['gdu'])}, expected {digest.lower()}")


def probe(bench):
    """Finds an unsupported version before any large fixture is built.
    Returns the number of workers Sweep reports."""
    root = bench.work / "probe"
    (root / "sub").mkdir(parents=True)
    (root / "sub" / "file").write_bytes(b"probe")
    os.sync()
    ref = Reference(root)
    for tool in TOOLS:
        for mode in MODES:
            row = bench.trial(tool, mode, root, ref)
            if row["status"] != "ok":
                raise Refused(f"{tool} failed the {mode} probe: {row['reason']}")
    _, output, _ = bench.measure(bench.command("sweep", "summary", root))
    return json.loads(output)["scan"]["workers"]


def main(argv=None):
    args = parse(argv)
    # Python 3.11 counts nested JSON against this limit: `deep` has 800 levels.
    sys.setrecursionlimit(10_000)
    work = None
    try:
        if args.out.exists():
            raise Refused(f"{args.out} already exists")
        sweep, mkfixture = build(args.sweep)
        binaries = {"sweep": sweep.resolve(), "gdu": args.gdu.resolve()}
        check_binaries(binaries, args.gdu_sha256)
        # gdu opens the paths it is given and Sweep rejects symbolic links in
        # them, so both get the resolved spelling.
        work = Path(tempfile.mkdtemp(prefix="sweep-gdu-", dir=args.work)).resolve()
        bench = Bench(work, binaries, args.cores)
        workers = probe(bench)

        floor = max(int(bench.measure(["/usr/bin/true"])[0][3]) for _ in range(3))
        record = {
            "smoke": args.smoke, "started_at": now(), "load_average_before": os.getloadavg(),
            "host": describe_host(bench), "limits": describe_limits(),
            "builds": describe_builds(binaries, bool(args.sweep)),
            "concurrency": {
                "sweep": f"{workers} workers ({'--workers' if args.cores else 'default'})",
                "gdu": f"GOMAXPROCS {args.cores} (--max-cores)" if args.cores else "GOMAXPROCS chosen by Go (default)"},
            "environment": {name: bench.hide(value) for name, value in bench.env.items()},
            "commands": {mode: {tool: [bench.hide(arg) for arg in bench.command(tool, mode, work / "FIXTURE")]
                                for tool in TOOLS} for mode in MODES},
            "runs": args.runs, "rss_floor_bytes": floor, "fixtures": {}, "comparisons": []}
        trials = []
        for name in FIXTURES:
            if name not in args.fixtures:
                record["comparisons"] += [{"fixture": name, "mode": m, "status": "skipped", "reason": "not requested"}
                                          for m in MODES]
                continue
            about, verdicts, rows = run_fixture(bench, mkfixture, name, args.smoke, args.runs)
            record["fixtures"][name] = about
            record["comparisons"] += verdicts
            trials += rows
        record.update(finished_at=now(), load_average_after=os.getloadavg())
    except Refused as err:
        note(err)
        return 2
    finally:
        if work:
            shutil.rmtree(work, ignore_errors=True)

    write_results(args.out, record, trials)
    print(render(record, trials))
    invalid = [v for v in record["comparisons"] if v["status"] == "invalid"]
    for v in invalid:
        note(f"INVALID {v['fixture']}, {v['mode']}: {v['reason']}")
    note(f"results in {args.out}")
    return 1 if invalid else 0


if __name__ == "__main__":
    sys.exit(main())
