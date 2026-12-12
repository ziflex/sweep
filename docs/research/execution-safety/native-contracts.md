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
[removefileat](https://github.com/apple-oss-distributions/removefile/blob/ff74f69107ce34faea8a8cfd831debd7de5f759d/removefile.c#L255-L300) reconstructs a path with
`F_GETPATH` and invokes the path-based routine. Its
[walker](https://github.com/apple-oss-distributions/removefile/blob/ff74f69107ce34faea8a8cfd831debd7de5f759d/removefile_tree_walker.c) processes a traversal's current
entries. Callback and cancellation facilities do not restrict the kernel
to an immutable reviewed set. This is unsuitable as the admission boundary.

Poll cancellation before each call. A poll cannot retract an in-flight
operation. Capture its actual result or record uncertainty. On an
ambiguous interruption, never repeat a name-based call just because the
old result is missing. [Outcomes](outcomes.md) specifies reconciliation.
