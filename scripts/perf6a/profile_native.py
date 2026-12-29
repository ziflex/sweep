"""Private release-profile library tests. Never build a product in the timed copy."""
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile

from protocol import profile_plan, verify_profile


def diagnostics(sha, save):
    module = "linux_fixtures" if sys.platform == "linux" else "fixtures"
    test = f"execute::{module}::perf6a_phases"
    with tempfile.TemporaryDirectory(prefix="sweep-phases-") as scratch:
        tree = Path(scratch)
        archive = subprocess.check_output(["git", "archive", sha])
        subprocess.run(["tar", "-xf", "-"], input=archive, cwd=tree, check=True)
        patch = tree / "scripts/perf6a/timers.patch"
        subprocess.run(["git", "apply", "--no-index", str(patch)], cwd=tree, check=True)
        save({"diagnostic_patch_sha256": hashlib.sha256(patch.read_bytes()).hexdigest()})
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
            raise ValueError("native diagnostics failed")
        for (shape, trial), row in zip(profile_plan(), rows, strict=True):
            verify_profile(platform.system(), row, shape, trial)
