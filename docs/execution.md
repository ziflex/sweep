# Manual removal · Tasks 7b.R1 and 7b.R2

**Draft, pending maintainer approval.** The integrated version is read-only.
[7b.R1](https://github.com/ziflex/sweep/pull/15) provides the private native
engine. This stacked draft enables permanent deletion in the interactive
explorer on Apple silicon with writable local APFS. It adds no destructive
command, flag, public executor, Trash, backup or undo. See
[controls and screenshots](tui.md#manual-sweep).

## Confirmation boundary

1. `W` captures the ordinary marked set from the installed result outside
   Review. The worker prepares one request and performs read-only preflight
   with the same hard protections as execution. A veto gives a diagnostic
   and no confirmation option. The displayed totals use stored logical
   and per-path allocated bytes of the effective roots.
2. The confirmation opens on **Cancel**. A deliberate focus change and
   a subsequent Enter on **Delete permanently** are required. Input
   received before the corresponding frame was drawn cannot activate
   either step. A focus key received before that frame resets focus to
   **Cancel** instead of being dropped. Resize disarms the choice.
   Bracketed paste, repeat
   events and undersized frames cannot authorize. These are safeguards
   for normal terminal use. A party controlling terminal input can
   act as the user.
3. The private session controller takes the pending request once. It
   checks its scan identity, revision and exact set against the current
   result and selection. Confirmation has no reusable representation.
   The UI blocks changes until completion. Neither preparing nor
   cancelling the preview issues an operation.
4. The worker obtains fresh account and filesystem evidence. The executor
   checks the captured selection again and repeats full validation before
   issuing any removal step. One consumed step permits one descriptor-relative
   call. Nothing discovered during validation expands the reviewed scope.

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
`AuthorizedRequest`. Production issuance consumes the exact request and
the explorer's private decision. A separate test-only constructor supports
engine fixtures. Neither the UI decision nor the grant is serializable.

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

**R2 protection review.** Retain all R1 checks. A user can select an
ordinary file in a project, an individual hard link, a symlink or an entire
complete build directory. Selecting an enclosing home, a protected system
location or a tree containing unsupported entries blocks the whole
selection. A writable shared directory can contain files owned by someone
else. Local APFS can also host synced data, application state and private
documents. Neither a successful check nor an absent label implies that
deletion is advisable. There is no process exclusion or synchronization
with another machine. Maintainers still need to accept these boundaries
and the residual risks before integration.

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

The report distinguishes rejection during validation, cancellation, a
failed call, an uncertain effect, a confirmed prefix with a stop, and
full completion. A failed call can have an uncertain effect as well.
A successful call followed by an inconclusive observation may have
deleted the entry even when the confirmed count is zero. A panic inside
a step preserves the prefix and marks that step uncertain. Loss of the
entire report is itself uncertain. No automatic retry follows.

Every dispatched outcome clears ordinary and Review state and triggers
a fresh scan of the same request if the session remains active. The old
scan is retained only with the last report. Failed or cancelled refresh
leaves the report available and measurements unavailable. On early exit
the session restores the terminal, requests cancellation and waits at
most 5 seconds for an outstanding result before printing its summary.
Cancellation stops further steps but cannot recall a native call already
in progress. Without a report in time, the summary states that the
outcome is unknown and that deletion may have occurred, and the process
exits without joining the worker. A further signal during that wait
forces the exit at once, after bounded terminal restoration, with the
same summary (or the real one if it has arrived).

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

`execute::fixtures::interactive_native_sweep` runs the real explorer
runtime, both Darwin metadata backends and the interactive issuer inside
this same isolation. It verifies a default cancellation, a change after
preview, overlapping marks, an ordinary file, hidden content, a symlink,
a hard link and refresh. It checks the remaining names, identities,
contents and link count on disk independently of scanner output. Run
`cargo test --locked --lib tui::sweep::` for deterministic controls
including a pseudoterminal child with a gated simulated call.

See [performance](performance.md#interactive-sweep) for release trials.
