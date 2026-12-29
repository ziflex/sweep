#!/usr/bin/env python3
"""Rehearse the release draft with qualified packages or fixtures and a simulated GitHub.

Nothing here can reach GitHub. The stand-in answers the same `gh` calls from
memory and records them, and test_release_draft.py uses it for failures.
"""

import argparse
import base64
import copy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch

import release_archive as archive
from release_archive import MACOS, TARGETS, Failure, require, sha256
import release_draft
import release_homebrew
import release_linux as linux
from test_release_archive import REVISION, entry, macho, write_zip
from test_release_linux import MTIME, elf

REPO = release_homebrew.REPO
CREATE = ("release", "create")


def payload(target, revision=REVISION, obligations="None.\n", **change):
    return {
        "sweep": macho() if target == MACOS else elf(target),
        "LICENSE": b"MIT License\n",
        "INSTALL.txt": f"Sweep\n\nBuilt from commit {revision}.\n".encode(),
        "THIRD-PARTY-NOTICES.txt":
            (archive.OPEN_SECTION + obligations + archive.CRATES_SECTION).encode(),
        **change,
    }


def pack(target, version, members, path):
    package = archive.package_name(version, target)
    if target == MACOS:
        write_zip(path, [entry(package + "/", mode=0o755, kind=0o040000),
                         *(entry(f"{package}/{name}", members[name], mode)
                           for name, mode in archive.MODES.items())])
        return
    with tempfile.TemporaryDirectory() as top:
        for name, data in members.items():
            (Path(top) / name).write_bytes(data)
        path.write_bytes(linux.pack(Path(top), version, target, MTIME))


class Simulation:
    """GitHub's side of a release: one tag, its commit and the releases."""

    def __init__(self, tag, revision, releases=()):
        self.tag, self.revision = tag, revision
        self.releases = list(releases)
        self.calls = []

    @property
    def writes(self):
        return [call for call in self.calls if call[0] != "api" or "--method" in call]

    def __call__(self, *args):
        """Stands in for release_draft.run_gh."""
        self.calls.append(args)
        if args[:2] == CREATE:
            return self.create(*args[2:])
        require(args[0] == "api" and args[-1].startswith(f"repos/{REPO}/"), "unexpected gh call")
        path = args[-1].removeprefix(f"repos/{REPO}/")
        return self.answer(0, self.lookup(path, "--paginate" in args))

    def answer(self, code, body=None):
        return subprocess.CompletedProcess([], code, b"" if body is None
                                           else json.dumps(body).encode(), b"")

    def lookup(self, path, paginated=False):
        if path == "releases?per_page=100":
            require(paginated, "incomplete release list")
            return [copy.deepcopy(self.releases)]
        if path == f"commits/refs/tags/{self.tag}":
            return {"sha": self.revision}
        raise Failure("unexpected gh call")

    def create(self, tag, *args):
        files, options = [], list(args)
        while options and not options[0].startswith("--"):
            files.append(Path(options.pop(0)))
        require("--draft" in options and "--verify-tag" in options and tag == self.tag,
                "unexpected draft request")
        release = {"id": 1001 + len(self.releases), "tag_name": tag, "draft": True,
                   "prerelease": False, "published_at": None, "assets": [],
                   "name": options[options.index("--title") + 1],
                   "body": Path(options[options.index("--notes-file") + 1]).read_text()}
        self.releases.append(release)
        for file in files:
            data = self.upload(file)
            if data is None:
                return self.answer(1)
            release["assets"].append({
                "id": 5001 + len(release["assets"]), "name": file.name, "state": "uploaded",
                "size": len(data), "digest": f"sha256:{sha256(data)}",
                "browser_download_url": f"https://github.com/{REPO}/releases/download/{tag}/"
                                        + file.name})
        return self.answer(0)

    def upload(self, file):
        """What GitHub receives. None interrupts the command."""
        return file.read_bytes()

    def publish(self):
        """The maintainer's step, on this simulated release only."""
        release, = self.releases
        release.update(draft=False, published_at="2026-01-01T00:00:00Z")
        return release


