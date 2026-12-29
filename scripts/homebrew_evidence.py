"""Reconstruct the Release installs and the separate Ubuntu verification from Actions history."""

from dataclasses import dataclass
from datetime import datetime
import json
import subprocess

from homebrew_formula import check_name, install_proof
import release_archive as archive
from release_archive import TARGETS, Failure, require
import release_homebrew as brew
from release_homebrew import MAIN, RELEASE_WORKFLOW, REPO, WEB

WORKFLOW = ".github/workflows/homebrew.yml"
PACKAGE = "qualify / Release packages / "
SIMULATION = "qualify / Release draft rehearsal (simulated GitHub)"
TEST = "Test Homebrew "
RECEIPT = "Confirm draft "
ATTEST = "Attest the three archives and SHA256SUMS"
UPLOAD = "Verify the three packages again and create one draft of the attested bytes"
PUBLIC = "Verify public assets "
MAX_CARRY_OVERS = 50


def timestamp(value):
    """GitHub Actions reports UTC seconds. Reject ambiguous or invalid times."""
    fmt = "%Y-%m-%dT%H:%M:%SZ"
    instant = datetime.strptime(value, fmt)
    require(instant.strftime(fmt) == value, "invalid timestamp")
    return instant


def positive_id(value):
    return type(value) is int and value > 0


@dataclass(frozen=True)
class Attempt:
    run: int
    number: int
    workflow: dict
    jobs: list

    @property
    def started(self):
        return timestamp(self.workflow["run_started_at"])

    @property
    def identity(self):
        return tuple(self.workflow[key] for key in ("event", "head_sha", "workflow_id"))

    def job(self, name):
        matches = [job for job in self.jobs if job["name"] == name]
        require(len(matches) == 1, f"missing or duplicate job {name}")
        return matches[0]


def read_attempt(release, workflow, run, number):
    """Read one exact attempt, including failed runs and an in-flight proposal."""
    path = f"actions/runs/{run}/attempts/{number}"
    info = brew.api(path)
    event, revision = info["event"], info["head_sha"]
    tag = "v" + release.version
    ref = MAIN if event == "workflow_dispatch" else f"refs/tags/{tag}"
    require(positive_id(info["id"]) and info["id"] == run
            and positive_id(info["run_attempt"]) and info["run_attempt"] == number
            and positive_id(info["workflow_id"])
            and info["path"] in (workflow, f"{workflow}@{ref}")
            and info["repository"]["full_name"] == REPO
            and info["head_repository"]["full_name"] == REPO
            and archive.REVISION.fullmatch(revision)
            and ((workflow == WORKFLOW and event == "workflow_dispatch" and info["head_branch"] == "main")
                 or (event == ("push" if workflow == RELEASE_WORKFLOW else "release")
                     and info["head_branch"] == tag and revision == release.revision)),
            "unexpected validation run")
    listing = brew.api(path + "/jobs?per_page=100")
    jobs = listing["jobs"]
    require(isinstance(jobs, list) and positive_id(listing["total_count"])
            and listing["total_count"] == len(jobs) <= 100, "incomplete job list")
    seen = set()
    for job in jobs:
        require(positive_id(job["id"]) and job["id"] not in seen
                and positive_id(job["run_id"]) and job["run_id"] == run
                and positive_id(job["run_attempt"]) and job["run_attempt"] == number
                and job["head_sha"] == revision, "inconsistent job identity")
        seen.add(job["id"])
    return Attempt(run, number, info, jobs)


def passed(result):
    return result["status"] == "completed" and result["conclusion"] == "success"


def required_step(job, prefix, expected):
    require(isinstance(job["steps"], list), "missing job steps")
    tests = [step for step in job["steps"] if step["name"].startswith(prefix)]
    require(len(tests) == 1 and tests[0]["name"] == expected and passed(tests[0]),
            f"expected one successful {prefix.strip()} step for these bytes")
    return tests[0]


def package_step(release, target):
    name = archive.archive_name(release.version, target)
    _, size, digest = release.pins[name]
    proof = install_proof(release.version, release.revision, target, size, digest)
    return check_name(target, digest, proof)


