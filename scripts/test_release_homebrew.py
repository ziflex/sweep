#!/usr/bin/env python3
"""Offline release controls. Git may talk only to a disposable file remote."""

import base64
from dataclasses import replace
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

import release_archive as archive
from release_archive import Failure, sha256
import release_homebrew as brew
from release_homebrew import FORMULA, git
from test_release_archive import Fixture, REVISION, VERSION, write_zip

TAG = "v" + VERSION


class Assets(Fixture):
    def setUp(self):
        super().setUp()
        self.payload["INSTALL.txt"] = f"Built from commit {REVISION}.\n".encode()
        self.payload["THIRD-PARTY-NOTICES.txt"] = (
            archive.OPEN_SECTION + "None.\n" + archive.CRATES_SECTION).encode()
        self.manifest = f'[package]\nname = "sweep"\nversion = "{VERSION}"\n'
        self.data = dict(tag_name=TAG, id=123, published_at="2026-01-01", draft=False,
                         prerelease=False)
        self.package()
        self.enterContext(patch.dict(os.environ, GITHUB_EVENT_NAME="release", RELEASE_ID="123",
                                     GITHUB_SHA=REVISION, GITHUB_OUTPUT=str(self.temp / "output")))
        self.api = self.enterContext(patch.object(brew, "api", side_effect=self.lookup))

    def package(self):
        write_zip(self.zip, self.members())
        self.digest = sha256(self.zip.read_bytes())
        self.sums.write_text(archive.sums_text(self.digest, self.zip.name))
        self.pin()

    def pin(self):
        self.data["assets"] = [
            dict(id=index, name=file.name, state="uploaded", size=file.stat().st_size,
                 browser_download_url=brew.url(VERSION, file.name),
                 digest="sha256:" + sha256(file.read_bytes()))
            for index, file in enumerate((self.sums, self.zip), 1)
        ]

    def lookup(self, path):
        return {
            f"releases/tags/{TAG}": self.data,
            f"commits/refs/tags/{TAG}": {"sha": REVISION},
            f"contents/Cargo.toml?ref={REVISION}": {
                "content": base64.b64encode(self.manifest.encode()).decode()},
        }[path]

    def test_prepare_pins_verified_zip_and_tests_only_synthetic_data(self):
        def download(args, check):
            self.assertEqual(args[0], "curl")
            dest = Path(args[-2])
            self.assertEqual(args[-1], brew.url(VERSION, dest.name))
            shutil.copyfile(self.zip.parent / dest.name, dest)

        release = brew.published(TAG)
        with patch("subprocess.run", side_effect=download):
            brew.prepare(self.dest / "tap", release)
        ruby = (self.dest / "tap" / FORMULA).read_bytes()
        self.assertEqual(ruby, brew.published(TAG).ruby)
        self.assertEqual((self.temp / "output").read_text(), f"proof={release.proof}\n")
        for expected in (f'url "https://github.com/ziflex/sweep/releases/download/{TAG}/{self.zip.name}"',
                         f'sha256 "{self.digest}"', 'license "MIT"', "depends_on :macos",
                         "depends_on arch: :arm64", 'bin.install "sweep"', "THIRD-PARTY-NOTICES.txt",
                         "sweep version", "sweep --help", "sweep scan fixture --json --no-progress"):
            self.assertIn(expected, ruby.decode())
        for forbidden in ("cargo", "rustup", "latest", "system ", "sudo", "xattr", "explore"):
            self.assertNotIn(forbidden, ruby.decode())

    def test_nonstable_and_untrusted_input(self):
        for tag in ("", VERSION, "v1.0", "v1.2.3-rc.1", "v1.2.3+local", "v01.0.0",
                    "v1.٢.3", "v1.2.3\n", "v1.2.3/..", 'v1.2.3"#{exit}'):
            with self.subTest(tag=tag), self.assertRaises(Failure):
                brew.published(tag)
        self.api.assert_not_called()
        with self.assertRaises(Failure):
            brew.formula(VERSION, "a" * 64 + "\n")

    def test_ineligible_or_moved_release(self):
        for field, value in (("draft", True), ("prerelease", True), ("published_at", None),
                             ("tag_name", "v1.0.0"), ("id", 999)):
            with self.subTest(field=field), patch.dict(self.data, {field: value}), self.assertRaises(Failure):
                brew.published(TAG)
        with patch.dict(os.environ, GITHUB_SHA="1" * 40), self.assertRaises(Failure):
            brew.published(TAG)
        with patch.dict(os.environ, GITHUB_EVENT_NAME="workflow_dispatch"):
            self.assertEqual(brew.published(TAG).revision, REVISION)
            self.manifest = self.manifest.replace(VERSION, "1.0.0")
            with self.assertRaises(Failure):
                brew.published(TAG)

    def test_missing_duplicate_extra_and_invalid_asset(self):
        sums, zip_asset = self.data["assets"]
        for assets in ([sums], [zip_asset], [sums, sums], [sums, zip_asset, zip_asset]):
            with patch.dict(self.data, assets=assets), self.assertRaises(Failure):
                brew.published(TAG)
        for field, value in (("name", "linux.zip"), ("state", "starter"), ("size", 0),
                             ("size", archive.MAX_ARCHIVE + 1), ("digest", None),
                             ("browser_download_url", "https://example.invalid/sweep.zip")):
            with self.subTest(field=field), patch.dict(zip_asset, {field: value}), self.assertRaises(Failure):
                brew.published(TAG)

    def test_corruption_and_checksum_contract(self):
        release = brew.published(TAG)
        line = self.sums.read_bytes()
        self.zip.write_bytes(b"changed")
        with self.assertRaisesRegex(Failure, "asset mismatch"):
            brew.verify(self.zip.parent, release)
        self.package()
        for data in (line * 2, line[:-1], line.replace(b"sweep", b"other"),
                     line.replace(self.digest.encode(), b"0" * 64)):
            self.sums.write_bytes(data)
            self.pin()
            with self.assertRaisesRegex(Failure, "checksum"):
                brew.verify(self.zip.parent, brew.published(TAG))

    def test_even_matching_digests_require_the_qualified_layout(self):
        wrong = f"Built from commit {'0' * 40}.\n".encode()
        for name, data in (("sweep", b"other platform"), ("INSTALL.txt", wrong),
                           ("INSTALL.txt", wrong + self.payload["INSTALL.txt"]),
                           ("THIRD-PARTY-NOTICES.txt", b"unresolved\n")):
            with self.subTest(name=name), patch.dict(self.payload, {name: data}):
                self.package()
                with self.assertRaises(Failure):
                    brew.verify(self.zip.parent, brew.published(TAG))