def homebrew_api(release, revision, version):
    """Published release metadata as release_homebrew.api returns it."""
    manifest = f'[package]\nname = "{archive.CARGO_PACKAGE}"\nversion = "{version}"\n'
    answers = {
        f"releases/tags/v{version}": release,
        f"commits/refs/tags/v{version}": {"sha": revision},
        f"contents/Cargo.toml?ref={revision}": {
            "content": base64.b64encode(manifest.encode()).decode()},
    }
    return lambda path, **_: copy.deepcopy(answers[path])


def rehearse(artifacts, output, qualified):
    version, revision = release_draft.checkout_identity()
    assembly = release_draft.assemble(artifacts, output, REPO, version, revision, qualified)
    print(release_draft.provenance(assembly), flush=True)

    simulated = Simulation(assembly.tag, revision)
    github = release_draft.GitHub(REPO, simulated)
    with patch.object(release_draft, "CONFIRM_DELAYS", (0,)):
        release = release_draft.draft(github, assembly)
        request, = simulated.writes
        files = request[3:3 + len(assembly.assets)]
        require([Path(file).name for file in files] == archive.asset_names(version)
                and request[3 + len(files)] == "--repo", "draft request")
        require(release["draft"] is True and len(release["assets"]) == 4, "simulated draft")
        try:
            release_draft.draft(github, assembly)
        except Failure as error:
            require("already exists" in str(error) and simulated.writes == [request],
                    "repeated draft")
        else:
            raise Failure("repeated draft")
    print("Simulated GitHub calls (nothing was sent):")
    for call in simulated.calls:
        print("  gh", *(Path(arg).name if arg.startswith(str(output.parent)) else arg
                        for arg in call))

    if not release_homebrew.VERSION.fullmatch(version):
        print(f"Homebrew takes stable versions only, so {version} ends here")
        return
    published = simulated.publish()
    proofs = set()
    for assets in (published["assets"], published["assets"][::-1]):
        api = homebrew_api(dict(published, assets=assets), revision, version)
        with patch.object(release_homebrew, "api", api):
            checked = release_homebrew.published(assembly.tag, event=False)
        release_homebrew.verify(output, checked)
        proofs.add(checked.proof(revision))
    require(len(proofs) == 1, "asset order changed the proof")
    print("Homebrew validation accepts all three archives with the assets in any order · "
          f"proof {proofs.pop()}")


def rehearse_records(records, output, qualified):
    """CI without a transfer key checks real records and assembles only fixtures."""
    version, revision = release_draft.checkout_identity()
    release_draft.check_jobs(records, qualified)
    for target in archive.TARGETS:
        directory = records / (release_draft.ARTIFACT + target.triple)
        record = release_draft.load_record(directory, target, qualified[target.triple], version,
                                           revision, records_only=True)
        print(f"Qualified on its native runner: {target.triple} · {record['archive']['sha256']}")

    print("Record-only rehearsal. All following archive bytes and digests are synthetic.")
    with tempfile.TemporaryDirectory() as lab:
        fixtures = Path(lab)
        digests = {}
        for target in archive.TARGETS:
            directory = fixtures / (release_draft.ARTIFACT + target.triple)
            directory.mkdir()
            members = payload(target, revision)
            path = directory / archive.archive_name(version, target)
            pack(target, version, members, path)
            data = archive.record_bytes(
                target, version, revision, path.name, path.read_bytes(),
                {name: (len(raw), sha256(raw)) for name, raw in members.items()},
                {"Tested": "synthetic fixture"})
            (directory / archive.RECORD).write_bytes(data)
            # Only this private simulation uses fixture identities. The job
            # forwards the original native outputs after the simulation.
            _, digests[target.triple] = release_draft.qualification(data, target, version, revision)
        rehearse(fixtures, output, digests)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--artifacts", type=Path)
    source.add_argument("--records", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        qualified = json.loads(os.environ["QUALIFIED"])
        if args.records:
            rehearse_records(args.records, args.output, qualified)
        else:
            rehearse(args.artifacts, args.output, qualified)
    except Failure as error:
        print(f"FAIL · {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
