# Manual Sweep · V1 acceptance

This review covers [R1](https://github.com/ziflex/sweep/pull/15) at
`c6b1572aa7ae`, [R2](https://github.com/ziflex/sweep/pull/16) at
`cc1526ff3381` and the R3 implementation `3e21deedecd6`. R2 includes the
input and shutdown corrections after `a72f1c8`. The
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

## Remaining limitations

The [documented races](../execution.md#residual-risks-requiring-approval)
remain. Final-name replacement, relocation of a held parent and implicit
removal of a late AppleDouble child can escape observation. Live mount
churn, a blocked syscall's duration and terminal bytes before the input
thread reads them have no continuous guarantee. Changes can be partial
and irreversible. Reports are in memory. A stop cannot undo a call or
establish physical space released.

## Maintainer decisions

Accept or reject the [hard protection table](../execution.md#hard-protections-for-review)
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

Local checks on Apple silicon passed formatting, strict all-target Clippy,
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
