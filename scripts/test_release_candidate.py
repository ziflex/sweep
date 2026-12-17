#!/usr/bin/env python3
"""Portable controls for the release byte check. No native execution."""

from contextlib import ExitStack, redirect_stderr, redirect_stdout
import io
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import release_candidate as candidate
from release_archive import Failure, sha256, sums_text

REVISION = "0123456789abcdef" * 2 + "01234567"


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
        self.rollback = self.enterContext(ExitStack())

    def inventory(self, pin):
        (self.root / "packaging/third-party.toml").write_text(
            f'[rust-std]\ntoolchain = "{pin}"\nnotice = "notice.html"\n')

    def build(self, pin, signing=candidate.AD_HOC):
        """Stand in for the native build and evidence steps of package()."""
        build = SimpleNamespace(src=self.root, home=self.root, tmp=self.root, cache=self.root,
                                version="0.1.0", sha=REVISION, cargo=[], env={}, pin=pin,
                                roots={"sysroot": self.root})
        self.enterContext(patch.object(candidate, "prepare", return_value=build))
        self.enterContext(patch.object(candidate, "platform_evidence", return_value=(signing, {
            "Build host": "synthetic", "SDK": "test", "Mach-O": "test"})))

    def open_obligation(self):
        """A build-time crate without license files: --check-notices still passes."""
        self.inventory("1.100.1")
        with (self.root / "Cargo.lock").open("a") as lock:
            lock.write('[[package]]\nname = "gamma"\nversion = "1.0.0"\n'
                       'source = "registry+https://example.invalid"\n')
        with (self.root / "packaging/third-party.toml").open("a") as inventory:
            inventory.write('[[packages]]\nname = "gamma"\nversion = "1.0.0"\n'
                            'license = "MIT"\nrole = "build-time"\nfiles = []\n'
                            'unresolved = "family"\n'
                            '[obligations.family]\nsummary = "Missing notice"\n'
                            'source = "https://example.invalid"\nfallback = "MIT"\n')
        licenses = self.root / "share/doc/rust/licenses"
        licenses.mkdir(parents=True)
        (licenses / "MIT.txt").write_text("Synthetic fallback\n")
        (self.root / "packaging/INSTALL.txt.in").write_text("Sweep @VERSION@\n")
        key = ("gamma", "1.0.0")
        self.enterContext(patch.object(candidate, "dependency_graph", return_value=(
            {key}, set(), {key: {"license": "MIT", "files": []}}, {})))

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
        self.build("1.99.0")
        self.enterContext(patch.object(candidate.archive, "render_notices",
                                       side_effect=candidate.Failure("reached rendering")))
        self.inventory("1.99.0")
        with self.assertRaisesRegex(candidate.Failure, "^reached rendering$"):
            candidate.package(self.root, self.root / "out", self.rollback)
        self.inventory("1.100.1")
        with self.assertRaisesRegex(candidate.Failure, "^notice toolchain$"):
            candidate.package(self.root, self.root / "out", self.rollback)

    def test_release_refuses_open_obligations_that_check_notices_accepts(self):
        self.open_obligation()
        self.enterContext(patch.object(sys, "argv", ["release_candidate", "--check-notices"]))
        self.enterContext(patch.object(candidate, "run", return_value=os.fsencode(self.root)))
        with redirect_stdout(io.StringIO()) as out:
            self.assertEqual(candidate.main(), 0)
        self.assertIn("open notice obligations: 1", out.getvalue())
        self.build("1.100.1")
        dest = self.root / "candidate"
        with self.assertRaisesRegex(Failure, r"^open notice obligations \(1\)$"):
            candidate.package(self.root, dest, self.rollback, release=True)
        self.assertFalse(os.path.lexists(self.root / "stage"))
        # The private rehearsal still reports the entry and continues to staging.
        with patch.object(candidate.archive, "render_guide",
                          side_effect=Failure("reached staging")) as guide:
            with self.assertRaisesRegex(Failure, "^reached staging$"):
                candidate.package(self.root, dest, self.rollback)
        self.assertEqual(guide.call_args.args[1:], ("0.1.0", REVISION))
        self.assertFalse(os.path.lexists(dest))

    def test_release_requires_the_ad_hoc_signature(self):
        self.inventory("1.100.1")
        self.build("1.100.1", signing=("?", "ABCDE12345"))
        self.enterContext(patch.object(candidate.archive, "render_notices",
                                       side_effect=Failure("reached rendering")))
        with self.assertRaisesRegex(Failure, "^ad hoc signature$"):
            candidate.package(self.root, self.root / "out", self.rollback, release=True)
        with self.assertRaisesRegex(Failure, "^reached rendering$"):
            candidate.package(self.root, self.root / "out", self.rollback)
        self.assertFalse(os.path.lexists(self.root / "out"))


