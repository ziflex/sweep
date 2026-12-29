#!/usr/bin/env python3
"""Offline controls for the release draft. Synthetic packages, simulated GitHub."""

from contextlib import redirect_stderr, redirect_stdout
import copy
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import draft_smoke
import homebrew_formula as formula
from draft_smoke import CREATE, REPO, Simulation, pack, payload
import release_archive as archive
from release_archive import (LINUX_ARM64, LINUX_X86_64, MACOS, RECORD, SUMS, TARGETS, Failure,
                             sha256)
import release_draft
from release_draft import ARTIFACT, GitHub, Unfinished
import release_homebrew
import release_transfer as transfer
from test_release_archive import REVISION, VERSION, WEAKENING, macho
from test_release_linux import elf

ROOT = Path(__file__).resolve().parents[1]
TAG = f"v{VERSION}"
OTHER = "f" * 40
TESTED = {
    MACOS: "macOS 26.1 on the build host only",
    LINUX_ARM64: "Ubuntu 22.04.5 LTS userland with glibc 2.35 and Ubuntu 26.04 LTS with glibc "
                 "2.43, both on Linux 7.0.0-1004-azure",
    LINUX_X86_64: "Ubuntu 22.04.5 LTS userland with glibc 2.35 and Debian GNU/Linux 13 (trixie) "
                  "with glibc 2.41, both on Linux 6.12.0",
}


class Release(unittest.TestCase):
    """Three qualified packages as the package jobs hand them over."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        self.artifacts = self.temp / "artifacts"
        self.qualified = {}
        for target in TARGETS:
            self.package(target)
        self.enterContext(patch.object(release_draft, "checksum_tool", self.checksum_tool))
        self.sleep = self.enterContext(patch.object(release_draft.time, "sleep"))
        self.enterContext(patch.object(release_draft, "run_gh",
                                       side_effect=AssertionError("real GitHub")))
        self.enterContext(patch.object(release_draft, "checkout_identity",
                                       return_value=(VERSION, REVISION)))
        self.github = Simulation(TAG, REVISION)
        self.outputs = 0

    @staticmethod
    def checksum_tool(directory):
        """Python stands in for sha256sum."""
        rows = [line.split("  ") for line in (directory / SUMS).read_text().splitlines()]
        archive.require(all(sha256((directory / name).read_bytes()) == digest
                            for digest, name in rows), "checksum tool")
        return [f"{name}: OK" for _, name in rows]

    def directory(self, target):
        return self.artifacts / (ARTIFACT + target.triple)

    def path(self, target, version=VERSION):
        return self.directory(target) / archive.archive_name(version, target)

    def package(self, target, *, version=VERSION, revision=REVISION, members=None, record=None):
        """A package job's artifact and its output, both internally consistent."""
        shutil.rmtree(self.directory(target), ignore_errors=True)
        self.directory(target).mkdir(parents=True)
        members = members or payload(target, revision)
        path = self.path(target, version)
        pack(target, version, members, path)
        evidence = {"Source": revision, "Tested": TESTED[target]}
        if target != MACOS:
            evidence["Required glibc"] = "2.34 (limit 2.35)"
        data = archive.record_bytes(
            target, version, revision, path.name, path.read_bytes(),
            {name: (len(found), sha256(found)) for name, found in members.items()}, evidence)
        if record:
            data = record(data)
        self.record(target, data)

    def record(self, target, data):
        (self.directory(target) / RECORD).write_bytes(data)
        pin = archive.read_record(data)["archive"]
        proof = formula.install_proof(VERSION, REVISION, target, pin["size"], pin["sha256"])
        self.qualified[target.triple] = sha256(data) + ":" + proof

    def assemble(self):
        self.outputs += 1
        return release_draft.assemble(self.artifacts, self.temp / f"release-{self.outputs}", REPO,
                                      VERSION, REVISION, self.qualified)

    def draft(self, github=None):
        """What main() does once it knows the tag."""
        return release_draft.draft(GitHub(REPO, github or self.github), self.assemble())


