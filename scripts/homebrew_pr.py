#!/usr/bin/env python3
"""Propose a validated Sweep formula or check its pull request from trusted main."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile

import release_archive as archive
from release_archive import MACOS, Failure, require
from release_homebrew import (FORMULA, MAIN, REPO, VERSION, api, formula, git, published,
                              requested_tag, version_of)

PREFIX = "automation/homebrew/v"
BOT = "github-actions[bot]"
WEB = f"https://github.com/{REPO}"
TOOLING = (".github/workflows/homebrew.yml", ".github/workflows/ci.yml",
           ".github/workflows/release.yml", ".github/workflows/package.yml",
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
    entry = git(repo, "ls-tree", commit, "Formula")
    require(not entry or entry.startswith(b"040000 tree "), "unexpected Formula path")
    entry = git(repo, "ls-tree", commit, FORMULA)
    if not entry:
        return None
    require(entry.startswith(b"100644 blob "), "unexpected formula mode")
    ruby = git(repo, "show", f"{commit}:{FORMULA}")
    version = re.search(rb'^  version "([0-9.]+)"$', ruby, re.M)
    digest = re.search(rb'^  sha256 "([0-9a-f]{64})"$', ruby, re.M)
    require(version and digest, "unrecognized formula")
    version = version[1].decode()
    require(ruby == formula(version, digest[1].decode()), "modified formula")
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
    # The native job records the exact proof in the successful test step.
    # A PR body or commit message alone cannot establish that it ran.
    path = f"actions/runs/{run}/attempts/{attempt}"
    workflow = api(path)
    require(workflow["path"].partition("@")[0] == ".github/workflows/homebrew.yml"
            and workflow["head_repository"]["full_name"] == REPO
            and ((workflow["event"] == "release" and workflow["head_sha"] == release.revision)
                 or (workflow["event"] == "workflow_dispatch" and workflow["head_branch"] == "main")),
            "unexpected validation run")
    step_name = "Test formula " + release.proof(source)
    require(any(step["name"] == step_name and step["conclusion"] == "success"
                for job in api(path + "/jobs")["jobs"]
                if job["name"] == "validate" and job["conclusion"] == "success"
                for step in job["steps"]), "missing successful native validation for these bytes")


def description(release, old, source, head, run, attempt):
    version = release.version
    transition = f"Sweep {old[0]} → {version}" if old else f"First install of Sweep {version}"
    title = f"Homebrew · {transition}"
    body = f"""Merge to make [Sweep v{version}]({WEB}/releases/tag/v{version}) available through the tap.
Hold or close this PR to leave the tap unchanged.

- Tag commit `{release.revision}`
- ZIP `{archive.archive_name(version, MACOS)}`
- SHA-256 `{release.digest}`
- Validated main `{source}`
- Proposal `{head}`

[Apple silicon validation]({WEB}/actions/runs/{run}/attempts/{attempt}) checked the
ZIP against its row in SHA256SUMS, all rows against GitHub's digests, the archive
and provenance, installed bytes, license and notices, version, help, a fixture
scan, `brew test`, uninstall and untap. The Linux archives were not installed.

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
    commit = api(f"commits/{original}")
    require((commit["committer"] or {}).get("login") == BOT and len(commit["parents"]) == 1,
            "expected a single automation commit")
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
    native_check(release, source, run, attempt)
    text = description(release, old, source, original, run, attempt)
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
        if git(repo, "diff", "--name-only", bases[0], head, "--", FORMULA):
            require(api(f"pulls/{pr_number}")["user"]["login"] != BOT,
                    "automated formula proposal contains other changes")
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
