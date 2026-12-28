#!/usr/bin/env python3
"""Propose a validated Sweep formula or check its pull request from trusted main."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile

import release_archive as archive
from release_archive import TARGETS, Failure, require
from release_homebrew import (FORMULA, MAIN, REPO, VERSION, api, formula, git, published,
                              requested_tag, version_of)

PREFIX = "automation/homebrew/v"
BOT = "github-actions[bot]"
# Everything Homebrew loads from this repository once it is tapped: formulae
# (in the first of these directories that exists, else the root), casks,
# external commands, aliases and the tap's own tables. Pathspecs.
TAP = ("Formula", "HomebrewFormula", "Casks", "cmd", "Aliases", "audit_exceptions",
       "style_exceptions", "formula_renames.json", "cask_renames.json", "tap_migrations.json",
       "pypi_formula_mappings.json", "synced_versions_formulae.json",
       "disabled_new_usr_local_relocation_formulae.json", ":(glob)*.rb")
WEB = f"https://github.com/{REPO}"
# The validation job of each platform and its test step, as named in homebrew.yml.
JOB = "validate"
STEP = "Test formula "
# A change to any of these invalidates earlier validation runs.
TOOLING = (".github/workflows/homebrew.yml", ".github/workflows/ci.yml",
           ".github/workflows/release.yml", ".github/workflows/qualify.yml", ".github/workflows/package.yml",
           "scripts/release_candidate.py", "scripts/release_draft.py", "scripts/release_transfer.py",
           "scripts/homebrew_smoke.py", "scripts/homebrew_pr.py",
           "scripts/release_homebrew.py", "scripts/release_archive.py",
           "scripts/release_linux.py")


def rev(repo, ref):
    return git(repo, "rev-parse", "--verify", ref).decode().strip()


def fetch(repo, ref):
    git(repo, "fetch", "--quiet", "--no-tags", "origin", ref)
    return rev(repo, "FETCH_HEAD")


def version_key(version):
    return tuple(map(int, version.split(".")))


def read_formula(repo, commit):
    """The committed formula as data. Only its version and digests may vary."""
    entry = git(repo, "ls-tree", commit, "Formula")
    require(not entry or entry.startswith(b"040000 tree "), "unexpected Formula path")
    entry = git(repo, "ls-tree", commit, FORMULA)
    if not entry:
        return None
    require(entry.startswith(b"100644 blob "), "unexpected formula mode")
    ruby = git(repo, "show", f"{commit}:{FORMULA}")
    version = re.search(rb'^  version "([0-9.]+)"$', ruby, re.M)
    digests = [digest.decode() for digest in
               re.findall(rb'^ +sha256 "([0-9a-f]{64})"$', ruby, re.M)]
    require(version and len(digests) == len(TARGETS), "unrecognized formula")
    version = version[1].decode()
    # The formula and archive_names() list the platforms in the same order.
    # Comparing the whole file covers the platforms this host cannot run.
    names = archive.archive_names(version)
    require(ruby == formula(version, dict(zip(names, digests, strict=True))), "modified formula")
    return version, ruby


def baseline(repo, source, tip):
    """A missing path is a first install only if main never contained it."""
    require(git(repo, "rev-parse", "--is-shallow-repository").strip() == b"false",
            "need full history to check for withdrawal")
    require(git(repo, "merge-base", "--all", source, tip).split() == [source.encode()],
            "validated revision no longer on main")
    require(not git(repo, "diff", "--name-only", source, tip, "--", *TOOLING),
            "Homebrew tooling changed, rerun validation on main")
    before = read_formula(repo, source)
    current = read_formula(repo, tip) if tip != source else before
    if current is None:
        require(not git(repo, "log", "-1", "--full-history", "--format=%H", tip, "--", FORMULA),
                "formula withdrawn, maintainer recovery required")
    elif before and current != before:
        require(version_key(current[0]) > version_key(before[0]), "formula regressed or checksum changed")
    return current


def needs_update(current, release):
    if current is None:
        return True
    version, ruby = current
    if version == release.version:
        require(ruby == release.ruby, "same version has different bytes")
    else:
        require(ruby == published("v" + version, event=False).ruby,
                "main formula differs from its published release")
    return version_key(version) < version_key(release.version)


def only_formula(repo, base, head):
    changed = git(repo, "diff-tree", "-r", "--no-renames", "--name-only", "-z", base, head)
    return changed == FORMULA.encode() + b"\0"


def tap_changes(repo, old, new):
    return git(repo, "diff", "--no-renames", "--name-only", old, new, "--", *TAP)


def check_diff(repo, base, head, release):
    require(only_formula(repo, base, head), "expected only Formula/sweep.rb")
    require(read_formula(repo, head) == (release.version, release.ruby),
            "proposed formula differs from validated release")


def create_branch(repo, parent, release, source):
    # Compare GitHub's tree to a private local index before creating any ref.
    # POST git/refs is create-only, even if someone wins the race for the name.
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(tmp) / "index"))
        git(repo, "read-tree", parent, env=env)
        blob = git(repo, "hash-object", "-w", "--stdin", input=release.ruby).decode().strip()
        git(repo, "update-index", "--add", "--cacheinfo", f"100644,{blob},{FORMULA}", env=env)
        tree = git(repo, "write-tree", env=env).decode().strip()
    check_diff(repo, parent, tree, release)
    result = api("git/trees", method="POST", data={
        "base_tree": rev(repo, parent + "^{tree}"),
        "tree": [dict(path=FORMULA, mode="100644", type="blob", content=release.ruby.decode())],
    })
    require(result["sha"] == tree, "unexpected GitHub tree")
    run = os.environ["GITHUB_RUN_ID"]
    attempt = os.environ["GITHUB_RUN_ATTEMPT"]
    message = f"sweep {release.version} (Homebrew)\n\nValidated {source} in {run}/{attempt}"
    commit = api("git/commits", method="POST",
                 data=dict(message=message, tree=tree, parents=[parent]))
    require(commit["tree"]["sha"] == tree and [p["sha"] for p in commit["parents"]] == [parent],
            "unexpected GitHub commit")
    if fetch(repo, MAIN) != parent:
        return False
    ref = "refs/heads/" + PREFIX + release.version
    write("git/refs", dict(ref=ref, sha=commit["sha"]))
    require(git(repo, "ls-remote", "--refs", "origin", ref),
            "could not confirm branch creation, check permissions")
    return True


def write(path, data, method="POST"):
    # The caller always reads the remote result, including after an ambiguous
    # response. Never infer from a failed POST that no branch or PR exists.
    try:
        api(path, method=method, data=data)
    except (subprocess.CalledProcessError, ValueError):
        print(f"Unconfirmed {method} {path}, checking remote state")


def native_check(release, source, run, attempt):
    """Links to the native test of every platform, all from one run attempt.

    Each job records the exact proof in its successful test step. A PR body,
    a commit message or another job's output cannot establish that it ran.
    """
    path = f"actions/runs/{run}/attempts/{attempt}"
    workflow = api(path)
    require(workflow["path"].partition("@")[0] == ".github/workflows/homebrew.yml"
            and workflow["head_repository"]["full_name"] == REPO
            and ((workflow["event"] == "release" and workflow["head_sha"] == release.revision)
                 or (workflow["event"] == "workflow_dispatch" and workflow["head_branch"] == "main")),
            "unexpected validation run")
    listing = api(path + "/jobs?per_page=100")
    require(listing["total_count"] == len(listing["jobs"]), "incomplete job list")
    jobs = [job for job in listing["jobs"] if job["name"].startswith(JOB)]
    require(sorted(job["name"] for job in jobs)
            == sorted(f"{JOB} ({target.triple})" for target in TARGETS),
            "expected one native validation per platform")
    proof = release.proof(source)
    links = {}
    for target in TARGETS:
        job, = [job for job in jobs if job["name"] == f"{JOB} ({target.triple})"]
        tests = [step for step in job["steps"] if step["name"].startswith(STEP)]
        require(job["conclusion"] == "success" and len(tests) == 1
                and tests[0]["name"] == f"{STEP}{target.triple} {proof}"
                and tests[0]["conclusion"] == "success",
                f"missing successful native validation for these bytes ({target.triple})")
        # "Re-run failed jobs" copies earlier successes into the new attempt
        # under its number. Only their start times still show it.
        require(job["started_at"] >= workflow["run_started_at"],
                f"native validation from an earlier attempt ({target.triple}), re-run all jobs")
        links[target] = f"{WEB}/actions/runs/{run}/job/{job['id']}"
    return links


def description(release, old, source, head, links):
    version = release.version
    transition = f"Sweep {old[0]} → {version}" if old else f"First install of Sweep {version}"
    title = f"Homebrew · {transition}"
    rows = "\n".join(f"| {target.title} | `{name}` | `{digest}` | [Passed]({links[target]}) |"
                     for target, (name, digest) in zip(TARGETS, release.digests.items(), strict=True))
    body = f"""Merge to make [Sweep v{version}]({WEB}/releases/tag/v{version}) available through the tap.
