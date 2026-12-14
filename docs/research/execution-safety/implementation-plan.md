# Evidence gates and implementation backlog

[Recommendation](README.md) · [Pending decisions](decisions.md) · [Executor boundary](authorization.md#executor-boundary)

## Ordered backlog

1. **Close the evidence gaps first.** The [7b.0a findings](README.md)
   leave two independent tracks. Seek applicable build or supported
   contract evidence for [D06c](native-contracts.md#deployment-correspondence).
   Separately authorize [Tart provisioning and isolation verification](manual-feasibility.md#isolation-record),
   then the bounded [read-only admission study](manual-feasibility.md#read-only-admission-protocol).
   That study can identify independent blockers even if D06c stays open.
   Require separate approval for the paired destructive API controls.
   Stop the affected track on inadequate isolation, semantics or observations.
   No production risk acceptance is required to investigate.
2. **Review the evidence and decide the file contract.** Require applicable
   companion exclusion, matched controls and a combined admission using
   production-available evidence over the same review and revalidation
   intervals. Neither interval is an atomic snapshot.
   Requalify any physical deployment independently. Decide M01–M03, D01–D04,
   D05a and D05c's single-link scope, D06a–c and e–g, D07a–c, D08a, D09–D10
   and D12 for one file. Rejection of a necessary exposure without an
   alternative stops the file track. Obtain separate engineering approval.
3. **Implement read-only preparation and pure transitions first.** Qualify
   the single-file review without changing Cargo requests. Exercise P1–P4
   below, then show a genuine native admission with no invented evidence.
   Set measured descriptor, time, depth, entry and memory limits. Validate
   refusal at the limits before scheduling an executor.
4. **Review D13 independently.** Require the exact proposed exception,
   call graph, negative guard tests and explicit implementation approval.
   Only then build the serial single-file adapter and complete N1–N4 on
   the approved deployment. An ordinary positive with untouched controls
   is the minimum witness. A synthetic pass or clean refusal cannot replace it.
5. **Integrate explicit interaction.** Require U1–U2 and a packaged A1
   witness for each offered operation. Preserve analysis as the default,
   existing CLI and JSON semantics, terminal ownership and all CI gates.
6. **Assess wider manual reach separately.** The [same-parent proposal](race-inventory.md#smallest-useful-extension)
   needs a new scope review, independent protection and interference checks,
   measured bounds, initial veto and partial-stop controls. Include one
   changed sibling and one interrupted batch. A single-file result cannot
   establish these properties.
7. **Decide directory scope.** Resolve D06d and D08b before empty
   directories. Revisit all per-effect exposures for trees. Require D08c,
   N5–N6, partial results and measured cost bounds before populated trees.
   If either capability fails, return D08d to maintainers. Do not equate
   file feasibility with release readiness. Requalify the final packaged
   scope alongside [V1.R0's other gates](https://github.com/ziflex/sweep/blob/1102234502b9dbc9e646bb1444dadca8fcafd355/docs/research/v1-r0/README.md).
8. **Independent Cargo track.** Reopen D05b–c and D11 only with new
   applicable evidence. Require directory gates, C1 and separate policy,
   qualification, compatibility and user-interface review. Otherwise
   retain today's read-only Review. No dependency from manual feasibility.

## Focused evidence

These are bounded questions left by E1–E6. No rerun of an equivalent flag,
lock or layout survey is needed.

| Question | Smallest materially different check | Stop condition |
|---|---|---|
| Can an ordinary file be removed without implicit sibling effects? | On one proposed arm64 macOS/APFS build verify [native handling](native-contracts.md#file-companion-check), volume capability validity and documented behavior. In an isolated research fixture compare a plain closed file with an otherwise identical file beside an ordinary `._<name>` sentinel. Independently census both parents and sentinel identities before and after the guarded file call. This isolated API control probes a file sibling. Product admission must refuse an observed unreviewed companion before dispatch. | A missing capability, unsupported semantics, unexplained delta or missing deployment correspondence blocks file admission under D06c. Sentinel survival alone cannot prove a contract. Never introduce a sidecar to a user directory. |
| Can D07 and the manual screen pass together? | One bounded read-only pass before and after simulated confirmation in a disposable local account home with native owner, ACL, flags, provider, registry, volume and process observations. Pair with a held writer and a controlled denied resource. Record class gaps, actual vetoes and timings. | Require one real eligible case and both controls evaluated under the stated rules. Injected coverage may test logic only. If privacy, storage or process exclusions cannot be checked, stop and identify the missing field. No retry until quiet. |
| Can a directory call exclude unseen effects? | First require a new supported constraint applicable to the E2 helper, including late open and linked children. Only then challenge that constraint at a gated empty-to-call transition on the claimed build. | No candidate constraint means no experiment. Keep D06d blocked unless the maintainer separately reopens the loss decision. |
| Is the bounded approach useful? | Measure one file, one empty directory and a two-level reviewed tree where admitted. Model the limit and one beyond it. Measure active descriptors, peak memory, inventory passes, remainder visits, latency and cancellation. | Reject before dispatch if reservation fails. A full comparison per step can be quadratic. With N effects, per-effect inventories can cost N + 1 passes including review. [7a.1 timings](../../performance.md#task-7a1-native-inventory) are a cost warning, never an executor benchmark. |
| Can Cargo distinguish use and preserve links? | Require a specific independent source of continuous purpose before testing one clean build against the same-length pre-review overwrite. Separately require a supported nonfinal link constraint before testing a closed pair and an external exchange. | No source or mechanism means stop. No extra layout count can resolve those questions. |

## Qualification matrix

For every native effect use an **independent fixture oracle** to compare
the complete before/after namespace, identities, surviving link counts and
unselected sentinel contents. Include sibling and outside-selection controls
inside the isolated fixture. Never use the executor's own report as the
only oracle. Compare the [strict and practical expectations](race-inventory.md#manual-workloads)
for identical workloads. A lost substitute fails strict preservation even
if the practical observer cannot distinguish it. Record any such loss
explicitly. An unexpected loss in a positive or pre-dispatch veto control
fails qualification.

| Layer and ID | Scenario | Required evidence |
|---|---|---|
| Pure P1 | Full forest versus manual scope, same-path replacement, raw bytes, aliases, duplicate and covered roots, excluded ancestry, separately attached protected descendant, competing materialization, reordered observations | Same restrictive facts across worker and root order. One operand per reviewed entry. Missing context never produces eligibility. |
| Pure P2 | Weak birth time, missing fields, ordinary unknown contents versus labelled unknown policy, protected or retained members, companion and sharing indicators, unreported sync in the model, links exchanged at equal count, special objects, same-device mounts and one-sided alias samples | Correct per-mode veto or evidence gap with no promotion. Preserve positive contradictions even alongside incomplete registry or inspection. |
| Pure P3 | Known use mixed with denials, unavailable inventory, saturation, lost processes, weak or unstable hits, blind spots by class, new writer, changing ACL and provider status | Fail closed outside the approved screen. Known use always vetoes. Quiet evidence never establishes absence. No unrelated process details retained. |
| Pure P4 | Every lifecycle edge, edit then restore, stale or foreign handle, replay, twice-consumed grant, cancellation before, during and after each step, lost result, partial failure, late events and exhausted budgets | One owner, at most one call outstanding, zero later dispatches after stop, bounded records, reconciled slots and separate remainder. Use deterministic gates, no sleeps. |
| Native N1 | Review and confirm one unclassified, closed single-link trace export beside an unselected export, using both scanner backends in separate fixtures | Genuine removal, unchanged neighbors and parent binding, retained analysis figures, accurate observed-completion label. No injected clearance. |
| Native N2 | Change identity, spelling, parent, membership, configuration, rights or protection before preflight and again before dispatch. Include symlink and hard-link substitution. | No call on detected drift. Preserve both original and substitute. Pair with E3's late case in the model. Never credit exact identity from a successful return alone. |
| Native N3 | Held reader, writer, mapped file and relevant cwd, plus blocked inventory, known boundary and incomplete enumeration | Zero effects on veto. Use [existing native controls](../cleanup-qualification.md#task-7a1-complete-native-workflow) for resource behavior. Inject unsupported mount and ACL states separately without host changes. |
| Native N4 | Gated cancellation immediately before dispatch and after issue, lost reply, failed call, recreated name and disconnect | Compare actual fixture state with each surviving report. No retry or inference from later absence, no leaked descriptors or subsequent work. |
| Native N5 | If admitted, remove a genuine empty directory beside a retained one. Pair with an ordinary late child and the new D06d control. | Root alone disappears in the stable case. No enrollment of arrivals. Account for possible implicit effects even on error. |
| Native N6 | If admitted, remove a populated two-level tree with nested empty and hidden entries. Repeat with a changed sibling after the first effect and with an unsupported last directory known initially. | Exact child-before-parent effects including root on success. Stop with precise residue mid-run. Zero dispatch on initial blocker. |
| Native C1 | If reopened, use a real offline Cargo build with ordinary output on Darwin. Include a closed pair where claimed. Contrast split, external, modified, unrelated and nested controls. | Require one genuine complete unit removed under production evidence and preserved project and workspace controls. Reject every counterexample. An injected quiet observer or E6 Linux replay cannot qualify it. |
| UI U1 | Harness with filters, hidden names, escaped control bytes, small viewport, changed review, stale input, declined confirmation and failed or cancelled rescan | Exact unambiguous scope and warnings, distinct positive confirmation, no action by default or on stale state. |
| UI U2 | PTY with gated worker, signals, disconnect, panic, blocked return and obsolete progress | Bounded shutdown and terminal restoration. Keep issued outcomes separate from replaceable observations. No false cancellation or success. |
| Package A1 | Exact signed candidate and archive digest on each claimed build, fresh account and disposable data. Repeat N1 and each supported N5, N6 or C1 through the real interaction, plus refusal, interruption and ordinary report paths. | Record package identity, platform, actual effects and terminal recovery. Analysis and redirected commands never dispatch. No release claim from a source or test build. |

## Isolation for future trials

Use an explicit opt-in supervisor derived from the [Darwin isolation contract](experiments.md#reproduction-and-isolation).
For 7b.0a use [disposable Tart clones](manual-feasibility.md#isolation-record)
first. Require separate approval and independent evidence for any local
account fallback. If neither qualifies, report the blocker. Enforce writes only
inside the disposable boundary, with independent outside-selection
sentinels inside it. Verify the restriction before any effect. Disable
network and credential-store access, clear inherited configuration, use
fresh home, temp and tool directories, supervise process groups and bound
resources and deadlines. A blocked syscall may outlast cancellation.
Failure to establish isolation invalidates the run. Never use a real
project, cache or system location, or a redirected home alone.

If building a Cargo fixture, the supervisor alone performs the offline
dependency-free build. Sweep never runs a cleanup command. Keep pure
fault injection separate from native observations. Record exact versions,
evidence gaps, expected and actual effects, and failures without private
paths or contents. Keep destructive trials outside ordinary test discovery
and CI execution unless separately reviewed.
