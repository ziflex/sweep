#!/usr/bin/env python3
"""Offline tests of the release tag gate: a local remote and a fake GitHub."""

from contextlib import chdir, redirect_stdout
from copy import deepcopy
import io
import os
from pathlib import Path
import re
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
        number = len(self.runs) + 1
        self.runs[number] = dict(
            id=number, run_attempt=2, run_started_at="2026-01-02T02:00:00Z",
            head_sha=revision, head_branch="main", event="push",
            path=".github/workflows/ci.yml", repository=dict(full_name=REPO),
            head_repository=dict(full_name=REPO),
            status="completed", conclusion="success") | changes
        run = self.runs[number]
        manual = run["event"] == "workflow_dispatch"
        names = gate.ORDINARY | gate.REHEARSAL if manual else gate.ORDINARY
        skipped = [gate.FORMULA] if manual else [gate.FORMULA, "Qualification"]
        self.jobs[number] = [
            dict(name=name, run_id=number, run_attempt=run["run_attempt"], head_sha=revision,
                 started_at=None if name in skipped else "2026-01-02T02:00:01Z",
                 status="completed", conclusion="skipped" if name in skipped else "success")
            for name in skipped + sorted(names)]
        for job in self.jobs[number]:
            if job["name"] in gate.PACKAGES:
                target = gate.PACKAGES[job["name"]]
                job["steps"] = [dict(name=f"Test Homebrew {target} {'a' * 64} {'b' * 64}",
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
        self.assertIn("/actions/runs/1\n", self.out.getvalue())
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

    def test_only_a_completed_success_of_this_workflow_on_main_counts(self):
        for changes in (dict(conclusion="failure"), dict(conclusion="cancelled"),
                        dict(status="in_progress", conclusion=None),
                        dict(head_sha=self.first), dict(head_branch="topic"),
                        dict(event="pull_request"), dict(event="schedule"),
                        dict(path=".github/workflows/other.yml"),
                        dict(path=gate.CI + "@refs/heads/topic"),
                        dict(repository=dict(full_name="fork/sweep")),
                        dict(head_repository=dict(full_name="fork/sweep"))):
            with self.subTest(changes=changes):
                self.runs.clear()
                self.ran(self.tagged, **changes)
                self.refuse("no successful CI run")
        # A manual run on main is the same workflow on the same commit.
        self.runs.clear()
        self.ran(self.tagged, event="workflow_dispatch", path=".github/workflows/ci.yml@refs/heads/main")
        self.assertIn("passed CI", self.check())
        # A later success stands beside an earlier failure of the same commit.
        self.runs.clear()
        self.ran(self.tagged, conclusion="failure")
        self.ran(self.tagged)
        self.assertIn("/actions/runs/2\n", self.check())

    def test_a_successful_run_with_a_missing_suite_does_not_count(self):
        for conclusion in ("skipped", "cancelled", "failure", None):
            with self.subTest(conclusion=conclusion):
                self.jobs[1][2]["conclusion"] = conclusion
                self.refuse("no successful CI run")
        self.jobs[1] = self.jobs[1][:1]
        self.refuse("no successful CI run")

    def test_manual_ci_must_exercise_the_correct_package_path(self):
        self.runs.clear()
        run = self.ran(self.tagged, event="workflow_dispatch")
        for job in self.jobs[run]:
            if job["name"] not in gate.PACKAGES:
                continue
            check, = job["steps"]
            prerelease = dict(check, name="Verify prerelease " + gate.PACKAGES[job["name"]])
            for steps in ([], [check, check], [dict(check, conclusion="skipped")], [prerelease],
                          [dict(check, name=check["name"][:-1])]):
                with self.subTest(job=job["name"], steps=steps), patch.dict(job, steps=steps):
                    self.refuse("no successful CI run")
            job["steps"] = [prerelease]
        with patch.dict(os.environ, GITHUB_REF_NAME="v1.2.3-rc.1"):
            self.assertIn("passed CI", self.check())

    def test_one_missing_leg_duplicate_or_foreign_job_invalidates_the_attempt(self):
        for event in ("push", "workflow_dispatch"):
            self.runs.clear()
            self.ran(self.tagged, event=event)
            jobs = self.jobs[1]
            for i, job in enumerate(jobs):
                if job["conclusion"] == "skipped":
                    continue
                for replacement in ([], [job, job], [dict(job, status="in_progress")],
                                    *([dict(job, conclusion=value)]
                                      for value in ("failure", "cancelled", "skipped", None)),
                                    [dict(job, head_sha=self.first)], [dict(job, run_id=42)],
                                    [dict(job, run_attempt=1)], [dict(job, name="Miri (discovery only)")]):
                    with self.subTest(event=event, name=job["name"], replacement=replacement):
                        self.jobs[1] = jobs[:i] + replacement + jobs[i + 1:]
                        with self.assertRaisesRegex(Failure, "no successful CI run"):
                            gate.tested(self.tagged)

    def test_a_partial_rerun_relabels_old_successes_with_the_new_attempt_number(self):
        for event in ("push", "workflow_dispatch"):
            self.runs.clear()
            self.ran(self.tagged, event=event)
            leg, = [job for job in self.jobs[1] if job["name"].startswith("Linux arm64")]
            for start in (None, "invalid", "2026-01-02T01:59:59Z"):
                with self.subTest(event=event, start=start):
                    leg["started_at"] = start
                    with self.assertRaisesRegex(Failure, "no successful CI run"):
                        gate.tested(self.tagged)
            leg["started_at"] = self.runs[1]["run_started_at"]
            self.assertEqual(gate.tested(self.tagged)["id"], 1)
            del self.runs[1]["run_started_at"]
            with self.assertRaisesRegex(Failure, "no successful CI run"):
                gate.tested(self.tagged)

    def test_never_union_partial_runs_but_accept_a_complete_rerun(self):
        self.ran(self.tagged)
        self.jobs[1].pop()
        self.jobs[2].pop(-2)
        self.refuse("no successful CI run")
        self.ran(self.tagged, run_attempt=3)
        self.assertIn("/actions/runs/3", self.check())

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

    def test_the_skipped_job_is_named_as_in_ci(self):
        self.assertEqual(self.ci.count(f"    name: {gate.FORMULA}\n"), 1)
        review = self.ci.split(f"    name: {gate.FORMULA}\n")[1].split("\n    runs-on:")[0]
        self.assertIn("if: github.event_name == 'pull_request'", review)

    def test_every_commit_of_main_finishes_ci(self):
        header = self.ci.split("\njobs:\n")[0]
        self.assertIn(
            "concurrency:\n"
            "  group: ci-${{ github.event_name == 'pull_request' && github.ref || github.run_id }}\n"
            "  cancel-in-progress: ${{ github.event_name == 'pull_request' }}\n", header)


if __name__ == "__main__":
    unittest.main()