class Transfer(Release):
    def stage(self, cert):
        uploads = self.temp / "transfer"
        uploads.mkdir()
        for target in TARGETS:
            source = self.directory(target)
            (source / "private-report").write_text("private")
            dest = uploads / source.name
            transfer.stage(source, dest, self.path(target).name, cert)
            expected = {RECORD} if cert is None else {RECORD, transfer.ENVELOPE}
            self.assertEqual(set(os.listdir(dest)), expected)
            self.assertEqual(sha256((dest / RECORD).read_bytes()),
                             self.qualified[target.triple].partition(":")[0])
        return uploads

    def test_public_rehearsal_checks_only_records_before_assembling_fixtures(self):
        with patch.object(transfer, "cms", side_effect=AssertionError("unexpected transfer")):
            uploads = self.stage(None)
        with redirect_stdout(io.StringIO()) as out:
            draft_smoke.rehearse_records(uploads, self.temp / "simulation", self.qualified)
        self.assertEqual(out.getvalue().count("Qualified on its native runner"), len(TARGETS))
        self.assertIn("synthetic", out.getvalue())
        self.assertIn("Homebrew validation accepts", out.getvalue())
        with self.assertRaisesRegex(Failure, "artifact files"):
            release_draft.assemble(uploads, self.temp / "release", REPO, VERSION, REVISION,
                                   self.qualified)
        directory = uploads / self.directory(TARGETS[0]).name
        with redirect_stdout(io.StringIO()):
            (directory / RECORD).write_bytes(b"{}")
            with self.assertRaisesRegex(Failure, "record differs"):
                draft_smoke.rehearse_records(uploads, self.temp / "changed", self.qualified)
            (directory / self.path(TARGETS[0]).name).touch()
            with self.assertRaisesRegex(Failure, "artifact files"):
                draft_smoke.rehearse_records(uploads, self.temp / "extra", self.qualified)

    def test_only_envelopes_and_records_reach_the_artifact_store(self):
        envelopes = {}

        def openssl(args, *, input, capture_output):
            self.assertTrue(capture_output)
            self.assertEqual(args[:3], ["openssl", "cms", "-binary"])
            self.assertIn("/dev/stdin", args)
            data = Path(args[args.index("-in") + 1]).read_bytes()
            if "-encrypt" in args:
                self.assertEqual(input, b"certificate")
                result = sha256(data).encode()
                envelopes[result] = data
            else:
                self.assertIn("-decrypt", args)
                self.assertEqual(input, b"private key")
                result = envelopes[data]
            return subprocess.CompletedProcess(args, 0, result)

        restored = self.temp / "restored"
        with patch.object(transfer.subprocess, "run", openssl):
            uploads = self.stage("certificate")
            transfer.unseal(uploads, restored, VERSION, "private key")
        assembly = release_draft.assemble(restored, self.temp / "release", REPO, VERSION,
                                          REVISION, self.qualified)
        for package in assembly.packages:
            self.assertEqual(package.data, self.path(package.target).read_bytes())

    def test_missing_or_failed_encryption_never_stages_plaintext(self):
        failure = subprocess.CompletedProcess([], 1, b"partial output")
        for cert in ("", "bad"):
            dest = self.temp / ("stage-" + cert)
            with self.subTest(cert=cert), patch.object(transfer.subprocess, "run", return_value=failure):
                with self.assertRaises(Failure):
                    transfer.stage(self.directory(MACOS), dest, self.path(MACOS).name, cert)
                self.assertFalse(os.listdir(dest))

    def test_no_fallback_for_plaintext_missing_key_or_failed_decryption(self):
        with self.assertRaisesRegex(Failure, "expected encrypted package"):
            transfer.unseal(self.artifacts, self.temp / "plaintext", VERSION, "key")
        with patch.object(transfer, "cms", return_value=b"envelope"):
            uploads = self.stage("certificate")
        failure = subprocess.CompletedProcess([], 1, b"partial output")
        for key in ("", "wrong"):
            dest = self.temp / ("unseal-" + key)
            with self.subTest(key=key), patch.object(transfer.subprocess, "run", return_value=failure):
                with self.assertRaises(Failure):
                    transfer.unseal(uploads, dest, VERSION, key)
                self.assertFalse(os.listdir(dest))


