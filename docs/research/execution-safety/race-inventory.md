# Residual risk and feasibility

[Contract](README.md) · [Native calls](native-contracts.md) · [Pending decisions](decisions.md) · [Outcomes](outcomes.md)

## Manual workloads

Compare the same ordinary tasks on a private workstation. **Strict** requires
the kernel or independent exclusion to preserve the reviewed binding, location,
data and effect set through the call. **Practical** freezes the operands, uses
supported guards and fresh checks and discloses each residual exposure.
It still rejects every detected contradiction. The comparison below is an
engineering judgment using [Darwin fixtures](experiments.md). These are
proposed qualification workloads. None has passed end to end.

| User's task | Strict contract | Practical contract and evidence gap |
|---|---|---|
| Remove one finished, closed trace export, leaving an adjacent export alone | E3 defeats expected-object and original-location guarantees even with a retained descriptor. | E1 removed a closed file with all four guards. One explicit call can be useful. Require owner, volume, activity, companion and authorization evidence plus individual acceptance of the remaining races. |
| Remove an empty scratch directory | An exact final identity alone still fails E2. | E3 removed an empty directory. E2 also removed a late ordinary one-byte `._late` child, even with guards. Hold this capability under D06d. |
| Remove an obsolete unpacked experiment with files and nested directories | Each file has E3 exposure and each directory has E2 exposure. No atomic tree operation was demonstrated. | Postorder bounds explicit dispatch to the manifest. Earlier effects can survive a later refusal. Even one unsupported directory or link blocks the entire tree before any file. Require a genuine nested positive and interruption control. |
| Remove one of two hard-linked exports, or both names within one tree | No established nonfinal membership constraint. | The requested single name could leave data elsewhere. E1's unique guard refuses the pair. Defer both cases without dropping a required flag. |

A private workstation excludes deliberate interference and privileged
manipulation from the proposed guarantee. Ordinary same-user tools, editors,
automation, services, another cleaner and mistakes remain in scope. E2 and
E3 need no hostile actor. The lifetime of a race window gives neither its
probability nor an upper bound on the value lost.

## Representative selections

