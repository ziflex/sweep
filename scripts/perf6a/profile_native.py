"""Private release-profile library tests. Never build a product in the timed copy."""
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

from protocol import CheckFailed, MEASURED, REFERENCE, profile_plan, reason, require, verify_profile


def diagnostics(sha, save, *, mount_timer=False):
    module = "linux_fixtures" if sys.platform == "linux" else "fixtures"
    test = f"execute::{module}::perf6a_phases"
    with tempfile.TemporaryDirectory(prefix="sweep-phases-") as scratch:
        tree = Path(scratch)
        archive = subprocess.check_output(["git", "archive", sha])
        subprocess.run(["tar", "-xf", "-"], input=archive, cwd=tree, check=True)
        patches = {"diagnostic_patch_sha256": tree / "scripts/perf6a/timers.patch"}
        if mount_timer:
            patches["mount_patch_sha256"] = Path(__file__).resolve().with_name("mount-timer.patch")
        digests = {}
        for key, patch in patches.items():
            data = patch.read_bytes()
            subprocess.run(["git", "apply", "--no-index", "-"], input=data, cwd=tree, check=True)
            digests[key] = hashlib.sha256(data).hexdigest()
        save(digests)
        result = subprocess.run(
            ["cargo", "test", "--locked", "--release", "--lib", test, "--",
             "--exact", "--nocapture", "--test-threads=1"],
            cwd=tree, env={**os.environ, "SWEEP_GIT_COMMIT": sha}, text=True,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        rows = [json.loads(line.split("PHASES ", 1)[1])
                for line in result.stdout.splitlines() if "PHASES " in line]
        for row in rows:
            save(row)
        if (result.returncode or "confined fixture completed" not in result.stdout
                or "1 passed" not in result.stdout or "skipping:" in result.stdout):
            print(result.stdout[-2000:], file=sys.stderr)
            raise CheckFailed("native diagnostics failed")
        for (shape, trial), row in zip(profile_plan(), rows, strict=True):
            verify_profile(platform.system(), row, shape, trial, mount_timer=mount_timer)
        if mount_timer:
            abi, = re.findall(r"Landlock ABI (\d+): writes outside the grant denied", result.stdout)
            require(int(abi) >= 3, "Landlock unavailable")
            save({"landlock": int(abi), "confined": True})


def mount_diagnostics():
    """Independent second pass over the exact original archive, after the paired runs."""
    require(sys.argv[1:] == ["--mount-timer"], "only --mount-timer is supported")
    require(sys.platform == "linux" and os.getenv("SWEEP_REMOVAL_FIXTURES") == "required"
            and os.getuid() != 0 and os.getuid() == os.geteuid() and os.getgid() == os.getegid()
            and "CARGO_TARGET_DIR" not in os.environ, "requires ordinary Linux fixture setup")
    os.chdir(Path(__file__).resolve().parents[2])
    os.umask(0o022)
    os.environ["TMPDIR"] = "/var/tmp"
    Path("target").mkdir(exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix="perf6a-", dir="target")) / "mounts.jsonl"
    print(out, flush=True)
    vm = subprocess.run(["systemd-detect-virt"], text=True, stdout=subprocess.PIPE).stdout.strip()
    rustc = subprocess.check_output(["rustc", "-V"], text=True).strip()
    cargo = subprocess.check_output(["cargo", "-V"], text=True).strip()
    with out.open("x") as stream:
        def save(row):
            print(json.dumps(row, sort_keys=True, allow_nan=False, separators=(",", ":")),
                  file=stream, flush=True)
            os.fsync(stream.fileno())

        save({"mode": "mount-timer", "schema": 1, "measured": MEASURED, "reference": REFERENCE,
              "system": platform.system(), "architecture": platform.machine(), "filesystem": "ext4",
              "os": platform.freedesktop_os_release()["PRETTY_NAME"], "vm": vm, "rustc": rustc,
              "cargo": cargo, "python": platform.python_version(), "workers": 2,
              "kernel": platform.release(), "started": datetime.now(timezone.utc).isoformat(),
              "load": list(os.getloadavg())})
        try:
            diagnostics(MEASURED, save, mount_timer=True)
            save({"complete": datetime.now(timezone.utc).isoformat()})
        except BaseException as exc:
            save({"stopped": "mount timer", "reason": reason(exc)})
            raise


if __name__ == "__main__":
    mount_diagnostics()
