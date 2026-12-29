"""Reconstruct the Release installs and the separate Ubuntu verification from Actions history."""

from dataclasses import dataclass
from datetime import datetime
import json
import subprocess
import time

from homebrew_formula import check_name, install_proof
import release_archive as archive
from release_archive import TARGETS, Failure, require
import release_homebrew as brew
from release_homebrew import MAIN, RELEASE_WORKFLOW, REPO, WEB

WORKFLOW = ".github/workflows/homebrew.yml"
PACKAGE = "qualify / Release packages / "
ASAN = "qualify / AddressSanitizer (macOS, platform + scanner)"
SIMULATION = "qualify / Release draft rehearsal (simulated GitHub)"
DRAFT = "draft"
PROPOSAL = "propose"
TEST = "Test Homebrew "
RECEIPT = "Confirm draft "
ATTEST = "Attest the three archives and SHA256SUMS"
UPLOAD = "Verify the three packages again and create one draft of the attested bytes"
PUBLIC = "Verify public assets "
MAX_CARRY_OVERS = 50
PUBLIC_DELAYS = (0, 1, 2, 4)
PUBLIC_OUTCOMES = ("success", "failure", "cancelled", "timed_out")
RELEASE_OUTCOMES = (*PUBLIC_OUTCOMES, "action_required", "neutral")


def transfer_job(version):
    return f"qualify / Package transfer for refs/tags/v{version}"


def prerequisites(version):
    return ("tag", transfer_job(version), ASAN, SIMULATION)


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


def matching_step(job, prefix, expected):
    require(isinstance(job["steps"], list), "missing job steps")
    tests = [step for step in job["steps"] if step["name"].startswith(prefix)]
    require(len(tests) == 1 and tests[0]["name"] == expected,
            f"expected one {prefix.strip()} step for these bytes")
    return tests[0]


def required_step(job, prefix, expected):
    step = matching_step(job, prefix, expected)
    require(passed(step), f"expected a successful {prefix.strip()} step for these bytes")
    return step


def package_step(release, target):
    name = archive.archive_name(release.version, target)
    _, size, digest = release.pins[name]
    proof = install_proof(release.version, release.revision, target, size, digest)
    return check_name(target, digest, proof)


def execution_times(job, prefix, expected):
    """Copies retain the job interval and, for native checks, the step interval."""
    require(passed(job), "missing successful job")
    start, end = timestamp(job["started_at"]), timestamp(job["completed_at"])
    if expected is None:
        require(start <= end, "inconsistent job times")
        return start, end
    test = required_step(job, prefix, expected)
    tested, done = timestamp(test["started_at"]), timestamp(test["completed_at"])
    require(start <= tested < done <= end, "inconsistent job and test times")
    return start, tested, done, end


def check_order(attempt, gates, packages):
    """Check the actual inputs of the successful simulation and draft."""
    tag, transfer, asan, simulation = (attempt.job(name) for name in gates)
    require(timestamp(tag["completed_at"]) <= timestamp(transfer["started_at"])
            and timestamp(transfer["completed_at"]) <= timestamp(asan["started_at"])
            and timestamp(asan["completed_at"]) <= timestamp(simulation["started_at"])
            and timestamp(simulation["completed_at"]) <= timestamp(attempt.job(DRAFT)["started_at"]),
            "inconsistent Release prerequisite order")
    for name in packages:
        package = attempt.job(name)
        require(timestamp(transfer["completed_at"]) <= timestamp(package["started_at"]),
                "package predates transfer selection")
        require(timestamp(package["completed_at"]) <= timestamp(simulation["started_at"]),
                "install after simulation")


def package_sanitizer(attempt, version, start):
    # Package jobs collect results even after a failed ASan. The successful
    # sanitizer may be a retry, so check this edge where the package ran.
    transfer = attempt.job(transfer_job(version))
    asan = attempt.job(ASAN)
    begin, end = timestamp(asan["started_at"]), timestamp(asan["completed_at"])
    require(passed(transfer) and timestamp(transfer["completed_at"]) <= begin <= end <= start,
            "inconsistent transfer, macOS ASan and package order")
    require(passed(asan) or (asan["status"] == "completed" and begin >= attempt.started
                             and asan["conclusion"] in ("failure", "timed_out")),
            "package did not follow macOS ASan")
    return begin, end


def copied_success(first, current, times):
    if times[0] >= current.started:
        return False
    require(times[-1] < current.started, "job overlaps the attempt boundary")
    require(current.number > 1, "job predates the first attempt")
    require(first.number - current.number < MAX_CARRY_OVERS, "attempt history limit reached")
    return True


