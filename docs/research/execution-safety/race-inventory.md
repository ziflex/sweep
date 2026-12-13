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
