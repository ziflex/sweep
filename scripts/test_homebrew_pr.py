#!/usr/bin/env python3
"""Exercise the proposal and PR check against a bare Git remote and offline REST fixtures."""

import base64
from contextlib import chdir, redirect_stdout
from copy import deepcopy
from dataclasses import replace
from datetime import datetime, timedelta
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import draft_smoke
import homebrew_evidence as evidence
import homebrew_pr as pr
import release_archive as archive
import release_draft
import release_homebrew as brew
import release_transfer
from test_release_draft import Release as DraftFixtures
from test_release_homebrew import NativeRunner, attestation
from homebrew_pr import BOT, FORMULA, MAIN, PREFIX, REPO, WEB, git, rev
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, TARGETS, Failure, sha256


def release(version):
    identity = sha256(version.encode())
    digests = {name: sha256(name.encode()) for name in archive.archive_names(version)}
    sums = archive.sums_text(digests).encode()
    return brew.Release(version, identity[:40], int(identity[:6], 16), (
        *((index, 1000 + index, value) for index, value in enumerate(digests.values(), 1)),
        (4, len(sums), sha256(sums))))


def legacy_release():
    return brew.Release("0.1.0", "5b6734ba0d967a6d96caab5527f31cbcc81c49a4", 500309328, (
        (955980732, 1909247, "a9837935e8b4bf55497f7a59ca3cfc48003c3832d368247a69020def0e99f38c"),
        (955980743, 2021365, "685051f7c0bab62887d24a7770ab305e3f0037aa18fc3980ef63914488f5fd57"),
        (955980733, 2109810, "af6c1643ab8f64f1d6d8ebac151a7b0997914ed04476fd9935a4018d306caacf"),
        (955980731, 324, "6bb46cb7042d9a0eb6c5d3f4668f01d13fc4cca315251f35a5dc7fadcc22d2b2")))


def changed_formula(version, target):
    """The formula with another checksum on one platform only."""
    digests = release(version).digests
    return brew.formula(version, digests | {archive.archive_name(version, target): "a" * 64})


def timestamp(attempt, seconds=0):
    start = datetime(2026, 1, 1) + timedelta(hours=attempt)
    return (start + timedelta(seconds=seconds)).strftime("%Y-%m-%dT%H:%M:%SZ")


def validation(proof, number, revision, attempt=1, *, build=None):
    """The jobs of one complete run attempt, as GitHub lists them."""
    def job(index, name, *steps, conclusion="success"):
        return dict(id=100 * number + 10 * (attempt - 1) + index, name=name,
                    run_id=number, run_attempt=attempt, head_sha=revision,
                    status="completed" if conclusion else "in_progress", conclusion=conclusion,
                    started_at=timestamp(attempt, 60), completed_at=timestamp(attempt, 120),
                    steps=[dict(name=step, status="completed", conclusion="success",
                                started_at=timestamp(attempt, 70), completed_at=timestamp(attempt, 110))
                           for step in steps])

    if build:
        draft = job(4, "draft", "Attest the three archives and SHA256SUMS",
                    "Verify the three packages again and create one draft of the attested bytes",
                    "Confirm draft " + build.receipt)
        draft.update(started_at=timestamp(attempt, 130), completed_at=timestamp(attempt, 180))
        for index, step in enumerate(draft["steps"]):
            step.update(started_at=timestamp(attempt, 140 + index * 10),
                        completed_at=timestamp(attempt, 150 + index * 10))

        def prerequisite(index, name, start, end):
            return dict(job(index, name), started_at=timestamp(attempt, start),
                        completed_at=timestamp(attempt, end))

        return [prerequisite(0, "tag", 1, 10),
                *(job(index, "qualify / Release packages / " + t.triple, "Set up job",
                      evidence.package_step(build, t)) for index, t in enumerate(TARGETS, 1)),
                prerequisite(5, f"qualify / Package transfer for refs/tags/v{build.version}", 10, 15),
                prerequisite(6, "qualify / AddressSanitizer (macOS, platform + scanner)", 15, 55),
                prerequisite(7, "qualify / Release draft rehearsal (simulated GitHub)", 121, 129),
                draft]
    return [job(0, "resolve", "Identify the published release and its formula"),
            *(job(index, f"validate ({target.triple})", "Set up job",
                  f"Test formula {target.triple} {proof}") for index, target in enumerate(TARGETS, 1)),
            # The proposal job lists itself while it runs.
            job(4, "propose", conclusion=None)]


def workflow_run(run, count, event, version, revision, proof):
    return {n: dict(id=int(run), run_attempt=n, workflow_id=463082841,
                    path=".github/workflows/homebrew.yml", repository=dict(full_name=REPO),
                    head_repository=dict(full_name=REPO), event=event, head_sha=revision,
                    head_branch="v" + version if event == "release" else "main",
                    run_started_at=timestamp(n), jobs=validation(proof, int(run), revision, n))
            for n in range(1, count + 1)}


def release_run(run, count, value):
    return {n: dict(id=int(run), run_attempt=n, workflow_id=459794513,
                    path=".github/workflows/release.yml", repository=dict(full_name=REPO),
                    head_repository=dict(full_name=REPO), event="push", head_sha=value.revision,
                    head_branch="v" + value.version, status="completed", conclusion="success",
                    run_started_at=timestamp(n), jobs=validation(None, int(run), value.revision, n, build=value))
            for n in range(1, count + 1)}


def public_run(run, event, version, revision, proof, attempt):
    info = workflow_run(run, attempt, event, version, revision, proof)[attempt]
    info.update(status="in_progress", conclusion=None)
    job = info["jobs"][-1]
    step = info["jobs"][0]["steps"][0]
    step["name"] = "Verify public assets " + proof
    job.update(steps=[step], completed_at=None)
    info["jobs"] = [job]
    return info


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
        self.releases = {}
        for version in ("0.8.0", "0.9.0", "0.10.0", "1.0.0"):
            manifest = f'[package]\nname = "sweep-disk"\nversion = "{version}"\n'
            commit = self.advance("Cargo.toml", manifest.encode())
            self.releases["v" + version] = replace(release(version), revision=commit)
        self.advance("Cargo.toml", b'[package]\nname = "sweep-disk"\nversion = "0.2.0-rc.1"\n')
        git(self.lab, "clone", "-q", self.remote.as_uri(), str(self.repo))
        self.pulls = {}
        self.comments = {}
        self.runs = {}
        self.lookups = []
        self.attested = {}
        self.public_runs = {}
        self.public_lookups = []
        self.downloads = []
        self.real_public_checks = brew.public_checks
        self.enterContext(patch.object(brew, "public_checks", self.public_checks))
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

    def public_checks(self, value):
        self.downloads.append(value)
        return self.attested[value.version]

    def propose(self, version="0.9.0", event="release", *, validated=None, attempt=1, change=None,
                run=None, public=None, public_attempt=1, change_public=None):
        value = self.releases["v" + version]
        source = rev(self.repo, "HEAD")
        proof = (validated or value).proof(source)
        revision = value.revision if event == "release" else source
        if run is None and (version not in self.attested or change):
            run = str(len(self.runs) + 1)
            self.runs[run] = release_run(run, attempt, value)
        if run:
            self.attested[version] = [(int(run), attempt)]
        if change:
            change(self.runs[run])
        public = public or str(9000 + len(self.public_runs))
        info = public_run(public, event, version, revision, proof, public_attempt)
        self.public_runs.setdefault(public, {})[public_attempt] = info
        if change_public:
            change_public(info)
        with chdir(self.repo), patch.dict(os.environ, GITHUB_EVENT_NAME=event, GITHUB_REF=MAIN,
                GITHUB_RUN_ID=public, GITHUB_RUN_ATTEMPT=str(public_attempt),
                RELEASE_ID=str(value.release_id), GITHUB_SHA=revision,
                RELEASE_TAG="v" + version, VALIDATED_PROOF=proof,
                ATTESTED=json.dumps(brew.public_checks(value))), \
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
            raise subprocess.CalledProcessError(1, "gh api", stderr=b"HTTP 403: Resource not accessible")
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
            if run in self.public_runs:
                self.public_lookups.append(path)
                records = self.public_runs[run]
            else:
                self.lookups.append(path)
                records = self.runs[run]
            if int(attempt) not in records:
                raise subprocess.CalledProcessError(1, "history unavailable")
            record = records[int(attempt)]
            if listing:
                return dict(total_count=len(record["jobs"]), jobs=record["jobs"])
            return {key: value for key, value in record.items() if key != "jobs"}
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


