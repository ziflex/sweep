#!/usr/bin/env python3
"""Qualify a stable Sweep release, then reconcile at most one crates.io upload."""

import argparse
from dataclasses import dataclass
from http.client import HTTPException
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from release_archive import CARGO_PACKAGE, Failure, require, sha256
from release_homebrew import DIGEST, api, requested_tag, version_of


@dataclass(frozen=True)
class Release:
    version: str
    revision: str
    release_id: int


def resolve():
    require(os.environ.get("CRATES_ENABLED") == "true", "bootstrap required")
    tag = requested_tag()
    if os.environ["GITHUB_EVENT_NAME"] == "release":
        event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_bytes())
        info = event["release"]
        require(event["action"] == "published" and info["tag_name"] == tag
                and info["draft"] is False and info["prerelease"] is False
                and os.environ["GITHUB_REF"] == f"refs/tags/{tag}", "ineligible release event")
        expected = os.environ["GITHUB_SHA"]
    else:
        expected = os.environ["RETRY_REVISION"]
    require(re.fullmatch("[0-9a-f]{40}", expected), "expected original release commit")

    current = api(f"releases/tags/{tag}")
    require(current["tag_name"] == tag and current["published_at"]
            and current["draft"] is False and current["prerelease"] is False
            and type(current["id"]) is int and current["id"] > 0, "release is not published stable")
    if os.environ["GITHUB_EVENT_NAME"] == "release":
        require(current["id"] == info["id"], "release replaced")
    # The full ref handles lightweight, signed and annotated tags.
    require(api(f"commits/refs/tags/{tag}")["sha"] == expected, "tag moved")
    return Release(version_of(tag), expected, current["id"])


def candidate(release):
    require(subprocess.check_output(["git", "rev-parse", "HEAD"]).decode().strip() == release.revision
            and not subprocess.check_output(["git", "status", "--porcelain"]), "wrong or dirty checkout")
    package = tomllib.loads(Path("Cargo.toml").read_text())["package"]
    require(package["name"] == CARGO_PACKAGE and package["version"] == release.version
            and package["publish"] == ["crates-io"], "tag/package mismatch")
    return Path("target/package") / f"{CARGO_PACKAGE}-{release.version}.crate"


def lookup(version):
    request = Request(f"https://crates.io/api/v1/crates/{CARGO_PACKAGE}/{version}",
                      headers={"User-Agent": "Sweep release (https://github.com/ziflex/sweep)"})
    try:
        try:
            with urlopen(request, timeout=30) as response:
                status, body = response.status, json.load(response)
        except HTTPError as error:
            status, body = error.code, json.load(error)
    except (OSError, HTTPException, ValueError):
        raise Failure("unresolved registry lookup") from None

    # A missing crate, generic 404 or proxy error must never authorize bootstrap.
    detail = f"crate `{CARGO_PACKAGE}` does not have a version `{version}`"
    if status == 404 and body == {"errors": [{"detail": detail}]}:
        return None
    record = body.get("version") if isinstance(body, dict) else None
    require(status == 200 and isinstance(record, dict), "unresolved registry lookup")
    return record


def complete(release, digest):
    record = lookup(release.version)
    if record is None:
        return False
    require(record.get("crate") == CARGO_PACKAGE and record.get("num") == release.version
            and record.get("yanked") is False and record.get("checksum") == digest,
            "registry conflict: wrong identity, yanked or different bytes")
    print(f"Confirmed {CARGO_PACKAGE} {release.version} SHA-256 {digest}")
    return True


PUBLISH = ["cargo", "publish", "--locked", "--registry", "crates-io"]


def qualify(release):
    path = candidate(release)
    subprocess.run(["cargo", "package", "--locked"], check=True)
    digest = sha256(path.read_bytes())
    if complete(release, digest):
        return None
    subprocess.run([*PUBLISH, "--dry-run"], check=True)
    require(sha256(path.read_bytes()) == digest, "dry run changed candidate")
    print(f"Qualified release {release.release_id} at {release.revision}, SHA-256 {digest}")
    return digest


def publish(release, digest):
    require(DIGEST.fullmatch(digest), "missing qualification")
    path = candidate(release)
    # Never execute the tagged build script with the publisher's credentials.
    subprocess.run(["cargo", "package", "--locked", "--no-verify"], check=True)
    require(sha256(path.read_bytes()) == digest, "qualified bytes changed")
    require(resolve() == release, "release changed after qualification")
    if complete(release, digest):
        return
    # The response can be lost after crates.io has committed the version.
    result = subprocess.run([*PUBLISH, "--no-verify"], check=False)
    try:
        problem = None if complete(release, digest) else "version still absent"
    except Failure as error:
        problem = error
    require(problem is None, f"{problem} after an upload attempt (cargo exit {result.returncode}), "
            "inspect registry before retry")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=["resolve", "qualify", "publish"])
    phase = parser.parse_args().phase
    release = resolve()
    if phase == "resolve":
        with open(os.environ["GITHUB_OUTPUT"], "a") as out:
            print(f"revision={release.revision}", file=out)
            print(f"release_id={release.release_id}", file=out)
        return

    require(release.revision == os.environ["REVISION"]
            and str(release.release_id) == os.environ["RELEASE_ID"], "release changed")
    if phase == "qualify":
        digest = qualify(release)
        if digest:
            with open(os.environ["GITHUB_OUTPUT"], "a") as out:
                print(f"digest={digest}", file=out)
    else:
        publish(release, os.environ["QUALIFIED_DIGEST"])


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Crate publication stopped: {error}") from None
