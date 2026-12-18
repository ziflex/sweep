# Manual removal

Only the native interactive explorer on Apple silicon can permanently
remove ordinary marked entries, on writable local APFS. The CLI has no
destructive command or flag. Cargo Review and live inspection stay
read-only. See the [controls and screenshots](tui.md#manual-sweep) and
[historical qualification](research/manual-sweep-qualification.md).

## Confirmation boundary

1. `W` captures the ordinary marked set from the installed result outside
   Review. The worker prepares one request and performs read-only preflight
   with the same hard protections as execution. A veto gives a diagnostic
   and no confirmation option. The displayed totals use stored logical
   and per-path allocated bytes of the effective roots.
2. The confirmation opens on **Cancel**. A deliberate focus change and
   a subsequent Enter on **Delete** are required. The input
   thread timestamps events when it reads them. Right, Tab or BackTab can
   arm deletion only after the prompt frame. Enter must follow the frame
   showing the new focus. An early Left or toggle can still disarm Delete.
   Resize resets the choice. Bracketed paste, explicit repeat events and
   undersized frames cannot authorize. The timestamp does not establish
   when a person typed bytes still buffered in a terminal. A party
   controlling terminal input can act as the user.
3. The private session controller takes the pending request once. It
   checks its scan identity, revision and exact set against the current
   result and selection. Confirmation has no reusable representation.
   The UI blocks changes until completion. Neither preparing nor
   cancelling the preview issues an operation.
4. The worker obtains fresh account and filesystem evidence. The executor
   checks the captured selection again and repeats full validation before
   issuing any removal step. One consumed step permits one descriptor-relative
   call. Nothing discovered during validation expands the reviewed scope.

## Read-only blocker collection

The serial worker walks the selected scopes in scan order, using the same
snapshot checks and native inspection as ordinary preflight. Each outermost
mark owns its explicitly marked descendants. A blocker record identifies
that group, the failed check, the known entry or directory and any incomplete
coverage. Progress is sampled separately and never determines membership.
Snapshot evidence remains available below a failed binding. Live checks
stop at that binding and continue on independently verifiable branches.
A directory mismatch alone does not identify a changed child.
When a directory check fails above a mark, the diagnostic names the
directory if the scan has a node for it. Otherwise it identifies the
enclosing check outside the scan. A failed descriptor path read carries
its I/O error, distinct from a verified spelling mismatch.
A protected selected folder is reported once. Its contents get no live
check and no separate entries. The walk still records them for the
overlap and provider-panic checks.

A completed pass can return either a request or grouped diagnostics. Only
the latter can offer **Review remaining**, and only with both blocked and
independent groups. Account or backend initialization failure, interruption,
cancellation, invalid state, worker loss or ambiguous overlap prevents
any split. This includes a provider panic recorded in the selected scope
even below another blocker. It also includes a marked entry whose parent
identity is unknown, because no second spelling of it could be detected.
An overlap means two marks reach one location through different paths.
A rescan sees the same namespace again, so unmark one and review again.
A blocked result carries no executable request.

Pressing `s` replaces ordinary marks with the remaining explicit marks
through the normal revision and accounting update. A fresh worker job
constructs a new backend and checks that exact selection together. Each
additional exclusion requires another explicit `s`. Skipped groups stay
visible above the reduced review. Cancelling or leaving for Selection or
Rescan restores the original marks with a new revision only if the same
scan, revision and reduced membership still match. A newer edit wins.

After confirmation the executor stops at the first failure, including
during full revalidation. There is no skip or retry during execution.
Skipped groups and their reasons are displayed separately from operation
results, including in `V`. They never count as failed or unattempted.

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

## Hard protections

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

**R3 protection review.** Retain all R1 checks. A user can select an
ordinary file in a project, an individual hard link, a symlink or an entire
complete build directory. Selecting an enclosing home, a protected system
location or a tree containing unsupported entries blocks confirmation of
that selection. A fresh review can omit the entire affected group.
A writable shared directory can contain files owned by someone
else. Local APFS can also host synced data, application state and private
documents. Neither a successful check nor an absent label implies that
deletion is advisable. There is no process exclusion or synchronization
with another machine. Review the [residual risks](#residual-risks) before confirming.

The blanket protection of `/private/var` also excludes per-user temporary
caches under `/private/var/folders`. The veto on special objects can block
an otherwise ordinary directory containing a socket.
Both are conservative usability costs. Selecting individual supported
siblings remains possible outside protected trees. A successful preview
checks identity and structure but cannot promise that the OS will allow
every operation. For example, a readable, non-writable module directory
can stop execution after earlier entries were removed.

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

During preparation or execution, `x`, Esc, `n`, `q` or the first Ctrl+C
requests a stop. A Ctrl+C press while cancellation is pending ends the
session with status 130. Other stop keys cannot escalate. This uses the
ordinary session exit path. Keyboard input leaves the operating-system
signal handler's escalation state untouched. An outstanding preparation
blocks another preview until it replies and has no execution receipt.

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

The report scrolls one wrapped display row at a time. The position counts
logical items (summary, optional detail, heading and operations), so it
can stay the same for several rows of one path. Home and End show the first
and last page. Navigation formats only the required entries.

Every dispatched outcome clears ordinary and Review state and triggers
a fresh scan of the same request if the session remains active. The old
scan is retained for the last report. A deleted explicit root appears as
missing in a fresh, incomplete result, even when all requested roots have
gone. Surviving independent roots remain usable. Failed or cancelled refresh
leaves the report available and measurements unavailable. On early exit
the runtime requests cancellation. After terminal restoration the session waits
at most 5 seconds for an outstanding result before printing its summary.
Cancellation stops further steps but cannot recall a native call already
in progress. Without a report in time, the summary states that the
outcome is unknown and that deletion may have occurred, and the process
exits without joining the worker. Any termination signal during that wait
forces the exit at once, after bounded terminal restoration, with the
same summary (or the real one if it has arrived).

A new scan supplies new [measurements](accounting.md). Surviving links,
open references, snapshots and shared extents can keep storage allocated.
No byte savings are inferred from removal. A crash can lose this in-memory
report.

## Residual risks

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
contents and link count on disk independently of scanner output.
`execute::fixtures::interactive_review_remaining` uses both readers in the
same sandbox, changes a nested file after scanning and checks that only the
reviewed sibling is removed. It verifies the skipped entries, sentinel,
report replay and refreshed scan. Run
`cargo test --locked --lib tui::sweep::` for deterministic controls
including pseudoterminal children with a gated simulated call. The keyboard
cases send two raw Ctrl+C bytes through the master, with the cancellation
frame between them. The same process listener as the binary handles
real SIGTERM after the simulated call starts and SIGHUP while the
session waits for the report, including a first signal after keyboard
exit. The parent checks restoration, exit 130 and a single summary.
A separate PTY case holds the owner in raw mode after TERM so only
HUP can trigger emergency restoration and exit.

### Production release on a pseudoterminal

Run from the checkout on macOS arm64 under an ordinary account with a
writable local APFS temporary directory. Use the default Cargo target
directory. The first test is the short CI check. The next test command
runs all five functional cases. The last runs the larger disposable trials.

```sh
cargo build --locked --release
cargo test --locked --lib tui::sweep::tests::pty::release::smoke -- --ignored --exact
cargo test --locked --lib tui::sweep::tests::pty::release:: -- --ignored --skip launch --skip measure --test-threads=1
cargo test --locked --lib tui::sweep::tests::pty::release::measure -- --ignored --exact --nocapture
```

Before each session the supervisor refuses a release executable that is
older than any input in Cargo's dependency file for it, or that does not
embed the commit of the test binary. It checks this without running the
executable outside the sandbox. Rebuild rather than reuse a leftover build.

The supervisor builds fresh fixtures and a sibling sentinel in a private
temporary lab. It accepts no target paths. The sandbox starts a launcher
on a PTY. That process must observe denial of an outside create and an
outside write-open, then demonstrate an inside write. It then replaces
itself with the production release binary under the same sandbox. Regular
filesystem writes are confined to the writable child. Terminal data and
control use the named PTY. The profile permits user database lookup and
read access to the account directory itself for the production home check.
Environment-based discovery uses a synthetic home. The real account home
is never a scan root. No probes or fixture grants enter the executable.

The supervisor reads the current terminal screen, checks the filesystem
independently and verifies the sentinel and terminal restoration. A failed
sandbox, probe or account check fails qualification. Do not retry with a
broader write grant. See [R3 measurements](performance.md#integrated-manual-sweep)
for the timing method and limits.
