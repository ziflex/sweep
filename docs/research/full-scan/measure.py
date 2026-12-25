#!/usr/bin/env python3
"""Measures the scopes compared in the full local scan study (SCOPE.2) on
Linux. Every scan is read-only. Run it as root on a disposable machine: root
drops the filesystem cache between cold runs, and every scan runs as the
ordinary account given by --uid, without privileges.

usage: sudo measure.py --bin DIR --home DIR --uid N --case NAME
                       --root PATH [--root PATH ...] [--append FILE] [--warm-only]

DIR of --bin holds release builds of `sweep` and of the `full_scan` example.
Every --root is a filesystem the full scope must cover on this machine: name
them from what you mounted, not from what the prototype plans. Rows go to FILE
as TSV, and a summary to stdout. They hold no paths. --warm-only leaves the
cache alone and skips the cold runs.

What each scope must cover is fixed before Sweep first runs: the roots given,
the home and the default targets listed below, looked up by a walk that shares
nothing with Sweep. A run counts only if

- it finished uninterrupted and read exactly those roots, each of them still
  the same directory of the same mount afterwards,
- its entries, unique bytes and unreadable directories equal the walk's. For a
  refresh that holds for the first and the second pass,
- no path appears twice in what it reports: in a scan, and in the plan, the
  first and the second pass of a refresh, each on its own.

Anything else ends the script and writes no rows at all, so nothing else may
write to the scanned filesystems meanwhile. The walk is repeated at the end.
Interrupted runs are measured on their own and are never samples of a scan."""
import argparse
import json
import os
import signal
import statistics
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../scripts"))
from stats import summarise  # noqa: E402  one definition of the figures

WARM_RUNS = 5
COLD_RUNS = 3
# Shares of the median scan. Near the end only the result and the report are
# left to build, and there is no traversal to cancel.
CANCEL_AT = (0.1, 0.5, 0.75)
CANCEL_RUNS = 3
CANCEL_ATTEMPTS = 12
INTERRUPTED = 130
SCOPES = ("default", "home", "full")
COLUMNS = ("case", "cache", "scope", "measure", "wall_s", "user_s", "sys_s", "rss_bytes",
           "entries", "unique_bytes", "unreadable")

# Sweep's default targets on Linux with an empty environment (docs/targets.md),
# written down here so that a target Sweep drops or adds is noticed.
DEFAULTS = {
    "unix.config": "~/.config",
    "unix.data": "~/.local/share",
    "unix.state": "~/.local/state",
    "unix.cache": "~/.cache",
    "pkg.npm": "~/.npm",
    "pkg.pnpm": "~/.local/share/pnpm/store",
    "pkg.pnpm.legacy": "~/.pnpm-store",
    "pkg.yarn": "~/.cache/yarn",
    "pkg.yarn.berry": "~/.yarn/berry",
    "pkg.yarn.legacy": "~/.yarn",
    "pkg.pip": "~/.cache/pip",
    "pkg.bun": "~/.bun/install/cache",
    "pkg.homebrew.cache": "~/.cache/Homebrew",
    "pkg.homebrew.prefix": "/home/linuxbrew/.linuxbrew",
    "jvm.gradle": "~/.gradle",
    "jvm.maven": "~/.m2",
    "rust.cargo": "~/.cargo",
    "rust.rustup": "~/.rustup",
    "go.gopath": "~/go",
    "go.modcache": "~/go/pkg/mod",
    "go.buildcache": "~/.cache/go-build",
    "ai.codex.home": "~/.codex",
    "ai.claude.home": "~/.claude",
    "ai.claude.cli-cache": "~/.cache/claude-cli-nodejs",
    "tmp.tmp": "/tmp",
    "linux.var-tmp": "/var/tmp",
}