class Assembly(Release):
    def test_four_files_from_the_transferred_bytes(self):
        assembly = self.assemble()
        self.assertEqual(sorted(os.listdir(assembly.directory)),
                         sorted(archive.asset_names(VERSION)))
        self.assertEqual(list(assembly.assets), archive.asset_names(VERSION))
        for target in TARGETS:
            name = archive.archive_name(VERSION, target)
            data = (assembly.directory / name).read_bytes()
            self.assertEqual(data, self.path(target).read_bytes())
            self.assertEqual(assembly.assets[name], (len(data), sha256(data)))
        rows = (assembly.directory / SUMS).read_text().splitlines()
        self.assertEqual(rows, [f"{assembly.assets[name][1]}  {name}"
                                for name in archive.archive_names(VERSION)])
        text = release_draft.provenance(assembly)
        for expected in (REVISION, "2.34 (limit 2.35)", *TESTED.values(),
                         *(digest for _, digest in assembly.assets.values())):
            self.assertIn(expected, text)

    def reject(self, category, change=None):
        """Every prerequisite fails before any GitHub call."""
        if change:
            change()
        with self.assertRaises(Failure) as caught:
            self.draft()
        self.assertEqual(str(caught.exception), category)
        self.assertNotIn(str(self.temp), category)
        self.assertEqual(self.github.calls, [])
        shutil.rmtree(self.artifacts)
        for target in TARGETS:
            self.package(target)

    def test_failed_missing_and_extra_package_jobs(self):
        arm = LINUX_ARM64.triple
        for value in ("", None, "A" * 64, "0" * 63):
            self.reject(f"not qualified ({arm})", lambda value=value: self.qualified.update(
                {arm: value}))
        for target in TARGETS:
            triple = target.triple
            for result in ("failure", "skipped", "cancelled", None):
                with self.subTest(target=triple, result=result):
                    if result is None:
                        self.qualified.pop(triple)
                    else:
                        self.qualified[triple] = result
                    self.reject(f"not qualified ({triple})")
        self.qualified["sparc"] = "0" * 64
        self.reject("unexpected package job")
        del self.qualified["sparc"]
        self.reject("package artifacts", lambda: shutil.rmtree(self.directory(LINUX_X86_64)))
        self.reject("package artifacts", lambda: shutil.copytree(
            self.directory(MACOS), self.artifacts / "package-other"))
        self.reject(f"artifact files ({MACOS.triple})", lambda: self.path(MACOS).unlink())
        self.reject(f"artifact files ({MACOS.triple})",
                    lambda: (self.directory(MACOS) / RECORD).unlink())
        self.reject(f"artifact files ({arm})", lambda: shutil.copyfile(
            self.path(LINUX_X86_64), self.directory(LINUX_ARM64) / self.path(LINUX_X86_64).name))

    def test_corrupted_transfers(self):
        for target in TARGETS:
            def damage(path):
                data = path.read_bytes()
                path.write_bytes(data[:-1] + bytes([data[-1] ^ 1]))

            with self.subTest(target=target.triple):
                self.reject(f"archive differs from its record ({target.triple})",
                            lambda: damage(self.path(target)))
                self.reject(f"record differs from the package job ({target.triple})",
                            lambda: damage(self.directory(target) / RECORD))

    def test_original_record_alone_or_a_different_install_cannot_qualify_a_stable_archive(self):
        for target in TARGETS:
            triple = target.triple
            digest, proof = self.qualified[triple].split(":")
            for wrong in (digest, digest + ":" + "0" * 64, digest + ":" + proof[::-1]):
                self.qualified[triple] = wrong
                self.reject(f"missing or mismatched Homebrew qualification ({triple})")

    def test_an_artifact_cannot_vouch_for_itself(self):
        """New bytes with a matching new record still miss the job's output."""
        for target in TARGETS:
            qualified = self.qualified[target.triple]

            def substitute():
                self.package(target, members=payload(target, LICENSE=b"Other License\n"))
                self.qualified[target.triple] = qualified

            with self.subTest(target=target.triple):
                self.reject(f"record differs from the package job ({target.triple})", substitute)

    def test_swapped_packages(self):
        def directories():
            spare = self.artifacts / "spare"
            self.directory(LINUX_ARM64).rename(spare)
            self.directory(LINUX_X86_64).rename(self.directory(LINUX_ARM64))
            spare.rename(self.directory(LINUX_X86_64))

        def outputs():
            arm, x86 = LINUX_ARM64.triple, LINUX_X86_64.triple
            self.qualified.update({arm: self.qualified[x86], x86: self.qualified[arm]})

        def records():
            # Consistent digests, but each record names the other target.
            arm, x86 = ((self.directory(target) / RECORD).read_bytes()
                        for target in (LINUX_ARM64, LINUX_X86_64))
            self.record(LINUX_ARM64, x86)
            self.record(LINUX_X86_64, arm)

        arm = LINUX_ARM64.triple
        self.reject(f"artifact files ({arm})", directories)
        self.reject(f"record differs from the package job ({arm})", outputs)
        self.reject(f"record for another target ({arm})", records)

    def test_mixed_versions_and_revisions(self):
        for target in TARGETS:
            triple = target.triple
            with self.subTest(target=triple):
                self.reject(f"artifact files ({triple})",
                            lambda: self.package(target, version="9.8.8"))
                self.reject(f"mixed revisions ({triple})",
                            lambda: self.package(target, revision=OTHER))
                self.reject(f"mixed versions ({triple})", lambda: self.package(
                    target, record=lambda data: data.replace(b'"version": "9.8.7"',
                                                             b'"version": "9.8.8"')))
                # The record claims this revision. The package names another.
                self.reject(f"mixed revisions ({triple})", lambda: self.package(
                    target, members=payload(target, OTHER)))

    def test_gates_run_again_on_the_transferred_archives(self):
        cases = {
            "wrong executable": (LINUX_ARM64, dict(sweep=elf(LINUX_X86_64)), "linux/aarch64 ELF"),
            "newer glibc": (LINUX_X86_64, dict(sweep=elf(versions={
                "libc.so.6": ["GLIBC_2.38"]})), "needs glibc 2.38"),
            "wrong libraries": (MACOS, dict(sweep=macho(libraries=["/opt/lib/libx.dylib"])),
                                "unexpected runtime dependency"),
            "open obligation": (LINUX_X86_64, dict(obligations="[gamma] gamma 1.0.0\n"),
                                "open notice obligations"),
        }
        for case, (target, change, category) in cases.items():
            with self.subTest(case=case):
                self.reject(category, lambda: self.package(target,
                                                           members=payload(target, **change)))
        for member in archive.MODES:
            with self.subTest(member=member):
                def lie(data, member=member):
                    digest = json.loads(data)["members"][member]["sha256"]
                    return data.replace(digest.encode(), b"0" * 64)

                self.reject(f"archive contents differ from the record ({MACOS.triple})",
                            lambda lie=lie: self.package(MACOS, record=lie))

    def test_combined_manifest_is_checked_by_the_system_tool(self):
        for result in ([], ["other: OK"], [f"{name}: OK" for name in
                                           archive.archive_names(VERSION)[:2]]):
            with patch.object(release_draft, "checksum_tool", return_value=result):
                self.reject("checksum tool")

    def test_evidence_text_cannot_change_the_notes(self):
        for text in (None, "", "macOS 26\n# Heading", "[link](https://example.invalid)", "a | b",
                     "<b>x</b>", "@REVISION@"):
            with self.subTest(text=text), patch.dict(TESTED, {MACOS: text}):
                self.reject(f"tested systems ({MACOS.triple})", lambda: self.package(MACOS))


class Interrupted(Simulation):
    """The upload stops before the file at this position."""

    def __init__(self, *args, at):
        super().__init__(*args)
        self.at = at

    def upload(self, file):
        self.at -= 1
        return file.read_bytes() if self.at >= 0 else None


