# Manual removal

Only the native interactive explorer on Apple silicon can permanently
remove ordinary marked entries, on writable local APFS. The CLI has no
destructive command or flag. Cargo Review and live inspection stay
read-only. See the [controls and screenshots](tui.md#manual-sweep) and
[historical qualification](research/manual-sweep-qualification.md).

## Confirmation boundary

1. `W` captures the ordinary marked set from the installed result outside
   Review. The worker uses only that snapshot. It checks the marks,
   groups blockers and sums stored logical and per-path allocated bytes
   for the effective roots. Neither `W` nor `s` creates a native backend
   or reads the filesystem. A blocked request has no confirmation option.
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
4. The executor checks the captured selection again before creating a
   native backend. Account and home checks cover the request before
   the first effect. Then Sweep verifies and deletes in one traversal.
   A stop leaves earlier deletions in place. The confirmation keeps this
   warning visible while scrolling. Each consumed step permits at most
   one descriptor-relative call.

## Read-only blocker collection

Each outermost mark owns its explicitly marked descendants. The worker
checks recorded identities, ancestry, raw components, scan coverage,
mount boundaries, supported kinds, protected paths and overlap. A protected
root gets one diagnostic. The worker still checks the subtree for overlap
and recorded provider panics. Progress never determines membership.

Under each affected selection, a repeated reason has a count and the first
affected path in raw path order. **Details** lists every such path, including
the example, below the summaries and any reduced review or operation list.
Scroll or press End to reach the last page. Incomplete readings retain
their specific reasons. A missing enclosing identity names the directory
when recorded, or identifies a gap above the materialized tree.

A completed pass can return either a request or grouped diagnostics. Only
the latter can offer **Review remaining**, and only with both blocked and
independent groups. Sweep refuses to split a request on interruption,
cancellation, invalid state, worker loss or ambiguous overlap.
This includes a provider panic recorded in the selected scope
even below another blocker. It also includes a marked entry whose parent
identity is unknown, because no second spelling of it could be detected.
An overlap means two marks reach one location through different paths.
A rescan sees the same namespace again, so unmark one and review again.
A blocked result carries no executable request.

Pressing `s` replaces ordinary marks with the remaining explicit marks
through the normal revision and accounting update. A fresh worker job
recomputes the request, totals and warnings for exactly those marks from
the same scan. Skipped groups stay visible above the reduced review.
Cancelling or leaving for Selection or Rescan restores the original
marks with a new revision only if the same scan, revision and reduced
membership still match. A newer edit wins.

Live account, volume and drift failures arrive after confirmation. The executor
stops at the first failure, uncertainty or cancellation. It cannot skip a
group, extend the selection or retry.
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

Require device, inode and birth time for every entry. Only regular files
can use [explicit epoch evidence](#epoch-creation-times). Reject missing
evidence, exclusions, repeat visits, conflicting tree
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

## Epoch creation times

A zero in `st_birthtime` cannot distinguish a missing field from an
archive normalized to 1970. The bulk reader requires the returned
`ATTR_CMN_CRTIME` bit and an actual `(0, 0)` timespec in a successful
regular-file record. The same record must include the stored name, device,
file ID, kind, permissions, modification and change times, data length and
link count. A returned zero mtime is valid. The `fstatat` reader, stat
fallback and direct file roots corroborate a zero birth time with a
parent-relative `getattrlistat` lookup with `FSOPT_NOFOLLOW`. Failed or
contradictory corroboration leaves the epoch unverified. See the
[Darwin attribute contract](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/man/man2/getattrlist.2).

The arena stores this evidence separately. Conflicting birth observations
for the inode, missing evidence on a peer, inconsistent metadata or
impossible link counts block the exception. At removal the stored spelling
lookup must supply fresh returned bits. Its metadata must agree with
no-follow stat and the reviewed file, allowing only the expected changes
after confirmed unlinks of other names. Missing evidence stops the request.
Sweep never sets times. `AllocId::weak()`, sharing, rescan reconciliation,
Cargo planning and live qualification retain their conservative zero rule.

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

A user can select an ordinary file in a project, an individual hard
link, a symlink or a complete build directory. A protected system
location or a tree containing unsupported entries blocks confirmation.
A reduced review can exclude a whole affected group. Selecting the home
or an enclosing directory stops the entire confirmed request before the
first effect, even if that directory sorts last.
A writable shared directory can contain files owned by someone
else. Local APFS can also host synced data, application state and private
documents. Neither a successful check nor an absent label implies that
deletion is advisable. There is no process exclusion or synchronization
with another machine. Review the [residual risks](#residual-risks) before confirming.

The blanket protection of `/private/var` also excludes per-user temporary
caches under `/private/var/folders`. The veto on special objects can block
an otherwise ordinary directory containing a socket.
Both are conservative usability costs. Selecting individual supported
siblings remains possible outside protected trees. The snapshot
cannot establish current identity, membership or permissions. For
example, a readable, non-writable module directory can stop execution
after earlier entries were removed.

## Operation and cost

The snapshot walk builds an iterative postorder list and records where
to enter each directory, outermost first, before the first operation in
its subtree. An empty directory is entered just before its own removal.
The live driver consumes this order once.

1. Resolve the account and home. Check the home against the precomputed
   set of selected directory identities and check whether any effective
   root encloses its canonical path. This requires no live selection walk.
2. On reaching a branch, open the parent read-only with
   `O_DIRECTORY | O_NOFOLLOW_ANY`. Verify strong identity, descriptor path
   and writable local APFS. At the first binding of an enclosing parent
   verify each recorded ancestor, including those above the scan root.
   Require the stored spelling via no-follow attributes. Record parent
   stamps only after verification, including for a standalone first file.
3. Before changing a selected directory's contents, open it relative to
   the verified parent without following links. Compare the descriptor,
   timestamps, mode, volume and mount status. Enumerate its immediate raw
   names once, matching each to a scanned child. Reject additions,
   omissions, duplicates, failed reads and changes across enumeration.
   Descendants are verified as their turns arrive.
4. For each operation, reopen and verify the parent and check its stamp.
   Check the entry's identity, kind, mode and times. For nondirectories
   compare logical length and link count. A confirmed unlink can change
   another link's ctime. Track decrements by allocation and still check
   identity, mode, size, mtime and remaining count. Access times are
   irrelevant. Require a fresh empty listing for directory removal.
   Recheck the parent path and stamp and stat the name again immediately
   before dispatch. No regular file contents are opened.
5. Dispatch one `rustix::fs::unlinkat` at the verified parent with one
   raw component. Use `REMOVEDIR` only for directories. Reconcile the name
   and parent after return and advance the parent stamp and any link
   decrement only on verified success. Stop on failure or uncertainty.
   No alternative spelling, rollback or automatic resume is available.

The worklist, stamps, link tracking and report are bounded by reviewed
entries. Membership uses binary search in the sorted arena and a temporary
set for one directory. No per-file sibling listing is needed. At most
three directory descriptors are held at once. Reopening a path costs work
proportional to its depth and retains the scanner's path length limit.

## Cancellation and observations

Snapshot progress samples visited entries. Live progress shows the
phase, current node, confirmed count so far and total operations. The final observation follows report construction.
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
claim follows from that status. A failed global or first entry check
leaves every operation unattempted. A failed or uncertain call can follow
successful removals. Completion means all calls succeeded and the names
were absent with consistent parent checks at those times.

The report distinguishes rejection before mutation, cancellation, a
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

Every dispatched outcome consumes the active request, clears the completed
batch, previews and Cargo Review, and starts one automatic scan of the same
scope while the session and scanner remain available. The old arena and
receipt support [provisional browsing](tui.md#manual-sweep) and report
replay. They confer no authority. A pre-dispatch rejection still leaves the
original marks available and starts no refresh.

The first rendered report enables navigation. A new `W` while browsing
provisional data explains the current state and keeps any new marks. It
cannot submit or queue work. The runtime separately checks eligibility
before preparation, accepting a prepared request and dispatch. Retry
requires a rendered control and starts only the same scan. On cancellation,
failure or scanner loss, sizes stay hidden. Browsing and replay continue.

Only a new, non-interrupted result of the active generation can end
provisional browsing. Reconciliation uses the latest selection and the
[ordinary identity checks](tui.md#selection-contract). A removed explicit root can
appear as missing, even if all roots have gone. An unrelated unreadable
location retains its warning and leaves other entries subject to the
ordinary checks. Only a new `W` can start review of the new snapshot,
including the current contents of any retained folder. The new prompt
starts on Cancel and requires fresh explicit confirmation.

On early exit the runtime requests cancellation. After terminal
restoration the session waits at most 5 seconds for an outstanding result
before printing its summary.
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
- Normalized epoch times can match across extractions. If the filesystem
  reuses an inode and every compared field also matches, these observations
  cannot distinguish a replacement. Sweep never checks file contents.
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
same sandbox. A nested FIFO blocks one group in the snapshot. The test
checks the removed sibling, skipped entries, sentinel, replay and refresh.
`verified_epoch_files_and_replaced_identity` exercises 48 normalized
files per reader plus hard links, a direct file root and a replacement
with matching creation and modification times.
`later_replacement_keeps_confirmed_prefix_and_unattempted_suffix`
checks the actual partial result after a later replacement.
`wide_tree_and_deterministic_order` checks 4,096 leaf bindings, eight
membership listings and eight emptiness checks. Run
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
runs all five functional cases. The third runs one mixed 10,000-file
trial for [UX.4](performance.md#ux4-snapshot-review-and-verified-deletion).
The last runs the larger disposable series.

```sh
cargo build --locked --release
cargo test --locked --lib tui::sweep::tests::pty::release::smoke -- --ignored --exact
cargo test --locked --lib tui::sweep::tests::pty::release:: -- --ignored --skip launch --skip measure --test-threads=1
cargo test --locked --lib tui::sweep::tests::pty::release::measure_mixed_10000 -- --ignored --exact --nocapture --test-threads=1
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
broader write grant. See [UX.4 measurements](performance.md#ux4-snapshot-review-and-verified-deletion)
for the timing method and limits and [R3](performance.md#integrated-manual-sweep)
for the earlier behavior.
