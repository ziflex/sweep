# Partial effects and recovery

[Lifecycle](authorization.md) · [Storage accounting](../../accounting.md#cleanup-planning-estimates)

Proposed contract only. Each step has three independent facts. Record
dispatch and return, what the evidence establishes about the effect, and
the most recent observation of the reviewed binding. Successful native
return never proves which historical object was affected.

## What the record must distinguish

Reserve one slot per reviewed entry with its original parent, raw name,
identity, operation, sequence and last evidence. Keep the first stop cause
and subsequent diagnostics. Distinguish two completion standards selected
**before** confirmation.

- **Confirmed removal** requires an independently established constraint
  on binding, location and implicit effects through a successful call and
  the required reconciliation. This is the strict Cargo comparator.
- **Observed completion** under D09b requires all practical prechecks,
  successful return and a complete matching postcheck of the intended
  name's absence, parent, ancestry, expected membership, relevant links
  and protection context, with no conflicting observation. Report “call
  succeeded, reviewed name observed absent, object at removal unproven”.
  Never count it as confirmed object removal. This distinction matters
  even for a routine pass. Without explicit acceptance of each applicable
  uncertainty a practical operation cannot start.

**E3 variant, analysis only.** The original [E3](experiments.md#e3--binding-relocation-and-interruption)
moved the first object aside in the same directory. A full postcheck could
notice the extra sibling. If an editor instead replaces the old file by
moving a closed file in from outside the compared parent, removing that
replacement can leave precisely the expected name set. Parent change times
cannot distinguish those events from Sweep's own changes. This alternative
history was not an experimental observation.

| Attempt and observations | Effect record | Status of reviewed entry |
|---|---|---|
| Never dispatched, including a veto, cancellation or earlier failure | Unattempted, with reason | Present, absent, changed or unknown only as subsequently observed |
| Native success meeting the selected standard | Confirmed or observed completion, separately counted | Absent when checked. No guarantee of continued absence. |
| Known failure with established non-effect | Failed, operation and error | Preserve last observation. A missing name before dispatch never counts as Sweep progress. |
| Error with possible side effects, missing return, incomplete required postcheck, contradiction or unexplained delta | Uncertain, retaining any known return, failure and independently established effects | Explicitly identify changed, relocated, replaced, still present, absent and unexamined entries |
| Arrival or recreation, including after a recorded completion | Separate discrepancy. Preserve prior evidence and stop any outstanding sequence. | Never substitute the arrival for the original or add an authorized slot |

Each surviving report reconciles every original slot once. **Unattempted**
is a dispatch fact. **Remaining** means a reviewed binding strongly
matched at the stated reconciliation time. Report both axes, including
unknown remainder. Reconcile only through independently verified bindings.
Never follow a moved object or traverse a substitute for reporting. Bound extra-name diagnostics and state omitted counts
or unavailable coverage. Never infer absence from a partial enumeration.

**Terminal precedence.** Any unresolved issued step makes the outcome
uncertain, with known progress retained. Otherwise an interrupted sequence
with some completed effects is partial. With no completed effects report
blocked, cancelled or failed by first cause. A complete sequence needs
every step at the selected standard, complete postchecks and no outstanding
discrepancy. Label observed completion distinctly. A crash can leave no
report at all. Never infer causation from a later scan.

## Accounting for Sweep's own changes

Retain an immutable original manifest and a separate expected remainder.
Subtract only reviewed names meeting the chosen completion standard.
Removal can change the parent's membership and change fields, directory
sizes and the link count
or change time of other names. The [internal-group proposal](purpose.md#internal-link-contract)
supersedes the initial shared-file veto only where every decrement is
protected. Keep a per-group count across directory boundaries. Never
subtract on a disputed return. For each postcheck rebind affected
ancestors, check the parent's exact set difference and the surviving
group's identities, sizes, modes, modification times and decremented counts.
Only refresh the affected parent membership, size and change fields and
the affected group's change time where the qualified platform contract
explains them. Unrelated fields and members stay pinned. A timestamp
coincidence cannot attribute a concurrent write. Any unexplained change
beyond the approved standard stops the operation without adopting the new tree.

Keep the original classification decision and its reviewed supporting
facts. Do not reclassify a half-removed directory and grant new authority
from what remains. For example, disappearance of the last corroborating
tag must be a planned step meeting the selected standard under the original manifest.
An unplanned disappearance or inability to preserve evidence blocks
continuation. Revalidate external policy anchors, registry inputs and
unaffected units. An expected parent change in one unit can invalidate a
sibling's observation, so disjoint paths alone do not establish independence.

In [E3](experiments.md), one call succeeded in a relocated parent,
a different directory occupied the old path and cancellation left a
second name. A correct account would distinguish the successful call
from correspondence to the original scope, record the moved object and
leave the second step unattempted. In [E2](experiments.md) even a single
directory call could affect another name. No per-entry report can recover
an unseen arrival from the return value alone.

## Recovery and space

No rollback, durable audit history, saved token or recovery promise.
After a partial result, uncertainty or interruption, keep known observations
where available. Any further work starts with a fresh scan, classification,
plan where applicable, selection, live qualification and explicit confirmation.
A partially processed unit may no longer qualify at all. Never expand
the operation to finish the residue. A crash can destroy this account.
A later scan cannot reconstruct causation.

Use [manual selection figures](../../tui.md#selection-contract) for snapshot
measurements and [Cargo estimates](../../planning.md#measurements-and-qualification)
only before operation. A hard link elsewhere preserves
an allocation, even if the reviewed name is gone. An open reference can
keep an unlinked object alive. APFS clones and snapshots can retain extents.
Compression, filesystem metadata and concurrent allocations obscure
before/after volume deltas. Moving an entry on one volume retains the
underlying object. See [E1](experiments.md), the [unlink contract](native-contracts.md#removal-at-a-name)
and [APFS limitations](../../accounting.md#apfs-behaviour-that-a-file-walk-cannot-see).
Report reviewed names and observed effects independently of bytes. Do not
sum candidate estimates or claim measured physical savings.
