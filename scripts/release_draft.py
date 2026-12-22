#!/usr/bin/env python3
"""Assemble the three qualified packages into one GitHub draft. See docs/release-build.md.

This is the only release step with write access. It makes one write, after
every check has passed, and never replaces, deletes or publishes a release.
"""

import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import textwrap
import time
import tomllib

import release_archive as archive
from release_archive import (LINUX_ARM64, LINUX_X86_64, MACOS, RECORD, SUMS, TARGETS, Failure,
                             require, sha256)
import release_linux as linux

ROOT = Path(__file__).resolve().parents[1]
NOTES = ROOT / "packaging/RELEASE-NOTES.md.in"
# The artifact of each package job, as named by package.yml.
ARTIFACT = "package-"
# The release list can lag shortly behind a write.
CONFIRM_DELAYS = (0, 2, 5, 10)


@dataclass(frozen=True)
class Package:
    target: archive.Target
    name: str
    data: bytes
    evidence: dict

    @property
    def digest(self):
        return sha256(self.data)


@dataclass(frozen=True)
class Assembly:
    """The verified files of one release, ready to upload."""

    directory: Path
    version: str
    revision: str
    packages: tuple
    # {asset name: (size, SHA-256)} for the four uploaded files.
    assets: dict
    notes: Path

    @property
    def tag(self):
        return f"v{self.version}"


# Verify ------------------------------------------------------------------

def inspect(path, version, target):
    """The complete archive gate for one target. Returns its contents."""
    if target == MACOS:
        members = archive.inspect_zip(path, version, {})
        archive.inspect_macho(members[archive.EXECUTABLE])
    else:
        members = linux.inspect_tar(path, version, target, {})
        linux.inspect_elf(members[archive.EXECUTABLE], target)
    return members


def load(directory, target, qualified, version, revision):
    """One transferred package, checked against the job that qualified it.

    qualified is the record's digest. It arrives as a job output, so the
    artifact cannot vouch for itself.
    """
    where = target.triple
    name = archive.archive_name(version, target)
    try:
        require(sorted(os.listdir(directory)) == sorted([name, RECORD]),
                f"artifact files ({where})")
        path = directory / RECORD
        require(path.is_file() and not path.is_symlink() and path.stat().st_size <= 1 << 20,
                f"qualification record ({where})")
        data = path.read_bytes()
    except OSError:
        raise Failure(f"artifact files ({where})") from None
    require(sha256(data) == qualified, f"record differs from the package job ({where})")
    record = archive.read_record(data)
    require(record["target"] == where, f"record for another target ({where})")
    require(record["version"] == version, f"mixed versions ({where})")
    require(record["revision"] == revision, f"mixed revisions ({where})")

    data = archive.read_archive(directory / name)
    require(record["archive"] == {"name": name, "size": len(data), "sha256": sha256(data)},
            f"archive differs from its record ({where})")
    members = inspect(directory / name, version, target)
    require(record["members"] == {
        member: {"size": len(found), "sha256": sha256(found)}
        for member, found in members.items()}, f"archive contents differ from the record ({where})")
    require(archive.package_revision(members) == revision, f"mixed revisions ({where})")
    return Package(target, name, data, record["evidence"])


def tested_on(package):
    text = package.evidence.get("Tested")
    require(isinstance(text, str) and re.fullmatch(r"[A-Za-z0-9 .,:()+~_/-]{1,300}", text),
            f"tested systems ({package.target.triple})")
    return text


def render_notes(template, repo, version, revision, packages):
    values = {"REPOSITORY": repo, "REVISION": revision, "GLIBC": linux.dotted(linux.GLIBC)}
    labels = {MACOS: "MACOS", LINUX_X86_64: "LINUX_X86_64", LINUX_ARM64: "LINUX_ARM64"}
    for package in packages:
        label = labels[package.target]
        values[label] = package.name
        values[f"{label}_TESTED"] = tested_on(package)
        for step in ("verify", "extract"):
            values[f"{label}_{step.upper()}"] = textwrap.indent(
                archive.fill(archive.STEPS[step], version, package.target), "    ")
    names = set(re.findall(r"@([A-Z0-9_]+)@", template))
    require(names == values.keys(), "release notes template")
    return re.sub(r"@([A-Z0-9_]+)@", lambda match: values[match[1]], template)