def trace_installs(release, first, *, legacy_proof=None):
    """Trace every required success through each intervening attempt in its run.

    Only the historical replay accepts a validation matrix. A Release needs
    both the native package steps and the jobs that gated its draft.
    """
    if legacy_proof:
        gates = ()
        workflow, prefix, step = WORKFLOW, "validate", "Test formula "
        names = {f"validate ({t.triple})": t for t in TARGETS}
        expected = {t: f"{step}{t.triple} {legacy_proof}" for t in TARGETS}
    else:
        gates = prerequisites(release.version)
        workflow, prefix, step = RELEASE_WORKFLOW, PACKAGE, TEST
        names = {PACKAGE + t.triple: t for t in TARGETS}
        expected = {t: package_step(release, t) for t in TARGETS}
    pending = dict.fromkeys((*names, *gates))
    links, seen_ids = {}, set()
    number = first.number
    current = first
    while pending:
        affected = ", ".join(pending)
        try:
            if number != first.number:
                previous = read_attempt(release, workflow, first.run, number)
                require(previous.identity == first.identity and previous.started < current.started,
                        "inconsistent attempt history")
                if gates:
                    require(previous.workflow["status"] == "completed"
                            and previous.workflow["conclusion"] in RELEASE_OUTCOMES,
                            "unfinished prior Release attempt")
                current = previous
            platforms = set()
            for job in current.jobs:
                require(job["id"] not in seen_ids, "reused job ID")
                seen_ids.add(job["id"])
                if job["name"].startswith(prefix):
                    require(job["name"] in names and job["name"] not in platforms,
                            "unexpected or duplicate platform")
                    platforms.add(job["name"])
            carried = {}
            for name, copied in pending.items():
                target = names.get(name)
                affected = target.triple if target else name
                job = current.job(name)
                times = execution_times(job, step, expected.get(target))
                require(copied is None or times == copied, "execution times changed between attempts")
                if copied_success(first, current, times):
                    carried[name] = times
                elif target:
                    if gates:
                        # A later sanitizer rerun can hide a different,
                        # copied success used by the original package.
                        sanitizer = package_sanitizer(current, release.version, times[0])
                        if copied_success(first, current, sanitizer):
                            carried[ASAN] = sanitizer
                    url = f"{WEB}/actions/runs/{first.run}/job/{job['id']}"
                    origin = "fresh in" if number == first.number else "reused from"
                    links[target] = f"[Passed]({url}) · {origin} attempt {number}"
            if number == first.number and gates:
                affected = "Release dependencies"
                check_order(first, gates, names)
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
        draft = attempt.job(DRAFT)
        if not passed(attempt.workflow) or not passed(draft):
            continue
        start = timestamp(draft["started_at"])
        require(start >= attempt.started, "draft copied from another attempt")
        for prefix, expected in ((ATTEST, ATTEST), (UPLOAD, UPLOAD), (RECEIPT, RECEIPT + release.receipt)):
            step = required_step(draft, prefix, expected)
            require(start <= timestamp(step["started_at"]) <= timestamp(step["completed_at"])
                    <= timestamp(draft["completed_at"]), "inconsistent attestation and upload times")
            start = timestamp(step["completed_at"])
        matches.append(attempt)
    require(len(matches) == 1, "expected one attested Release attempt confirming these asset IDs. "
            "Legacy releases have no package install evidence. Do not replace assets or retry a legacy tag")
    return matches[0]


@dataclass(frozen=True)
class PublicJob:
    id: int
    workflow: tuple
    run_started: datetime
    started: datetime
    step_started: datetime
    step_finished: datetime


def public_job(release, source, public, trigger, *, expected_job=None):
    """Only the initial lookup can wait for a pending verification step."""
    expected = PUBLIC + release.proof(source)
    pending = None
    for delay in PUBLIC_DELAYS:
        if delay:
            time.sleep(delay)
        attempt = read_attempt(release, WORKFLOW, *public)
        require(trigger is None or attempt.identity[:2] == trigger, "unexpected Homebrew trigger")
        require(len(attempt.jobs) == 1, "expected a single Ubuntu verification job")
        job = attempt.job(PROPOSAL)
        # A historical failed write may have left a valid signed branch.
        # A job claiming to be the current writer must still be running.
        running = (attempt.workflow["status"] == "in_progress" and attempt.workflow["conclusion"] is None
                   and job["status"] == "in_progress" and job["conclusion"] is None
                   and job["completed_at"] is None)
        if not running:
            require(trigger is None and attempt.workflow["status"] == "completed"
                    and attempt.workflow["conclusion"] in PUBLIC_OUTCOMES
                    and job["status"] == "completed" and job["conclusion"] in PUBLIC_OUTCOMES,
                    "invalid public verification job")
        step = matching_step(job, PUBLIC, expected)
        start = timestamp(step["started_at"])
        started = timestamp(job["started_at"])
        require(attempt.started <= started <= start, "public verification from another attempt")
        identity = (job["id"], attempt.identity, attempt.started, started, start)
        require(pending is None or pending == identity, "public verification changed during lookup")
        if passed(step):
            done = timestamp(step["completed_at"])
            require(start < done, "public verification times")
            if not running:
                require(done <= timestamp(job["completed_at"]), "public verification after job")
            verified = PublicJob(*identity, done)
            require(expected_job is None or verified == expected_job, "Homebrew writer changed")
            return verified
        require(expected_job is None and trigger is not None and step["status"] == "in_progress"
                and step["conclusion"] is None and step["completed_at"] is None,
                "public verification did not succeed")
        pending = identity
    raise Failure("public verification still pending in GitHub history, retry the Ubuntu job")