class Pipeline(Remote):
    def test_install_transfer_draft_verify_recover_and_independently_review(self):
        """Use actual archive gates, install commands and Git with no hosted jobs or writes."""
        tag, version = "v0.9.0", "0.9.0"
        revision = self.releases[tag].revision
        transfer = self.lab / "transfer"
        artifacts = self.lab / "artifacts"
        transfer.mkdir()
        inputs, checks, served, envelopes = {}, {}, {}, {}

        def cms(path, credential, *args):
            if "-encrypt" in args:
                key = sha256(path.read_bytes()).encode()
                envelopes[key] = path.read_bytes()
                return key
            return envelopes[path.read_bytes()]

        with patch.object(release_transfer, "cms", cms), patch.object(
                release_transfer, "checkout_identity", return_value=(version, revision)):
            for target in TARGETS:
                directory = self.lab / target.triple
                runner = NativeRunner(self, directory, target, version, revision)
                checks[target], qualified = runner.run()
                inputs[target.triple] = qualified
                served[runner.path.name], = runner.served
                dest = transfer / (release_draft.ARTIFACT + target.triple)
                args = ["transfer", "--stage", target.triple, str(directory), str(dest)]
                with patch.dict(os.environ, PACKAGE_QUALIFIED=qualified), patch.object(sys, "argv", args):
                    self.assertEqual(release_transfer.main(), 0)
                self.assertEqual(set(os.listdir(dest)), {archive.RECORD, "archive.cms"})
            release_transfer.unseal(transfer, artifacts, version, "fixture")
        # The native checks above run on synthetic payloads. Nothing executes
        # these binaries. Only the draft simulation can see the local paths.
        with patch.object(release_draft, "checkout_identity", return_value=(version, revision)), \
                patch.object(release_draft, "CONFIRM_DELAYS", (0,)), \
                patch.object(release_draft, "checksum_tool", DraftFixtures.checksum_tool):
            draft_smoke.rehearse(artifacts, self.lab / "rehearsal", inputs)
            attested = release_draft.assemble(artifacts, self.lab / "attested", REPO, version, revision, inputs)
            assembly = release_draft.assemble(artifacts, self.lab / "upload", REPO, version, revision, inputs)
            release_draft.check_attested(attested.directory, assembly)
            github = draft_smoke.Simulation(tag, revision)
            release_draft.draft(release_draft.GitHub(REPO, github), assembly)
        self.assertEqual(len(github.writes), 1)
        published = github.publish()
        with patch.object(brew, "api", draft_smoke.homebrew_api(published, revision, version)):
            value = self.releases[tag] = brew.published(tag, event=False)
        for target in TARGETS:
            name = archive.archive_name(version, target)
            self.assertEqual((assembly.directory / name).read_bytes(), served[name])
            self.assertEqual(checks[target], evidence.package_step(value, target))

        self.runs["1"] = release_run("1", 1, value)
        self.attested[version] = [(1, 1)]
        for index, target in enumerate(TARGETS, 1):
            self.runs["1"][1]["jobs"][index]["steps"][-1]["name"] = checks[target]
        fetched, verified = [], []
        run = subprocess.run

        def offline(args, **options):
            if args[0] == "git":
                return run(args, **options)
            if args[0] == "curl":
                dest = Path(args[-2])
                self.assertEqual(args[-1], brew.url(version, dest.name))
                fetched.append(dest.name)
                dest.write_bytes((assembly.directory / dest.name).read_bytes())
                return subprocess.CompletedProcess(args, 0)
            self.assertEqual(args[:3], ["gh", "attestation", "verify"])
            verified.append(args[3].name)
            return subprocess.CompletedProcess(args, 0, json.dumps([attestation(value, 1, 1)]))

        with patch.object(brew, "public_checks", self.real_public_checks), patch("subprocess.run", offline):
            self.deny.add("pulls")
            with self.assertRaisesRegex(Failure, "permissions"):
                self.propose()
            head = rev(self.remote, "refs/heads/" + PREFIX + version)
            self.deny.clear()
            failed = self.public_runs["9000"][1]
            failed.update(status="completed", conclusion="failure")
            failed["jobs"][0].update(status="completed", conclusion="failure", completed_at=timestamp(1, 135))
            for attempt in (2, 3):
                self.propose(public="9000", public_attempt=attempt)
            writes = self.writes.copy()
            self.assertEqual(self.check(), "only=true\n")
        self.assertEqual(fetched, archive.asset_names(version) * 4)
        self.assertEqual(verified, fetched)
        self.assertEqual(len(self.pulls), 1)
        self.assertEqual(self.pulls[1]["head"]["sha"], head)
        self.assertEqual(self.writes, writes)
        self.assertEqual(writes, ["git/trees", "git/commits", "git/refs", "pulls", "pulls"])
        self.assertTrue(pr.only_formula(self.remote, self.main, head))
        self.assertEqual(git(self.remote, "show", f"{head}:{FORMULA}"), value.ruby)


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
        used = {script for name in ("homebrew", "release", "qualify", "package")
                for script in re.findall(r"scripts/\w+\.py",
                                         (root / f".github/workflows/{name}.yml").read_text())}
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
    """The pinned attempt must account for three successful native executions."""

    def job(self, jobs, target):
        found, = [job for job in jobs if job["name"] in
                  (f"validate ({target.triple})", "qualify / Release packages / " + target.triple)]
        return found

    def carry(self, attempts, number, *targets, simulation=False):
        # GitHub assigns a new ID and attempt, but keeps job and step times.
        def carry_job(old, copy):
            copy.update(deepcopy(old), id=copy["id"], run_attempt=number)

        old, current = attempts[number - 1]["jobs"], attempts[number]["jobs"]
        for target in targets:
            carry_job(self.job(old, target), self.job(current, target))
        if attempts[number]["path"] == brew.RELEASE_WORKFLOW:
            for index in (0, 4, 5, 6) if simulation else (0, 4, 5):
                carry_job(old[index], current[index])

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
        self.assertIn(f"BREW.4 main {self.main} proof ", message)
        self.assertIn("Release 1/2 Homebrew 9000/1", message)
        for target in TARGETS:
            job = self.job(self.runs["1"][2]["jobs"], target)
            self.assertIn(f"/actions/runs/1/job/{job['id']})", pull["body"])
        self.assertEqual(self.check(), "only=true\n")
        self.assertFalse(any("/attempts/1" in path for path in self.lookups))

    def test_draft_only_retry_requires_every_original_prerequisite(self):
        def carry_all(records):
            self.carry(records, 2, *TARGETS, simulation=True)
            records[1].update(conclusion="failure")
            records[1]["jobs"][-1].update(conclusion="failure")

        def corrupt(jobs, name, change):
            job, = [job for job in jobs if job["name"] == name]
            if change == "missing":
                jobs.remove(job)
            elif change == "time":
                job.update(started_at=timestamp(1))
            else:
                job.update(conclusion=change)

        cases = [(name, change) for name in evidence.prerequisites("0.9.0")
                 for change in ("missing", "failure", "time")]
        for name, change in cases:
            def broken(records):
                carry_all(records)
                corrupt(records[1]["jobs"], name, change)

            with self.subTest(phase="propose", job=name, change=change):
                self.refuse_attempt(2, broken, "native validation")

        self.propose(attempt=2, change=carry_all)
        self.assertEqual(self.pulls[1]["body"].count("reused from attempt 1"), 3)
        self.assertEqual(self.check(), "only=true\n")
        writes = self.writes.copy()
        original = list(self.runs.values())[-1][1]
        for name, change in cases:
            jobs = deepcopy(original["jobs"])
            corrupt(jobs, name, change)
            with self.subTest(phase="review", job=name, change=change), \
                    patch.dict(original, jobs=jobs), self.assertRaisesRegex(Failure, "native validation"):
                self.check()
        self.assertEqual(self.writes, writes)

    def test_fresh_packages_cannot_hide_missing_carried_gates_or_impossible_order(self):
        def missing(records):
            self.carry(records, 2)
            del records[1]

        self.refuse_attempt(2, missing, "native validation")
        for change in (lambda jobs: jobs[0].update(started_at=timestamp(0), completed_at=timestamp(0, 10)),
                       lambda jobs: jobs[4].update(started_at=timestamp(1, 120), completed_at=timestamp(1, 121)),
                       lambda jobs: jobs[5].update(completed_at=timestamp(1, 75)),
                       lambda jobs: jobs[6].update(completed_at=timestamp(1, 140))):
            self.refuse(change)

    def check_retried_packages(self, attempt, retry, cases):
        """Exercise the same adverse histories before any write and during trusted PR review."""
        for scenario, mutate in cases.items():
            def broken(records):
                retry(records)
                mutate(records)

            with self.subTest(phase="propose", scenario=scenario):
                self.refuse_attempt(attempt, broken, "native validation")

        self.propose(attempt=attempt, change=retry)
        self.assertEqual(self.pulls[1]["body"].count(f"reused from attempt {attempt - 1}"), 3)
        self.assertEqual(self.check(), "only=true\n")
        run = str(self.attested["0.9.0"][0][0])
        before = self.writes.copy()
        for scenario, mutate in cases.items():
            history = deepcopy(self.runs[run])
            mutate(history)
            with self.subTest(phase="review", scenario=scenario), patch.dict(self.runs, {run: history}), \
                    self.assertRaisesRegex(Failure, "native validation"):
                self.check()
        self.assertEqual(self.writes, before)

    def test_carried_package_after_failed_asan_and_successful_retry(self):
        def retry(records):
            fresh = deepcopy(records[2]["jobs"][5])
            self.carry(records, 2, *TARGETS)
            records[2]["jobs"][5] = fresh
            records[1]["jobs"][5].update(conclusion="failure")
            for job in records[1]["jobs"][-2:]:
                job.update(conclusion="skipped", steps=[])
            records[1].update(conclusion="failure")

        self.check_retried_packages(2, retry, {
            "before transfer": lambda r: r[1]["jobs"][5].update(started_at=timestamp(1, 3)),
            "before run": lambda r: r[1]["jobs"][5].update(started_at=timestamp(0)),
            "after package": lambda r: r[1]["jobs"][5].update(completed_at=timestamp(1, 61)),
            "earlier attempt running": lambda r: r[1].update(status="in_progress", conclusion=None),
            "earlier attempt queued": lambda r: r[1].update(status="queued", conclusion=None),
            "missing conclusion": lambda r: r[1].update(conclusion=None),
        })

    def test_fresh_final_asan_cannot_hide_a_copied_success_at_package_execution(self):
        def retry(records):
            # The package execution in 2 used the sanitizer from 1. A new
            # sanitizer in 3 feeds simulation alongside all three packages.
            self.carry(records, 2)
            fresh = deepcopy(records[3]["jobs"][5])
            self.carry(records, 3, *TARGETS)
            records[3]["jobs"][5] = fresh
            for n in (1, 2):
                records[n].update(conclusion="failure")
                for job in records[n]["jobs"][-2:]:
                    job.update(conclusion="skipped", steps=[])
            self.job(records[1]["jobs"], MACOS).update(conclusion="failure")
            records[2]["jobs"][-2].update(conclusion="failure")

        self.check_retried_packages(3, retry, {
            "missing original": lambda r: r[1]["jobs"].pop(5),
            "failed original": lambda r: r[1]["jobs"][5].update(conclusion="failure"),
            "changed interval": lambda r: r[1]["jobs"][5].update(started_at=timestamp(1, 16)),
            "copied failure": lambda r: r[2]["jobs"][5].update(conclusion="failure"),
            "overlap": lambda r: r[2]["jobs"][5].update(completed_at=timestamp(2, 1)),
        })

    def test_four_unassigned_mac_jobs_never_count_as_installs(self):
        # Model the early runner cancellations as consecutive attempts.
        # Only the fifth actually executes the Mac install.
        def cancellations(records):
            for n in range(1, 5):
                records[n].update(conclusion="failure")
                jobs = records[n]["jobs"]
                self.job(jobs, MACOS).update(conclusion="cancelled", steps=[],
                                             completed_at=timestamp(n, 960))
                for job in jobs[-2:]:
                    job.update(conclusion="skipped", steps=[])
                self.carry(records, n + 1, LINUX_ARM64, LINUX_X86_64)

        def copy_cancellation(records):
            cancellations(records)
            self.carry(records, 5, MACOS)

        self.refuse_attempt(5, copy_cancellation, "missing successful job")
        self.propose(attempt=5, change=cancellations)
        body = self.pulls[1]["body"]
        self.assertEqual(body.count("reused from attempt 1"), 2)
        self.assertEqual(body.count("fresh in attempt 5"), 1)

    def test_incident_52343041129(self):
        # Reduced REST records from the failed v0.1.0 dispatch. Reproduce its
        # proof without depending on a checkout containing the tested commit.
        run = "52343041129"
        source = "12f99ce56d8d70327b769731971052559dd7d3eb"
        proof = "3011c4730a59aebe3dc36ef23de567ebe6ad4d5443fa98409603c34ccdf80339"
        value = legacy_release()
        self.assertEqual(value.proof(source), proof)
        records = self.runs[run] = workflow_run(run, 2, "workflow_dispatch", value.version, source, proof)
        records[1].update(run_started_at="2026-12-28T17:02:31Z", conclusion="failure")
        records[2].update(run_started_at="2026-12-28T17:22:08Z", conclusion="failure")
        self.job(records[1]["jobs"], MACOS).update(conclusion="cancelled", steps=[])
        executions = (
            (LINUX_X86_64, 1, 161891180014, "02:53", "03:02", "03:45", "03:46"),
            (LINUX_ARM64, 1, 161891179827, "03:50", "04:03", "04:43", "04:45"),
            (MACOS, 2, 161903184908, "27:13", "27:27", "28:00", "28:05"))
        for target, number, job_id, start, test, passed, end in executions:
            job = self.job(records[number]["jobs"], target)
            job.update(id=job_id, started_at=f"2026-12-28T17:{start}Z",
                       completed_at=f"2026-12-28T17:{end}Z")
            job["steps"][-1].update(started_at=f"2026-12-28T17:{test}Z",
                                    completed_at=f"2026-12-28T17:{passed}Z")
        self.carry(records, 2, LINUX_X86_64, LINUX_ARM64)
        self.job(records[2]["jobs"], LINUX_X86_64)["id"] = 161903187199
        self.job(records[2]["jobs"], LINUX_ARM64)["id"] = 161903188765
        first = evidence.read_attempt(value, evidence.WORKFLOW, int(run), 2)
        links = evidence.trace_installs(value, first, legacy_proof=value.proof(source))
        for target, number, job_id, *_ in executions:
            self.assertIn(f"/actions/runs/{run}/job/{job_id})", links[target])
            self.assertIn(f"attempt {number}", links[target])
        self.assertEqual(len(self.lookups), 4)

    def test_legacy_v010_pr_135_pins_the_failed_proposal_attempt_only(self):
        # The branch was signed before PR creation was denied. The retry
        # used that branch and its attempt-1 matrix, not a later test.
        run = "52431933801"
        value = legacy_release()
        source = "e1e34f3e86049c38c40fc417bbf0774273e815f6"
        proof = "77930821ee032fdfb4412a94b19fca114df8de78b8be9f68c10ef7c421bf145e"
        self.assertEqual(value.proof(source), proof)
        history = self.runs[run] = workflow_run(run, 2, "workflow_dispatch", value.version, source, proof)
        history[1]["jobs"][-1].update(status="completed", conclusion="failure")
        for target, job_id in ((MACOS, 162193453608), (LINUX_ARM64, 162193453551),
                               (LINUX_X86_64, 162193453558)):
            self.job(history[1]["jobs"], target)["id"] = job_id
        self.carry(history, 2, *TARGETS)
        original = evidence.read_attempt(value, evidence.WORKFLOW, int(run), 1)
        links = evidence.trace_installs(value, original, legacy_proof=proof)
        self.assertTrue(all("fresh in attempt 1" in link for link in links.values()))
        self.assertIn("162193453608", links[MACOS])
        self.assertFalse(any("attempts/2" in path for path in self.lookups))
        with self.assertRaises(Failure):
            evidence.trace_installs(value, original, legacy_proof="0" * 64)

        # The actual Release performed only synthetic upgrades. Even its
        # genuine four-subject attestation cannot supply the missing steps.
        builds = self.runs["52207551407"] = release_run("52207551407", 2, value)
        builds[2]["jobs"][-1]["steps"].pop()
        for target in TARGETS:
            self.job(builds[2]["jobs"], target)["steps"].pop()
        with self.assertRaises(Failure):
            evidence.release_attempt(value, [(52207551407, 2)])
        with self.assertRaisesRegex(Failure, "native validation"):
            evidence.trace_installs(value, evidence.read_attempt(value, brew.RELEASE_WORKFLOW, 52207551407, 2))
        self.assertFalse(self.writes)

    def test_legacy_signed_branch_gets_guidance_and_no_new_pr(self):
        self.deny.add("pulls")
        with self.assertRaisesRegex(Failure, "permissions"):
            self.propose()
        self.deny.clear()
        head = rev(self.remote, "refs/heads/" + PREFIX + "0.9.0")
        original = self.get("commits/" + head, False)
        original["commit"]["message"] = f"sweep 0.9.0 (Homebrew)\n\nValidated {self.main} in 52431933801/1"
        before = self.writes.copy()
        with patch.object(pr, "proposal_commit", return_value=original), \
                self.assertRaisesRegex(Failure, "Legacy Homebrew evidence.*maintainer review"):
            self.propose(event="workflow_dispatch")
        self.assertEqual(self.writes, before)
        self.assertFalse(self.pulls)

    def test_public_step_must_be_fresh_unique_and_successful_before_writing(self):
        for case, change in {
            "missing": lambda job: job.update(steps=[]),
            "repeat": lambda job: job["steps"].append(job["steps"][0]),
            "wrong proof": lambda job: job["steps"][0].update(name="Verify public assets " + "a" * 64),
            "skipped": lambda job: job["steps"][0].update(conclusion="skipped"),
            "failed": lambda job: job["steps"][0].update(conclusion="failure"),
            "unfinished": lambda job: job["steps"][0].update(status="in_progress"),
            "empty interval": lambda job: job["steps"][0].update(completed_at=timestamp(1, 70)),
            "copied": lambda job: job.update(started_at=timestamp(0)),
            "wrong revision": lambda job: job.update(head_sha=self.main),
        }.items():
            with self.subTest(case=case), self.assertRaises(Failure):
                self.propose(change_public=lambda info: change(info["jobs"][0]))
            self.assertFalse(self.writes)
        for invalid in ([], None, [[0, 1]], [[True, 1]], [["1", 1]], [1], [[1, 1], [1, 1]]):
            with self.subTest(invalid=invalid), patch.object(brew, "public_checks", return_value=invalid), \
                    self.assertRaises(Failure):
                self.propose()
            self.assertFalse(self.writes)

    def test_only_the_live_pending_step_can_be_refreshed(self):
        def delay(info):
            info["jobs"][0]["steps"][0].update(status="in_progress", conclusion=None, completed_at=None)

        def flush(_):
            step = self.public_runs["9000"][1]["jobs"][0]["steps"][0]
            step.update(status="completed", conclusion="success", completed_at=timestamp(1, 110))

        with patch.object(evidence.time, "sleep", side_effect=flush) as waited:
            self.propose(change_public=delay)
            waited.assert_called_once()
        self.assertEqual(len(self.downloads), 1)
        self.assertEqual(self.writes, ["git/trees", "git/commits", "git/refs", "pulls"])

        # The signed history is immutable. Review cannot wait for a
        # conflicting reading of an allegedly completed verification.
        delay(self.public_runs["9000"][1])
        with patch.object(evidence.time, "sleep") as waited, self.assertRaises(Failure):
            self.check()
        waited.assert_not_called()

    def test_completed_public_jobs_are_evidence_only_for_recovery(self):
        with self.assertRaisesRegex(Failure, "incomplete live"):
            evidence.Verifier(live_attempt=(9000, 1))
        with self.assertRaisesRegex(Failure, "only the live proposal"):
            evidence.Verifier().verified_downloads(self.releases["v0.9.0"], "[[1, 1]]")

        def finish(info):
            info.update(status="completed", conclusion=outcome)
            info["jobs"][0].update(status="completed", conclusion=outcome, completed_at=timestamp(1, 130))

        for outcome in ("success", "failure", "cancelled", "timed_out"):
            with self.subTest(outcome=outcome), self.assertRaisesRegex(Failure, "invalid public"):
                self.propose(change_public=finish)
        self.assertFalse(self.writes)

        self.propose(public="9010")
        before = self.writes.copy()
        for outcome in ("success", "failure", "cancelled", "timed_out"):
            finish(self.public_runs["9010"][1])
            with self.subTest(history=outcome):
                self.assertEqual(self.check(), "only=true\n")
        self.assertEqual(self.writes, before)

    def test_live_job_must_remain_active_during_status_refresh_and_branch_check(self):
        def delay(info):
            info["jobs"][0]["steps"][0].update(status="in_progress", conclusion=None, completed_at=None)

        def cancel(info):
            info.update(status="completed", conclusion="cancelled")
            job = info["jobs"][0]
            job.update(status="completed", conclusion="cancelled", completed_at=timestamp(1, 130))
            job["steps"][0].update(status="completed", conclusion="success", completed_at=timestamp(1, 110))

        with patch.object(evidence.time, "sleep", side_effect=lambda _: cancel(self.public_runs["9000"][1])), \
                self.assertRaisesRegex(Failure, "invalid public"):
            self.propose(change_public=delay)
        self.assertFalse(self.writes)

        self.before["git/refs"] = lambda: cancel(self.public_runs["9001"][1])
        with self.assertRaisesRegex(Failure, "invalid public"):
            self.propose()
        self.assertEqual(self.writes, ["git/trees", "git/commits", "git/refs"])
        self.assertFalse(self.pulls)

    def test_pending_step_must_finish_in_the_same_job_within_the_bound(self):
        def delay(info):
            info["jobs"][0]["steps"][0].update(status="in_progress", conclusion=None, completed_at=None)

        with patch.object(evidence.time, "sleep") as waited, self.assertRaisesRegex(Failure, "still pending"):
            self.propose(change_public=delay)
        self.assertEqual(waited.call_count, len(evidence.PUBLIC_DELAYS) - 1)

        def swap(_):
            job = self.public_runs["9001"][1]["jobs"][0]
            job["id"] += 1
            job["steps"][0].update(status="completed", conclusion="success", completed_at=timestamp(1, 110))

        with patch.object(evidence.time, "sleep", side_effect=swap), self.assertRaisesRegex(Failure, "changed"):
            self.propose(change_public=delay)
        self.assertEqual(len(self.downloads), 2)
        self.assertFalse(self.writes)

    def test_cancelled_after_upload_does_not_authorize_a_proposal(self):
        def cancelled(records):
            records[1].update(conclusion="cancelled")
            records[1]["jobs"][-1]["steps"].pop()

        self.refuse_attempt(1, cancelled, "one attested Release attempt")

    def test_no_substitution_of_other_green_runs_or_failed_draft_steps(self):
        for index in (0, 4, 5, 6):
            self.refuse(lambda jobs: jobs[index].update(conclusion="skipped"))
        self.refuse(lambda jobs: jobs[-2].update(started_at=timestamp(1, 90)), "install after simulation")
        for index in range(3):
            for result in ("skipped", "failure", "cancelled"):
                self.refuse(lambda jobs: jobs[-1]["steps"][index].update(conclusion=result))
        for change in (lambda jobs: jobs[-1].update(conclusion="failure"),
                       lambda jobs: jobs[-1]["steps"].pop(),
                       lambda jobs: jobs[-1]["steps"][-1].update(name="Confirm draft " + "a" * 64),
                       lambda jobs: jobs[-1].update(started_at=timestamp(0)),
                       lambda jobs: jobs[-1]["steps"][0].update(completed_at=timestamp(2))):
            self.refuse(change)
        value = self.releases["v0.9.0"]
        self.runs["500"] = release_run("500", 2, value)
        self.runs["501"] = release_run("501", 1, value)
        self.runs["500"][1]["conclusion"] = "failure"
        self.attested[value.version] = [(500, 1)]
        with self.assertRaisesRegex(Failure, "one attested Release"):
            self.propose()
        self.assertFalse(self.writes)
        self.attested[value.version] = [(500, 2), (501, 1)]
        with self.assertRaisesRegex(Failure, "one attested Release"):
            self.propose()
        self.assertFalse(self.writes)
        self.attested[value.version] = [(500, 1), (500, 2)]
        self.propose()
        self.assertIn("Release 500, attempt 2", self.pulls[1]["body"])
        self.attested[value.version] = [(501, 1)]
        with self.assertRaisesRegex(Failure, "signed proposal.*not attested"):
            self.check()

    def test_different_formula_logic_cannot_replace_the_native_install(self):
        def change(records):
            for target in TARGETS:
                job = self.job(records[1]["jobs"], target)
                name = job["steps"][-1]["name"]
                job["steps"][-1]["name"] = name.rsplit(" ", 1)[0] + " " + "0" * 64

        self.refuse_attempt(1, change, "Test Homebrew")
        self.advance("scripts/homebrew_formula.py", b"changed installer")
        self.checkout()
        with self.assertRaisesRegex(Failure, "tooling changed"):
            self.propose()
        self.assertFalse(self.writes)

    def test_replaced_asset_before_each_write_stops_that_write(self):
        tag = "v0.9.0"
        original = self.releases[tag]

        def replace_asset():
            asset, size, digest = original.assets[-1]
            self.releases[tag] = replace(original, assets=(*original.assets[:-1], (asset + 99, size, digest)))

        for path, allowed in (("pulls?state=open&per_page=100", []), ("git/trees", ["git/trees"]),
                              ("git/commits", ["git/trees", "git/commits"]),
                              ("git/refs", ["git/trees", "git/commits", "git/refs"])):
            self.releases[tag] = original
            self.before[path] = replace_asset
            before = len(self.writes)
            with self.subTest(path=path), self.assertRaisesRegex(Failure, "changed since validation"):
                self.propose()
            self.assertEqual(self.writes[before:], allowed)
            self.assertFalse(self.pulls)

    def test_recheck_current_tap_and_tooling_before_the_first_write(self):
        for path in ("cmd/brew-sweep", "scripts/homebrew_evidence.py"):
            self.before["pulls?state=open&per_page=100"] = lambda: self.advance(path, b"unexpected")
            with self.subTest(path=path), self.assertRaisesRegex(Failure, "changed"):
                self.propose()
            self.assertFalse(self.writes)
            self.advance(path, None)

    def test_signed_public_verification_cannot_be_replaced_by_a_later_attempt(self):
        self.propose()
        public = self.public_runs["9000"]
        public[2] = dict(public[1], run_attempt=2, jobs=[], conclusion="failure")
        self.public_lookups.clear()
        self.assertEqual(self.check(), "only=true\n")
        self.assertFalse(any("attempts/2" in path for path in self.public_lookups))
        with patch.dict(public[1]["jobs"][0]["steps"][0], conclusion="failure"), self.assertRaises(Failure):
            self.check()
        with patch.dict(public, {2: public[2]}, clear=True), self.assertRaises(Failure):
            self.check()

    def partial_retry(self, fresh):
        def retry(attempts):
            self.job(attempts[1]["jobs"], fresh).update(conclusion="cancelled", steps=[])
            self.carry(attempts, 2, *(target for target in TARGETS if target != fresh))

        self.propose(attempt=2, change=retry)
        self.assertEqual(self.writes, ["git/trees", "git/commits", "git/refs", "pulls"])
        pull = self.pulls[1]
        self.assertTrue(pr.only_formula(self.remote, self.main, pull["head"]["sha"]))
        for target in TARGETS:
            original = 2 if target == fresh else 1
            job = self.job(self.runs["1"][original]["jobs"], target)
            link = f"/actions/runs/1/job/{job['id']})"
            for text in (pull["body"], self.summary.read_text()):
                line, = [line for line in text.splitlines() if target.title in line]
                self.assertIn(link, line)
                self.assertIn(f"attempt {original}", line)
                self.assertIn("fresh" if target == fresh else "reused", line.lower())
        self.assertEqual(self.check(), "only=true\n")

    def test_rerun_macos_only(self):
        self.partial_retry(MACOS)

    def test_rerun_linux_arm64_only(self):
        self.partial_retry(LINUX_ARM64)

    def test_rerun_linux_x86_64_only(self):
        self.partial_retry(LINUX_X86_64)

    def test_repeated_partial_then_proposal_only_retry(self):
        def retries(records):
            self.job(records[1]["jobs"], MACOS).update(conclusion="cancelled", steps=[])
            for n in (1, 2):
                self.job(records[n]["jobs"], LINUX_X86_64).update(conclusion="failure")
            self.carry(records, 2, LINUX_ARM64)
            self.carry(records, 3, LINUX_ARM64, MACOS)
            records[3]["jobs"][-1].update(status="completed", conclusion="failure")
            self.carry(records, 4, *TARGETS)

        self.propose(attempt=4, change=retries)
        pull = self.pulls[1]
        self.assertIn("/actions/runs/1/attempts/4)", pull["body"])
        for target, number in ((LINUX_ARM64, 1), (MACOS, 2), (LINUX_X86_64, 3)):
            job = self.job(self.runs["1"][number]["jobs"], target)
            self.assertIn(f"/job/{job['id']}) · reused from attempt {number}", pull["body"])
        self.assertNotIn("fresh", self.summary.read_text())
        self.lookups.clear()
        self.assertEqual(self.check(), "only=true\n")
        # Two reads per attempt, shared by every target still being traced.
        self.assertEqual(self.lookups, [f"actions/runs/1/attempts/{n}{suffix}"
                                        for n in (4, 3, 2, 1) for suffix in ("", "/jobs?per_page=100")])
        self.propose(run="1", attempt=4)
        self.assertEqual(self.writes, ["git/trees", "git/commits", "git/refs", "pulls"])
        self.assertFalse(self.comments)

    def test_proposal_only_retry_recovers_the_signed_attempt(self):
        self.deny.add("pulls")
        with self.assertRaisesRegex(Failure, "permissions"):
            self.propose(attempt=2, change=lambda records: self.carry(records, 2, MACOS))
        head = rev(self.remote, "refs/heads/" + PREFIX + "0.9.0")
        self.deny.clear()
        records = self.runs["1"]
        # An identical proof in a new run cannot fill in missing history
        # for the already signed branch.
        before = self.writes.copy()
        with patch.dict(records, {2: records[2]}, clear=True), \
                self.assertRaisesRegex(Failure, f"{MACOS.triple}.*maintainer review") as error:
            self.propose(event="workflow_dispatch")
        self.assertNotIn("Re-run all jobs", str(error.exception))
        self.assertEqual(self.writes, before)
        self.summary.write_text("")
        self.propose(public="9000", public_attempt=2)
        self.assertEqual(self.pulls[1]["head"]["sha"], head)
        self.assertEqual(self.writes, ["git/trees", "git/commits", "git/refs", "pulls", "pulls"])
        self.assertIn("/actions/runs/1/attempts/2)", self.pulls[1]["body"])
        self.assertIn("fresh in attempt 2", self.pulls[1]["body"])
        self.assertIn("reused from attempt 1", self.pulls[1]["body"])
        triggered, signed = self.summary.read_text().split("### Signed proposal")
        self.assertIn("Triggering validation", triggered)
        self.assertIn("Public verification 9000, attempt 2", triggered)
        self.assertIn("Public verification 9000, attempt 1", signed)
        self.assertEqual(triggered.count("reused from"), 1)
        self.assertIn("/actions/runs/1/attempts/2)", signed)
        for target in TARGETS:
            row, = [line for line in signed.splitlines() if target.title in line]
            self.assertIn(row.split(" · ", 1)[1], self.pulls[1]["body"])
        self.propose(public="9000", public_attempt=3)
        self.assertEqual(self.writes, ["git/trees", "git/commits", "git/refs", "pulls", "pulls"])
        self.assertEqual(len(self.downloads), 4)
        self.assertEqual(len(self.runs), 1)
        self.assertEqual(self.check(), "only=true\n")

    def test_supersession_checks_the_winners_original_execution(self):
        self.propose()
        self.deny.add("pulls/1")
        with self.assertRaisesRegex(Failure, "confirm supersession"):
            self.propose("0.10.0", attempt=2, change=lambda records: self.carry(records, 2, MACOS))
        self.deny.clear()
        self.job(self.runs["2"][1]["jobs"], MACOS)["conclusion"] = "failure"
        before = self.writes.copy()
        with self.assertRaisesRegex(Failure, MACOS.triple):
            self.propose("0.10.0")
        self.assertEqual(self.pulls[1]["state"], "open")
        self.assertEqual(self.writes, before)

    def test_current_failure_never_falls_back_to_an_older_success(self):
        other = f"Test formula {LINUX_X86_64.triple} {'0' * 64}"
        for case, corrupt in {
            "new failure": lambda job: job.update(conclusion="failure"),
            "failed test": lambda job: job["steps"][-1].update(conclusion="failure"),
            "job incomplete": lambda job: job.update(status="in_progress"),
            "test incomplete": lambda job: job["steps"][-1].update(status="in_progress"),
            "wrong run": lambda job: job.update(run_id=9999),
            "wrong attempt": lambda job: job.update(run_attempt=1),
            "wrong revision": lambda job: job.update(head_sha=self.main),
            "changed proof": lambda job: job["steps"][-1].update(name=other),
        }.items():
            def retry(records):
                self.carry(records, 2, MACOS, LINUX_ARM64)
                corrupt(self.job(records[2]["jobs"], LINUX_X86_64))

            with self.subTest(case=case):
                self.refuse_attempt(2, retry, "native validation")
        self.assertFalse(any("/attempts/1" in path for path in self.lookups))

    def broken_history(self, change):
        def corrupt(records):
            self.carry(records, 2, MACOS)
            self.carry(records, 3, MACOS)
            change(records)

        self.refuse_attempt(3, corrupt, f"{MACOS.triple}.*maintainer review")

    def test_each_historical_row_must_be_the_same_successful_execution(self):
        other = f"Test formula {MACOS.triple} {'0' * 64}"
        for number in (1, 2):
            for case, change in {
                "missing": lambda jobs, job: jobs.remove(job),
                "duplicate": lambda jobs, job: jobs.append(dict(job, id=98765)),
                "cancelled": lambda jobs, job: job.update(conclusion="cancelled"),
                "failed rerun": lambda jobs, job: job.update(conclusion="failure"),
                "unfinished": lambda jobs, job: job.update(status="in_progress"),
                "another run": lambda jobs, job: job.update(run_id=999),
                "another revision": lambda jobs, job: job.update(head_sha="f" * 40),
                "missing ID": lambda jobs, job: job.pop("id"),
                "duplicate ID": lambda jobs, job: job.update(id=jobs[0]["id"]),
                "wrong step": lambda jobs, job: job.update(steps=self.job(jobs, LINUX_ARM64)["steps"]),
                "extra step": lambda jobs, job: job["steps"].append(job["steps"][-1]),
                "missing test": lambda jobs, job: job.update(steps=[]),
                "failed test": lambda jobs, job: job["steps"][-1].update(conclusion="failure"),
                "wrong proof": lambda jobs, job: job["steps"][-1].update(name=other),
                "job start": lambda jobs, job: job.update(started_at=timestamp(1, 61)),
                "job end": lambda jobs, job: job.update(completed_at=timestamp(1, 121)),
                "test start": lambda jobs, job: job["steps"][-1].update(started_at=timestamp(1, 71)),
                "test end": lambda jobs, job: job["steps"][-1].update(completed_at=timestamp(1, 111)),
            }.items():
                def corrupt(records):
                    jobs = records[number]["jobs"]
                    change(jobs, self.job(jobs, MACOS))

                with self.subTest(attempt=number, case=case):
                    self.broken_history(corrupt)

    def test_no_gaps_or_inconsistent_attempts(self):
        def intervening_rerun(records):
            job = self.job(records[2]["jobs"], MACOS)
            job.update(started_at=timestamp(2, 60), completed_at=timestamp(2, 120))
            job["steps"][-1].update(started_at=timestamp(2, 70), completed_at=timestamp(2, 110))

        for case, change in {
            "no origin": lambda records: records.pop(1),
            "gap": lambda records: records.pop(2),
            "another run": lambda records: records[2].update(id=999),
            "another workflow": lambda records: records[1].update(workflow_id=999),
            "another attempt": lambda records: records[2].update(run_attempt=3),
            "another event": lambda records: records[1].update(event="workflow_dispatch", head_branch="main"),
            "intervening success at different times": intervening_rerun,
            "missing start": lambda records: records[2].pop("run_started_at"),
            "equal starts": lambda records: records[2].update(run_started_at=timestamp(3)),
            "reversed starts": lambda records: records[2].update(run_started_at=timestamp(4)),
            "predates run": lambda records: records[1].update(run_started_at=timestamp(1, 180)),
            "overlapping": lambda records: records[2].update(run_started_at=timestamp(1, 100)),
            "ambiguous boundary": lambda records: records[2].update(run_started_at=timestamp(1, 120)),
        }.items():
            with self.subTest(case=case):
                self.broken_history(change)
        with patch.object(evidence, "MAX_CARRY_OVERS", 1):
            self.lookups.clear()
            self.broken_history(lambda records: None)
            self.assertEqual(len(self.lookups), 4)

    def test_truncated_history_is_not_evidence(self):
        get = self.get

        def truncated(path, paginate):
            response = get(path, paginate)
            if path.endswith("/attempts/2/jobs?per_page=100"):
                return dict(response, total_count=101)
            return response

        with patch.object(self, "get", truncated):
            self.broken_history(lambda records: None)

    def test_inconsistent_or_missing_times_even_when_fresh(self):
        for case, change in {
            "empty timestamp": lambda job: job.update(started_at=None),
            "missing timestamp": lambda job: job["steps"][-1].pop("completed_at"),
            "invalid date": lambda job: job.update(completed_at="2026-02-30T00:00:01Z"),
            "missing timezone": lambda job: job.update(started_at=timestamp(1, 60)[:-1]),
            "step before job": lambda job: job.update(started_at=timestamp(1, 80)),
            "step after job": lambda job: job.update(completed_at=timestamp(1, 90)),
            "reversed step": lambda job: job["steps"][-1].update(started_at=timestamp(1, 115)),
        }.items():
            with self.subTest(case=case):
                self.refuse(lambda jobs: change(self.job(jobs, MACOS)), f"{MACOS.triple}.*maintainer review")

    def test_review_pins_partial_attempt_and_rebuilds_each_link(self):
        self.propose(attempt=2, change=lambda records: self.carry(records, 2, MACOS))
        writes = self.writes.copy()
        records = self.runs["1"]
        records[3] = dict(records[2], run_attempt=3, jobs=[])
        self.lookups.clear()
        self.assertEqual(self.check(), "only=true\n")
        self.assertFalse(any("/attempts/3" in path for path in self.lookups))
        job = self.job(records[1]["jobs"], MACOS)
        for change, reason in ((dict(id=999), "signed proposal evidence"),
                               (dict(conclusion="failure"), MACOS.triple), (dict(steps=[]), MACOS.triple),
                               (dict(completed_at=timestamp(1, 121)), MACOS.triple)):
            with self.subTest(change=change), patch.dict(job, change), \
                    self.assertRaisesRegex(Failure, reason):
                self.check()
        with patch.dict(records, {2: records[2]}, clear=True), \
                self.assertRaisesRegex(Failure, f"{MACOS.triple}.*maintainer review") as error:
            self.check()
        self.assertNotIn("Re-run all jobs", str(error.exception))
        pull = self.pulls[1]
        edited = pull["body"].replace("reused from attempt 1", "fresh in attempt 2")
        with patch.dict(pull, body=edited), self.assertRaisesRegex(Failure, "edited"):
            self.check()
        self.assertEqual(self.writes, writes)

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
        with patch.dict(self.job(jobs, MACOS), id=999), self.assertRaisesRegex(Failure, "signed proposal evidence"):
            self.check()

    def test_run_of_another_workflow_or_repository(self):
        get = self.get
        for change in (dict(path=".github/workflows/ci.yml"), dict(head_sha="b" * 40),
                       dict(id=999), dict(run_attempt=2), dict(repository=dict(full_name="other/sweep")),
                       dict(event="workflow_dispatch", head_branch="main"),
                       dict(head_repository=dict(full_name="other/sweep")), dict(event="release")):
            def other(path, paginate):
                found = get(path, paginate)
                return found | change if path in self.lookups and path.endswith("/attempts/1") else found

            with self.subTest(change=change), patch.object(self, "get", other):
                self.refuse(lambda jobs: None, "unexpected validation run")


