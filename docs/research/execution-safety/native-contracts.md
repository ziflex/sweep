# Native contracts on Darwin

[Evidence](experiments.md) · [Race inventory](race-inventory.md)

**No applicable public API was found that atomically checks a caller's
expected parent, stored name, kind and object identity and removes only
that binding.** The search covered the installed macOS 27.2 SDK headers
and manuals for open, stat, fcntl, unlink, rmdir, rename and removefile,
and the [XNU syscall inventory](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/syscalls.master).
The evaluated machine runs 26.7.3. Apple's published XNU
[12377.1.9](https://github.com/apple-oss-distributions/xnu/commit/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea)
predates the host kernel and differs from its exact build. Results below
distinguish documented interfaces, that implementation and observations.
No private API or APFS implementation assumption is a prerequisite.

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
| `AT_UNIQUE` | SDK 27.2 `sys/fcntl.h` and `unlink.2` describe rejection of multiple links. The host returned `ENOTCAPABLE` on two links. | Earlier published XNU's accepted flag mask lacks this bit. Verify deployment support separately. A single-linked substitute passes. |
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
for a regular `._<name>` sibling. This distinct conditional source path
was **not** observed in E2 and makes no claim about activation on APFS.
Omitting directory calls only eliminates that particular child-removal path.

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

A full remainder comparison per step can cost O(N²) entry visits,
plus O(NH) ancestry checks, even if ordinary traversal is linear. Repeated
sorting and byte comparisons add cost. There are U + 1 selection inventory
rounds under [C](admission.md#timing-and-residual-risk) for a complete
nonempty run. At the retained 7a.1 scale a single inventory took about
0.69 s. No executor throughput or safe numeric deployment caps have been
measured. Require measured caps and worst-case rejection tests before
implementation. Faster incremental checks would need a demonstrated
equivalence argument.
