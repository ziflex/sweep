#!/usr/bin/env python3
"""Offline release controls. Git may talk only to a disposable file remote."""

import base64
from contextlib import closing
from copy import deepcopy
from http.client import HTTPConnection
import itertools
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest.mock import patch
from urllib.parse import unquote, urlsplit

import draft_smoke
import homebrew_evidence as evidence
import homebrew_formula as recipe
import homebrew_smoke as smoke
import release_archive as archive
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, SUMS, TARGETS, Failure, sha256
import release_draft
import release_homebrew as brew
import release_transfer
from release_homebrew import FORMULA, git
from test_release_archive import REVISION, VERSION

TAG = "v" + VERSION
SOURCE = "a" * 40
GOLDEN = "0a6dc1dd53f448f037273953f047c9bf585548b4d48f61db4bbb910374f01fcd"
ROOT = Path(__file__).resolve().parents[1]
WORKFLOWS = ROOT / ".github/workflows"
DIGESTS = {name: digit * 64 for name, digit in
           zip(archive.archive_names(VERSION), "abc", strict=True)}


class Rehearsal(unittest.TestCase):
    def test_prerelease_checkout_builds_two_committed_stable_fixtures(self):
        for target in TARGETS:
            with self.subTest(target=target.triple):
                self.rehearse(target)

    def rehearse(self, target):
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
            (args[4] / archive.archive_name(version, target)).write_bytes(version.encode())

        with patch.object(smoke, "ROOT", root), patch("subprocess.run", side_effect=record):
            packages = list(smoke.packages(lab, target))
        self.assertEqual(len(packages), 2)
        # The rehearsal checks each archive against a manifest like a release's.
        for directory, version in zip(packages, builds, strict=True):
            path = directory / archive.archive_name(version, target)
            self.assertEqual(archive.check_sums(directory / SUMS, path, version),
                             sha256(version.encode()))
        self.assertEqual(builds, ["0.9.0", "0.10.0"])
        self.assertEqual(git(root, "rev-parse", "HEAD"), original)
        self.assertFalse(git(root, "status", "--porcelain"))
        with self.assertRaises(Failure):
            brew.version_of("v0.2.0-rc.1")

    def test_host_must_have_its_own_package(self):
        for system, machine, target in (("Darwin", "arm64", MACOS), ("Linux", "x86_64", LINUX_X86_64),
                                        ("Linux", "aarch64", LINUX_ARM64)):
            with patch("platform.system", return_value=system), \
                    patch("platform.machine", return_value=machine):
                self.assertEqual(smoke.native_target(), target)
        for system, machine in (("Darwin", "x86_64"), ("Linux", "i686"), ("Linux", "armv7l"),
                                ("Linux", "riscv64"), ("Linux", "arm64"), ("FreeBSD", "x86_64")):
            with self.subTest(system=system, machine=machine), \
                    patch("platform.system", return_value=system), \
                    patch("platform.machine", return_value=machine), \
                    self.assertRaisesRegex(Failure, "no released package"):
                smoke.native_target()


class Selection(unittest.TestCase):
    """The answer of `brew info --variations`, as seen on each host."""

    TAGS = {MACOS: ("arm64_tahoe", "tahoe"), LINUX_ARM64: ("arm64_linux",),
            LINUX_X86_64: ("x86_64_linux",)}

    def info(self, host, source):
        urls = {target: dict(stable=dict(url=brew.url(VERSION, name), checksum=DIGESTS[name]))
                for target, name in zip(TARGETS, DIGESTS, strict=True)}
        urls[host]["stable"]["url"] = source
        # Homebrew leaves out what equals the host's own value.
        return dict(urls=urls[host], variations={
            tag: dict(urls=urls[target]) for target in TARGETS if target != host
            for tag in self.TAGS[target]})

    def test_every_host_sees_all_three_packages(self):
        for host in TARGETS:
            source = "http://127.0.0.1/" + host.triple
            info = self.info(host, source)
            smoke.check_selection(info, VERSION, DIGESTS, host, source)
            with self.assertRaisesRegex(Failure, "package selected"):
                smoke.check_selection(info, VERSION, DIGESTS, host, "http://127.0.0.1/other")
            for tag in info["variations"]:
                with self.subTest(host=host.triple, tag=tag):
                    wrong = deepcopy(info)
                    # Another system would silently receive this host's package.
                    del wrong["variations"][tag]["urls"]
                    with self.assertRaisesRegex(Failure, "package selected"):
                        smoke.check_selection(wrong, VERSION, DIGESTS, host, source)
            for target in TARGETS:
                if target != host:
                    fewer = dict(info, variations={
                        tag: value for tag, value in info["variations"].items()
                        if tag not in self.TAGS[target]})
                    with self.assertRaisesRegex(Failure, "platforms known"):
                        smoke.check_selection(fewer, VERSION, DIGESTS, host, source)


