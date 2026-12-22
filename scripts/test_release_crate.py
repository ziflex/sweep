"""Offline publication controls. No processes, network requests or credentials."""

import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from urllib.error import HTTPError

import release_crate as crate
from release_archive import Failure, sha256

SHA = "a" * 40
TAG = "v1.2.3"
DIGEST = sha256(b"candidate")
MATCH = dict(crate="sweep-disk", num="1.2.3", checksum=DIGEST, yanked=False)


class Publication(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(directory)
        self.enterContext(patch.dict(os.environ, GITHUB_REPOSITORY="ziflex/sweep",
                                     GITHUB_EVENT_NAME="release", GITHUB_EVENT_PATH="event",
                                     GITHUB_SHA=SHA, GITHUB_REF="refs/tags/" + TAG, RELEASE_TAG=TAG,
                                     GITHUB_OUTPUT="out", CRATES_ENABLED="true"))
        self.current = dict(tag_name=TAG, id=123, draft=False, prerelease=False, published_at="today")
        Path("event").write_text(json.dumps(dict(action="published", release=self.current)))
        self.manifest = '[package]\nname = "sweep-disk"\nversion = "1.2.3"\npublish = ["crates-io"]'
        Path("Cargo.toml").write_text(self.manifest)
        self.revision = SHA
        self.uploads = 0
        self.record = None
        self.lost = False
        self.accept = True
        self.bad_dry_run = False
        self.content = b"candidate"
        self.enterContext(patch.object(crate, "api", side_effect=self.github))
        self.enterContext(patch.object(crate, "urlopen", side_effect=self.registry))
        self.enterContext(patch.object(subprocess, "check_output", side_effect=self.git))
        self.enterContext(patch.object(subprocess, "run", side_effect=self.cargo))

    def github(self, path):
        return {f"releases/tags/{TAG}": self.current,
                f"commits/refs/tags/{TAG}": {"sha": self.revision}}[path]

    def git(self, args):
        return {"rev-parse": SHA.encode(), "status": b""}[args[1]]

    def registry(self, request, timeout):
        self.assertEqual(request.full_url, "https://crates.io/api/v1/crates/sweep-disk/1.2.3")
        if isinstance(self.record, Exception):
            raise self.record
        if self.record is None:
            detail = "crate `sweep-disk` does not have a version `1.2.3`"
            body = json.dumps({"errors": [{"detail": detail}]}).encode()
            raise HTTPError(request.full_url, 404, "missing version", {}, io.BytesIO(body))
        response = io.BytesIO(json.dumps({"version": self.record}).encode())
        response.status = 200
        return response

    def cargo(self, args, check):
        if args[:2] == ["cargo", "package"]:
            path = Path("target/package/sweep-disk-1.2.3.crate")
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(self.content)
        elif "--dry-run" in args:
            self.assertTrue(check)
            if self.bad_dry_run:
                raise subprocess.CalledProcessError(1, args)
        else:
            self.uploads += 1
            self.assertEqual(args, ["cargo", "publish", "--locked", "--registry", "crates-io", "--no-verify"])
            if self.accept:
                self.record = MATCH
            return subprocess.CompletedProcess(args, int(self.lost))

    def step(self, phase):
        Path("out").write_text("")
        with patch.object(sys, "argv", ["release_crate", phase]):
            crate.main()
        return dict(line.split("=") for line in Path("out").read_text().splitlines())

    def attempt(self, before_upload=lambda: None):
        identity = self.step("resolve")
        with patch.dict(os.environ, REVISION=identity["revision"], RELEASE_ID=identity["release_id"]):
            result = self.step("qualify")
            if result:
                before_upload()
                with patch.dict(os.environ, QUALIFIED_DIGEST=result["digest"]):
                    self.step("publish")

    def test_rejected_events_never_upload(self):
        for key, value in (("GITHUB_EVENT_NAME", "push"), ("GITHUB_EVENT_NAME", "pull_request"),
                           ("GITHUB_REPOSITORY", "other/sweep"), ("CRATES_ENABLED", ""),
                           ("GITHUB_EVENT_NAME", "workflow_dispatch"), ("GITHUB_SHA", "b" * 40),
                           ("RELEASE_TAG", "v1.2.3-rc.1")):
            with self.subTest(key=key), patch.dict(os.environ, {key: value}), self.assertRaises(Failure):
                self.attempt()
        for key, value in (("draft", True), ("prerelease", True), ("published_at", None),
                           ("id", 999), ("tag_name", "v2.0.0")):
            with self.subTest(key=key), patch.dict(self.current, {key: value}), self.assertRaises(Failure):
                self.attempt()
        for field in ("draft", "prerelease"):
            Path("event").write_text(json.dumps(dict(action="published", release=self.current | {field: True})))
            with self.assertRaises(Failure):
                self.attempt()
        self.assertEqual(self.uploads, 0)

    def test_manifest_and_qualification(self):
        for old in ("sweep-disk", "1.2.3"):
            Path("Cargo.toml").write_text(self.manifest.replace(old, "other"))
            with self.assertRaisesRegex(Failure, "tag/package"):
                self.attempt()
        Path("Cargo.toml").write_text(self.manifest)
        self.bad_dry_run = True
        with self.assertRaises(subprocess.CalledProcessError):
            self.attempt()
        self.assertEqual(self.uploads, 0)

    def test_changed_identity(self):
        with self.assertRaises(Failure):
            self.attempt(lambda: setattr(self, "content", b"different"))
        with self.assertRaises(Failure):
            self.attempt(lambda: setattr(self, "revision", "b" * 40))
        with patch.dict(os.environ, GITHUB_EVENT_NAME="workflow_dispatch",
                        GITHUB_REF="refs/heads/main", RETRY_REVISION=SHA), self.assertRaises(Failure):
            self.attempt()
        self.assertEqual(self.uploads, 0)

    def test_registry_conflicts_and_uncertainty(self):
        for record in (MATCH | {"yanked": True}, MATCH | {"checksum": "0" * 64},
                       MATCH | {"num": "2.0.0"}, MATCH | {"crate": "sweep"}, False,
                       HTTPError("", 404, "", {}, io.BytesIO(b'{"errors":[]}')),
                       HTTPError("", 503, "", {}, io.BytesIO()), TimeoutError()):
            with self.subTest(record=record), self.assertRaises((Failure, TimeoutError)):
                self.attempt(lambda: setattr(self, "record", record))
            self.record = None
        self.assertEqual(self.uploads, 0)

    def test_matching_version_before_upload(self):
        self.attempt(lambda: setattr(self, "record", MATCH))
        self.assertEqual(self.uploads, 0)

    def test_replay_after_lost_response_and_manual_retry_from_new_main(self):
        self.lost = True
        self.attempt()
        self.attempt()
        with patch.dict(os.environ, GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_SHA="c" * 40,
                        GITHUB_REF="refs/heads/main", RETRY_REVISION=SHA):
            self.attempt()
        self.assertEqual(self.uploads, 1)

    def test_interrupted_upload_without_confirmation(self):
        self.lost = True
        self.accept = False
        with self.assertRaisesRegex(Failure, "unresolved"):
            self.attempt()
        self.assertEqual(self.uploads, 1)
        self.record = MATCH
        self.attempt()
        self.assertEqual(self.uploads, 1)


if __name__ == "__main__":
    unittest.main()
