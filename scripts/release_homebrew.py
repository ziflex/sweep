#!/usr/bin/env python3
"""Verify one published Sweep release, or publish its already tested formula."""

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


def api(path):
    return json.loads(subprocess.check_output(["gh", "api", f"repos/{REPO}/{path}"]))


def published(tag):
    version = version_of(tag)
    release = api(f"releases/tags/{tag}")
    require(release["tag_name"] == tag and release["published_at"]
            and release["draft"] is False and release["prerelease"] is False,
            "expected a published stable release")
    revision = api(f"commits/refs/tags/{tag}")["sha"]
    require(archive.REVISION.fullmatch(revision), "tag commit")
    if os.environ.get("GITHUB_EVENT_NAME") == "release":
        require(str(release["id"]) == os.environ["RELEASE_ID"]
                and revision == os.environ["GITHUB_SHA"], "release or tag moved")
    manifest = api(f"contents/Cargo.toml?ref={revision}")
    package = tomllib.loads(base64.b64decode(manifest["content"]).decode())["package"]
    require(package["name"] == "sweep" and package["version"] == version, "tag/package mismatch")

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


def needs_update(current, release):
    if current is None:
        return True
    version = re.search(rb'^  version "([0-9.]+)"$', current, re.M)
    digest = re.search(rb'^  sha256 "([0-9a-f]{64})"$', current, re.M)
    require(version and digest, "unrecognized formula")
    old = version[1].decode()
    require(current == formula(old, digest[1].decode()), "refusing to overwrite modified formula")
    if old == release.version:
        require(current == release.ruby, "same version has different bytes")
        print(f"Already published v{old}")
        return False
    if tuple(map(int, old.split("."))) > tuple(map(int, release.version.split("."))):
        print(f"Keeping newer v{old}")
        return False
    return True


def git(repo, *args, **kwargs):
    return subprocess.check_output(["git", *args], cwd=repo, **kwargs)


def tip(repo):
    git(repo, "fetch", "--quiet", "--no-tags", "origin", MAIN)
    return git(repo, "rev-parse", "FETCH_HEAD").decode().strip()


def candidate(repo, parent, release):
    # Read only the committed tree. A separate index avoids staging runner
    # files or following a symlink in a checkout, even after a concurrent push.
    entry = git(repo, "ls-tree", parent, "Formula")
    require(not entry or entry.startswith(b"040000 tree "), "unexpected Formula path")
    entry = git(repo, "ls-tree", parent, FORMULA)
    require(not entry or entry.startswith(b"100644 blob "), "unexpected formula mode")
    current = git(repo, "show", f"{parent}:{FORMULA}") if entry else None
    if not needs_update(current, release):
        return None

    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(tmp) / "index"))
        git(repo, "read-tree", parent, env=env)
        blob = git(repo, "hash-object", "-w", "--stdin", input=release.ruby).decode().strip()
        git(repo, "update-index", "--add", "--cacheinfo", f"100644,{blob},{FORMULA}", env=env)
        tree = git(repo, "write-tree", env=env).decode().strip()
    changed = git(repo, "diff-tree", "-r", "--no-renames", "--name-only", "-z", parent, tree)
    require(changed == FORMULA.encode() + b"\0", "unexpected paths in formula commit")
    require(git(repo, "ls-tree", tree, FORMULA) == f"100644 blob {blob}\t{FORMULA}\n".encode(),
            "unexpected staged formula")
    return git(repo, "-c", "user.name=github-actions[bot]", "-c",
               "user.email=41898282+github-actions[bot]@users.noreply.github.com",
               "commit-tree", tree, "-p", parent, "-m",
               f"sweep {release.version} (Homebrew)").decode().strip()


def summary(release, source, commit, result):
    tag = "v" + release.version
    message = f"""### Homebrew · {result}

- [{tag}](https://github.com/{REPO}/releases/tag/{tag})
- Tag commit `{release.revision}`
- ZIP SHA-256 `{release.assets[0][2]}`
- Validated main `{source}`
- [Result commit](https://github.com/{REPO}/commit/{commit}) `{commit}`
"""
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as output:
        print(message, file=output)


def includes(repo, tip, commit):
    return subprocess.run(["git", "merge-base", "--is-ancestor", commit, tip], cwd=repo).returncode == 0


def publish(repo, tag, proof):
    source = git(repo, "rev-parse", "HEAD").decode().strip()
    parent = tip(repo)
    for _ in range(3):
        require(includes(repo, parent, source), "validated revision no longer on main")
        changes = git(repo, "diff", "--name-only", source, parent, "--",
                      ".github/workflows/homebrew.yml", "scripts/release_homebrew.py",
                      "scripts/homebrew_smoke.py", "scripts/release_archive.py")
        require(not changes, "Homebrew tooling changed, rerun validation on main")
        release = published(tag)
        require(release.proof(source) == proof, "release or formula changed since validation")
        commit = candidate(repo, parent, release)
        if commit is None:
            summary(release, source, parent, "Already current or newer")
            return
        result = subprocess.run(["git", "push", "origin", f"{commit}:{MAIN}"], cwd=repo,
                                capture_output=True)
        if result.returncode == 0:
            print(f"Published {FORMULA} in {commit}")
            summary(release, source, commit, "Published")
            return
        latest = tip(repo)
        if includes(repo, latest, commit):
            summary(release, source, commit, "Push confirmed on remote")
            return
        require(latest != parent, "push denied or failed, check main rules and token permissions")
        print("main advanced, rechecking release and formula")
        parent = latest
    raise Failure("main kept advancing, rerun the workflow")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--prepare", type=Path)
    mode.add_argument("--publish", action="store_true")
    args = parser.parse_args()
    require(os.environ["GITHUB_REPOSITORY"] == REPO, "unexpected repository")
    event = os.environ["GITHUB_EVENT_NAME"]
    require(event == "release" or (event == "workflow_dispatch" and os.environ["GITHUB_REF"] == MAIN),
            "expected release publication or manual retry from main")
    tag = os.environ["RELEASE_TAG"]
    version_of(tag)
    if args.prepare:
        source = git(Path.cwd(), "rev-parse", "HEAD").decode().strip()
        prepare(args.prepare, published(tag), source)
    else:
        publish(Path.cwd(), tag, os.environ["VALIDATED_PROOF"])


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Homebrew publication stopped: {error}") from None
