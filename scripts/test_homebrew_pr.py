#!/usr/bin/env python3
"""Exercise the proposal and PR check against a bare Git remote and offline REST fixtures."""

import base64
from contextlib import chdir, redirect_stdout
from copy import deepcopy
from dataclasses import replace
import io
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import homebrew_pr as pr
import release_archive as archive
import release_homebrew as brew
from homebrew_pr import BOT, FORMULA, MAIN, PREFIX, REPO, WEB, git, rev
from release_archive import MACOS, TARGETS, Failure, sha256


def release(version):
    identity = sha256(version.encode())
    digests = {name: sha256(name.encode()) for name in archive.archive_names(version)}
    sums = archive.sums_text(digests).encode()
    return brew.Release(version, identity[:40], int(identity[:6], 16), (
        *((index, 1000 + index, value) for index, value in enumerate(digests.values(), 1)),
        (4, len(sums), sha256(sums))))


def changed_formula(version, target):
    """The formula with another checksum on one platform only."""
    digests = release(version).digests
    return brew.formula(version, digests | {archive.archive_name(version, target): "a" * 64})


def validation(proof, number, attempt=1):
    """The jobs of one complete run attempt, as GitHub lists them."""
    def job(index, name, *steps, conclusion="success"):
        return dict(id=100 * number + 10 * (attempt - 1) + index, name=name,
                    conclusion=conclusion, run_attempt=attempt,
                    started_at=f"2026-01-{attempt:02d}T00:01:00Z",
                    steps=[dict(name=step, conclusion="success") for step in steps])

    return [job(0, "resolve", "Identify the published release and its formula"),
            *(job(index, f"validate ({target.triple})", "Set up job",
                  f"Test formula {target.triple} {proof}") for index, target in enumerate(TARGETS, 1)),
            # The proposal job lists itself while it runs.
            job(4, "propose", conclusion=None)]


