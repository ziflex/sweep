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
import zipfile

import release_archive as archive
from release_archive import Failure, require, sha256

REPO = "ziflex/sweep"
FORMULA = "Formula/sweep.rb"
MAIN = "refs/heads/main"
NUMBER = r"(?:0|[1-9][0-9]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}")
DIGEST = re.compile("[0-9a-f]{64}")


def version_of(tag):
    require(tag.startswith("v") and VERSION.fullmatch(tag[1:]), "expected stable tag vX.Y.Z")
    return tag[1:]


def url(version, name):
    return f"https://github.com/{REPO}/releases/download/v{version}/{name}"


def formula(version, digest):
    require(VERSION.fullmatch(version) and DIGEST.fullmatch(digest), "formula inputs")
    return f'''class Sweep < Formula
  desc "Storage analyzer for developer machines"
  homepage "https://github.com/{REPO}"
  url "{url(version, archive.archive_name(version))}"
  version "{version}"
  sha256 "{digest}"
  license "MIT"

  depends_on arch: :arm64
  depends_on :macos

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
    # In fixed order: ZIP, SHA256SUMS. Each entry pins ID, size and SHA-256.
    assets: tuple

    @property
    def ruby(self):
        return formula(self.version, self.assets[0][2])

    def proof(self, source):
        # Only this digest crosses jobs. Bind the tested Ruby and both downloads
        # to the reviewed main revision, release and peeled tag commit.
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
    require(len(assets) == 2, "expected only ZIP and SHA256SUMS")
    pins = []
    for name, limit in ((archive.archive_name(version), archive.MAX_ARCHIVE), ("SHA256SUMS", 4096)):
        matches = [a for a in assets if a["name"] == name]
        require(len(matches) == 1, "missing or duplicate release asset")
        asset = matches[0]
        require(asset["state"] == "uploaded" and 0 < asset["size"] <= limit
                and asset["browser_download_url"] == url(version, name), "release asset metadata")
        digest = asset.get("digest") or ""
        require(re.fullmatch("sha256:[0-9a-f]{64}", digest), "missing GitHub SHA-256")
        pins.append((asset["id"], asset["size"], digest[7:]))
    return Release(version, revision, release["id"], tuple(pins))


def inspect_package(directory, version):
    path = directory / archive.archive_name(version)
    digest = archive.check_sums(directory / "SHA256SUMS", path)
    members = archive.inspect_zip(path, version, {})
    with zipfile.ZipFile(path) as package:
        prefix = archive.package_name(version) + "/"
        archive.inspect_macho(package.read(prefix + "sweep"))
        archive.require_no_open_obligations(package.read(prefix + "THIRD-PARTY-NOTICES.txt").decode())
        guide = package.read(prefix + "INSTALL.txt").decode()
        revisions = re.findall(r"^Built from commit ([0-9a-f]{40})\.$", guide, re.M)
        require(len(revisions) == 1, "package revision")
    return digest, members, revisions[0]


def verify(directory, release):
    files = (directory / archive.archive_name(release.version), directory / "SHA256SUMS")
    for file, (_, size, digest) in zip(files, release.assets, strict=True):
        require(file.is_file() and not file.is_symlink() and file.stat().st_size == size
                and sha256(file.read_bytes()) == digest, "GitHub asset mismatch")
    _, _, revision = inspect_package(directory, release.version)
    require(revision == release.revision, "package revision mismatch")


def prepare(directory, release, source):
    directory.mkdir()
    for name, (_, size, _) in zip((archive.archive_name(release.version), "SHA256SUMS"),
                                  release.assets, strict=True):
        subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location",
                        "--proto", "=https", "--max-filesize", str(size), "--retry", "3",
                        "--output", directory / name, url(release.version, name)], check=True)
    verify(directory, release)
    (directory / FORMULA).parent.mkdir()
    (directory / FORMULA).write_bytes(release.ruby)
    print(f"Verified v{release.version} at {release.revision}, ZIP SHA-256 {release.assets[0][2]}")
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
    parser.add_argument("--prepare", type=Path, required=True)
    args = parser.parse_args()
    tag = requested_tag()
    source = git(Path.cwd(), "rev-parse", "HEAD").decode().strip()
    prepare(args.prepare, published(tag), source)


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Homebrew validation stopped: {error}") from None
