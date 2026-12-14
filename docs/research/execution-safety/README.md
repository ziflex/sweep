# Task 7a.D.1 — Practical native execution contract

**Historical recommendation.** The [7b.R1 manual contract](../../execution.md)
supersedes these proposals for manual deletion. The native observations
and Cargo-specific questions below retain their original scope.

The recommendation at the time was to keep Sweep read-only and defer 7b. Direct serial removal
remains the preferred operation if it can be qualified. No tested
contract admits a genuine whole Cargo unit on an ordinary Mac with the
proposed protection against unrelated loss. All [D01–D13](decisions.md)
remain pending explicit maintainer approval.

In the [new Cargo trials](applicability.md#what-relaxing-the-rules-buys),
nine of ten fixtures reached review. Allowing internal hard links instead
of requiring single links let four ordinary layouts pass a preliminary
screen for structure and sharing. A pre-review overwrite of a generated
file passed too. None established execution eligibility. These Linux
layout observations supplement the original Darwin trials. They cannot
qualify APFS.

## What changed since 7a.D

The [original proposal](https://github.com/ziflex/sweep/tree/d6aaf35d175f34896dba2f0c82ad439a17b2ada5/docs/research/execution-safety)
and unchanged [E1–E5](experiments.md) remain the evidence baseline.
The original experiments used [ed76d07](https://github.com/ziflex/sweep/commit/ed76d07b2ef1aab261fe421da2df96a64709dd04),
the accepted [PR #8](https://github.com/ziflex/sweep/pull/8) tree
([five checks](https://github.com/ziflex/sweep/actions/runs/48884924354)).
The following revisions supersede **research recommendations only**.
[Policy](../../policy.md), [planning](../../planning.md) and
[qualification](../../qualification.md) remain authoritative.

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

## Proposed direction

Bound the **consequences** of concurrency. A failed build, lost disposable
intermediates and an interrupted consumer are separate decisions. None
covers an unintended object or an irreplaceable edit. A shorter race
window cannot quantify either probability or maximum harm.

Retain exact frozen review, one immediate authorization, fresh evidence,
serial child-before-parent operation and a whole-selection stop. A known
blocker precludes confirmation. No delegated cleanup, automatic fallback,
staging, recovery promise or guaranteed space release. Keeping directories
would change the unit and still leave file replacement exposed.

Reconsider only on new evidence for dedicated purpose and effect-time
protection, followed by a real passing Darwin example. Registry replay
improves review but cannot resolve those blockers.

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

## Reading guide

| Review question | Document |
|---|---|
| What is in scope and which assumptions are checkable? | [Threat and failure model](threat-model.md) |
| What do the alternatives buy? | [Coordination, precedents and decision matrix](alternatives.md) |
| Which guarantees exist at the OS boundary? | [Native contracts](native-contracts.md) and [race inventory](race-inventory.md) |
| What evidence would admission require? | [Unit purpose and internal links](purpose.md) · [Admission and replay limits](admission.md) |
| Which transitions need fresh evidence? | [Authorization](authorization.md) and [partial outcomes](outcomes.md) |
| How can the observations be reproduced? | [Darwin E1–E5](experiments.md) · [Cargo layouts and controls E6](applicability.md) |
| What needs approval and what could follow? | [Decision record](decisions.md) and [implementation sequence](implementation-plan.md) |

Evidence follows [the repository's status definitions](../sources.md).
Pinned source links support behavior for those revisions. Official manuals
describe interfaces. E1–E6 report observations within the stated fixture
limits. E6 separates injected assumptions from measured layout. Proposed
requirements and comparisons are engineering judgments. No observation
upgrades the accepted policy evidence.