class Remote(unittest.TestCase):
    def setUp(self):
        self.enterContext(redirect_stdout(io.StringIO()))
        self.lab = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.repo = self.lab / "runner"
        self.owner = self.lab / "maintainer"
        self.remote = self.lab / "remote.git"
        self.summary = self.lab / "summary"
        self.output = self.lab / "output"
        self.enterContext(patch.dict(os.environ, GIT_ALLOW_PROTOCOL="file", GIT_CONFIG_NOSYSTEM="1",
                                     HOME=str(self.lab), GITHUB_STEP_SUMMARY=str(self.summary),
                                     GITHUB_OUTPUT=str(self.output), GITHUB_REPOSITORY=REPO,
                                     GITHUB_RUN_ATTEMPT="1"))
        git(self.lab, "init", "-q", "--bare", "-b", "main", str(self.remote))
        git(self.lab, "init", "-q", "-b", "main", str(self.owner))
        git(self.owner, "remote", "add", "origin", self.remote.as_uri())
        self.advance("Cargo.toml", b'[package]\nname = "sweep-disk"\nversion = "0.2.0-rc.1"\n')
        git(self.lab, "clone", "-q", self.remote.as_uri(), str(self.repo))
        self.pulls = {}
        self.comments = {}
        self.runs = {}
        self.releases = {"v" + v: release(v) for v in ("0.8.0", "0.9.0", "0.10.0", "1.0.0")}
        self.writes = []
        self.turn = 0
        self.deny = set()
        self.lost = set()
        self.before = {}
        self.enterContext(patch.object(brew, "api", self.api))
        self.enterContext(patch.object(pr, "api", self.api))

    def tearDown(self):
        # Only advance(), representing a maintainer, may move the live tap.
        self.assertEqual(rev(self.remote, MAIN), self.main)

    def advance(self, path, content):
        target = self.owner / path
        if content is None:
            target.unlink()
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(content)
        git(self.owner, "add", path)
        git(self.owner, "-c", "user.name=Maintainer", "-c", "user.email=m@example.invalid",
            "commit", "-qm", "Maintainer change")
        git(self.owner, "push", "-q", "origin", "main")
        self.main = rev(self.owner, "HEAD")
        return self.main

    def checkout(self):
        git(self.repo, "checkout", "-q", "--detach", pr.fetch(self.repo, MAIN))

    def propose(self, version="0.9.0", event="release", *, validated=None, attempt=1, change=None):
        value = self.releases["v" + version]
        source = rev(self.repo, "HEAD")
        proof = (validated or value).proof(source)
        run = str(len(self.runs) + 1)
        attempts = {n: dict(event=event, revision=value.revision,
                            run_started_at=f"2026-01-{n:02d}T00:00:30Z",
                            jobs=validation(proof, int(run), n))
                    for n in range(1, attempt + 1)}
        self.runs[run] = attempts
        if change:
            change(attempts)
        with chdir(self.repo), patch.dict(os.environ, GITHUB_EVENT_NAME=event, GITHUB_REF=MAIN,
                GITHUB_RUN_ID=run, GITHUB_RUN_ATTEMPT=str(attempt),
                RELEASE_ID=str(value.release_id), GITHUB_SHA=value.revision,
                RELEASE_TAG="v" + version, VALIDATED_PROOF=proof), \
                patch.object(sys, "argv", ["homebrew_pr.py", "--propose"]):
            pr.main()

    def check(self, number=1):
        self.checkout()
        self.output.write_text("")
        with chdir(self.repo), patch.dict(os.environ, GITHUB_EVENT_NAME="pull_request",
                GITHUB_BASE_REF="main", PR_HEAD=rev(self.remote, f"refs/pull/{number}/head"),
                PR_NUMBER=str(number)), patch.object(sys, "argv", ["homebrew_pr.py", "--check-pr"]):
            pr.main()
        return self.output.read_text()

    def api(self, path, *, method="GET", data=None, paginate=False):
        if path in self.before:
            self.before.pop(path)()
        if method == "GET":
            return deepcopy(self.get(path, paginate))
        self.writes.append(path)
        if path in self.deny:
            raise subprocess.CalledProcessError(1, "denied")
        response = self.mutate(path, method, data)
        if path in self.lost:
            self.lost.remove(path)
            raise subprocess.CalledProcessError(1, "lost response")
        return deepcopy(response)

    def get(self, path, paginate):
        if path.startswith("releases/tags/"):
            tag = path.split("/")[-1]
            value = self.releases[tag]
            assets = [dict(name=name, id=asset, state="uploaded", size=size,
                           browser_download_url=brew.url(value.version, name), digest="sha256:" + digest)
                      for name, (asset, size, digest) in value.pins.items()]
            # Every lookup returns another order.
            self.turn += 1
            assets = assets[self.turn % 4:] + assets[:self.turn % 4]
            return dict(tag_name=tag, id=value.release_id, published_at="2026-01-01",
                        draft=False, prerelease=False, assets=assets)
        if path.startswith("commits/refs/tags/"):
            return dict(sha=self.releases[path.split("/")[-1]].revision)
        if path.startswith("contents/Cargo.toml?ref="):
            value, = [r for r in self.releases.values() if path.endswith("=" + r.revision)]
            manifest = f'[package]\nname = "sweep-disk"\nversion = "{value.version}"\n'
            return dict(content=base64.b64encode(manifest.encode()).decode())
        if path.startswith("commits/"):
            sha = path.split("/")[-1]
            author, committer, parents, message = git(
                self.remote, "show", "-s", "--format=%an%n%cn%n%P%n%B", sha
            ).decode().rstrip().split("\n", 3)
            # GitHub signs the Actions bot's REST commits as web-flow.
            signed = committer == BOT
            verification = dict(verified=signed, reason="valid" if signed else "unsigned")
            return dict(sha=sha, author=dict(login=author),
                        committer=dict(login="web-flow" if signed else committer),
                        parents=[dict(sha=s) for s in parents.split()],
                        commit=dict(message=message, verification=verification))
        if path.startswith("actions/runs/"):
            match = re.fullmatch(r"actions/runs/(\d+)/attempts/(\d+)(/jobs\?per_page=100)?", path)
            self.assertIsNotNone(match, path)
            run, attempt, listing = match.groups()
            self.assertIn(int(attempt), self.runs[run], path)
            record = self.runs[run][int(attempt)]
            if listing:
                return dict(total_count=len(record["jobs"]), jobs=record["jobs"])
            return dict(path=".github/workflows/homebrew.yml", head_repository=dict(full_name=REPO),
                        event=record["event"], head_sha=record["revision"], head_branch="main",
                        run_attempt=int(attempt), run_started_at=record["run_started_at"])
        if path == "pulls?state=open&per_page=100":
            self.assertTrue(paginate)
            return [p for p in self.pulls.values() if p["state"] == "open"]
        if path.startswith("pulls?state=closed&head=ziflex:"):
            ref = path.split(":")[1].removesuffix("&per_page=1")
            return [p for p in self.pulls.values()
                    if p["state"] == "closed" and p["head"]["ref"] == ref]
        if path.startswith("pulls/"):
            return self.pulls[int(path.split("/")[1])]
        if path.startswith("issues/"):
            self.assertTrue(paginate and path.endswith("/comments?per_page=100"))
            return self.comments.get(int(path.split("/")[1]), [])
        self.fail(path)

    def mutate(self, path, method, data):
        if method == "PATCH":
            self.assertEqual(data, dict(state="closed"))
            number = int(path.split("/")[1])
            pull = self.pulls[number]
            self.assertTrue(any(p["state"] == "open" and p["html_url"] in c["body"]
                                for p in self.pulls.values() if p != pull
                                for c in self.comments[number] if c["user"]["login"] == BOT))
            pull.update(data)
            return pull
        self.assertEqual(method, "POST")
        if path.startswith("issues/"):
            self.assertTrue(path.endswith("/comments"))
            number = int(path.split("/")[1])
            self.assertEqual(self.pulls[number]["state"], "open")
            comment = dict(user=dict(login=BOT), body=data["body"])
            self.comments.setdefault(number, []).append(comment)
            return comment
        if path == "git/trees":
            entry, = data["tree"]
            self.assertEqual((entry["path"], entry["mode"], entry["type"]), (FORMULA, "100644", "blob"))
            git(self.remote, "read-tree", data["base_tree"])
            blob = git(self.remote, "hash-object", "-w", "--stdin", input=entry["content"].encode())
            git(self.remote, "update-index", "--add", "--cacheinfo", "100644", blob.strip(), FORMULA)
            return dict(sha=git(self.remote, "write-tree").decode().strip())
        if path == "git/commits":
            parent, = data["parents"]
            sha = git(self.remote, "-c", "user.name=" + BOT, "-c", "user.email=b@example.invalid",
                      "commit-tree", data["tree"], "-p", parent, "-m", data["message"]).decode().strip()
            return dict(sha=sha, tree=dict(sha=data["tree"]), parents=[dict(sha=parent)])
        if path == "git/refs":
            self.assertTrue(data["ref"].startswith("refs/heads/" + PREFIX))
            git(self.remote, "update-ref", data["ref"], data["sha"], "0" * 40)
            return data
        if path == "pulls":
            self.assertEqual((data["base"], data["draft"]), ("main", False))
            branch = data["head"]
            self.assertTrue(branch.startswith(PREFIX))
            sha = rev(self.remote, "refs/heads/" + branch)
            number = len(self.pulls) + 1
            git(self.remote, "update-ref", f"refs/pull/{number}/head", sha)
            self.pulls[number] = dict(number=number, html_url=f"{WEB}/pull/{number}",
                    title=data["title"], body=data["body"], state="open", draft=False,
                    merged_at=None, user=dict(login=BOT), base=dict(ref="main", repo=dict(full_name=REPO)),
                    head=dict(ref=branch, sha=sha, repo=dict(full_name=REPO)))
            return self.pulls[number]
        self.fail(path)


