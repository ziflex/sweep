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

import homebrew_formula as brew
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


def qualification(data, target, version, revision):
    """The original record stays intact. Only a stable package needs a native install."""
    record = archive.read_record(data)
    where = target.triple
    require(record["target"] == where, f"record for another target ({where})")
    require(record["version"] == version, f"mixed versions ({where})")
    require(record["revision"] == revision, f"mixed revisions ({where})")
    pin = record["archive"]
    require(pin["name"] == archive.archive_name(version, target)
            and 0 < pin["size"] <= archive.MAX_ARCHIVE, f"archive differs from its record ({where})")
    result = sha256(data)
    if brew.VERSION.fullmatch(version):
        result += ":" + brew.install_proof(version, revision, target, pin["size"], pin["sha256"])
    return record, result


def candidate(directory, target, version, revision):
    """Check the untouched package directory, including before and after the install."""
    path = directory / archive.RECORD
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= 1 << 20,
            "missing qualification record")
    record, qualified = qualification(path.read_bytes(), target, version, revision)
    pin = record["archive"]
    data = archive.read_archive(directory / pin["name"])
    require((len(data), sha256(data)) == (pin["size"], pin["sha256"]), "archive changed")
    return record, qualified, data


def load_record(directory, target, qualified, version, revision, *, records_only=False):
    """The digest arrives as a job output, so the artifact cannot vouch for itself."""
    where = target.triple
    name = archive.archive_name(version, target)
    try:
        expected = {RECORD} if records_only else {name, RECORD}
        require(set(os.listdir(directory)) == expected, f"artifact files ({where})")
        path = directory / RECORD
        require(path.is_file() and not path.is_symlink() and path.stat().st_size <= 1 << 20,
                f"qualification record ({where})")
        data = path.read_bytes()
    except OSError:
        raise Failure(f"artifact files ({where})") from None
    require(sha256(data) == qualified.partition(":")[0], f"record differs from the package job ({where})")
    record, expected = qualification(data, target, version, revision)
    require(qualified == expected, f"missing or mismatched Homebrew qualification ({where})")
    return record


def load(directory, target, qualified, version, revision):
    """One transferred package, checked against the job that qualified it."""
    where = target.triple
    name = archive.archive_name(version, target)
    record = load_record(directory, target, qualified, version, revision)

    data = archive.read_archive(directory / name)
    require(record["archive"] == {"name": name, "size": len(data), "sha256": sha256(data)},
            f"archive differs from its record ({where})")
    verify_members(directory / name, target, record)
    return Package(target, name, data, record["evidence"])


def verify_members(path, target, record):
    members = inspect(path, record["version"], target)
    require(record["members"] == {
        member: {"size": len(found), "sha256": sha256(found)}
        for member, found in members.items()}, f"archive contents differ from the record ({target.triple})")
    require(archive.package_revision(members) == record["revision"], f"mixed revisions ({target.triple})")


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


def check_jobs(artifacts, qualified):
    """Require one artifact and a separate record digest for each platform."""
    triples = [target.triple for target in TARGETS]
    for triple in triples:
        require(isinstance(qualified.get(triple), str)
                and re.fullmatch("[0-9a-f]{64}(:[0-9a-f]{64})?", qualified[triple]),
                f"not qualified ({triple})")
    require(qualified.keys() == set(triples), "unexpected package job")
    try:
        found = sorted(os.listdir(artifacts))
    except OSError:
        raise Failure("package artifacts") from None
    require(found == sorted(ARTIFACT + triple for triple in triples), "package artifacts")


def assemble(artifacts, output, repo, version, revision, qualified):
    """Check all three packages, then write the four assets and the notes."""
    check_jobs(artifacts, qualified)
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


def check_attested(directory, assembly):
    """The files attested by the step before are the files this draft uploads."""
    require(directory.is_dir() and sorted(os.listdir(directory)) == sorted(assembly.assets),
            "attested files differ from the release files")
    for name, pin in assembly.assets.items():
        file = directory / name
        require(file.is_file() and not file.is_symlink(),
                "attested files differ from the release files")
        data = file.read_bytes()
        require((len(data), sha256(data)) == pin, "attested files differ from the release files")


