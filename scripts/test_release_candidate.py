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

import release_archive as archive
import release_candidate as candidate
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, RECORD, SUMS, Failure, sha256
from test_release_linux import elf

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

    def test_linux_executables(self):
        for target, label in ((LINUX_X86_64, "x86-64 ELF"), (LINUX_ARM64, "arm64 ELF")):
            with self.subTest(target=target.triple):
                raw = elf(target)
                self.binary.write_bytes(raw)
                self.assertIn(f"{label} · paths clear · SHA-256 {sha256(raw)}", self.check(True))
                self.binary.write_bytes(raw + os.fsencode(self.root))
                self.assertIn("embedded paths", self.check(False))
                # Another platform's build is never accepted for this one.
                with self.assertRaises(Failure):
                    candidate.verify(self.binary, {}, MACOS)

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
        (self.root / "Cargo.lock").write_text('[[package]]\nname = "sweep-disk"\nversion = "0.1.0"\n')
        (self.root / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "1.100.1"\n')
        (self.root / "notice.html").write_text("<p>Standard library notice</p>\n")
        (self.root / "packaging").mkdir()
        for name in ("glibc-startup.txt", "LGPL-2.1.txt"):
            (self.root / "packaging" / name).write_text(f"Terms in {name}\n")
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
        self.host = candidate.MacOS()
        build = SimpleNamespace(host=self.host, target=MACOS, src=self.root, home=self.root,
                                tmp=self.root, cache=self.root, version="0.1.0", sha=REVISION,
                                cargo=[], env={}, pin=pin, roots={"sysroot": self.root})
        self.enterContext(patch.object(candidate, "prepare", return_value=build))
        self.enterContext(patch.object(candidate, "source_evidence", return_value={}))
        self.enterContext(patch.object(candidate, "platform_evidence", return_value=(signing, {
            "Build host": "synthetic", "SDK": "test", "Mach-O": "test"})))

    def package(self, dest=None):
        candidate.package(self.host, self.root, dest or self.root / "out", self.rollback)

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
        for target in archive.TARGETS:
            self.assertIn(f"{target.triple}: open notice obligations: 1", out.getvalue())
        self.assertIn("(family); they block distribution", out.getvalue())

    def test_check_notices_covers_every_released_target(self):
        """A crate that only some targets use needs exactly those targets."""
        key = ("gamma", "1.0.0")
        self.inventory("1.100.1")
        with (self.root / "Cargo.lock").open("a") as lock:
            lock.write('[[package]]\nname = "gamma"\nversion = "1.0.0"\n'
                       'source = "registry+https://example.invalid"\n')
        inventory = self.root / "packaging/third-party.toml"
        text = inventory.read_text() + (
            '[[packages]]\nname = "gamma"\nversion = "1.0.0"\nlicense = "MIT"\n'
            'role = "linked"\nfiles = ["LICENSE"]\n')
        details = {key: {"license": "MIT", "files": ["LICENSE"], "texts": {"LICENSE": b"MIT\n"}}}

        def graph(cargo, cwd, env, target):
            return (set(), set(), {}, {}) if target == MACOS else ({key}, {key}, details, {})

        self.enterContext(patch.object(candidate, "dependency_graph", graph))
        self.enterContext(patch.object(sys, "argv", ["release_candidate", "--check-notices"]))
        self.enterContext(patch.object(candidate, "run", return_value=os.fsencode(self.root)))
        linux = [LINUX_ARM64.triple, LINUX_X86_64.triple]
        for targets, status in ((None, 1), (linux[:1], 1), ([MACOS.triple, *linux], 1),
                                (linux, 0)):
            with self.subTest(targets=targets):
                inventory.write_text(text + (f"targets = {targets}\n" if targets else ""))
                with redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()):
                    self.assertEqual(candidate.main(), status)
        self.assertIn(f"{LINUX_X86_64.triple}: notices cover 1 crates (1 linked", out.getvalue())
        self.assertIn(f"{MACOS.triple}: notices cover 0 crates", out.getvalue())

    def test_linux_packages_need_the_startup_notice(self):
        self.inventory("1.100.1")
        render = lambda target: candidate.notices(  # noqa: E731
            archive.load_inventory((self.root / "packaging/third-party.toml").read_text()), target,
            set(), set(), {}, self.root, "0.1.0", "ab" * 32, pin="1.100.1",
            packaging=self.root / "packaging")[1]
        for target in archive.TARGETS:
            self.assertEqual("Terms in glibc-startup.txt\n\nTerms in LGPL-2.1.txt\n"
                             in render(target), target != MACOS)
        (self.root / "packaging/LGPL-2.1.txt").unlink()
        render(MACOS)
        with self.assertRaisesRegex(Failure, "^toolchain or startup notice$"):
            render(LINUX_ARM64)

    def test_package_uses_exported_build_pin(self):
        # Deliberately different from the checkout pin.
        self.build("1.99.0")
        self.enterContext(patch.object(candidate.archive, "render_notices",
                                       side_effect=candidate.Failure("reached rendering")))
        self.inventory("1.99.0")
        with self.assertRaisesRegex(candidate.Failure, "^reached rendering$"):
            self.package()
        self.inventory("1.100.1")
        with self.assertRaisesRegex(candidate.Failure, "^notice toolchain$"):
            self.package()

    def test_package_refuses_open_obligations_that_check_notices_accepts(self):
        self.open_obligation()
        self.enterContext(patch.object(sys, "argv", ["release_candidate", "--check-notices"]))
        self.enterContext(patch.object(candidate, "run", return_value=os.fsencode(self.root)))
        with redirect_stdout(io.StringIO()) as out:
            self.assertEqual(candidate.main(), 0)
        self.assertIn("open notice obligations: 1", out.getvalue())
        self.build("1.100.1")
        dest = self.root / "candidate"
        with self.assertRaisesRegex(Failure, r"^open notice obligations \(1\)$"):
            self.package(dest)
        self.assertFalse(os.path.lexists(self.root / "stage"))
        self.assertFalse(os.path.lexists(dest))

    def test_package_checks_rendered_obligations_even_with_clean_inventory(self):
        self.inventory("1.100.1")
        self.build("1.100.1")
        with patch.object(candidate.archive, "render_notices", return_value="missing section"):
            with self.assertRaisesRegex(Failure, "^open notice obligations$"):
                self.package()
        self.assertFalse(os.path.lexists(self.root / "stage"))

    def test_package_requires_the_ad_hoc_signature(self):
        self.inventory("1.100.1")
        for signing in (("?", "not set"), ("adhoc", "ABCDE12345")):
            with self.subTest(signing=signing):
                self.build("1.100.1", signing=signing)
                with self.assertRaisesRegex(Failure, "^ad hoc signature$"):
                    self.package()
        self.assertFalse(os.path.lexists(self.root / "out"))

    def test_package_uses_the_exported_revision_in_the_guide(self):
        self.inventory("1.100.1")
        self.build("1.100.1")
        (self.root / "packaging/INSTALL.txt.in").write_text("Sweep @VERSION@ at @REVISION@\n")
        with patch.object(candidate.archive, "guide_steps", side_effect=Failure("guide")) as steps:
            with self.assertRaisesRegex(Failure, "^guide$"):
                self.package()
        steps.assert_called_once_with(f"Sweep 0.1.0 at {REVISION}\n", "0.1.0", MACOS)