# Runs in its own process as the unprivileged account. It shares nothing with
# Sweep: names from scandir, metadata from lstat, mount points from the kernel.
# Prints the outcome of every root and the counts of all of them together.
WALK = r"""
import json, os, stat, sys
points = set()
with open("/proc/self/mountinfo", "rb") as f:
    for line in f:
        point = line.split(b" ")[4]
        for code, byte in ((b"\\040", b" "), (b"\\011", b"\t"), (b"\\012", b"\n"), (b"\\134", b"\\")):
            point = point.replace(code, byte)
        points.add(point)

def identity(path):
    fd = os.open(path, os.O_PATH | os.O_NOFOLLOW)
    try:
        s = os.fstat(fd)
        with open(f"/proc/self/fdinfo/{fd}") as f:
            mount = next(int(l.split()[1]) for l in f if l.startswith("mnt_id:"))
        return [s.st_dev, s.st_ino, mount]
    finally:
        os.close(fd)

outcomes, first, own = {}, {}, []
for name in sys.argv[1:]:
    parent, last = os.path.split(os.fsencode(name))
    path = os.path.join(os.path.realpath(parent), last)
    try:
        here = identity(path)
    except (FileNotFoundError, NotADirectoryError):
        outcomes[name] = dict(status="missing")
        continue
    except OSError:
        outcomes[name] = dict(status="inaccessible")
        continue
    alias = tuple(here[:2]) in first
    outcomes[name] = dict(status="duplicate" if alias else "scanned", identity=here)
    if not alias:
        first[tuple(here[:2])] = name
        own.append((path, name))

seen, done, unlisted = set(), set(), set()
entries = unique = unreadable = 0
# A root comes after every root above it, which reaches it unless a mount
# point lies between them.
for root, name in sorted(own, key=lambda r: len(r[0])):
    if root in done:
        outcomes[name]["status"] = "covered"
        continue
    entries -= 1
    stack = [root]
    while stack:
        path = stack.pop()
        if path in done:
            continue
        done.add(path)
        here = os.lstat(path)
        entries += 1
        if (here.st_dev, here.st_ino) not in seen:
            seen.add((here.st_dev, here.st_ino))
            unique += here.st_blocks * 512
        if not stat.S_ISDIR(here.st_mode):
            continue
        try:
            listing = list(os.scandir(path))
        except PermissionError:
            unreadable += 1
            unlisted.add(path)
            continue
        for e in listing:
            if e.path in points:
                continue
            if e.is_dir(follow_symlinks=False):
                stack.append(e.path)
                continue
            s = os.lstat(e.path)
            entries += 1
            if s.st_nlink > 1:
                if (s.st_dev, s.st_ino) in seen:
                    continue
                seen.add((s.st_dev, s.st_ino))
            unique += s.st_blocks * 512
for path, name in own:
    outcomes[name]["readable"] = path not in unlisted
print(json.dumps(dict(roots=outcomes, counts=[entries, unique, unreadable])))
"""


class Rejected(Exception):
    """A run that must not become a sample."""