class Draft(Release):
    def test_one_request_with_exactly_the_four_files(self):
        release = self.draft()
        self.assertEqual(len(self.github.releases), 1)
        request, = self.github.writes
        directory = self.temp / "release-1"
        self.assertEqual(request, (
            *CREATE, TAG, *(str(directory / name) for name in archive.asset_names(VERSION)),
            "--repo", REPO, "--draft", "--verify-tag", "--title", f"Sweep {TAG}",
            "--notes-file", str(self.temp / "release-1-notes.md")))
        self.assertTrue(release["draft"])
        self.assertEqual([asset["name"] for asset in release["assets"]],
                         archive.asset_names(VERSION))
        # Everything else only reads. The write comes after the checks.
        paths = [call[-1].removeprefix(f"repos/{REPO}/") for call in self.github.calls
                 if call != request]
        self.assertEqual(paths, ["releases?per_page=100", f"commits/refs/tags/{TAG}"] * 2)
        self.assertEqual(self.github.calls.index(request), 2)

    def refuse(self, github, category):
        before = copy.deepcopy(github.releases)
        with self.assertRaises(Failure) as caught:
            self.draft(github)
        self.assertNotIsInstance(caught.exception, Unfinished)
        self.assertEqual(str(caught.exception), category)
        self.assertEqual(github.writes, [])
        self.assertEqual(github.releases, before)

    def test_existing_release_or_draft_and_moved_tag(self):
        category = f"a release or draft already exists for {TAG} (77)"
        for release in (dict(draft=True, assets=[]), dict(draft=False, assets=[])):
            self.refuse(Simulation(TAG, REVISION, [dict(release, id=77, tag_name=TAG)]), category)
        self.refuse(Simulation(TAG, OTHER), "the tag no longer points to the packaged commit")
        # Releases of other versions do not matter.
        github = Simulation(TAG, REVISION, [dict(id=77, tag_name="v9.8.6", draft=True, assets=[])])
        self.draft(github)
        self.assertEqual(len(github.releases), 2)

    def test_invalid_asset_ids_block_preflight_before_tag_filtering(self):
        asset = dict(id=42, name="other", size=10, state="uploaded")
        for assets in ([dict(asset, id=True)], [asset, dict(asset, name="another")]):
            other = dict(id=77, tag_name="v9.8.6", draft=True, assets=assets)
            self.refuse(Simulation(TAG, REVISION, [other]), "GitHub lookup")

    def test_unanswered_preflight_creates_nothing(self):
        """A failed or malformed answer is never read as an empty list."""
        valid = [[]], {"sha": REVISION}
        for case, answers in {
            "release list": [(1, None)], "no JSON": [(0, None)], "object": [(0, {"a": 1})],
            "empty object": [(0, {})], "empty page object": [(0, [{}])],
            "no pages": [(0, [])], "string": [(0, "")], "null page": [(0, [None])],
            "bad second page": [(0, [[], {}])],
            "null tag": [(0, [[dict(id=9, tag_name=None, draft=True, assets=[])]])],
            "blank tag": [(0, [[dict(id=9, tag_name=" ", draft=True, assets=[])]])],
            "bad asset": [(0, [[dict(id=9, tag_name="v1", draft=False, assets=[{}])]])],
            "unnamed release": [(0, [[{}]])], "tag": [(0, valid[0]), (1, None)],
            "tag without commit": [(0, valid[0]), (0, {})],
            "invalid commit": [(0, valid[0]), (0, {"sha": ""})],
            "tag list": [(0, valid[0]), (0, [])],
        }.items():
            calls = []

            def run(*args, answers=iter(answers)):
                calls.append(args[0])
                return self.github.answer(*next(answers))

            with self.subTest(case=case):
                with self.assertRaisesRegex(Failure, "^GitHub lookup$"):
                    release_draft.draft(GitHub(REPO, run), self.assemble())
                self.assertEqual(calls, ["api"] * len(answers))

    def unfinished(self, github, category):
        """The attempt fails with recovery steps and one write at most."""
        with self.assertRaises(Unfinished) as caught:
            self.draft(github)
        self.assertRegex(str(caught.exception), category)
        self.assertEqual(len(github.writes), 1)
        self.assertNotIn(str(self.temp), str(caught.exception) + caught.exception.recovery)
        self.assertIn("Leave existing releases and drafts intact", caught.exception.recovery)
        self.assertNotRegex(caught.exception.recovery.lower(), r"delete|remove|cleanup-tag")
        # Whatever is left blocks another attempt instead of being replaced.
        if github.releases:
            left = copy.deepcopy(github.releases)
            with self.assertRaisesRegex(Failure, "already exists"):
                self.draft(github)
            self.assertEqual((len(github.writes), github.releases), (1, left))
        return caught.exception.recovery

    def test_interrupted_upload_reports_recovery(self):
        names = archive.asset_names(VERSION)
        for at in range(4):
            with self.subTest(uploaded=at):
                recovery = self.unfinished(
                    Interrupted(TAG, REVISION, at=at),
                    re.escape("incomplete draft (missing " + ", missing ".join(names[at:]) + ")"))
                self.assertIn("Draft ID 1001", recovery)
                self.assertIn("Do not publish or retry", recovery)
        self.assertEqual(sum(call.args[0] for call in self.sleep.call_args_list),
                         4 * sum(release_draft.CONFIRM_DELAYS))

    def test_damaged_and_unfinished_uploads(self):
        class Damaged(Simulation):
            def upload(self, file):
                return b"x" if file.name == SUMS else super().upload(file)

        class Starting(Simulation):
            def create(self, *args):
                answer = super().create(*args)
                self.releases[0]["assets"][1]["state"] = "starter"
                return answer

        class Undigested(Simulation):
            def create(self, *args):
                answer = super().create(*args)
                self.releases[0]["assets"][0]["digest"] = None
                return answer

        class Extra(Simulation):
            def create(self, *args):
                answer = super().create(*args)
                assets = self.releases[0]["assets"]
                assets.append(dict(assets[0], id=1, name="other.zip"))
                return answer

        first, second, *_ = archive.asset_names(VERSION)
        for simulation, problem in ((Damaged, f"different bytes in {SUMS}"),
                                    (Starting, f"unfinished upload of {second}"),
                                    (Undigested, f"different bytes in {first}"),
                                    (Extra, "unexpected other.zip")):
            with self.subTest(problem=problem):
                self.unfinished(simulation(TAG, REVISION),
                                re.escape(f"incomplete draft ({problem})"))

    def test_no_visible_release_does_not_prove_absence(self):
        class Rejected(Simulation):
            def create(self, *args):
                return self.answer(1)

        recovery = self.unfinished(Rejected(TAG, REVISION), "^no release visible after upload$")
        self.assertIn("Inspect", recovery)

    def test_published_release_or_concurrent_draft_requires_inspection(self):
        class Published(Simulation):
            def create(self, *args):
                answer = super().create(*args)
                self.publish()
                return answer

        class Concurrent(Simulation):
            def create(self, *args):
                self.releases.append(dict(id=905, tag_name=TAG, draft=True, assets=[]))
                return self.answer(1)

        recovery = self.unfinished(Published(TAG, REVISION), "release 1001 is already published")
        self.assertNotIn("Draft ID", recovery)
        recovery = self.unfinished(Concurrent(TAG, REVISION), "incomplete draft")
        self.assertIn("Draft ID 905", recovery)

    def test_lost_response_and_late_listing_of_a_complete_draft(self):
        class Lost(Simulation):
            def create(self, *args):
                super().create(*args)
                return self.answer(1)

        self.assertEqual(self.draft(Lost(TAG, REVISION))["id"], 1001)

        class Late(Simulation):
            hidden = 2

            def lookup(self, path, paginated=False):
                found = super().lookup(path, paginated)
                if self.releases and path.startswith("releases") and self.hidden:
                    self.hidden -= 1
                    return [[]]
                return found

        github = Late(TAG, REVISION)
        self.assertEqual(self.draft(github)["id"], 1001)
        self.assertEqual(len(github.writes), 1)

    def test_tag_moved_or_release_added_during_the_write(self):
        class Moved(Simulation):
            def create(self, *args):
                self.revision = OTHER
                return super().create(*args)

        recovery = self.unfinished(Moved(TAG, REVISION), "^the tag moved while the draft")
        self.assertIn(REVISION, recovery)
        self.assertIn("Do not re-run", recovery)

        class Raced(Simulation):
            def create(self, *args):
                answer = super().create(*args)
                self.releases.append(dict(self.releases[0], id=2002))
                return answer

        recovery = self.unfinished(Raced(TAG, REVISION), "^more than one release")
        self.assertIn("1001, 2002", recovery)

        class Unreachable(Simulation):
            def lookup(self, path, paginated=False):
                if self.releases:
                    raise Failure("unreachable")
                return super().lookup(path, paginated)

        github = Unreachable(TAG, REVISION)
        with self.assertRaisesRegex(Unfinished, "^could not confirm the draft$") as caught:
            self.draft(github)
        self.assertIn("Inspect", caught.exception.recovery)
        self.assertNotIn("remove", caught.exception.recovery)
        self.assertEqual(len(github.writes), 1)


