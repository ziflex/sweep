# What the first operation would have to protect

[Recommendation](README.md) · [Admission](admission.md) · [Race inventory](race-inventory.md)

This is the 7a.D.1 Cargo comparator. For V1 use the [manual scope](admission.md#manual-review)
and [effect-by-effect comparison](race-inventory.md#effects-and-limits).
The same ordinary actors apply to a private file or working directory.
An owner's decision about reviewed contents replaces the Cargo purpose
test only in manual mode.

This proposal concerns an explicitly selected whole `rust.target` unit on a
developer's Mac. [Policy](../../policy.md#resolution) states consequences,
[planning](../../planning.md#profile-and-scope) determines eligibility for
review, and [qualification](../../qualification.md) observes an interval.
The following properties would apply only to a separately approved operation.

## Independent safety properties

The residual choices below are proposals for C. A stronger result on
one row cannot compensate for a failed row elsewhere.

| Property | Establish or prevent | Detection only | Residual, consequence and proposed treatment |
|---|---|---|---|
| Artifact identification | Typed project, direct recognized unit and supported layout. Refuse ambiguous scope. | Marker, registry or version drift | Unknown lifetime purpose could misclassify a mixed-use directory. Block without the [hybrid evidence](purpose.md). |
| User intent | Bind one immediate local decision to the entire frozen operation. Reject reuse. | Selection, session and evidence changes | A user may underestimate the cost. Disclose consequences and accept only an explicit decision about that exact unit. Never waive a blocker. |
| Namespace containment | Directory-only, no-follow opens of single components prevent descent through symlinks. Freeze the worklist. | Rebinding, mount samples, enumeration, unexpected children | A moved descriptor, transient crossing or implicit removal can affect unreviewed names. Reject such exposure under D06. |
| Identity correspondence | Strong comparisons veto an observed replacement. | Final lookup and postcheck | A later substitute may be lost permanently despite success. Require a constraint at the effect or block. |
| Data preservation | Refuse protected, unresolved, foreign or unsupported members and aliases. | Modified metadata, added names, changed counts | Earlier unrecorded edits or uncontrolled writes can destroy a sole copy. Reject unrelated loss. Exact reproduction of independently established scratch bytes need not be guaranteed. |
| Application interference | Known readers, writers, mappings and cwd veto admission. | Passive inventory and busy refusals | A hidden or later consumer may see missing files or keep old objects live. Consider interruption of output consumers only under D02–D04 with independently confined effects. |
| Build disruption | Reject known active builds touching the unit. | Lock or activity evidence, drift between steps | A missed or new build may fail, lose intermediates or require expensive recomputation. Potentially acceptable for established output only. A rebuild can fail. |
| Outcome accuracy | Distinguish dispatch, return, confirmed effect, later observation and unattempted work. | Reconciliation and discrepancy reporting | Crash or in-flight loss can leave unknown effects and no surviving report. Accept explicit uncertainty, never claim clean completion, rollback or physical release. |

A privately owned Mac still has ordinary competing writers. Deliberately
hostile peers and privileged interference are outside the claim. Their
absence cannot be verified. No attacker is needed for E2 or E3.

## Actors and failures

| Actor | Plausible behavior | Required treatment |
|---|---|---|
| User | Starts a build after review, stores notes in a build directory | In scope. Recheck activity and membership. Pre-existing notes expose the provenance gap. |
| Cargo, rustc and build scripts | Replace outputs, write through an alias, create another target/profile | In scope. Never infer universal cooperation from one lock. |
| IDE or AI agent | Starts analysis, compilation or tests while the user confirms | In scope even when the user expects an idle machine. A launcher can be idle at inspection. |
| Cleanup utility | Removes a name, moves or recreates the tree | In scope. Treat absence or replacement as drift, never as Sweep success. |
| Another account | Uses shared directories, inherited rights or an existing handle | Shared operation excluded. Refuse observed sharing or unresolved rights. |
| Filesystem service | Mounts, syncs, materializes, revokes permission or becomes unavailable | Detect changes where possible, stop on gaps. No privileged mount control. |
| Deliberately hostile local process | Times substitutions, changes permissions or recreates matching names | Outside proposed threat model. Same-user hostility cannot be disproved. Ordinary interleavings already produce the dangerous effects. |
| Sweep or host | Cancellation, resource exhaustion, lost result, interruption or crash | Bounded preflight, serial effects, no implicit continuation, explicit uncertain outcomes. |

## Operating assumptions and how to check them

| Restriction | Establishable evidence | Residual or exclusion |
|---|---|---|
| Unprivileged single owner | Real and effective user agree and are non-root. Check owner of project, unit and members, permissions and effective ACLs on each relevant parent and ancestor. Allow trusted system ancestors only when other untrusted accounts cannot redirect the chain. | A UID does not identify the author or all active users. Unknown rights, inherited grants permitting others to modify, ignored ownership or a shared writable parent block. |
| Local, ordinary APFS | Verify type, local and mount flags, fsid, device, mount status and applicable table entries. Reject read-only, remote, removable, automounted, dataless, provider-managed or known sync/shared locations. | APFS alone cannot prove absence of synchronization, export or a brief remount. Unsupported or unresolved applicable storage evidence blocks. |
| Effects confined to reviewed bindings | Evaluate per-operation constraints on the affected parent chain, operand, aliases and implicit effects. | No sufficient mechanism demonstrated. Other unrelated host activity need not cease. A private project is no proof of exclusive namespace control. |
| No competing cleanup or application use | Current resource positives and approved cooperative signals are actionable. | A scan cannot prove cooperation, detect every user or prevent later launches. Silence cannot establish strict exclusion. |
| No malicious peer or privileged interference | Refuse observed manipulation, inconsistent identity and known contention. | Intent, future behavior and privileged activity cannot be certified. Exclusion is a stated limit on the threat model, never an admission fact. |
| Available process evidence | Measure list coverage, query failures, start-time stability and resource classes. | Existing aggregate counters cannot localize every denial. See [D03](decisions.md#d03). |

The [native contracts](native-contracts.md) describe available inputs.
Several are absent from current metadata. Environmental exclusions that
cannot be tested never fill a missing mandatory field.