class Baseline(Remote):
    def test_withdrawal_blocks_delayed_older_run_and_fresh_retry(self):
        self.advance(FORMULA, release("0.10.0").ruby)
        self.checkout()
        self.advance(FORMULA, None)
        for event in ("release", "workflow_dispatch"):
            with self.subTest(event=event), self.assertRaisesRegex(Failure, "withdrawn"):
                self.propose("0.9.0", event)
            self.checkout()
        self.assertFalse(self.writes)
        self.assertFalse(git(self.remote, "ls-tree", MAIN, FORMULA))
        self.assertEqual(git(self.remote, "branch", "--format=%(refname)"), b"refs/heads/main\n")

    def test_regression_digest_only_change_and_other_edits(self):
        self.advance(FORMULA, release("0.10.0").ruby)
        self.checkout()
        for data in (release("0.8.0").ruby, *(changed_formula("0.10.0", target) for target in TARGETS),
                     release("0.10.0").ruby + b"# edited\n"):
            self.advance(FORMULA, data)
            with self.assertRaises(Failure):
                self.propose("1.0.0")
        self.assertFalse(self.writes)

    def test_bootstrap_preserves_unrelated_advance_and_index(self):
        (self.repo / "local").write_text("keep")
        git(self.repo, "add", "local")
        parent = self.advance("README.md", b"new")
        self.propose()
        pull = self.pulls[1]
        head = pull["head"]["sha"]
        self.assertIn("First install", pull["title"])
        self.assertEqual(rev(self.remote, head + "^"), parent)
        self.assertEqual(git(self.remote, "diff", "--name-only", parent, head), FORMULA.encode() + b"\n")
        self.assertEqual(git(self.remote, "show", f"{head}:{FORMULA}"), release("0.9.0").ruby)
        self.assertTrue(git(self.remote, "ls-tree", head, FORMULA).startswith(b"100644 blob "))
        self.assertEqual(git(self.repo, "diff", "--cached", "--name-only"), b"local\n")
        self.assertIn(pull["html_url"], self.summary.read_text())

    def test_newer_concurrent_release_wins(self):
        self.before["git/commits"] = lambda: self.advance(FORMULA, release("0.10.0").ruby)
        self.propose("0.9.0")
        self.assertNotIn("git/refs", self.writes)
        self.assertFalse(self.pulls)

    def test_wrong_proof_or_changed_tooling(self):
        value = release("0.9.0")
        for change in (dict(revision="a"*40), dict(release_id=23),
                       # Any asset, also SHA256SUMS.
                       *(dict(assets=(*value.assets[:i], (9, 1000, "a"*64), *value.assets[i + 1:]))
                         for i in range(4))):
            with self.subTest(change=change), \
                    self.assertRaisesRegex(Failure, "changed since validation"):
                self.propose(validated=replace(value, **change))
        self.assertFalse(self.writes)

    def test_changed_validation_files_need_a_new_run(self):
        source = rev(self.repo, "HEAD")
        for path in ("scripts/homebrew_pr.py", "scripts/release_archive.py",
                     "scripts/release_linux.py", "scripts/release_draft.py",
                     "scripts/release_transfer.py",
                     ".github/workflows/qualify.yml", ".github/workflows/package.yml", ".github/workflows/release.yml"):
            with self.subTest(path=path):
                git(self.repo, "checkout", "-q", "--detach", source)
                self.advance(path, path.encode())
                with self.assertRaisesRegex(Failure, "tooling changed"):
                    self.propose()
                self.checkout()
                source = rev(self.repo, "HEAD")
        self.assertFalse(self.writes)

    def test_tooling_covers_every_script_the_workflow_uses(self):
        root = Path(__file__).resolve().parents[1]
        for path in pr.TOOLING:
            self.assertTrue((root / path).is_file(), path)
        used = set(re.findall(r"scripts/\w+\.py",
                              (root / ".github/workflows/homebrew.yml").read_text()))
        used.add("scripts/release_candidate.py")
        while True:
            imported = {f"scripts/{name}.py" for path in used
                        for name in re.findall(r"^(?:import|from) (\w+)", (root / path).read_text(), re.M)}
            found = used | {path for path in imported if (root / path).is_file()}
            if found == used:
                break
            used = found
        self.assertLessEqual(used, set(pr.TOOLING))
        self.assertIn("scripts/release_linux.py", used)

    def test_release_without_all_four_assets_opens_nothing(self):
        lookup = self.get
        for case, change in {
            "missing Linux archive": lambda assets: assets[1:],
            "unfinished upload": lambda assets: [dict(assets[0], state="starter"), *assets[1:]],
            "extra asset": lambda assets: [*assets, dict(assets[0], name="other.tar.gz")],
        }.items():
            def changed(path, paginate, change=change):
                found = lookup(path, paginate)
                if path.startswith("releases/tags/"):
                    found["assets"] = change(sorted(found["assets"], key=lambda a: -len(a["name"])))
                return found

            with self.subTest(case=case), patch.object(self, "get", changed), \
                    self.assertRaises(Failure):
                self.propose()
        self.assertFalse(self.writes)
        self.assertFalse(self.pulls)
        self.assertEqual(git(self.remote, "branch", "--format=%(refname)"), b"refs/heads/main\n")

    def test_same_version_with_other_digest(self):
        for target in TARGETS:
            with self.subTest(target=target.triple):
                self.advance(FORMULA, changed_formula("0.9.0", target))
                self.checkout()
                with self.assertRaisesRegex(Failure, "different bytes"):
                    self.propose()
                with self.assertRaisesRegex(Failure, "main formula differs"):
                    self.propose("0.10.0")
        self.assertFalse(self.writes)

    def test_moving_main_has_a_bound(self):
        def race():
            self.advance("README.md", self.main.encode())
            self.before["git/commits"] = race

        self.before["git/commits"] = race
        with self.assertRaisesRegex(Failure, "kept advancing"):
            self.propose()
        self.assertEqual(self.writes.count("git/commits"), 3)
        self.assertNotIn("git/refs", self.writes)

    def test_unrelated_branch_cannot_be_adopted_or_advanced(self):
        branch = "refs/heads/" + PREFIX + "0.9.0"
        git(self.remote, "update-ref", branch, self.main)
        with self.assertRaisesRegex(Failure, "automation commit"):
            self.propose()
        self.assertEqual(rev(self.remote, branch), self.main)
        self.assertFalse(self.writes)

    def test_proposal_requires_bot_author_and_verified_signature(self):
        self.propose()
        head = self.pulls[1]["head"]["sha"]
        commit = self.get(f"commits/{head}", False)
        self.assertEqual(commit["committer"]["login"], "web-flow")
        self.assertEqual(self.check(), "only=true\n")
        writes = self.writes.copy()
        direct = commit | dict(committer=dict(login=BOT))
        with patch.object(pr, "api", return_value=direct):
            self.assertEqual(pr.proposal_commit(head), direct)
        for change in (dict(sha="a" * 40), dict(parents=commit["parents"] * 2),
                       dict(author=None), dict(author=dict(login="maintainer")),
                       dict(committer=None), dict(committer=dict(login="maintainer"))):
            with self.subTest(change=change), patch.object(pr, "api", return_value=commit | change), \
                    self.assertRaisesRegex(Failure, "automation commit"):
                pr.proposal_commit(head)
        for record in (commit, direct):
            for proof in (None, {}, dict(verified=False, reason="unsigned"),
                          dict(verified="true", reason="valid"), dict(verified=True, reason="invalid")):
                with self.subTest(committer=record["committer"], proof=proof), \
                        patch.dict(record["commit"], verification=proof), \
                        patch.object(pr, "api", return_value=record), \
                        self.assertRaisesRegex(Failure, "automation commit"):
                    pr.proposal_commit(head)
        self.assertEqual(self.writes, writes)

    def test_interrupted_branch_with_stale_tooling_requires_maintainer_recovery(self):
        self.deny.add("pulls")
        with self.assertRaisesRegex(Failure, "permissions"):
            self.propose()
        self.deny.clear()
        branch = "refs/heads/" + PREFIX + "0.9.0"
        head = rev(self.remote, branch)
        self.advance("scripts/homebrew_pr.py", b"updated tooling")
        self.checkout()
        writes = self.writes.copy()
        with self.assertRaisesRegex(Failure, "tooling changed"):
            self.propose(event="workflow_dispatch")
        self.assertEqual(self.writes, writes)
        self.assertEqual(rev(self.remote, branch), head)
        self.assertFalse(self.pulls)
        # Only the maintainer moves the unreviewed branch out of the way.
        git(self.remote, "branch", "-m", PREFIX + "0.9.0", "archive/old-proposal")
        self.propose(event="workflow_dispatch")
        self.assertEqual(rev(self.remote, "archive/old-proposal"), head)
        self.assertEqual(rev(self.remote, branch + "^"), self.main)
        self.assertEqual(self.check(), "only=true\n")