class Runner:
    def __init__(self, programs, home, uid):
        self.sweep = f"{programs}/sweep"
        self.prototype = f"{programs}/full_scan"
        self.uid = uid
        self.env = {"PATH": "/usr/bin:/bin", "HOME": home, "LANG": "C.UTF-8"}

    def run(self, command, expect=(0,), interrupt_after=None):
        """One supervised child: ((wall, user, sys, rss), stdout, exit code).
        The wall time runs from the interrupt, when there is one."""
        account = {} if self.uid is None else dict(user=self.uid, group=self.uid, extra_groups=[])

        with tempfile.TemporaryFile() as out:
            t = time.perf_counter()
            child = subprocess.Popen(command, stdout=out, stderr=subprocess.DEVNULL, env=self.env,
                                     cwd="/", **account)

            if interrupt_after is not None:
                time.sleep(interrupt_after)
                t = time.perf_counter()
                child.send_signal(signal.SIGINT)

            _, status, usage = os.wait4(child.pid, 0)
            wall = time.perf_counter() - t
            child.returncode = os.waitstatus_to_exitcode(status)

            if child.returncode not in expect:
                how = "was interrupted" if child.returncode == INTERRUPTED else "failed"
                name = os.path.basename(command[0])
                raise Rejected(f"{name} {how} (exit code {child.returncode})")

            out.seek(0)
            sample = (wall, usage.ru_utime, usage.ru_stime, usage.ru_maxrss * 1024)
            return sample, out.read(), child.returncode

    def planned(self):
        """The paths of the plan, through the output other programs would read."""
        _, out, _ = self.run([self.prototype, "--print0"])
        return [os.fsdecode(p) for p in out.split(b"\0") if p]

    def preview(self):
        return self.run([self.prototype])[0]

    def scan(self, arguments, **options):
        command = [self.sweep, "scan", *arguments, "--json", "--depth", "0", "--no-progress"]
        sample, out, code = self.run(command, **options)
        return sample, json.loads(out), code

    def refresh(self):
        """Two passes in one process, which holds the first result until the
        second one is done."""
        sample, out, _ = self.run([self.prototype, "--rescan", "--evidence"])
        return sample, json.loads(out)

    def reference(self, roots):
        _, out, _ = self.run([sys.executable, "-I", "-c", WALK, *roots])
        return json.loads(out)


def check_plan(planned, intended):
    """`sweep scan` without paths would scan its default targets instead."""
    if not planned:
        raise Rejected("the plan is empty")

    if sorted(planned) != sorted(intended):
        dropped = sorted(set(intended) - set(planned))
        extra = sorted(set(planned) - set(intended))
        raise Rejected(f"the plan is not the intended scope: dropped {dropped}, extra {extra}")


def check_reference(scope, walk):
    """The intended roots themselves, before any scan is trusted to them."""
    for path, root in walk["roots"].items():
        if root["status"] == "inaccessible" or not root.get("readable", True):
            raise Rejected(f"{scope}: {path} is not readable")

        # Only a default target may be absent, or repeat another one.
        if scope != "default" and root["status"] != "scanned":
            raise Rejected(f"{scope}: {path} is {root['status']}")

    if all(root["status"] == "missing" for root in walk["roots"].values()):
        raise Rejected(f"{scope}: no root exists")


def check_figures(what, found, walk):
    expected = dict(zip(("entries", "unique_bytes", "unreadable"), walk["counts"]))

    if found != expected:
        raise Rejected(f"{what}: scanned {found}, walked {expected}")


def check_unchanged(scope, walk, now):
    if {p: r.get("identity") for p, r in walk["roots"].items()} != now:
        raise Rejected(f"{scope}: a root was replaced")


def check_scan(scope, report, code, walk):
    if report["scan"]["interrupted"] or code == INTERRUPTED:
        raise Rejected(f"{scope}: the scan was interrupted")

    if scope == "default":
        absent = sorted(t for t, p in DEFAULTS.items() if walk["roots"][p]["status"] == "missing")

        if sorted(report.get("targets_not_present", [])) != absent:
            raise Rejected("default: other targets are absent than the walk found")

    # Paths in full, so that no root stands in for another.
    expected = {p: r["status"] for p, r in walk["roots"].items() if r["status"] != "missing"}
    found = {r["requested"]: r["status"] for r in report["roots"]}

    if found != expected or len(found) != len(report["roots"]):
        raise Rejected(f"{scope}: read {found}, not {expected}")

    for root in report["roots"]:
        if root["status"] == "scanned" and root["entry"]["state"] != "scanned":
            raise Rejected(f"{scope}: {root['requested']} is {root['entry']['state']}")

    totals = report["totals"]
    figures = dict(entries=report["scan"]["entries"], unique_bytes=totals["unique_bytes"],
                   unreadable=totals["unreadable"])
    check_figures(scope, figures, walk)


def by_path(section, records):
    """The records of one section by path. A repeated path rejects the run even
    if its records agree: a dictionary would keep the last one, and nothing
    would check the others."""
    found = {}

    for record in records:
        path = record["path"]

        # A name that is not UTF-8 arrives as its bytes.
        if not isinstance(path, str):
            path = os.fsdecode(bytes(path))

        if path in found:
            raise Rejected(f"{section}: {path!r} is listed twice")

        found[path] = record

    return found


