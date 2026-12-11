# Task 6 verification record

Baseline: main `4e4f616b04e6270b1c657cc3746ad76e7874a144`, the same source tree
as the accepted Task 5a head `41861964b604bbaf2b82a83dac4046de93cc1118`.
Implementation branch: `codex/interactive-cleanup-review`. The PR carries the
final revision and hosted status; it remains unmerged.

## Architecture and workflows

The CLI retains a borrowed plan. Interactive review uses `Plan::build_shared`
and the existing immutable scan Arc; candidates and selections belong to one
plan stamp. No arena clone, self-reference, unsafe lifetime, new thread or
product dependency was added. The existing query worker prepares plans, filters
rows and computes `Selection::totals`. Current request IDs, scan identity, plan
identity and selection revision gate result installation. Pending calculations
never display a prior selection's estimate as current.

View 7 / contextual `p`, category `v`, diagnostics `D`, selected-unit summary
`V`, details Enter / `i/I`, observation switching `[ ]`, location `o`, atomic
add-matching `A`, clear `U`, preparation cancel `x` and Esc return are described
in [the explorer guide](../tui.md#interactive-cleanup-review-task-6). Ordinary
storage selection remains separate. New scans invalidate review; failed and
cancelled rescans retain the original result. Cancellation intent remains in
force for the cancelled generation, including duplicate late completions.

The only policy/planning reporting correction adds a consolidated unsupported
capability reason without assigning it to native individual observations.
The schema shape, profiles, eligibility and accounting semantics are unchanged.

## Regression coverage

| Task scenarios | Coverage |
|---|---|
| T6-01–06 | Harness entry/exit, lazy preparation and reuse, deterministic blocked preparation, cancellation, failure/retry, no duplicate job |
| T6-07–12 | Potential toggle, rejected blocked handles, descendant/detail entry, atomic visible bulk selection, hidden selected units, separate ordinary selection |
| T6-13–15 | Direct comparison with planner totals; independent/shared allocations; pure unknown-versus-zero fixtures |
| T6-16–17 | Gated 200-change sequence, exactly initial/cancelled/latest accounting executions, stale IDs and revisions rejected |
| T6-18–20 | Successful invalidation, failed/cancelled rescan retention, finalization/completion race, duplicate completion, old candidate rejection |
| T6-21–22 | Existing planner protected/competing negative controls; interactive consolidated details, distinct observation measurements and selection rejection |
| T6-23–26 | Filter-independent diagnostics, shared CLI ordering/count contract, explicit requirements, empty and diagnostic-only observations |
| T6-27–28 | TestBackend 120×30 and 40×10 snapshots, resize, scrolling, hostile and non-UTF-8 names, paste/input capture |
| T6-29–30 | Native PTY review/restore and unchanged fixture contents; existing error/signal restoration suite; bounded worker shutdown and arena release; read-only lint/source guards |

Additional planner tests prove shared arena ownership, non-retaining candidate
handles/identity tokens, atomic extension on foreign handles, and the exact
candidate-only diagnostic contribution. Scanner regression proves cancellation
of a follow-up scan cannot alter its original immutable result.

## Local verification

On macOS arm64 with pinned Rust 1.100.1:

- Formatting, Clippy with warnings denied, 588 unit/integration tests and every
  benchmark smoke case passed. CLI/report goldens remain compatible. Explorer
  snapshots deliberately gain the seventh view and review examples.
- Ignored native Darwin qualification passed; all 22 PTY cases, including the
  ignored bare-launch qualification, passed. Release build passed.
- Cargo Deny passed advisories, bans, licenses and sources, with the existing
  duplicate `syn` warning.
- AddressSanitizer passed the library, Darwin, scanner, CLI and TUI suites.
- Focused Miri passed 20 planner/review tests. The broader portable Miri gate
  was also launched; its final status and hosted receipts are recorded in the PR.

The initial sandboxed baseline run could not create a temporary Unix socket;
its unsandboxed rerun passed. An early PTY fixture assumed temporary Cargo
output would be potential; the existing macOS-temp evidence correctly blocked
it, so the final test inspects the blocked category instead. No policy was
weakened. A wrapped-text assertion was corrected to compare normalized text.

[Performance measurements](../performance.md#interactive-cleanup-review-task-6)
separate planner CPU, worker/publication latency, input/frame costs, retained
capacity and ordinary-explorer comparisons. Capacity numbers exclude allocator
and transient-worker overhead; they are not peak RSS measurements.

## Limits and next stages

This is snapshot review with the existing Cargo whole-artifact profile. It does
not establish tool releases, live identity, writer/process state, current
boundaries or physical release, and cannot restore an executable persisted plan.
Clones, snapshots, unobserved links and filesystem metadata limit estimates.
Live qualification must bind new evidence to the exact reviewed unit. Native
execution requires a separate explicitly reviewed implementation and authorization.
No cleanup operation or external cleanup delegation exists here.

## Task 6a interactive correctness

The three focused regressions failed on the reviewed PR head
`d4f5d1adf87c3be3006b444b931982ad8ac5aed7` and passed with Task 6a.

| Finding | Reviewed behavior | Task 6a behavior |
|---|---|---|
| F1 | A failed same-filter refresh hid the rows, and `-` still removed the hidden highlighted unit. | Rendering and candidate actions share one row state. Failure leaves selection and accounting intact. `p` restores the rows using the same plan. |
| F2 | A narrow resize installed ordinary details mode while Review remained active. The ordinary modal intercepted `D`. | Only the active workspace handles its details. Esc adapts ordinary details to the terminal when returning. |
| F3 | The 40×10 diagnostic viewport showed four rows. Enter opened the invisible fifth row. | Navigation and rendering share the same rectangle. The fifth row scrolls into view before Enter opens it. |

| Task scenarios | Coverage |
|---|---|
| T6A-01–09, 28 | Harness refresh, injected failure and retry, hidden-count states, responsive cached rows, Selected membership, mismatched specification and obsolete failure rejection. |
| T6A-10–15 | Focused and passive ordinary details, direct and contextual entry, Review details, Page Summary and Diagnostics, text and clear modals, help, repeated resize, Tab and numeric navigation. |
| T6A-16–21 | Exact fit and one-row overflow, empty diagnostics, highlighted styling, paging, Enter and final row, details and summary viewport endpoints. |
| T6A-22–27 | Running and cancelling Review status, confirmation with Review alone or both selections, decline, failure, cancellation and late completion, replacement and invalidation. |
| T6A-29–30 | Native PTY resize and navigation with termios restoration and intact fixture bytes. Existing read-only lint, policy, and synthetic no-I/O checks remain in place. |

The gated 200-change test continues to check that accounting executes only the
initial, cancelled and newest requests. Representative snapshots cover
[failed refresh](../../tests/golden/tui-review-list-failed-120x30.txt),
[narrow details](../../tests/golden/tui-review-details-40x10.txt),
[diagnostics](../../tests/golden/tui-review-diagnostics-120x30.txt), and
[rescan confirmation](../../tests/golden/tui-review-rescan-confirm-40x10.txt).
See [the targeted comparison](../performance.md#task-6a-targeted-review-comparison)
for the Task 6a measurements. The earlier Task 6 results above apply to the
reviewed revision.

### Task 6a local verification

On macOS arm64, formatting, Clippy with warnings denied, all 596
unit and integration tests, CLI/report and TUI goldens, native Darwin
qualification, all 22 PTY cases, benchmark smoke, and the release build
passed. Cargo Deny passed with the existing duplicate `syn` warning.
The AddressSanitizer library, Darwin, scanner, CLI and TUI gate passed.

The six focused Review and details tests passed under Miri. The full
portable suite was still running at publication. Hosted checks for the
Task 6a commit are tracked in [PR #7](https://github.com/ziflex/sweep/pull/7).

## Task 6b details restoration

On reviewed head `b1ab4f219e49b2ea5a107079b15870e489dee72b`, the
empty-listing Harness regression returned from Review in `Mode::Details`
without a highlighted entry. The renderer drew no modal and Left could not
navigate to the parent. The same regression passes with Task 6b and Left
navigates immediately.

Returning from Review restores the workspace and uses the existing navigation
position. A replacement scan carries the suspended inspection by path through
the installed snapshot. Details resume only when the originating workspace
highlights that entry and the current terminal can display details. A fallback
row, empty listing, or pending query releases focus and clears the inspection.
Late query results leave it closed. A retained scan keeps valid scroll state,
clamped to the viewport. A replacement starts the inspection at the top.

| Task scenarios | Coverage |
|---|---|
| T6B-01–05, 10 | Empty explorer listing and immediate parent navigation, reused node ID on a fallback row, and a gated Files query that returns the old path without reopening details. |
| T6B-06–08 | Return to the same modal and scroll position, resize between modal and panel, rebind a retained path after its node ID changes, and preserve the original inspection through cancelled and failed rescans. |
| T6B-09 | Existing assertions cover invalidation of the prepared Review plan and selection on successful replacement. |

Rebinding takes one path lookup against the replacement scan when Review has
a suspended inspection. Returning uses the cursor and the existing details
viewport. The correction adds no filesystem traversal, planner preparation,
background query, or per-frame work. Task 6b local verification and hosted
checks are recorded against its final revision in [PR #7](https://github.com/ziflex/sweep/pull/7).
