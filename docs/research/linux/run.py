"""Reproduce the Sweep Linux feasibility experiments without editing the checkout."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess as sp
import sys
import tempfile

REV = "edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c"
HERE = Path(__file__).resolve().parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("checkout", type=Path, help="clean checkout at " + REV)
parser.add_argument("--checks", action="store_true", help="also run the portable gates under a child reaper")
parser.add_argument("--explorer", action="store_true", help="run the LINUX.0a comparisons instead of A-C")
parser.add_argument("--fixtures", type=Path, help="parent for the synthetic filesystem fixtures")
args = parser.parse_args()
repo = args.checkout.resolve()
fixtures = args.fixtures.resolve() if args.fixtures else Path(tempfile.gettempdir())
if sys.platform != "linux" or os.geteuid() == 0:
    sys.exit("Run as an ordinary Linux user so the permission-denial control is meaningful.")
if not __debug__:
    sys.exit("Do not disable Python assertions.")
os.environ.update(LC_ALL="C", TZ="UTC", CARGO_TERM_COLOR="never", RUST_BACKTRACE="0")


def output(*cmd):
    return sp.check_output(cmd, cwd=repo, text=True).strip()


def checked(*cmd):
    sp.run(cmd, cwd=repo, check=True)


def clean():
    assert output("git", "rev-parse", "HEAD") == REV, "wrong revision"
    assert not output("git", "status", "--porcelain"), "checkout is dirty"


def test_baseline(binary, home):
    # The pinned binary should reject every operation except version.
    print("A. Unmodified release binary, redirected streams")
    for argv in [["version"], ["--help"], ["scan", ".", "--json"], ["files", "."],
                 ["artifacts", "."], ["plan", "."], ["targets"], ["disk", "."],
                 ["explore", "."], [], ["scan", b"bad-\xff"]]:
        result = sp.run([binary, *argv], cwd=home, stdin=sp.DEVNULL,
                        capture_output=True, timeout=10,
                        env={"HOME": str(home), "TERM": "dumb", "PATH": "/nonexistent"})
        status, out, err = result.returncode, result.stdout, result.stderr
        if argv == ["version"]:
            assert status == 0 and b"linux/" in out and not err
            note = out.decode().strip()
        elif argv and isinstance(argv[-1], bytes):
            assert status == 101 and b"panicked" in err and not out
            note = "non-UTF-8 argument panicked before dispatch"
        else:
            assert status == 1 and not out and b"macOS only" in err
            note = "empty stdout, macOS-only message on stderr"
        print(f"  {str(argv):28} exit={status:3}  {note}")


def compile_probes(dest, source=repo, *, explorer=False, direct=False):
    env = os.environ.copy()
    env.pop("SWEEP_STUDY_DIRECT", None)
    if direct:
        env["SWEEP_STUDY_DIRECT"] = "1"
    if source != repo:
        env["CARGO_TARGET_DIR"] = str(Path(env["CARGO_TARGET_DIR"]) / "explorer-copy")
    # Resolve exact rlib files via Cargo. mkfixture enables the pinned dev dependency
    # tempfile. The example itself is never started. No second dependency graph.
    lines = sp.check_output(
        ["cargo", "build", "--locked", "--lib", "--example", "mkfixture",
         "--message-format=json-render-diagnostics"], cwd=source, env=env, text=True)
    libraries = {}
    dirs = set()
    for obj in map(json.loads, lines.splitlines()):
        if obj["reason"] != "compiler-artifact":
            continue
        for name in obj["filenames"]:
            if name.endswith((".so", ".rlib", ".rmeta")):
                dirs.add(str(Path(name).parent))
            if name.endswith(".rlib"):
                libraries[obj["target"]["name"]] = name
    tests = HERE / "probes.rs"
    crates = ("sweep", "rustix", "serde_json", "tempfile")
    if explorer:
        # Make the study a child module of the pinned integration test, so its
        # private fixtures are available without maintaining a second copy.
        tests = dest.with_suffix(".rs")
        extra = json.dumps(str(HERE / "explorer.rs"), ensure_ascii=False)
        tests.write_text((source / "tests/tui.rs").read_text() + f'\n#[path = {extra}] mod linux0a;\n')
        env["CARGO_MANIFEST_DIR"] = str(source)
        crates += ("ratatui", "crossbeam_channel", "libc", "unicode_width")
    cmd = ["rustc", "--edition=2024", "--test", str(tests), "-Dwarnings", "-o", str(dest)]
    for folder in sorted(dirs):
        cmd.extend(["-L", "dependency=" + folder])
    for name in crates:
        cmd.extend(["--extern", name + "=" + libraries[name]])
    if sp.run(cmd, cwd=source, env=env).returncode:
        sys.exit("Probe compilation failed, see rustc diagnostics above.")


def explorer_run(work, source, mode):
    binary = work / mode
    compile_probes(binary, source, explorer=True, direct=mode == "direct")
    with tempfile.TemporaryDirectory(dir=fixtures) as home:
        result = sp.run([binary, "--exact", "linux0a::compare", "--nocapture", "--test-threads=1"],
                        cwd=home, timeout=90, capture_output=True, text=True, encoding="utf-8",
                        env={"HOME": home, "TMPDIR": home, "TERM": "dumb",
                             "PATH": "/nonexistent", "TZ": "UTC", "LC_ALL": "C"})
    if result.returncode:
        print(result.stdout, result.stderr, file=sys.stderr)
        result.check_returncode()
    assert "1 passed; 0 failed" in result.stdout
    # Each case closes its runtime before the next case. Check the actual
    # discover() entries against the independent per-generation input snapshots.
    observations, entries, invariants = [], [], []
    for line in result.stderr.splitlines():
        if line.startswith("discover "):
            entries.append(line)
            continue
        if line.startswith("same "):
            invariants.append(line)
        if line.startswith("calls "):
            match = re.fullmatch(r"calls (\S+) g(\d+) discovery=([01]) .* opens=(\d+)", line)
            assert match, line
            case, generation, count, opens = match.groups()
            invariants.append((case, generation, opens))
            expected = [] if mode == "clean" else [f"discover {generation}"] * int(count)
            assert entries == expected, (line, entries)
            entries.clear()
        observations.append(line)
    assert not entries and invariants, entries
    return observations, invariants


def compare_explorer(work):
    print("E. Explorer, MemFs, two workers, TestBackend, fresh home per arm")
    baseline = explorer_run(work, repo, "clean")
    copy = work / "copy"
    checked("git", "clone", "-q", "--no-hardlinks", "--no-checkout", str(repo), str(copy))
    checked("git", "-C", copy, "checkout", "-q", "--detach", REV)
    assert output("git", "-C", copy, "rev-parse", "HEAD") == REV
    assert not output("git", "-C", copy, "status", "--porcelain")
    patch = HERE / "explorer.patch"
    print("Patch SHA-256", hashlib.sha256(patch.read_bytes()).hexdigest())
    checked("git", "-C", copy, "apply", "--check", patch)
    checked("git", "-C", copy, "apply", patch)
    changed = output("git", "-C", copy, "status", "--porcelain")
    assert changed == "M src/tui/driver.rs", changed
    print("Disposable copy:", changed)
    control, expected = explorer_run(work, copy, "observed")
    assert baseline == (control, expected), (baseline, control)
    print("Clean baseline = instrumented normal control; discover entries verified")
    print(*control, sep="\n")
    direct, observed = explorer_run(work, copy, "direct")
    assert expected == observed, (expected, observed)
    print("Explicit bypass; discover entries verified")
    print(*direct, sep="\n")
    checked("git", "-C", copy, "apply", "--reverse", patch)
    assert not output("git", "-C", copy, "status", "--porcelain")
    print("PASS matched invariants, clean patch reversal")


def portable_checks(work):
    print("D. Portable gates, test runner with a child subreaper")
    for cmd in [
        ["cargo", "fmt", "--all", "--check"],
        ["python3", "-B", "scripts/test_release_candidate.py"],
        ["cargo", "clippy", "--locked", "--all-targets", "--all-features", "--", "-D", "warnings"],
    ]:
        checked(*cmd)
        print("  PASS", *cmd)
    log = work / "test.stdout"
    print("  python3 -B reap.py cargo test --locked --all-targets")
    with log.open("w") as file:
        result = sp.run([sys.executable, "-B", HERE / "reap.py", "cargo", "test",
                         "--locked", "--all-targets"], cwd=repo, stdout=file)
    data = log.read_text()
    if result.returncode:
        print(data[-3000:])
        result.check_returncode()
    stats = re.findall(r"^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;", data, re.M)
    assert stats, "test summary missing"
    print("  tests (pass, fail, ignored)", tuple(sum(map(int, col)) for col in zip(*stats)))
    print("  benchmark successes", len(re.findall("^Success$", data, re.M)))
    for line in data.splitlines():
        if line.startswith("test ") and ("... ignored" in line or "descendant_holding_stdout" in line):
            print(" ", line)
    checked(sys.executable, "-B", "scripts/miri.py", "--native-log", log)


clean()
print("Sweep", REV)
print("Cargo.lock SHA-256", hashlib.sha256((repo / "Cargo.lock").read_bytes()).hexdigest())
print(platform.system(), platform.release(), platform.machine(), *platform.libc_ver(),
      platform.freedesktop_os_release().get("PRETTY_NAME"))
print(output("rustc", "--version"), output("cargo", "--version"))
print(next(s for s in output("rustc", "-Vv").splitlines() if s.startswith("host:")))
print(output("du", "--version").splitlines()[0], "fixture storage", output("stat", "-fc", "%T", fixtures))
with tempfile.TemporaryDirectory(prefix="sweep-research-") as wd:
    work = Path(wd)
    os.environ.setdefault("CARGO_TARGET_DIR", str(work / "build"))
    os.environ["CARGO_TARGET_DIR"] = str(Path(os.environ["CARGO_TARGET_DIR"]).resolve())
    if args.explorer:
        compare_explorer(work)
    else:
        checked("cargo", "build", "--locked", "--release")
        target = Path(json.loads(output("cargo", "metadata", "--no-deps", "--format-version=1"))["target_directory"])
        with tempfile.TemporaryDirectory(dir=fixtures) as home:
            test_baseline(target / "release/sweep", Path(home))
        probe = work / "probes"
        compile_probes(probe)
        print("B. Native fixture observations and flat snapshot replay\nC. CLI controls using MemFs", flush=True)
        with tempfile.TemporaryDirectory(dir=fixtures) as parent:
            sp.run([probe, "--nocapture", "--test-threads=1"], cwd=parent, timeout=60,
                   env={"PATH": "/usr/bin:/bin", "TMPDIR": parent, "HOME": parent,
                        "TZ": "UTC", "LC_ALL": "C", "TERM": "dumb"}, check=True)
    if args.checks:
        portable_checks(work)
clean()
print("Verified unchanged checkout")
