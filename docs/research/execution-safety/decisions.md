# Maintainer decision record

[Approval checklist](README.md#maintainer-checklist) · [Risk matrix](race-inventory.md) · [Qualification](implementation-plan.md)

**All D01–D13, M01–M03 and their individual sub-decisions are pending
explicit maintainer approval.** These are recommendations. Record approval
or rejection separately for each letter, scope and harm. Silence keeps
the affected operation unavailable. Rejection of one exposure cannot be
overridden by accepting another. Approval never supplies missing evidence,
user consent or authority to develop an executor.

[7a.D.1](https://github.com/ziflex/sweep/blob/f66f5182ba6736234152a425879ccd08775b486b/docs/research/execution-safety/decisions.md)
asked whether a whole Cargo unit could meet stronger guarantees. This
revision separates that question from manual deletion. Evidence labels
refer to [E1–E5](experiments.md), [E6](applicability.md), [7a.1](../cleanup-qualification.md#task-7a1-complete-native-workflow)
and [R1 through R2a](README.md#verification-after-7ar1). Implementation
tests below are future obligations. Dependencies identify which other
answers a proposal needs to operate.

## Task 7b.0a disposition

**All choices remain pending**, including every lettered part. Research
approval concerns how to investigate a risk. It cannot accept that risk
for users. The [7b.0 register](https://github.com/ziflex/sweep/blob/3630425452ea74c02d5a80e417bc1b38b91a4d24/docs/research/execution-safety/decisions.md)
remains the historical proposal.

| Decisions | New evidence and question still requiring a maintainer |
|---|---|
| M01–M03, D05a, D08a | [Narrow-root controls](race-inventory.md#representative-selections) rule out leaf-only admission. Decide the manual boundary and explicit membership. A later same-parent batch needs its own scope decision. |
| D01–D04, D07 | [Observation gaps](manual-feasibility.md) prevent a combined positive. Decide the deployment assumptions, consumer and edit losses and any precisely described blind spots separately. |
| D06a–g | Keep each harm separate. D06c lacks applicable exclusion. D06d has an observed counterexample. Neither is addressed by tolerating process gaps. |
| D08b–d, D09–D10 | Keep directories a V1 objective. Decide any release consequence explicitly. A batch would also need one-use handoff, partial-effect consent and a result standard for every step. |
| D05b–c, D11a–b | Keep Cargo requirements and link controls. A manual workload supplies no evidence of producer continuity or writer absence. |
| D12–D13 | Decide evidence sufficiency before any separately proposed guard exception. Guest observations cannot qualify a physical installation alone. |

## M01

**Who values the contents?** Today [policy](../../policy.md#resolution)
leaves unclassified entries unknown. E5 and E6 show why a recognizable
location cannot establish authorship.

- **Choice.** Requiring regenerability for every selection would exclude
  ordinary personal files. Let the manual user decide the value of the
  exact reviewed contents, including a sole copy. Keep independent purpose
  evidence for Cargo. Neither mode can waive a protection.
- **Evidence and consequence.** Show an explicitly chosen ordinary file
  can reach review without a label and a protected file cannot. Show the
  same personal material defeats an intelligent recommendation. Requires
  M02 and D10. Rejection leaves no general manual scope.

## M02

**Which unknowns are acceptable?** The [assessor](../../../src/policy/resolve.rs)
can report no classification, unknown policy, competing evidence or a
known enclosing unit. Treating every unsupported result alike either
blocks all ordinary files or loses independent restrictions.

- **Choice.** Adopt the [manual boundary](admission.md#manual-review).
  Only uncertainty about ordinary contents can rest with the user.
  Preserve every applicable protection and block unresolved artifact
  obligations. No automatic transfer from rejected Cargo Review.
- **Evidence and consequence.** Compare full and scoped assessments for
  ordinary files, protected descendants, contextual locations, narrower
  roots, companions and nested units. An unregistered use may still be
  missed. Require M01, D05a and D07. Rejection holds manual admission
  until another bounded rule is reviewed. Cargo stays unchanged.

## M03

**How is manual scope selected?** Explorer [storage selection](../../architecture.md#selection-identity)
can survive a rescan. [Cargo handles](../../planning.md#identity-and-review-selection)
belong to one plan. Neither grants authority.

- **Choice.** Require a fresh explicit review of one marked node in the
  owning scan instead of implicitly converting selected rows or accepting
  typed paths. Freeze revision and exact membership. Cargo retains its own
  handle. A user can still misread a hidden or unusually named member.
- **Evidence and consequence.** Verify escaped, distinguishable names,
  all members despite filters, rejected overlap, foreign IDs and rescan
  invalidation under D08 and D10. Rejection requires a different reviewed
  manual interaction before offering deletion.

## D01

**Threat model.** E3 required ordinary replacement and relocation. Compare
continuous control against [ordinary concurrency](threat-model.md#actors-and-failures).

- **Choice.** For both modes target a private, unprivileged workstation.
  Include concurrent editors, cleaners, services and new launches. Refuse
  observed contention or manipulation. Exclude hostile peers and privileged
  interference from the claim. Their absence cannot be verified.
- **Evidence and consequence.** Challenge ordinary operations with
  deterministic changes and enforce D07. Require each D06 answer even on
  a private machine. If rejected, require qualified isolation. No ordinary
  deployment has demonstrated it.

## D02

**Activity and its consequences.** Cargo currently requires application
stop and writer absence. E4's advisory locks missed nonparticipants and
other profiles. Compare strict exclusion with bounded observation.

- **D02a.** Propose accepting possible interruption of an unseen or later
  consumer of an authorized manual object. For Cargo separately consider
  failed builds, lost disposable progress and expensive recomputation only
  once purpose is established. A rebuild may fail.
- **D02b.** A new writer may update the **same** file and close before
  removal. For practical manual deletion explicitly decide whether to bear
  permanent loss of such unseen edits. Propose tolerating this only for
  the explicitly reviewed single file under that separate decision. Decline that exposure for
  intelligent cleanup of material with unestablished purpose. Neither
  choice covers a replacement.
- **Evidence and consequence.** Under D01, D03 and D04 test held, newly
  opened, closed-after-edit and mapped clients. Require drift stops and
  truthful limitations. Cargo also needs D05b and D11. Rejecting either
  exposure requires independent exclusion of that harm or blocks the
  affected mode.

## D03

**Process visibility.** All five [7a.1 samples](../../performance.md#task-7a1-native-inventory)
were partial. Even complete sampling cannot cover future activity.

- **D03a.** Require the [bounded resource screen](admission.md#activity-for-manual-review)
  in either mode. Reject missing inventory, saturation, malformed data,
  unsupported classes and unresolved associations. Prefer this over
  treating quiet results, percentages or a busy flag as clearance.
- **D03b.** Compare zero gaps, independently excluded associations and
  [recorded blind spots](admission.md#activity-for-manual-review).
  Even with zero observed matches, a denied query can conceal a match.
  Tolerating these manual gaps needs D02 and D06 answers. It could conceal every
  relevant client.
  For Cargo retain strict predicates, with only proven irrelevance worth
  considering under D11.
- **Evidence and consequence.** Capture bounded per-class reasons and
  independently test denials, churn, PID reuse, lost positives, interrupted
  collection and a passing real screen. Today's counters cannot decide
  this. Requires D04. Rejecting D03a blocks both modes. Rejecting D03b
  keeps applicable gaps blocking, with no ordinary pass demonstrated.

## D04

**Known relevant use.** E1 refused some busy files but allowed an open
directory. 7a.1 detected six active fixtures including ambiguous sharing.

- **Choice.** Prefer vetoing all known relevant use to vetoing writers
  alone. Include readers, cwd, directory handles, private and ambiguous
  mappings. Attribute writing only to a write descriptor or established
  shared writable mapping. Weak or unstable matches block as uncertainty.
  Exempt only proven inspection references. False refusals are possible.
- **Evidence and consequence.** For both modes require each positive to
  survive unrelated gaps and diagnostic saturation. Test self-reference
  accounting, external aliases and competing sessions under D03. Rejection
  leaves no compliant screen. Manual intent cannot relax this veto.

## D05

**Identity, purpose and links.** E5 admitted personal material through
four non-process checks. E6's overwritten output passed the same structural
screen as four ordinary layouts. A single-link filter excluded all four.

- **D05a.** Keep exact [shared evidence](admission.md#shared-evidence)
  and frozen membership for both modes. Reject live expansion or path
  fallback. Test every dependency and weak field against D07 and D12.
  Strong metadata still cannot establish equal bytes. Rejection blocks both.
- **D05b.** For Cargo prefer independent [whole-unit purpose and continuity](purpose.md#candidate-rule)
  over per-member reproducibility or layout alone. Require a production
  source that distinguishes genuine output from the E5 personal file,
  E6 overwrite, split, script products and nested project. No such source
  is established. Rejection retains the stronger threshold. M01 handles
  ordinary manual contents independently.
- **D05c.** Start manual work with one link per file. Defer closed groups
  in both modes until exact sets, protected nonfinal counts, each survivor
  and the last guard pass [link controls](purpose.md#internal-link-contract)
  under D06e. Reject external and cross-unit groups. If declined, keep
  single-link-only even where it excludes real Cargo builds.

## D06

**Effects after the last check.** E1–E3 defeat an atomic identity claim.
The [risk matrix](race-inventory.md#effects-and-limits) records conditions,
limits and consequences. The strict alternative for **each** row is a
supported effect-time constraint. If the proposed residual is rejected or
unapproved, require that constraint or exclude every affected operation.
Postchecks cannot repair loss.

The single-file proposal would require separate, explicit acceptance of
each listed remaining exposure. Treat unintended loss as a possible
product-blocking harm even when a user accepts ordinary interruption.
Do not transfer any manual acceptance to trees or to Cargo. For Cargo
retain the [strict preservation threshold](native-contracts.md#strict-preservation).
All rows depend on D01, D05a, D07 and D09.

| Decision | Practical recommendation and residual | Evidence needed and consequence if unmet |
|---|---|---|
| D06a · Final name | Consider manual single-file operation with immediate identity and spelling checks plus required guards. A closed substitute can still be lost permanently. | Demonstrate early drift veto and model undetected loss using the [E3 variant](outcomes.md#what-the-record-must-distinguish). Otherwise no file removal or tree containing files. |
| D06b · Location | Retain and rewalk every parent. Separately decide whether to accept acting in a relocated directory, potentially outside review. | Check moved, recreated and aliased parents at every edge. If original reachability must persist through the call, hold all operations. |
| D06c · File companion | Require qualified exclusion of implicit sibling removal. Recommend against accepting loss of an adjacent file. | Require build-specific source or contract and sibling controls under [deployment correspondence](native-contracts.md#deployment-correspondence). Hold files and affected trees pending both. Check sibling effects of directory operations independently. |
| D06d · Implicit child | Reject the E2 exposure by default, even for empty directories. Explicit acceptance would include losing unseen open or linked personal data. | Establish applicable prevention or reopen that harm independently. Otherwise withhold **all** directory removal, including whole Cargo. |
| D06e · Aliases | For a single name consider residual transient alias activity despite required unique refusal. An unexpected surviving copy or an alias write can escape detection. Reject nonfinal link exposure. | Verify actual sets, count drift, constant-count exchange and supported guards. Require D02b for edits. Otherwise withhold the affected file or group. |
| D06f · Mounts | Consider only undetected transient change after stable checks on qualified local storage. Reachability or protection can change beneath the reviewed path. | Test both rounds, alias scopes and disappearing same-device boundaries. If continuous stability is required, withhold deployment pending proof. |
| D06g · Protection | Consider only an unseen transition after complete owner, ACL, policy and registry checks. Newly protected data could be lost. Never waive a discovered restriction. | Test every changed field and a late transition with unchanged object identity. Without acceptance or a guard, no affected operation. |

## D07

**Where can Sweep act?** E1–E3 cover one APFS build. Current
[metadata](../../../src/platform/mod.rs) lacks UID, ACL and file flags.

- **D07a.** Require the [private owner and rights checks](native-contracts.md#deployment-envelope)
  in both modes. Reject unknown or shared effective rights, including
  inherited grants on mutable parents. Ownership cannot exclude same-user
  activity. Verify granted, denied, missing, changed and ignored ownership
  cases. No permission repair.
- **D07b.** Qualify exact macOS arm64 builds, writable local APFS volume
  capabilities, enabled ownership and known storage context. Reject remote,
  removable, managed, sync, shared, dataless or unresolved storage. Require
  affirmative supported observations for the [bounded checks](admission.md#deployment-checks).
  Test each restriction and unsupported flag separately.
- **D07c.** Private storage is also an operating assumption. For the
  single manual file only, propose separately accepting that an unreported
  sync client or export could already exist despite passing D07a–b. Loss
  could propagate to other machines or users. Never generalize that
  acceptance to directories or Cargo. Require a known-service veto control
  and a model of undisclosed sharing. If rejected, require independent
  exclusion, which is currently unestablished. D06g concerns later changes.
- **Consequence.** Prefer this envelope to general observable storage.
  D01 and D06 still apply. Rejecting D07a or D07b requires independent
  qualification of an alternative environment before either mode can run.

## D08

**Operation.** Prefer direct serial removal of one reviewed root. Avoid
a second namespace and its own relocation risks. No staging, delayed
work, recursive helper or fallback to a passing subset.

- **D08a.** Use a single ordinary manual file as first witness. Require
  applicable [production decisions](implementation-plan.md#ordered-backlog)
  for a product operation and demonstrate E1's successful case within the
  complete [native scenario](implementation-plan.md#qualification-matrix).
  This minimum witness sets no release scope or permanent one-file limit.
- **D08b.** Hold an empty directory for independent D06d resolution and
  a real positive with unchanged neighbors. A late child can be more
  valuable than the entire reviewed directory. Rejection also holds D08c.
- **D08c.** Aim for complete bounded postorder under D08b and D09, with
  every member and the root qualified before starting. Prove a nested
  positive and partial interruption. Rejection means no populated manual
  tree or whole Cargo execution. Cargo additionally needs D05b and D11.
- **D08d.** If directory work remains blocked, ask explicitly whether to
  limit V1 to qualified manual files or delay release. Recommend retaining
  the directory goal pending that answer. Without an explicit narrower
  scope decision a file pass cannot close release readiness.

## D09

**Stop and account.** E3 left a second entry after cancellation. E2 can
produce more than one effect in a call.

- **D09a.** Stop the entire request on cancellation, contradiction, required
  evidence loss or failure. Prefer this to skips or per-unit continuation.
  Require explicit acceptance of irreversible partial **reviewed** effects
  in both modes. Rejecting partial progress blocks multi-effect operations.
- **D09b.** For practical manual work permit a successful call with a verified
  expected delta to count as [observed completion](outcomes.md#what-the-record-must-distinguish)
  only under separately approved exposure. Preserve the limit on identity
  attribution. Require confirmed effects for the strict Cargo alternative.
  Rejecting observed completion requires stronger evidence even for a file.
- **Evidence and consequence.** Under D06 and D10 test every dispatch edge,
  lost result, ambiguous error, discrepancy, resource limit and late cancel.
  A crash may leave no report. If the stop rule is rejected, withhold
  execution pending an independently justified alternative.

## D10

**Authorization.** Inspection binds an interval. E3 and E5 show why
historic observations cannot confer durable authority.

- **Choice.** Require [one immediate local handoff](authorization.md)
  per exact operation in either mode. Prefer it to per-entry prompts
  within a tree or a reusable grant. Bind mode, session, identities,
  revision, dependencies, consequences and residuals. Fresh preflight
  still cannot freeze later activity.
- **Evidence and consequence.** Under M03 or Cargo plan binding, D08 and
  D09 reject stale, foreign, copied, restored, expired and twice-consumed
  grants. Lose the session or handoff and require a new attempt. Rejection
  leaves neither mode with a confirmation contract.

## D11

**Cargo policy.** [Policy](../../../src/policy/table.rs) requires
`application-stopped`. [Planning](../../../src/plan/mod.rs) adds
`no-active-writer`. E4 and 7a.1 cannot establish either from silence.

- **D11a.** Retain application stop. Defer replacing it with
  `no-relevant-use-observed`. Even a complete screen could miss a launcher.
- **D11b.** Retain writer absence. Defer replacing it with
  `writer-screen-completed`. A later client could lose data or break a build.
- **Evidence and consequence.** Revisit each [alternative C predicate](admission.md#exact-c-amendments-for-discussion)
  only after D02–D07 with genuine layouts, negative controls, independent
  policy, planner, qualifier and compatibility review, and versioned
  evidence. Rejecting either amendment keeps its current requirement.
  One change alone leaves Cargo blocked. Neither changes manual semantics.

## D12

**Evidence before progression.** [R1, R2 and R2a](README.md#verification-after-7ar1)
improved replay. E5 still has zero all-six successes. Manual cases have
no production observer contract yet.

- **Choice.** Prefer [bounded, mode-specific gates](implementation-plan.md)
  to repeating the Cargo campaign or waiting on every ecosystem. Require
  production-available evidence for the manual witness. Hold Cargo to
  its own genuine positive. A fixture-only clearance could mask universal
  refusal on a workstation.
- **Evidence and consequence.** Require differential replay, deployment
  checks, activity and cost bounds, pure outcomes and a native witness
  under D01–D10. Add D11 for Cargo. If declined, neither mode advances
  on synthetic clearance alone.

## D13

**Mutation exception.** [Clippy](../../../clippy.toml) and the
[source checks](../../../tests/readonly.rs) prohibit product mutation.

- **Choice.** Preserve both. Only after the applicable design and
  pre-implementation evidence in D12, independently review a separate
  [exact exception](authorization.md#executor-boundary) for a private
  Darwin adapter. Reject a general path API, module-wide exemption or
  delegation. Even a narrow exception can be misused by another caller.
- **Evidence and consequence.** Audit ownership, call sites, flags,
  dependencies, unsafe inventory and rejection tests. Require separate
  implementation authority. Native product and packaged acceptance follow
  that review. Rejection keeps both production modes read-only and blocks
  the deletion requirement for V1.