Hold or close this PR to leave the tap unchanged.

| Platform | Archive | SHA-256 | Native validation |
| --- | --- | --- | --- |
{rows}

- Tag commit `{release.revision}`
- Validated main `{source}`
- Proposal `{head}`

On its own runner, each validation checked every row of SHA256SUMS against GitHub's
digests, its archive and provenance, the URL Homebrew selected, installed bytes,
license and notices, version, help, a fixture scan, `brew test`, uninstall and untap.

Approve the workflow run if prompted. Review the formula check against current
`main` before merging."""
    return dict(title=title, body=body)


def check_owner(pull, branch, head, *, allow_closed=False):
    closed = allow_closed and pull["state"] == "closed" and not pull["merged_at"]
    require((pull["state"] == "open" or closed) and pull["draft"] is False
            and pull["user"]["login"] == BOT
            and pull["base"]["repo"]["full_name"] == REPO and pull["base"]["ref"] == "main"
            and (pull["head"]["repo"] or {}).get("full_name") == REPO
            and pull["head"]["ref"] == branch and pull["head"]["sha"] == head,
            "proposal ownership, state or head changed")


def proposal_commit(original):
    """Read the single signed Actions commit that created the proposal."""
    commit = api(f"commits/{original}")
    # GitHub can sign REST commits as web-flow on behalf of the bot. Neither
    # that shared committer nor a bot author alone identifies our proposal.
    verification = commit["commit"].get("verification") or {}
    require(commit.get("sha") == original and len(commit["parents"]) == 1
            and (commit.get("author") or {}).get("login") == BOT
            and (commit.get("committer") or {}).get("login") in (BOT, "web-flow")
            and verification.get("verified") is True and verification.get("reason") == "valid",
            "expected a single automation commit with the Actions bot as author and a valid signature")
    return commit


def verified_branch(repo, version, tip, *, pull=None, allow_update=False):
    """Recover the original validation from a branch, including a partial create."""
    branch = PREFIX + version
    head = fetch(repo, "refs/heads/" + branch)
    original = head
    if pull:
        check_owner(pull, branch, head)
        if allow_update:
            # An explicit Update branch merge can advance the PR under strict
            # branch rules. Only CI accepts that, never automatic supersession.
            match = re.search(r"^- Proposal `([0-9a-f]{40})`$", pull["body"] or "", re.M)
            require(match and git(repo, "merge-base", "--all", match[1], head).split()
                    == [match[1].encode()], "original proposal missing from head")
            original = match[1]
    commit = proposal_commit(original)
    parent = commit["parents"][0]["sha"]
    message = re.fullmatch(rf"sweep {re.escape(version)} \(Homebrew\)\n\n"
                           r"Validated ([0-9a-f]{40}) in ([0-9]+)/([0-9]+)",
                           commit["commit"]["message"].rstrip("\n"))
    require(message, "unexpected proposal commit")
    source, run, attempt = message.groups()
    release = published("v" + version, event=False)
    old = baseline(repo, source, parent)
    require(baseline(repo, parent, tip) == old and needs_update(old, release),
            "proposal is stale against main")
    check_diff(repo, parent, original, release)
    if allow_update:
        require(read_formula(repo, head) == (version, release.ruby), "wrong proposed formula bytes")
    links = native_check(release, source, run, attempt)
    text = description(release, old, source, original, links)
    if pull:
        require(all(pull[key] == value for key, value in text.items()), "proposal text was edited")
    return text


def open_proposals():
    active = {}
    for pull in api("pulls?state=open&per_page=100", paginate=True):
        head = pull["head"]
        if (head["repo"] or {}).get("full_name") != REPO or not head["ref"].startswith(PREFIX):
            continue
        name = head["ref"][len(PREFIX):]
        if not VERSION.fullmatch(name):
            continue
        require(name not in active, "ambiguous proposal branches")
        active[name] = pull
    return active


def closed_proposal(branch):
    # Query this version only. Replaying a release must respect a hold even
    # if the maintainer deleted the branch along with closing the PR.
    owner = REPO.split("/")[0]
    pulls = api(f"pulls?state=closed&head={owner}:{branch}&per_page=1")
    return pulls[0] if pulls else None


def summary(version, result, pull=None):
    link = f" · [Review PR #{pull['number']}]({pull['html_url']})" if pull else ""
    message = f"### Homebrew v{version} · {result}{link}"
    print(message)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as output:
        print(message, file=output)


def recheck(pull, *, allow_closed=False):
    latest = api(f"pulls/{pull['number']}")
    check_owner(latest, pull["head"]["ref"], pull["head"]["sha"], allow_closed=allow_closed)
    require(latest["title"] == pull["title"] and latest["body"] == pull["body"],
            f"PR #{pull['number']} changed during supersession")
    return latest["state"] == "open"


def link_successor(older, successor):
    # A PATCH of the PR body can overwrite a maintainer edit made after
    # our last read. Leave the description alone, even when closing.
    path = f"issues/{older['number']}/comments"
    message = f"Superseded by {successor['html_url']}."

    def linked():
        return any((comment["user"] or {}).get("login") == BOT and comment["body"] == message
                   for comment in api(path + "?per_page=100", paginate=True))

    if not linked():
        write(path, dict(body=message))
        require(linked(), "could not confirm successor link")


def supersede(repo, tip, active):
    winner = max(active, key=version_key)
    successor = active[winner]
    verified_branch(repo, winner, tip, pull=successor)
    require(fetch(repo, MAIN) == tip, "main changed during verification")
    summary(winner, "Ready for maintainer review", successor)

    def still_open(older):
        require(fetch(repo, MAIN) == tip, "main changed during supersession")
        recheck(successor)
        return recheck(older, allow_closed=True)

    conflicts = []
    for version, older in active.items():
        if version == winner:
            continue
        try:
            verified_branch(repo, version, tip, pull=older)
        except Failure as error:
            conflicts.append(f"PR #{older['number']}: {error}")
            continue

        if not still_open(older):
            continue
        link_successor(older, successor)
        if not still_open(older):
            continue
        write(f"pulls/{older['number']}", dict(state="closed"), "PATCH")
        require(not recheck(older, allow_closed=True), "could not confirm supersession")
        recheck(successor)
    if conflicts:
        raise Failure("Maintainer review required for " + ", ".join(conflicts))


def propose(repo, tag, proof):
    version = version_of(tag)
    branch = PREFIX + version
    source = rev(repo, "HEAD")
    # Retry a moving base only. After every write, query the remote before
    # deciding whether to continue, even if GitHub lost the response.
    for _ in range(3):
        tip = fetch(repo, MAIN)
        release = published(tag)
        require(release.proof(source) == proof, "release or formula changed since validation")
        # Before any write, and without relying on job results: a partial
        # re-run satisfies `needs` with successes from another attempt.
        native_check(release, source, os.environ["GITHUB_RUN_ID"], os.environ["GITHUB_RUN_ATTEMPT"])
        current = baseline(repo, source, tip)
        if not needs_update(current, release):
            return summary(version, "Already current or newer")
        active = open_proposals()
        if not any(version_key(v) >= version_key(version) for v in active):
            held = closed_proposal(branch)
            if held:
                result = "Already merged" if held["merged_at"] else "Closed without merge"
                return summary(version, result, held)
            if not git(repo, "ls-remote", "--refs", "origin", "refs/heads/" + branch):
                if not create_branch(repo, tip, release, source):
                    continue
            text = verified_branch(repo, version, tip)
            if fetch(repo, MAIN) != tip:
                continue
            write("pulls", dict(head=branch, base="main", draft=False, **text))
            active = open_proposals()
            require(version in active, "could not confirm PR creation, check permissions")
        if fetch(repo, MAIN) == tip:
            return supersede(repo, tip, active)
    raise Failure("main kept advancing, retry validation")


def check_pr(repo):
    """Classify Git objects only. Never check out or execute code from the PR."""
    pr_number = int(os.environ["PR_NUMBER"])
    head = fetch(repo, f"refs/pull/{pr_number}/head")
    require(head == os.environ["PR_HEAD"], "PR head changed, check the latest run")
    tip = rev(repo, "HEAD")
    bases = git(repo, "merge-base", "--all", tip, head).decode().split()
    require(len(bases) == 1, "ambiguous PR base")
    if not only_formula(repo, bases[0], head):
        print("Running full CI")
        # Full CI never inspects tap files, so they may change only alone, as
        # the formula reviewed below. This holds for every author. A branch
        # that carries the bytes main already has changes nothing.
        require(not tap_changes(repo, bases[0], head) or not tap_changes(repo, tip, head),
                "tap files changed together with other changes, or beyond the formula")
        return
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print("only=true", file=output)
    proposed = read_formula(repo, head)
    require(proposed, "formula removal requires maintainer review")
    version = proposed[0]
    pull = api(f"pulls/{pr_number}")
    require(pull["head"]["sha"] == head, "PR head changed")
    verified_branch(repo, version, tip, pull=pull, allow_update=True)
    active = open_proposals()
    require(version in active and active[version]["head"]["sha"] == head
            and max(active, key=version_key) == version,
            "a newer proposal is open or this proposal is no longer open")
    require(fetch(repo, MAIN) == tip, "main changed, rerun the check")
    print(f"Verified {FORMULA} v{version} at {head} against main {tip}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--propose", action="store_true")
    mode.add_argument("--check-pr", action="store_true")
    args = parser.parse_args()
    if args.propose:
        propose(Path.cwd(), requested_tag(), os.environ["VALIDATED_PROOF"])
    else:
        require(os.environ["GITHUB_EVENT_NAME"] == "pull_request"
                and os.environ["GITHUB_REPOSITORY"] == REPO
                and os.environ["GITHUB_BASE_REF"] == "main", "expected a PR targeting main")
        check_pr(Path.cwd())


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(f"Homebrew proposal stopped: {error}") from None
