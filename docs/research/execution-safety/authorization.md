# Authorization and execution lifecycle proposal

[Admission](admission.md) · [Race windows](race-inventory.md) · [Outcomes](outcomes.md)

Design for review only. No production state, command, wire format,
persistent record or permission is introduced. The accepted
[request](../../../src/qualify/mod.rs) has a unique stamp, scan and
plan identities and caller revision. Report paths, timestamps and JSON
are unsuitable substitutes.

**Superseded for manual deletion.** The [manual contract](../../execution.md)
governs interactive removal. Since UX.4 it has no *Revalidating* state and
does not validate the whole selection before the first change. Sweep checks
the account and home, then verifies each branch as removal reaches it.
A later stop can follow earlier deletions.

## Scope and lifetime

Selection expresses interest. Qualification supplies evidence for a
particular request. A future explicit local confirmation would cover
one reviewed operation after admission, subject to revalidation.
Do not present a confirmable action while the required protection or
evidence is unavailable.

Bind all of the following together in the owning process.

- Exact scan and plan instances, selection revision and set of opaque
  candidate handles, distinct request identity, current profile and
  policy versions. Re-selecting the same handles after an edit is new work.
- One operation type, proposed as direct whole-unit removal. Include
  the exact manifest, protected scope, ancestry and consequences for
  **all** selected units, independent of filters. Neither a relocated
  object nor an additional entry can become a new operand.
- [Independent purpose](purpose.md), exact link groups, retained and
  changing metadata, effect limits, registry and owner evidence, versioned
  activity and gap rules, and collection intervals. Keep the reviewed
  baseline immutable even as confirmed effects change the remainder.
- Show every affected project, profile and workspace, permanent removal,
  possible interruption of consumers, lost build progress, recomputation,
  possible partial results and unknown physical release. State each approved
  residual risk separately. Acknowledging downtime cannot waive a scope,
  data or use veto. A file-only or staging operation needs different
  evidence and a different decision.

Allow one immediate handoff to revalidation. No queue, retry, background
resume, export, time-based freshness promise or reusable authorization.
A grant expires when consumed, cancelled, superseded, abandoned, suspended
before handoff, or separated from its live session. Any edit, rescan
attempt, request replacement, scope drift, changed consequence, newly
applicable finding or lost evidence retires it. Raw timing and unrelated
process counts may differ without changing the evidence class. Rebuild
the binding on every new attempt. A failed rescan retaining historical
Review state never restores a grant.

## Transitions

| From | Required event or evidence | To |
|---|---|---|
| Review | Freeze exact handles, operation and manifest against current plan. Verify resource budget. | Prepared |
| Prepared | Independently qualify all candidates for this proposal. Every applicable gate passes and no competing operation owns the scope. | Awaiting authorization |
| Awaiting authorization | Owner explicitly accepts the displayed, still-current scope, consequences and approved limitations. | Authorized |
| Authorized | Consume once immediately in the owning session. Compare binding and check cancellation before any effect. | Revalidating |
| Revalidating | Obtain fresh evidence across the entire selection. Bind parents, entries, policy, use, boundaries and continuing control. Match what was reviewed. | Executing |
| Executing | Before each next step compare remaining membership, ancestry, name, object, policy anchors, storage and control. Re-screen each later unit. | Executing only on success |
| Executing | Every reviewed effect confirmed, all required postchecks accounted for and no unresolved effects. | Completed |
| Any active state | Mandatory contradiction, insufficient evidence or stale binding before effects. | Blocked |
| Any active state | Decline, cancellation or abandonment before effects. | Cancelled |
| Any active state | Operational failure before effects with zero effects established. | Failed |
| Executing | Stop with some confirmed effects and remaining or unverified work. Preserve the trigger separately. | Partially completed |
| Any issued call | Effect cannot be resolved, including loss of the result. | Outcome uncertain, retaining known progress |

All terminal states consume the attempt. A late cancellation after the last
verified effect cannot undo completion. Record its timing. Cancellation
while a call is outstanding means stop requested until the result is known.
Loss of the process itself may leave no report. A future session cannot
claim it observed an uncertain transition in the previous process.

## Execution discipline

Propose one serial owner and one outstanding effect. Validate the whole
selection before the first change. Process disjoint units in deterministic
raw path order and manifest members in deterministic child-before-parent
order. Keep only the active directory chain, verified unit parent and
bounded temporary descriptors. Preflight the maximum depth, descriptor
budget, manifest size and result slots across the selection. A failed
reservation blocks before the first effect. No path-based fallback at
depth limits. Preserve the terminal owner's independent restoration path.

A read-only qualification can continue inspecting verified siblings to
collect findings. For execution, skipping one entry violates whole-unit
expectations. Skipping just its unit would retain progress elsewhere but
might miss a common mount, parent, process or registry change. **Stop the
entire selection** at the first contradiction, evidence gap, cancellation
or error. No best effort, automatic restart or narrowing an authorization
to a conveniently passing subset.

Before dispatch record the exact outstanding step. Cancellation during the
call prevents further dispatch. Hold ownership until its return can be
recorded or explicitly classified as lost. A blocked native call has no
promised completion time. UI exit and terminal restoration cannot manufacture
a cancellation result. Discarding late observations is unsuitable here.
This is a prerequisite for future design review.
