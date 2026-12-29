#!/usr/bin/env python3
"""Offline release controls. Git may talk only to a disposable file remote."""

import base64
from copy import deepcopy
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
from urllib.request import ProxyHandler, build_opener

import draft_smoke
import homebrew_evidence as evidence
import homebrew_smoke as smoke
import release_archive as archive
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, SUMS, TARGETS, Failure, sha256
import release_homebrew as brew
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


class Native:
    """Simulated brew and sweep. Use real archives, Git tap, loopback and cleanup."""

    def __init__(self, prefix, target, path, *, fail=None):
        self.prefix, self.target, self.path = prefix, target, path
        self.fail = fail
        self.calls = []
        self.tapped = False
        self.link = prefix / "bin/sweep"
        self.cellar = prefix / "Cellar"
        self.digest = sha256(path.read_bytes())
        self.digests = brew.native_digests(VERSION, target, self.digest)

    def command(self, args, **options):
        if args[0] == "git":
            return self.real(args, **options)
        assert "GH_TOKEN" not in options["env"] and "GITHUB_TOKEN" not in options["env"]
        if args == ["sweep", "version"]:
            return f"sweep {VERSION} (commit {REVISION[:12]}, build) {self.target.platform}"
        assert args[0] == "brew"
        op = args[1]
        self.calls.append(op)
        if op == self.fail:
            raise subprocess.CalledProcessError(1, args)
        if op == "--prefix":
            return str(self.prefix)
        if op == "--cellar":
            return str(self.cellar)
        if op == "tap":
            if len(args) == 2:
                return brew.REPO if self.tapped else ""
            self.tapped = True
            self.tap = Path(options["cwd"]).parent / "tap"
            assert args[2:] == [brew.REPO, self.tap.as_uri()]
        elif op == "--repository":
            return str(self.tap)
        elif op == "install":
            ruby = (self.tap / FORMULA).read_bytes()
            self.source = re.search(rb'url "(http://127\.0\.0\.1:[0-9]+/[^"]+)"', ruby)[1].decode()
            original = brew.url(VERSION, self.path.name)
            assert ruby == brew.formula(VERSION, self.digests).replace(original.encode(), self.source.encode())
            with build_opener(ProxyHandler({})).open(self.source) as response:
                assert response.read() == self.path.read_bytes()
            keg = self.cellar / "sweep" / VERSION
            for name, data in draft_smoke.payload(self.target).items():
                installed = keg / ("bin" if name == "sweep" else "share/doc/sweep") / name
                installed.parent.mkdir(parents=True, exist_ok=True)
                installed.write_bytes(data)
            self.link.parent.mkdir(parents=True)
            self.link.symlink_to(keg / "bin/sweep")
        elif op == "info":
            urls = {t: dict(stable=dict(url=self.source if t == self.target else brew.url(VERSION, name),
                                        checksum=self.digests[name]))
                    for t, name in zip(TARGETS, self.digests, strict=True)}
            variations = {Selection.TAGS[t][0]: dict(urls=urls[t]) for t in TARGETS if t != self.target}
            return json.dumps(dict(formulae=[dict(full_name=smoke.NAME, versions=dict(stable=VERSION),
                                                 urls=urls[self.target], variations=variations)]))
        elif op == "uninstall":
            self.link.unlink()
            shutil.rmtree(self.cellar / "sweep")
        elif op == "untap":
            self.tapped = False
            if self.fail == "alter":
                self.path.write_bytes(b"changed after install")
        else:
            assert op == "test"
        return ""

    def qualify(self, output):
        self.real = subprocess.check_output
        with patch.object(smoke, "checkout_identity", return_value=(VERSION, REVISION)), \
                patch.dict(os.environ, GITHUB_SHA=REVISION, GITHUB_OUTPUT=str(output),
                           GITHUB_STEP_SUMMARY=str(output.with_suffix(".md")), GH_TOKEN="absent-in-child"), \
                patch.dict(smoke.PREFIXES, {platform.system(): str(self.prefix)}), \
                patch("subprocess.check_output", self.command):
            digest, proof, _, _ = smoke.identify(self.path.parent, self.target)
            with patch.dict(os.environ, ORIGINAL=digest, BINDING=proof):
                smoke.qualify(self.path.parent, self.target)
        return proof