def execution_times(job, prefix, expected):
    """A copy retains both intervals, even though GitHub gives it a new ID."""
    require(passed(job), "missing successful job")
    test = required_step(job, prefix, expected)
    start, end = timestamp(job["started_at"]), timestamp(job["completed_at"])
    tested, done = timestamp(test["started_at"]), timestamp(test["completed_at"])
    require(start <= tested < done <= end, "inconsistent job and test times")
    return start, tested, done, end


def trace_installs(release, first, *, legacy_proof=None):
    """Trace each copied success through every intervening attempt in its run.

    The old matrix is replayed only as historical evidence. A package proof
    can never be obtained from a validation job or from another run.
    """
    if legacy_proof:
        workflow, prefix, step = WORKFLOW, "validate", "Test formula "
        names = {f"validate ({t.triple})": t for t in TARGETS}
        expected = {t: f"{step}{t.triple} {legacy_proof}" for t in TARGETS}
    else:
        workflow, prefix, step = RELEASE_WORKFLOW, PACKAGE, TEST
        names = {PACKAGE + t.triple: t for t in TARGETS}
        expected = {t: package_step(release, t) for t in TARGETS}
    pending = dict.fromkeys(TARGETS)
    links, seen_ids = {}, set()
    number = first.number
    while pending:
        affected = ", ".join(target.triple for target in pending)
        try:
            if number == first.number:
                current = first
            else:
                previous = read_attempt(release, workflow, first.run, number)
                require(previous.identity == first.identity and previous.started < current.started,
                        "inconsistent attempt history")
                current = previous
            jobs = {}
            for job in current.jobs:
                require(job["id"] not in seen_ids, "reused job ID")
                seen_ids.add(job["id"])
                if job["name"].startswith(prefix):
                    target = names.get(job["name"])
                    require(target and target not in jobs, "unexpected or duplicate platform")
                    jobs[target] = job
            carried = {}
            for target, copied in pending.items():
                affected = target.triple
                require(target in jobs, "missing platform")
                job = jobs[target]
                times = execution_times(job, step, expected[target])
                require(copied is None or times == copied, "execution times changed between attempts")
                start, _, _, end = times
                if not legacy_proof:
                    require(end <= timestamp(first.job(SIMULATION)["started_at"]), "install after simulation")
                if start < current.started:
                    require(end < current.started, "job overlaps the attempt boundary")
                    require(number > 1, "job predates the first attempt")
                    require(first.number - number < MAX_CARRY_OVERS, "attempt history limit reached")
                    carried[target] = times
                else:
                    url = f"{WEB}/actions/runs/{first.run}/job/{job['id']}"
                    origin = "fresh in" if number == first.number else "reused from"
                    links[target] = f"[Passed]({url}) · {origin} attempt {number}"
            pending = carried
            number -= 1
        except (Failure, KeyError, TypeError, ValueError, AttributeError, OSError,
                subprocess.CalledProcessError) as error:
            reason = str(error) if isinstance(error, Failure) else "unavailable or malformed history"
            raise Failure(f"native validation for {affected} in run {first.run}, attempt {number}: "
                          f"{reason}. Restore the original history or stop for maintainer review.") from None
    return links


def release_attempt(release, invocations):
    """An attestation can precede a failed upload. Require the actual confirmed draft."""
    matches = []
    for run, number in invocations:
        attempt = read_attempt(release, RELEASE_WORKFLOW, run, number)
        draft = attempt.job("draft")
        if not passed(attempt.workflow) or not passed(draft):
            continue
        start = timestamp(draft["started_at"])
        require(start >= attempt.started, "draft copied from another attempt")
        # A skipped prerequisite can coexist with an overall green run.
        # Only the upgrade matrix may be absent on a stable tag.
        for name in ("tag", f"qualify / Package transfer for refs/tags/v{release.version}",
                     "qualify / AddressSanitizer (macOS, platform + scanner)", SIMULATION):
            job = attempt.job(name)
            require(passed(job) and timestamp(job["started_at"]) <= timestamp(job["completed_at"]) <= start,
                    f"missing successful Release prerequisite {name}")
        for prefix, expected in ((ATTEST, ATTEST), (UPLOAD, UPLOAD), (RECEIPT, RECEIPT + release.receipt)):
            step = required_step(draft, prefix, expected)
            require(start <= timestamp(step["started_at"]) <= timestamp(step["completed_at"])
                    <= timestamp(draft["completed_at"]), "inconsistent attestation and upload times")
            start = timestamp(step["completed_at"])
        matches.append(attempt)
    require(len(matches) == 1, "expected one attested Release attempt confirming these asset IDs. "
            "Legacy releases have no package install evidence. Do not replace assets or retry a legacy tag")
    return matches[0]


