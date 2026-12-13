# Partial effects and recovery

[Lifecycle](authorization.md) · [Storage accounting](../../accounting.md#cleanup-planning-estimates)

Proposed contract only. An operation changes individual names. Success on
one call neither commits a tree nor restores any earlier entry on failure.

## What the record must distinguish

Keep the original unit and entry identity, raw parent/name, planned
operation, sequence and last verified evidence. Record **attempt**, **effect**
and **subsequent observation** independently. Preserve the first stop cause
and any further diagnostic uncertainty. A count of failed calls cannot
substitute for this record.

| Observation | Report | Do not infer |
|---|---|---|
| Reviewed binding protected through a successful call | Confirmed removal of that reviewed name | Last allocation reference, future absence or physical bytes released |
| Call returned success without proven binding or implicit-effect control | Successful native return, affected identity or scope uncertain | Reviewed object removed, no collateral change |
| Name still present and strongly matches on reconciliation | Remains at stated observation | Continuous presence through a gap |
| Different kind, identity, links or unexpected metadata | Changed, include expected and observed facts | Replacement is a new authorized target |
| Already missing before an attempt | Missing when checked, unattempted by Sweep | Sweep removed it |
| New name, including recreation after success | Unexpected entry and relation to original parent if observed | Membership of the reviewed set |
| Failed call | Operation and error, known effects and unresolved consequences | No prior effects or guaranteed intact directory |
| Cancelled or stopped before dispatch | Unattempted with reason for each outstanding reviewed entry | Still present without checking |
| In-flight result lost, unreadable remainder or crash | Outcome or current state unknown at the appropriate scope | Failure, rollback, continued presence or successful release |

Reconcile every original entry once as unattempted, issued with a known
result, or issued with result unknown. Separately identify confirmed,
contradicted and unknown effects. Include changed and new observations
without increasing the authorized count. Bound new-name diagnostics,
retain total observations and omitted-detail counts where possible, and
explicitly mark incomplete enumeration. Reserve space for original entries
before dispatch. A truncated report cannot claim exhaustive reconciliation.

## Accounting for Sweep's own changes

Retain an immutable original manifest and a separate expected remainder.
Subtract only confirmed, authorized effects. Removal can change the
parent's membership and change fields, directory sizes and the link count
or change time of other names. The [internal-group proposal](purpose.md#internal-link-contract)
supersedes the initial shared-file veto only where every decrement is
protected. Keep a per-group count across directory boundaries. Never
subtract on a disputed return. After a confirmed change rebind affected
ancestors, check the parent's exact set difference and the surviving
group's identities, sizes, modes, modification times and decremented counts.
Only refresh the affected parent membership, size and change fields and
the affected group's change time where the qualified platform contract
explains them. Unrelated fields and members stay pinned. A timestamp
coincidence cannot attribute a concurrent write. If causation or the
remaining observations are uncertain, stop without adopting the new tree.

Keep the original classification decision and its reviewed supporting
facts. Do not reclassify a half-removed directory and grant new authority
from what remains. For example, disappearance of the last corroborating
tag must be a planned and confirmed step under the original manifest.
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
plan, selection, applicable qualification and explicit confirmation.
A partially processed unit may no longer qualify at all. Never expand
the operation to finish the residue. A crash can destroy this account.
A later scan cannot reconstruct causation.

Use [selection accounting](../../planning.md#measurements-and-qualification)
only as a labelled pre-operation estimate. A hard link elsewhere preserves
an allocation, even if the reviewed name is gone. An open reference can
keep an unlinked object alive. APFS clones and snapshots can retain extents.
Compression, filesystem metadata and concurrent allocations obscure
before/after volume deltas. Moving an entry on one volume retains the
underlying object. See [E1](experiments.md), the [unlink contract](native-contracts.md#removal-at-a-name)
and [APFS limitations](../../accounting.md#apfs-behaviour-that-a-file-walk-cannot-see).
Report reviewed names and observed effects independently of bytes. Do not
sum candidate estimates or claim measured physical savings.