class NativeRunner:
    """A disposable prefix and a Homebrew double. Git and loopback HTTP are real."""

    def __init__(self, test, directory, target, version, revision):
        self.test, self.directory, self.target = test, directory, target
        self.version, self.revision = version, revision
        self.path = directory / archive.archive_name(version, target)
        directory.mkdir()
        members = draft_smoke.payload(target, revision)
        draft_smoke.pack(target, version, members, self.path)
        self.data = self.path.read_bytes()
        record = archive.record_bytes(target, version, revision, self.path.name, self.data,
            {key: (len(value), sha256(value)) for key, value in members.items()}, {"Tested": "fixture"})
        (directory / archive.RECORD).write_bytes(record)
        (directory / "PACKAGE-REPORT.txt").write_text("private")
        self.prefix = directory.parent / ("prefix-" + target.triple)
        self.link = self.prefix / "bin/sweep"
        self.cellar = self.prefix / "Cellar/sweep"
        self.link.parent.mkdir(parents=True)
        self.commands = []
        self.served = []
        self.checkout = None
        self.hook = lambda command: None
        self.original = subprocess.check_output

    def install(self):
        name = self.path.name
        ruby = (self.checkout / FORMULA).read_bytes()
        local, = re.findall(rb'url "(http://127.0.0.1:[0-9]+/[^"]+)"', ruby)
        parsed = urlsplit(local.decode())
        self.test.assertEqual(parsed.path, "/" + name)
        digests = {other: sha256(other.encode()) for other in archive.archive_names(self.version)}
        digests[name] = sha256(self.data)
        self.test.assertEqual(ruby, brew.formula(self.version, digests).replace(
            brew.url(self.version, name).encode(), local))
        with closing(HTTPConnection(parsed.hostname, parsed.port, timeout=5)) as request:
            request.request("GET", parsed.path)
            response = request.getresponse()
            self.test.assertEqual(response.status, 200)
            self.served.append(response.read())
        self.test.assertEqual(self.served, [self.data])
        self.info = {}
        for target, file in zip(TARGETS, digests, strict=True):
            self.info[target] = dict(stable=dict(checksum=digests[file],
                url=local.decode() if target == self.target else brew.url(self.version, file)))
        members = release_draft.inspect(self.path, self.version, self.target)
        keg = self.cellar / self.version
        for member in ("sweep", "LICENSE", "THIRD-PARTY-NOTICES.txt"):
            dest = keg / ("bin" if member == "sweep" else "share/doc/sweep") / member
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(members[member])
        self.link.symlink_to(keg / "bin/sweep")

    def command(self, args, **options):
        if args[0] == "git":
            return self.original(args, **options)
        for name in ("GH_TOKEN", "GITHUB_OUTPUT", "GITHUB_STEP_SUMMARY", "ACTIONS_RUNTIME_TOKEN"):
            self.test.assertNotIn(name, options["env"])
        if args[0] == self.link:
            self.test.assertEqual(args[1:], ["version"])
            return f"sweep {self.version} (commit {self.revision[:12]}, fixture) {self.target.platform}\n"
        self.test.assertEqual(args[0], "brew")
        command = args[1]
        self.commands.append(command)
        self.hook(command)
        if command == "--prefix":
            return str(self.prefix)
        if command == "--cellar":
            return str(self.cellar.parent)
        if command == "tap":
            if len(args) == 2:
                return brew.REPO if self.checkout else ""
            self.test.assertEqual(args[2], brew.REPO)
            self.checkout = Path(unquote(urlsplit(args[3]).path))
        elif command == "--repository":
            return str(self.checkout)
        elif command == "install":
            self.test.assertEqual(args[2:], [smoke.NAME])
            self.install()
        elif command == "info":
            variants = {tag: dict(urls=self.info[t]) for t in TARGETS if t != self.target
                        for tag in Selection.TAGS[t]}
            return json.dumps(dict(formulae=[dict(full_name=smoke.NAME, versions=dict(stable=self.version),
                                                  urls=self.info[self.target], variations=variants)]))
        elif command == "test":
            self.test.assertEqual(args[2:], [smoke.NAME])
        elif command == "uninstall":
            self.link.unlink()
            shutil.rmtree(self.cellar)
        elif command == "untap":
            self.checkout = None
        else:
            self.test.fail(f"unexpected native action {command}")
        return ""

    def run(self, *, target=None, changed=None):
        output = self.prefix / "output"
        env = dict(PATH=os.environ["PATH"], HOME=str(self.prefix), GIT_CONFIG_NOSYSTEM="1",
                   GIT_ALLOW_PROTOCOL="file", GITHUB_SHA=self.revision, GITHUB_OUTPUT=str(output),
                   GITHUB_STEP_SUMMARY=str(self.prefix / "summary"), ACTIONS_RUNTIME_TOKEN="fixture",
                   RUNNER_ENVIRONMENT="github-hosted")
        argv = ["homebrew_smoke.py", "--identify", str(self.directory), "--target", (target or self.target).triple]
        with patch.dict(os.environ, env, clear=True), patch.object(sys, "argv", argv), \
                patch.object(smoke, "native_target", return_value=self.target), \
                patch.dict(smoke.PREFIXES, {platform.system(): str(self.prefix)}), \
                patch.object(release_draft, "checkout_identity", return_value=(self.version, self.revision)), \
                patch("subprocess.check_output", self.command):
            smoke.main()
            inputs = dict(line.split("=", 1) for line in output.read_text().splitlines())
            output.write_text("")
            os.environ.update(RECORD_SHA=inputs["record"], PACKAGE_CHECK=inputs["check"])
            if changed:
                changed()
            argv[1] = "--package"
            smoke.main()
        return inputs["check"], output.read_text().strip().split("=", 1)[1]


