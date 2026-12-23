#!/usr/bin/env python3
"""Stop a release tag whose commit is not a tested commit of main.

A guard against mistakes, run by the tag job before any package is built.
The workflow and this file come from the tagged commit, so who may create
a version tag remains a repository setting.
"""

import os
from pathlib import Path
import subprocess

from release_archive import Failure, require
from release_homebrew import MAIN, REPO, api, git

CI = ".github/workflows/ci.yml"
# A push to main runs every CI job but this one, which reviews pull requests.
SKIPPED = "Homebrew formula review"
WEB = f"https://github.com/{REPO}"


def on_main(repo, revision):
    """Whether `revision` is in the history of main as the remote has it now."""
    git(repo, "fetch", "--quiet", "--no-tags", "origin", MAIN)
    tip = git(repo, "rev-parse", "--verify", "FETCH_HEAD").decode().strip()
    return subprocess.run(["git", "merge-base", "--is-ancestor", revision, tip],
                          cwd=repo, check=False).returncode == 0


def complete(run):
    """Every suite of this run attempt passed. A run also succeeds when a
    job is skipped, so each job is read."""
    listing = api(f"actions/runs/{run['id']}/attempts/{run['run_attempt']}/jobs?per_page=100")
    jobs = listing["jobs"]
    require(listing["total_count"] == len(jobs), "incomplete job list")
    suites = [job for job in jobs if job["name"] != SKIPPED]
    return bool(suites) and all(job["conclusion"] == "success" for job in suites)


def tested(revision):
    """The successful CI run of `revision` on main, or a failure."""
    listing = api(f"actions/workflows/ci.yml/runs?head_sha={revision}&branch=main&per_page=100")
    runs = listing["workflow_runs"]
    require(listing["total_count"] == len(runs), "incomplete run list")
    for run in runs:
        if (run["head_sha"] == revision and run["head_branch"] == "main"
                and run["event"] in ("push", "workflow_dispatch")
                and run["path"].partition("@")[0] == CI
                and run["head_repository"]["full_name"] == REPO
                and run["status"] == "completed" and run["conclusion"] == "success"
                and complete(run)):
            return run
    raise Failure(f"no successful CI run of {revision} on main, wait for it or re-run it")


def main():
    require(os.environ["GITHUB_REPOSITORY"] == REPO, "unexpected repository")
    require(os.environ["GITHUB_EVENT_NAME"] == "push" and os.environ["GITHUB_REF_TYPE"] == "tag",
            "expected a pushed tag")
    revision = os.environ["GITHUB_SHA"]
    repo = Path.cwd()
    require(git(repo, "rev-parse", "--verify", "HEAD").decode().strip() == revision,
            "checkout is not the tagged commit")
    require(on_main(repo, revision), f"{revision} is not on main, tag a merged commit")
    run = tested(revision)
    print(f"{revision} is on main and passed CI: {WEB}/actions/runs/{run['id']}")


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Release stopped: {error}") from None
