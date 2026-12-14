# Authorization and execution lifecycle proposal

[Admission](admission.md) · [Race windows](race-inventory.md) · [Outcomes](outcomes.md)

## Research and production authority

Maintainers can authorize a bounded investigation while every production
risk remains pending. Provisioning, read-only native study and destructive
fixture controls each need their own scope and [isolation evidence](manual-feasibility.md#isolation-record).
A simulated confirmation cannot create a grant. The following lifecycle
applies only to a separately approved product. Neither successful research
nor a user's confirmation substitutes for design, implementation, D13
guard or release decisions.

## Scope and lifetime

This describes a future local interactive operation. There is no new
command, JSON field, permission in policy or serializable grant. The
existing [request](../../../src/qualify/mod.rs) accepts only nonempty
potential whole Cargo selections. Its report records an interval and
owns no descriptors. Never relax that constructor to accept arbitrary
nodes or consume a historical report as authority.

| Phase | Required transition |
|---|---|
| Select | The user opens explicit review of one manual selection or one potential Cargo handle. Refuse an empty, mixed, overlapping, multiple or foreign selection. Do not silently narrow ordinary Review. |
| Prepare | Bind the owning session, `ScanIdentity` and selection revision in both modes. Add the exact `NodeId` for manual, or `PlanIdentity` and opaque `CandidateId` for Cargo. Mint a distinct process-local attempt identity. Freeze the complete ordered manifest and reserve resources. |
| Qualify | Bind a unique qualification request to the attempt and gather fresh evidence. Require every applicable condition, including each prior maintainer decision. Refuse a competing operation. A blocker, expired owner or failed reservation prevents confirmation. |
| Await confirmation | Display mode, exact escaped names and ancestry, all members regardless of filters, operation, irreversible loss, incomplete visibility, versioned risks, possible partial results and unknown physical savings. For Cargo include workspace, profiles, purpose, lifecycle, disruption and rebuild cost. Default to decline. |
| Authorize | Only a distinct explicit confirmation of that still-current display creates a one-use grant. Bind the attempt and request identities, scope, findings, intervals, ruleset, profile, policy and contract versions, ordered effects, evidence dependencies and disclosed consequences. No edits to the binding. |
| Consume | Transfer immediately by ownership to the idle serial executor. No copy, persistence, waiting queue, second consumer, retry or resume. A failed transfer burns the grant. |
| Revalidate | After consumption, before changing anything, independently rerun all applicable evidence for the entire manifest. Check cancellation, parent chain, identity, exact membership, links, effective rights, policy, registry, mounts, capabilities and fresh process coverage. Bind the new pass to the consumed attempt. Require unchanged scope and approved evidence classes. |
| Execute | Dispatch only frozen steps satisfying the checks below. Each must meet its [outcome standard](outcomes.md#what-the-record-must-distinguish) before another step. |
| Finish | Publish the per-entry record and terminal outcome. Retire the attempt and mark the snapshot historical for execution. Any further action requires fresh review. |

Invalidate on any selection edit, even if undone, **any** rescan attempt,
plan or request replacement, changed mode, changed consequences, detected
drift, new veto, worse applicable gaps, cancellation, suspension, abandonment
or session loss. Reject stale confirmation input, including queued input
from an earlier display. A failed or cancelled rescan may retain browsing
state but cannot revive a grant. A mode switch always starts a new review. Compare coverage by cause and class. Unrelated PID totals
and interval timing can vary. Required object comparison fields stay pinned. Require immediate handoff and a fresh
pass even after a short review. No expiry interval guarantees freshness.

## Execution discipline

Reserve manifest bytes, entry and depth limits, outcome slots and descriptor
headroom before confirmation and recheck availability after consumption.
[Budget](native-contracts.md#resource-budget) the active chain, verified
parent, next descriptor, enumerator and platform overhead. Refuse an
unqualified depth, cost or capacity. Do not fall back to path traversal.

Use one iterative postorder, siblings sorted by stored bytes. Rewalk from
the trusted anchor, rebind the affected ancestry and compare the exact
expected remainder, current policy dependencies and applicable rights,
mounts, links, capabilities and activity before each call. Check a file
without retaining a self-conflicting open file descriptor. For directories
require verified empty remainder immediately before their own call.
For N explicit manual effects the [modeled schedule](native-contracts.md#scaling-the-operation)
is one review inventory and one before each effect, N + 1 in a complete
run. Post-consumption revalidation supplies the first of those N passes.
One file therefore needs two in total. Release inspection handles or
account for each one and repeat disturbed comparisons. No later unit or
batch is enabled by this model.

Serialize cancellation and dispatch at the owner. Check the live attempt,
reserve the exact outstanding slot and check cancellation at the dispatch
boundary. Cancellation winning before dispatch leaves the step unattempted.
Once dispatched, record stop requested until the call resolves or the
result is lost. No further effects after a contradiction, required gap,
error, disputed result or cancellation. Reconcile read-only where possible.
A late cancellation after the last verified result cannot undo completion.

## Executor boundary

- **Direction.** The interactive controller requests a pure review from
  existing storage, classification, policy and planning data. A future
  portable operation owner consumes this immutable review, explicit
  cancellation, current read-only observations and a unique grant. Return
  bounded progress and one final [outcome record](outcomes.md). Lower
  layers never import execution. Preserve `platform::Provider` and the
  [qualification worker](../../../src/tui/live.rs) as read-only.
- **Reuse.** Factor shared observation and comparison logic behind the
  existing Cargo request and a separate manual review input. Reuse
  `storage::locate`, `LinkGroup`, registry reconstruction, classifier and
  assessor. Keep manual figures in existing [selection accounting](../../../src/tui/query.rs).
  Cargo plan accounting starts at a directory's children. Passing a file
  as a pretend Cargo root would omit the file itself.
- **Darwin.** One private adapter owns verified directory descriptors,
  no-follow single-component walks, fresh platform evidence and one
  outstanding effect. Accept only an internally bound parent, checked
  raw basename, expected kind, identity and operation. Reject empty, dot,
  dot-dot, NUL, slash or absolute operands. Fix the reviewed flag set
  internally. Require no-follow, beneath, busy and unique guards for
  ordinary files. Directory semantics additionally require the approved
  directory contract. Return native result and observations separately.
  Never expose a general path remover, recursive helper or tool command.
- **Results.** One bounded worker owns an active attempt. Reject competing
  submissions. Drop stale *presentation* updates by attempt and sequence.
  Do not use the inspector's replaceable mailbox for issued results. Keep
  a reserved terminal result for the originating attempt until consumed
  or session loss. On disconnect, panic or exit request cancellation and
  inhibit later dispatch. Preserve known progress and uncertainty wherever
  the owner survives. The UI alone restores the terminal through existing
  [shutdown rules](../../architecture.md#runtime-shutdown-contract).
  Never wait indefinitely for a kernel call or claim that quitting undid it.

**D13 requires its own diff and approval.** Inventory the exact Darwin
function, permitted descriptor-relative call, flags, callers and failure
paths. Review one localized lint allowance and equally narrow source guard
matching, with no module exemption. Audit unsafe operations and inventory
if needed. Require [guard tests](../../../tests/readonly.rs) rejecting
aliases, raw calls, sibling calls on the same line, other adapters,
delegation and new callers. Keep all other Clippy prohibitions, purity,
no-follow and observer tests. No exception is proposed for merge here.