class Evidence(Remote):
    """Three native results from this run attempt, or nothing is written."""

    def job(self, jobs, target):
        found, = [job for job in jobs if job["name"] == f"validate ({target.triple})"]
        return found

    def refuse(self, change, reason="native validation"):
        self.refuse_attempt(1, lambda attempts: change(attempts[1]["jobs"]), reason)

    def refuse_attempt(self, attempt, change, reason):
        before = list(self.writes)
        with self.assertRaisesRegex(Failure, reason):
            self.propose(attempt=attempt, change=change)
        self.assertEqual(self.writes, before)
        self.assertFalse(self.pulls)
        self.assertFalse(self.comments)
        self.assertEqual(git(self.remote, "branch", "--format=%(refname)"), b"refs/heads/main\n")

    def test_each_platform_must_have_passed(self):
        def without(target):
            return lambda jobs: jobs.remove(self.job(jobs, target))

        def result(target, value):
            return lambda jobs: self.job(jobs, target).update(conclusion=value)

        def step(target, **values):
            return lambda jobs: self.job(jobs, target)["steps"][-1].update(values)

        for target in TARGETS:
            for case, change in {
                "missing": without(target),
                **{str(value): result(target, value)
                   for value in ("failure", "cancelled", "skipped", "timed_out", None)},
                "failed test": step(target, conclusion="failure"),
                "skipped test": step(target, conclusion="skipped"),
                "no test": lambda jobs: self.job(jobs, target)["steps"].pop(),
                "test of other bytes": step(target, name=f"Test formula {target.triple} {'0' * 64}"),
                "platform unnamed": step(target, name="Test formula " + "0" * 64),
            }.items():
                with self.subTest(target=target.triple, case=case):
                    self.refuse(change)

    def test_one_platform_cannot_stand_in_for_another(self):
        for target in TARGETS:
            for other in TARGETS:
                if other == target:
                    continue

                def duplicate(jobs):
                    jobs[jobs.index(self.job(jobs, target))] = deepcopy(self.job(jobs, other))

                def extra(jobs):
                    jobs.append(deepcopy(self.job(jobs, other)))

                def mislabeled(jobs):
                    self.job(jobs, target)["steps"] = deepcopy(self.job(jobs, other)["steps"])

                def twice(jobs):
                    self.job(jobs, target)["steps"] += deepcopy(self.job(jobs, other)["steps"])

                for change in (duplicate, extra, mislabeled, twice):
                    with self.subTest(target=target.triple, other=other.triple, case=change.__name__):
                        self.refuse(change)
        self.refuse(lambda jobs: self.job(jobs, MACOS).update(name="validate"))

    def test_full_rerun_uses_the_successful_attempt_for_proposal_and_review(self):
        def fail_first(attempts):
            self.job(attempts[1]["jobs"], MACOS)["conclusion"] = "failure"

        self.propose(attempt=2, change=fail_first)
        pull = self.pulls[1]
        message = git(self.remote, "show", "-s", "--format=%B", pull["head"]["sha"]).decode()
        self.assertIn(f"Validated {self.main} in 1/2", message)
        for target in TARGETS:
            job = self.job(self.runs["1"][2]["jobs"], target)
            self.assertIn(f"/actions/runs/1/job/{job['id']})", pull["body"])
        self.assertEqual(self.check(), "only=true\n")

    def test_partial_rerun_keeps_results_of_an_earlier_attempt(self):
        for target in TARGETS:
            def carry_over(attempts):
                # GitHub reports run_attempt=2 even for a job that started in attempt 1.
                original = self.job(attempts[1]["jobs"], target)
                self.job(attempts[2]["jobs"], target)["started_at"] = original["started_at"]

            with self.subTest(target=target.triple):
                self.refuse_attempt(2, carry_over, "earlier attempt")

    def test_truncated_job_list(self):
        get = self.get

        def truncated(path, paginate):
            found = get(path, paginate)
            return found | {"total_count": 101} if "/jobs?" in path else found

        with patch.object(self, "get", truncated):
            self.refuse(lambda jobs: None, "incomplete job list")

    def test_review_repeats_the_check(self):
        self.propose(attempt=2)
        self.assertEqual(self.check(), "only=true\n")
        # Attempt 1 stays valid. Review must use the attempt recorded in the commit.
        first, jobs = self.runs["1"][1]["jobs"], self.runs["1"][2]["jobs"]
        for target in TARGETS:
            original = self.job(first, target)
            for change in (dict(conclusion="failure"), dict(started_at=original["started_at"]),
                           dict(name="validate (other)"), dict(steps=[])):
                with self.subTest(target=target.triple, change=change), \
                        patch.dict(self.job(jobs, target), change), \
                        self.assertRaisesRegex(Failure, "native validation"):
                    self.check()
        # The links in the text belong to the jobs that ran.
        with patch.dict(self.job(jobs, MACOS), id=999), self.assertRaisesRegex(Failure, "edited"):
            self.check()

    def test_run_of_another_workflow_or_repository(self):
        get = self.get
        for change in (dict(path=".github/workflows/ci.yml"), dict(head_sha="b" * 40),
                       dict(head_repository=dict(full_name="other/sweep")), dict(event="push")):
            def other(path, paginate):
                found = get(path, paginate)
                return found | change if path.endswith("/attempts/1") else found

            with self.subTest(change=change), patch.object(self, "get", other):
                self.refuse(lambda jobs: None, "unexpected validation run")