def check_refresh(evidence, walk):
    """Both passes of a refresh, each on its own."""
    planned = by_path("refresh, plan", evidence["plan"]["roots"])
    check_unchanged("refresh", walk,
                    {p: [r["device"], r["inode"], r["mount"]] for p, r in planned.items()})

    if len(evidence["passes"]) != 2:
        raise Rejected(f"refresh: {len(evidence['passes'])} passes, not two")

    # Two paths may share a directory, and stay two records. Which of them is
    # an alias, and of what kind, is the walk's decision. Only a root that was
    # scanned itself has figures.
    expected = {p: (r["status"], "scanned", r["identity"][:2], r["status"] == "scanned")
                for p, r in walk["roots"].items()}

    for number, one in enumerate(evidence["passes"], 1):
        what = f"refresh, pass {number}"

        if one["interrupted"]:
            raise Rejected(f"{what} was interrupted")

        if not one["as_planned"]:
            raise Rejected(f"{what}: withheld {one['withheld']}, changed {one['changed']}, "
                           f"uncertain {one['uncertain']}")

        read = {p: (r["status"], r["state"], [r["device"], r["inode"]], r["figures"] is not None)
                for p, r in by_path(what, one["roots"]).items()}

        if read != expected:
            raise Rejected(f"{what}: read {read}, not {expected}")

        check_figures(what, one["figures"], walk)

    if evidence["exit_code"] != 0:
        raise Rejected(f"refresh: exit code {evidence['exit_code']}")


def drop_caches():
    os.sync()

    with open("/proc/sys/vm/drop_caches", "w", encoding="ascii") as f:
        f.write("3")


def mounted_at(path):
    """The device, inode and mount ID behind `path`, or None."""
    try:
        fd = os.open(path, os.O_PATH | os.O_NOFOLLOW)
    except OSError:
        return None

    try:
        s = os.fstat(fd)

        with open(f"/proc/self/fdinfo/{fd}", encoding="ascii") as f:
            mount = next(int(line.split()[1]) for line in f if line.startswith("mnt_id:"))

        return [s.st_dev, s.st_ino, mount]
    finally:
        os.close(fd)


def cancelled(runner, scope_roots, after):
    """Samples of scans interrupted after `after` seconds."""
    samples = []

    for _ in range(CANCEL_ATTEMPTS):
        sample, report, code = runner.scan(scope_roots, expect=(0, INTERRUPTED),
                                           interrupt_after=after)

        if report["scan"]["interrupted"] != (code == INTERRUPTED):
            raise Rejected(f"cancel: exit code {code} contradicts the report")

        # A scan can finish before a late interrupt reaches it.
        if code == INTERRUPTED:
            samples.append(sample)

        if len(samples) == CANCEL_RUNS:
            return samples

    raise Rejected(f"too few scans were still running after {after:.3f} s")


