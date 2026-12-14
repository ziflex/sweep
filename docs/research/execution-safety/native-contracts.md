# Native contracts on Darwin

[Evidence](experiments.md) · [Race inventory](race-inventory.md)

**No applicable public API was found that atomically checks a caller's
expected parent, stored name, kind and object identity and removes only
that binding.** The search covered the installed macOS 27.2 SDK headers
and manuals for open, stat, fcntl, unlink, rmdir, rename and removefile,
and the [XNU syscall inventory](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/syscalls.master).
The original E1–E3 machine ran 26.7.3. Apple's published XNU
[12377.1.9](https://github.com/apple-oss-distributions/xnu/commit/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea)
predates the host kernel and differs from its exact build. Results below
distinguish documented interfaces, that implementation and observations.
The [7b.0a comparison](#deployment-correspondence) adds a second published
revision. No private API or APFS implementation assumption is a prerequisite.

## Binding the object and its location

1. Keep the scan's [three identities](../../architecture.md#three-identities)
   separate. For execution also require raw parent/name and kind for each
   directory and strong device, inode and birth time for every object.
   Two hard links share an allocation and need different review entries.
   No path-string fallback. Matching metadata does not prove identical bytes.
2. Start at a trusted root. Open one normal component at a time with
   `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC` and compare `fstat`
   to recorded anchors. Reject empty, absolute, dot, parent and compound
   components. Confirm the stored spelling by exact enumeration. Case and
   Unicode aliases may resolve to the same object. Treat a failed spelling
   check as unknown. [open](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/man/man2/open.2) and
   [stat](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/man/man2/stat.2) document the primitives.
3. Keep the verified parent chain live. A parent FD stays attached after
   rename, even outside the original namespace ([E3](experiments.md#e3--binding-relocation-and-interruption)).
   Re-establish parent links from the anchor and sample the final entry
   without following it. A held descriptor pins a reference. The
   object's relationship to its original parent can still change. Sweep's current
   [observer](../../../src/platform/darwin/live.rs) releases descriptors
   after each observation. Its report has no transferable binding.
4. No-follow metadata for a final symbolic link describes the link.
   Directory-only opens reject it as a traversal component. For removal,
   `AT_SYMLINK_NOFOLLOW_ANY` protects intermediate lookup. A new final
   link can itself be removed. A same-kind replacement can do worse.
   `AT_RESOLVE_BENEATH` limits lookup relative to the supplied start,
   even when that start itself has moved. Neither compares an old inode.

## Removal at a name

The [unlink manual](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/man/man2/unlink.2) and
[dispatch](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/vfs_syscalls.c#L6726-L6760) specify a
directory FD, name and flags. No expected child descriptor or identity
is supplied. A successful unlink removes a name and drops a link count.
An open object can outlive the last name. New opens through a surviving
alias and creation of a replacement name are distinct events.

| Control | What it can establish | Limit |
|---|---|---|
| `AT_NODELETEBUSY` | Documented busy-file refusal for open descriptors. [E1](experiments.md#e1--name-removal) also observed refusals for three mappings after FD closure. | A closed replacement passed. An open directory was removable. No guarantee about every mapping or a writer's next action. A self-held file FD can interfere. |
| `AT_UNIQUE` | SDK 27.2 `sys/fcntl.h` and `unlink.2` describe rejection of multiple links. The host returned `ENOTCAPABLE` on two links. | XNU 12377.1.9 lacks this bit in the mask. [12377.121.6](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_syscalls.c#L6757-L6793) accepts it. Verify deployment support separately. A single-linked substitute passes. |
| All four file controls | Together rejected open regular files and a multiply linked regular file in the fixture. | [E3](experiments.md) removed a closed regular substitute even while the original was held. Do not retry without a required flag on unsupported systems. |

No combination here provides compare-and-remove. Enumerating again can
detect later discrepancies but cannot restore a removed substitute.

## Directory removal

`unlinkat` with `AT_REMOVEDIR` requests directory semantics.
[Ordinary errors](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/man/man2/rmdir.2) include `ENOTEMPTY`
and `EBUSY`. A nonempty-directory failure ends the operation. Never loop
over newly arrived names to make the directory empty.

**An empty check followed by a directory call is insufficient even if
the directory identity stays fixed.** In the published
[conditional AppleDouble branch](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/vfs_syscalls.c#L10670-L10690),
an initial nonempty result can cause a
[two-pass helper](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/vfs_subr.c#L11587-L11712) to inspect
names, unlink children and retry. The helper has a special exclusion for
`._._` prefixes. Its child calls specify their own flags. This is a
source explanation consistent with [E2](experiments.md), independent
of whether this host runs identical code. Ordinary one-byte `._` arrivals
disappeared, even when open or linked elsewhere. No user-space callback
intervened. A directory error also cannot generally certify zero effects
if earlier child effects were possible. A successful return cannot certify
that only reviewed entries were affected.

### Can another directory operation avoid E2?

**7b.0a, NO-GO for both empty and populated directories.** The obstacle
is an extra operation inside the kernel. In XNU 12377.121.6 both
[`rmdir`](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_syscalls.c#L10895-L10900)
and [directory `unlinkat`](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_syscalls.c#L6782-L6793)
enter the same routine. The [nonempty branch](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_syscalls.c#L10797-L10819)
does not consult native extended-attribute support. Suspension happens
[inside the helper](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_subr.c#L11541-L11575),
after the last possible caller check. It can accept [names by prefix](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_subr.c#L11628-L11648)
and [issue fresh child unlinks](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_subr.c#L11703-L11718)
without inheriting the caller's busy or uniqueness controls. The
[directory wrappers](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/kpi_vfs.c#L5205-L5258)
also have a separate conditional **sibling** effect on success.
Resolving D06c would leave D06d open.

| Different mechanism considered | Why the complete requested effect is still missing |
|---|---|
| Rename an empty replacement over the selected directory | [Nonempty destination refusal](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/man/man2/rename.2#L330-L333) would help with an arrival, but success leaves a replacement directory at the reviewed name. Removing that last directory reintroduces E2. Creating the replacement adds an unreviewed operation. |
| [Exclusive relocation or atomic exchange](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/man/man2/rename.2#L129-L148) into private staging | Neither compares the reviewed source. Existing references can survive relocation. An exchange leaves another binding, and eventual removal still needs exclusion of new children. [Recovery](alternatives.md#staging-and-recovery) would be a different product contract. |
| Continuous exclusive control over creation and existing references | This would change the assumption materially. [Coordination and leases](alternatives.md#a--strict-exclusion) do not establish it for ordinary personal trees. A disposable VM's isolation cannot be assumed on a workstation. |
| Library traversal or retaining parents | Callbacks cannot veto kernel-internal effects. SDK 27.2 `removefile.h` offers traversal and keep-parent options. Neither supplies an exact, empty-only removal of the root. |

The reviewed [syscall inventory](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/kern/syscalls.master),
SDK 27.2 public flags and these contracts yielded no supported constraint
on every implicit effect. No E2 repeat. Reopen only with such a constraint
or a separate decision on the actual harm, including unseen open or linked
children. Require D08b before D08c and refer missing directory scope to
D08d. Do not translate a tree into file requests.

## Filesystem and ownership

Use the [existing mount evidence](../../qualification.md#independent-observations-and-consolidation)
and keep every positive from either applicable table sample, device
transition and directory mount status. Stable enclosing mounts may be
context. Require stable volume identity, local APFS and enabled ownership
throughout the affected scope. Recheck attachments and each transition,
including the root parent. A transient mount between checks can escape.
The macOS Data volume illustrates why a device comparison alone fails
([accounting](../../accounting.md#apfs-behaviour-that-a-file-walk-cannot-see)).

The [mount flags](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/sys/mount.h), [owner, ACL and mount
attributes](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/man/man2/getattrlist.2) and
[file flags](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/sys/stat.h) supply inputs. A future observer must
validate returned fields and effective rights, including ability to
rename or remove through the parent. Reject unknown ACL interpretation,
ignored ownership, immutable/append-only flags, dataless or managed
storage. Never change permissions or materialize content to qualify.
[Current metadata](../../../src/platform/mod.rs) includes mode but omits
UID, ACLs and file flags. Local storage does not by itself exclude file
providers, sharing or same-user activity.

## Higher-level operations and interruption

[renameatx_np](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/man/man2/rename.2) supports destination
exclusion or an atomic swap on supporting filesystems. A swap can exchange
different kinds. Neither form compares a previously observed source
identity. Exclusive destination creation does not make its parent trusted.
A same-filesystem name transition and crash-durable multi-step recovery
are different promises. See [staging](alternatives.md#staging-and-recovery).

In Apple's removefile 85.100.6,
[removefileat](https://github.com/apple-oss-distributions/removefile/blob/ff74f69107ce34faea8a8cfd831debd7de5f759d/removefile.c#L255-L297) reconstructs a path with
`F_GETPATH` and invokes the path-based routine. Its
[walker](https://github.com/apple-oss-distributions/removefile/blob/ff74f69107ce34faea8a8cfd831debd7de5f759d/removefile_tree_walker.c) processes a traversal's current
entries. Callback and cancellation facilities do not restrict the kernel
to an immutable reviewed set. This is unsuitable as the admission boundary.

Poll cancellation before each call. A poll cannot retract an in-flight
operation. Capture its actual result or record uncertainty. On an
ambiguous interruption, never repeat a name-based call just because the
old result is missing. [Outcomes](outcomes.md) specifies reconciliation.

## Minimum contract for a direct operation

This section records the strict 7a.D.1 comparator. The [manual proposal](race-inventory.md)
retains the checks and distinguishes the residual harms that would need
individual approval to operate without these guarantees.

The portable requirements are exact reviewed effects, preserved purpose,
checked boundaries and an honest account. The following mechanisms and
shortfalls are specific to Darwin. A port must establish its own effects
and failure semantics independently.

### Deployment envelope

| Question | Candidate minimum and possible observations | Remaining limit |
|---|---|---|
| Can this identity act here? | Non-root real and effective UID agree. Check project, unit and member owners, parent deletion and rename rights, mode, ACLs including inherited entries, flags and effective access along the chain. Trust only non-redirectable system ancestors. | Owner identity cannot exclude another process of that user. Unsupported ACLs, writable shared parents, external grants or restricted files block. Never adjust rights. |
| Which storage is affected? | Require local writable owner-enforcing APFS, stable fsid, device and enclosing mounts, verified mount attributes and table samples. Check each binding including the root parent. | Reject unknown, remote, removable, managed, sync, shared, automounted and dataless storage. Local APFS alone cannot prove private use, exclude exports or detect a transient mount. |
| Are capabilities applicable? | Qualify exact OS build, SDK, volume and required no-follow, beneath, busy, link and directory semantics using supported documentation and separate controls. | An accepted bit, a successful sample or a source branch on another release gives insufficient assurance. Unknown capability blocks without probing by mutating the selected tree. |
| Could other actors redirect an effect? | Check for positive sharing, resource use, contention and drift. Require protection at the affected bindings and all possible additional effects. | Ordinary same-user actions suffice. An assumption of no deliberate interference cannot resolve these gaps. |

The first two rows contain inputs a future observer could collect as well
as facts that cannot be inferred from them. In particular, no reviewed
method here establishes absence of all file providers or external
sharing. Keep unsupported cases outside the proposed envelope. No
privilege, production lock or permission change is part of the proposal.

### Per-effect comparison

| Operation | Actually constrained | Detected before or after | Remaining decision |
|---|---|---|---|
| Reopen and retain one verified directory chain | Single raw component, no symlink descent, traversal relative to held object | Rewalk from anchor including each parent/name relationship, spelling, mount and identity | The chain can move after its check. E3 rules out treating location as pinned. |
| Unlink one reviewed regular name | Qualified busy and unique guards reject some **current** operands. No recursive discovery. | Compare type, strong identity, metadata, membership, links and parent immediately before dispatch. Reconcile afterward. | A closed, single-link substitute passes all four flags. Narrowing the interval cannot bound the value of the wrong object. |
| Remove an internally linked name | Busy protection can still apply. Unique conflicts with the intended count above one. | [Exact remainder and counts](purpose.md#internal-link-contract) detect many discrepancies | No expected-count comparison for multiple links was established. Additional alias effects need independent control. |
| Remove a reviewed empty directory | Ordinary extra content may force refusal | Compare exact empty remainder immediately beforehand. Preserve possible collateral effects even on failure. | E2 bypasses ordinary nonempty refusal. A final-name comparison alone would still miss implicit children. |
| Retain every directory | Eliminates the E2 directory call entirely | Detect leftover structure and file drift | E3 still applies to files. Requires new operation, unit policy and accounting, with partial residue visible to builds. |

### File companion check

File-only operations also need a separate side-effect review. In the
published [VFS removal wrappers](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/kpi_vfs.c#L4328-L4392),
with AppleDouble support and without native extended attributes, successful
removal can invoke [companion-file removal](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/kpi_vfs.c#L5207-L5305)
for a regular `._<name>` sibling. E2 observed child loss consistent with
the directory helper. It supplied no evidence of this distinct sibling effect
on APFS. Omitting directory calls eliminates only the child-removal path.

For a manual file, investigate one narrower restriction. The macOS 27.2
SDK `sys/attr.h` describes `VOL_CAP_INT_EXTENDED_ATTR` as native extended
attribute support. In this pinned XNU revision the [mount code](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/vfs_syscalls.c#L1859-L1867)
tests both the valid and capability bits when setting `MNTK_EXTENDED_ATTRS`.
The [removal wrapper](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/kpi_vfs.c#L4339-L4354)
tests [the parent's mount flag](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/kpi_vfs.c#L140-L141)
before removing companions. Require valid, positive volume evidence
on the actual bound storage, applicable semantics
for the supported build and independent sibling controls. This source
relationship alone cannot certify the running kernel, a mount transition
or the separate directory helper. The [focused trial](implementation-plan.md#focused-evidence)
must resolve applicability or block the file proposal.

### Deployment correspondence

**7b.0a, D06c unresolved.** The proposed physical reference is arm64 macOS
26.7.3 (25G342), Darwin 25.6.0, XNU 12377.161.15.701.48, SDK 27.2.
These are host version receipts from `sw_vers`, `uname` and `xcrun`.
There is no guest build or qualified target volume. On 2026-12-13
`git ls-remote --tags` on [Apple's XNU repository](https://github.com/apple-oss-distributions/xnu/tags)
returned six 12377 releases ending in 1.9, 41.6, 61.12, 81.4, 101.15
and 121.6. None matched the reference kernel. Keep the original pin
above and compare [12377.121.6](https://github.com/apple-oss-distributions/xnu/commit/ac9718fb1af618d5ce8678d0dc6e8a58f252216f)
as separate source evidence.

| Evidence | What it establishes and where the inference stops |
|---|---|
| Documented volume interface | [Validity and capability](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/man/man2/getattrlist.2#L1425-L1437) must both be set for [native extended attributes](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/man/man2/getattrlist.2#L1729-L1732). The [SDK-compatible bit](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/sys/attr.h#L391-L399) is `0x4000` in the interfaces word. This describes a feature. The [unlink contract](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/man/man2/unlink.2#L81-L135) makes no companion exclusion promise for that bit. |
| Mount initialization | [Both bits](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_syscalls.c#L1908-L1914) can set the internal flag. [Filesystem registration](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_syscalls.c#L1935-L1937) can set it independently, also in [the original pin](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/vfs_syscalls.c#L1886-L1888). Missing bits cannot prove activation of the helper. The [reported capabilities](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_attrlist.c#L1596-L1629) do not attest to the private mount flag throughout an operation. |
| Guarded file dispatch | The newer [flag mask](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_syscalls.c#L6757-L6793) accepts all four guards. [Unique lookup](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/vfs_syscalls.c#L6458-L6464) and the [regular and compound removal paths](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/kpi_vfs.c#L5984-L5991) are distinct from sibling protection. |
| Conditional sibling effect | With AppleDouble compiled in, [both success paths](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/kpi_vfs.c#L4418-L4471) test the [parent mount](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/kpi_vfs.c#L146-L147). Native handling suppresses this particular helper in this revision. Otherwise it can [look up a regular prefixed sibling](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/kpi_vfs.c#L5294-L5326) and [remove it with zero flags](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/vfs/kpi_vfs.c#L5368-L5378). The forced path needs no proof of AppleDouble contents. The outer result does not report the sibling outcome. |

This explains a conditional source path. Neither the reviewed public
interfaces nor these sources establish its exclusion across the shipping
kernel and APFS implementation. Stop file qualification here. The
[paired controls and deployment record](manual-feasibility.md#file-controls)
remain outstanding. Even perfect sentinel survival on one guest would
leave the build and physical deployment questions open.

### Strict preservation

A sufficient mechanism could constrain *just the affected bindings* during
each effect, with continued proof of purpose and exact remainder between
effects. It need not serialize the host. It must refuse redirected ancestry,
replacement, unapproved alias changes, boundary transitions and any
unreviewed implicit effect before the first unintended change. Controlling
only the final name, refreshing a listing, polling events or verifying a
successful return cannot meet that criterion. No applicable supported
combination was established. If no independent constraint is available,
direct removal requires accepting possible permanent unrelated loss.
The 7a.D.1 recommendation against accepting that exposure for Cargo
stands. [D06](decisions.md#d06) evaluates individual manual exposures.

### Resource budget

For N entries, B stored name and context bytes, H maximum bound depth
and U units, reserve O(N + B) manifest, index, remainder and outcome space.
Use one serial iterative traversal and one outstanding effect. Reserve the
active chain including the anchor and parent, one next directory and one
enumerator, plus explicitly budgeted platform overhead. Reject a depth,
byte, count or available-descriptor limit breach before the first effect.
Bound a fresh listing by the expected count plus one and never enqueue
arrivals. A late resource failure stops with partial accounting.

### Scaling the operation

**7b.0a measurements.** A temporary Rust 1.100.1 release driver used the
unchanged scanner on arm64 macOS 26.7.3. These are portable in-memory
workloads. Seven fixed repetitions per shape, one worker, no warm-up
discarded. Time from `Engine::scan` through classification, assessor
construction and assessment of every node. Fixtures, engine, registry and
locations were prepared outside the timer. Every result was complete
and every assessment unclassified. Bytes are
[`ScanResult::memory_usage().total()`](../../../src/storage/result.rs#L555-L569),
excluding the fixture, assessor, process inventory and any executor.

| Synthetic entries below one fixed home | Median µs | Range µs | Retained scan bytes |
|---|---:|---:|---:|
| 1 file | 63 | 59–291 | 663 |
| 3 files | 64 | 59–76 | 849 |
| 100 files | 92 | 82–126 | 9,870 |
| 1,000 files | 348 | 342–523 | 93,570 |
| 3 files plus 1,000 unselected siblings | 365 | 351–409 | 93,849 |
| One empty directory | 73 | 63–98 | 659 |
| One directory with 99 files | 103 | 94–113 | 9,866 |
| 99 nested directories ending in one file | 2,118 | 1,971–2,554 | 18,690 |
| One directory with 999 files | 442 | 429–476 | 93,566 |

Recreate with `MemFs` under synthetic `/h`, one `d` per directory level,
zero-based `f0000` names with 1 GiB logical and allocated metadata,
`u0000` peers with one byte and 4 KiB allocated. Use home defaults
without configuration or probes, unknown tool versions and a single home
root. Time the full scan including the home. The 100-entry chain took
about 21 times the wide tree's median under this provider. Path handling
and scheduling contribute. These timings predict neither Darwin I/O nor
manual admission. No physical space was inferred from synthetic sizes.

**Inventory schedules.** Count one bracketed pass over all indexed
operands as one inventory. Both PID lists belong to that pass. For a
completed nonempty operation, U counts selected units and N counts
explicit calls including directory roots.

| Contract | Inventory count | Reason |
|---|---:|---|
| [Current read-only Review](../../qualification.md#process-coverage) | 1 per inspection | Shared across units, with independent filesystem and registry work. No confirmation or effects. |
| [Historical Cargo C](admission.md#timing-and-residual-risk) | U + 1 | Review, post-confirmation for the first unit, then each later unit. Other checks still run per effect. |
| [Manual proposal](authorization.md#execution-discipline), including modeled batch or tree | N + 1 | Review, post-confirmation covering the first effect, then each further effect. One file takes two. |
| N separate single-file operations | 2N | Fresh review and confirmation for every file. |

**Model only.** Use the [historical stable debug Cargo inventory](../../performance.md#task-7a1-native-inventory)
of 691.55 ms as a sensitivity input. It had partial coverage. Multiply
by N + 1 without assuming a usable pass or a constant real-world rate.
The time column excludes all other work. Visits count one complete
pre-effect remaining-set comparison each time, N(N + 1)/2, before
postchecks, unselected context, review and any extra preflight.

| N | Manual inventories | Inventory seconds | Remaining-entry visits |
|---:|---:|---:|---:|
| 1 | 2 | 1.38 | 1 |
| 3 | 4 | 2.77 | 6 |
| 5 (two files and three directories) | 6 | 4.15 | 15 |
| 100 | 101 | 69.85 | 5,050 |
| 1,000 | 1,001 | 692.24 | 500,500 |

A full post-effect comparison adds N(N − 1)/2 remaining visits.
Rechecking S unchanged siblings per step adds NS per comparison round.
Three selections with 1,000 siblings already add 3,000 pre-effect visits.
Deep trees can add O(NH) ancestry checks. Repeated byte comparisons,
sorting, mount sampling, registry reads and classification add independent
costs. Large logical size alone does not multiply metadata visits.

Keep one serial operation and reserve a measured ceiling on entries,
context bytes, depth, time, memory and descriptors. At each ceiling L test
L and L + 1 including a wide parent. Refuse the latter before any effect,
and account for late exhaustion as partial or uncertain. No numeric cap
has been qualified. The [historical RSS, returned descriptor counts and
cancelled pass](../../performance.md#task-7a1-native-inventory) do not
measure a manual peak or bound an in-flight system call.

| Bounded alternative | Evidence required before reducing work |
|---|---|
| One index across the selection within each pass | Compare selected objects, aliases, relevant parents, inspection references and retained vetoes to independent per-entry results under churn and diagnostic limits. No reuse between passes. |
| Share parent enumeration and registry reconstruction within one observation | Prove identical restrictions, provenance, partial failures, attachment and mount coverage against full replay, including changes between sibling checks. Rebind after self-changes. |
| Incremental remainder or less frequent inventories | Require independent continuous coverage or demonstrated equivalence through missed changes, dropped events, alias exchange and brief use. Absent that evidence retain complete checks and limit scope. A time budget alone supplies no freshness guarantee. |
