# Manual Sweep · V1 acceptance

> **Status, 2026-12-14.** [PR #17](https://github.com/ziflex/sweep/pull/17)
> integrated the stack at [1fcbf4c](https://github.com/ziflex/sweep/commit/1fcbf4c90b4b6c908ec165e937a9e6df3e724c87).
> The recommendation and decisions below describe the pre-merge review.
> See the [current contract](../execution.md) for behavior and limitations.

This review covers [R1](https://github.com/ziflex/sweep/pull/15) at
`c6b1572aa7ae`, [R2](https://github.com/ziflex/sweep/pull/16) at
`cc1526ff3381`, the R3 implementation `3e21deedecd6`, the R3a
lifecycle corrections at `756d82c813a1` and the R3b resize correction.
R2 includes the input and shutdown corrections after `a72f1c8`. The
[manual execution contract](../execution.md) governs this review.

**Recommendation — integrate the three changes together once maintainers
accept the stated boundaries and the final stacked PR checks pass.** Keep
the changes in draft until then. Shipping R2 alone would omit both fixes.

## Demonstrated behavior

| Case | Evidence and outcome |
|---|---|
| Authorization | The confined release executable reached the real confirmation through terminal keys. Default Enter, a burst sent with W, a buffered Right and Enter, bracketed paste and resize did not dispatch. A subsequent deliberate choice did. The child used production account lookup even when its synthetic HOME was itself a selected explicit root. |
| Scope | With 258 marks, 257 roots produced 258 operations including a hidden child exactly once. A separate smoke removed a selected directory, hidden file, symlink and hard link. The outside target and the remaining hard link retained their identities and contents. |
| Failure | A replacement after preview produced one unattempted entry and no effect. A socket blocked the selection. A non-writable directory yielded one confirmed removal, one failed call and three unattempted operations, matching independent inspection. |
| Refresh | With the fstatat backend, deleting one requested directory left a missing root and an independently verified surviving file. The file remained selectable. Removing it left both requests missing. In both cases the new Overview was incomplete. The bulk backend covered the mixed workload and repeated scans. |
| Cancellation and lifecycle | Three real stops preserved an independently checked suffix. Twenty batches completed in one PTY session. Terminal modes, alternate screen, cursor and paste restoration were checked after exit. A separate 21-cycle harness test verified worker reuse and release of obsolete reports and arenas. |
| Scale | [Release measurements and raw trials](../performance.md#integrated-manual-sweep) cover 135 through 101,034 operations, wide and deep shapes, responsiveness and retention. |

The source guard still limits production dispatch to the private Darwin
adapter and authorization to ordinary explorer selection. The worker
consumes the pending request after checking scan, revision and exact marks.
It repeats live validation. Cargo Review, policy, qualification and CLI
reports remain read-only. Classification is advisory. No protection was
relaxed.

The synthetic and native engine controls cover foreign or stale selections,
protected home and ancestry, changed membership and spelling, incomplete
observations, unsupported objects and mount boundaries. Read-only Darwin
qualification observes actual mount points. Gated simulations cover
uncertain returns, blocked calls, bounded shutdown, lost results and
cancelled or failed refresh without reinstating old measurements. No
system location was selected for a destructive trial.

## Corrected defects

- **Wrapped paths.** Moving by whole operations skipped continuations.
  Navigation now visits every visual row, including escaped text, keeps
  a byte anchor across resizes and seeks backwards for the last page.
- **Queued focus.** An early Tab read before drawing but processed after
  drawing could arm Delete. A regression reproduced this with Cancel
  focused. Tab and BackTab now require a current timestamp to arm. Early
  keys can still move away from Delete.

## R3a interactive lifecycle

**F1 — reproduced and fixed.** With the simulated first removal held,
`ctrl_c_escalates_only_on_press_while_cancelling` reproduced the missing
exit on the R3 handler. Two Ctrl+C presses left the exit status unset.
The first press now cancels and the next press during cancellation exits
with status 130. The same test covers preparation, an initial `x`, explicit
repeat and release events, small screens and shutdown while the worker
remains held. Exiting during preparation produces no execution summary.

The two `keyboard_ctrl_c_restores_then_reports*` cases use a real PTY
and a simulated removal. The parent waits for entry into the call, sends
byte `0x03`, waits for **Ctrl+C quits**, then sends `0x03` again. No
signal initiates either stop. Both children restored terminal modes,
cursor, bracketed paste and alternate screen before reporting once and
exiting 130. Releasing the gate on the restoration claim yielded one
confirmed removal through the ordinary five-second wait. Keeping it
closed through a test-only zero deadline yielded **Outcome unknown** and
the warning that deletion may have occurred. Separate signal escalation
and forced-exit tests still pass. Terminals that encode key auto-repeat
as ordinary press bytes cannot communicate the distinction.

**F2 — not reproduced.** `rapid_prepare_cancel_keeps_one_outstanding_job`
passed on the original handler and worker. The test holds the first
preflight after `W`, then delivers Esc, `W`, Esc, `W`. The same job's
completion channel remains installed throughout cancellation. No preview,
worker-unavailable error or deletion appears. Releasing the gate returns
to browsing with the same marks and revision. A fresh `W` reaches
confirmation on the same worker and Esc dismisses it. The serial worker
and mailbox are unchanged.

## R3b stable report navigation

**Defect and cause.** The report used its first visible row as the
inspection position. Enlarging the viewport near the end moved that row
earlier to fill the page and overwrote the saved position. In an isolated
copy of `756d82c813a1` with the resize regressions, returning to 40×10
after 120×30 showed item 1 of 18 instead of 14. A 120×100 expansion
also lost the inspected continuation of a Unicode path at item 6 of 27
and returned to the summary.

**Correction.** Keep the logical item and byte offset in escaped text
separate from the temporary first visible row. Resize derives the page
from that saved position. A navigation key moves from the visible page
and saves its result. New and reopened reports start at the summary.
The change stays within report display state. Confirmation, execution,
cancellation, refresh and filesystem protections are unchanged.

**Regression evidence.** Both cases passed with the correction.
`report_resize_preserves_the_last_page_until_navigation` compares the
full frame after three size round trips, checks unrelated input and
verifies that Up moves from item 10 to 9 on an enlarged page. Shrinking
keeps item 9. Home and a new report both reset the position.
`narrow_report_exposes_every_continuation` checks each wrapped row,
including wide characters and escaped control bytes. It repeats the
round trip through three intermediate sizes, including a terminal below
the minimum size, then moves one row within the path and verifies that
the new continuation survives another resize.

**Work bound.** `navigation_is_bounded_by_the_viewport` counts formatting
calls on a virtual million-item report. Reflow in the middle needs zero
calls. With nine visible rows and one path per row, filling the last page
needs at most nine calls and rendering it brings the total to at most
18. Individual visited paths are still wrapped in full. No report-wide
row index or traversal is needed.

Run `cargo test --locked --lib tui::sweep:: -- --skip pty::release::`
on macOS for the 32 focused cases. The [production release
checks](../execution.md#production-release-on-a-pseudoterminal) separately
exercise real filesystem effects inside the disposable sandbox.

## Remaining limitations

The [documented races](../execution.md#residual-risks)
remain. Final-name replacement, relocation of a held parent and implicit
removal of a late AppleDouble child can escape observation. Live mount
churn, a blocked syscall's duration and terminal bytes before the input
thread reads them have no continuous guarantee. Changes can be partial
and irreversible. Reports are in memory. A stop cannot undo a call or
establish physical space released.

## Maintainer decisions

Accept or reject the [hard protection table](../execution.md#hard-protections)
and residual risks for ordinary file-manager use. In particular, writable
shared directories may permit removing another owner's entry. Local APFS
can contain synced data. Two restrictions deserve later usability review.
Protecting all of `/private/var` excludes some per-user caches. A single
special object blocks an entire tree. Retain both for V1 to avoid
implicitly broadening the request or silently skipping reviewed entries.

## Integration blockers and verification

No unresolved functional blocker was reproduced on the tested host.
Maintainer acceptance of permanent removal and the documented residual
risks remains open. Verify the final PR checks before merging. The
cancelled macOS jobs on R2 do not provide passing evidence.

R3b passed formatting, strict all-target Clippy, 703 ordinary tests,
seven benchmark smoke targets, Darwin long qualification, all 23 explorer
PTY cases, the release build, five confined functional release cases and
640 ASan tests on Apple silicon. Cargo Deny passed with the existing
duplicate `syn` warning. Five selector controls passed and discovery
matched 393 library IDs. The additional runtime test is native. All 317
selected Miri IDs match R3a exactly. See [PR #17](https://github.com/ziflex/sweep/pull/17)
for final interpreter and hosted results.

R3a local checks on Apple silicon passed formatting, strict all-target
Clippy, 702 ordinary tests, seven benchmark smoke targets, Darwin long
qualification, all 23 explorer PTY cases, the release build and all five
confined functional release cases. The ASan selection passed 639 tests.
Cargo Deny passed with the existing duplicate `syn` warning. The two
new gated library tests are native. Five Miri selector controls passed.
Discovery matched 392 IDs with the same 317 selected for Miri. See the
[draft PR](https://github.com/ziflex/sweep/pull/17) for final revision
and CI evidence. The R3 performance campaign was not repeated.

The earlier R3 checks on Apple silicon passed formatting, strict all-target Clippy,
697 ordinary tests across top-level suites, all seven benchmark smoke
targets, release build, the ignored Darwin test and all 23 existing PTY
cases including bare launch. The six additional release tests include
the measured campaign. The ASan selection passed 634 tests. Five Miri
selector controls passed, discovery matched 390 library IDs and all 317
selected tests passed. Cargo Deny passed with the existing duplicate
`syn` warning. The PR carries final hosted job links and revision checks.

## Deferred enhancements

Better advance explanations for non-writable descendants and finer-grained
protection choices can be considered separately. This work grants no
execution through ecosystem labels or Cargo Review. It introduces no
rollback, delegation or privilege elevation.
