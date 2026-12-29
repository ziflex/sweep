"""Reconstruct Homebrew qualification from signed files and exact Actions attempts."""

from dataclasses import dataclass
from datetime import datetime
import json
import re
import subprocess

import release_archive as archive
from release_archive import TARGETS, Failure, require
from release_draft import receipt
from release_homebrew import MAIN, REPO, api, binding, verify_public

WEB = f"https://github.com/{REPO}"
WORKFLOW = ".github/workflows/homebrew.yml"
RELEASE = ".github/workflows/release.yml"
PACKAGE = "Qualification / Release packages / "
NATIVE = "Test package "
PUBLIC = "Verify public assets "
NUMBER = r"[1-9][0-9]{0,19}"
MAX_CARRY_OVERS = 50
HISTORY_ERRORS = (KeyError, TypeError, ValueError, AttributeError, OSError, subprocess.CalledProcessError)
DISTINCTION = ("Homebrew installed a loopback copy of each final archive on its native runner. "
               "Ubuntu verified all four public downloads, checksums, contents and signed provenance. "
               "Native checks include installed bytes, license, notices, version, help, a fixture scan, "
               "`brew test`, uninstall and untap. This does not test Homebrew fetching from GitHub "
               "on each platform.")


def timestamp(value):
    """GitHub Actions reports UTC seconds. Reject ambiguous or invalid times."""
    fmt = "%Y-%m-%dT%H:%M:%SZ"
    instant = datetime.strptime(value, fmt)
    require(instant.strftime(fmt) == value, "invalid timestamp")
    return instant


def positive_id(value):
    return type(value) is int and value > 0


def read_attempt(release, run, number, path, seen_job_ids, trigger=None):
    """Read the exact attempt. Never consult the latest run for a commit."""
    endpoint = f"actions/runs/{run}/attempts/{number}"
    workflow = api(endpoint)
    event, revision = workflow["event"], workflow["head_sha"]
    tag = "v" + release.version
    manual = path == WORKFLOW and event == "workflow_dispatch"
    ref = MAIN if manual else f"refs/tags/{tag}"
    require(positive_id(workflow["id"]) and workflow["id"] == run
            and positive_id(workflow["run_attempt"]) and workflow["run_attempt"] == number
            and positive_id(workflow["workflow_id"])
            and workflow["path"] in (path, f"{path}@{ref}")
            and workflow["repository"]["full_name"] == REPO
            and workflow["head_repository"]["full_name"] == REPO
            and (trigger is None or (event, revision) == trigger)
            and archive.REVISION.fullmatch(revision)
            and ((manual and workflow["head_branch"] == "main")
                 or (event == ("push" if path == RELEASE else "release")
                     and workflow["head_branch"] == tag and revision == release.revision)),
            "unexpected validation run")
    started = timestamp(workflow["run_started_at"])
    listing = api(endpoint + "/jobs?per_page=100")
    require(isinstance(listing["jobs"], list) and positive_id(listing["total_count"])
            and listing["total_count"] == len(listing["jobs"]) <= 100, "incomplete job list")
    jobs = {}
    for job in listing["jobs"]:
        require(positive_id(job["id"]) and job["id"] not in seen_job_ids
                and positive_id(job["run_id"]) and job["run_id"] == run
                and positive_id(job["run_attempt"]) and job["run_attempt"] == number
                and job["head_sha"] == revision and job["name"] not in jobs,
                "inconsistent or duplicate job identity")
        seen_job_ids.add(job["id"])
        jobs[job["name"]] = job
    return workflow, started, jobs


def passed(job):
    return job["status"] == "completed" and job["conclusion"] == "success"


def successful_step(job, prefix, expected):
    tests = [step for step in job["steps"] if step["name"].startswith(prefix)]
    require(len(tests) == 1 and tests[0]["name"] == prefix + expected and passed(tests[0]),
            f"expected one successful {prefix.strip()} step for these bytes")
    return tests[0]


def execution_times(job, prefix, expected):
    """A copy retains both intervals, even though GitHub gives it a new ID."""
    require(passed(job), "missing successful job")
    test = successful_step(job, prefix, expected)
    start, end = timestamp(job["started_at"]), timestamp(job["completed_at"])
    tested, finished = timestamp(test["started_at"]), timestamp(test["completed_at"])
    require(start <= tested < finished <= end, "inconsistent job and test times")
    return start, tested, finished, end


def draft_origin(release, invocations):
    """A retry may attest the same bytes twice. Only one job confirmed these IDs."""
    expected = receipt(release.version, release.revision, release.release_id, release.pins)
    matches = []
    require(isinstance(invocations, list) and invocations, "missing verified invocations")
    for invocation in invocations:
        require(re.fullmatch(rf"{NUMBER}/{NUMBER}", invocation), "invalid Release invocation")
        run, attempt = map(int, invocation.split("/"))
        workflow, started, jobs = read_attempt(release, run, attempt, RELEASE, set())
        if not passed(workflow):
            continue
        draft = jobs["draft"]
        require(passed(draft) and timestamp(draft["started_at"]) >= started, "missing fresh draft")
        successful_step(draft, "Attest the three archives and SHA256SUMS", "")
        require(any(step["name"].startswith("Confirm draft ") for step in draft["steps"]),
                "no BREW.4 draft evidence. For legacy tags use the original review or qualify a new version")
        successful_step(draft, "Confirm draft ", expected)
        matches.append((run, attempt, workflow, started, jobs))
    require(len(matches) == 1, "missing or ambiguous Release draft for these assets")
    return matches[0]


