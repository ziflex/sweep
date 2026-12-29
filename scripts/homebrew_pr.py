#!/usr/bin/env python3
"""Propose a validated Sweep formula or check its pull request from trusted main."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile

from homebrew_evidence import Verifier, WORKFLOW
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
# A qualification is specific to the Release checks and recipe at the tag.
RELEASE_TOOLING = (".github/workflows/release.yml", ".github/workflows/qualify.yml",
                   ".github/workflows/package.yml", "scripts/release_candidate.py",
                   "scripts/release_draft.py", "scripts/release_transfer.py",
                   "scripts/release_gate.py", "scripts/draft_smoke.py",
                   "scripts/homebrew_smoke.py", "scripts/homebrew_formula.py",
                   "scripts/release_archive.py", "scripts/release_linux.py", "scripts/release_homebrew.py",
                   "scripts/test_release_archive.py", "scripts/test_release_linux.py")
TOOLING = (*RELEASE_TOOLING, WORKFLOW, ".github/workflows/ci.yml",
           "scripts/homebrew_pr.py", "scripts/homebrew_evidence.py")
LEGACY = ("Legacy Homebrew evidence cannot qualify a BREW.4 update. Leave the branch and PR intact "
          "for maintainer review. Use a new qualified version for a new proposal.")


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
    require(not git(repo, "diff", "--name-only", "--no-renames", source, tip, "--", *TOOLING),
            "Homebrew tooling changed. Inspect any existing proposal branch before "
            "starting a new Homebrew run from updated main")
    require(not git(repo, "diff", "--no-renames", "--name-only", source, tip, "--", *TAP,
                    ":(exclude)" + FORMULA), "other tap files changed")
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


def qualified_source(repo, release, source):
    try:
        bases = git(repo, "merge-base", "--all", release.revision, source).split()
    except subprocess.CalledProcessError:
        raise Failure("cannot establish ancestry of the tag on main") from None
    require(bases == [release.revision.encode()], "tag commit is not on the checked-out main")
    require(not git(repo, "diff", "--no-renames", "--name-only", release.revision, source,
                    "--", *RELEASE_TOOLING),
            "Release qualification tooling changed since the tag. " + LEGACY)


def unchanged(repo, tip, *releases):
    """No cached lookup can authorize a write. GitHub has no cross-ref transaction."""
    for release in dict.fromkeys(releases):
        require(published("v" + release.version, event=False) == release,
                "release changed since validation")
    return fetch(repo, MAIN) == tip


def create_branch(repo, parent, validation, verifier):
    # Compare GitHub's tree to a private local index before creating any ref.
    # POST git/refs is create-only, even if someone wins the race for the name.
    release = validation.release
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(tmp) / "index"))
        git(repo, "read-tree", parent, env=env)
        blob = git(repo, "hash-object", "-w", "--stdin", input=release.ruby).decode().strip()
        git(repo, "update-index", "--add", "--cacheinfo", f"100644,{blob},{FORMULA}", env=env)
        tree = git(repo, "write-tree", env=env).decode().strip()
    check_diff(repo, parent, tree, release)
    if not unchanged(repo, parent, release):
        return False
    result = write(verifier, "git/trees", {
        "base_tree": rev(repo, parent + "^{tree}"),
        "tree": [dict(path=FORMULA, mode="100644", type="blob", content=release.ruby.decode())],
    }, require_response=True)
    require(result["sha"] == tree, "unexpected GitHub tree")
    if not unchanged(repo, parent, release):
        return False
    commit = write(verifier, "git/commits", dict(message=validation.message, tree=tree, parents=[parent]),
                   require_response=True)
    require(commit["tree"]["sha"] == tree and [p["sha"] for p in commit["parents"]] == [parent],
            "unexpected GitHub commit")
    if not unchanged(repo, parent, release):
        return False
    ref = "refs/heads/" + PREFIX + release.version
    write(verifier, "git/refs", dict(ref=ref, sha=commit["sha"]))
    require(git(repo, "ls-remote", "--refs", "origin", ref),
            "could not confirm branch creation, check permissions")
    return True


def write(verifier, path, data, method="POST", *, require_response=False):
    # A failed status read must stop the write, never look like a lost response.
    verifier.recheck_writer()
    try:
        return api(path, method=method, data=data)
    except (subprocess.CalledProcessError, ValueError):
        # Trees and commits need a returned SHA. For refs, PRs and comments
        # the caller reads remote state even after an ambiguous response.
        if require_response:
            raise
        print(f"Unconfirmed {method} {path}, checking remote state")


def description(release, old, head, validation):
    version = release.version
    transition = f"Sweep {old[0]} → {version}" if old else f"First install of Sweep {version}"
    title = f"Homebrew · {transition}"
    rows = "\n".join(f"| {target.title} | `{name}` | `{digest}` | {validation.links[target]} |"
                     for target, (name, digest) in zip(TARGETS, release.digests.items(), strict=True))
    body = f"""Merge to make [Sweep v{version}]({WEB}/releases/tag/v{version}) available through the tap.