class Lifecycle(Remote):
    def test_upgrade_and_duplicates_then_merged(self):
        source = self.advance(FORMULA, release("0.9.0").ruby)
        self.checkout()
        self.propose("0.10.0", "workflow_dispatch")
        value = release("0.10.0")
        pull = self.pulls[1]
        self.assertIn("0.9.0 → 0.10.0", pull["title"])
        for text in (value.revision, *value.digests, *value.digests.values(),
                     "/releases/tag/v0.10.0", source, "brew test",
                     *(f"/actions/runs/1/job/{100 + index}" for index in (1, 2, 3))):
            self.assertIn(text, pull["body"])
        self.assertEqual(self.check(), "only=true\n")
        self.propose("0.10.0")
        self.propose("0.9.0")
        self.advance(FORMULA, value.ruby)
        pull.update(state="closed", merged_at="2026-01-02")
        self.propose("0.10.0")
        self.assertEqual(self.writes, ["git/trees", "git/commits", "git/refs", "pulls"])

    def test_close_is_a_hold_until_explicit_reopen(self):
        self.propose()
        pull = self.pulls[1]
        original = list(self.writes)
        pull["state"] = "closed"
        branch = "refs/heads/" + pull["head"]["ref"]
        git(self.remote, "update-ref", "-d", branch, pull["head"]["sha"])
        self.propose(event="workflow_dispatch")
        self.assertIn("Closed without merge", self.summary.read_text())
        self.assertEqual(pull["state"], "closed")
        self.assertFalse(git(self.remote, "for-each-ref", branch))
        git(self.remote, "update-ref", branch, pull["head"]["sha"])
        pull["state"] = "open"
        self.propose()
        self.assertEqual(self.writes, original)

    def test_lost_branch_pr_comment_and_close_responses_are_confirmed(self):
        self.lost = {"git/refs", "pulls", "issues/1/comments", "pulls/1"}
        self.propose()
        original = self.pulls[1]["body"]
        self.propose("0.10.0")
        self.assertFalse(self.lost)
        self.assertEqual(self.writes.count("git/refs"), 2)
        self.assertEqual(self.writes.count("pulls"), 2)
        self.assertEqual(self.writes.count("pulls/1"), 1)
        self.assertEqual(self.pulls[1]["state"], "closed")
        self.assertEqual(self.pulls[1]["body"], original)
        self.assertIn(self.pulls[2]["html_url"], self.comments[1][0]["body"])
        self.assertEqual(self.pulls[2]["state"], "open")
        self.propose()
        self.assertEqual(len(self.pulls), 2)

    def test_newer_open_proposal_blocks_a_late_older_run(self):
        self.propose("0.10.0")
        self.propose("0.9.0")
        self.assertEqual(list(self.pulls), [1])
        self.assertEqual(self.pulls[1]["head"]["ref"], PREFIX + "0.10.0")
        self.assertEqual(self.writes.count("git/commits"), 1)

    def test_overlapping_runs_reconcile_after_pr_creation(self):
        # Newer run completes between the older run's last read and its POST.
        self.before["pulls"] = lambda: self.propose("0.10.0")
        self.propose("0.9.0")
        self.assertEqual(self.pulls[1]["state"], "open")
        self.assertEqual(self.pulls[2]["state"], "closed")
        self.assertIn(self.pulls[1]["html_url"], self.comments[2][0]["body"])

    def test_denied_ref_never_falls_back_to_main(self):
        self.deny.add("git/refs")
        with self.assertRaisesRegex(Failure, "permissions"):
            self.propose()
        self.assertEqual(self.writes.count("git/refs"), 1)
        self.assertFalse(self.pulls)

    def test_partial_branch_and_denied_pr_preserve_old_review(self):
        self.propose()
        self.deny.add("pulls")
        with self.assertRaisesRegex(Failure, "permissions"):
            self.propose("0.10.0")
        head = rev(self.remote, "refs/heads/" + PREFIX + "0.10.0")
        self.assertEqual(self.pulls[1]["state"], "open")
        self.assertEqual(self.writes.count("pulls"), 2)
        self.deny.clear()
        self.propose("0.10.0", "workflow_dispatch")
        self.assertEqual(self.pulls[2]["head"]["sha"], head)
        self.assertEqual(self.pulls[1]["state"], "closed")
        self.assertEqual(self.writes.count("git/commits"), 2)

    def test_reject_modified_body_owner_and_target_without_overwriting(self):
        self.propose()
        pull = self.pulls[1]
        for change in (dict(body="maintainer note"), dict(title="Hold"), dict(draft=True),
                       dict(user=dict(login="maintainer")), dict(base=dict(ref="other", repo=dict(full_name=REPO)))):
            with self.subTest(change=change), patch.dict(pull, **change), self.assertRaises(Failure):
                self.propose()
        pull["body"] = "maintainer note"
        with self.assertRaisesRegex(Failure, "edited"):
            self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["state"], "open")
        self.assertEqual(self.pulls[1]["body"], "maintainer note")
        self.assertEqual(self.pulls[2]["state"], "open")
        # An edited older PR must not prevent supersession of untouched ones.
        with self.assertRaisesRegex(Failure, "PR #1"):
            self.propose("1.0.0")
        self.assertEqual(self.pulls[2]["state"], "closed")
        self.assertIn(self.pulls[3]["html_url"], self.comments[2][0]["body"])
        self.assertNotIn("pulls/1", self.writes)

    def test_human_change_during_supersession(self):
        self.propose()
        self.before["pulls/1"] = lambda: self.pulls[1].update(body="wait")
        with self.assertRaisesRegex(Failure, "changed during supersession"):
            self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["body"], "wait")
        self.assertEqual(self.pulls[1]["state"], "open")
        self.assertNotIn("pulls/1", self.writes)

    def test_edit_while_linking_stops_closure(self):
        self.propose()
        self.before["issues/1/comments"] = lambda: self.pulls[1].update(body="wait")
        with self.assertRaisesRegex(Failure, "changed during supersession"):
            self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["body"], "wait")
        self.assertEqual(self.pulls[1]["state"], "open")
        self.assertNotIn("pulls/1", self.writes)

    def test_edit_at_close_is_preserved_and_reported(self):
        self.propose()
        mutate = self.mutate

        def edit(path, method, data):
            if method == "PATCH":
                self.pulls[1]["body"] = "maintainer note"
            return mutate(path, method, data)

        with patch.object(self, "mutate", side_effect=edit), \
                self.assertRaisesRegex(Failure, "changed during supersession"):
            self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["body"], "maintainer note")
        self.assertEqual(self.pulls[2]["state"], "open")

    def test_denied_link_and_close_retry_without_duplicate_comment(self):
        self.propose()
        self.deny.add("issues/1/comments")
        with self.assertRaisesRegex(Failure, "confirm successor link"):
            self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["state"], "open")
        self.assertNotIn("pulls/1", self.writes)
        self.deny = {"pulls/1"}
        with self.assertRaisesRegex(Failure, "confirm supersession"):
            self.propose("0.10.0")
        self.deny.clear()
        self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["state"], "closed")
        self.assertEqual(len(self.comments[1]), 1)

    def test_unverified_successor_cannot_close_an_older_pr(self):
        self.propose()
        self.deny.add("pulls/1")
        with self.assertRaisesRegex(Failure, "confirm supersession"):
            self.propose("0.10.0")
        self.deny.clear()
        self.runs["2"][1]["jobs"] = validation("0" * 64, 2)
        with self.assertRaisesRegex(Failure, "native validation"):
            self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["state"], "open")

    def test_fork_with_the_same_branch_is_never_modified(self):
        self.propose()
        self.pulls[1]["head"]["repo"]["full_name"] = "other/sweep"
        self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["state"], "open")
        self.assertNotIn("pulls/1", self.writes)