class Package(unittest.TestCase):
    def runner(self, target, *, version=VERSION):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory())) / "package"
        return NativeRunner(self, directory, target, version, REVISION)

    def test_install_is_of_the_original_bytes_with_only_the_one_url_replaced(self):
        for target in TARGETS:
            with self.subTest(target=target.triple):
                runner = self.runner(target)
                original = {p.name: p.read_bytes() for p in runner.directory.iterdir()}
                with patch.object(smoke, "packages", side_effect=AssertionError("rebuild")):
                    check, result = runner.run()
                self.assertEqual(runner.served, [runner.data])
                self.assertEqual(runner.commands, ["--prefix", "--cellar", "tap", "tap", "--repository",
                                                    "install", "info", "test", "uninstall", "untap", "tap"])
                self.assertEqual(original, {p.name: p.read_bytes() for p in runner.directory.iterdir()})
                proof = recipe.install_proof(VERSION, REVISION, target, len(runner.data), sha256(runner.data))
                self.assertEqual(check, f"Test Homebrew {target.triple} {sha256(runner.data)} {proof}")
                self.assertEqual(result, sha256(original[archive.RECORD]) + ":" + proof)
                summary = (runner.prefix / "summary").read_text()
                for field in (runner.path.name, sha256(runner.data), "loopback", "Ubuntu"):
                    self.assertIn(field, summary)

    def test_prerelease_verifies_record_without_a_stable_install(self):
        runner = self.runner(MACOS, version="1.2.3-rc.1")
        check, result = runner.run()
        self.assertEqual(check, f"Verify prerelease {MACOS.triple}")
        self.assertEqual(result, sha256((runner.directory / archive.RECORD).read_bytes()))
        self.assertFalse(runner.commands)
        self.assertFalse((runner.prefix / "summary").exists())

    def test_extra_private_formula_edits_are_refused_before_install(self):
        runner = self.runner(MACOS)
        render = smoke.local_formula

        def altered(*args):
            return render(*args).replace(b"test do", b"test do\n    return")

        with patch.object(smoke, "local_formula", altered), self.assertRaisesRegex(Failure, "private formula"):
            runner.run()
        self.assertNotIn("install", runner.commands)
        self.assertFalse((runner.prefix / "output").read_text())

    def test_skipped_install_or_changes_after_cleanup_cannot_reach_staging(self):
        runner = self.runner(LINUX_ARM64)
        dest = runner.directory.parent / "transfer"
        args = ["release_transfer", "--stage", runner.target.triple, "--records-only",
                str(runner.directory), str(dest)]
        with patch.object(sys, "argv", args), patch("sys.stderr"), \
                patch.object(release_transfer, "checkout_identity", return_value=(VERSION, REVISION)):
            _, qualified = runner.run()
            for wrong in ("", qualified[:64], qualified[::-1]):
                with patch.dict(os.environ, PACKAGE_QUALIFIED=wrong):
                    self.assertEqual(release_transfer.main(), 1)
                    self.assertFalse(dest.exists())
            with patch.dict(os.environ, PACKAGE_QUALIFIED=qualified):
                runner.path.write_bytes(b"changed")
                self.assertEqual(release_transfer.main(), 1)
                self.assertFalse(dest.exists())
                runner.path.write_bytes(runner.data)
                self.assertEqual(release_transfer.main(), 0)
                self.assertEqual(os.listdir(dest), [archive.RECORD])

    def test_changed_inputs_skips_and_failed_cleanup_cannot_issue_a_result(self):
        for failure in ("missing", "record", "archive", "target", "step", "test", "uninstall", "untap",
                        "changed after install", "record after install", "checkout after install"):
            runner = self.runner(MACOS)
            record = runner.directory / archive.RECORD

            def change():
                if failure == "archive":
                    runner.path.write_bytes(b"changed")
                if failure == "record":
                    record.write_bytes(record.read_bytes() + b" ")
                if failure == "step":
                    os.environ["PACKAGE_CHECK"] = "wrong proof"

            def hook(command):
                if command == failure:
                    raise subprocess.CalledProcessError(1, "brew")
                if command == "untap" and failure == "changed after install":
                    runner.path.write_bytes(b"changed")
                if command == "untap" and failure == "record after install":
                    record.write_bytes(record.read_bytes() + b" ")
                if command == "untap" and failure == "checkout after install":
                    release_draft.checkout_identity.return_value = (VERSION, "0" * 40)

            if failure == "missing":
                record.unlink()
            runner.hook = hook
            with self.subTest(case=failure), self.assertRaises((Failure, subprocess.CalledProcessError)):
                runner.run(target=LINUX_ARM64 if failure == "target" else MACOS, changed=change)
            output = runner.prefix / "output"
            self.assertFalse(output.exists() and output.read_text())
            self.assertFalse((runner.prefix / "summary").exists())


