# Manual removal · Task 7b.R1

**All shipped interactions are read-only.** The internal engine permanently
removes explicitly reviewed namespace entries on writable local APFS on
Apple silicon. Only tests can issue an authorized request. Production
confirmation, dispatch from the explorer and refresh belong to 7b.R2 and
require maintainer review of the protections and residual risks below.

## What a request means

An ordinary selection is a set of node IDs in one immutable scan. Its
owner captures the scan identity and membership revision with the IDs.
Preparation rejects empty, foreign, out-of-range and interrupted inputs.
It shares the scan, retains every explicit selection and computes a stable
byte-ordered list of effective roots. Selecting a directory includes its
reviewed descendants, even hidden ones. Children precede their parent.
The scanner already coalesces covered and duplicate roots. Compare the
parent identity and exact name for a nondirectory. Each selected hard
link has its own operation, regardless of where accounting attributes
unique bytes. An overlapping descendant never adds another operation.

Use only scanned entries with strong device, inode and birth time.
Reject missing evidence, exclusions, repeat visits, conflicting tree
attachments, filesystem boundaries and incomplete listings in the operation.
A requested symlink's no-follow warning is expected. A complete selection
can stand independently of an unrelated unreadable tree. No new entry
can enter the operation from a live listing.

The private authority module owns the only constructor of a non-cloneable
`AuthorizedRequest`. Its issuer is compiled for tests only. The synchronous
driver consumes the request, verifies the current scan, revision and
membership, validates the entire operation and only then issues one
consumable step at a time. No path argument, serializable authorization,
command, key binding or public API exists. The future confirmation owner
must pass the currently installed selection and discard stale grants.
It must retain the worker's report until any in-flight call returns.

[Classification](classification.md) and [policy](policy.md) describe
consequences. A personal-data or application label does not veto manual
choice. The Cargo planner and [live qualifier](qualification.md) retain
their independent rules, including writer checks. Their handles, reports
and affirmative evidence can never initiate removal. The executor neither
enumerates processes nor runs tools.

## Hard protections for review

| Subject | Behavior |
|---|---|
| Account | Reject root, differing real and effective user or group IDs, and unverifiable home identity. Obtain the account home from the user database independently of environment overrides. Protect the home by identity and path, including a selection enclosing it. |
| Volume | Require a writable local APFS parent. Reject filesystem roots, mount points, device transitions, differing filesystem IDs, missing directory mount status and observed boundary changes. A separately selected entry inside a volume can use that volume as its own starting point. |
| Core system trees | Reject `/System`, `/bin`, `/sbin`, `/dev`, `/private/etc`, `/private/var` and their descendants. Reject `/usr` and descendants except the `/usr/local` branch. |
| Containers and system aliases | Reject `/`, `/Users`, `/Volumes`, `/Library`, `/Applications`, `/opt`, `/private`, `/private/tmp`, `/usr/local`, `/etc`, `/var` and `/tmp` themselves. Resolve scanned parents only by their verified spelling. No textual case folding or alias retry. |
| Objects | Only regular files, symbolic links themselves and directories are supported. A FIFO, socket, device or unknown entry stops the whole request. |

The same checks cover recursive descendants. Ordinary items in Downloads,
Documents, Desktop and working directories remain eligible. Normal OS
permissions decide access. There is no additional per-file ownership
requirement, privilege elevation, permission repair or delegation.

## Operation and cost

1. Validate the reviewed parent chain, including the scanner's private
   per-tree resolution evidence. Reopen the parent read-only with
   `O_DIRECTORY | O_NOFOLLOW_ANY`. Check its strong identity, descriptor
   path and mounted filesystem. On first binding of an enclosing parent
   check each recorded ancestor. Require the stored final spelling via
   descriptor-relative no-follow attributes and examine the entry with
   no-follow metadata. No regular file contents are opened.
2. During preflight open each selected directory relative to the verified
   parent without following links. Compare its descriptor, mount evidence
   and complete raw child set with the scan. Reject additions, omissions,
   duplicate names, failed reads and changes across enumeration. Check
   kind, mode and timestamps. For nondirectories also compare logical
   length and link count. Access times do not participate.
3. Before each effect, repeat binding and live checks. Track parent
   timestamps after successful changes and expected link-count decrements
   by allocation. A prior unlink can change the surviving link's ctime.
   Continue to check identity, mode, size, mtime and remaining count.
   Require a fresh empty enumeration before a directory operation.
4. Dispatch one `rustix::fs::unlinkat` at the verified parent with one
   raw component. Use `REMOVEDIR` only for directories. Recheck the name
   and parent after return. Stop on any failure or unresolved effect.
   There is no retry, alternative spelling, rollback or automatic resume.

The worklist and report are bounded by reviewed entries. Iterative
postorder uses the existing sorted arena. Each directory is listed at
preflight and checked for emptiness at removal. Child lookup is a binary
search. The driver keeps per-parent stamps and per-shared-allocation
decrements. No call enumerates every sibling to remove a single file.
The adapter holds at most three directory descriptors at once. Reopening
and checking a path costs work proportional to path depth and retains
the scanner's path length limitation.

## Cancellation and observations

Progress gives phase, current node, checked count, removed count and
total operations. The final observation follows report construction.
Cancellation is cooperative between checks, listing reads and dispatches.
A running syscall can finish. The driver records its return and reconciles
that attempt before it stops issuing work.

The report retains the request and original order, one native result or
errno per attempted operation, the subsequent observation (absent, still
matching, changed or unknown), uncertainty and the first stop with its
node when available. The untouched suffix is unattempted. No presence
claim follows from that status. A preflight stop leaves every operation
unattempted. A failed or uncertain call can follow successful removals.
Completion means all calls succeeded and the observed names were absent
with consistent parent checks at those times.

A new scan supplies new [measurements](accounting.md). Surviving links,
open references, snapshots and shared extents can keep storage allocated.
No byte savings are inferred from removal. A crash can lose this in-memory
report.

## Residual risks requiring approval

The [7a.D–7a.D.1 evidence](research/execution-safety/README.md) and
[7b.0–7b.0a proposal](https://github.com/ziflex/sweep/pull/14) are historical.
The manual engine supersedes their admission proposals. Existing native
counterexamples remain relevant.

- A closed replacement can arrive after the final metadata check and
  disappear instead of the reviewed entry. A held parent can move, taking
  an otherwise valid relative operation outside its original location.
  Postchecks may discover a discrepancy after the effect. See [E3](research/execution-safety/experiments.md#e3--binding-relocation-and-interruption).
- A late ordinary child can stop directory removal. Darwin has also
  implicitly removed a newly arrived `._` child during a directory call
  despite an earlier empty observation. This effect may be unobservable
  afterward. See [E2](research/execution-safety/experiments.md#e2--a-directory-can-remove-an-unreviewed-child).
- Concurrent writers, alias changes, transient mounts and changes hidden
  by matching or refreshed metadata can evade detection. A successful
  result cannot establish continuous identity, byte equality, writer
  exclusion or absence of collateral effects. No recovery is promised.

## Reproduction

Run `cargo test --locked --lib execute::` on Apple silicon. The native
tests launch their own deny-by-default macOS sandbox. The supervisor
creates a fresh temporary parent, a writable child and an outside sentinel.
The child must observe denial of a write probe outside its grant and
create its own fresh fixture inside it. It uses a synthetic account home.
The supervisor checks sentinel identity and contents independently.
Failure to launch or establish containment fails the test. Never rerun the
operation without confinement. The portable driver tests use a synthetic
arena and injected outcomes under [Miri](miri.md).

See [performance](performance.md#manual-removal) for the release trials.
