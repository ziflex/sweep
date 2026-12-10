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