class Publish(unittest.TestCase):
    """Final output layout and failure paths. Python stands in for shasum."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        built = self.temp / "out"
        built.mkdir()
        self.zip = built / "sweep-9.8.7-aarch64-apple-darwin.zip"
        self.zip.write_bytes(b"PK synthetic archive bytes")
        self.digest = sha256(self.zip.read_bytes())
        self.sums = built / "SHA256SUMS"
        self.sums.write_text(sums_text(self.digest, self.zip.name))
        self.symbols = self.temp / "sweep.dSYM"
        (self.symbols / "Contents/Resources/DWARF").mkdir(parents=True)
        (self.symbols / "Contents/Resources/DWARF/sweep").write_bytes(b"synthetic symbols")
        self.dest = self.temp / "candidate"
        self.gated, self.checked = [], []
        for name in ("run", "Popen", "call", "check_call", "check_output"):
            self.enterContext(patch.object(subprocess, name,
                                           side_effect=AssertionError("no process")))
        self.enterContext(patch.object(candidate, "run", self.shasum))

    def shasum(self, category, *args, cwd=None, env=None, data=None):
        self.assertEqual(args, ("/usr/bin/shasum", "-a", "256", "-c", "SHA256SUMS"))
        self.checked.append(cwd)
        digest, name = (cwd / "SHA256SUMS").read_text().rstrip("\n").split("  ")
        candidate.require(sha256((cwd / name).read_bytes()) == digest, category)
        return f"{name}: OK\n".encode()

    def gate(self, path):
        self.gated.append(path)

    def package(self, lab, dest, rollback, release, gate=None):
        report = "synthetic report\n"
        candidate.publish(dest, rollback, self.zip, self.sums, self.symbols, report,
                          self.digest, {}, gate or self.gate, release)
        return report, self.zip.name

    def publish(self, release, gate=None):
        with ExitStack() as rollback:
            self.package(self.temp, self.dest, rollback, release, gate)
            rollback.pop_all()

    def command(self, release, *, console=None, cleanup=None, package=None):
        args = ["release_candidate", "--package", str(self.dest)]
        if release:
            args.append("--unsigned-release")
        with (patch.object(sys, "argv", args), patch.object(os, "umask"),
              patch.object(os, "geteuid", return_value=501),
              patch.object(tempfile, "TemporaryDirectory") as lab,
              patch.object(candidate, "package", package or self.package),
              redirect_stdout(console or io.StringIO()) as out,
              redirect_stderr(io.StringIO()) as err):
            lab.return_value.__enter__.return_value = self.temp
            lab.return_value.__exit__.side_effect = cleanup
            status = candidate.main()
        self.assertNotIn(str(self.temp), out.getvalue() + err.getvalue())
        return status, out.getvalue(), err.getvalue()

    def listing(self, directory):
        return sorted(os.listdir(directory))

    def assert_nothing_published(self):
        self.assertFalse(os.path.lexists(self.dest))

    def test_private_rehearsal_is_the_default(self):
        status, out, err = self.command(False)
        self.assertEqual((status, err), (0, ""))
        self.assertIn("published private rehearsal output", out)
        self.assertEqual(self.listing(self.dest),
                         sorted([self.zip.name, "SHA256SUMS", "symbols", candidate.REPORT]))
        self.assertFalse(os.path.lexists(self.dest / candidate.ASSETS))
        self.assertEqual(self.gated, [self.dest / self.zip.name])
        self.assertEqual(self.checked, [self.dest])

    def test_release_writes_exactly_two_assets(self):
        status, out, err = self.command(True)
        self.assertEqual((status, err), (0, ""))
        self.assertIn("published private unsigned release candidate", out)
        assets = self.dest / candidate.ASSETS
        self.assertEqual(self.listing(self.dest),
                         sorted([candidate.ASSETS, "symbols", candidate.RELEASE_REPORT]))
        self.assertEqual(self.listing(assets), sorted([self.zip.name, "SHA256SUMS"]))
        self.assertEqual((assets / self.zip.name).read_bytes(), self.zip.read_bytes())
        self.assertEqual((assets / "SHA256SUMS").read_text(),
                         f"{self.digest}  {self.zip.name}\n")
        self.assertEqual(stat.S_IMODE(os.stat(self.dest).st_mode), 0o700)
        self.assertEqual(self.gated, [assets / self.zip.name])
        self.assertEqual(self.checked, [assets])
        self.assertEqual((self.dest / candidate.RELEASE_REPORT).read_text(),
                         "synthetic report\n")

    def test_release_report_and_rehearsal_label_differ(self):
        b = SimpleNamespace(digest="ab" * 32)
        args = (b, {"Source": "synthetic"}, self.zip.name, 1, self.digest, [])
        rehearsal = candidate.package_report(*args)
        release = candidate.package_report(*args, release=True)
        self.assertTrue(rehearsal.startswith("LOCAL REHEARSAL - NOT FOR DISTRIBUTION\n"))
        self.assertIn("--unsigned-release", rehearsal)
        self.assertTrue(release.startswith("UNSIGNED RELEASE CANDIDATE - PRIVATE PENDING"))
        self.assertNotIn("NOT FOR DISTRIBUTION", release)
        self.assertIn("Open notice obligations (block distribution): 0", release)

    def test_tampered_assets_are_refused(self):
        write = candidate.write_new
        substitute = b"PK substituted archive"
        for case, change in (
            ("damaged", lambda name, data: data + b"x" if name == self.zip.name else data),
            ("substituted with a recomputed checksum", lambda name, data: (
                substitute if name == self.zip.name
                else sums_text(sha256(substitute), self.zip.name).encode()
                if name == "SHA256SUMS" else data)),
        ):
            with self.subTest(case=case), patch.object(
                    candidate, "write_new", lambda path, data: write(path, change(path.name, data))):
                with self.assertRaises(Failure) as caught:
                    self.publish(True)
                self.assertIn(str(caught.exception), ("checksum mismatch", "published archive digest"))
                self.assert_nothing_published()

    def test_late_failures_leave_no_assets(self):
        def stray(path):
            (path.parent / ".DS_Store").write_bytes(b"x")

        def refuse(path):
            raise Failure("archive integrity")

        def linked(path):
            # Same bytes, but no longer the file this run wrote.
            copy = self.temp / "elsewhere.zip"
            copy.write_bytes(path.read_bytes())
            path.unlink()
            path.symlink_to(copy)

        cases = {
            "archive gate": dict(gate=refuse),
            "unexpected entry": dict(gate=stray),
            "linked asset": dict(gate=linked),
        }
        for case, kwargs in cases.items():
            with self.subTest(case=case):
                with self.assertRaises(Failure):
                    self.publish(True, **kwargs)
                self.assert_nothing_published()
        with self.subTest(case="checksum tool"), patch.object(
                candidate, "run", side_effect=Failure("checksum tool")):
            with self.assertRaisesRegex(Failure, "^checksum tool$"):
                self.publish(True)
            self.assert_nothing_published()
        write = candidate.write_new

        def report_fails(path, data):
            if path.name == candidate.RELEASE_REPORT:
                raise OSError("disk full")
            write(path, data)

        with self.subTest(case="report"), patch.object(candidate, "write_new", report_fails):
            with self.assertRaises(OSError):
                self.publish(True)
            self.assert_nothing_published()

    def test_command_rolls_back_after_publication(self):
        for release in (False, True):
            for failure in ("write", "flush", "lab cleanup"):
                with self.subTest(release=release, failure=failure):
                    console = io.StringIO()
                    cleanup = None
                    if failure == "lab cleanup":
                        cleanup = OSError(str(self.temp))
                    else:
                        self.enterContext(patch.object(console, failure,
                                                       side_effect=BrokenPipeError()))
                    status, out, err = self.command(release, console=console, cleanup=cleanup)
                    self.assertEqual(status, 1)
                    self.assertIn("FAIL", err)
                    if failure == "lab cleanup":
                        self.assertEqual(out, "")
                    self.assert_nothing_published()
        self.assertEqual(len(self.checked), 6)

    def test_initial_stat_failure_removes_empty_destination(self):
        with patch.object(Path, "lstat", side_effect=OSError()):
            with self.assertRaises(OSError):
                self.publish(True)
        self.assert_nothing_published()

    def test_command_reports_failed_rollback(self):
        with patch.object(candidate.shutil, "rmtree", side_effect=PermissionError(str(self.dest))):
            status, out, err = self.command(True, cleanup=OSError())
        self.assertEqual((status, out), (1, ""))
        self.assertIn("FAIL · package rollback failed", err)

    def test_destination_claimed_during_build_survives(self):
        def occupied(*args):
            self.dest.mkdir()
            (self.dest / "keep").write_text("keep")
            return self.package(*args)

        status, out, err = self.command(True, package=occupied)
        self.assertEqual((status, out), (1, ""))
        self.assertIn("FAIL", err)
        self.assertEqual(self.listing(self.dest), ["keep"])
        self.assertEqual((self.dest / "keep").read_text(), "keep")

    def test_replacement_survives_rollback(self):
        def replace(*args):
            self.dest.rename(self.temp / "moved")
            self.dest.mkdir()
            (self.dest / "keep").write_text("keep")
            raise OSError()

        status, out, err = self.command(True, cleanup=replace)
        self.assertEqual((status, out), (1, ""))
        self.assertIn("package rollback failed · output directory changed", err)
        self.assertEqual((self.dest / "keep").read_text(), "keep")

    def test_files_are_created_never_replaced(self):
        target = self.temp / "existing"
        target.write_bytes(b"keep")
        link = self.temp / "link"
        link.symlink_to(target)
        for path in (target, link):
            with self.subTest(path=path.name), self.assertRaises(FileExistsError):
                candidate.write_new(path, b"replacement")
        self.assertEqual(target.read_bytes(), b"keep")
        self.assertTrue(link.is_symlink())

    def test_existing_destination_is_never_touched(self):
        self.dest.mkdir()
        (self.dest / "keep").write_bytes(b"keep")
        for release in (False, True):
            with self.subTest(release=release), self.assertRaises(FileExistsError):
                self.publish(release)
            self.assertEqual(self.listing(self.dest), ["keep"])
            self.assertEqual((self.dest / "keep").read_bytes(), b"keep")
        self.assertEqual(self.checked, [])


class Arguments(unittest.TestCase):
    """Refusals that must happen before anything is built."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        self.enterContext(patch.object(candidate, "prepare",
                                       side_effect=AssertionError("built")))

    def main(self, *args):
        log = io.StringIO()
        with patch.object(sys, "argv", ["release_candidate", *args]):
            with redirect_stdout(log), redirect_stderr(log):
                code = candidate.main()
        self.assertNotIn(str(self.temp), log.getvalue())
        return code, log.getvalue()

    def test_unsigned_release_requires_package(self):
        for args in ((), ("--output", str(self.temp / "out")), ("--check-notices",),
                     ("--check", str(self.temp / "sweep"))):
            with self.subTest(args=args):
                code, log = self.main(*args, "--unsigned-release")
                self.assertEqual(code, 1)
                self.assertIn("FAIL · unsigned release requires --package", log)
        self.assertEqual(os.listdir(self.temp), [])

    def test_occupied_output_is_refused_before_building(self):
        (self.temp / "elsewhere").mkdir()
        setups = {
            "directory": lambda p: (p.mkdir(), (p / "assets").mkdir()),
            "file": lambda p: p.write_bytes(b"existing"),
            "link": lambda p: p.symlink_to("elsewhere", target_is_directory=True),
            "dangling": lambda p: p.symlink_to("missing"),
        }
        for name, setup in setups.items():
            path = self.temp / name
            setup(path)
            before = candidate.snapshot(self.temp)
            for extra in ((), ("--unsigned-release",)):
                with self.subTest(kind=name, extra=extra):
                    code, log = self.main("--package", str(path), *extra)
                    self.assertEqual(code, 1)
                    self.assertIn("FAIL · output exists", log)
                    self.assertEqual(candidate.snapshot(self.temp), before)


if __name__ == "__main__":
    unittest.main()
