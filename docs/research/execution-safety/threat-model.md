# What the first operation would have to protect

[Recommendation](README.md) · [Admission](admission.md) · [Race inventory](race-inventory.md)

This proposal concerns an explicitly selected whole `rust.target` unit on a
developer's Mac. [Policy](../../policy.md#resolution) states consequences,
[planning](../../planning.md#profile-and-scope) determines eligibility for
review, and [qualification](../../qualification.md) observes an interval.
The following properties would apply only to a separately approved operation.

## Properties in priority order

| Property | Proposed obligation | Can today's evidence meet it? |
|---|---|---|
| Preserve irreplaceable data | Every member has applicable evidence of regeneration and exclusive artifact purpose. Unknown members block the whole unit. | No. Even unchanged personal material can pass replay ([E5](experiments.md#e5--qualification-coverage)). |
| Confine effects to review | No substituted object, unreviewed child, external alias effect or additional unit. | No. [E2 and E3](experiments.md) show distinct counterexamples. |
| Avoid traversing unrelated objects | Walk only strongly bound directories, without following links or crossing mounts. | Supported for verified observations. An open directory can be moved elsewhere. |
| Avoid application interference | Keep known readers, writers, cwd and mapping users undisturbed. | Detected use can veto admission. Missed use remains possible. |
| Avoid loss of build progress | No disrupted active build or subsequent lost changes under strict exclusion. | Unavailable. The bounded alternative explicitly risks failed builds and recomputation. |
| Detect changes | Identify observed divergence before acting again. | Comparisons detect many changes, never all intervening events or byte changes. |
| Report effects | Attribute completed calls, failures, gaps and unstarted work accurately. | Requires a new outcome model. A crash can erase in-memory observations. |
| Resist deliberate races | Prevent an actively hostile local actor from redirecting an effect. | No evidence of this guarantee. Exclude contested environments and never advertise adversarial resistance. |

First protect data and scope. Consent to a rebuild cannot authorize the
loss of a newly introduced file. Absence of a recognized protected label
is a narrower property than absence of valuable data.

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
| No uncontrolled changes to reviewed names | Independent control of the entire writer population or a mechanism enforcing reviewed effects at operation time. | No such mechanism demonstrated. “My project is private” cannot establish this condition. |
| No competing cleanup or application use | Current resource positives and approved cooperative signals are actionable. | A scan cannot prove cooperation, detect every user or prevent later launches. Silence cannot establish strict exclusion. |
| No malicious peer or privileged interference | Refuse observed manipulation, inconsistent identity and known contention. | Intent, future behavior and privileged activity cannot be certified. Exclusion is a stated limit on the threat model, never an admission fact. |
| Available process evidence | Measure list coverage, query failures, start-time stability and resource classes. | Existing aggregate counters cannot localize every denial. See [D03](decisions.md#d03). |

The [native contracts](native-contracts.md) describe available inputs.
Several are absent from current metadata. Environmental exclusions that
cannot be tested never fill a missing mandatory field.