@dataclass(frozen=True)
class Validation:
    release: brew.Release
    source: str
    build: tuple
    public: tuple
    job: PublicJob
    links: dict

    @property
    def message(self):
        # A denied PR creation leaves only the signed branch. Bind the
        # original job links here before any PR description exists.
        jobs = [self.job.id, *(self.links[target] for target in TARGETS)]
        return (f"sweep {self.release.version} (Homebrew)\n\n"
                f"BREW.4 main {self.source} proof {self.release.proof(self.source)}\n"
                f"Release {self.build[0]}/{self.build[1]} Homebrew {self.public[0]}/{self.public[1]}\n"
                f"Jobs {archive.sha256(json.dumps(jobs).encode())}")

    @property
    def reference(self):
        run, number = self.build
        return f"[Release {run}, attempt {number}]({WEB}/actions/runs/{run}/attempts/{number})"

    @property
    def verification(self):
        run, number = self.public
        return f"[Public verification {run}, attempt {number}]({WEB}/actions/runs/{run}/job/{self.job.id})"

    def summary(self, heading):
        rows = "\n".join(f"- {target.title} · {self.links[target]}" for target in TARGETS)
        return (f"### {heading} · {self.reference}\n\n{rows}\n\n"
                f"{self.verification} checked four public downloads on Ubuntu x86-64. "
                "Native Homebrew installed loopback copies, without fetching from GitHub.\n")


class Verifier:
    """Reuse verified downloads only within one invocation, by the complete public identity."""

    def __init__(self, *, live_attempt=None, trigger=None):
        require((live_attempt is None) == (trigger is None), "incomplete live Homebrew identity")
        self.live_attempt = live_attempt
        self.trigger = trigger
        self.writer = None
        self.attested = {}

    def recheck_writer(self):
        """Re-read the triggering job, even when recovering a different signed attempt."""
        require(self.writer is not None, "no verified Homebrew writer")
        try:
            return public_job(self.writer.release, self.writer.source, self.live_attempt, self.trigger,
                              expected_job=self.writer.job)
        except (KeyError, TypeError, ValueError, AttributeError, OSError, subprocess.CalledProcessError):
            raise Failure("Cannot confirm the active Homebrew writer. Retry the Ubuntu job") from None

    def verify(self, release, source, public, *, pinned=None):
        try:
            # Re-reading a brand-new branch does not turn its current
            # writer into a historical recovery attempt.
            trigger = self.trigger if public == self.live_attempt else None
            if trigger is not None and self.writer is not None:
                require((release, source) == (self.writer.release, self.writer.source),
                        "Homebrew writer changed release or source")
                job = self.recheck_writer()
            else:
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
            require(attempt.run != public[0], "Release and Homebrew runs must be distinct")
            links = trace_installs(release, attempt)
            validation = Validation(release, source, (attempt.run, attempt.number), public, job, links)
            if trigger is not None and pinned is None and self.writer is None:
                self.writer = validation
            return validation
        except (KeyError, TypeError, ValueError, AttributeError, OSError, subprocess.CalledProcessError):
            raise Failure("Unavailable or malformed verification history. Recover the original Release "
                          "and Homebrew attempts before retrying") from None

    def verified_downloads(self, release, output):
        """Only for the proposal, from the preceding verification step in this job."""
        require(self.live_attempt is not None, "only the live proposal can use verification output")
        try:
            found = json.loads(output)
            require(isinstance(found, list) and 0 < len(found) <= 30
                    and all(isinstance(row, list) and len(row) == 2 and all(map(positive_id, row))
                            for row in found), "missing attested Release attempts")
            self.attested[release] = [tuple(row) for row in found]
        except ValueError:
            raise Failure("missing public verification output") from None
