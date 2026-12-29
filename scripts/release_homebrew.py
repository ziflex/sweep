#!/usr/bin/env python3
"""Verify all four public assets and recover signed Release invocations."""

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
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, SUMS, Failure, require, sha256
import release_draft

REPO = "ziflex/sweep"
FORMULA = "Formula/sweep.rb"
MAIN = "refs/heads/main"
# The workflow whose draft job attests the release files.
SIGNER = f"{REPO}/.github/workflows/release.yml"
NUMBER = r"(?:0|[1-9][0-9]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}")
DIGEST = re.compile("[0-9a-f]{64}")


def version_of(tag):
    require(tag.startswith("v") and VERSION.fullmatch(tag[1:]), "expected stable tag vX.Y.Z")
    return tag[1:]


def url(version, name):
    return f"https://github.com/{REPO}/releases/download/v{version}/{name}"


def formula(version, digests):
    """The tap's one formula. digests maps all three archive names to their SHA-256.

    Every job renders the same bytes, whatever its own platform. Homebrew
    applies on_macos to Intel Macs too, so the requirement there refuses them.
    Without any URL the formula would fail to load instead, on every host
    that checks the tap for all systems.
    """
    require(VERSION.fullmatch(version) and digests.keys() == set(archive.archive_names(version))
            and all(DIGEST.fullmatch(digest) for digest in digests.values()), "formula inputs")
    mac, arm, intel = (archive.archive_name(version, target)
                       for target in (MACOS, LINUX_ARM64, LINUX_X86_64))
    return f'''class Sweep < Formula
  desc "Storage analyzer for developer machines"
  homepage "https://github.com/{REPO}"
  version "{version}"
  license "MIT"

  on_macos do
    depends_on arch: :arm64
    url "{url(version, mac)}"
    sha256 "{digests[mac]}"
  end

  on_linux do
    on_arm do
      depends_on arch: :arm64
      url "{url(version, arm)}"
      sha256 "{digests[arm]}"
    end
    on_intel do
      depends_on arch: :x86_64
      url "{url(version, intel)}"
      sha256 "{digests[intel]}"
    end
  end

  def install
    bin.install "sweep"
    doc.install "LICENSE", "THIRD-PARTY-NOTICES.txt"
  end

  test do
    assert_match "sweep #{{version}} (commit ", shell_output("#{{bin}}/sweep version")
    assert_match "Usage: sweep", shell_output("#{{bin}}/sweep --help")
    (testpath/"fixture").mkpath
    (testpath/"fixture/sample").write "sweep"
    report = JSON.parse(shell_output("#{{bin}}/sweep scan fixture --json --no-progress"))
    assert_equal "scan", report.fetch("kind")
    assert_equal 1, report.fetch("schema_version")
    assert_equal true, report.dig("scan", "complete")
    assert_equal 1, report.dig("totals", "files")
  end
end
'''.encode("ascii")


def native_digests(version, target, digest):
    name = archive.archive_name(version, target)
    return {other: digest if other == name else sha256(other.encode())
            for other in archive.archive_names(version)}