Hold or close this PR to leave the tap unchanged.

| Platform | Archive | SHA-256 | Native package test |
| --- | --- | --- | --- |
{rows}

- Tag commit `{release.revision}`
- Release ID `{release.release_id}` · SHA-256 of `SHA256SUMS` is `{release.pins[archive.SUMS][2]}`
- Checked-out main `{validation.source}`
- {validation.reference}
- {validation.verification}
- Proposal `{head}`

Each package job installed a loopback copy of its final archive through Homebrew.
It checked platform selection, installed bytes, license, notices, version, commit,
help, a fixture scan, `brew test`, uninstall and untap.

Ubuntu x86-64 separately downloaded all four public files and checked the release
and asset IDs, checksums, archive contents, architectures, provenance and formula.
Native Homebrew did not fetch the archives from GitHub.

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


def verified_branch(repo, version, tip, verifier, *, pull=None, allow_update=False):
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
    text = commit["commit"]["message"].rstrip("\n")
    heading = rf"sweep {re.escape(version)} \(Homebrew\)\n\n"
    if re.fullmatch(heading + r"Validated [0-9a-f]{40} in [0-9]+/[0-9]+", text):
        raise Failure(LEGACY)
    message = re.fullmatch(heading + r"BREW\.4 main ([0-9a-f]{40}) proof ([0-9a-f]{64})\n"
                           r"Release ([1-9][0-9]*)/([1-9][0-9]*) Homebrew ([1-9][0-9]*)/([1-9][0-9]*)\n"
                           r"Jobs [0-9a-f]{64}", text)
    require(message, "unexpected proposal commit. Keep the signed branch intact for maintainer review")
    source, proof, run, attempt, public, number = message.groups()
    release = published("v" + version, event=False)
    require(release.proof(source) == proof, "signed proposal release changed since validation")
    old = baseline(repo, source, parent)
    require(baseline(repo, parent, tip) == old and needs_update(old, release),
            "proposal is stale against main")
    check_diff(repo, parent, original, release)
    if allow_update:
        require(read_formula(repo, head) == (version, release.ruby), "wrong proposed formula bytes")
    qualified_source(repo, release, source)
    validation = verifier.verify(release, source, (int(public), int(number)), pinned=(int(run), int(attempt)))
    require(validation.message == text, "signed proposal evidence changed")
    text = description(release, old, original, validation)
    if pull:
        require(all(pull[key] == value for key, value in text.items()), "proposal text was edited")
    return text, validation, head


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


def report(message):
    print(message)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as output:
        print(message, file=output)


def summary(version, result, pull=None):
    link = f" · [Review PR #{pull['number']}]({pull['html_url']})" if pull else ""
    report(f"### Homebrew v{version} · {result}{link}")


def recheck(pull, *, allow_closed=False, phase="supersession"):
    latest = api(f"pulls/{pull['number']}")
    check_owner(latest, pull["head"]["ref"], pull["head"]["sha"], allow_closed=allow_closed)
    require(latest["number"] == pull["number"] and latest["title"] == pull["title"]
            and latest["body"] == pull["body"], f"PR #{pull['number']} changed during {phase}")
    return latest["state"] == "open"


def link_successor(older, successor, still_open, verifier):
    # A PATCH of the PR body can overwrite a maintainer edit made after
    # our last read. Leave the description alone, even when closing.
    path = f"issues/{older['number']}/comments"
    message = f"Superseded by {successor['html_url']}."

    def linked():
        return any((comment["user"] or {}).get("login") == BOT and comment["body"] == message
                   for comment in api(path + "?per_page=100", paginate=True))

    if not linked() and still_open(older):
        write(verifier, path, dict(body=message))
        require(linked(), "could not confirm successor link")


