#!/usr/bin/env python3
"""Offline tests of the release tag gate: a local remote and a fake GitHub."""

from contextlib import chdir, redirect_stdout
from copy import deepcopy
import io
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import release_gate as gate
from release_archive import Failure
from release_homebrew import REPO, git

ROOT = Path(__file__).resolve().parents[1]


class Gate(unittest.TestCase):
    def setUp(self):
        self.out = self.enterContext(redirect_stdout(io.StringIO()))
        self.lab = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.owner, self.repo, self.remote = (self.lab / name for name in ("owner", "runner", "remote.git"))
        self.enterContext(patch.dict(os.environ, GIT_ALLOW_PROTOCOL="file", GIT_CONFIG_NOSYSTEM="1",
                                     HOME=str(self.lab), GITHUB_REPOSITORY=REPO,
                                     GITHUB_EVENT_NAME="push", GITHUB_REF_TYPE="tag", GITHUB_REF_NAME="v1.2.3"))
        git(self.lab, "init", "-q", "--bare", "-b", "main", str(self.remote))
        git(self.lab, "init", "-q", "-b", "main", str(self.owner))
        git(self.owner, "remote", "add", "origin", self.remote.as_uri())
        self.first = self.commit("one")
        self.tagged = self.commit("two")
        git(self.lab, "clone", "-q", self.remote.as_uri(), str(self.repo))
        self.runs = {}
        self.jobs = {}
        self.asked = []
        self.enterContext(patch.object(gate, "api", self.api))
        self.ran(self.tagged)

    def commit(self, text, *, branch="main"):
        (self.owner / "file").write_text(text)
        git(self.owner, "add", "file")
        git(self.owner, "-c", "user.name=Maintainer", "-c", "user.email=m@example.invalid",
            "commit", "-qm", text)
        git(self.owner, "push", "-q", "origin", f"HEAD:refs/heads/{branch}")
        return git(self.owner, "rev-parse", "HEAD").decode().strip()

    def ran(self, revision, **changes):
        """Record a CI run of `revision` as GitHub reports a successful push to main."""
        number = changes.get("id", len(self.runs) + 1)
        self.runs[number] = dict(
            id=number, run_attempt=1,
            head_sha=revision, head_branch="main", event="push",
            path=".github/workflows/ci.yml", repository=dict(full_name=REPO),
            head_repository=dict(full_name=REPO),
            status="completed", conclusion="success") | changes
        run = self.runs[number]
        self.jobs[number] = [
            dict(name="CI passed", run_id=number, run_attempt=run["run_attempt"], head_sha=revision,
                 status="completed", conclusion="success")]
        return number

    def api(self, path):
        self.asked.append(path)
        listed = re.fullmatch(r"actions/workflows/ci\.yml/runs\?head_sha=(\w+)&branch=main&per_page=100", path)
        if listed:
            # GitHub filters by commit and branch. The gate must not rely on it.
            runs = list(self.runs.values())
            return deepcopy(dict(total_count=len(runs), workflow_runs=runs))
        number, attempt = map(int, re.fullmatch(
            r"actions/runs/(\d+)/attempts/(\d+)/jobs\?per_page=100", path).groups())
        self.assertEqual(attempt, self.runs[number]["run_attempt"])
        jobs = self.jobs[number]
        return deepcopy(dict(total_count=len(jobs), jobs=jobs))

    def check(self, revision=None):
        revision = revision or self.tagged
        git(self.repo, "fetch", "-q", "origin", "+refs/heads/*:refs/remotes/origin/*")
        git(self.repo, "checkout", "-q", "--detach", revision)
        with chdir(self.repo), patch.dict(os.environ, GITHUB_SHA=revision):
            gate.main()
        return self.out.getvalue()

    def refuse(self, reason, revision=None):
        with self.assertRaisesRegex(Failure, reason):
            self.check(revision)

    def test_a_tested_commit_of_main_passes(self):
        self.assertIn(f"{self.tagged} is on main and passed CI", self.check())
        self.assertIn(f"https://github.com/{REPO}/actions/runs/1/attempts/1\n", self.out.getvalue())
        # Main moving on does not withdraw an earlier commit's result.
        later = self.commit("three")
        self.assertIn("passed CI", self.check())
        self.refuse("no successful CI run", later)
        self.refuse("no successful CI run", self.first)

    def test_a_commit_outside_main_never_asks_github(self):
        side = self.commit("side", branch="topic")
        self.ran(side)
        self.asked.clear()
        self.refuse("is not on main", side)
        self.assertEqual(self.asked, [])
        # The same commit passes once main contains it.
        git(self.owner, "push", "-q", "origin", "HEAD:refs/heads/main")
        self.assertIn("passed CI", self.check(side))

    def test_incident_runs_independently_and_together(self):
        # Model CI passed on the incident SHA. The historical runs lacked
        # this job. The attempt and carried job start times are from #367.
        sha = "3f4740abca420f8d84268cccf4087c33c7a10287"
        self.runs.clear()
        push = self.ran(sha, id=52676343346, conclusion="failure")
        self.jobs[push][0]["conclusion"] = "failure"
        self.jobs[push].append(dict(self.jobs[push][0], name="macOS arm64", conclusion="cancelled"))
        self.jobs[push].append(dict(self.jobs[push][0], name="cargo-deny", conclusion="success"))
        manual = self.ran(sha, id=52740766199, event="workflow_dispatch",
                          run_attempt=2, run_started_at="2026-12-30T13:28:43Z")
        for job, time in (("Linux x86-64", "11:30:14"), ("Linux arm64", "11:37:51"),
                          ("Linux ASan", "11:30:13"), ("Miri", "11:32:49")):
            self.jobs[manual].append(dict(self.jobs[manual][0], name=job, started_at=f"2026-12-30T{time}Z"))
        nightly = self.ran(sha, id=52745305515, event="schedule")

        with patch.dict(self.runs, {push: self.runs[push]}, clear=True):
            with self.assertRaisesRegex(Failure, "CI ended with failure"):
                gate.tested(sha)
        for number in (manual, nightly):
            with self.subTest(run=number), patch.dict(self.runs, {number: self.runs[number]}, clear=True):
                self.assertEqual(gate.tested(sha)["id"], number)
        self.assertEqual(gate.tested(sha)["id"], manual)
        self.assertIn(f"actions/runs/{manual}/attempts/2/jobs?per_page=100", self.asked)
        self.assertNotIn(f"actions/runs/{manual}/attempts/1/jobs?per_page=100", self.asked)

    def test_push_needs_no_rehearsal_and_ordinary_job_labels_can_change(self):
        self.jobs[1].append(dict(self.jobs[1][0], name="Renamed native checks"))
        self.assertIn("passed CI", self.check())
        with patch.dict(os.environ, GITHUB_REF_NAME="v1.2.3-rc.1"):
            self.assertIn("passed CI", self.check())

    def test_only_this_workflow_and_repository_on_main_count(self):
        for changes in (dict(conclusion="cancelled"), dict(head_sha=self.first), dict(head_branch="topic"),
                        dict(event="pull_request"), dict(event="workflow_run"),
                        dict(path=".github/workflows/other.yml"),
                        dict(path=gate.CI + "@refs/heads/topic"),
                        dict(repository=dict(full_name="fork/sweep")),
                        dict(head_repository=dict(full_name="fork/sweep")),
                        dict(head_repository=None), dict(run_attempt=0), dict(run_attempt=None)):
            with self.subTest(changes=changes), patch.dict(self.runs[1], changes):
                with self.assertRaisesRegex(Failure, "no successful CI run"):
                    gate.tested(self.tagged)
        self.assertTrue(all("workflows/ci.yml/runs?" in path for path in self.asked))
        with patch.dict(self.runs[1], event="workflow_dispatch", path=gate.CI + "@" + gate.MAIN):
            self.assertIn("passed CI", self.check())

    def test_a_failed_rehearsal_does_not_disqualify_an_independent_push(self):
        self.runs.clear()
        self.ran(self.tagged, event="schedule", conclusion="failure")
        self.refuse("CI ended with failure")
        self.ran(self.tagged)
        self.assertIn("/actions/runs/2/attempts/1", self.check())

    def test_a_green_run_requires_one_successful_aggregate_from_this_attempt(self):
        self.runs.clear()
        self.ran(self.tagged, run_attempt=2)
        job, = self.jobs[1]
        for replacement, reason in (
                ([], "missing CI passed"),
                ([dict(job, name="Miri (pure modules)")], "missing CI passed"),
                ([job, job], "duplicate CI passed"),
                ([dict(job, status="in_progress")], "pending"),
                ([dict(job, head_sha=self.first)], "different commit"),
                ([dict(job, run_id=42)], "different run"),
                ([dict(job, run_attempt=1)], "wrong CI passed attempt"),
                ([dict(job, conclusion="skipped")], "CI passed was skipped"),
                ([dict(job, conclusion="cancelled")], "CI passed ended with cancelled"),
                ([dict(job, conclusion="failure")], "CI passed ended with failure"),
                ([dict(job, conclusion=None)], "missing CI passed conclusion")):
            with self.subTest(jobs=replacement):
                self.jobs[1] = replacement
                with self.assertRaisesRegex(Failure, reason):
                    gate.tested(self.tagged)

    def test_conflicting_attempts_of_one_run_are_ambiguous(self):
        self.runs[2] = dict(self.runs[1], run_attempt=2, conclusion="failure")
        self.refuse("ambiguous current attempt")
        self.assertEqual(len(self.asked), 1)

    def test_never_union_incomplete_runs_and_report_each_decision(self):
        self.jobs[1].clear()
        self.ran(self.tagged, event="workflow_dispatch", run_attempt=2, status="in_progress", conclusion=None)
        self.ran(self.tagged, event="schedule", conclusion="failure")
        with self.assertRaises(Failure) as refused:
            self.check()
        message = str(refused.exception)
        for detail in (self.tagged, "runs/1/attempts/1", "missing CI passed",
                       "runs/2/attempts/2", "pending", "wait for CI", "runs/3/attempts/1",
                       "failure", "re-run failed jobs"):
            self.assertIn(detail, message)
        self.assertNotIn("re-run all", message)
        self.ran(self.tagged, run_attempt=3)
        self.assertIn("/actions/runs/4/attempts/3", self.check())

    def test_api_failure_is_distinct_from_no_matching_runs(self):
        with patch.object(gate, "api", side_effect=subprocess.CalledProcessError(1, "gh")):
            self.refuse(f"{self.tagged}.*GitHub API error.*retry Release")
        listing = dict(total_count=1, workflow_runs=[self.runs[1]])
        with patch.object(gate, "api", side_effect=[listing, ValueError("malformed JSON")]):
            self.refuse("runs/1/attempts/1.*GitHub API error.*retry Release")
        self.runs.clear()
        self.refuse("no runs found")

    def test_truncated_lists_stop_the_release(self):
        full = self.api

        def truncated(kind):
            def answer(path):
                result = full(path)
                if kind in result:
                    result["total_count"] += 1
                return result
            return answer

        for kind, reason in (("workflow_runs", "incomplete run list"), ("jobs", "incomplete job list")):
            with self.subTest(kind=kind), patch.object(gate, "api", truncated(kind)):
                self.refuse(reason)

    def test_only_a_pushed_tag_of_this_repository_at_the_checkout(self):
        for name, value, reason in (("GITHUB_REPOSITORY", "fork/sweep", "unexpected repository"),
                                    ("GITHUB_EVENT_NAME", "workflow_dispatch", "expected a pushed tag"),
                                    ("GITHUB_REF_TYPE", "branch", "expected a pushed tag")):
            with self.subTest(name=name), patch.dict(os.environ, {name: value}):
                self.refuse(reason)
        git(self.repo, "checkout", "-q", "--detach", self.first)
        with chdir(self.repo), patch.dict(os.environ, GITHUB_SHA=self.tagged), \
                self.assertRaisesRegex(Failure, "checkout is not the tagged commit"):
            gate.main()


