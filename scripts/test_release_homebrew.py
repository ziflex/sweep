#!/usr/bin/env python3
"""Offline release controls. Git may talk only to a disposable file remote."""

import base64
import itertools
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest.mock import patch

import homebrew_smoke as smoke
import release_archive as archive
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, SUMS, Failure, sha256
import release_homebrew as brew
from release_homebrew import FORMULA, git
from test_release_archive import Fixture, REVISION, VERSION, write_zip

TAG = "v" + VERSION
SOURCE = "a" * 40
GOLDEN = "77fd8d2202f6f2324ee1fbafc48c2c24d20f6b8bb9ea5856f6b3f4ca55284bfd"


class Rehearsal(unittest.TestCase):
    def test_prerelease_checkout_builds_two_committed_stable_fixtures(self):
        lab = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.dict(os.environ, HOME=str(lab), GIT_CONFIG_NOSYSTEM="1",
                                     GIT_ALLOW_PROTOCOL="file"))
        root = lab / "checkout"
        git(lab, "init", "-q", "-b", "main", str(root))
        package = 'name = "sweep-disk"\nversion = "0.2.0-rc.1"\n'
        dependency = '[[package]]\nname = "other"\nversion = "1.0.0"\n'
        (root / "Cargo.toml").write_text("[package]\n" + package)
        (root / "Cargo.lock").write_text(dependency + "[[package]]\n" + package)
        git(root, "add", ".")
        smoke.commit(root, "Prerelease")
        original = git(root, "rev-parse", "HEAD")
        builds = []
        run = subprocess.run

        def record(args, **kwargs):
            if args[0] != "python3":
                return run(args, **kwargs)
            self.assertEqual(args[1:4], ["-B", "scripts/release_candidate.py", "--package"])
            source = kwargs["cwd"]
            self.assertEqual(source, lab / "source")
            self.assertFalse(git(source, "status", "--porcelain"))
            manifest = tomllib.loads(git(source, "show", "HEAD:Cargo.toml").decode())
            lock = tomllib.loads(git(source, "show", "HEAD:Cargo.lock").decode())
            self.assertEqual(lock["package"], [dict(name="other", version="1.0.0"),
                                               manifest["package"]])
            version = manifest["package"]["version"]
            builds.append(brew.version_of("v" + version))
            args[4].mkdir()
            (args[4] / archive.archive_name(version, MACOS)).write_bytes(version.encode())

        with patch.object(smoke, "ROOT", root), patch("subprocess.run", side_effect=record):
            packages = list(smoke.packages(lab))
        self.assertEqual(len(packages), 2)
        # The rehearsal checks each ZIP against a manifest like a release's.
        for directory, version in zip(packages, builds, strict=True):
            path = directory / archive.archive_name(version, MACOS)
            self.assertEqual(archive.check_sums(directory / SUMS, path, version),
                             sha256(version.encode()))
        self.assertEqual(builds, ["0.9.0", "0.10.0"])
        self.assertEqual(git(root, "rev-parse", "HEAD"), original)
        self.assertFalse(git(root, "status", "--porcelain"))
        with self.assertRaises(Failure):
            brew.version_of("v0.2.0-rc.1")