def provenance(assembly):
    """Markdown for the run summary: what each file is and what qualified it."""
    rows = [f"### Sweep {assembly.version} from {assembly.revision}", "",
            "| File | Bytes | SHA-256 |", "|---|---|---|"]
    rows += [f"| {name} | {size} | {digest} |" for name, (size, digest) in assembly.assets.items()]
    for package in assembly.packages:
        rows += ["", f"**{package.target.triple}**", ""]
        rows += [f"- {key}: {value}" for key, value in package.evidence.items()]
    if brew.VERSION.fullmatch(assembly.version):
        rows += ["", "Each package job tests a loopback copy through Homebrew. After publication, "
                 "Ubuntu checks the four GitHub downloads. Native Homebrew does not fetch them from GitHub."]
    return "\n".join(rows) + "\n"


# Draft -------------------------------------------------------------------

def run_gh(*args):
    return subprocess.run(["gh", *args], capture_output=True)


def check_release(release):
    """Reject malformed entries before filtering the list by tag."""
    require(isinstance(release, dict)
            and isinstance(release.get("tag_name"), str)
            and re.fullmatch(r"\S+", release["tag_name"])
            and type(release.get("id")) is int and release["id"] > 0
            and type(release.get("draft")) is bool
            and (not release["draft"] or release.get("published_at") is None)
            and isinstance(release.get("assets"), list), "GitHub lookup")
    ids = set()
    for asset in release["assets"]:
        require(isinstance(asset, dict)
                and type(asset.get("id")) is int and asset["id"] > 0 and asset["id"] not in ids
                and isinstance(asset.get("name"), str) and asset["name"].strip()
                and isinstance(asset.get("state"), str) and asset["state"].strip()
                and type(asset.get("size")) is int and asset["size"] >= 0
                and (asset.get("digest") is None or isinstance(asset["digest"], str)),
                "GitHub lookup")
        ids.add(asset["id"])


class GitHub:
    """The few GitHub calls of a release. Rehearsals pass their own run."""

    def __init__(self, repo, run=None):
        self.repo, self.run = repo, run or run_gh

    def get(self, path, *options):
        try:
            result = self.run("api", *options, f"repos/{self.repo}/{path}")
            require(result.returncode == 0, "GitHub lookup")
            return json.loads(result.stdout)
        except (ValueError, OSError):
            raise Failure("GitHub lookup") from None

    def releases(self, tag):
        """Every release and unpublished draft for this tag."""
        pages = self.get("releases?per_page=100", "--paginate", "--slurp")
        # --slurp wraps even an empty result in a page: [[]]. An empty
        # mapping also iterates zero times and must never authorize a write.
        require(isinstance(pages, list) and pages, "GitHub lookup")
        matches = []
        for page in pages:
            require(isinstance(page, list), "GitHub lookup")
            for release in page:
                check_release(release)
                if release["tag_name"] == tag:
                    matches.append(release)
        return matches

    def commit(self, tag):
        # The full ref peels annotated and signed tags. The tags/ shorthand
        # answers 422 for them.
        found = self.get(f"commits/refs/tags/{tag}")
        require(isinstance(found, dict) and isinstance(found.get("sha"), str)
                and archive.REVISION.fullmatch(found["sha"]), "GitHub lookup")
        return found["sha"]

    def create_draft(self, assembly):
        files = [str(assembly.directory / name) for name in assembly.assets]
        return self.run("release", "create", assembly.tag, *files, "--repo", self.repo, "--draft",
                        "--verify-tag", "--title", f"Sweep {assembly.tag}",
                        "--notes-file", str(assembly.notes)).returncode


def differences(release, assembly):
    """What an uploaded draft lacks or has beyond the verified files."""
    found = []
    uploaded = {}
    for asset in release["assets"]:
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


def upload_receipt(version, revision, release_id, pins):
    """The four asset IDs distinguish even a byte-identical replacement or a second draft."""
    identity = [version, revision, release_id, [(name, pins[name]) for name in archive.asset_names(version)]]
    return sha256(json.dumps(identity).encode())


class Unfinished(Failure):
    """A write was attempted. The maintainer has to look before any retry."""

    def __init__(self, category, recovery):
        super().__init__(category)
        self.recovery = recovery


