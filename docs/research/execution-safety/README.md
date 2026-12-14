# Task 7b.0a — Native deletion feasibility and practical reach

**No operation is ready to implement.** A plain file can be removed in
a controlled example. Whether an ordinary workstation can meet the
proposed checks together remains unproven. The [reviewed 7b.0 proposal](https://github.com/ziflex/sweep/tree/3630425452ea74c02d5a80e417bc1b38b91a4d24/docs/research/execution-safety)
remains the baseline. The verdicts below address feasibility under that
contract. They convey no execution or release authority.

| Question | Verdict | Decisive evidence and next gate |
|---|---|---|
| Can one manual file serve as a feasibility witness? | **CONDITIONAL GO** for continued investigation | [E1](experiments.md#e1--name-removal) demonstrated a guarded closed-file effect. [D06c](native-contracts.md#deployment-correspondence) lacks applicable sibling exclusion and [admission](manual-feasibility.md) lacks a genuine combined pass. Stop short of implementation. Strict effect-time identity still fails E3. |
| Does the current contract establish useful manual cleanup beyond that witness? | **NO-GO** under present restrictions | [Protected locations, missing parent context and the single-mark limit](race-inventory.md#representative-selections) exclude common tasks. Evaluate a bounded same-parent set of ordinary files next, with fresh joint checks and [measured limits](native-contracts.md#scaling-the-operation). |
| Can Sweep remove empty and populated directories as reviewed? | **NO-GO** for both | [E2 and the mechanism review](native-contracts.md#can-another-directory-operation-avoid-e2) leave an unreviewed child at risk even at the last step. Keep directories a V1 objective. Never convert a directory request into file operations. |

**Research status, 2026-12-13.** Source review and in-memory fixtures
completed. [Tart provisioning](manual-feasibility.md#isolation-record)
awaits separate approval. Neither the guest nor a fallback account was
created. No new native companion or admission trial ran. The
[next step](implementation-plan.md#ordered-backlog) is deployment evidence
and isolated read-only admission research. All [decisions](decisions.md)
remain pending. One passing file would settle neither user reach nor D08d.

**Keep intelligent Cargo Review read-only.** No genuine unit has cleared
purpose, link, activity and effect requirements. Cargo is independent of
the manual feasibility test. V1 requires analysis **and** qualified native
deletion. Neither the file proposal nor a passing file trial alone makes
V1 release-ready.

## Proposed contract

1. **Choose** one manual entry or a potential whole Cargo unit. Only the
   user decides the value of ordinary manual contents. Sweep owns the
   [eligibility and protection checks](admission.md#eligibility-matrix)
   in both modes. Recommendation, selection and live inspection grant
   no authority.
2. **Freeze and qualify** the entire operation, including every directory
   member and the root. Show permanent loss, consequences, observed use,
   gaps, [residual risks](race-inventory.md) and possible partial results.
   Refuse confirmation on any unresolved mandatory condition.
3. **Confirm once** locally and immediately [revalidate](authorization.md)
   the complete operation. Use only a verified parent and one stored
   component per call. Proceed serially, children before parents. Stop
   everywhere on the first failure, contradiction, required evidence gap
   or cancellation. Never retry or add a name.
4. **Report** [each attempt, effect and remainder](outcomes.md) separately.
   A matching outcome after a call cannot prove which object the kernel
   removed. No delegation, recovery promise or physical savings claim.

## Maintainer checklist

All [decisions](decisions.md) are **pending**. Record a separate answer
for each lettered choice, including each loss exposure. A checked design
criterion still needs its [qualification evidence](implementation-plan.md#qualification-matrix).
No decision here authorizes implementation, an individual deletion or release.

- [ ] **M01–M03, D05, D08** — approve manual responsibility, scope, reviewed
  membership and operation granularity. Decide file, empty directory,
  populated directory and the release consequence of missing directories separately.
- [ ] **D01–D04** — choose the operating assumptions, known-use veto,
  process gap rules, consumer disruption and loss of newly written data.
- [ ] **D06a–g** — decide replacement, relocation, file companions, implicit
  children, aliases, transient mounts and changed protections **individually**.
- [ ] **D07, D09, D10** — decide deployment limits, unseen sync and export
  risk, stopping rules, partial effects, outcome standard and one-use handoff.
- [ ] **D05, D11** — decide Cargo purpose, links and each activity predicate
  independently if pursuing intelligent execution.
- [ ] **D12, D13** — require positive native evidence and independent
  review of an exact future guard exception. Follow the [ordered backlog](implementation-plan.md).

## Evidence and scope

The 7b.0 proposal was assessed against [integrated main](https://github.com/ziflex/sweep/commit/f66f5182ba6736234152a425879ccd08775b486b)
on 2026-12-13. [PR #13's readiness assessment](https://github.com/ziflex/sweep/blob/1102234502b9dbc9e646bb1444dadca8fcafd355/docs/research/v1-r0/README.md)
assumed execution could wait. The new V1 requirement supersedes that
assumption. Its diagnostics and distribution findings remain separate
release work. The product, [policy](../../policy.md), [planning](../../planning.md),
[qualification](../../qualification.md) and read-only guards are unchanged.

The [7a.D.1 recommendation and decision register](https://github.com/ziflex/sweep/tree/f66f5182ba6736234152a425879ccd08775b486b/docs/research/execution-safety)
assessed Cargo under stronger preservation requirements. Its no-go stands
for that case. The manual proposal changes the responsibility for valuing
reviewed content and explicitly identifies what a practical last check can
miss. The following comparisons and the [workload analysis](race-inventory.md#manual-workloads)
reuse existing evidence. 7b.0a adds separate [portable selections](race-inventory.md#representative-selections)
and [cost measurements](native-contracts.md#scaling-the-operation).
No new deletion or Cargo layout experiment ran.

## What changed since 7a.D

The 7a.D.1 [Linux layout trials](applicability.md#what-relaxing-the-rules-buys)
reached Review for nine of ten projects. Four ordinary layouts and one
pre-review overwrite passed the structure and internal-link screen. None
established execution eligibility. These observations cannot qualify APFS.

The [original proposal](https://github.com/ziflex/sweep/tree/d6aaf35d175f34896dba2f0c82ad439a17b2ada5/docs/research/execution-safety)
and unchanged [E1–E5](experiments.md) remain the evidence baseline.
The original experiments used [ed76d07](https://github.com/ziflex/sweep/commit/ed76d07b2ef1aab261fe421da2df96a64709dd04),
the accepted [PR #8](https://github.com/ziflex/sweep/pull/8) tree
([five checks](https://github.com/ziflex/sweep/actions/runs/48884924354)).
The following table compares 7a.D with the Cargo proposal in 7a.D.1.

| Prior threshold | Revised question for C | Why execution remains unavailable |
|---|---|---|
| Prove individual reproducibility | Is whole-unit scratch purpose established independently and still applicable to every member? | Recognized output, layout and review cannot identify earlier repurposing. |
| Reject all file sharing | Are all links inside this exact unit with protected, predictable decrements? | Ordinary outputs have internal pairs. A split layout crosses scope. No nonfinal expected-count guard was established. |
| Exclude all writers or require zero inventory gaps | Can known use veto while only independently irrelevant gaps and bounded consumer disruption are tolerated? | Current coverage cannot localize denials. Even tolerating every blind spot leaves independent data and identity failures. |
| Control the namespace continuously | Can each effect be constrained locally while purpose and exact remainder stay established? | A moved parent, closed substitute or implicitly removed child can escape the last check. |

## Why a quiet build is insufficient

| Question | Evidence and conclusion |
|---|---|
| Can every member be regenerated? | [E5](experiments.md#e5--qualification-coverage) found that a pre-existing unrelated file passed all four non-process checks in a recognized unit. Typed markers and complete observation do not establish provenance. |
| Can Sweep exclude active and future writers? | [7a.1](../cleanup-qualification.md#task-7a1-complete-native-workflow) detected known use but could not establish shutdown. [E4](experiments.md#e4--cargo-contention) found profile-specific contention. Whole-directory Cargo cleanup can skip the locks. |
| Can the kernel restrict deletion to a previously checked object? | [E1–E3](experiments.md) found effective busy and link-count controls. A closed replacement still disappeared with all four flags. An open directory FD also remained usable after relocation. |
| Does an empty listing constrain directory removal? | On this APFS build, ordinary late content stopped removal. A newly added one-byte `._late` file disappeared along with its directory. Even a held FD and a surviving hard link failed to protect the corresponding child names. See [the AppleDouble case](native-contracts.md#directory-removal). |
| Would a narrower policy be usable? | In the original E5 run, 15 of 17 designed cases reached inspection and only three passed the four non-process checks. One of those included unrelated data. Even the small Cargo fixture had multiply linked files. Population prevalence remains unknown. |

The last two namespace failures are independent. A compare-and-remove
primitive for a final name alone would still leave the directory's
implicit child effects to address. A user's willingness to rerun a build
does not answer either question.

## Verification after 7a.R1

The [original fixtures](https://github.com/ziflex/sweep/tree/980ec94902134ff4c0736e792eb406194fb30fad/tests)
reproduce the historical methods in [E1–E5](experiments.md) and
[E6](applicability.md). The current fixtures use the
[7a.R1 registry contract](../../qualification.md#registry-comparison).
The results below are separate from those measurements.

On Darwin, each scenario now runs in a child with its own synthetic
home. The supervisor in [E5](experiments.md#reproduction-and-isolation)
ran 17 cases and 15 reached inspection. Seven passed all four non-process
checks, including the unrelated file. Stable npm, Go and combined settings
now matched. A user Homebrew file also matched. Its winning key keeps
both passes away from host configuration, so this case replaces the
historical default Homebrew lookup and does not retest it.

Tool provenance remained incomplete. Environment drift blocked the unit
and required a new plan. All three multiple-root cases had equivalent
registries and still lacked sufficient policy context. Neither process
requirement was satisfied in any inspected case.

The E6 reader compiled for Linux x86-64. The Docker environment exposed
additional network interfaces, so the isolation check stopped the run
before any layout trials. A separate temporary macOS test exercised
the reader on one synthetic target. The equivalent and missing registry
controls, injected process associations and metadata changes passed.
The ten-layout results remain historical.

## Verification after 7a.R2

A separate Darwin run used the [same supervisor and isolation](experiments.md#reproduction-and-isolation)
with `--e5-only` following the test executable argument. It ran all 17
E5 scenarios. Of the 15 reaching inspection, ten satisfied the four
non-process checks. In particular, the two materialized trees, covered
request and duplicate request each retained one candidate and matched both
the registry and root context. The fixture asserts the scanner relationships
and each requirement independently. Both process checks remained
indeterminate for all 15 under the unavailable observer. No unit satisfied
all six. The other two cases still had no request.

These results update the current controls only. The earlier tables,
the E6 isolation requirement and all pending decisions remain unchanged.
No E6 rerun or execution experiment was part of R2. See the
[scope and limitations](../multi-root-qualification.md).

## Verification after 7a.R2a

[Changing root bindings](../multi-root-qualification.md#changing-root-bindings-7ar2a)
can expose a protected child through only one spelling or a mount in only
one round. Integrated qualification retains both kinds of contradiction,
including during incomplete replay. These are portable controls. They
neither simulate atomic observation nor repeat E5.

## Reading guide

| Review question | Document |
|---|---|
| What is in scope and which assumptions are checkable? | [Threat and failure model](threat-model.md) |
| What do the alternatives buy? | [Coordination, precedents and decision matrix](alternatives.md) |
| Which guarantees exist at the OS boundary? | [Native contracts](native-contracts.md) and [race inventory](race-inventory.md) |
| What did 7b.0a actually test? | [Admission and isolation record](manual-feasibility.md) · [Workloads](race-inventory.md#representative-selections) · [Measurements and projections](native-contracts.md#scaling-the-operation) |
| Which entries qualify by mode? | [Eligibility matrix](admission.md#eligibility-matrix) · [Cargo purpose and internal links](purpose.md) |
| Which transitions need fresh evidence? | [Authorization](authorization.md) and [partial outcomes](outcomes.md) |
| How can the observations be reproduced? | [Darwin E1–E5](experiments.md) · [Cargo layouts and controls E6](applicability.md) |
| What needs approval and what could follow? | [Decision record](decisions.md) and [implementation sequence](implementation-plan.md) |

Evidence follows [the repository's status definitions](../sources.md).
Pinned source links support behavior for those revisions. Official manuals
describe interfaces. E1–E6 report observations within the stated fixture
limits. E6 separates injected assumptions from measured layout. Proposed
requirements and comparisons are engineering judgments. No observation
upgrades the accepted policy evidence.