def trace(release, run, attempt, first, *, legacy_source=None):
    """Follow a copied result through every intervening attempt to its execution."""
    legacy = legacy_source is not None
    path = WORKFLOW if legacy else RELEASE
    prefix = "Test formula " if legacy else NATIVE
    names = {target: f"validate ({target.triple})" if legacy else PACKAGE + target.triple
             for target in TARGETS}
    pending = dict.fromkeys(TARGETS)
    links = {}
    number = attempt
    workflow, started, jobs = first
    ids = {job["id"] for job in jobs.values()}
    identity = workflow["event"], workflow["head_sha"]
    draft_start = None if legacy else timestamp(jobs["draft"]["started_at"])
    while pending:
        affected = ", ".join(target.triple for target in pending)
        try:
            if number != attempt:
                previous, earlier, jobs = read_attempt(release, run, number, path, ids, identity)
                require(previous["workflow_id"] == workflow["workflow_id"] and earlier < started,
                        "inconsistent attempt history")
                started = earlier
            require(all(name in names.values() for name in jobs
                        if name.startswith("validate" if legacy else PACKAGE)), "unexpected platform")
            carried = {}
            for target, copied in pending.items():
                affected = target.triple
                job = jobs[names[target]]
                if legacy:
                    proof = release.proof(legacy_source)
                else:
                    name = archive.archive_name(release.version, target)
                    _, size, digest = release.pins[name]
                    proof = binding(release.version, release.revision, target, size, digest, public=release)
                times = execution_times(job, prefix, f"{target.triple} {proof}")
                require(copied is None or times == copied, "execution times changed between attempts")
                job_start, _, _, job_end = times
                require(legacy or job_end <= draft_start, "package did not finish before draft")
                if job_start < started:
                    require(job_end < started, "job overlaps the attempt boundary")
                    require(number > 1, "job predates the first attempt")
                    require(attempt - number < MAX_CARRY_OVERS, "attempt history limit reached")
                    carried[target] = times
                else:
                    url = f"{WEB}/actions/runs/{run}/job/{job['id']}"
                    origin = "fresh in" if number == attempt else "reused from"
                    links[target] = f"[Passed]({url}) · {origin} attempt {number}"
        except (Failure, *HISTORY_ERRORS) as error:
            reason = str(error) if isinstance(error, Failure) else "unavailable or malformed history"
            raise Failure(f"native validation for {affected} in run {run}, attempt {number}: "
                          f"{reason}. Restore access to the original history or stop for maintainer review. "
                          "A retry cannot replace a signed proposal's evidence.") from None
        pending = carried
        number -= 1
    return links


@dataclass(frozen=True)
class Validation:
    source: str
    run: int
    attempt: int
    links: dict
    origin: str = ""
    public_job: int = 0

    @property
    def reference(self):
        url = f"{WEB}/actions/runs/{self.run}/attempts/{self.attempt}"
        if not self.origin:
            return f"[Run {self.run}, attempt {self.attempt}]({url})"
        run, attempt = self.origin.split("/")
        native = f"{WEB}/actions/runs/{run}/attempts/{attempt}"
        public = f"{WEB}/actions/runs/{self.run}/job/{self.public_job}"
        return (f"[Native Release {run}, attempt {attempt}]({native}) · "
                f"[Ubuntu public verification {self.run}, attempt {self.attempt}]({public})")

    def signature(self, release):
        jobs = [self.public_job, *(self.links[target] for target in TARGETS)]
        return f"BREW.4 {release.proof(self.source)} Release {self.origin} {archive.sha256(json.dumps(jobs).encode())}"

    def summary(self, heading):
        rows = "\n".join(f"- {target.title} · {self.links[target]}" for target in TARGETS)
        return f"### {heading} · {self.reference}\n\n{rows}\n\n{DISTINCTION if self.origin else ''}\n"


class Evidence:
    """Reuse only this command's verified public downloads, keyed by full identity."""

    def __init__(self):
        self.verified = {}

    def check(self, release, source, run, attempt, *, signed=None, trigger=None):
        require(re.fullmatch(NUMBER, run) and re.fullmatch(NUMBER, attempt),
                "unexpected validation run or attempt")
        run, attempt = int(run), int(attempt)
        try:
            first = read_attempt(release, run, attempt, WORKFLOW, set(), trigger)
            if trigger is None and signed is None:
                # Only old signed commits use the original Homebrew matrix.
                links = trace(release, run, attempt, first, legacy_source=source)
                return Validation(source, run, attempt, links)
            _, started, jobs = first
            require(jobs.keys() == {"propose"}, "expected one Ubuntu proposal job")
            public = jobs["propose"]
            step = successful_step(public, PUBLIC, release.proof(source))
            # The following write step may still be running or have failed (403).
            require(public["status"] in ("in_progress", "completed")
                    and started <= timestamp(public["started_at"]) <= timestamp(step["started_at"])
                    < timestamp(step["completed_at"]), "inconsistent public verification times")
            if release not in self.verified:
                self.verified[release] = verify_public(release)
            invocations = self.verified[release]
            if signed:
                pinned = signed.split()[3]
                require(pinned in invocations, "signed Release invocation is no longer attested")
                invocations = [pinned]
            native, number, workflow, start, packages = draft_origin(release, invocations)
            require(native != run, "Release and Homebrew runs must be distinct")
            links = trace(release, native, number, (workflow, start, packages))
            result = Validation(source, run, attempt, links, f"{native}/{number}", public["id"])
            require(not signed or result.signature(release) == signed, "signed evidence changed")
            return result
        except HISTORY_ERRORS:
            raise Failure("Unavailable or malformed Homebrew or Release history. Verify access to "
                          "the original attempts. Legacy tags need maintainer review.") from None