def checksum_tool(directory):
    """The rows that the system's own tool confirms in SHA256SUMS."""
    checked = subprocess.run(["sha256sum", "--check", "--strict", SUMS], cwd=directory,
                             capture_output=True, text=True)
    require(checked.returncode == 0, "checksum tool")
    return checked.stdout.splitlines()


def assemble(artifacts, output, repo, version, revision, qualified):
    """Check all three packages, then write the four assets and the notes.

    qualified maps each target triple to its record digest.
    """
    triples = [target.triple for target in TARGETS]
    for triple in triples:
        require(re.fullmatch("[0-9a-f]{64}", qualified.get(triple) or ""),
                f"not qualified ({triple})")
    require(qualified.keys() == set(triples), "unexpected package job")
    try:
        found = sorted(os.listdir(artifacts))
    except OSError:
        raise Failure("package artifacts") from None
    require(found == sorted(ARTIFACT + triple for triple in triples), "package artifacts")
    packages = tuple(load(artifacts / (ARTIFACT + target.triple), target, qualified[target.triple],
                          version, revision) for target in TARGETS)

    output.mkdir()
    for package in packages:
        (output / package.name).write_bytes(package.data)
    sums = archive.sums_text({package.name: package.digest for package in packages})
    (output / SUMS).write_text(sums, encoding="ascii")
    # Once with this parser, once with the tool Linux users run.
    for package in packages:
        require(archive.check_sums(output / SUMS, output / package.name, version) == package.digest,
                "combined checksums")
    require(checksum_tool(output) == [f"{package.name}: OK" for package in packages],
            "checksum tool")

    names = archive.asset_names(version)
    require(sorted(os.listdir(output)) == sorted(names), "release files")
    assets = {}
    for name in names:
        data = (output / name).read_bytes()
        assets[name] = (len(data), sha256(data))
    # The notes are not an asset. Keep them out of the directory of assets.
    notes = output.with_name(output.name + "-notes.md")
    notes.write_text(render_notes(NOTES.read_text(encoding="utf-8"), repo, version, revision,
                                  packages), encoding="utf-8")
    return Assembly(output, version, revision, packages, assets, notes)


def provenance(assembly):
    """Markdown for the run summary: what each file is and what qualified it."""
    rows = [f"### Sweep {assembly.version} from {assembly.revision}", "",
            "| File | Bytes | SHA-256 |", "|---|---|---|"]
    rows += [f"| {name} | {size} | {digest} |" for name, (size, digest) in assembly.assets.items()]
    for package in assembly.packages:
        rows += ["", f"**{package.target.triple}**", ""]
        rows += [f"- {key}: {value}" for key, value in package.evidence.items()]
    return "\n".join(rows) + "\n"


# Draft -------------------------------------------------------------------

def run_gh(*args):
    return subprocess.run(["gh", *args], capture_output=True)


class GitHub:
    """The few GitHub calls of a release. Rehearsals pass their own run."""

    def __init__(self, repo, run=None):
        self.repo, self.run = repo, run or run_gh

    def get(self, path, *options):
        result = self.run("api", *options, f"repos/{self.repo}/{path}")
        require(result.returncode == 0, "GitHub lookup")
        try:
            return json.loads(result.stdout)
        except ValueError:
            raise Failure("GitHub lookup") from None

    def releases(self, tag):
        """Every release and unpublished draft for this tag."""
        pages = self.get("releases?per_page=100", "--paginate", "--slurp")
        try:
            return [release for page in pages for release in page if release["tag_name"] == tag]
        except (KeyError, TypeError):
            raise Failure("GitHub lookup") from None

    def commit(self, tag):
        # The full ref peels annotated and signed tags. The tags/ shorthand
        # answers 422 for them.
        found = self.get(f"commits/refs/tags/{tag}")
        require(isinstance(found, dict) and isinstance(found.get("sha"), str), "GitHub lookup")
        return found["sha"]

    def create_draft(self, assembly):
        files = [str(assembly.directory / name) for name in assembly.assets]
        return self.run("release", "create", assembly.tag, *files, "--repo", self.repo, "--draft",
                        "--verify-tag", "--title", f"Sweep {assembly.tag}",
                        "--notes-file", str(assembly.notes)).returncode


