#!/usr/bin/env python3
"""Resolve a stable release and verify its four public downloads as data."""

import argparse
import base64
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib

import release_archive as archive
from release_archive import SUMS, Failure, require, sha256
import release_draft
from homebrew_formula import DIGEST, FORMULA, REPO, VERSION, check_formula, formula, url, version_of

MAIN = "refs/heads/main"
RELEASE_WORKFLOW = ".github/workflows/release.yml"
SIGNER = f"{REPO}/{RELEASE_WORKFLOW}"
WEB = f"https://github.com/{REPO}"
INVOCATION = re.compile(re.escape(WEB) + r"/actions/runs/([1-9][0-9]{0,19})/attempts/([1-9][0-9]{0,19})")


@dataclass(frozen=True)
class Release:
    version: str
    revision: str
    release_id: int
    # All four, in the order of archive.asset_names() and not GitHub's. Each
    # entry pins ID, size and SHA-256.
    assets: tuple

    @property
    def pins(self):
        return dict(zip(archive.asset_names(self.version), self.assets, strict=True))

    @property
    def digests(self):
        """GitHub's SHA-256 of each archive the formula can install."""
        return {name: pin[2] for name, pin in self.pins.items() if name != SUMS}

    @property
    def ruby(self):
        ruby = formula(self.version, self.digests)
        check_formula(self.version, self.digests, ruby)
        return ruby

    @property
    def receipt(self):
        return release_draft.upload_receipt(self.version, self.revision, self.release_id, self.pins)

    def proof(self, source):
        # Preserve the original public proof, including the checked-out main
        # revision, the peeled tag commit, all four assets and the whole Ruby.
        identity = [source, self.version, self.revision, self.release_id, self.assets]
        return sha256(json.dumps(identity).encode() + self.ruby)


def api(path, *, method="GET", data=None, paginate=False):
    args = ["gh", "api", f"repos/{REPO}/{path}", "--method", method]
    if paginate:
        args.extend(["--paginate", "--slurp"])
    if data is not None:
        args.extend(["--input", "-"])
    result = json.loads(subprocess.check_output(
        args, input=None if data is None else json.dumps(data).encode()))
    return [item for page in result for item in page] if paginate else result


def published(tag, *, event=True):
    version = version_of(tag)
    release = api(f"releases/tags/{tag}")
    require(type(release["id"]) is int and release["id"] > 0
            and release["tag_name"] == tag and release["published_at"]
            and release["draft"] is False and release["prerelease"] is False,
            "expected a published stable release")
    revision = api(f"commits/refs/tags/{tag}")["sha"]
    require(archive.REVISION.fullmatch(revision), "tag commit")
    if event and os.environ.get("GITHUB_EVENT_NAME") == "release":
        require(str(release["id"]) == os.environ["RELEASE_ID"]
                and revision == os.environ["GITHUB_SHA"], "release or tag moved")
    manifest = api(f"contents/Cargo.toml?ref={revision}")
    package = tomllib.loads(base64.b64decode(manifest["content"]).decode())["package"]
    require(package["name"] == archive.CARGO_PACKAGE and package["version"] == version, "tag/package mismatch")

    assets = release["assets"]
    names = archive.asset_names(version)
    require(isinstance(assets, list) and len(assets) == len(names),
            "expected only the three archives and SHA256SUMS")
    pins = []
    for name in names:
        limit = 4096 if name == SUMS else archive.MAX_ARCHIVE
        matches = [a for a in assets if a["name"] == name]
        require(len(matches) == 1, "missing or duplicate release asset")
        asset = matches[0]
        require(type(asset["id"]) is int and asset["id"] > 0
                and asset["state"] == "uploaded" and type(asset["size"]) is int and 0 < asset["size"] <= limit
                and asset["browser_download_url"] == url(version, name), "release asset metadata")
        digest = asset.get("digest") or ""
        require(re.fullmatch("sha256:[0-9a-f]{64}", digest), "missing GitHub SHA-256")
        pins.append((asset["id"], asset["size"], digest[7:]))
    require(len({pin[0] for pin in pins}) == len(names), "duplicate asset ID")
    return Release(version, revision, release["id"], tuple(pins))


def inspect_package(directory, version, target):
    """One archive against its row of a complete SHA256SUMS, then its contents."""
    path = directory / archive.archive_name(version, target)
    digest = archive.check_sums(directory / SUMS, path, version)
    members = release_draft.inspect(path, version, target)
    return digest, members, archive.package_revision(members)


