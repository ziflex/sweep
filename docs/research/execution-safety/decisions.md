# Maintainer decision record

[Summary](README.md) · [Prerequisites](implementation-plan.md)

**All thirteen decisions are pending maintainer approval.** The proposed
choices are independent except where a dependency is stated. Acceptance
approves a direction for separate review. It cannot authorize an operation,
modify a policy or open Task 7b on its own. In the absence of a decision
the accepted [read-only contract](../../qualification.md) continues.

## D01

**Initial threat model — pending maintainer approval**

- **Current.** Sweep observes storage. No execution environment is approved.
- **Options and evidence.** Address ordinary concurrency on a private Mac,
  require protection against an actively hostile peer, or remain read-only.
  An ordinary rename already exceeds the controls in [E3](experiments.md).
- **Recommend.** Adopt the [ordinary concurrency model](threat-model.md)
  for research. Preserve data and reviewed scope even for unintended races.
  Explicitly exclude contested, shared and privileged environments.
- **Accept.** Future claims must state the unprovable assumptions about
  peers. **Reject.** Defer execution until a different model and evidence
  are reviewed. Adversarial protection would require stronger isolation.

## D02

**Writer coordination — pending maintainer approval**

- **Current.** Application stop and writer absence remain required.
- **Options and evidence.** Strict exclusion, Cargo cooperation or observed
  use plus bounded disruption. [Cargo locking](alternatives.md#cargo-locking)
  and [E4](experiments.md) do not establish full participation.
- **Recommend.** Keep A binding. Study C only if independent protection of
  reviewed data and names can hold throughout the operation. Reject B alone.
- **Accept.** Ordinary execution stays unavailable and C may be evaluated
  separately under D11. **Reject.** No alternate level of writer risk is
  implicitly accepted. Specify a new threshold before proceeding.

## D03

**Incomplete process visibility — pending maintainer approval**

- **Current.** Quiet and incomplete inventories both leave writer absence
  indeterminate. All five [7a.1 samples](../../performance.md#task-7a1-native-inventory)
  had partial visibility.
- **Options and evidence.** Block gaps, discount independently irrelevant
  gaps, or accept aggregate blind spots. [Current counters](../../../src/qualify/process.rs)
  cannot justify the latter two for this host.
- **Recommend.** Block unavailable, truncated, lost, weak and unlocalized
  evidence. Consider a proved-irrelevant exception only in a later review.
  Preserve the limitations even after a negative screen.
- **Accept.** Current partial inventories do not pass C. **Reject.** A more
  permissive proposal must expose precisely which unseen uses are risked.
  A stricter guarantee leaves A in force.

## D04

**Known active resource use — pending maintainer approval**

- **Current.** Strong use blocks. Only a writable descriptor or established
  shared writable mapping directly contradicts writer absence.
- **Options and evidence.** Veto all use or veto only proven writers.
  [Controlled mappings](../cleanup-qualification.md#task-7a1-complete-native-workflow)
  show ambiguous sharing even with a known shared mapping.
- **Recommend.** Veto all strong use including reads, cwd, unknown access
  and mappings. Weak identity remains an unacceptable gap.
- **Accept.** Some read-only activity prevents progress. **Reject.**
  Allowing readers would require explicit review of disrupted consumers
  and missed writers. No override is created.

## D05

**Identity, membership and provenance — pending maintainer approval**

- **Current.** An exact observed Cargo unit can match metadata and policy
  without establishing all member origins.
- **Options and evidence.** Rely on review and layout, or require independent
  per-member evidence and a fixed manifest. [E5](experiments.md) admitted
  a pre-existing personal file through all four non-process checks.
- **Recommend.** Require [all five additional conditions](admission.md#mandatory-conditions-beyond-todays-report),
  including strong identity, exact names, complete attachments and proof
  of artifact purpose. Reject shared file links initially.
- **Accept.** No ordinary provenance source presently qualifies. Even E4's
  real package has multiple links. **Reject.** A replacement must address
  unrelated data, missing provenance and shared effects explicitly.

## D06

**Final-component and implicit-child races — pending maintainer approval**

- **Current.** No authority to risk an unintended object.
- **Options and evidence.** Accept last-check races, omit directory removal,
  or require continuous containment. [E2 and E3](experiments.md) demonstrate
  unreviewed child loss and wrong-object removal with all tested flags.
- **Recommend.** Reject residual wrong-object and unreviewed-child loss.
  Require evidence preventing both, including moved-parent cases.
- **Accept.** Direct and staged recursive removal remain blocked with the
  inspected primitives. **Reject.** Reopening this choice requires an
  explicit decision about possible permanent loss of unrelated material.
  Accepting build disruption alone is insufficient.

## D07

**Filesystem and ownership — pending maintainer approval**

- **Current.** Device, mount and mode observations have no complete
  user-ownership, ACL or sharing proof.
- **Options and evidence.** Support arbitrary observable storage or restrict
  to verified local, unshared, owner-enforcing APFS. See [native inputs](native-contracts.md#filesystem-and-ownership).
- **Recommend.** Use the [narrow environment](threat-model.md#operating-assumptions-and-how-to-check-them).
  Treat unverified applicable attributes and mutable shared parents as blockers.
- **Accept.** Requires new read-only evidence and excludes many layouts.
  **Reject.** Each additional storage and sharing model needs separate
  qualification before inclusion.

## D08

**Direct removal or staging — pending maintainer approval**

- **Current.** Neither operation exists.
- **Options and evidence.** Direct, exclusive same-volume rename, quarantine
  or deferred purge. [E3](experiments.md) and the [comparison](alternatives.md#staging-and-recovery)
  show that a writer can continue after relocation.
- **Recommend.** Retain direct serial removal as a conditional design
  target only after D05–D07 are met. Reject staging as a coordination fix.
- **Accept.** Avoid persistent relocation state and make no rollback promise.
  **Reject.** Quarantine requires its own operation, authorization, retention,
  recovery and revalidation decisions before any relocation.

## D09

**Cancellation and stopping — pending maintainer approval**

- **Current.** Read-only inspection can collect independent evidence after
  failures. No partial mutation contract exists.
- **Options and evidence.** Skip a failed entry, isolate one unit or stop
  the selection. [E2 and E3](experiments.md) show nontransactional effects.
- **Recommend.** Stop the selection, settle or mark the outstanding result,
  and distinguish [attempts, effects and observations](outcomes.md).
- **Accept.** Some unaffected work remains unattempted. Fresh review is
  required. **Reject.** Continued progress requires a separately proved
  independence rule and revised authorization semantics.

## D10

**Authorization and invalidation — pending maintainer approval**

- **Current.** The [request binding](../../../src/qualify/mod.rs) records
  evidence for one selection. It grants no authority.
- **Options and evidence.** One confirmation per frozen selection or fresh
  separate confirmations per independently prepared unit. Either requires
  post-confirmation checks across the [relevant windows](race-inventory.md).
- **Recommend.** Adopt [one immediate, single-use handoff](authorization.md)
  per frozen selection. Never transfer, persist or silently narrow it.
- **Accept.** Any stale binding means another review. **Reject.** Keep
  confirmation unavailable until a different nontransferable model is approved.

## D11

**Cargo-specific policy amendments — pending maintainer approval**

- **Current.** `rust.target` declares application stop. Planning adds writer
  absence. No existing check can be silently renamed or satisfied by consent.
- **Options and evidence.** Preserve both or replace those two requirements
  only as specified in [C](admission.md#exact-c-amendments-for-discussion).
  [7a.1](../cleanup-qualification.md#task-7a1-complete-native-workflow)
  established the limits of passive observation.
- **Recommend.** Defer amendment. Retain the precise C proposal for review
  after provenance, visibility and containment evidence exists.
- **Accept.** No policy changes now. A later amendment must acknowledge
  possible application interference and review versioned outputs.
  **Reject.** Keep current requirements unless maintainers explicitly
  adopt a replacement in separately reviewed work.

## D12

**Read-only prerequisites — pending maintainer approval**

- **Current.** Single-root equivalence, passive metadata-only registry
  replay and limited metadata constrain coverage.
- **Options and evidence.** Stop research, pursue only context improvements
  or first test the fundamental admission gaps. [E5](experiments.md) and
  [E2](experiments.md) show why context improvements alone cannot suffice.
- **Recommend.** Prioritize the [feasibility gates](implementation-plan.md)
  before independent configuration, root and visibility work. Never bypass
  the classifier or accept incomplete context.
- **Accept.** Produces separately testable read-only tasks with stop
  conditions. **Reject.** Retain current coverage and defer the executor.

## D13

**Executor-only guard exception — pending maintainer approval**

- **Current.** [Clippy](../../../clippy.toml) and [source guards](../../../tests/readonly.rs)
  prohibit production mutation. The platform provider is read-only.
- **Options and evidence.** Keep the blanket prohibition or later review
  individual descriptor-relative calls at a private executor boundary.
  [Native contracts](native-contracts.md) rule out generic recursive helpers.
- **Recommend.** Keep every guard unchanged. Only after all gates pass,
  review an exact allowlist of functions and operations in one private
  Darwin executor module. Require bound parents and single reviewed
  components, no general path entry point, explicit negative guard tests
  for aliases, raw calls and every other product module, and a reviewed
  unsafe inventory if applicable.
- **Accept.** D13 authorizes no exception today. Any future patch needs
  independent review of the exact diff. **Reject.** No production
  executor can ship under the unchanged blanket prohibition.