class Refusals(unittest.TestCase):
    def test_every_case_breaks_only_the_selected_row(self):
        digests = {name: sha256(name.encode()) for name in archive.archive_names("9.8.7")}
        text = archive.sums_text(digests)
        for name in digests:
            cases = candidate.refusals(text, name)
            self.assertEqual(len(set(cases.values()) | {text}), len(cases) + 1)
            for case, changed in cases.items():
                good = f"{digests[name]}  {name}\n"
                with self.subTest(name=name, case=case):
                    if case in ("conflicting row", "binary duplicate", "conflicting binary row"):
                        self.assertEqual(changed.count(good), 1)
                    else:
                        self.assertNotEqual(changed.count(good), 1)
                    if case != "empty file":
                        for other in digests.keys() - {name}:
                            self.assertIn(f"{digests[other]}  {other}\n", changed)


class Container(unittest.TestCase):
    """The commands that isolate the Linux build and its clean userland."""

    def test_no_network_privileges_or_host_files_beyond_the_named_ones(self):
        lab, sysroot = Path("/srv/lab"), Path("/srv/toolchain")
        command = candidate.container("image@sha256:x", "cargo", "build", writable=[lab],
                                      readable=[sysroot], cwd=lab, env={"HOME": "/srv/lab/home"})
        options, inner = command[:command.index("image@sha256:x")], command[-2:]
        self.assertEqual(command[:2], ("docker", "run"))
        self.assertEqual(inner, ("cargo", "build"))
        for option in ("--network=none", "--read-only", "--cap-drop=ALL", "--pull=never",
                       "--security-opt=no-new-privileges", f"--user={os.getuid()}:{os.getgid()}",
                       "--env=HOME=/srv/lab/home"):
            self.assertIn(option, options)
        self.assertEqual([o for o in options if o.startswith("--volume")],
                         ["--volume=/srv/lab:/srv/lab", "--volume=/srv/toolchain:/srv/toolchain:ro"])
        self.assertNotIn("--privileged", options)

    def test_images_are_pinned_by_digest(self):
        for image in (candidate.BUILD_IMAGE, candidate.BASELINE_IMAGE):
            self.assertRegex(image, r"^[a-z-]+:22\.04@sha256:[0-9a-f]{64}$")

    def test_native_linux_host_requirements(self):
        host = candidate.Linux(LINUX_X86_64)
        pulls = []
        with (patch.object(candidate.platform, "system", return_value="Linux"),
              patch.object(candidate.platform, "machine", return_value="x86_64") as machine,
              # Model resolved Linux paths. On Darwin /tmp and /var link into /private.
              patch.object(Path, "resolve", lambda path: path),
              patch.object(os, "geteuid", return_value=1000) as user,
              patch.object(candidate, "run", lambda *args: pulls.append(args[-1]))):
            host.labs = "/srv/runner/temp"
            host.start()
            self.assertEqual(pulls, [candidate.BUILD_IMAGE, candidate.BASELINE_IMAGE])
            for labs in ("/tmp", "/var/tmp/runner"):
                host.labs = labs
                with self.assertRaisesRegex(Failure, "^TMPDIR outside /tmp$"):
                    host.start()
            host.labs = "/srv/runner/temp"
            user.return_value = 0
            with self.assertRaisesRegex(Failure, "^ordinary account$"):
                host.start()
            user.return_value = 1000
            machine.return_value = "aarch64"
            with self.assertRaisesRegex(Failure, "^native linux/x86_64 host$"):
                host.start()
            self.assertEqual(candidate.native_host().target, LINUX_ARM64)
        self.assertEqual(len(pulls), 2)

    def test_linux_rejects_a_temporary_directory_through_an_alias(self):
        host = candidate.Linux(LINUX_X86_64)
        host.labs = "/srv/runner/alias"
        with (patch.object(candidate.platform, "system", return_value="Linux"),
              patch.object(candidate.platform, "machine", return_value="x86_64"),
              patch.object(os, "geteuid", return_value=1000),
              patch.object(Path, "resolve", return_value=Path("/tmp/runner")),
              patch.object(candidate, "run") as run):
            with self.assertRaisesRegex(Failure, "^TMPDIR outside /tmp$"):
                host.start()
            run.assert_not_called()

    def test_smoke_requires_the_executed_case(self):
        host = candidate.Linux(LINUX_X86_64)
        build = SimpleNamespace(cargo=["cargo"], src=Path("."), env={}, roots={"home": Path(".")})
        passed = (b"Landlock ABI 6: the release binary removed the marked entries; kept\n"
                  b"test release_smoke ... ok\n")
        for log, ok in ((passed, True), (b"test result: ok. 0 passed\n", False),
                        (b"skipping: no Landlock\ntest release_smoke ... ok\n", False),
                        (passed + b"skipping: another case\n", False)):
            with self.subTest(log=log), patch.object(candidate, "run", return_value=log) as run:
                if ok:
                    host.smoke(build)
                    self.assertEqual(run.call_args.kwargs["env"]["SWEEP_REMOVAL_FIXTURES"],
                                     "required")
                else:
                    with self.assertRaisesRegex(Failure, "^missing PTY pass$"):
                        host.smoke(build)


