# Read-only cleanup planning

`sweep plan [PATH...]` measures the requested scope and reports whole cleanup
units that could be considered for review. It does not modify the inspected
filesystem or start external tools. A potential candidate identifies a
unit and describes its expected consequences. Review can request live observations through the separate
[qualification component](qualification.md). Review has no execution
surface. The [private manual executor](execution.md) accepts no plan handles.

## Profile and scope

The `cargo-build-output` profile uses the built-in `rust.target` policy.
Profile membership follows a direct Cargo build-output label, even when
the evidence is insufficient or the unit is blocked or enclosed. Scan the Cargo project
directory or a parent to include the observed manifest and the corroborated
build directory. A bare directory named `target`, a scan of just a child
of that directory, or inferred or ambiguous evidence cannot establish an
independent unit. Nested projects beneath opaque classified locations
follow the existing classifier's scope.

| Status | Meaning |
|---|---|
| `potential` | A directly observed, recognized Cargo unit has an affirmative, native policy assessment, a resolved whole-artifact unit, local effects and complete observations. Live requirements remain open. |
| `blocked` | Policy restrictions, insufficient evidence within the Cargo profile, a gap in observation, another materialization, or a filesystem boundary prevents consideration. |
| `unsupported` | The artifact has a policy assessment and lies outside the Cargo build-output profile. |
| `excluded` | The entry is part of another unit and cannot be selected independently. |

The planner prepares the built-in policy assessor once and assesses only
entries with a relevant direct label, including conflicting alternatives.
It retains policy dispositions, capabilities, effects and reasons for
individual observations. Inherited labels can inform an assessment.
A rule without a cleanup policy adds no diagnostic row of its own. Active
tool releases are unknown, so release-specific evidence has the same
limits as in the existing assessor.

Covered and duplicate roots and scanner-established aliases reuse the
same entry. Independently materialized observations with the same
directory traversal identity produce one blocked candidate. Each view
retains its classification, policy assessment, findings and measurement.
The consolidated candidate has unestablished observation authority, an
unresolved unit and unsupported capability. It uses the most restrictive
disposition and the union of effects, impacts and preconditions. The
`unbounded` effect records the unresolved scope. The first path in byte
order supplies a display label.

Policy uses
`storage::locate` to evaluate logically attached trees, including protected
descendants and conflicting observations. If an independent tree lies
inside the proposed Cargo unit, the planner blocks it even when that
tree's listing is itself complete. This keeps each admitted unit inside
one materialized, fully observed subtree. Same-device mounts, different
devices, and unresolved boundaries block planning regardless of
`--cross-devices`. Unreadable, skipped, or visibly changing content within
a proposed unit also blocks it. Elsewhere, incomplete observations remain
visible and do not suppress independent, complete units.

## Identity and review selection

`Plan::build` borrows one `ScanResult` and validates the classification's
`ScanIdentity`. The plan constructs the assessor internally. Grouped
classification summaries are unnecessary for planning. Candidate handles
are opaque and scoped to one plan instance, even if a second plan was
built from the same scan. Report row numbers are local to the report.

`Plan::selection` starts empty. Selection supports select, deselect, clear,
and atomic replacement. Duplicate selections are idempotent. Selecting an
unsupported or blocked row, an excluded member, or a foreign handle fails.
Selection records interest in reviewing an exact unit. It is independent of
report filters and conveys no authority over the live filesystem.

## Measurements and qualification

Logical, allocated, and scan-attributed unique bytes describe the original
observation. For a competing group, any lower-bound flag describes an
incomplete individual view. The group has no measured total or measurement
bound. The planner estimates possible release of **observed
non-directory allocations** for one candidate, for all potential units
together, and for a review selection. It counts an allocation once when
the snapshot consistently reported all of its links and the selected units
include each of those links. It records surviving links, inferred unobserved
links, and indeterminate allocations or entries separately. An unknown
whole-selection estimate is accompanied by the eligible observed subtotal.
Directory allocations and physical filesystem metadata are outside this
estimate. Competing candidates are ineligible for both potential and
selected estimates. See [Storage accounting](accounting.md#cleanup-planning-estimates).

Every row retains the assessment's preconditions. Cargo planning also
reports snapshot completeness, protected descendants, filesystem boundaries,
and active writers. `observed` records what the snapshot supports,
`unsatisfied` records a known gap or blocker, and `indeterminate` marks
insufficient evidence. In a conflict, completeness is indeterminate.
Protected content or a confirmed filesystem boundary in any relevant
view makes the corresponding absence requirement unsatisfied. An
unresolved boundary leaves that requirement indeterminate. A snapshot
cannot establish live identity,
application stop or absence of writers. Those checks are `not-evaluated`.
Only the separate live report can mark an applicable condition `satisfied` within its inspection interval.
A later Cargo execution proposal must revalidate identity, contents, and
boundaries against the live system, and establish the process and writer
requirements.

## Command and report

With no paths, `sweep plan` scans the home directory. It shares
`--workers`, `--exclude` and `--no-progress` with the scanner. On macOS
it also accepts `--cross-devices`. The `--min-size` and `--top` options filter
rows only. Incomplete and uncertain rows, including competing groups,
survive the size filter.
Potential units appear first, followed by blocked profile units,
excluded profile units and other policy-backed rows. Within each tier,
rows are ordered by descending allocated bytes, then raw path bytes.
Competing rows use the largest individual observation for ranking.
The default limit is 20 rows. `--top 0` removes the limit. The command
takes no probe, execution, or interactive selection flags.

Text and [versioned JSON](json-output.md#kind-plan-sweep-plan) describe the
same snapshot, including root statuses, outstanding requirements and
diagnostic summaries. The summaries group reasons by planning profile
and candidate status. Each candidate and each contributing observation
counts at most once per reason. A competing group counts once as a
candidate, and all of its views contribute to the conflict observation
count. Reasons derived solely from the plan have zero contributing
observations. Counts can overlap across reasons. They include rows
hidden by the filters, which leave qualification, potential estimates
and selection totals intact.

An empty plan is a valid result. A missing explicit root returns exit 1 and
is recorded in the report. Interrupting discovery, scanning, or planning
returns 130 with no plan on stdout. Incomplete observations that finish
without interruption are reported with scope and size limits.

The planner provides no
execution surface, and its JSON cannot restore a plan or a selection.

## Interactive consumer

The explorer’s [Review view](tui.md#inspecting-a-cleanup-selection) uses the same plan, candidate handles and selection
accounting. `Plan::build_shared` accepts an `Arc<ScanResult>` for background and
interactive ownership; the borrowed CLI builder remains available. Both bind the
classification to the scan and create a fresh plan identity. `Selection::extend`
validates the entire input before adding handles, preserving existing selections
on error. Checked iteration exposes selected handles without a path-based model.

Review is prepared only on demand and reused until a new scan is installed.
Filters affect rows only, never the selection or diagnostic totals. Every
aggregate comes from `Selection::totals`; individual release estimates are not
summed. A changed selection shows calculating until the matching revision arrives.
A consolidated unsupported capability is counted once at candidate level even
when every individual view is native; those native views contribute zero to that
reason's observation count. JSON shape and schema version are unchanged.

A completed replacement scan clears review. A cancelled or failed rescan keeps
the authoritative original scan and its valid review. Review never restores
cleanup selection by path or object identity and explicitly requests live checks through the qualification worker.
See [the interactive workflow and keymap](tui.md#interactive-cleanup-review-task-6).