class Command(Release):
    def step(self, github, *step, **env):
        """One run of the command. Returns its status, output and output directory."""
        summary = self.temp / "summary"
        summary.write_text("")
        env = {"GITHUB_REPOSITORY": REPO, "GITHUB_REF_NAME": TAG, "GITHUB_REF": f"refs/tags/{TAG}",
               "QUALIFIED": json.dumps(self.qualified), "GITHUB_STEP_SUMMARY": str(summary),
               "GITHUB_OUTPUT": str(self.temp / "step-output"), **env}
        self.outputs += 1
        output = self.temp / f"command-{self.outputs}"
        args = ["release_draft", "--artifacts", str(self.artifacts), "--output", str(output),
                *map(str, step)]
        with (patch.dict(os.environ, env), patch("sys.argv", args),
              patch.object(release_draft, "run_gh", github),
              redirect_stdout(io.StringIO()) as out):
            status = release_draft.main()
        self.assertEqual(out.getvalue(), summary.read_text())
        self.assertNotIn(str(self.temp), out.getvalue())
        return status, out.getvalue(), output

    def main(self, github=None, **env):
        """Both steps of the release job: assemble for attestation, then draft."""
        github = github or self.github
        calls = len(github.calls)
        status, out, attested = self.step(github, "--assemble", **env)
        self.assertEqual(len(github.calls), calls)
        if status:
            return status, out
        self.assertIn("No GitHub call was made", out)
        status, out, _ = self.step(github, "--attested", attested, **env)
        return status, out

    def test_same_four_digests_from_rehearsal_through_attestation_and_draft(self):
        rehearsal = self.temp / "simulation"
        with redirect_stdout(io.StringIO()):
            draft_smoke.rehearse(self.artifacts, rehearsal, self.qualified)
        status, _, attested = self.step(self.github, "--assemble")
        self.assertEqual(status, 0)
        expected = {file.name: sha256(file.read_bytes()) for file in rehearsal.iterdir()}
        self.assertEqual(set(expected), set(archive.asset_names(VERSION)))
        for target in TARGETS:
            self.assertEqual(expected[self.path(target).name], sha256(self.path(target).read_bytes()))
        self.assertEqual({file.name: sha256(file.read_bytes()) for file in attested.iterdir()}, expected)
        status, _, _ = self.step(self.github, "--attested", attested)
        self.assertEqual(status, 0)
        draft, = self.github.releases
        self.assertEqual({asset["name"]: asset["digest"].removeprefix("sha256:")
                          for asset in draft["assets"]}, expected)
        published = self.github.publish()
        with patch.object(release_homebrew, "api", draft_smoke.homebrew_api(published, REVISION, VERSION)):
            receipt = release_homebrew.published(TAG, event=False).receipt
        self.assertEqual((self.temp / "step-output").read_text(), f"receipt={receipt}\n")

    def test_the_draft_holds_the_attested_bytes(self):
        _, _, attested = self.step(self.github, "--assemble")
        names = sorted(archive.asset_names(VERSION))
        self.assertEqual(sorted(os.listdir(attested)), names)
        original = (attested / SUMS).read_bytes()

        def changed(data):
            (attested / SUMS).write_bytes(data)

        def extra():
            (attested / "extra").write_bytes(b"")

        def missing():
            (attested / SUMS).unlink()

        def linked():
            (attested / SUMS).unlink()
            (attested / SUMS).symlink_to(self.temp / "sums")

        (self.temp / "sums").write_bytes(original)
        for change in (lambda: changed(original + b"\n"), lambda: changed(original[:-1] + b"x"),
                       extra, missing, linked):
            with self.subTest(change=change):
                change()
                status, out, _ = self.step(self.github, "--attested", attested)
                self.assertEqual(status, 1)
                self.assertIn("FAIL · attested files differ from the release files. "
                              "This job did not attempt", out)
                for name in os.listdir(attested):
                    if name not in names:
                        (attested / name).unlink()
                (attested / SUMS).unlink(missing_ok=True)
                changed(original)
        self.assertEqual(self.github.calls, [])
        status, out, _ = self.step(self.github, "--attested", attested)
        self.assertEqual((status, len(self.github.writes)), (0, 1))

    def test_one_step_must_be_named(self):
        for step in ((), ("--assemble", "--attested", self.temp)):
            with self.subTest(step=step), redirect_stderr(io.StringIO()), \
                    self.assertRaises(SystemExit) as stopped:
                self.step(self.github, *step)
            self.assertEqual(stopped.exception.code, 2)
        self.assertEqual(self.github.calls, [])

    def test_stale_listing_of_a_cancelled_upload_cannot_issue_another_receipt(self):
        class Stale(Simulation):
            def lookup(self, path, paginated=False):
                if not self.writes and path.startswith("releases?"):
                    return [[]]
                return super().lookup(path, paginated)

            def create(self, *args):
                return self.answer(code)

        previous = self.draft()
        for code in (0, 1):
            with self.subTest(code=code):
                stale = Stale(TAG, REVISION, [previous])
                status, out = self.main(stale)
                self.assertEqual((status, len(stale.writes)), (1, 1))
                self.assertIn("could not confirm this draft upload", out)
                self.assertIn("Do not publish or retry", out)
                self.assertFalse((self.temp / "step-output").exists())
                self.assertEqual(stale.releases, [previous])

    def test_lost_response_to_this_upload_still_issues_its_receipt(self):
        class Lost(Simulation):
            def create(self, *args):
                super().create(*args)
                return self.answer(1)

        status, _ = self.main(Lost(TAG, REVISION))
        self.assertEqual(status, 0)
        self.assertRegex((self.temp / "step-output").read_text(), r"^receipt=[0-9a-f]{64}\n$")

    def test_draft_is_held_until_receipt_and_attempt_succeed(self):
        status, out = self.main()
        self.assertEqual(status, 0)
        self.assertIn("Draft 1001 for v9.8.7 holds exactly these 4 files", out)
        self.assertIn("Hold the draft until Confirm draft and this Release attempt both succeed", out)
        self.assertNotIn("publish it by hand", out)
        self.assertEqual(len(self.github.writes), 1)

    def test_malformed_asset_ids_never_issue_a_receipt(self):
        class Broken(Simulation):
            def create(self, *args):
                result = super().create(*args)
                first, second, *_ = self.releases[0]["assets"]
                if case == "missing":
                    first.pop("id")
                else:
                    first["id"] = second["id"] if case == "duplicate" else case
                return result

        for case in ("missing", "duplicate", None, "5002", True, 0, -1):
            with self.subTest(case=case):
                github = Broken(TAG, REVISION)
                status, out = self.main(github)
                self.assertEqual((status, len(github.writes)), (1, 1))
                self.assertIn("could not confirm the draft", out)
                self.assertIn("Do not publish or retry", out)
                self.assertFalse((self.temp / "step-output").exists())

    def test_tag_must_name_the_packaged_version(self):
        for env in (dict(GITHUB_REF_NAME="v9.8.8", GITHUB_REF="refs/tags/v9.8.8"),
                    dict(GITHUB_REF="refs/heads/v9.8.7"),
                    dict(GITHUB_REF_NAME="main", GITHUB_REF="refs/heads/main")):
            with self.subTest(env=env):
                status, out = self.main(**env)
                self.assertEqual(status, 1)
                self.assertIn("FAIL · expected tag v9.8.7 from Cargo.toml. This job did not attempt", out)
        self.assertEqual(self.github.calls, [])

    def test_failures_explain_what_to_do(self):
        self.package(LINUX_ARM64, revision=OTHER)
        status, out = self.main()
        self.assertEqual((status, self.github.calls), (1, []))
        self.assertIn(f"FAIL · mixed revisions ({LINUX_ARM64.triple}). This job did not attempt", out)
        self.package(LINUX_ARM64)
        status, out = self.main(Interrupted(TAG, REVISION, at=2))
        self.assertEqual(status, 1)
        self.assertIn("Draft ID 1001", out)
        self.assertNotIn("DELETE", out)

    def test_malformed_readback_is_an_unknown_outcome(self):
        class Broken(Simulation):
            def lookup(self, path, paginated=False):
                if self.writes and path.startswith("releases?"):
                    return self.reply
                return super().lookup(path, paginated)

        release = dict(id=1001, tag_name=TAG, draft=True, assets=[])
        for reply in ({}, [{}], [], [[dict(release, id=True)]], [[dict(release, draft=1)]],
                      [[dict(release, published_at="2026-01-01")]],
                      *([[dict(release, assets=assets)]] for assets in
                        (None, {}, [{}], [None], [dict(name=[], size=1, state="uploaded")]))):
            with self.subTest(reply=reply):
                github = Broken(TAG, REVISION)
                github.reply = reply
                status, out = self.main(github)
                self.assertEqual((status, len(github.writes), len(github.releases)), (1, 1, 1))
                self.assertIn("could not confirm the draft", out)
                self.assertIn("Inspect", out)
                self.assertNotRegex(out, "nothing to remove|DELETE|did not attempt")