def verify(directory, release):
    """Check the complete download before asking for any signed statements."""
    for name, (_, size, digest) in release.pins.items():
        file = directory / name
        require(file.is_file() and not file.is_symlink() and file.stat().st_size == size
                and sha256(file.read_bytes()) == digest, "GitHub asset mismatch")
    require(archive.read_sums(directory / SUMS, release.version) == release.digests,
            "SHA256SUMS differs from GitHub's digests")
    for target in archive.TARGETS:
        _, _, revision = inspect_package(directory, release.version, target)
        require(revision == release.revision, "package revision mismatch")


def attested_attempts(results, release):
    """Use the verified certificate's invocation, never an unverified bundle or a run search."""
    ref = f"refs/tags/v{release.version}"
    expected = {name: {"sha256": pin[2]} for name, pin in release.pins.items()}
    attempts = set()
    require(isinstance(results, list), "expected verified attestations")
    for result in results:
        verified = result["verificationResult"]
        cert = verified["signature"]["certificate"]
        statement = verified["statement"]
        invocation = cert["runInvocationURI"]
        match = INVOCATION.fullmatch(invocation)
        require(match and cert["runnerEnvironment"] == "github-hosted" and cert["buildTrigger"] == "push"
                and cert["buildSignerURI"] == f"https://github.com/{SIGNER}@{ref}"
                and cert["sourceRepositoryURI"] == WEB and cert["sourceRepositoryRef"] == ref
                and cert["sourceRepositoryDigest"] == release.revision
                and statement["predicateType"] == "https://slsa.dev/provenance/v1"
                and statement["predicate"]["runDetails"]["metadata"]["invocationId"] == invocation,
                "unexpected Release signer or invocation")
        # A retry may have attested a different set containing this same
        # archive. Only a statement for exactly these four subjects counts.
        subjects = statement["subject"]
        if len(subjects) == len(expected) and {s["name"]: s["digest"] for s in subjects} == expected:
            attempts.add((int(match[1]), int(match[2])))
    return attempts


def check_provenance(directory, release):
    """Retain only Release attempts attesting all four, independently verified files."""
    common = None
    for name in release.pins:
        found = subprocess.run(
            ["gh", "attestation", "verify", directory / name, "--repo", REPO,
             "--signer-workflow", SIGNER, "--source-ref", f"refs/tags/v{release.version}",
             "--source-digest", release.revision, "--deny-self-hosted-runners", "--format", "json"],
            check=False, stdout=subprocess.PIPE)
        require(found.returncode == 0, f"no valid build provenance for {name}")
        try:
            attempts = attested_attempts(json.loads(found.stdout), release)
        except (ValueError, KeyError, TypeError, AttributeError):
            raise Failure(f"invalid build provenance for {name}") from None
        common = attempts if common is None else common & attempts
        require(common, f"no common Release attestation for {name}")
    return sorted(common)


def public_checks(release):
    """Download each file once into an empty directory. Never run the payload or Ruby."""
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        for name, (_, size, _) in release.pins.items():
            subprocess.run(["curl", "--disable", "--fail", "--silent", "--show-error", "--location",
                            "--proto", "=https", "--proto-redir", "=https", "--max-filesize", str(size),
                            "--output", directory / name, url(release.version, name)],
                           check=True, env={"PATH": os.environ["PATH"]})
        verify(directory, release)
        return check_provenance(directory, release)


def git(repo, *args, **kwargs):
    return subprocess.check_output(["git", *args], cwd=repo, **kwargs)


def requested_tag():
    require(os.environ["GITHUB_REPOSITORY"] == REPO, "unexpected repository")
    event = os.environ["GITHUB_EVENT_NAME"]
    require(event == "release" or (event == "workflow_dispatch" and os.environ["GITHUB_REF"] == MAIN),
            "expected release publication or manual retry from main")
    tag = os.environ["RELEASE_TAG"]
    version_of(tag)
    return tag


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--resolve", action="store_true", help="pin the release, Ruby and checkout")
    mode.add_argument("--verify", action="store_true", help="verify the four pinned downloads")
    args = parser.parse_args()
    tag = requested_tag()
    source = git(Path.cwd(), "rev-parse", "HEAD").decode().strip()
    release = published(tag)
    proof = release.proof(source)
    if args.resolve:
        print(f"Sweep {tag} at {release.revision}, release {release.release_id}, main {source}")
        result = f"proof={proof}"
    else:
        require(proof == os.environ["RESOLVED_PROOF"], "release or formula changed during this run")
        attempts = public_checks(release)
        for name, (asset, size, digest) in release.pins.items():
            print(f"Verified {name} · asset {asset} · {size} bytes · {digest}")
        result = "attested=" + json.dumps(attempts)
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(result, file=output)


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Homebrew validation stopped: {error}") from None