def binding(version, revision, target, size, digest, *, public=None):
    """Reproduce the package runner's formula before its one loopback substitution."""
    name = archive.archive_name(version, target)
    digests = native_digests(version, target, digest)
    ruby = formula(version, digests)
    if public is not None:
        # Restore only the other two checksum lines. Require exact platform
        # order, URL and digest pairs, including the target's real digest.
        restored = public.ruby
        for other, value in public.digests.items():
            pair = f'url "{url(version, other)}"\n'.encode()
            indent = b"    " if other == archive.archive_name(version, MACOS) else b"      "
            field = pair + indent + f'sha256 "{value}"'.encode()
            require(restored.count(field) == 1, "formula URL or checksum mapping")
            if other != name:
                restored = restored.replace(field, pair + indent + f'sha256 "{digests[other]}"'.encode())
        require(restored == ruby, "untested production formula logic")
    identity = [version, revision, target.triple, name, size, digest]
    return digest + " " + sha256(json.dumps(identity).encode() + ruby)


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
        return formula(self.version, self.digests)

    def proof(self, source):
        # Bind public verification to the checked-out main and all four assets.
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
    require(release["tag_name"] == tag and release["published_at"]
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

    release_draft.check_release(release)
    assets = release["assets"]
    names = archive.asset_names(version)
    require(len(assets) == len(names), "expected only the three archives and SHA256SUMS")
    pins = []
    for name in names:
        limit = 4096 if name == SUMS else archive.MAX_ARCHIVE
        matches = [a for a in assets if a["name"] == name]
        require(len(matches) == 1, "missing or duplicate release asset")
        asset = matches[0]
        require(asset["state"] == "uploaded" and 0 < asset["size"] <= limit
                and asset["browser_download_url"] == url(version, name), "release asset metadata")
        digest = asset.get("digest") or ""
        require(re.fullmatch("sha256:[0-9a-f]{64}", digest), "missing GitHub SHA-256")
        require(type(asset["id"]) is int and asset["id"] > 0
                and all(asset["id"] != pin[0] for pin in pins), "invalid or repeated asset ID")
        pins.append((asset["id"], asset["size"], digest[7:]))
    return Release(version, revision, release["id"], tuple(pins))


def inspect_package(directory, version, target):
    """One archive against its row of a complete SHA256SUMS, then its contents."""
    path = directory / archive.archive_name(version, target)
    digest = archive.check_sums(directory / SUMS, path, version)
    members = release_draft.inspect(path, version, target)
    return digest, members, archive.package_revision(members)


def downloads(release, target):
    """The files needed to inspect one platform."""
    return archive.archive_name(release.version, target), SUMS


def verify(directory, release, target):
    for name in downloads(release, target):
        file, (_, size, digest) = directory / name, release.pins[name]
        require(file.is_file() and not file.is_symlink() and file.stat().st_size == size
                and sha256(file.read_bytes()) == digest, "GitHub asset mismatch")
    require(archive.read_sums(directory / SUMS, release.version) == release.digests,
            "SHA256SUMS differs from GitHub's digests")
    _, _, revision = inspect_package(directory, release.version, target)
    require(revision == release.revision, "package revision mismatch")


def invocations(output, release):
    """Use only gh's verified SLSA statements, never a lookup by commit or tag."""
    expected = {name: {"sha256": pin[2]} for name, pin in release.pins.items()}
    found = set()
    for result in json.loads(output):
        statement = result["verificationResult"]["statement"]
        subjects = statement["subject"]
        if (statement["predicateType"] != "https://slsa.dev/provenance/v1"
                or len(subjects) != len(expected)
                or {item["name"]: item["digest"] for item in subjects} != expected):
            continue
        invocation = statement["predicate"]["runDetails"]["metadata"]["invocationId"]
        match = re.fullmatch(rf"https://github\.com/{REPO}/actions/runs/([1-9][0-9]*)/attempts/([1-9][0-9]*)",
                             invocation)
        require(match, "invalid Release invocation")
        found.add("/".join(match.groups()))
    return found


def verify_public(release):
    """One fresh download per public URL. No extraction to disk or execution."""
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        for name, (_, size, _) in release.pins.items():
            subprocess.run(["curl", "--disable", "--fail", "--silent", "--show-error", "--location",
                            "--proto", "=https", "--max-filesize", str(size),
                            "--output", directory / name, url(release.version, name)], check=True)
        for target in archive.TARGETS:
            verify(directory, release, target)
        origins = []
        for name in release.pins:
            result = subprocess.run(
                ["gh", "attestation", "verify", directory / name, "--repo", REPO,
                 "--signer-workflow", SIGNER, "--source-ref", f"refs/tags/v{release.version}",
                 "--source-digest", release.revision, "--deny-self-hosted-runners", "--format", "json"],
                check=False, stdout=subprocess.PIPE)
            require(result.returncode == 0, f"no valid build provenance for {name}")
            try:
                origins.append(invocations(result.stdout, release))
            except (ValueError, KeyError, TypeError):
                raise Failure(f"malformed verified provenance for {name}") from None
        common = set.intersection(*origins)
        require(common, "no common Release invocation for all four files")
        return sorted(common)


def resolve(release, source):
    """Pin the release and trusted source before any download."""
    print(f"Sweep v{release.version} at {release.revision}, release {release.release_id}")
    for name, digest in release.digests.items():
        print(f"{digest}  {name}")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"proof={release.proof(source)}", file=output)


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
    mode.add_argument("--resolve", action="store_true")
    mode.add_argument("--verify-public", action="store_true")
    args = parser.parse_args()
    tag = requested_tag()
    source = git(Path.cwd(), "rev-parse", "HEAD").decode().strip()
    release = published(tag)
    if args.resolve:
        resolve(release, source)
    else:
        require(release.proof(source) == os.environ["RESOLVED_PROOF"],
                "release or formula changed during this run")
        runs = verify_public(release)
        with open(os.environ["GITHUB_OUTPUT"], "a") as output:
            print("invocations=" + json.dumps(runs), file=output)
        print("Verified public URLs, bytes, contents and signed provenance of all four assets.")


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Homebrew validation stopped: {error}") from None