class Formula(unittest.TestCase):
    def test_bytes_stay_the_same_for_a_version_and_digests(self):
        # Merged formulas are compared with this output. A change here makes
        # every published version look modified.
        ruby = brew.formula(VERSION, DIGESTS)
        self.assertEqual(sha256(ruby), GOLDEN)
        for order in itertools.permutations(DIGESTS.items()):
            self.assertEqual(brew.formula(VERSION, dict(order)), ruby)

    def test_each_system_and_architecture_names_its_own_package(self):
        text = brew.formula(VERSION, DIGESTS).decode()
        blocks = {}
        for name, start, end in ((MACOS, "  on_macos do\n", "\n  end\n"),
                                 (LINUX_ARM64, "    on_arm do\n", "\n    end\n"),
                                 (LINUX_X86_64, "    on_intel do\n", "\n    end\n")):
            self.assertEqual(text.count(start), 1)
            blocks[name] = text.split(start)[1].split(end)[0]
        for target, name in zip(TARGETS, DIGESTS, strict=True):
            requirement = ":x86_64" if target == LINUX_X86_64 else ":arm64"
            self.assertEqual([line.strip() for line in blocks[target].splitlines()], [
                f"depends_on arch: {requirement}",
                f'url "https://github.com/ziflex/sweep/releases/download/{TAG}/{name}"',
                f'sha256 "{DIGESTS[name]}"'])
        # Nothing outside those blocks could serve any other system.
        self.assertEqual((text.count("url "), text.count("sha256 "), text.count("depends_on")),
                         (3, 3, 3))
        self.assertLess(text.index("on_linux do"), text.index("on_arm do"))
        for expected in ('license "MIT"', 'bin.install "sweep"', "THIRD-PARTY-NOTICES.txt",
                         "sweep version", "sweep --help", "sweep scan fixture --json --no-progress"):
            self.assertIn(expected, text)
        for forbidden in ("cargo", "rustup", "latest", "system ", "sudo", "xattr", "explore",
                          "bottle", "head "):
            self.assertNotIn(forbidden, text)

    def test_incomplete_or_malformed_inputs(self):
        first, *others = DIGESTS
        for digests in ({}, {first: "a" * 64}, {name: DIGESTS[name] for name in others},
                        DIGESTS | {"sweep-freebsd.tar.gz": "d" * 64}, DIGESTS | {first: "a" * 64 + "\n"},
                        DIGESTS | {first: "A" * 64}, DIGESTS | {first: ""},
                        {name.replace(VERSION, "1.0.0"): value for name, value in DIGESTS.items()}):
            with self.subTest(digests=digests), self.assertRaisesRegex(Failure, "formula inputs"):
                brew.formula(VERSION, digests)
        with self.assertRaises(Failure):
            brew.formula(VERSION + "-rc.1", DIGESTS)

    def test_only_the_other_two_sha_fields_and_one_local_url_can_differ(self):
        ruby = brew.formula(VERSION, DIGESTS)
        recipe.check_formula(VERSION, DIGESTS, ruby)
        for wrong in (ruby.replace(b'bin.install "sweep"', b'bin.install "other"'),
                      ruby.replace(b"on_intel do", b"on_arm do"), ruby.replace(b"test do", b"test do\n    return"),
                      ruby.replace(b"https://github.com", b"http://localhost")):
            with self.assertRaises(Failure):
                recipe.check_formula(VERSION, DIGESTS, wrong)