class Workflows(unittest.TestCase):
    def setUp(self):
        self.release = (ROOT / ".github/workflows/release.yml").read_text()
        self.ci = (ROOT / ".github/workflows/ci.yml").read_text()

    def test_the_gate_runs_before_any_package_is_built(self):
        tag = self.release.split("\n  tag:\n")[1].split("\n  qualify:\n")[0]
        self.assertIn("fetch-depth: 0", tag)
        self.assertIn("permissions:\n      actions: read\n      contents: read\n", tag)
        self.assertIn("python3 -B scripts/release_gate.py", tag)
        self.assertIn("qualify:\n    needs: tag\n", self.release)
        self.assertEqual(self.release.count("scripts/release_gate.py"), 1)

    def test_ci_reports_the_result_the_gate_expects_once(self):
        self.assertEqual(self.ci.count(f"    name: {gate.PASSED}\n"), 1)

    def test_every_commit_of_main_finishes_ci(self):
        header = self.ci.split("\njobs:\n")[0]
        self.assertIn(
            "concurrency:\n"
            "  group: ci-${{ github.event_name == 'pull_request' && github.ref || github.run_id }}\n"
            "  cancel-in-progress: ${{ github.event_name == 'pull_request' }}\n", header)


if __name__ == "__main__":
    unittest.main()