def public_job(release, source, public, trigger):
    """The verification step must have succeeded. The later write may still be running or have failed."""
    attempt = read_attempt(release, WORKFLOW, *public)
    require(trigger is None or attempt.identity[:2] == trigger, "unexpected Homebrew trigger")
    require(len(attempt.jobs) == 1, "expected a single Ubuntu verification job")
    job = attempt.job("propose")
    step = required_step(job, PUBLIC, PUBLIC + release.proof(source))
    require(attempt.started <= timestamp(job["started_at"]) <= timestamp(step["started_at"])
            <= timestamp(step["completed_at"]), "public verification from another attempt")
    if job["status"] == "completed":
        require(timestamp(step["completed_at"]) <= timestamp(job["completed_at"]),
                "public verification after job")
    else:
        require(job["status"] == "in_progress", "invalid public verification job")
    return job["id"]


@dataclass(frozen=True)
class Validation:
    release: brew.Release
    source: str
    build: tuple
    public: tuple
    job: int
    links: dict

    @property
    def message(self):
        return (f"sweep {self.release.version} (Homebrew)\n\n"
                f"BREW.4 main {self.source} proof {self.release.proof(self.source)}\n"
                f"Release {self.build[0]}/{self.build[1]} Homebrew {self.public[0]}/{self.public[1]}")

    @property
    def reference(self):
        run, number = self.build
        return f"[Release {run}, attempt {number}]({WEB}/actions/runs/{run}/attempts/{number})"

    @property
    def verification(self):
        run, number = self.public
        return f"[Public verification {run}, attempt {number}]({WEB}/actions/runs/{run}/job/{self.job})"

    def summary(self, heading):
        rows = "\n".join(f"- {target.title} · {self.links[target]}" for target in TARGETS)
        return (f"### {heading} · {self.reference}\n\n{rows}\n\n"
                f"{self.verification} checked four public downloads on Ubuntu x86-64. "
                "Native Homebrew installed loopback copies, without fetching from GitHub.\n")


class Verifier:
    """Reuse verified downloads only within one invocation, by the complete public identity."""

    def __init__(self):
        self.attested = {}

    def verify(self, release, source, public, *, trigger=None, pinned=None):
        try:
            job = public_job(release, source, public, trigger)
            if release not in self.attested:
                self.attested[release] = brew.public_checks(release)
            candidates = self.attested[release]
            if pinned is not None:
                require(pinned in candidates, "signed proposal's Release attempt is not attested")
                candidates = [pinned]
            try:
                attempt = release_attempt(release, candidates)
            except Failure as error:
                raise Failure(f"native validation of v{release.version}: {error}") from None
            links = trace_installs(release, attempt)
            return Validation(release, source, (attempt.run, attempt.number), public, job, links)
        except (KeyError, TypeError, ValueError, AttributeError, OSError, subprocess.CalledProcessError):
            raise Failure("Unavailable or malformed verification history. Recover the original Release "
                          "and Homebrew attempts before retrying") from None

    def verified_downloads(self, release, output):
        """Only for the proposal, from the preceding verification step in this job."""
        try:
            found = json.loads(output)
            require(isinstance(found, list) and 0 < len(found) <= 30
                    and all(isinstance(row, list) and len(row) == 2 and all(map(positive_id, row))
                            for row in found), "missing attested Release attempts")
            self.attested[release] = [tuple(row) for row in found]
        except ValueError:
            raise Failure("missing public verification output") from None