class Homebrew(Release):
    """The draft's own metadata, once published, is what Homebrew accepts."""

    def published(self, change=lambda assets: assets):
        release = self.github.releases[0]
        release = dict(release, draft=False, published_at="2026-01-01",
                       assets=change(copy.deepcopy(release["assets"])))
        api = draft_smoke.homebrew_api(release, REVISION, VERSION)
        with patch.object(release_homebrew, "api", api):
            return release_homebrew.published(TAG, event=False)

    def test_assembled_release_passes_validation_in_any_order(self):
        self.draft()
        release = self.published()
        release_homebrew.verify(self.temp / "release-1", release)
        for target in TARGETS:
            name = archive.archive_name(VERSION, target)
            self.assertEqual(release.digests[name], sha256(self.path(target).read_bytes()))
            self.assertIn(name.encode(), release.ruby)
        self.assertEqual(self.published(lambda assets: assets[::-1]), release)

    def test_every_changed_asset_invalidates_the_evidence(self):
        self.draft()
        proof = self.published().proof(REVISION)
        for index in range(4):
            def change(assets):
                assets[index]["digest"] = "sha256:" + "0" * 64
                return assets

            changed = self.published(change)
            with self.subTest(asset=index):
                self.assertNotEqual(changed.proof(REVISION), proof)
                with self.assertRaises(Failure):
                    release_homebrew.verify(self.temp / "release-1", changed)

    def test_rehearsal_uses_the_production_path(self):
        self.enterContext(patch.object(draft_smoke.release_draft, "NOTES", release_draft.NOTES))
        with redirect_stdout(io.StringIO()) as out:
            draft_smoke.rehearse(self.artifacts, self.temp / "rehearsal", self.qualified)
        text = out.getvalue()
        self.assertEqual(text.count("  gh release create"), 1)
        self.assertIn("Homebrew validation accepts all three archives with the assets in any order", text)
        self.assertNotIn(str(self.temp), text)