def measure(case, runner, home, intended, forget=drop_caches, identify=mounted_at):
    """Every row of one case, or Rejected. Without a way to `forget` what is
    cached there are no cold runs."""
    roots = {
        "default": [p.replace("~", home, 1) for p in DEFAULTS.values()],
        "home": [home],
        "full": intended,
    }
    rows = []

    def record(cache, scope, measured, sample, counts=("-", "-", "-")):
        rows.append((case, cache, scope, measured, *sample, *counts))

    planned = runner.planned()
    check_plan(planned, intended)
    walks = {}

    for scope in SCOPES:
        walks[scope] = runner.reference(roots[scope])
        check_reference(scope, walks[scope])

    # Rows of the default scope are compared by target.
    walks["default"]["roots"] = {
        template: walks["default"]["roots"][path]
        for template, path in zip(DEFAULTS.values(), roots["default"])
    }
    arguments = {"default": [], "home": ["--home"], "full": planned}

    def verify(scope):
        walk = walks[scope]
        names = dict(zip(walk["roots"], roots[scope]))
        check_unchanged(scope, walk, {p: identify(names[p]) for p in walk["roots"]})

    def timed(scope):
        verify(scope)
        sample, report, code = runner.scan(arguments[scope])
        verify(scope)

        if scope == "default":
            back = dict(zip(roots["default"], DEFAULTS.values()))

            for root in report["roots"]:
                root["requested"] = back.get(root["requested"], root["requested"])

        check_scan(scope, report, code, walks[scope])
        return sample

    # The first scan of each scope warms the cache and is not timed.
    for scope in SCOPES:
        timed(scope)

    # Rotated, so that no scope always follows the same one.
    for i in range(WARM_RUNS):
        for k in range(len(SCOPES)):
            scope = SCOPES[(i + k) % len(SCOPES)]
            record("warm", scope, "scan", timed(scope), walks[scope]["counts"])

    for _ in range(WARM_RUNS):
        record("warm", "full", "plan", runner.preview())

    total = statistics.median(r[4] for r in rows if r[1:4] == ("warm", "full", "scan"))

    for share in CANCEL_AT:
        for sample in cancelled(runner, planned, share * total):
            record("warm", "full", f"cancel at {share:.0%}", sample)

    # Time and peak memory of a scan and a second one, while the first result
    # is still held.
    for _ in range(WARM_RUNS):
        verify("full")
        sample, evidence = runner.refresh()
        verify("full")
        check_refresh(evidence, walks["full"])
        record("warm", "full", "scan twice", sample, walks["full"]["counts"])

    for _ in range(COLD_RUNS if forget else 0):
        for scope in SCOPES:
            forget()
            record("cold", scope, "scan", timed(scope), walks[scope]["counts"])

    for scope in SCOPES:
        now = runner.reference(roots[scope])

        if (list(now["roots"].values()), now["counts"]) != (
                list(walks[scope]["roots"].values()), walks[scope]["counts"]):
            raise Rejected(f"{scope}: the filesystem changed between the first and the last walk")

    return rows


def save(rows, path):
    new = not os.path.exists(path)

    with open(path, "a", encoding="utf-8") as f:
        if new:
            print(*COLUMNS, sep="\t", file=f)

        for r in rows:
            cells = [f"{c:.4f}" if isinstance(c, float) else c for c in r]
            print(*cells, sep="\t", file=f)


def show(rows):
    cases = {}

    for r in rows:
        cases.setdefault(r[1:4], []).append(r)

    print("| cache | scope | measure | wall median (s) | min–max | CPU (s) | peak RSS (MiB) | entries |")
    print("|---|---|---|---:|---:|---:|---:|---:|")

    for (cache, scope, measured), group in cases.items():
        s = summarise([r[4:8] for r in group])
        print(f"| {cache} | {scope} | {measured} | {s['median']:.3f} | {s['min']:.3f}–{s['max']:.3f} "
              f"| {s['cpu']:.2f} | {s['rss'] / 1048576:.0f} | {group[0][8]} |")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--bin", required=True)
    parser.add_argument("--home", required=True)
    parser.add_argument("--uid", type=int, required=True)
    parser.add_argument("--case", required=True)
    parser.add_argument("--root", action="append", required=True)
    parser.add_argument("--append")
    parser.add_argument("--warm-only", action="store_true")
    options = parser.parse_args()

    if os.geteuid() != 0 or options.uid == 0:
        sys.exit("needs root to drop caches and to change accounts, and an ordinary --uid to scan as")

    cache = dict(forget=None) if options.warm_only else {}

    try:
        rows = measure(options.case, Runner(options.bin, options.home, options.uid), options.home,
                       options.root, **cache)
    except Rejected as e:
        sys.exit(f"rejected, nothing written: {e}")

    if options.append:
        save(rows, options.append)

    show(rows)


if __name__ == "__main__":
    main()
