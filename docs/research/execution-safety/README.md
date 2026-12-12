# Task 7a.D — Native execution safety

**Recommendation — keep Sweep read-only. Do not start Task 7b.**
The first Cargo profile can identify output for review and check
correspondence during an interval. No investigated approach establishes
that removal would affect only the reviewed, reproducible material on an
ordinary developer Mac. All [D01–D13](decisions.md) remain pending.

The baseline is [main at ed76d07](https://github.com/ziflex/sweep/commit/ed76d07b2ef1aab261fe421da2df96a64709dd04).
Its tree matches [PR #8](https://github.com/ziflex/sweep/pull/8) head
`ffaa8625ca38cdedeba58330f37f31d6bbf7937d`. All five [accepted checks](https://github.com/ziflex/sweep/actions/runs/48884924354)
passed. [Policy](../../policy.md), [planning](../../planning.md) and
[live qualification](../../qualification.md) remain authoritative.
This bundle changes none of them.

## Why a quiet build is insufficient

| Question | Evidence and conclusion |
|---|---|
| Can every member be regenerated? | [E5](experiments.md#e5--qualification-coverage) found that a pre-existing unrelated file passed all four non-process checks in a recognized unit. Typed markers and complete observation do not establish provenance. |
| Can Sweep exclude active and future writers? | [7a.1](../cleanup-qualification.md#task-7a1-complete-native-workflow) detected known use but could not establish shutdown. [E4](experiments.md#e4--cargo-contention) found profile-specific contention. Whole-directory Cargo cleanup can skip the locks. |
| Can the kernel restrict deletion to a previously checked object? | [E1–E3](experiments.md) found effective busy and link-count controls. A closed replacement still disappeared with all four flags. An open directory FD also remained usable after relocation. |
| Does an empty listing constrain directory removal? | On this APFS build, ordinary late content stopped removal. A newly added one-byte `._late` file disappeared along with its directory. Even a held FD and a surviving hard link failed to protect the corresponding child names. See [the AppleDouble case](native-contracts.md#directory-removal). |
| Would a narrower policy be usable? | In 17 designed cases, 15 reached inspection and only three passed the four non-process checks. One of those included unrelated data. Even the small Cargo fixture had multiply linked files. Population prevalence remains unknown. |

The last two namespace failures are independent. A compare-and-remove
primitive for a final name alone would still leave the directory's
implicit child effects to address. A user's willingness to rerun a build
does not answer either question.

## Proposed direction

Keep strict exclusion as the binding default. Investigate a narrower
**Cargo-only bounded disruption contract** only behind independent proof
of member purpose and continuous control of the reviewed namespace.
If those proofs become available, prefer a serial, direct operation bound
to an exact manifest, with a single immediate authorization, fresh
preflight, per-step checks, stop across the full selection and explicit
partial outcomes. A Cargo lock, a quiet inventory, staging and a final
user prompt each fail as substitutes for the missing proofs.

No executor, mutation interface, policy amendment or exception is granted.
If the feasibility work cannot meet the requirements, the useful product
remains review and qualification. No automatic transition to execution.

## Reading guide

| Review question | Document |
|---|---|
| What is in scope and which assumptions are checkable? | [Threat and failure model](threat-model.md) |
| What do the alternatives buy? | [Coordination, precedents and decision matrix](alternatives.md) |
| Which guarantees exist at the OS boundary? | [Native contracts](native-contracts.md) and [race inventory](race-inventory.md) |
| What evidence would admission require? | [Admission and replay limits](admission.md) |
| Which transitions need fresh evidence? | [Authorization](authorization.md) and [partial outcomes](outcomes.md) |
| How can the observations be reproduced? | [Experiments, negative controls and limitations](experiments.md) |
| What needs approval and what could follow? | [Decision record](decisions.md) and [implementation sequence](implementation-plan.md) |

Evidence follows [the repository's status definitions](../sources.md).
Pinned source links support behavior for those revisions. Official manuals
describe interfaces. E1–E5 are experimentally observed within the stated
fixture limits. Proposed requirements and comparisons are engineering
judgments. No observation upgrades the accepted policy evidence.
