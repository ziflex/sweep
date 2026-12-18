#!/usr/bin/env python3
"""Portable controls for the release byte check. No native execution."""

from contextlib import redirect_stderr, redirect_stdout
import io
import os
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import release_candidate as candidate


class Checker(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.binary = Path(temp.name) / "fixture"
        self.root = Path(temp.name) / "synthetic-build-root"
        # Just the fields inspected by the checker. Never execute this fixture.
        self.header = bytes.fromhex("cffaedfe0c0000010000000002000000") + bytes(16)

    def check(self, success):
        log = io.StringIO()
        with patch.object(sys, "argv", ["check", "--check", str(self.binary),
                                        "--prefix", str(self.root)]):
            with redirect_stdout(log), redirect_stderr(log):
                self.assertEqual(candidate.main(), 0 if success else 1)
        self.assertNotIn(str(self.binary.parent), log.getvalue())
        self.assertNotIn("synthetic-build-root", log.getvalue())
        return log.getvalue()

    def test_raw_bytes(self):
        self.binary.write_bytes(self.header + b"\xff\x00safe")
        self.assertIn("SHA-256", self.check(True))
        self.binary.write_bytes(self.header + b"\xff\x00" + os.fsencode(self.root) + b"/file\x00")
        self.assertIn("embedded paths", self.check(False))
        self.binary.write_bytes(self.header + b"sweep-candidate-cargo/registry")
        self.assertIn("synthetic prefix", self.check(False))

    def test_aliases(self):
        self.root.symlink_to("resolved", target_is_directory=True)
        self.binary.write_bytes(self.header + os.fsencode(self.root.resolve()) + b"/source")
        self.assertIn("embedded paths", self.check(False))
        self.root = Path("/private/tmp/synthetic-build-root")
        self.binary.write_bytes(self.header + b"/tmp/synthetic-build-root/lib")
        self.assertIn("embedded paths", self.check(False))

    def test_missing_unreadable_and_invalid(self):
        self.assertIn("binary input", self.check(False))
        self.binary.write_bytes(self.header)
        with patch.object(Path, "read_bytes", side_effect=PermissionError):
            self.assertIn("binary input", self.check(False))
        self.binary.write_bytes(b"plain text")
        self.assertIn("arm64 Mach-O", self.check(False))

    def test_system_working_directory_is_not_a_build_root(self):
        # The executable embeds system paths. Checking from one must pass.
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir("/")
        self.binary.write_bytes(self.header + b"/tmp\x00/usr/local\x00/opt/homebrew\x00")
        with patch.dict(os.environ, {"PWD": "/"}):
            self.assertIn("SHA-256", self.check(True))


class NoticePins(unittest.TestCase):
    """Exercise both callers through coverage without building or running Cargo."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "Cargo.toml").write_text('[package]\nversion = "0.1.0"\n')
        (self.root / "Cargo.lock").write_text('[[package]]\nname = "sweep"\nversion = "0.1.0"\n')
        (self.root / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "1.100.1"\n')
        (self.root / "notice.html").write_text("<p>Standard library notice</p>\n")
        (self.root / "packaging").mkdir()
        self.enterContext(patch.object(candidate, "ROOT", self.root))
        self.enterContext(patch.object(candidate, "dependency_graph",
                                       return_value=(set(), set(), {}, {})))
        self.enterContext(redirect_stdout(io.StringIO()))

    def inventory(self, pin):
        (self.root / "packaging/third-party.toml").write_text(
            f'[rust-std]\ntoolchain = "{pin}"\nnotice = "notice.html"\n')

    def test_check_notices_uses_repository_pin(self):
        self.enterContext(patch.object(sys, "argv", ["release_candidate", "--check-notices"]))
        self.enterContext(patch.object(candidate, "run", return_value=os.fsencode(self.root)))
        self.inventory("1.100.1")
        self.assertEqual(candidate.main(), 0)
        self.inventory("1.99.0")
        with redirect_stderr(io.StringIO()) as errors:
            self.assertEqual(candidate.main(), 1)
        self.assertIn("notice toolchain", errors.getvalue())

    def test_coverage_can_succeed_with_an_open_obligation(self):
        self.inventory("1.100.1")
        with (self.root / "Cargo.lock").open("a") as lock:
            lock.write('[[package]]\nname = "gamma"\nversion = "1.0.0"\n'
                       'source = "registry+https://example.invalid"\n')
        with (self.root / "packaging/third-party.toml").open("a") as inventory:
            inventory.write('[[packages]]\nname = "gamma"\nversion = "1.0.0"\n'
                            'license = "MIT"\nrole = "linked"\nfiles = []\nunresolved = "family"\n'
                            '[obligations.family]\nsummary = "Missing notice"\n'
                            'source = "https://example.invalid"\nfallback = "MIT"\n')
        licenses = self.root / "share/doc/rust/licenses"
        licenses.mkdir(parents=True)
        (licenses / "MIT.txt").write_text("Synthetic fallback\n")
        key = ("gamma", "1.0.0")
        graph = ({key}, {key}, {key: {"license": "MIT", "files": []}}, {})
        self.enterContext(patch.object(candidate, "dependency_graph", return_value=graph))
        self.enterContext(patch.object(sys, "argv", ["release_candidate", "--check-notices"]))
        self.enterContext(patch.object(candidate, "run", return_value=os.fsencode(self.root)))
        with redirect_stdout(io.StringIO()) as out:
            self.assertEqual(candidate.main(), 0)
        self.assertIn("open notice obligations: 1", out.getvalue())
        self.assertIn("(family); they block distribution", out.getvalue())

    def test_package_uses_exported_build_pin(self):
        # Deliberately different from the checkout pin.
        build = SimpleNamespace(src=self.root, home=self.root, tmp=self.root, cache=self.root,
                                version="0.1.0", cargo=[], env={}, pin="1.99.0",
                                roots={"sysroot": self.root})
        self.enterContext(patch.object(candidate, "prepare", return_value=build))
        self.enterContext(patch.object(candidate, "platform_evidence", return_value={
            "Build host": "synthetic", "SDK": "test", "Mach-O": "test"}))
        self.enterContext(patch.object(candidate.archive, "render_notices",
                                       side_effect=candidate.Failure("reached rendering")))
        self.inventory("1.99.0")
        with self.assertRaisesRegex(candidate.Failure, "^reached rendering$"):
            candidate.package(self.root, self.root / "out")
        self.inventory("1.100.1")
        with self.assertRaisesRegex(candidate.Failure, "^notice toolchain$"):
            candidate.package(self.root, self.root / "out")


if __name__ == "__main__":
    unittest.main()