def draft(github, assembly):
    """Create one draft, or fail without changing anything that exists."""
    tag = assembly.tag
    existing = github.releases(tag)
    require(not existing, f"a release or draft already exists for {tag} ("
            + ", ".join(str(release.get("id")) for release in existing) + ")")
    require(github.commit(tag) == assembly.revision,
            "the tag no longer points to the packaged commit")

    # A stale preflight can hide an earlier complete draft. Correlate
    # readback to this request even when gh loses the response. Only the
    # Actions receipt is used after publication, never the editable notes.
    marker = f"<!-- Sweep draft upload {os.urandom(16).hex()} -->"
    with assembly.notes.open("a", encoding="utf-8") as notes:
        print(f"\n{marker}", file=notes)
    code = github.create_draft(assembly)
    # A tag match cannot prove ownership, even after a successful command.
    # Another writer could have raced us or published during confirmation.
    inspect = (f"Inspect https://github.com/{github.repo}/releases for {tag} (gh exit {code}). "
               "Compare the tag, author and files with the run summary. "
               "Leave existing releases and drafts intact. Do not publish or retry until "
               "the outcome is clear.")
    try:
        for delay in CONFIRM_DELAYS:
            time.sleep(delay)
            found = github.releases(tag)
            if not found:
                continue
            if len(found) > 1 or not found[0]["draft"]:
                break
            problems = differences(found[0], assembly)
            if not problems:
                break
        moved = github.commit(tag) != assembly.revision
    except Failure:
        raise Unfinished("could not confirm the draft", inspect) from None
    if not found:
        raise Unfinished("no release visible after upload", inspect)
    if len(found) > 1:
        ids = ", ".join(str(release["id"]) for release in found)
        raise Unfinished("more than one release for the tag", f"Release IDs {ids}. {inspect}")
    release = found[0]
    if not release["draft"]:
        raise Unfinished(f"release {release['id']} is already published", inspect)
    inspect = f"Draft ID {release['id']}. {inspect}"
    if moved:
        raise Unfinished("the tag moved while the draft was created",
                         f"{inspect} Do not re-run until the tag points at {assembly.revision}.")
    if problems:
        raise Unfinished("incomplete draft (" + ", ".join(problems) + ")", inspect)
    body = release.get("body")
    if not isinstance(body, str) or not body.rstrip().endswith(marker):
        raise Unfinished("could not confirm this draft upload", inspect)
    return release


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
    step = parser.add_mutually_exclusive_group(required=True)
    step.add_argument("--assemble", action="store_true",
                      help="check the packages and write the four files to attest, "
                           "without any GitHub call")
    step.add_argument("--attested", type=Path,
                      help="the directory that --assemble wrote and the workflow attested: "
                           "create the draft from the same bytes")
    args = parser.parse_args()
    try:
        version, revision = checkout_identity()
        repo, tag = os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_REF_NAME"]
        require(os.environ["GITHUB_REF"] == f"refs/tags/{tag}" and tag == f"v{version}",
                f"expected tag v{version} from Cargo.toml")
        assembly = assemble(args.artifacts, args.output, repo, version, revision,
                            json.loads(os.environ["QUALIFIED"]))
        if args.assemble:
            report(f"Checked the packages and wrote {len(assembly.assets)} files for {tag} "
                   "to attest. No GitHub call was made.")
            return 0
        check_attested(args.attested, assembly)
        report(provenance(assembly))
        release = draft(GitHub(repo), assembly)
        pins = {a["name"]: (a["id"], *assembly.assets[a["name"]]) for a in release["assets"]}
        receipt = upload_receipt(version, revision, release["id"], pins)
        if output := os.environ.get("GITHUB_OUTPUT"):
            with open(output, "a") as stream:
                print(f"receipt={receipt}", file=stream)
        report(f"Draft {release['id']} for {tag} holds exactly these "
               f"{len(assembly.assets)} files. Hold the draft until Confirm draft and this "
               "Release attempt both succeed. If either fails, leave it unpublished and "
               "investigate before any retry.")
    except Unfinished as error:
        report(f"FAIL · {error}\n\n{error.recovery}")
        return 1
    except Failure as error:
        report(f"FAIL · {error}. This job did not attempt an upload.")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