class Notes(Release):
    def setUp(self):
        super().setUp()
        self.notes = self.assemble().notes.read_text()
        self.flat = " ".join(self.notes.split())

    def test_every_archive_has_its_own_rehearsed_commands(self):
        for target in TARGETS:
            name = archive.archive_name(VERSION, target)
            with self.subTest(target=target.triple):
                verify, extract = (
                    "".join(f"    {line}\n" for line in archive.fill(
                        archive.STEPS[step], VERSION, target).splitlines())
                    for step in ("verify", "extract"))
                self.assertEqual((self.notes.count(verify), self.notes.count(extract)), (1, 1))
                self.assertLess(self.notes.index(verify), self.notes.index(f"**{name}: OK**"))
                self.assertLess(self.notes.index(f"**{name}: OK**"), self.notes.index(extract))
                self.assertIn(f"`{name}` | {TESTED[target]} |", self.notes)

    def test_requirements_provenance_and_fallback(self):
        for phrase in (f"built from commit {REVISION}", "Source code archives are separate",
                       "Gatekeeper", "Developer ID", "cannot show who published",
                       "glibc 2.35 or later", "kernel 5.8 or later", "`which -a sweep`",
                       "leave quarantine and security settings intact",
                       f"/blob/{REVISION}/README.md#install-from-source"):
            with self.subTest(phrase=phrase):
                self.assertIn(phrase, self.flat)
        for phrase in WEAKENING:
            self.assertNotIn(phrase, self.notes)
        self.assertIsNone(re.search(r"@[A-Z0-9_]+@", self.notes))
        commands = [f"git clone https://github.com/{REPO}.git sweep-source", "cd sweep-source",
                    f"git checkout --detach {REVISION}", "rustup toolchain install",
                    "cargo install --locked --path ."]
        self.assertIn(" &&\n    ".join(commands) + "\n", self.notes)
        # The anchors and headings that the notes link to exist.
        readme = (ROOT / "README.md").read_text()
        for anchor in re.findall(r"README\.md#([a-z-]+)", self.notes):
            heading = anchor.replace("-", " ")
            self.assertIn(f"## {heading}\n", readme.lower())

    def test_template_names_exactly_the_known_values(self):
        template = release_draft.NOTES.read_text()
        packages = self.assemble().packages
        for changed in (template + "@OTHER@\n", template.replace("@GLIBC@", "2.35")):
            with self.assertRaisesRegex(Failure, "^release notes template$"):
                release_draft.render_notes(changed, REPO, VERSION, REVISION, packages)