class Review(Remote):
    def edit(self, files):
        head = self.pulls[1]["head"]
        git(self.repo, "checkout", "-q", "--detach", head["sha"])
        for path, data in files.items():
            (self.repo / path).write_bytes(data)
            git(self.repo, "add", path)
        git(self.repo, "-c", "user.name=Maintainer", "-c", "user.email=m@example.invalid",
            "commit", "-qm", "Human change")
        self.push_edit()

    def push_edit(self):
        head = self.pulls[1]["head"]
        head["sha"] = rev(self.repo, "HEAD")
        git(self.repo, "push", "-q", "origin", "HEAD:refs/heads/" + head["ref"],
            "HEAD:refs/pull/1/head")

    def test_proposal_against_now_withdrawn_formula(self):
        self.advance(FORMULA, release("0.8.0").ruby)
        self.checkout()
        self.propose()
        self.advance(FORMULA, None)
        with self.assertRaisesRegex(Failure, "withdrawn"):
            self.check()

    def test_old_bootstrap_cannot_revive_a_later_withdrawal(self):
        self.propose()
        self.advance(FORMULA, release("0.8.0").ruby)
        self.advance(FORMULA, None)
        with self.assertRaisesRegex(Failure, "withdrawn"):
            self.check()

    def test_pr_rejects_wrong_checksum_and_preserves_human_commit(self):
        self.propose()
        for target in TARGETS:
            with self.subTest(target=target.triple):
                self.edit({FORMULA: changed_formula("0.9.0", target)})
                with self.assertRaisesRegex(Failure, "wrong proposed"):
                    self.check()
        with self.assertRaisesRegex(Failure, "automation commit"):
            self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["state"], "open")

    def test_tampering_with_a_platform_this_host_does_not_run(self):
        self.propose()
        ruby = release("0.9.0").ruby
        url = brew.url("0.9.0", "").encode()
        for old, new in ((b"aarch64-unknown-linux-gnu", b"x86_64-unknown-linux-gnu"),
                         (b"x86_64-unknown-linux-gnu", b"aarch64-unknown-linux-gnu"),
                         (b"aarch64-apple-darwin.zip", b"x86_64-apple-darwin.zip"),
                         (url, b"https://example.invalid/"),
                         (b"    on_intel do\n", b"    on_intel do\n      system \"id\"\n"),
                         (b"    on_arm do\n", b"    on_arm do\n      system \"id\"\n"),
                         (b"  on_macos do\n", b"  on_macos do\n    system \"id\"\n"),
                         (b"      depends_on arch: :x86_64\n", b""),
                         (b"    depends_on arch: :arm64\n    url", b"    url"),
                         (b"on_intel do", b"on_system do"),
                         (b'    end\n  end\n', b'    end\n    url "x"\n    sha256 "'
                          + b"a" * 64 + b'"\n  end\n'),
                         (b"  test do\n", b"  test do\n    return\n")):
            changed = ruby.replace(old, new, 1)
            self.assertNotEqual(changed, ruby)
            with self.subTest(old=old, new=new):
                self.edit({FORMULA: changed})
                with self.assertRaisesRegex(Failure, "modified formula|unrecognized formula"):
                    self.check()

    def test_no_native_evidence_or_changed_assets(self):
        self.propose()
        with patch.dict(self.runs["1"][1], jobs=validation("0" * 64, 1)), \
                self.assertRaisesRegex(Failure, "native validation"):
            self.check()
        value = self.releases["v0.9.0"]
        self.releases["v0.9.0"] = replace(value, release_id=value.release_id + 1)
        with self.assertRaisesRegex(Failure, "native validation"):
            self.check()

    def test_updated_branch_keeps_evidence_but_blocks_automatic_closure(self):
        self.propose()
        self.advance("unrelated", b"keep")
        self.assertEqual(self.check(), "only=true\n")
        git(self.repo, "checkout", "-q", "--detach", self.pulls[1]["head"]["sha"])
        git(self.repo, "-c", "user.name=Maintainer", "-c", "user.email=m@example.invalid",
            "merge", "--no-edit", self.main)
        self.push_edit()
        self.assertEqual(self.check(), "only=true\n")
        with self.assertRaisesRegex(Failure, "automation commit"):
            self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["state"], "open")

    def test_executable_or_symlink_never_passes(self):
        self.propose()
        git(self.repo, "checkout", "-q", "--detach", self.pulls[1]["head"]["sha"])
        path = self.repo / FORMULA
        for kind in ("executable", "symlink"):
            if kind == "executable":
                path.chmod(0o755)
            else:
                path.unlink()
                path.symlink_to("../Cargo.toml")
            git(self.repo, "-c", "user.name=Maintainer", "-c", "user.email=m@example.invalid",
                "commit", "-qam", kind)
            self.push_edit()
            with self.assertRaisesRegex(Failure, "mode"):
                self.check()
            git(self.repo, "checkout", "-q", "--detach", self.pulls[1]["head"]["sha"])

    def pull(self, number, files, *, start=None):
        """A maintainer's pull request from `start` (default: current main)."""
        git(self.repo, "checkout", "-q", "--detach", start or pr.fetch(self.repo, MAIN))
        for path, data in files.items():
            target = self.repo / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
            git(self.repo, "add", path)
        git(self.repo, "-c", "user.name=Maintainer", "-c", "user.email=m@example.invalid",
            "commit", "-qm", "Implementation")
        # The lab's own remote: a later variant replaces the earlier head.
        git(self.repo, "push", "-q", "origin", f"+HEAD:refs/pull/{number}/head")

    def test_implementation_and_mixed_diffs_require_full_ci(self):
        self.propose()
        self.assertEqual(self.check(), "only=true\n")
        self.edit({"extra\nfile": b"change"})
        # A formula beside another change skips formula review, so it fails
        # whoever opened the pull request.
        for author in (self.pulls[1]["user"]["login"], "maintainer"):
            self.pulls[1]["user"]["login"] = author
            with self.assertRaisesRegex(Failure, "other changes"):
                self.check()
            self.assertEqual(self.output.read_text(), "")
        # An ordinary implementation PR from the same base.
        self.pull(2, {"checker.py": b"updated"})
        self.assertEqual(self.check(2), "")

    def test_tap_files_change_only_in_a_formula_proposal(self):
        other = release("0.9.0").ruby
        tap = ("Formula/other.rb", "HomebrewFormula/sweep.rb", "Casks/sweep.rb",
               "cmd/brew-sweep.rb", "Aliases/sw", "audit_exceptions/list.json",
               "style_exceptions/list.json", "formula_renames.json", "cask_renames.json",
               "tap_migrations.json", "pypi_formula_mappings.json",
               "synced_versions_formulae.json",
               "disabled_new_usr_local_relocation_formulae.json", "sweep.rb")
        self.assertEqual({path.split("/")[0] for path in tap} - {"sweep.rb"},
                         set(pr.TAP) - {":(glob)*.rb"})
        for number, path in enumerate(tap, start=2):
            for files in ({path: other}, {path: other, "checker.py": b"updated"}):
                with self.subTest(path=path, files=len(files)):
                    self.pull(number, files)
                    with self.assertRaisesRegex(Failure, "tap files"):
                        self.check(number)
                    self.assertEqual(self.output.read_text(), "")
        # The same names elsewhere are not tap files.
        self.pull(99, {"docs/Formula/sweep.rb": other, "scripts/cmd/brew-sweep.rb": other,
                       "tests/sweep.rb": other, "Formulas.md": b"notes"})
        self.assertEqual(self.check(99), "")

    def test_a_branch_that_carries_the_formula_of_main_passes(self):
        self.checkout()
        before = rev(self.repo, "HEAD")
        current = release("0.8.0").ruby
        self.advance(FORMULA, current)
        # Not merged from main: the same bytes, committed beside other work.
        self.pull(2, {FORMULA: current, "checker.py": b"updated"}, start=before)
        self.assertEqual(self.check(2), "")
        # One changed byte is a change to the tap, as is removing the formula.
        self.pull(3, {FORMULA: current + b"\n", "checker.py": b"updated"}, start=before)
        with self.assertRaisesRegex(Failure, "tap files"):
            self.check(3)
        self.pull(4, {"checker.py": b"updated"})
        git(self.repo, "rm", "-q", FORMULA)
        git(self.repo, "-c", "user.name=Maintainer", "-c", "user.email=m@example.invalid",
            "commit", "-qm", "Remove")
        git(self.repo, "push", "-q", "origin", "HEAD:refs/pull/4/head")
        with self.assertRaisesRegex(Failure, "tap files"):
            self.check(4)


if __name__ == "__main__":
    unittest.main()