class Writer(Remote):
    """The signed proposal and the process about to write may belong to different jobs."""

    def current(self):
        return self.public_runs[os.environ["GITHUB_RUN_ID"]][int(os.environ["GITHUB_RUN_ATTEMPT"])]

    def cancel(self):
        run = self.current()
        run.update(status="completed", conclusion="cancelled")
        run["jobs"][0].update(status="completed", conclusion="cancelled",
                              completed_at=timestamp(run["run_attempt"], 130))

    def test_every_mutation_immediately_follows_a_fresh_read_of_the_current_job(self):
        calls = []

        def trace(path, *, method="GET", **args):
            if method != "GET":
                run = self.current()
                attempt = f"actions/runs/{run['id']}/attempts/{run['run_attempt']}"
                self.assertEqual(calls[-2:], [attempt, attempt + "/jobs?per_page=100"], path)
            calls.append(path)
            return self.api(path, method=method, **args)

        with patch.object(pr, "api", trace), patch.object(brew, "api", trace):
            self.propose()
            self.propose("0.10.0")
        self.assertEqual(self.writes, ["git/trees", "git/commits", "git/refs", "pulls"] * 2
                         + ["issues/1/comments", "pulls/1"])

    def test_cancelled_retry_cannot_open_a_pr_after_a_403(self):
        self.deny.add("pulls")
        with self.assertRaisesRegex(Failure, "permissions"):
            self.propose()
        self.deny.clear()
        first = self.public_runs["9000"][1]
        first.update(status="completed", conclusion="failure")
        first["jobs"][0].update(status="completed", conclusion="failure", completed_at=timestamp(1, 130))
        branch = "refs/heads/" + PREFIX + "0.9.0"
        head = rev(self.remote, branch)
        before = self.writes.copy()

        # Cancel attempt 2 while it recovers the valid signature from attempt 1.
        self.before["commits/" + head] = self.cancel
        with self.assertRaisesRegex(Failure, "invalid public"):
            self.propose(public="9000", public_attempt=2)
        self.assertEqual(self.writes, before)
        self.assertFalse(self.pulls)
        self.assertEqual(rev(self.remote, branch), head)

        self.propose(public="9000", public_attempt=3)
        self.propose(public="9000", public_attempt=4)
        self.assertEqual(self.writes, before + ["pulls"])
        self.assertEqual(self.pulls[1]["head"]["sha"], head)
        self.assertIn("Public verification 9000, attempt 1", self.pulls[1]["body"])
        self.assertEqual(self.check(), "only=true\n")

    def test_cancelled_supersession_stops_before_each_comment_and_close(self):
        self.propose()
        self.deny.add("issues/1/comments")
        with self.assertRaisesRegex(Failure, "confirm successor link"):
            self.propose("0.10.0")
        self.deny.clear()
        before = self.writes.copy()

        # Both signed branches predate this dispatch. Neither authorizes it.
        self.before["commits/" + self.pulls[1]["head"]["sha"]] = self.cancel
        with self.assertRaisesRegex(Failure, "invalid public"):
            self.propose("0.10.0", "workflow_dispatch")
        self.assertEqual(self.writes, before)
        self.assertFalse(self.comments)
        self.assertEqual(self.pulls[1]["state"], "open")

        # A comment already in flight can land. It must not authorize closure.
        self.before["issues/1/comments"] = self.cancel
        with self.assertRaisesRegex(Failure, "invalid public"):
            self.propose("0.10.0", "workflow_dispatch")
        self.assertEqual(self.writes, before + ["issues/1/comments"])
        self.assertEqual(self.pulls[1]["state"], "open")

        self.propose("0.10.0")
        self.propose("0.10.0")
        self.assertEqual(self.writes, before + ["issues/1/comments", "pulls/1"])
        self.assertEqual(len(self.comments[1]), 1)
        self.assertEqual(self.pulls[1]["state"], "closed")
        self.assertEqual(self.pulls[2]["state"], "open")

    def test_cancelled_writer_stops_before_each_git_mutation(self):
        for path, allowed in (("pulls?state=open&per_page=100", []),
                              ("git/trees", ["git/trees"]),
                              ("git/commits", ["git/trees", "git/commits"])):
            with self.subTest(path=path):
                self.before[path] = self.cancel
                before = len(self.writes)
                with self.assertRaisesRegex(Failure, "invalid public"):
                    self.propose()
                self.assertEqual(self.writes[before:], allowed)
                self.assertFalse(self.pulls)

    def test_writer_identity_and_verification_must_stay_fixed(self):
        for field, change in {
            "workflow": lambda run, job, step: run.update(workflow_id=run["workflow_id"] + 1),
            "attempt start": lambda run, job, step: run.update(run_started_at=timestamp(1, 1)),
            "job": lambda run, job, step: job.update(id=job["id"] + 1),
            "job start": lambda run, job, step: job.update(started_at=timestamp(1, 61)),
            "step start": lambda run, job, step: step.update(started_at=timestamp(1, 71)),
            "step finish": lambda run, job, step: step.update(completed_at=timestamp(1, 111)),
        }.items():
            def swap():
                run = self.current()
                job = run["jobs"][0]
                change(run, job, job["steps"][0])

            self.before["pulls?state=open&per_page=100"] = swap
            with self.subTest(field=field), self.assertRaisesRegex(Failure, "writer changed"):
                self.propose()
            self.assertFalse(self.writes)

    def test_writer_recheck_cannot_wait_or_treat_a_failed_read_as_a_lost_write(self):
        def regress():
            step = self.current()["jobs"][0]["steps"][0]
            step.update(status="in_progress", conclusion=None, completed_at=None)

        self.before["pulls?state=open&per_page=100"] = regress
        with patch.object(evidence.time, "sleep") as waited, self.assertRaisesRegex(Failure, "did not succeed"):
            self.propose()
        waited.assert_not_called()
        self.assertFalse(self.writes)

        self.before["git/commits"] = lambda: self.public_runs["9001"].clear()
        with self.assertRaisesRegex(Failure, "Cannot confirm the active Homebrew writer"):
            self.propose()
        self.assertEqual(self.writes, ["git/trees", "git/commits"])
        self.assertFalse(self.pulls)