class Workflows(unittest.TestCase):
    def test_package_jobs_test_the_archive_before_any_transfer(self):
        text = (WORKFLOWS / "package.yml").read_text()
        pair = re.compile(r"- target: (\S+)\n +runner: (\S+)\n")
        targets = [(MACOS.triple, "macos-latest"), (LINUX_X86_64.triple, "ubuntu-latest"),
                   (LINUX_ARM64.triple, "ubuntu-26.04-arm")]
        self.assertEqual(pair.findall(text), targets)
        self.assertEqual(pair.findall((WORKFLOWS / "qualify.yml").read_text()), targets)
        order = ["release_candidate.py --package", "homebrew_smoke.py --identify",
                 "name: ${{ steps.build.outputs.check }}", "homebrew_smoke.py --package",
                 "PACKAGE_QUALIFIED: ${{ steps.record.outputs[matrix.target] }}",
                 "release_transfer.py --stage", "actions/upload-artifact@"]
        self.assertEqual([text.count(item) for item in order], [1] * len(order))
        self.assertEqual([text.index(item) for item in order], sorted(text.index(item) for item in order))
        self.assertNotRegex(text, r"GH_TOKEN|GITHUB_TOKEN|secrets|: write|--rehearse")
        self.assertIn('persist-credentials: false', text)
        self.assertIn("Confirm draft ${{ steps.upload.outputs.receipt }}",
                      (WORKFLOWS / "release.yml").read_text())

    def test_one_ubuntu_job_verifies_then_proposes(self):
        text = (WORKFLOWS / "homebrew.yml").read_text()
        self.assertEqual(re.findall(r"^  (\w+):$", text.split("jobs:\n")[1], re.M), ["propose"])
        self.assertIn("runs-on: ubuntu-latest", text)
        self.assertNotRegex(text, r"matrix|macos|--package|homebrew_smoke|rustup|cargo |secrets|cache@")
        self.assertIn("ref: refs/heads/main", text)
        self.assertIn("persist-credentials: false", text)
        self.assertIn("attestations: read", text)
        self.assertEqual(re.findall(r"([a-z-]+): write", text), ["contents", "pull-requests"])
        self.assertIn(evidence.PUBLIC + "${{ steps.release.outputs.proof }}", text)
        self.assertLess(text.index("--resolve"), text.index("--verify"))
        self.assertLess(text.index("--verify"), text.index("--propose"))
        self.assertEqual(brew.SIGNER, f"{brew.REPO}/.github/workflows/release.yml")


def attestation(release, run=52207551407, attempt=2):
    """The relevant fields of gh attestation verify --format json."""
    invocation = f"{brew.WEB}/actions/runs/{run}/attempts/{attempt}"
    ref = f"refs/tags/v{release.version}"
    cert = dict(runInvocationURI=invocation, runnerEnvironment="github-hosted", buildTrigger="push",
                buildSignerURI=f"https://github.com/{brew.SIGNER}@{ref}",
                sourceRepositoryURI=brew.WEB, sourceRepositoryRef=ref, sourceRepositoryDigest=release.revision)
    subjects = [dict(name=name, digest=dict(sha256=pin[2])) for name, pin in reversed(release.pins.items())]
    statement = dict(subject=subjects, predicateType="https://slsa.dev/provenance/v1",
                     predicate=dict(runDetails=dict(metadata=dict(invocationId=invocation))))
    return dict(verificationResult=dict(signature=dict(certificate=cert), statement=statement))


