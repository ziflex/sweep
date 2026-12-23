#!/usr/bin/env python3
"""Verify one published Sweep release and prepare its formula for native testing."""

import argparse
import base64
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import subprocess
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
        # Only this digest crosses jobs, and every platform records the same
        # one. It binds the tested Ruby and all four assets to the reviewed
        # main revision, release and peeled tag commit.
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
        pins.append((asset["id"], asset["size"], digest[7:]))
    return Release(version, revision, release["id"], tuple(pins))


def inspect_package(directory, version, target):
    """One archive against its row of a complete SHA256SUMS, then its contents."""
    path = directory / archive.archive_name(version, target)
    digest = archive.check_sums(directory / SUMS, path, version)
    members = release_draft.inspect(path, version, target)
    return digest, members, archive.package_revision(members)


def downloads(release, target):
    """What one platform's job reads: the archive Homebrew installs there and the checksums."""
    return archive.archive_name(release.version, target), SUMS


def verify(directory, release, target):
    for name in downloads(release, target):
        file, (_, size, digest) = directory / name, release.pins[name]
        require(file.is_file() and not file.is_symlink() and file.stat().st_size == size
                and sha256(file.read_bytes()) == digest, "GitHub asset mismatch")
    # GitHub's own digests cover the archives this job does not download.
    require(archive.read_sums(directory / SUMS, release.version) == release.digests,
            "SHA256SUMS differs from GitHub's digests")
    _, _, revision = inspect_package(directory, release.version, target)
    require(revision == release.revision, "package revision mismatch")


def check_provenance(directory, release, target):
    """Signed build provenance of each downloaded file.

    GitHub's digests say what the release holds now. This says where the
    bytes came from: the release workflow of this repository, on a hosted
    runner, at this tag and commit. A file that was replaced after the
    draft, or uploaded by hand, has none.
    """
    for name in downloads(release, target):
        found = subprocess.run(
            ["gh", "attestation", "verify", directory / name, "--repo", REPO,
             "--signer-workflow", SIGNER, "--source-ref", f"refs/tags/v{release.version}",
             "--source-digest", release.revision, "--deny-self-hosted-runners"],
            check=False, stdout=subprocess.DEVNULL)
        require(found.returncode == 0, f"no valid build provenance for {name}")


def resolve(release, source):
    """Fix what every platform of this run must test."""
    print(f"Sweep v{release.version} at {release.revision}, release {release.release_id}")
    for name, digest in release.digests.items():
        print(f"{digest}  {name}")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"proof={release.proof(source)}", file=output)


def prepare(directory, release, source, target, proof):
    require(release.proof(source) == proof, "release or formula changed during this run")
    directory.mkdir()
    for name in downloads(release, target):
        _, size, _ = release.pins[name]
        subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location",
                        "--proto", "=https", "--max-filesize", str(size), "--retry", "3",
                        "--output", directory / name, url(release.version, name)], check=True)
    verify(directory, release, target)
    check_provenance(directory, release, target)
    (directory / FORMULA).parent.mkdir()
    (directory / FORMULA).write_bytes(release.ruby)
    name, _ = downloads(release, target)
    print(f"Verified v{release.version} at {release.revision}, {name} {release.digests[name]}")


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
    mode.add_argument("--resolve", action="store_true",
                      help="record the release and formula that every platform must test")
    mode.add_argument("--prepare", type=Path, help="download and verify one platform's archive")
    parser.add_argument("--target", type=archive.target_of, help="target triple for --prepare")
    args = parser.parse_args()
    if bool(args.prepare) != bool(args.target):
        parser.error("--prepare and --target belong together")
    tag = requested_tag()
    source = git(Path.cwd(), "rev-parse", "HEAD").decode().strip()
    if args.resolve:
        resolve(published(tag), source)
    else:
        prepare(args.prepare, published(tag), source, args.target, os.environ["RESOLVED_PROOF"])


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Homebrew validation stopped: {error}") from None