def candidate(directory, target):
    directory.mkdir(parents=True)
    path = directory / archive.archive_name(VERSION, target)
    members = draft_smoke.payload(target)
    draft_smoke.pack(target, VERSION, members, path)
    record = archive.record_bytes(target, VERSION, REVISION, path.name, path.read_bytes(),
                                  {name: (len(data), sha256(data)) for name, data in members.items()},
                                  {"Tested": "fixture"})
    (directory / archive.RECORD).write_bytes(record)
    return path


class Qualification(unittest.TestCase):
    def test_failed_install_test_cleanup_or_recheck_cannot_emit_a_digest(self):
        for failure in ("install", "test", "uninstall", "untap", "alter"):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as tmp:
                lab = Path(tmp)
                path = candidate(lab / "package", MACOS)
                native = Native(lab / "prefix", MACOS, path, fail=failure)
                with self.assertRaises((Failure, subprocess.CalledProcessError)):
                    native.qualify(lab / "outputs")
                self.assertFalse((lab / "outputs").exists())
                self.assertIn("untap", native.calls)

    def test_missing_or_wrong_record_and_changed_input(self):
        lab = Path(self.enterContext(tempfile.TemporaryDirectory()))
        path = candidate(lab / "package", MACOS)
        with patch.object(smoke, "checkout_identity", return_value=(VERSION, REVISION)), \
                patch.dict(os.environ, GITHUB_SHA=REVISION):
            with self.assertRaisesRegex(Failure, "identity"):
                smoke.identify(path.parent, LINUX_ARM64)
            with patch.dict(os.environ, ORIGINAL="a"*64, BINDING="other"), \
                    self.assertRaisesRegex(Failure, "changed before"):
                smoke.qualify(path.parent, MACOS)
            (path.parent / archive.RECORD).unlink()
            with self.assertRaisesRegex(Failure, "missing qualification record"):
                smoke.identify(path.parent, MACOS)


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


class Workflows(unittest.TestCase):
    def test_native_install_in_each_package_before_transfer(self):
        pair = re.compile(r"- target: (\S+)\n +runner: (\S+)\n")
        text = (WORKFLOWS / "package.yml").read_text()
        qualified = pair.findall(text)
        self.assertEqual(dict(qualified), {MACOS.triple: "macos-latest",
                                          LINUX_ARM64.triple: "ubuntu-26.04-arm",
                                          LINUX_X86_64.triple: "ubuntu-latest"})
        self.assertEqual(pair.findall((WORKFLOWS / "qualify.yml").read_text()), qualified)
        build, identify, test, stage, upload = [text.index(marker) for marker in (
            "release_candidate.py --package", "homebrew_smoke.py --identify",
            "homebrew_smoke.py --package", "release_transfer.py --stage", "actions/upload-artifact")]
        self.assertTrue(build < identify < test < stage < upload)
        self.assertIn(evidence.NATIVE + "${{ matrix.target }} ${{ steps.original.outputs.binding }}", text)
        self.assertNotIn("TOKEN", text)
        self.assertNotIn("--rehearse", text)

    def test_one_ubuntu_job_verifies_before_proposing(self):
        text = (WORKFLOWS / "homebrew.yml").read_text()
        self.assertEqual(re.findall("^  (\\w+):$", text.split("jobs:\n")[1], re.M), ["propose"])
        self.assertEqual(re.findall(r"runs-on: (.*)", text), ["ubuntu-latest"])
        for forbidden in ("matrix", "homebrew_smoke", "cargo ", "release_candidate", "secrets.", "cache@"):
            self.assertNotIn(forbidden, text)
        self.assertIn(evidence.PUBLIC + "${{ steps.release.outputs.proof }}", text)
        self.assertIn("ref: refs/heads/main", text)
        self.assertIn("persist-credentials: false", text)
        self.assertLess(text.index("--resolve"), text.index("--verify-public"))
        self.assertLess(text.index("--verify-public"), text.index("--propose"))
        self.assertIn("attestations: read", text)
        self.assertIn("attestations: read", (WORKFLOWS / "ci.yml").read_text())
        self.assertEqual(brew.SIGNER, f"{brew.REPO}/{evidence.RELEASE}")
        release = (WORKFLOWS / "release.yml").read_text()
        self.assertIn("uses: actions/attest-build-provenance@", release)
        self.assertIn("Confirm draft ${{ steps.upload.outputs.receipt }}", release)


