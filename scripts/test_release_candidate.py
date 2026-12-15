#!/usr/bin/env python3
"""Portable controls for the release byte check. No native execution."""

from contextlib import redirect_stderr, redirect_stdout
import io
import os
from pathlib import Path
import sys
import tempfile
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


if __name__ == "__main__":
    unittest.main()
