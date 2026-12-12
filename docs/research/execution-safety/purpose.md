# When can a whole Cargo output be treated as expendable?

[Admission](admission.md) · [Cargo trials](applicability.md) · [D05](decisions.md#d05)

## Purpose and evidence

**Proposed amendment to the 7a.D research threshold.** The owner may
value a future build more than its exact past bytes. A disposable purpose
means that the unit exists solely to hold output whose loss as a whole
is acceptable under its established use. Reproducing identical timestamps,
binaries or inputs is unnecessary for that claim. An only copy of a
valuable generated asset, manual edits and services relying on a shipped
binary are counterexamples. Rebuilding might cost hours, fail with missing
dependencies or produce different bytes. Establish purpose before seeking
authorization to incur those consequences.

| Candidate basis | What it buys | Counterexample or cost | Judgment |
|---|---|---|---|
| Independent per-member provenance and reproducibility | Can distinguish production, later edits and required inputs if maintained | Existing workspaces lack an authoritative history, especially for arbitrary build scripts | Strong comparator A, unnecessary for a genuinely dedicated unit |
| Whole-unit Cargo purpose | Documented aggregate lifecycle, compatible with opaque intermediates | A project-relative output tree can also hold personal material ([E5](experiments.md#e5--qualification-coverage)) | Necessary context, insufficient alone |
| Structure and conservative membership | Rejects foreign top-level objects, unsupported layouts and evidence of nested uses | A replaced dependency file keeps the expected path and kind ([E6](applicability.md)) | Useful negative filter, no positive authorship claim |
| Prior designation plus independent structure and review | Distinguishes an intended scratch location from one discovered by name | A setting can change, refer to shared output or predate an unrelated addition. A declaration made at confirmation has no history | Useful evidence of purpose only with applicability and continuity |
| Hybrid C | Whole-unit purpose with independent evidence that all current members remain within it | Requires evidence beyond today's classifier and observer | Preferred subject for feasibility, no demonstrated ordinary source |

## Candidate rule

Require all four rows for one exact unit. A failed row rejects the unit
including its otherwise recognizable descendants.

1. **Recognize.** Apply the actual [Cargo profile](../../planning.md#profile-and-scope),
   typed corroboration, complete project and registry context, protected
   attachments and local effects. A bare target, conflicting JVM evidence,
   independent nested authority, unknown rule applicability or inferred
   project association fails. Opaque classification can hide interesting
   structure. It is insufficient to rely on the lack of a second label.
2. **Establish use independently of review.** Require applicable evidence
   predating review that binds the *same directory object and project* to
   exclusive scratch use. Possible evidence in principle is a controlled
   producer's independently verifiable empty origin and lifetime restriction
   to disposable outputs, or a complete trusted history of production and
   subsequent changes with equivalent guarantees. Neither is supplied by
   current Cargo. A path setting, UID, tag, recency or user declaration
   alone fails. No additional storage service is proposed.
3. **Account for membership.** Match every raw binding to that purpose
   through review and each effect. Require a qualified producer/layout
   contract covering the observed version, profiles, workspace ownership
   and all output roles. Reject unexplained, special, altered, externally
   consumed or independently meaningful members, unknown script products,
   nested projects and unresolved sharing. The [E6 shape](applicability.md#observations)
   is a necessary filter for the tested simple layouts only. Never infer
   purpose from a list of plausible suffixes. A build script can write
   arbitrary material even when the only writer is Cargo's child
   ([Cargo Book](https://doc.rust-lang.org/cargo/reference/build-scripts.html)).
4. **Bind intent.** After all other gates, present the entire project or
   workspace scope, every profile included, irreversibility, possible
   disruption and residual uncertainties. Only the exact reviewed operation
   can be accepted. Refusal and any scope change invalidate it.

A trusted unit-level use restriction could protect opaque intermediates
without examining contents or replaying builds. Where a user or other tool
can repurpose existing names without corresponding evidence, two histories
are consistent with the same observations. An observed modification time
can be the last compiler write or a later personal edit. Even perfect
exclusion *starting now* cannot establish which. Treating all pre-existing
contents as disposable by location would explicitly accept loss of unrelated
data. Reject that amendment. No arbitrary reads, user project runs or new
production profile follow from this analysis.

## Internal link contract

The old single-link rule discards every ordinary E6 case and E4's small
package. Replace that blanket research veto with a test for **closure
within one unit**, independent of whether several units were selected.

- Group regular names by strong `(dev, ino, birth time)`. Count distinct
  verified parent and stored-name pairs. Require exact membership, strong
  consistent kind, size, allocation and comparison fields, no weak peer,
  and agreement with [scan-wide groups](../../../src/storage/result.rs).
  For initial count *k*, require *k* reviewed names = all observed names =
  every reported link count. A missing group is consistent only with a
  single known name and count one. Directory counts have other meanings.
- Require a fresh complete census and affected-name rechecks including
  outside-unit observations. Zero, unavailable or unequal counts, inferred
  unseen names, mixed birth evidence, observed external aliases, cross-unit
  links or missing members veto the operation. Two links can trade places
  at a constant count. Recheck the actual set. A split build in E6 has
  exactly the external effect a per-directory multi-name filter misses.
- Keep an immutable reviewed set and separate remainder. For *j* confirmed
  effects on a group expect *k − j* original names, each with that count.
  Revalidate **before** each step and verify survivors immediately after.
  For a pair the transition is 2 → 1 → no reviewed name. Only the first
  step can be checked through a remaining alias. The last does not prove
  a zero-link object or physical release. Account for the parent delta
  and a possible group change-time update only under the
  [self-effect rule](outcomes.md#accounting-for-sweeps-own-changes).
  Changed data, ambiguous timing, extra aliases, early loss, a missing
  result or an unexplained delta stops the entire selection.
- [E1](experiments.md#e1--name-removal) shows why `AT_UNIQUE` cannot
  remain mandatory on the first call of a pair. For counts above one
  require an independently qualified constraint on group membership at
  effect time, including preventing new external links. No such protection
  was established. Without it **block before starting**. For a last or
  sole name require qualified unique and busy refusal. Never retry with a
  removed flag. Even exact pre/post counts cannot rule out an intervening
  alias or replacement.

This admits an internal group for *analysis*, without implying a feasible
native operation. Count each allocation once in the existing
[selection estimate](../../accounting.md#cleanup-planning-estimates).
A confirmed namespace effect does not settle outstanding references,
extent sharing, snapshots or available space.
