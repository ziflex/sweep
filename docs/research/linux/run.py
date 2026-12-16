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


def compile_probes(dest):
    # Resolve exact rlib files via Cargo. mkfixture enables the pinned dev dependency
    # tempfile. The example itself is never started. No second dependency graph.
    lines = output("cargo", "build", "--locked", "--lib", "--example", "mkfixture",
                   "--message-format=json-render-diagnostics")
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
    cmd = ["rustc", "--edition=2024", "--test", str(HERE / "probes.rs"), "-Dwarnings", "-o", str(dest)]
    for folder in sorted(dirs):
        cmd.extend(["-L", "dependency=" + folder])
    for name in ("sweep", "rustix", "serde_json", "tempfile"):
        cmd.extend(["--extern", name + "=" + libraries[name]])
    if sp.run(cmd, cwd=repo).returncode:
        sys.exit("Probe compilation failed, see rustc diagnostics above.")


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