class Publish(unittest.TestCase):
    """Final output layout and failure paths."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        built = self.temp / "out"
        built.mkdir()
        self.zip = built / "sweep-9.8.7-aarch64-apple-darwin.zip"
        self.zip.write_bytes(b"PK synthetic archive bytes")
        self.digest = sha256(self.zip.read_bytes())
        self.record = b'{"synthetic": "record"}\n'
        self.symbols = self.temp / "sweep.dSYM"
        (self.symbols / "Contents/Resources/DWARF").mkdir(parents=True)
        (self.symbols / "Contents/Resources/DWARF/sweep").write_bytes(b"synthetic symbols")
        self.dest = self.temp / "candidate"
        self.gated = []
        for name in ("run", "Popen", "call", "check_call", "check_output"):
            self.enterContext(patch.object(subprocess, name,
                                           side_effect=AssertionError("no process")))

    def gate(self, path):
        self.gated.append(path)

    def package(self, host, lab, dest, rollback, gate=None):
        candidate.publish(dest, rollback, self.zip, self.digest, self.record,
                          "synthetic report\n", self.symbols, gate or self.gate)
        return self.zip.name

    def publish(self, gate=None):
        with ExitStack() as rollback:
            self.package(None, self.temp, self.dest, rollback, gate)
            rollback.pop_all()

    def command(self, *, console=None, cleanup=None, package=None):
        args = ["release_candidate", "--package", str(self.dest)]
        with (patch.object(sys, "argv", args), patch.object(os, "umask"),
              patch.object(os, "geteuid", return_value=501),
              patch.object(candidate.MacOS, "start"),
              patch.object(candidate, "native_host", candidate.MacOS),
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

    def test_package_identifies_only_the_two_assembly_inputs(self):
        status, out, err = self.command()
        self.assertEqual((status, err), (0, ""))
        self.assertIn(f"{self.zip.name} and {RECORD}", out)
        self.assertIn("local rehearsal output private", out)
        self.assertNotIn("synthetic report", out)
        # A single package has no SHA256SUMS. The release draft writes it.
        self.assertEqual(self.listing(self.dest),
                         sorted([self.zip.name, RECORD, "symbols", candidate.REPORT]))
        self.assertEqual(self.gated, [self.dest / self.zip.name])
        self.assertEqual((self.dest / self.zip.name).read_bytes(), self.zip.read_bytes())
        self.assertEqual((self.dest / RECORD).read_bytes(), self.record)
        self.assertEqual(stat.S_IMODE(os.stat(self.dest).st_mode), 0o700)
        self.assertEqual((self.dest / candidate.REPORT).read_text(),
                         "synthetic report\n")

    def test_package_without_separate_symbols(self):
        self.symbols = None
        self.publish()
        self.assertEqual(self.listing(self.dest),
                         sorted([self.zip.name, RECORD, candidate.REPORT]))

    def test_private_report_names_the_assembly_inputs(self):
        b = SimpleNamespace(digest="ab" * 32)
        report = candidate.package_report(b, {"Source": REVISION}, self.zip.name, 1, self.digest)
        self.assertIn("PRIVATE REPORT", report)
        self.assertIn(f"Release assembly inputs: {self.zip.name} and {RECORD}", report)
        self.assertNotIn(SUMS, report)
        self.assertIn(f"Source: {REVISION}", report)

    def test_tampered_output_is_refused(self):
        write = candidate.write_new
        for name, category in ((self.zip.name, "published archive digest"),
                               (RECORD, "package output")):
            def tampered(path, data, name=name):
                write(path, data + b"x" if path.name == name else data)

            with self.subTest(name=name), patch.object(candidate, "write_new", tampered):
                with self.assertRaisesRegex(Failure, f"^{category}$"):
                    self.publish()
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
                    self.publish(**kwargs)
                self.assert_nothing_published()
        write = candidate.write_new

        def report_fails(path, data):
            if path.name == candidate.REPORT:
                raise OSError("disk full")
            write(path, data)

        with self.subTest(case="report"), patch.object(candidate, "write_new", report_fails):
            with self.assertRaises(OSError):
                self.publish()
            self.assert_nothing_published()

    def test_command_rolls_back_after_publication(self):
        for failure in ("write", "flush", "lab cleanup"):
            with self.subTest(failure=failure):
                console = io.StringIO()
                cleanup = None
                if failure == "lab cleanup":
                    cleanup = OSError(str(self.temp))
                else:
                    self.enterContext(patch.object(console, failure, side_effect=BrokenPipeError()))
                status, out, err = self.command(console=console, cleanup=cleanup)
                self.assertEqual(status, 1)
                self.assertIn("FAIL", err)
                if failure == "lab cleanup":
                    self.assertEqual(out, "")
                self.assert_nothing_published()
        self.assertEqual(len(self.gated), 3)

    def test_initial_stat_failure_removes_empty_destination(self):
        with patch.object(Path, "lstat", side_effect=OSError()):
            with self.assertRaises(OSError):
                self.publish()
        self.assert_nothing_published()

    def test_command_reports_failed_rollback(self):
        with patch.object(candidate.shutil, "rmtree", side_effect=PermissionError(str(self.dest))):
            status, out, err = self.command(cleanup=OSError())
        self.assertEqual((status, out), (1, ""))
        self.assertIn("FAIL · package rollback failed", err)

    def test_destination_claimed_during_build_survives(self):
        def occupied(*args):
            self.dest.mkdir()
            (self.dest / "keep").write_text("keep")
            return self.package(*args)

        status, out, err = self.command(package=occupied)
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

        status, out, err = self.command(cleanup=replace)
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
        with self.assertRaises(FileExistsError):
            self.publish()
        self.assertEqual(self.listing(self.dest), ["keep"])
        self.assertEqual((self.dest / "keep").read_bytes(), b"keep")
        self.assertEqual(self.gated, [])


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

    def test_occupied_output_is_refused_before_building(self):
        (self.temp / "elsewhere").mkdir()
        setups = {
            "directory": lambda p: (p.mkdir(), (p / "keep").mkdir()),
            "file": lambda p: p.write_bytes(b"existing"),
            "link": lambda p: p.symlink_to("elsewhere", target_is_directory=True),
            "dangling": lambda p: p.symlink_to("missing"),
        }
        for name, setup in setups.items():
            path = self.temp / name
            setup(path)
            before = candidate.snapshot(self.temp)
            with self.subTest(kind=name):
                code, log = self.main("--package", str(path))
                self.assertEqual(code, 1)
                self.assertIn("FAIL · output exists", log)
                self.assertEqual(candidate.snapshot(self.temp), before)


if __name__ == "__main__":
    unittest.main()