**7b.0a portable observations.** An external scratch driver used the
[policy integration fixture pattern](../../../tests/policy.rs) at the
[reviewed commit](https://github.com/ziflex/sweep/commit/3630425452ea74c02d5a80e417bc1b38b91a4d24).
It scanned a synthetic home with `Engine<MemFs>`, resolved locations with
no probes or configuration and only `CARGO_HOME=mixed/sub` (absolute under
that home), classified the scan and ran the built-in assessor with unknown
tool versions and `Plan::build`. All 54 entries gave equal state, link
count, path-normalized assessment and candidate status with one and eight
workers. Cross-scan comparison used the referenced paths because arena
IDs are scan-local.
No actual file contents, manual grant, live registry replay or native
clearance were involved.

The columns identify **why** a restriction applies. Harm includes known
independent vetoes. Native covers missing effect or observation guarantees.
Initial limits simplify engineering. Policy identifies obligations that
need explicit manual-mode review. A dash adds no separate restriction.
Every file still needs [the common screen](manual-feasibility.md#can-the-checks-pass-together)
and D06a–c, e–g. No row enables execution.

| Selection and observed snapshot | Harm | Native | Initial limit | Policy and proposed manual reach |
|---|---|---|---|---|
| One 1 GiB `scratch/a` beside two peers, unclassified, unknown, unsupported | Preserve neighbors, veto use and drift | Companion exclusion and combined admission unproven | One private parent and one choice | M01–M02 would let the owner value ordinary contents. First witness only. |
| `scratch/{a,b,c}` and separately `other/d`, all ordinary single links | One failure may follow irreversible partial loss | Shared parent deltas and cross-parent independence need proof | Multiple marks refused under M03 | Same-parent batch is the smallest useful extension. Defer distinct parents. |
| `Downloads/a`, `Documents/a`, `Desktop/a` all inherited protected. `elsewhere/Downloads/a` unclassified | Personal data can be a sole copy | Missing ancestry cannot clear the location | A single mark would still fail in each protected location | [Personal-data policy](../../../src/policy/table.rs#L309-L330) independently vetoes. A different manual treatment needs separate policy review. A basename confers no status. |
| `Library/CloudStorage/provider/a` protected | Loss can propagate to peers | Undisclosed provider activity remains possible | — | Known cloud location veto survives manual intent and D07c. |
| Empty directory and `flat` with two ordinary files, all unclassified | Late unreviewed child loss | D06d blocks the root in both cases | File-first sequencing | No intelligent label is needed to encounter E2. Refuse before touching either file. |
| `deep` containing `.hidden`, `sub/x` and `sub/empty`, five unclassified entries including root | Omitted hidden content and partial results | Three directory effects each face E2 | Depth and entry budgets unqualified | Require full tree under D08b–c. No file-only reinterpretation. |
| `mixed` with ordinary `a`, symlink `alias` to the scratch file and registered `sub/credentials.toml` | Protected descendant dominated the directory. Link is independently unsupported. | No link-kind contract | — | Reject all of this tree. The unrelated unreadable `block/sub` also made `block` incomplete, a separate veto. |
| `pair/a` and `pair/b` hard-linked, both reported shared. `duo/x` and `duo/._x` both unclassified | Surviving aliases or unintended sibling loss | No nonfinal count guard. D06c unresolved. | Single-link witness | Selecting both links cannot repair D05c. Classification alone misses the sidecar obligation. Refuse the observed companion. |
| `project/target` with `Cargo.toml` beside it, `CACHEDIR.TAG` and `debug/out` inside | Partial unit and active build disruption | E2 and Cargo purpose and use gaps | Initial manual exclusion | Whole target was the sole potential Cargo unit. Its output was conditional, unsupported and within that unit. No promotion through manual mode. |
| `.npm/_cacache/x` and `.codex/sessions/a.jsonl` | Unbounded effects or history loss | Missing coordination cannot be inferred | — | Cache root conditional and unsupported with unknown version, sessions retained and blocked. Revisit managed artifacts only under independently established consequences. |

To reproduce the shape, create the listed paths with implicit parents.
Use 1 GiB logical and allocated metadata for the scratch and other exports, location
examples, npm cache entry, Cargo output, hard-link and companion-base files. Other regular
entries use one logical byte and 4 KiB allocation. Add a hidden-by-denial
leaf under `block/sub` and fail that directory open with `EPERM`. The
incomplete branch remains in the observation. The whole home is not a
positive fixture. Other controls use the same synthetic registry.

**Narrow-root control.** Scanning each file alone with one worker kept
Downloads protected through location context. The Cargo output became
unclassified, indistinguishable by disposition and boundary from standalone
`scratch/a`. All three lack the required scanned parent. This falsifies
a manual shortcut based only on a leaf's unclassified result. A narrower
projection needs a differential comparison with the full context.

### Smallest useful extension

Propose a bounded set of explicitly marked, distinct, closed, singly
linked ordinary files in **one** verified private parent. This covers
several completed exports without repeated prompts. It excludes common
protected folders and managed output, so its population reach is unknown.
First demonstrate a genuine single admission, then compare three marks
with an untouched fourth sibling and a changed second operand. Require a
separate M03 and D08 scope decision, D02b and D07c reassessment, all D06
answers for this scope and D09 partial-result review. No single-file
acceptance transfers.

Require one frozen display and joint preflight. Reject the whole set on
an initial veto, overlap, unresolved alias, budget breach or dependency
conflict. Recheck every remaining name and unselected sibling, allow only
[explained parent changes](outcomes.md#accounting-for-sweeps-own-changes)
and stop on the first discrepancy. Account for completed, uncertain and
unattempted steps separately. Never silently shrink a selection. Measure
the [cost](native-contracts.md#scaling-the-operation) before choosing a cap.

## Effects and limits

**Prevent** means a supported constraint applies at the effect. **Detect**
means an observation can stop a subsequent call. **Limit** narrows the
operation or disruption. **Open** means the stated protection cannot be
established. Each row describes a different decision. Known adverse
evidence always vetoes, regardless of a pending or accepted residual.

| Prerequisite and window | What the practical contract can do | Residual harm and mode impact |
|---|---|---|
| Before review, an owner saved meaningful data in an ordinary name or repurposed an output | **Detect** known policy, context and marker conflicts. **Limit** review to the full explicit manifest. | **Open** authorship. Manual users decide whether to lose the contents they reviewed. E5 personal material and the E6 overwrite prevent a Cargo purpose inference (M01, D05). |
| After review, a name changes, a directory gains a child, or an alias of a protected tree becomes relevant | **Prevent** enrollment of arrivals and descent through a symlink. **Detect** exact listings, cross-tree restrictions, changed metadata and both root samples. | **Open** changes that escape observation. New arrivals stay outside both manifests. Never schedule a discovered replacement. Lost purpose evidence independently blocks Cargo. |
| A second actor replaces the final name after comparison, including with a closed single-link file or a link | **Prevent** intermediate symlink traversal. **Limit** to one stored component with the E1 guards. **Detect** observable mismatch before dispatch or later discrepancy. | **Open, D06a.** E3 lost a substitute while the old file survived. E1 removed a final symlink itself. Even matching later absence can hide permanent unrelated loss in either mode. |
| A user moves an ancestor after the last rewalk | **Limit** lookup to the held parent. **Detect** changed reachability by checking each edge from the anchor again. | **Open, D06b.** E3 acted in the moved directory. Correct object identity can coexist with removal outside the reviewed location or under new protections. Applies to every operand. |
| A volume uses companion files for extended attributes | **Limit** deployment to independently qualified native handling. Exclude an observed unreviewed companion and unresolved capability. | **Open, D06c.** A file call could also remove a sibling under the [conditional source path](native-contracts.md#file-companion-check). Distinct from E2. Require exclusion for either mode. |
| A new child appears after an empty listing | **Detect** growth before dispatch. Ordinary late files can cause refusal. **Prevent** this directory-call effect by withholding that operation. | **Open, D06d.** E2 removed even open and linked `._` children without applying the operand's protections. A directory error need not rule out child effects. Blocks empty, populated and Cargo trees. |
| A link is added, lost or exchanged between observations | **Prevent** some multiple-link lookups with qualified `AT_UNIQUE`. **Detect** changed names and counts, including constant-count exchanges by comparing names. **Limit** to observed single links. | **Open, D06e.** A transient alias can expose writes or leave a surviving copy. An exchanged last name can cost another object (D06a). No nonfinal guard for ordinary Cargo pairs. |
| An inventoried process has a relevant handle, mapping or cwd | **Prevent** dispatch on any known use. **Detect** positive associations by object even through a different hard link. E1 busy refusal covers some current uses. | A reader can be interrupted without being a writer. E1 removed an open directory. Neither mode may proceed past a known use (D04). |
| Resource access is denied or a PID turns over during sampling | **Detect** failed queries, class and coverage changes. **Limit** exceptions to [enumerated manual gaps](admission.md#activity-for-manual-review). | **Open, D03.** All relevant clients could be missed. Interrupted readers, lost writes and substitution have separate decisions. Cargo retains its stricter requirements. |
| An idle launcher starts a writer, or a writer closes after editing the same object | **Detect** renewed use, observable metadata drift and busy refusals. **Limit** time and explicit work between checks. E4 locks cover only participating clients. | **Open, D02.** A missed reader may fail, a writer can lose new valuable bytes on the intended inode, or an open reference can survive. Cargo can additionally lose build progress. A new replacement belongs to D06a. |
| A mount appears, changes or disappears between samples | **Detect** either applicable table, alias, fsid, directory status and device transition. **Limit** calls to a held parent on a qualified volume. | **Open, D06f.** Brief transitions can change reachability or hide a different scope in either mode. No privileged mount control or continuous observation. |
| An unreported export or sync client already covers an apparently private folder | **Detect** known sharing, cloud context, provider indicators and external rights. **Limit** deployment to the [bounded checks](admission.md#deployment-checks). | **Open, D07c.** A local deletion could propagate beyond this workstation. Require separate acceptance for one manual file or independent exclusion. No transfer to trees or Cargo. |
| ACL, owner, flags, registry, sharing or protection changes after the last check | **Detect** drift in effective rights, locations and restrictive policy. **Prevent** dispatch on unresolved required fields. | **Open, D06g.** An otherwise matching object may become protected or affect another user. A kernel permission check does not apply Sweep policy. Both modes face unintended loss. |
| Cancellation, resource failure, lost return or session exit | **Limit** one outstanding call, reserve result space and stop later work. **Detect** surviving results and reconcile independently. | **Open, D09.** Partial authorized effects and unknown effects can coexist. Neither implies approval of any collateral loss. A crash can erase the report. |

The [earlier inventory](https://github.com/ziflex/sweep/blob/f66f5182ba6736234152a425879ccd08775b486b/docs/research/execution-safety/race-inventory.md)
also compares staging and later units. Neither is in the first operation.
The [lifecycle](authorization.md) governs stale review and handoff races.