def differences(release, assembly):
    """What an uploaded draft lacks or has beyond the verified files."""
    found = [] if release.get("draft") is True else ["not a draft"]
    uploaded = {}
    for asset in release.get("assets", []):
        if asset["name"] in uploaded or asset["name"] not in assembly.assets:
            found.append(f"unexpected {asset['name']}")
        uploaded[asset["name"]] = asset
    for name, (size, digest) in assembly.assets.items():
        asset = uploaded.get(name)
        if asset is None:
            found.append(f"missing {name}")
        elif asset.get("state") != "uploaded":
            found.append(f"unfinished upload of {name}")
        elif asset.get("size") != size or asset.get("digest") != f"sha256:{digest}":
            found.append(f"different bytes in {name}")
    return found


RETRY = """Then re-run the failed job of this workflow run. The package artifacts expire after
one day. After that, re-run all jobs."""


class Unfinished(Failure):
    """A write was attempted. The maintainer has to look before any retry."""

    def __init__(self, category, recovery):
        super().__init__(category)
        self.recovery = recovery


def removal(github, release):
    return f"""\
1. Open https://github.com/{github.repo}/releases and find draft {release['id']}.
   Do not publish it. Check that it holds nothing you want to keep.
2. Remove only that draft. This keeps the tag:

       gh api --method DELETE repos/{github.repo}/releases/{release['id']}
"""


def draft(github, assembly):
    """Create one draft, or fail without changing anything that exists."""
    tag = assembly.tag
    existing = github.releases(tag)
    require(not existing, f"a release or draft already exists for {tag} ("
            + ", ".join(str(release.get("id")) for release in existing) + ")")
    require(github.commit(tag) == assembly.revision,
            "the tag no longer points to the packaged commit")

    code = github.create_draft(assembly)
    # gh can fail after GitHub accepted the draft, and stop between uploads.
    # Only what GitHub reports now decides the outcome.
    try:
        for delay in CONFIRM_DELAYS:
            time.sleep(delay)
            found = github.releases(tag)
            problems = differences(found[0], assembly) if len(found) == 1 else None
            if problems == []:
                break
        moved = github.commit(tag) != assembly.revision
    except Failure:
        raise Unfinished("could not confirm the draft", f"""\
An upload was attempted for {tag} (gh exit {code}), but GitHub did not answer.
1. Open https://github.com/{github.repo}/releases and look for a draft of {tag}.
2. If there is one, remove only that draft and keep the tag.
{RETRY}
""") from None
    if not found:
        raise Unfinished("no draft was created", f"""\
GitHub has no release or draft for {tag} (gh exit {code}). There is nothing to remove.
{RETRY}
""")
    if len(found) > 1:
        ids = ", ".join(str(release["id"]) for release in found)
        raise Unfinished("more than one release for the tag", f"""\
Releases {ids} all name {tag}. Something else created one during this run.
Do not publish any of them. Decide which to keep before another attempt.
""")
    if problems:
        raise Unfinished("incomplete draft (" + ", ".join(problems) + ")",
                         removal(github, found[0]) + RETRY + "\n")
    if moved:
        raise Unfinished("the tag moved while the draft was created", removal(github, found[0])
                         + f"""\
3. Find out why {tag} moved. Its packages come from {assembly.revision}.
   Do not re-run this workflow until the tag names the commit you want to release.
""")
    return found[0]


def report(text):
    print(text, flush=True)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as output:
            print(text, file=output)


def checkout_identity():
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
    revision = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True,
                              check=True, text=True).stdout.strip()
    return version, revision


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--artifacts", type=Path, required=True,
                        help="directory with one downloaded artifact per package job")
    parser.add_argument("--output", type=Path, required=True,
                        help="new directory for the four release files")
    args = parser.parse_args()
    try:
        version, revision = checkout_identity()
        repo, tag = os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_REF_NAME"]
        require(os.environ["GITHUB_REF"] == f"refs/tags/{tag}" and tag == f"v{version}",
                f"expected tag v{version} from Cargo.toml")
        assembly = assemble(args.artifacts, args.output, repo, version, revision,
                            json.loads(os.environ["QUALIFIED"]))
        report(provenance(assembly))
        release = draft(GitHub(repo), assembly)
        report(f"Draft {release['id']} for {tag} holds exactly these "
               f"{len(assembly.assets)} files. Review and publish it by hand.")
    except Unfinished as error:
        report(f"FAIL · {error}\n\nNothing was replaced, deleted or published. "
               f"To recover:\n\n{error.recovery}")
        return 1
    except Failure as error:
        report(f"FAIL · {error}. No draft was created.")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
