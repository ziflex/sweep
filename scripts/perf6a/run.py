#!/usr/bin/env python3
"""Run the fixed disposable campaign. No path, executable or command arguments."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tempfile

from profile_native import diagnostics
from protocol import REFERENCE, SHAPES, plan, require, verify_header, verify_leg

ROOT = Path(__file__).resolve().parents[2]
SWEEP = ROOT / "target/release/sweep"


def capture(*argv):
    return subprocess.check_output(argv, text=True).strip()


def now():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def revision():
    require(not capture("git", "status", "--porcelain"), "need a clean checkout")
    sha = capture("git", "rev-parse", "HEAD")
    changed = capture("git", "diff", "--name-only", REFERENCE, sha).splitlines()
    require(changed and all(p.startswith(("tests/", "scripts/perf6a/")) for p in changed),
            "use the measured harness commit, not a docs or product revision")
    return sha


def build():
    lines = capture("cargo", "test", "--locked", "--release", "--test", "marked_folders",
                    "--no-run", "--message-format=json")
    binaries = [r["executable"] for r in map(json.loads, lines.splitlines())
                if r.get("target", {}).get("name") == "marked_folders" and r.get("executable")]
    binary, = map(Path, binaries)
    require(binary.resolve().is_relative_to(ROOT / "target") and not binary.is_symlink(),
            "use the default target directory")
    # Leave the default, non-test build as the executable under test.
    subprocess.run(["cargo", "build", "--locked", "--release"], check=True)
    return binary


def header(sha, binary, smoke):
    system = platform.system()
    if system == "Darwin":
        tool = Path("/bin/rm")
        os_name = capture("sw_vers", "-productVersion") + " " + capture("sw_vers", "-buildVersion")
        version = os_name
        vm = {"0": "native", "1": "virtual"}[capture("sysctl", "-n", "kern.hv_vmm_present")]
        cpu = capture("sysctl", "-n", "machdep.cpu.brand_string")
        ram = int(capture("sysctl", "-n", "hw.memsize"))
    else:
        tool = Path("/usr/bin/rm")
        os_name = platform.freedesktop_os_release()["PRETTY_NAME"]
        version = "see confined control"
        vm = subprocess.run(["systemd-detect-virt"], text=True, stdout=subprocess.PIPE).stdout.strip()
        cpu = platform.machine()
        ram = os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE")
    patch = subprocess.check_output(["git", "diff", "--binary", "--full-index", "--no-renames",
                                     "--no-color", "--no-ext-diff", REFERENCE, sha])
    generator = hashlib.sha256(Path("tests/support/workload.rs").read_bytes()
                               + Path("tests/support/marked/tree.rs").read_bytes()).hexdigest()
    return {
        "generator_sha256": generator, "schema": 1, "started": now(), "mode": "smoke" if smoke else "full",
        "reference": REFERENCE, "measured": sha, "patch_sha256": hashlib.sha256(patch).hexdigest(),
        "test_sha256": digest(binary), "release_sha256": digest(SWEEP),
        "architecture": platform.machine(), "system": system, "os": os_name,
        "kernel": platform.release(), "vm": vm, "cpu": cpu, "cpus": os.cpu_count(), "ram_bytes": ram,
        "filesystem": "apfs" if system == "Darwin" else "ext4",
        "launcher": str(tool), "tool": str(tool.resolve(strict=True)),
        "rm_sha256": digest(tool), "tool_version": version,
        "rustc": capture("rustc", "-V"), "cargo": capture("cargo", "-V"), "python": platform.python_version(),
        "terminal": [120, 24], "workers": 2, "shapes": {s: list(v) for s, v in SHAPES.items()},
    }


def leg(binary, expected):
    name = expected["leg"] + ("-fds" if expected["kind"] == "fds" else "")
    stamp = {"started": now(), "load": list(os.getloadavg())}
    result = subprocess.run(
        [binary, "--ignored", "--exact", "run_leg", "--nocapture", "--test-threads=1"],
        env={**os.environ, "PERF6A_SHAPE": expected["shape"], "PERF6A_LEG": name},
        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    matches = re.findall(r"PERF6A (\{.*\})", result.stdout)
    if result.returncode or len(matches) != 1 or "1 passed" not in result.stdout:
        print(result.stdout[-1600:], file=sys.stderr)
        # No PTY text, fixture paths or native error strings in the evidence.
        known = ("wrong root", "unexpected receipt", "no ENOENT", "timeout at scan",
                 "timeout at settled selection", "timeout at review", "timeout at arm",
                 "timeout at cancelled", "timeout at redraw", "report/refresh timed out",
                 "child did not finish", "launcher exited early", "confined child failed")
        reason = next((msg for msg in known if msg in result.stdout), "harness or control failure")
        return {**expected, **stamp, "failure": reason, "status": result.returncode}
    return {**expected, **stamp, **json.loads(matches[0])}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--smoke", action="store_true", help="only the two untimed link controls")
    args = parser.parse_args()
    os.chdir(ROOT)
    os.umask(0o022)
    require((sys.platform == "darwin" and platform.machine() == "arm64") or
            (sys.platform == "linux" and os.getenv("SWEEP_REMOVAL_FIXTURES") == "required"),
            "requires macOS arm64 or Linux with SWEEP_REMOVAL_FIXTURES=required")
    require(os.getuid() != 0 and os.getuid() == os.geteuid() and os.getgid() == os.getegid(),
            "ordinary account required")
    if sys.platform == "linux":
        # Use the same fixed parent for the separate native fixture supervisor.
        os.environ["TMPDIR"] = "/var/tmp"
    require(not any(k in os.environ for k in ("SWEEP_GIT_COMMIT", "SWEEP_GIT_DATE", "CARGO_TARGET_DIR")),
            "use a real checkout and default target")
    sha = revision()
    binary = build()
    meta = header(sha, binary, args.smoke)
    verify_header(meta)
    out = Path(tempfile.mkdtemp(prefix="perf6a-", dir="target")) / "trials.jsonl"
    print(out, flush=True)
    with out.open("x") as stream:
        def save(value):
            print(json.dumps(value, sort_keys=True, allow_nan=False, separators=(",", ":")),
                  file=stream, flush=True)
            os.fsync(stream.fileno())

        save(meta)
        stage = "setup"
        try:
            for expected in plan():
                if args.smoke and expected["kind"] != "control":
                    break
                stage = expected["pair"] + "/" + expected["leg"]
                print(stage, flush=True)
                row = leg(binary, expected)
                save(row)
                require("failure" not in row, "invalid leg")
                verify_leg(meta, expected, row)
            if not args.smoke:
                stage = "native diagnostics"
                print(stage, flush=True)
                diagnostics(sha, save)
            stage = "provenance"
            require(sha == revision() and digest(SWEEP) == meta["release_sha256"]
                    and digest(binary) == meta["test_sha256"]
                    and digest(Path(meta["tool"])) == meta["rm_sha256"], "build changed")
            save({"complete": now()})
        except BaseException as exc:
            save({"stopped": stage, "reason": type(exc).__name__})
            raise


if __name__ == "__main__":
    main()
