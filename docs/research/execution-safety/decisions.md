# Maintainer decision record

[Recommendation](README.md) · [Alternatives](alternatives.md#decision-matrix) · [Sequence](implementation-plan.md)

**All thirteen decisions are pending explicit maintainer approval.**
The recommendations below are independent questions about requirements.
Agreeing to a criterion does not establish that it is met. Record separate
answers for distinct risks within a decision. No answer grants authority
to operate, changes policy, or starts Task 7b. Pending or rejected changes
leave the [read-only contract](../../qualification.md) in force.

**Superseded for manual deletion.** The [manual contract](../../execution.md)
governs interactive removal. Since UX.4 it verifies each branch as removal
reaches it. Unlike the D10 criterion below, it has no whole-selection
preflight after confirmation. A later stop can follow earlier deletions.

Evidence references use [E1–E5](experiments.md) for Task 7a.D,
[7a.1](../cleanup-qualification.md#task-7a1-complete-native-workflow)
for process observations and [E6](applicability.md) for the additional
layout experiments. E6 is portable supporting evidence only.

## D01

**Initial threat model — pending maintainer approval**

- **Current and evidence.** No execution environment is approved. E3
  required only ordinary rename and recreation.
- **Alternatives.** Require hostile-peer resistance, address ordinary
  concurrency on a private workstation, or retain review alone.
- **Recommend.** Use the [ordinary concurrency model](threat-model.md)
  for research. Include accidental changes by users, same-user tools,
  competing cleaners, services and newly launched processes.
- **Blockers and residual.** Refuse shared, privileged, contested or
  unsupported operation. Hostile intent cannot be ruled out. Make no
  adversarial guarantee. Ordinary scope loss remains in scope.
- **Acceptance criteria.** Every property identifies what is checked,
  what is assumed, what can escape and its harm. Ordinary E2/E3
  interleavings must still count as failures.
- **If rejected.** Require separately reviewed isolation or stay read-only.

## D02

**Writer coordination — pending maintainer approval**

- **Current and evidence.** Application stop and writer absence remain
  required. E4 found profile-specific contention, successful writes
  despite an advisory holder and distinct locks after replacement.
- **Alternatives.** A excludes all participants. B coordinates a subset.
  C screens use and tolerates bounded consequences from missed activity.
- **Recommend.** Evaluate C with fresh checks before confirmation,
  after consumption and before later units. Retain per-effect binding
  and purpose controls. Give B no independent admission power.
- **Blockers and residual.** Any known relevant use, competing operation,
  disallowed gap or loss of control stops. Consider failed builds,
  recomputation and interruption of output consumers separately. No
  acceptance of wrong-object loss follows.
- **Acceptance criteria.** Demonstrate hidden and newly started clients,
  scripts, IDEs and nonparticipants against genuine output. Establish why
  even their writes cannot cost unrelated data or expand the reviewed
  effects. Require separate D03, D04, D06 and D11 outcomes.
- **If rejected.** Keep strict coordination. No demonstrated ordinary
  mechanism satisfies it.

## D03

**Incomplete process visibility — pending maintainer approval**

- **Current and evidence.** Silence and gaps leave writer absence
  indeterminate. All five retained 7a.1 intervals were partial. E5 used
  an unavailable observer. Neither supplies per-unit clearance.
- **Alternatives.** Zero gaps, [independently irrelevant gaps](admission.md#which-gaps-can-be-localized),
  or recorded blind spots including denials to possible participants.
- **Recommend.** Allow only demonstrably irrelevant gaps under C. Account
  for each affected resource class and PID lifetime privately. Preserve
  every applicable positive. Discard no denial using UID or a percentage.
- **Blockers and residual.** Missing, malformed or saturated inventory,
  unresolved matches and unlocalized gaps block. Late access and
  unreported resources remain possible even after a complete screen.
  Broad tolerance could miss every relevant writer. Reject it.
- **Acceptance criteria.** Bound and retest enumeration, denial, missing
  regions, FD turnover, PID reuse, process exit, new PIDs, inherited handles
  and cancellation. Show why each exempted gap cannot affect the unit,
  its aliases or parents. Today's aggregate counters cannot do this.
- **If rejected.** Block all gaps. Any broader proposal needs a new
  explicit decision about the harms hidden use can cause.

## D04

**Known active resource use — pending maintainer approval**

- **Current and evidence.** Strong use blocks. 7a.1 saw ambiguous mapping
  access. E1 found busy refusal for files but allowed an open directory.
- **Alternatives.** Veto writers only or veto every known relevant use.
- **Recommend.** Keep the [all-use veto](admission.md#exact-c-amendments-for-discussion).
  Treat only write FDs and proven shared writable mappings as positive
  writer evidence.
- **Blockers and residual.** Include readers, cwd, read and private
  mappings, unknown access and relevant directory FDs. Weak associations
  block as uncertainty. Lost opportunities from harmless readers are
  preferable to interrupting known users.
- **Acceptance criteria.** Every association independently vetoes with
  partial coverage present. No reader is mislabeled a writer. Exclude
  only demonstrably self-owned inspection references.
- **If rejected.** Require an explicit alternative for disrupted readers,
  directory users and ambiguous writes before relaxing anything.

## D05

**Identity, membership and artifact purpose — pending maintainer approval**

- **Current and evidence.** E5 admitted unrelated material through four
  checks. The former research proposal demanded per-member regeneration
  and single links, excluding E4 and all four ordinary E6 layouts.
- **Alternatives.** Compare [five bases for purpose](purpose.md#purpose-and-evidence).
  Separately choose single-link-only or proved internal groups.
- **Recommend.** Decide independently whether dedicated whole-unit use
  and continuity can replace exact reproduction, and whether to consider
  [closed internal groups](purpose.md#internal-link-contract). Retain
  complete strong bindings, typed evidence and exact reviewed membership.
- **Blockers and residual.** Unknown, modified without explanation,
  protected, mixed-purpose, special, externally linked or uncertain
  entries block the unit. Different regenerated bytes and lost disposable
  intermediates may be acceptable. Losing a sole meaningful copy is not.
- **Acceptance criteria.** A production-available evidence source must
  admit a genuine clean unit and reject E5 and the modified, nested,
  unrelated, external and split controls without reading arbitrary
  contents. For links require all *k* bindings, every decrement and
  D06 protection through the final effect. Neither proof exists today.
- **If rejected.** Retain the stricter threshold for the rejected part.
  Show a genuine unit satisfying it before proposing execution.

## D06

**Final component, location and implicit effects — pending maintainer approval**

- **Current and evidence.** E3 removed a closed substitute and used a moved
  parent. E2 lost unseen open and linked children despite all tested flags.
- **Alternatives.** Accept residual loss after checks, prevent each effect
  outside review, or omit directory calls while retaining file risks.
- **Recommend.** Require [effect-time protection](native-contracts.md#per-effect-comparison)
  over affected bindings. Reject permanent loss through substitution,
  relocation and implicit child removal individually. No global host
  freeze is required if an equivalent local constraint is demonstrated.
- **Blockers and residual.** Block unprotected source, ancestor, alias,
  boundary or implicit effects. Accept refusal or partial execution of
  confirmed reviewed effects. Postchecks cannot undo collateral loss.
- **Acceptance criteria.** Require an applicable supported contract and
  independent negative controls for closed replacement, relocated ancestry,
  constant-count alias exchange, mount change and late ordinary, open,
  linked and `._` children. A passing sample alone is insufficient.
- **If rejected.** No loss category is implicitly accepted. Reopen each
  disputed harm explicitly. Omitting directory calls requires D08 review.

## D07

**Filesystem and ownership — pending maintainer approval**

- **Current and evidence.** E1–E3 cover one APFS build. Current metadata
  lacks owner, ACL and file-flag evidence. E5 cannot fill those gaps.
- **Alternatives.** General observable storage, narrowly qualified local
  APFS or an independently isolated environment.
- **Recommend.** Limit research to [private owner-enforcing local APFS](native-contracts.md#deployment-envelope).
  Check relevant parents, rights, volume identity and capabilities afresh.
- **Blockers and residual.** Refuse unverified rights, untrusted mutable
  ancestors, shared or managed stores, unstable mounts and unsupported
  flags. Same-user activity and invisible transitions remain possible.
  Do not substitute environmental trust for D06.
- **Acceptance criteria.** Identify the supported OS and volume combination,
  test positive and denied fields, ACL inheritance, provider status,
  disabled ownership and same-device crossing using controlled or injected
  cases. Mark unestablished exclusions as failures.
- **If rejected.** Qualify any proposed alternative independently before
  admitting it. Never change permissions to achieve eligibility.

## D08

**Operation and granularity — pending maintainer approval**

- **Current and evidence.** No execution exists. E3 preserved a writer
  across relocation. E2 exposes distinct directory effects.
- **Alternatives.** Direct whole-unit removal, staging or retention,
  [entry-only removal](alternatives.md#e--restrict-the-operation-to-entries),
  or continued review.
- **Recommend.** Prefer direct serial whole-unit removal conditionally.
  Keep review today. Decide separately on any future file-only semantics.
  Staging, Trash and durable recovery are outside the initial design.
- **Blockers and residual.** Refuse an incomplete operation contract
  before any effect. Irreversible authorized partial work and unknown
  release could be accepted. Wrong relocation and unseen effects cannot.
- **Acceptance criteria.** Meet D05–D07 for every member including the
  root. Demonstrate that an unsupported directory blocks before file
  dispatch. Require independent policy, selection and residue reporting
  for any file-only alternative.
- **If rejected.** Keep review available. Any recovery design needs new
  authority, retention, collision and failure semantics.

## D09

**Cancellation and stopping — pending maintainer approval**

- **Current and evidence.** Read-only checks can continue independently.
  E3 produced partial progress. E2 complicates effect attribution.
- **Alternatives.** Skip a name, stop a unit or stop the full selection.
- **Recommend.** Stop the selection. Record dispatch, effect and later
  observation independently under [outcomes](outcomes.md).
- **Blockers and residual.** Stop on any contradiction, loss of evidence,
  failed reservation, error or cancellation. A blocked call can outlast
  cancellation. Partial work, lost returns and crash uncertainty remain.
- **Acceptance criteria.** Test every dispatch boundary, cancellation
  in flight, lost result, mixed units, exhausted resources and final
  success followed by late cancellation. Reconcile each reviewed name
  exactly once when a report survives.
- **If rejected.** Continuing requires proof of independent parents,
  links, processes, policy and mount evidence and revised authorization.

## D10

**Authorization and invalidation — pending maintainer approval**

- **Current and evidence.** A qualification request binds observations.
  E5 shows drift after review. E3 shows a path can identify a new object.
- **Alternatives.** One immediate decision per frozen selection or one
  per separately reviewed independent operation.
- **Recommend.** One local [single-use handoff](authorization.md) binding
  scan, plan, request, selection revision, handles, operation, manifest,
  versions, consequences and approved uncertainties.
- **Blockers and residual.** Invalidate on edits, rescan attempts, stale
  evidence, changed scope, cancellation, abandonment or lost session.
  Confirmation cannot prevent a later race. Never persist or retry it.
- **Acceptance criteria.** Reject foreign handles, changed then restored
  selections, copied reports, expired sessions, replay, narrowed scope
  and every second consumption. Require full post-confirmation preflight.
- **If rejected.** No confirmation until another exact model is approved.

## D11

**Cargo-specific policy amendments — pending maintainer approval**

- **Current and evidence.** `rust.target` requires `application-stopped`.
  Planning adds `no-active-writer`. E4 and 7a.1 show why neither follows
  from quiet observation.
- **Alternatives.** Keep both, replace only one with the other still
  binding, or adopt both [prospective C predicates](admission.md#exact-c-amendments-for-discussion).
- **Recommend.** Defer changes. Decide separately on `no-relevant-use-observed`
  for application stop and `writer-screen-completed` for writer absence,
  only for this direct Cargo profile after D02–D07.
- **Blockers and residual.** Preserve every other check. Block active or
  unresolved relevant use and unacceptable gaps. New activity can disrupt
  builds. Neither predicate asserts absence or accepts unintended loss.
- **Acceptance criteria.** Require separate policy, planner, qualification
  and compatibility review with explicit evidence, versioning and negative
  tests for incomplete coverage, unrelated profiles and old reports.
  No re-labeling of current indeterminate values.
- **If rejected.** The corresponding existing condition stays binding.
  One amendment alone leaves ordinary execution unavailable.

## D12

**Read-only prerequisites — pending maintainer approval**

- **Current and evidence.** Original E5 had eight unresolved context cases
  without injected drift or special entries. [7a.R1](README.md#verification-after-7ar1)
  improved configuration replay. E2/E3 and E6 show independent barriers.
- **Alternatives.** Stop, improve context alone or prioritize fundamental
  feasibility with independently useful observer work.
- **Recommend.** Follow the [ordered gates](implementation-plan.md).
  Require context equivalence and evidence of environment, links and
  coverage for any claimed expansion.
- **Blockers and residual.** No guessed registry defaults, missing
  attachments or unqualified native claims. Some ordinary units will stay
  outside coverage. No population estimate is available.
- **Acceptance criteria.** Reproduce controls for applicable configuration,
  conflicting roots, protected evidence, process loss and link drift.
  Require one end-to-end genuine Darwin case with production-available
  evidence and no synthetic clearance before a go decision.
- **If rejected.** Preserve present coverage and defer execution.

## D13

**Executor-only guard exception — pending maintainer approval**

- **Current and evidence.** [Clippy](../../../clippy.toml) and
  [source guards](../../../tests/readonly.rs) enforce read-only behavior.
  E1–E3 expose the limits of even tightly scoped operations.
- **Alternatives.** Preserve the prohibition or later review individual
  calls in a private Darwin executor.
- **Recommend.** Keep all guards unchanged. Require independent review
  of any exact future exception after all other gates.
- **Blockers and residual.** Reject general paths, recursive helpers,
  delegation and unrelated exemptions. Guard review alone leaves native
  risks unresolved. No mutation risk is accepted here.
- **Acceptance criteria.** A separate proposed diff must enumerate bound
  parent and single-component calls, audit any unsafe code, keep providers
  read-only and test guard rejection of aliases, raw calls and every
  other product module. No such diff belongs in this research.
- **If rejected.** The blanket prohibition precludes any production executor.