def supersede(repo, tip, active, triggering, verifier):
    winner = max(active, key=version_key)
    successor = active[winner]
    _, signed, _ = verified_branch(repo, winner, tip, verifier, pull=successor)
    recheck(successor)
    require(unchanged(repo, tip, triggering.release, signed.release), "main changed during verification")
    if signed != triggering:
        report(signed.summary(f"Signed proposal for v{winner}"))
    summary(winner, "Ready for maintainer review", successor)

    def still_open(older):
        recheck(successor)
        opened = recheck(older, allow_closed=True)
        require(unchanged(repo, tip, triggering.release, signed.release, previous.release),
                "main changed during supersession")
        return opened

    conflicts = []
    for version, older in active.items():
        if version == winner:
            continue
        try:
            _, previous, _ = verified_branch(repo, version, tip, verifier, pull=older)
        except Failure as error:
            conflicts.append(f"PR #{older['number']}: {error}")
            continue

        if not still_open(older):
            continue
        link_successor(older, successor, still_open, verifier)
        if not still_open(older):
            continue
        write(verifier, f"pulls/{older['number']}", dict(state="closed"), "PATCH")
        require(not recheck(older, allow_closed=True), "could not confirm supersession")
        recheck(successor)
    if conflicts:
        raise Failure("Maintainer review required for " + ", ".join(conflicts))


def propose(repo, tag, proof, attested):
    version = version_of(tag)
    branch = PREFIX + version
    source = rev(repo, "HEAD")
    public = int(os.environ["GITHUB_RUN_ID"]), int(os.environ["GITHUB_RUN_ATTEMPT"])
    trigger = os.environ["GITHUB_EVENT_NAME"], os.environ["GITHUB_SHA"]
    verifier = Verifier(live_attempt=public, trigger=trigger)
    release = published(tag)
    require(release.proof(source) == proof, "release or formula changed since validation")
    qualified_source(repo, release, source)
    verifier.verified_downloads(release, attested)
    validation = verifier.verify(release, source, public)
    report(validation.summary(f"Triggering validation for {tag}"))
    # Retry a moving base only. After every write, query the remote before
    # deciding whether to continue, even if GitHub lost the response.
    for _ in range(3):
        tip = fetch(repo, MAIN)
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
                if not create_branch(repo, tip, validation, verifier):
                    continue
            text, signed, head = verified_branch(repo, version, tip, verifier)
            require(signed.release == release, "branch release changed since validation")
            # Verification can take time. Check for competing proposals
            # and holds again before the final branch and release reads.
            if any(version_key(v) >= version_key(version) for v in open_proposals()):
                continue
            if closed_proposal(branch):
                continue
            require(fetch(repo, "refs/heads/" + branch) == head, "proposal branch changed before PR creation")
            if not unchanged(repo, tip, release):
                continue
            write(verifier, "pulls", dict(head=branch, base="main", draft=False, **text))
            active = open_proposals()
            require(version in active, "could not confirm PR creation, check Actions PR permissions "
                    "after HTTP 403 and retry on main. Keep the signed proposal branch intact")
        if fetch(repo, MAIN) == tip:
            return supersede(repo, tip, active, validation, verifier)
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
    require(pull["number"] == pr_number and pull["head"]["sha"] == head, "PR head changed")
    _, signed, _ = verified_branch(repo, version, tip, Verifier(), pull=pull, allow_update=True)
    active = open_proposals()
    require(version in active and active[version]["number"] == pr_number
            and active[version]["head"]["sha"] == head
            and max(active, key=version_key) == version,
            "a newer proposal is open or this proposal is no longer open")
    require(unchanged(repo, tip, signed.release), "main changed, rerun the check")
    recheck(pull, phase="formula review")
    print(f"Verified {FORMULA} v{version} at {head} against main {tip}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--propose", action="store_true")
    mode.add_argument("--check-pr", action="store_true")
    args = parser.parse_args()
    if args.propose:
        propose(Path.cwd(), requested_tag(), os.environ["VALIDATED_PROOF"], os.environ.get("ATTESTED", ""))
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