class Publication(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(patch.dict(os.environ, GIT_ALLOW_PROTOCOL="file", HOME=directory,
                                     GIT_CONFIG_NOSYSTEM="1"))
        self.repo = Path(directory)
        self.remote = self.repo / "remote.git"
        git(self.repo, "init", "-q", "--bare", "-b", "main", str(self.remote))
        git(self.repo, "init", "-q", "-b", "main")
        git(self.repo, "config", "user.name", "Fixture")
        git(self.repo, "config", "user.email", "fixture@example.invalid")
        git(self.repo, "remote", "add", "origin", self.remote.as_uri())
        self.base = self.advance("README.md", b"original")
        self.release = brew.Release("0.9.0", REVISION, 123, ((1, 1, "a"*64), (2, 1, "b"*64)))
        self.published = self.enterContext(patch.object(brew, "published", return_value=self.release))

    def advance(self, name, data):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        git(self.repo, "add", name)
        git(self.repo, "commit", "-qm", "unrelated")
        git(self.repo, "push", "-q", "origin", "main")
        return self.head()

    def head(self):
        return git(self.remote, "rev-parse", "main")

    def publish(self):
        brew.publish(self.repo, "v" + self.release.version, self.release.proof)

    def test_initial_idempotent_upgrade_and_out_of_order(self):
        (self.repo / "dirty").write_text("keep this")
        git(self.repo, "add", "dirty")
        self.publish()
        first = self.head()
        self.assertEqual(git(self.remote, "rev-parse", "main^"), self.base)
        self.assertEqual(git(self.remote, "diff", "--name-only", "main^", "main"), b"Formula/sweep.rb\n")
        self.assertEqual(git(self.remote, "show", "main:" + FORMULA), self.release.ruby)
        self.assertEqual(git(self.repo, "diff", "--cached", "--name-only"), b"dirty\n")
        self.publish()
        self.assertEqual(first, self.head())
        old = self.release
        self.release = self.published.return_value = replace(old, version="0.10.0")
        self.publish()
        second = self.head()
        self.assertNotEqual(first, second)
        self.assertEqual(git(self.remote, "show", "main:" + FORMULA), self.release.ruby)
        self.release = self.published.return_value = old
        self.publish()
        self.assertEqual(second, self.head())

    def test_concurrent_main_advance_is_preserved(self):
        def race(tag):
            self.published.side_effect = None
            self.advance("README.md", b"new")
            return self.release

        self.published.side_effect = race
        self.publish()
        self.assertEqual(self.published.call_count, 2)
        self.assertEqual(git(self.remote, "show", "main:README.md"), b"new")
        self.assertEqual(git(self.remote, "show", "main:" + FORMULA), self.release.ruby)

    def test_concurrent_higher_version_wins(self):
        newer = brew.formula("1.0.0", "c" * 64)

        def race(tag):
            self.published.side_effect = None
            self.advance(FORMULA, newer)
            return self.release

        self.published.side_effect = race
        self.publish()
        self.assertEqual(git(self.remote, "show", "main:" + FORMULA), newer)
        self.assertEqual(git(self.remote, "rev-parse", "main^"), self.base)

    def test_bounded_contention_then_recovery(self):
        def race(tag):
            self.advance("README.md", str(self.published.call_count).encode())
            return self.release

        self.published.side_effect = race
        with self.assertRaisesRegex(Failure, "kept advancing"):
            self.publish()
        self.assertEqual(self.published.call_count, 3)
        self.assertFalse(git(self.remote, "ls-tree", "main", FORMULA))
        self.published.side_effect = None
        self.publish()
        self.assertEqual(git(self.remote, "show", "main:README.md"), b"3")
        self.assertEqual(git(self.remote, "show", "main:" + FORMULA), self.release.ruby)

    def test_release_change_after_validation(self):
        for changes in (dict(revision="f"*40), dict(release_id=456),
                        dict(assets=((3, 1, "a"*64), self.release.assets[1]))):
            self.published.return_value = replace(self.release, **changes)
            with self.assertRaisesRegex(Failure, "changed since validation"):
                self.publish()
            self.assertEqual(self.head(), self.base)

    def test_same_version_conflict_manual_edits_and_symlinks(self):
        for content in (brew.formula(self.release.version, "d"*64),
                        brew.formula("0.1.0", "c"*64) + b"# manual edit\n", b""):
            head = self.advance(FORMULA, content)
            with self.assertRaises(Failure):
                self.publish()
            self.assertEqual(self.head(), head)
        path = self.repo / FORMULA
        path.unlink()
        path.symlink_to("../README.md")
        git(self.repo, "commit", "-qam", "symlink")
        git(self.repo, "push", "-q", "origin", "main")
        head = self.head()
        with self.assertRaises(Failure):
            self.publish()
        self.assertEqual(self.head(), head)

    def test_push_denied_then_recovered(self):
        hook = self.remote / "hooks/pre-receive"
        hook.write_text("#!/bin/sh\nexit 1\n")
        hook.chmod(0o755)
        with self.assertRaisesRegex(Failure, "push denied"):
            self.publish()
        self.assertEqual(self.head(), self.base)
        hook.unlink()
        self.publish()
        self.assertEqual(git(self.remote, "show", "main:" + FORMULA), self.release.ruby)


if __name__ == "__main__":
    unittest.main()
