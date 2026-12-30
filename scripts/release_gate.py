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
from release_homebrew import MAIN, REPO, WEB, api, git

CI = ".github/workflows/ci.yml"
PASSED = "CI passed"


def on_main(repo, revision):
    """Whether `revision` is in the history of main as the remote has it now."""
    git(repo, "fetch", "--quiet", "--no-tags", "origin", MAIN)
    tip = git(repo, "rev-parse", "--verify", "FETCH_HEAD").decode().strip()
    return subprocess.run(["git", "merge-base", "--is-ancestor", revision, tip],
                          cwd=repo, check=False).returncode == 0


def listing(path, key):
    """A partial page could hide another job with the same name."""
    kind = "run" if key == "workflow_runs" else "job"
    try:
        response = api(path)
    except (OSError, subprocess.CalledProcessError, ValueError):
        raise Failure(f"GitHub API error reading the {kind} list, retry Release once available") from None
    require(isinstance(response, dict), f"invalid GitHub API {kind} list, retry Release")
    items = response.get(key)
    require(isinstance(items, list) and type(response.get("total_count")) is int
            and response["total_count"] == len(items) <= 100
            and all(isinstance(item, dict) for item in items),
            f"incomplete {kind} list from GitHub API, retry Release")
    return items


def require_success(item, name):
    status = item.get("status")
    require(status, f"missing {name} status from GitHub API, retry Release")
    require(status == "completed", f"{name} pending ({status}), wait for CI and retry Release")
    result = item.get("conclusion")
    require(result, f"missing {name} conclusion from GitHub API, retry Release")
    require(result != "skipped", f"{name} was skipped, check the workflow and its prerequisites")
    require(result == "success", f"{name} ended with {result}, inspect CI and re-run failed jobs")


def check_run(run, revision):
    require(run.get("head_sha") == revision, "different commit")
    require(run.get("head_branch") == "main", "wrong branch")
    require(run.get("event") in ("push", "workflow_dispatch", "schedule"), "wrong event")
    require(run.get("path") in (CI, f"{CI}@{MAIN}"), "wrong workflow or ref")
    for key in ("repository", "head_repository"):
        repo = run.get(key)
        require(isinstance(repo, dict) and repo.get("full_name") == REPO, f"wrong {key}")
    require_success(run, "CI")

    # A skipped job can leave the run green. Read only the effective result
    # for this attempt, including successes GitHub carried over on a retry.
    path = f"actions/runs/{run['id']}/attempts/{run['run_attempt']}/jobs?per_page=100"
    jobs = listing(path, "jobs")
    require(all(isinstance(job.get("name"), str) for job in jobs), "incomplete job names, retry Release")
    matches = [job for job in jobs if job["name"] == PASSED]
    require(matches, f"missing {PASSED}, check the CI workflow at this commit")
    require(len(matches) == 1, f"duplicate {PASSED} jobs, check the CI workflow at this commit")
    job, = matches
    require(type(job.get("run_id")) is int and job["run_id"] == run["id"],
            f"{PASSED} belongs to a different run")
    require(type(job.get("run_attempt")) is int and job["run_attempt"] == run["run_attempt"],
            f"wrong {PASSED} attempt, check GitHub and retry Release")
    require(job.get("head_sha") == revision, f"{PASSED} belongs to a different commit")
    require_success(job, PASSED)


def attempt_url(run):
    return f"{WEB}/actions/runs/{run['id']}/attempts/{run['run_attempt']}"


def tested(revision):
    """Any one successful CI run on main for this exact commit suffices."""
    message = f"no successful CI run of {revision} on main"
    try:
        runs = listing(f"actions/workflows/ci.yml/runs?head_sha={revision}&branch=main&per_page=100",
                       "workflow_runs")
    except Failure as error:
        raise Failure(f"{message}: {error}") from None

    reasons = []
    ids = [run.get("id") for run in runs]
    for run in runs:
        if not all(type(run.get(key)) is int and run[key] > 0 for key in ("id", "run_attempt")):
            reasons.append("invalid CI run ID or attempt from GitHub API, retry Release")
            continue
        try:
            require(ids.count(run["id"]) == 1, "ambiguous current attempt, retry Release")
            check_run(run, revision)
        except Failure as error:
            reasons.append(f"{attempt_url(run)} ({run.get('event')}): {error}")
        else:
            return run
    if not runs:
        reasons.append("no runs found, check Actions for CI on this commit of main")
    raise Failure("\n".join([message, *reasons]))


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
    print(f"{revision} is on main and passed CI: {attempt_url(run)}")


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Release stopped: {error}") from None