def provenance(release, run=30, attempt=2):
    invocation = f"{evidence.WEB}/actions/runs/{run}/attempts/{attempt}"
    statement = dict(subject=[dict(name=name, digest=dict(sha256=pin[2]))
                              for name, pin in release.pins.items()],
                     predicateType="https://slsa.dev/provenance/v1",
                     predicate=dict(runDetails=dict(metadata=dict(invocationId=invocation))))
    return json.dumps([dict(verificationResult=dict(statement=statement))]).encode()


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

    def verify(self, target):
        brew.verify(self.packages, brew.published(TAG), target)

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

    def tools(self, fetched, verified, *, unattested=()):
        """Stand-ins for curl and for `gh attestation verify`, by exact arguments."""
        def run(args, **options):
            if args[0] == "curl":
                self.assertEqual(options, dict(check=True))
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
            return subprocess.CompletedProcess(args, 1 if file.name in unattested else 0,
                                               provenance(brew.published(TAG)))
        return run

    def test_four_public_files_once_per_attempt(self):
        release = brew.published(TAG)
        self.assertEqual(release.ruby, brew.formula(VERSION, {
            self.path(target).name: sha256(self.path(target).read_bytes()) for target in TARGETS}))
        for event in ("release", "workflow_dispatch"):
            output = self.temp / event
            self.run_main("--resolve", event=event, GITHUB_OUTPUT=str(output))
            proof = output.read_text().removeprefix("proof=").rstrip("\n")
            self.assertEqual(proof, release.proof(SOURCE))
            fetched, verified = [], []
            with patch("subprocess.run", side_effect=self.tools(fetched, verified)):
                self.run_main("--verify-public", event=event, RESOLVED_PROOF=proof, GITHUB_OUTPUT=str(output))
            self.assertEqual(output.read_text().splitlines()[-1], 'invocations=["30/2"]')
            self.assertEqual(fetched, archive.asset_names(VERSION))
            self.assertEqual(verified, fetched)

    def test_each_file_requires_one_common_verified_statement(self):
        release = brew.published(TAG)
        for name in release.pins:
            with self.subTest(name=name), patch("subprocess.run",
                    side_effect=self.tools([], [], unattested={name})), \
                    self.assertRaisesRegex(Failure, f"^no valid build provenance for {re.escape(name)}$"):
                brew.verify_public(release)
        for change in (lambda s: s["subject"].pop(),
                       lambda s: s["subject"][0]["digest"].update(sha256="a"*64),
                       lambda s: s.update(predicateType="other"),
                       lambda s: s["predicate"]["runDetails"]["metadata"].update(
                           invocationId="https://github.com/other/sweep/actions/runs/30/attempts/2")):
            data = json.loads(provenance(release))
            change(data[0]["verificationResult"]["statement"])
            with self.subTest(data=data), patch("subprocess.run", return_value=subprocess.CompletedProcess(
                    [], 0, json.dumps(data))), patch.object(brew, "verify"), self.assertRaises(Failure):
                brew.verify_public(release)
        run = self.tools([], [])

        def split(args, **options):
            result = run(args, **options)
            if args[0] == "gh" and args[3].name == SUMS:
                result.stdout = provenance(release, 31)
            return result

        with patch("subprocess.run", side_effect=split), self.assertRaisesRegex(Failure, "no common"):
            brew.verify_public(release)

    def test_provenance_is_never_asked_for_bytes_github_does_not_list(self):
        verified = []
        tools = self.tools([], verified)

        def corrupted(args, **options):
            done = tools(args, **options)
            if args[0] == "curl":
                with open(args[-2], "ab") as file:
                    file.write(b"x")
            return done

        with patch("subprocess.run", side_effect=corrupted), self.assertRaisesRegex(Failure, "asset mismatch"):
            brew.verify_public(brew.published(TAG))
        self.assertEqual(verified, [])

    def test_verification_stops_if_any_asset_changed_after_resolution(self):
        proof = brew.published(TAG).proof(SOURCE)
        for asset in self.data["assets"]:
            with self.subTest(name=asset["name"]), patch.dict(asset, id=99), \
                    patch("subprocess.run") as run, self.assertRaisesRegex(Failure, "changed during this run"):
                self.run_main("--verify-public", RESOLVED_PROOF=proof)
            run.assert_not_called()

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
        for target, changed in itertools.product(TARGETS, repeat=2):
            with self.subTest(target=target.triple, changed=changed.triple), \
                    patch.dict(self.asset(self.path(changed)), digest="sha256:" + "0" * 64), \
                    self.assertRaisesRegex(Failure, "asset mismatch" if target == changed
                                           else "differs from GitHub's digests"):
                # GitHub received other bytes than the ones SHA256SUMS lists.
                self.verify(target)
        for target in TARGETS:
            self.verify(target)

    def test_corruption_and_checksum_contract(self):
        text = self.sums.read_bytes()
        rows = text.splitlines(keepends=True)
        for index, target in enumerate(TARGETS):
            path, release = self.path(target), brew.published(TAG)
            data, digest = path.read_bytes(), sha256(path.read_bytes()).encode()
            self.assertIn(digest, rows[index])
            path.write_bytes(b"changed")
            with self.assertRaisesRegex(Failure, "asset mismatch"):
                brew.verify(self.packages, release, target)
            path.write_bytes(data)
            for listed in (text * 2, text[:-1], text.replace(b"sweep", b"other"), rows[index],
                           b"".join(rows[:index] + rows[index + 1:]), b"".join(reversed(rows)),
                           text.replace(digest, digest.upper()), text.replace(b"  ", b" *")):
                self.sums.write_bytes(listed)
                self.pin()
                with self.subTest(target=target.triple, listed=listed), \
                        self.assertRaisesRegex(Failure, "checksum"):
                    self.verify(target)
            # Rows of other archives cannot vouch for this one.
            for other in (b"0" * 64, rows[index - 1][:64]):
                self.sums.write_bytes(text.replace(digest, other))
                self.pin()
                with self.assertRaises(Failure):
                    self.verify(target)
                with self.assertRaisesRegex(Failure, "checksum mismatch"):
                    brew.inspect_package(self.packages, VERSION, target)
            self.sums.write_bytes(text)
            self.pin()
            self.verify(target)

    def test_swapped_linux_packages_fail_even_with_matching_digests(self):
        arm, x86 = self.path(LINUX_ARM64), self.path(LINUX_X86_64)
        # Whole files under each other's names, then only the executables.
        first, second = arm.read_bytes(), x86.read_bytes()
        arm.write_bytes(second)
        x86.write_bytes(first)
        self.list()
        for target in (LINUX_ARM64, LINUX_X86_64):
            with self.subTest(files=target.triple), self.assertRaisesRegex(Failure, "missing member"):
                self.verify(target)
        self.verify(MACOS)
        programs = {target: self.payloads[target]["sweep"] for target in (LINUX_ARM64, LINUX_X86_64)}
        self.payloads[LINUX_ARM64]["sweep"] = programs[LINUX_X86_64]
        self.payloads[LINUX_X86_64]["sweep"] = programs[LINUX_ARM64]
        self.package()
        for target in (LINUX_ARM64, LINUX_X86_64):
            with self.subTest(programs=target.triple), \
                    self.assertRaisesRegex(Failure, f"{target.platform} ELF"):
                self.verify(target)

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
                        self.verify(target)


if __name__ == "__main__":
    unittest.main()