class Assets(unittest.TestCase):
    def setUp(self):
        self.temp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.dest = self.temp / "dest"
        self.dest.mkdir()
        self.packages = self.temp / "packages"
        self.packages.mkdir()
        self.sums = self.packages / SUMS
        self.payloads = {target: draft_smoke.payload(target) for target in TARGETS}
        self.manifest = f'[package]\nname = "sweep-disk"\nversion = "{VERSION}"\n'
        self.data = dict(tag_name=TAG, id=123, published_at="2026-01-01", draft=False,
                         prerelease=False)
        self.package()
        self.enterContext(patch.dict(os.environ, GITHUB_EVENT_NAME="release", RELEASE_ID="123",
                                     GITHUB_SHA=REVISION, GITHUB_OUTPUT=str(self.temp / "output")))
        self.api = self.enterContext(patch.object(brew, "api", side_effect=self.lookup))

    def path(self, target):
        return self.packages / archive.archive_name(VERSION, target)

    def package(self):
        for target in TARGETS:
            draft_smoke.pack(target, VERSION, self.payloads[target], self.path(target))
        self.list()

    def list(self):
        self.sums.write_text(archive.sums_text({
            self.path(target).name: sha256(self.path(target).read_bytes()) for target in TARGETS}))
        self.pin()

    def pin(self):
        # GitHub's order is not the manifest's.
        files = [self.sums, *map(self.path, (LINUX_X86_64, MACOS, LINUX_ARM64))]
        self.data["assets"] = [
            dict(id=index, name=file.name, state="uploaded", size=file.stat().st_size,
                 browser_download_url=brew.url(VERSION, file.name),
                 digest="sha256:" + sha256(file.read_bytes()))
            for index, file in enumerate(files, 1)
        ]

    def asset(self, file):
        found, = [asset for asset in self.data["assets"] if asset["name"] == file.name]
        return found

    def verify(self):
        brew.verify(self.packages, brew.published(TAG))

    def lookup(self, path):
        return {
            f"releases/tags/{TAG}": self.data,
            f"commits/refs/tags/{TAG}": {"sha": REVISION},
            f"contents/Cargo.toml?ref={REVISION}": {
                "content": base64.b64encode(self.manifest.encode()).decode()},
        }[path]

    def run_main(self, *args, event="release", **env):
        with patch.object(brew, "git", return_value=SOURCE.encode()), \
                patch.object(sys, "argv", ["publisher", *map(str, args)]), \
                patch.dict(os.environ, GITHUB_EVENT_NAME=event, RELEASE_TAG=TAG,
                           GITHUB_REPOSITORY=brew.REPO, GITHUB_REF=brew.MAIN, **env):
            brew.main()

    def tools(self, fetched, verified, *, unattested=(), responses=None):
        """Stand-ins for curl and for `gh attestation verify`, by exact arguments."""
        def run(args, **options):
            if args[0] == "curl":
                self.assertEqual(options, dict(check=True, env={"PATH": os.environ["PATH"]}))
                self.assertEqual(args[1], "--disable")
                self.assertEqual(args[args.index("--proto-redir") + 1], "=https")
                dest = Path(args[-2])
                fetched.append(dest.name)
                self.assertEqual(args[-1], brew.url(VERSION, dest.name))
                shutil.copyfile(self.packages / dest.name, dest)
                return subprocess.CompletedProcess(args, 0)
            file = Path(args[3])
            self.assertEqual(args, [
                "gh", "attestation", "verify", file, "--repo", "ziflex/sweep",
                "--signer-workflow", "ziflex/sweep/.github/workflows/release.yml",
                "--source-ref", f"refs/tags/{TAG}", "--source-digest", REVISION,
                "--deny-self-hosted-runners", "--format", "json"])
            self.assertEqual(options, dict(check=False, stdout=subprocess.PIPE))
            # Provenance is asked only for bytes that already match GitHub's digests.
            self.assertEqual(sha256(file.read_bytes()),
                             self.asset(self.packages / file.name)["digest"].removeprefix("sha256:"))
            self.assertFalse((file.parent / FORMULA).exists())
            verified.append(file.name)
            body = (responses or {}).get(file.name, [attestation(brew.published(TAG))])
            return subprocess.CompletedProcess(args, 1 if file.name in unattested else 0, json.dumps(body))
        return run

    def test_publication_and_retry_fetch_each_file_once(self):
        release = brew.published(TAG)
        self.assertEqual(release.ruby, brew.formula(VERSION, {
            self.path(target).name: sha256(self.path(target).read_bytes()) for target in TARGETS}))
        for event in ("release", "workflow_dispatch"):
            fetched, verified = [], []
            output = self.temp / event
            self.run_main("--resolve", event=event, GITHUB_OUTPUT=str(output))
            proof = output.read_text().removeprefix("proof=").rstrip("\n")
            self.assertEqual(proof, release.proof(SOURCE))
            with patch("subprocess.run", side_effect=self.tools(fetched, verified)):
                self.run_main("--verify", event=event, GITHUB_OUTPUT=str(output), RESOLVED_PROOF=proof)
            self.assertEqual(fetched, archive.asset_names(VERSION))
            self.assertEqual(verified, fetched)
            self.assertEqual(output.read_text().splitlines()[1], "attested=[[52207551407, 2]]")

    def test_a_file_without_build_provenance_never_reports_success(self):
        proof = brew.published(TAG).proof(SOURCE)
        for name in archive.asset_names(VERSION):
            with self.subTest(name=name), patch("subprocess.run", side_effect=self.tools(
                    [], [], unattested={name})), self.assertRaisesRegex(Failure, "no valid build provenance"):
                self.run_main("--verify", RESOLVED_PROOF=proof)
            self.assertFalse((self.temp / "output").exists())

    def test_must_have_the_same_signed_invocation_and_all_four_subjects(self):
        release = brew.published(TAG)
        good = attestation(release)
        result = good["verificationResult"]
        cert, statement = result["signature"]["certificate"], result["statement"]
        for key in cert:
            with self.subTest(key=key), patch.dict(cert, {key: "other"}), self.assertRaises(Failure):
                brew.attested_attempts([good], release)
        with patch.dict(statement, predicateType="untrusted"), self.assertRaises(Failure):
            brew.attested_attempts([good], release)
        meta = statement["predicate"]["runDetails"]["metadata"]
        with patch.dict(meta, invocationId=meta["invocationId"] + "1"), self.assertRaises(Failure):
            brew.attested_attempts([good], release)
        subjects = statement["subject"]
        for wrong in (subjects[:-1], subjects + [subjects[0]], [subjects[0]] * 4,
                      [dict(item, digest=dict(sha256="0" * 64)) for item in subjects]):
            with patch.dict(statement, subject=wrong):
                self.assertFalse(brew.attested_attempts([good], release))
        for response in ([], [{}], [attestation(release, run=42)], [attestation(release, attempt=1)]):
            with self.subTest(response=response), patch("subprocess.run", side_effect=self.tools(
                    [], [], responses={SUMS: response})), self.assertRaises(Failure):
                brew.public_checks(release)
        # An earlier failed upload is not enough. Keep the common candidates for the draft ID check.
        with patch("subprocess.run", side_effect=self.tools(
                [], [], responses={SUMS: [attestation(release, attempt=1), good]})):
            self.assertEqual(brew.public_checks(release), [(52207551407, 2)])

    def test_provenance_is_never_asked_for_bytes_github_does_not_list(self):
        proof = brew.published(TAG).proof(SOURCE)
        verified = []
        tools = self.tools([], verified)

        def corrupted(args, **options):
            done = tools(args, **options)
            if args[0] == "curl":
                with open(args[-2], "ab") as file:
                    file.write(b"x")
            return done

        with patch("subprocess.run", side_effect=corrupted), \
                self.assertRaisesRegex(Failure, "GitHub asset mismatch"):
            self.run_main("--verify", RESOLVED_PROOF=proof)
        self.assertEqual(verified, [])

    def test_no_fetch_if_the_release_changed_since_it_was_resolved(self):
        proof = brew.published(TAG).proof(SOURCE)
        for asset in self.data["assets"]:
            with self.subTest(asset=asset["name"]), patch.dict(asset, id=99), \
                    patch("subprocess.run") as run, self.assertRaisesRegex(Failure, "changed during this run"):
                self.run_main("--verify", RESOLVED_PROOF=proof)
            run.assert_not_called()

    def test_unknown_target_is_no_input(self):
        for args in (["--prepare", self.dest / "x"], ["--resolve", "--target", MACOS.triple],
                     ["--prepare", self.dest / "x", "--target", "x86_64-apple-darwin"]):
            with self.subTest(args=args), patch("sys.stderr"), self.assertRaises(SystemExit):
                self.run_main(*args)
        self.api.assert_not_called()

    def test_untrusted_event_and_dispatch_branch(self):
        for event in ("workflow_dispatch", "pull_request", "push"):
            with patch.dict(os.environ, GITHUB_EVENT_NAME=event, GITHUB_REF="refs/heads/other",
                            GITHUB_REPOSITORY=brew.REPO), \
                    patch.object(sys, "argv", ["verifier", "--resolve"]), self.assertRaises(Failure):
                brew.main()
        self.api.assert_not_called()

    def test_nonstable_and_untrusted_input(self):
        for tag in ("", VERSION, "v1.0", "v1.2.3-rc.1", "v1.2.3+local", "v01.0.0",
                    "v1.٢.3", "v1.2.3\n", "v1.2.3/..", 'v1.2.3"#{exit}'):
            with self.subTest(tag=tag), self.assertRaises(Failure):
                brew.published(tag)
        self.api.assert_not_called()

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
        sums, x86, mac, arm = assets = self.data["assets"]
        for value in (x86["id"], True, "42", None, -1, 0):
            with self.subTest(asset_id=value), patch.dict(sums, id=value), self.assertRaises(Failure):
                brew.published(TAG)
        for changed in ([], [sums, mac], assets[1:], assets[:3], [*assets, mac],
                        [*assets, dict(x86, name="other.tar.gz")], [sums, x86, mac, x86],
                        [sums, sums, mac, arm]):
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
        for asset in (x86, mac, arm):
            for field, value in (("size", archive.MAX_ARCHIVE + 1),
                                 ("browser_download_url", "https://example.invalid/sweep.zip"),
                                 ("browser_download_url", sums["browser_download_url"])):
                with self.subTest(asset=asset["name"], field=field), \
                        patch.dict(asset, {field: value}), self.assertRaises(Failure):
                    brew.published(TAG)

    def test_asset_order_is_harmless_and_every_asset_is_pinned(self):
        release = brew.published(TAG)
        self.assertEqual(release.digests, archive.read_sums(self.sums, VERSION))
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

    def test_manifest_rows_match_the_digest_of_each_asset(self):
        for changed in TARGETS:
            with self.subTest(changed=changed.triple), \
                    patch.dict(self.asset(self.path(changed)), digest="sha256:" + "0" * 64), \
                    self.assertRaisesRegex(Failure, "asset mismatch"):
                self.verify()
        self.verify()

    def test_corruption_and_checksum_contract(self):
        text = self.sums.read_bytes()
        rows = text.splitlines(keepends=True)
        for index, target in enumerate(TARGETS):
            path, release = self.path(target), brew.published(TAG)
            data, digest = path.read_bytes(), sha256(path.read_bytes()).encode()
            self.assertIn(digest, rows[index])
            path.write_bytes(b"changed")
            with self.assertRaisesRegex(Failure, "asset mismatch"):
                brew.verify(self.packages, release)
            path.write_bytes(data)
            for listed in (text * 2, text[:-1], text.replace(b"sweep", b"other"), rows[index],
                           b"".join(rows[:index] + rows[index + 1:]), b"".join(reversed(rows)),
                           text.replace(digest, digest.upper()), text.replace(b"  ", b" *")):
                self.sums.write_bytes(listed)
                self.pin()
                with self.subTest(target=target.triple, listed=listed), \
                        self.assertRaisesRegex(Failure, "checksum"):
                    self.verify()
            # Rows of other archives cannot vouch for this one.
            for other in (b"0" * 64, rows[index - 1][:64]):
                self.sums.write_bytes(text.replace(digest, other))
                self.pin()
                with self.assertRaises(Failure):
                    self.verify()
                with self.assertRaisesRegex(Failure, "checksum mismatch"):
                    brew.inspect_package(self.packages, VERSION, target)
            self.sums.write_bytes(text)
            self.pin()
            self.verify()

    def test_swapped_linux_packages_fail_even_with_matching_digests(self):
        arm, x86 = self.path(LINUX_ARM64), self.path(LINUX_X86_64)
        # Whole files under each other's names, then only the executables.
        first, second = arm.read_bytes(), x86.read_bytes()
        arm.write_bytes(second)
        x86.write_bytes(first)
        self.list()
        for target in (LINUX_ARM64, LINUX_X86_64):
            with self.subTest(files=target.triple), self.assertRaisesRegex(Failure, "missing member"):
                self.verify()
        programs = {target: self.payloads[target]["sweep"] for target in (LINUX_ARM64, LINUX_X86_64)}
        self.payloads[LINUX_ARM64]["sweep"] = programs[LINUX_X86_64]
        self.payloads[LINUX_X86_64]["sweep"] = programs[LINUX_ARM64]
        self.package()
        with self.assertRaisesRegex(Failure, f"{LINUX_ARM64.platform} ELF"):
            self.verify()
        self.payloads[LINUX_ARM64]["sweep"] = programs[LINUX_ARM64]
        self.package()
        with self.assertRaisesRegex(Failure, f"{LINUX_X86_64.platform} ELF"):
            self.verify()

    def test_even_matching_digests_require_the_qualified_layout(self):
        wrong = f"Built from commit {'0' * 40}.\n".encode()
        for target in TARGETS:
            for name, data in (("sweep", b"other platform"), ("INSTALL.txt", wrong),
                               ("INSTALL.txt", wrong + self.payloads[target]["INSTALL.txt"]),
                               ("THIRD-PARTY-NOTICES.txt", b"unresolved\n")):
                with self.subTest(target=target.triple, name=name), \
                        patch.dict(self.payloads[target], {name: data}):
                    self.package()
                    with self.assertRaises(Failure):
                        self.verify()


if __name__ == "__main__":
    unittest.main()