class Lifecycle(Remote):
    def test_signed_branch_pins_public_and_native_jobs_even_before_a_pr_exists(self):
        self.deny.add("pulls")
        with self.assertRaisesRegex(Failure, "permissions"):
            self.propose()
        self.deny.clear()
        before = self.writes.copy()
        native = [job for job in self.runs["1"][1]["jobs"] if job["name"].startswith(evidence.PACKAGE)]
        self.assertEqual(len(native), len(TARGETS))
        for job in [self.public_runs["9000"][1]["jobs"][0], *native]:
            with self.subTest(job=job["name"]), patch.dict(job, id=999), \
                    self.assertRaisesRegex(Failure, "signed proposal evidence"):
                self.propose()
            self.assertEqual(self.writes, before)
            self.assertFalse(self.pulls)
        self.propose()
        self.propose()
        self.assertEqual(self.writes, before + ["pulls"])

    def change_before_pr(self, change, reason):
        # The branch survived a denied PR creation. The retry must
        # recheck it and its inputs after looking up concurrent proposals.
        self.deny.add("pulls")
        with self.assertRaisesRegex(Failure, "permissions"):
            self.propose()
        self.deny.clear()
        before = list(self.writes)
        listing = "pulls?state=open&per_page=100"

        def initial():
            self.before[listing] = change

        self.before[listing] = initial
        with self.assertRaisesRegex(Failure, reason):
            self.propose()
        self.assertEqual(self.writes, before)
        self.assertFalse(self.pulls)

    def test_release_replaced_during_final_pr_lookup(self):
        def replace_release():
            self.releases["v0.9.0"] = replace(self.releases["v0.9.0"], release_id=999)
        self.change_before_pr(replace_release, "release changed")

    def test_branch_moved_during_final_pr_lookup(self):
        def move():
            git(self.remote, "update-ref", "refs/heads/" + PREFIX + "0.9.0", self.main)
        self.change_before_pr(move, "branch changed")

    def test_tooling_advanced_during_final_pr_lookup(self):
        self.change_before_pr(lambda: self.advance("scripts/homebrew_evidence.py", b"new"),
                              "tooling changed")

    def test_newer_pr_appeared_during_verification(self):
        self.propose("0.10.0")
        winner = self.pulls.pop(1)
        before = self.writes.copy()
        self.before["git/refs"] = lambda: self.pulls.update({1: winner})
        self.propose()
        self.assertEqual(self.writes, before + ["git/trees", "git/commits", "git/refs"])
        self.assertEqual(self.pulls, {1: winner})

    def test_winner_edited_while_recovering_is_not_reported_as_ready(self):
        self.propose()
        self.summary.write_text("")
        before = self.writes.copy()
        winner = self.pulls[1]
        self.before["commits/" + winner["head"]["sha"]] = lambda: winner.update(body="hold")
        with self.assertRaisesRegex(Failure, "changed during supersession"):
            self.propose()
        self.assertNotIn("Ready for maintainer review", self.summary.read_text())
        self.assertEqual(self.writes, before)

    def test_edited_during_public_verification_cannot_pass_review(self):
        self.propose()
        original = self.pulls[1]
        before = self.writes.copy()
        for change in (dict(body="hold"), dict(title="wait"), dict(draft=True),
                       dict(user=dict(login="maintainer"))):
            def edit(value):
                self.pulls[1] = original | change
                return self.attested[value.version]
            with self.subTest(change=change), patch.object(brew, "public_checks", edit), \
                    self.assertRaisesRegex(Failure, "changed during formula review|ownership"):
                self.check()
            self.pulls[1] = original
        self.assertEqual(self.writes, before)

    def test_branch_moved_during_recovery_cannot_be_proposed(self):
        self.deny.add("pulls")
        with self.assertRaisesRegex(Failure, "permissions"):
            self.propose()
        self.deny.clear()
        branch = "refs/heads/" + PREFIX + "0.9.0"
        old = rev(self.remote, branch)
        self.before["commits/" + old] = lambda: git(self.remote, "update-ref", branch, self.main)
        before = self.writes.copy()
        with self.assertRaisesRegex(Failure, "branch changed"):
            self.propose()
        self.assertEqual(self.writes, before)
        self.assertFalse(self.pulls)

    def test_closure_during_verification_prevents_a_new_pr(self):
        self.propose()
        pull = self.pulls.pop(1)
        pull["state"] = "closed"
        self.before["commits/" + pull["head"]["sha"]] = lambda: self.pulls.update({1: pull})
        before = self.writes.copy()
        self.propose()
        self.assertEqual(self.writes, before)
        self.assertEqual(self.pulls[1]["state"], "closed")
        self.assertIn("Closed without merge", self.summary.read_text())

    def test_upgrade_and_duplicates_then_merged(self):
        source = self.advance(FORMULA, release("0.9.0").ruby)
        self.checkout()
        self.propose("0.10.0", "workflow_dispatch")
        value = self.releases["v0.10.0"]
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
        self.runs["2"][1]["jobs"][1]["steps"] = []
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
        with patch.dict(self.runs["1"][1]["jobs"][1], steps=[]), \
                self.assertRaisesRegex(Failure, "native validation"):
            self.check()
        value = self.releases["v0.9.0"]
        self.releases["v0.9.0"] = replace(value, release_id=value.release_id + 1)
        with self.assertRaisesRegex(Failure, "changed since validation"):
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