class Workflows(unittest.TestCase):
    """Only one job can write, and it waits for every package."""

    def setUp(self):
        self.texts = {path.name: path.read_text()
                      for path in (ROOT / ".github/workflows").glob("*.yml")}

    def test_only_the_draft_job_can_write_a_release(self):
        release, package = self.texts["release.yml"], self.texts["package.yml"]
        self.assertEqual(release.count("contents: write"), 1)
        header, jobs = release.split("\njobs:\n", 1)
        self.assertIn("permissions:\n  contents: read\n", header)
        writer = jobs[jobs.index("\n  draft:\n"):]
        self.assertIn("contents: write", writer)
        # Every write scope of the workflow belongs to that job.
        self.assertEqual(re.findall(r"\S+: write", release),
                         ["attestations: write", "contents: write", "id-token: write"])
        self.assertNotIn(": write", jobs[:jobs.index("\n  draft:\n")])
        self.assertIn("needs: [tag, qualify]", writer)
        self.assertIn("if: success() && needs.qualify.outputs.qualified != ''", writer.split("steps:")[0])
        self.assertNotIn(": write", package)
        self.assertIn("permissions:\n  contents: read\n", package)
        self.assertNotIn("secrets", package)
        for name, text in self.texts.items():
            with self.subTest(workflow=name):
                self.assertNotIn("gh release", text)
                self.assertEqual("scripts/release_draft.py" in text, name == "release.yml")

    def test_uploads_are_staged_and_tags_always_require_encryption(self):
        package = self.texts["package.yml"]
        self.assertIn("scripts/release_transfer.py --stage", package)
        self.assertIn("vars.SWEEP_PACKAGE_CERT", package)
        self.assertNotIn("SWEEP_PACKAGE_KEY", package)
        self.assertEqual(package.count("actions/upload-artifact"), 1)
        upload = package.split("actions/upload-artifact")[1]
        self.assertIn("path: ${{ runner.temp }}/transfer/\n", upload)
        self.assertNotIn("/package/", upload)
        release = self.texts["release.yml"]
        self.assertNotIn("records-only", release)
        self.assertIn('[[ -z "$SWEEP_PACKAGE_CERT" ]]', release)
        self.assertLess(release.index("--unseal"), release.index("scripts/release_draft.py"))
        qualify = self.texts["qualify.yml"]
        self.assertIn("draft_smoke.py --records", qualify)
        self.assertIn("if: ${{ needs.transfer.outputs.records-only == 'false' }}", qualify)
        for text in (qualify, release):
            before, draft = text.split("\n  draft:\n")
            # Naming the key for the called workflow is the only other use.
            handoff = ("    secrets:\n"
                       "      SWEEP_PACKAGE_KEY: ${{ secrets.SWEEP_PACKAGE_KEY }}\n")
            self.assertEqual(before.count(handoff), int(text is release))
            self.assertNotIn("secrets.SWEEP_PACKAGE_KEY", before.replace(handoff, ""))
            self.assertEqual(draft.count("secrets.SWEEP_PACKAGE_KEY"), 1)
            self.assertIn("scripts/release_transfer.py --unseal", draft)

    def test_only_the_draft_jobs_name_the_environment_of_the_key(self):
        """GitHub passes an empty environment secret to a job that names no environment."""
        real = "needs.transfer.outputs.records-only == 'false'"
        names = {"release.yml": "package-transfer",
                 "qualify.yml": "${{ " + real + " && 'package-transfer' || '' }}"}
        for workflow, text in self.texts.items():
            with self.subTest(workflow=workflow):
                self.assertEqual(text.count("package-transfer"), int(workflow in names))
        for workflow, name in names.items():
            with self.subTest(workflow=workflow):
                header = self.texts[workflow].split("\n  draft:\n")[1].split("    steps:\n")[0]
                self.assertIn(f"    environment:\n      name: {name}\n      deployment: false\n",
                              header)

    def test_files_are_attested_before_the_draft_exists(self):
        writer = self.texts["release.yml"].split("\n  draft:\n")[1]
        assemble, attest, draft = (writer.index(text) for text in (
            "scripts/release_draft.py --assemble",
            "uses: actions/attest-build-provenance@",
            '--attested "$RUNNER_TEMP/attested"'))
        self.assertLess(assemble, attest)
        self.assertLess(attest, draft)
        self.assertIn("subject-path: ${{ runner.temp }}/attested/*\n", writer)
        self.assertIn('--output "$RUNNER_TEMP/attested"', writer[assemble:attest])
        # Only the step that calls GitHub holds the token.
        self.assertEqual(writer.count("GH_TOKEN"), 1)
        self.assertGreater(writer.index("GH_TOKEN"), attest)
        self.assertEqual(writer.count("scripts/release_draft.py"), 2)

    def test_tag_commit_is_what_gets_packaged(self):
        release = self.texts["release.yml"]
        self.assertIn("tags: ['v*']", release)
        self.assertIn("!github.event.deleted", release)
        self.assertIn("uses: ./.github/workflows/qualify.yml", release)
        qualify = self.texts["qualify.yml"]
        self.assertIn("uses: ./.github/workflows/package.yml", qualify)
        self.assertEqual(re.findall(r"\bref: (.*)", self.texts["package.yml"]),
                         ["${{ github.sha }}"])
        self.assertIn("QUALIFIED: ${{ toJSON(needs.package.outputs) }}", qualify)
        self.assertEqual(release.count("QUALIFIED: ${{ needs.qualify.outputs.qualified }}"), 2)

    def test_matrix_and_outputs_name_every_target(self):
        package = self.texts["package.yml"]
        triples = sorted(target.triple for target in TARGETS)
        self.assertEqual(sorted(re.findall(r"- target: (\S+)", package)), triples)
        for triple in triples:
            self.assertIn(f"value: ${{{{ jobs.package.outputs.{triple} }}}}", package)
            self.assertIn(f"{triple}: ${{{{ steps.record.outputs.{triple} }}}}", package)
        self.assertIn(f"name: {ARTIFACT}${{{{ matrix.target }}}}", package)
        self.assertIn(RECORD, package)


if __name__ == "__main__":
    unittest.main()