class Assets(Fixture):
    def setUp(self):
        super().setUp()
        self.payload["INSTALL.txt"] = f"Built from commit {REVISION}.\n".encode()
        self.payload["THIRD-PARTY-NOTICES.txt"] = (
            archive.OPEN_SECTION + "None.\n" + archive.CRATES_SECTION).encode()
        self.manifest = f'[package]\nname = "sweep-disk"\nversion = "{VERSION}"\n'
        self.data = dict(tag_name=TAG, id=123, published_at="2026-01-01", draft=False,
                         prerelease=False)
        self.package()
        self.enterContext(patch.dict(os.environ, GITHUB_EVENT_NAME="release", RELEASE_ID="123",
                                     GITHUB_SHA=REVISION, GITHUB_OUTPUT=str(self.temp / "output")))
        self.api = self.enterContext(patch.object(brew, "api", side_effect=self.lookup))

    def package(self):
        write_zip(self.zip, self.members())
        self.digest = sha256(self.zip.read_bytes())
        self.linux = [self.zip.with_name(archive.archive_name(VERSION, target))
                      for target in (LINUX_ARM64, LINUX_X86_64)]
        for file in self.linux:
            file.write_bytes(b"synthetic " + file.name.encode())
        self.sums.write_text(archive.sums_text({
            file.name: sha256(file.read_bytes()) for file in (self.zip, *self.linux)}))
        self.pin()

    def pin(self):
        # GitHub's order is not the manifest's.
        self.data["assets"] = [
            dict(id=index, name=file.name, state="uploaded", size=file.stat().st_size,
                 browser_download_url=brew.url(VERSION, file.name),
                 digest="sha256:" + sha256(file.read_bytes()))
            for index, file in enumerate((self.sums, self.linux[1], self.zip, self.linux[0]), 1)
        ]

    def asset(self, file):
        found, = [asset for asset in self.data["assets"] if asset["name"] == file.name]
        return found

    def lookup(self, path):
        return {
            f"releases/tags/{TAG}": self.data,
            f"commits/refs/tags/{TAG}": {"sha": REVISION},
            f"contents/Cargo.toml?ref={REVISION}": {
                "content": base64.b64encode(self.manifest.encode()).decode()},
        }[path]

    def test_prepare_pins_verified_zip_and_tests_only_synthetic_data(self):
        fetched = []

        def download(args, check):
            self.assertEqual(args[0], "curl")
            dest = Path(args[-2])
            fetched.append(dest.name)
            self.assertEqual(args[-1], brew.url(VERSION, dest.name))
            shutil.copyfile(self.zip.parent / dest.name, dest)

        release = brew.published(TAG)
        for event in ("release", "workflow_dispatch"):
            dest = self.dest / event
            output = self.temp / event
            with patch("subprocess.run", side_effect=download), \
                    patch.object(brew, "git", return_value=SOURCE.encode()), \
                    patch.object(sys, "argv", ["publisher", "--prepare", str(dest)]), \
                    patch.dict(os.environ, GITHUB_EVENT_NAME=event, RELEASE_TAG=TAG,
                               GITHUB_REPOSITORY=brew.REPO, GITHUB_REF=brew.MAIN,
                               GITHUB_OUTPUT=str(output)):
                brew.main()
            ruby = (dest / FORMULA).read_bytes()
            self.assertEqual(ruby, release.ruby)
            self.assertEqual(output.read_text(), f"proof={release.proof(SOURCE)}\n")
        # Homebrew installs the ZIP alone, so nothing downloads the others.
        self.assertEqual(fetched, [self.zip.name, SUMS] * 2)
        for expected in (f'url "https://github.com/ziflex/sweep/releases/download/{TAG}/{self.zip.name}"',
                         f'sha256 "{self.digest}"', 'license "MIT"', "depends_on :macos",
                         "depends_on arch: :arm64", 'bin.install "sweep"', "THIRD-PARTY-NOTICES.txt",
                         "sweep version", "sweep --help", "sweep scan fixture --json --no-progress"):
            self.assertIn(expected, ruby.decode())
        for forbidden in ("cargo", "rustup", "latest", "system ", "sudo", "xattr", "explore"):
            self.assertNotIn(forbidden, ruby.decode())

    def test_untrusted_event_and_dispatch_branch(self):
        for event in ("workflow_dispatch", "pull_request", "push"):
            with patch.dict(os.environ, GITHUB_EVENT_NAME=event, GITHUB_REF="refs/heads/other",
                            GITHUB_REPOSITORY=brew.REPO), \
                    patch.object(sys, "argv", ["verifier", "--prepare", str(self.dest)]), self.assertRaises(Failure):
                brew.main()
        self.api.assert_not_called()

    def test_nonstable_and_untrusted_input(self):
        for tag in ("", VERSION, "v1.0", "v1.2.3-rc.1", "v1.2.3+local", "v01.0.0",
                    "v1.٢.3", "v1.2.3\n", "v1.2.3/..", 'v1.2.3"#{exit}'):
            with self.subTest(tag=tag), self.assertRaises(Failure):
                brew.published(tag)
        self.api.assert_not_called()
        with self.assertRaises(Failure):
            brew.formula(VERSION, "a" * 64 + "\n")

    def test_unrelated_package(self):
        self.manifest = self.manifest.replace("sweep-disk", "other")
        with self.assertRaisesRegex(Failure, "tag/package mismatch"):
            brew.published(TAG)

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
        sums, x86, zip_asset, arm = assets = self.data["assets"]
        for changed in ([], [sums, zip_asset], assets[1:], assets[:3], [*assets, zip_asset],
                        [*assets, dict(x86, name="other.tar.gz")], [sums, x86, zip_asset, x86],
                        [sums, sums, zip_asset, arm]):
            with patch.dict(self.data, assets=changed), self.assertRaises(Failure):
                brew.published(TAG)
        for asset in assets:
            for field, value in (("name", "linux.zip"), ("state", "starter"), ("size", 0),
                                 ("digest", None), ("digest", "sha512:" + "a" * 64)):
                with self.subTest(asset=asset["name"], field=field), \
                        patch.dict(asset, {field: value}), self.assertRaises(Failure):
                    brew.published(TAG)
        with patch.dict(sums, size=4097), self.assertRaises(Failure):
            brew.published(TAG)
        for field, value in (("name", "linux.zip"), ("state", "starter"), ("size", 0),
                             ("size", archive.MAX_ARCHIVE + 1), ("digest", None),
                             ("browser_download_url", "https://example.invalid/sweep.zip")):
            with self.subTest(field=field), patch.dict(zip_asset, {field: value}), self.assertRaises(Failure):
                brew.published(TAG)

    def test_asset_order_is_harmless_and_every_asset_is_pinned(self):
        release = brew.published(TAG)
        self.assertEqual(release.digest, self.digest)
        self.assertEqual(list(release.pins), archive.asset_names(VERSION))
        for assets in itertools.permutations(self.data["assets"]):
            with patch.dict(self.data, assets=list(assets)):
                self.assertEqual(brew.published(TAG), release)
        proof = release.proof(SOURCE)
        for asset in self.data["assets"]:
            for field, value in (("id", 99), ("size", 7), ("digest", "sha256:" + "0" * 64)):
                with self.subTest(asset=asset["name"], field=field), \
                        patch.dict(asset, {field: value}):
                    self.assertNotEqual(brew.published(TAG).proof(SOURCE), proof)

    def test_formula_bytes_stay_the_same_for_a_version_and_digest(self):
        # Merged formulas are compared with this output. A change here makes
        # every published version look modified.
        self.assertEqual(sha256(brew.formula(VERSION, "ab" * 32)), GOLDEN)

    def test_manifest_rows_match_the_digest_of_each_asset(self):
        for file in self.linux:
            with self.subTest(changed=file.name):
                self.package()
                # GitHub received other bytes than the ones SHA256SUMS lists.
                with patch.dict(self.asset(file), digest="sha256:" + "0" * 64):
                    release = brew.published(TAG)
                with self.assertRaisesRegex(Failure, "differs from GitHub's digests"):
                    brew.verify(self.zip.parent, release)
        self.package()
        brew.verify(self.zip.parent, brew.published(TAG))

    def test_corruption_and_checksum_contract(self):
        release = brew.published(TAG)
        text = self.sums.read_bytes()
        rows = text.splitlines(keepends=True)
        self.zip.write_bytes(b"changed")
        with self.assertRaisesRegex(Failure, "asset mismatch"):
            brew.verify(self.zip.parent, release)
        self.package()
        self.assertIn(self.digest.encode(), rows[0])
        for data in (text * 2, text[:-1], text.replace(b"sweep", b"other"), rows[0],
                     b"".join(rows[1:]), b"".join(reversed(rows))):
            self.sums.write_bytes(data)
            self.pin()
            with self.assertRaisesRegex(Failure, "checksum"):
                brew.verify(self.zip.parent, brew.published(TAG))
        # Rows of other archives cannot vouch for the ZIP.
        for data in (text.replace(self.digest.encode(), b"0" * 64),
                     text.replace(self.digest.encode(), rows[1][:64])):
            self.sums.write_bytes(data)
            self.pin()
            with self.assertRaises(Failure):
                brew.verify(self.zip.parent, brew.published(TAG))
            with self.assertRaisesRegex(Failure, "checksum mismatch"):
                brew.inspect_package(self.zip.parent, VERSION)

    def test_even_matching_digests_require_the_qualified_layout(self):
        wrong = f"Built from commit {'0' * 40}.\n".encode()
        for name, data in (("sweep", b"other platform"), ("INSTALL.txt", wrong),
                           ("INSTALL.txt", wrong + self.payload["INSTALL.txt"]),
                           ("THIRD-PARTY-NOTICES.txt", b"unresolved\n")):
            with self.subTest(name=name), patch.dict(self.payload, {name: data}):
                self.package()
                with self.assertRaises(Failure):
                    brew.verify(self.zip.parent, brew.published(TAG))


if __name__ == "__main__":
    unittest.main()
