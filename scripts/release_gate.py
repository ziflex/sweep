#!/usr/bin/env python3
"""Stop a release tag whose commit is not a tested commit of main.

A guard against mistakes, run by the tag job before any package is built.
The workflow and this file come from the tagged commit, so who may create
a version tag remains a repository setting.
"""

from datetime import datetime
import os
from pathlib import Path
import re
import subprocess

from release_archive import TARGETS, Failure, require
from release_homebrew import MAIN, REPO, VERSION, api, git

CI = ".github/workflows/ci.yml"
FORMULA = "Homebrew formula review"
ORDINARY = {
    "macOS arm64 (fmt, clippy, tests, release, smoke)",
    "Linux x86-64 (portable and native tests, clippy, release, smoke)",
    "Linux arm64 (portable and native tests, clippy, release, smoke)",
    "cargo-deny (advisories, licenses, bans, sources)",
    "AddressSanitizer (Linux provider + scanner)",
    "Miri (pure modules)",
}
# Dispatch also runs the rehearsal. Even a complete rehearsal never
# supplies the artifacts or replaces the qualification of the tag.
PACKAGES = {f"Qualification / Release packages / {t.triple}": t.triple for t in TARGETS}
REHEARSAL = {
    f"Qualification / Package transfer for {MAIN}",
    "Qualification / AddressSanitizer (macOS, platform + scanner)",
    "Qualification / Release draft rehearsal (simulated GitHub)",
    *PACKAGES,
    *(f"Qualification / Homebrew {target.triple} (two private packages, install, test, upgrade, uninstall)"
      for target in TARGETS),
}
WEB = f"https://github.com/{REPO}"


def on_main(repo, revision):
    """Whether `revision` is in the history of main as the remote has it now."""
    git(repo, "fetch", "--quiet", "--no-tags", "origin", MAIN)
    tip = git(repo, "rev-parse", "--verify", "FETCH_HEAD").decode().strip()
    return subprocess.run(["git", "merge-base", "--is-ancestor", revision, tip],
                          cwd=repo, check=False).returncode == 0


def started_this_attempt(job, run):
    # GitHub copies earlier successes into a failed-jobs-only rerun under
    # its NEW attempt number. The original job start time survives.
    try:
        return (datetime.strptime(job["started_at"], "%Y-%m-%dT%H:%M:%SZ")
                >= datetime.strptime(run["run_started_at"], "%Y-%m-%dT%H:%M:%SZ"))
    except (KeyError, TypeError, ValueError):
        return False


def package_check(job, stable):
    """Manual CI must exercise the package path for this kind of tag."""
    triple = PACKAGES[job["name"]]
    expected = (rf"Test Homebrew {triple} [0-9a-f]{{64}} [0-9a-f]{{64}}" if stable
                else f"Verify prerelease {triple}")
    checks = [step for step in job.get("steps", [])
              if step["name"].startswith(("Test Homebrew ", "Verify prerelease "))]
    return (len(checks) == 1 and re.fullmatch(expected, checks[0]["name"])
            and checks[0]["status"] == "completed" and checks[0]["conclusion"] == "success")


def complete(run, stable):
    """Every suite of this run attempt passed. A run also succeeds when a
    job is skipped, so each job is read."""
    listing = api(f"actions/runs/{run['id']}/attempts/{run['run_attempt']}/jobs?per_page=100")
    jobs = listing["jobs"]
    require(listing["total_count"] == len(jobs), "incomplete job list")
    manual = run["event"] == "workflow_dispatch"
    required = ORDINARY | REHEARSAL if manual else ORDINARY
    skipped = {FORMULA} if manual else {FORMULA, "Qualification"}
    seen = set()
    for job in jobs:
        name = job["name"]
        if (name in seen or job["run_id"] != run["id"] or job["run_attempt"] != run["run_attempt"]
                or job["head_sha"] != run["head_sha"] or job["status"] != "completed"):
            return False
        if name in skipped:
            if job["conclusion"] != "skipped":
                return False
        elif (name not in required or job["conclusion"] != "success"
              or not started_this_attempt(job, run)
              or (name in PACKAGES and not package_check(job, stable))):
            return False
        seen.add(name)
    return required <= seen


def tested(revision, *, stable=True):
    """The successful CI run of `revision` on main, or a failure."""
    listing = api(f"actions/workflows/ci.yml/runs?head_sha={revision}&branch=main&per_page=100")
    runs = listing["workflow_runs"]
    require(listing["total_count"] == len(runs), "incomplete run list")
    for run in runs:
        if (run["head_sha"] == revision and run["head_branch"] == "main"
                and run["event"] in ("push", "workflow_dispatch")
                and run["path"] in (CI, f"{CI}@{MAIN}")
                and run["repository"]["full_name"] == REPO
                and run["head_repository"]["full_name"] == REPO
                and run["status"] == "completed" and run["conclusion"] == "success"
                and complete(run, stable)):
            return run
    raise Failure(f"no successful CI run of {revision} on main, wait for it or re-run all jobs")


def main():
    require(os.environ["GITHUB_REPOSITORY"] == REPO, "unexpected repository")
    require(os.environ["GITHUB_EVENT_NAME"] == "push" and os.environ["GITHUB_REF_TYPE"] == "tag",
            "expected a pushed tag")
    revision = os.environ["GITHUB_SHA"]
    repo = Path.cwd()
    require(git(repo, "rev-parse", "--verify", "HEAD").decode().strip() == revision,
            "checkout is not the tagged commit")
    require(on_main(repo, revision), f"{revision} is not on main, tag a merged commit")
    run = tested(revision, stable=bool(VERSION.fullmatch(os.environ["GITHUB_REF_NAME"].removeprefix("v"))))
    print(f"{revision} is on main and passed CI: {WEB}/actions/runs/{run['id']}")


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Release stopped: {error}") from None
