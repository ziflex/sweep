# Manual removal

Only a confirmed manual Sweep of ordinary marks in the native explorer
can remove entries. Two native adapters share one executor and one
confirmation contract:

- **macOS arm64** removes entries on writable local APFS.
- **Linux** removes entries on writable local ext4 without case folding.
  One implementation serves every Linux CPU architecture.
  [Tested hosts](#tested-linux-hosts) lists where the confined native tests
  have run.

The CLI has no destructive command or flag. Cargo Review and live
inspection stay read-only on both platforms. See the
[controls and screenshots](tui.md#manual-sweep) and the
[historical qualification](research/manual-sweep-qualification.md).

## Confirmation boundary

The native session binds one `execute::Native` at setup. It pairs a
protection policy with the backend factory of the same system:
`Native::darwin()` for the Darwin provider on macOS arm64, and
`Native::linux()` for the Linux provider on Linux. Each constructor is
compiled only for its own system, so neither policy can be paired with the
other system's backend. The session also requires terminal input and
output. Without a native session, `W` explains that Sweep is unavailable
and why. Hints and help describe that session, not the build.

Preparation applies the session's policy (`execute::Protection`) and
stores it in the request. After confirmation, the executor refuses a
request prepared under a different policy before it constructs any
backend, and each backend refuses a request whose policy is not its own.
Preparation and the live checks therefore judge paths by the same table.
None of these checks grants permission.

1. `W` captures the ordinary marked set from the installed result outside
   Review. The worker uses only that snapshot. It checks the marks,
   groups blockers and sums stored logical and per-path allocated bytes
   for the effective roots. It counts named pipes in the final operation
   order and warns about disrupting jobs even if classification is
   unavailable. Neither `W` nor `s` creates a native backend
   or reads the filesystem. A blocked request has no confirmation option.
2. The confirmation opens on **Cancel**. A deliberate focus change and
   a subsequent Enter on **Delete** are required. The input
   thread timestamps events when it reads them. Right, Tab or BackTab can
   arm deletion only after the prompt frame. Enter must follow the frame
   showing the new focus. An early Left or toggle can still disarm Delete.
   A pending SIGWINCH or a change in terminal size resets the choice to
   **Cancel** before Enter can confirm. This applies even if the terminal
   shrinks and returns to its original size before the key is handled.
   One gap remains if the process was stopped (SIGSTOP) and resumed: a
   resize undone during the stop might not be seen before a waiting Enter.
   Bracketed paste, explicit repeat events and undersized frames cannot
   authorize. The timestamp does not establish
   when a person typed bytes still buffered in a terminal. A party
   controlling terminal input can act as the user.
3. The confirmation transition takes the prepared request once. It
   checks its scan identity, revision and exact set against the current
   result and selection, and only then creates the confirmation. A
   request that no longer binds the marks is dropped and no confirmation
   exists. The private session controller checks the same binding again
   before it starts the job. Confirmation has no reusable representation.
   The UI blocks changes until completion. Neither preparing nor
   cancelling the preview issues an operation.
4. The executor checks the captured selection again before creating a
   native backend. Account, home and any required macOS temporary
   directory checks cover the request before the first effect. Then
   Sweep verifies and deletes in one traversal.
   A stop leaves earlier deletions in place. A changed or inaccessible branch can
   survive while other entries are deleted. Both warnings stay visible
   while scrolling. Each consumed step permits at most one
   descriptor-relative call.

### Guarding the native operation

Sweep owns cleanup and never delegates it to tools. Providers and observers
remain read-only on every platform. [Clippy](../clippy.toml) denies listed
mutation calls. The [source tests](../tests/readonly.rs) also check open
flags, executor access and the single statement exception. Only
`tui::sweep` may import the private executor from the UI. Each reviewed
adapter has exactly one approved product dispatch, the descriptor-relative
`rustix::fs::unlinkat`. One is in `src/platform/darwin/removal.rs` and one
in `src/platform/linux/removal.rs`. Each dispatch sits under that file's
only `clippy::disallowed_methods` allowance. Extra calls, aliases, other
receivers and calls elsewhere must still fail the guard. Limit fixture
allowances to fixture code.

The source tests also hold these lines:

| Rule | What the test reads |
|---|---|
| No file but the executor and the adapters names the executor, an adapter or the grant | Paths, and every `use` statement with its groups expanded and aliases dropped. The one bridge import in `tui::sweep` is counted and set aside. |
| The program starts no process | `Command`, `spawn()` without a closure, `exec` and the C calls, in paths and imports. The opt-in [probe](targets.md) keeps four reviewed lines, one of them its single spawn. The build script may run only `git rev-parse`, `git log` and `rustc --version`. |
| One statement creates the confirmation token | Exactly the definition and one construction of `Affirmed`, both in `tui::sweep`, with no `Clone`, `Default` or other constructor. |
| The explorer's runtime changes state only through `App::update` | Every use of the state in the runtime's files. It may call four entry points, ask nine `&self` questions and read two fields. A write, a mutable borrow, another method or interior mutability in the state fails. See [who changes the state](tui.md#who-changes-the-state). |
| Lint entries that Clippy cannot resolve on every platform still name real functions | Each `allow-invalid` path of `clippy.toml` is imported on the platform that has it, and the two lists must be equal. |

Each list has a negative control that runs through the same matcher as the
scan, and a control for near misses that must stay allowed.

The guard reads Linux sources up to their first `#[cfg(test)]`, so the
Linux adapter's tests follow its product code. The adapter adds one
counted examination (`removal::examine`, a no-follow `statx`). It opens
directories only through the provider's `open_path` and `open_admitted`.
`ioctl` stays in the live observer's case-folding check. Adding another
adapter needs its own documented account, home, system, filesystem and
identity checks, isolated disposable native tests, and a reviewed guard
change in the same PR. Keep the negative controls for extra calls and
unauthorized access. Run `cargo test --locked --test readonly` and
Clippy.

## Read-only blocker collection

Each outermost mark owns its explicitly marked descendants. The worker
checks recorded identities, ancestry, raw components, scan coverage,
mount boundaries, supported kinds, protected paths and overlap. A protected
root gets one diagnostic. The worker still checks the subtree for overlap
and recorded provider panics. Progress never determines membership.

Under each affected selection, a repeated reason has a count and the first
affected path in raw path order. **Details** lists every such path, including
the example, below the summaries and any reduced review or operation list.
Scroll or press End to reach the last page. Incomplete readings retain
their specific reasons. A missing enclosing identity names the directory
when recorded, or identifies a gap above the materialized tree.

A completed pass can return either a request or grouped diagnostics. Only
the latter can offer **Review remaining**, and only when eligible siblings
or independent marks remain. Sweep refuses to split a request on interruption,
cancellation, invalid state, worker loss or ambiguous overlap.
This includes a provider panic recorded in the selected scope
even below another blocker. It also includes a marked entry whose parent
identity is unknown, because no second spelling of it could be detected.
An overlap means two marks reach one location through different paths.
A rescan sees the same namespace again, so unmark one and review again.
A blocked result carries no executable request.

For an otherwise valid group, the worker checks the recorded mode of
each directory that would lose a child. No write bits (`mode & 0o222 == 0`)
on the immediate parent block the whole mark. Within a marked tree,
keep each outermost such directory, everything below it and each ancestor
up to the mark. A file's own mode and an empty directory's own mode do
not trigger this check. Missing modes stay unknown.

Also keep each [verified Unix socket](#unix-sockets) and every enclosing
directory through the mark. Record shared parents once. Starting at the
mark, descend only along retained paths and stop at each read-only subtree.
Offer each other child once as a complete subtree or an individual eligible
entry, including hidden names. Nested marks cannot reintroduce a kept
entry. Check the entire group first. Any stronger blocker, even below a
read-only folder, excludes the whole group. A direct socket mark and a
tree with only retained paths contribute no roots.

The check can also keep a folder whose contents could be deleted. On macOS
an ACL entry that allows `delete` on an item or `delete_child` on its folder
[takes precedence over the mode](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/vfs/vfs_subr.c).
The scan does not read ACLs, and there is no override. To include such a
folder, change its mode outside Sweep and rescan.

Pressing `s` replaces ordinary marks with the remaining roots and marks
through the normal revision and accounting update. A fresh worker job
recomputes the roots, operation order, totals and warnings for exactly
those marks from the same scan. The prompt shows each root and, when it
contains descendants, the full deletion order. It starts on **Cancel**.
The selection records each split folder with the marks
that replace it. Preparation keeps the original home identity, enclosing
path, temporary directory and root alias checks for it. Dispatch refuses a selection that
does not name the same split folders. Only the reduced marks can supply
removal steps. Skipped groups stay visible above the reduced review.
Cancelling or leaving for Selection or Rescan restores the original
marks with a new revision only if the same scan, revision and reduced
membership still match. A newer edit wins.

A split folder stays recorded as long as any mark remains below it. This
holds through a refusal, a stop, the refresh and any later rescan, so every
new review of those marks **repeats the folder's checks**. Unmarking the
last of them or clearing the selection releases it. A rescan carries the
folder by path and identity like a mark. If it no longer matches or no
longer encloses a mark, that mark is dropped with a reason.

Live account and volume failures stop the confirmed request. Sweep can
continue only after a [verified folder change](#changed-folders) or a
[verified denial of a removal](#verified-permission-denials).
The executor cannot repartition, extend the selection or retry.
Groups excluded at review appear separately in the report and `V`.
They have no operation slots and never count as live skips or failures.

## What a request means

An ordinary selection is a set of node IDs in one immutable scan. Its
owner captures the scan identity and membership revision with the IDs.
Preparation rejects empty, foreign, out-of-range and interrupted inputs.
It shares the scan, retains every explicit selection and computes a stable
byte-ordered list of effective roots. Selecting a directory includes its
reviewed descendants, even hidden ones. Children precede their parent.
The scanner already coalesces covered and duplicate roots. Compare the
parent identity and exact name for a nondirectory. Each selected hard
link has its own operation, regardless of where accounting attributes
unique bytes. An overlapping descendant never adds another operation.

Require device, inode and birth time for every entry. Regular files and
directories can use [explicit epoch evidence](#epoch-creation-times). Reject missing
evidence, exclusions, repeat visits, conflicting tree
attachments, filesystem boundaries and incomplete listings in the operation.
A requested symlink's no-follow warning is expected. A complete selection
can stand independently of an unrelated unreadable tree. No new entry
can enter the operation from a live listing.

The private authority module owns the only constructor of a non-cloneable
`AuthorizedRequest`. Production issuance consumes the exact request and
the explorer's private decision. A separate test-only constructor supports
engine fixtures. Neither the UI decision nor the grant is serializable.

[Classification](classification.md) and [policy](policy.md) describe
consequences. A personal-data or application label does not veto manual
choice. The Cargo planner and [live qualifier](qualification.md) retain
their independent rules, including writer checks. Their handles, reports
and affirmative evidence can never initiate removal. The executor neither
enumerates processes nor runs tools.

### Named pipes

A FIFO is eligible as a marked name or as part of a marked folder. It
may still be in use. Removing its name can disrupt jobs that need to
connect or reconnect. Sweep never opens an endpoint, reads or writes
pipe data, waits for a peer or checks whether a pipe is idle.

The [scan](architecture.md#storage-model) must positively identify a
FIFO from returned no-follow metadata. Darwin uses `VFIFO` in a bulk
record or `S_IFIFO` from stat. Linux requires `STATX_TYPE` and `S_IFIFO`.
The name, listing hint, permission bits, length and public `other` kind
cannot establish this. Require a nonzero device, inode, birth time and
link count, plus permission, length, modification and change fields.
No [epoch exception](#epoch-creation-times) applies to a FIFO.
Conflicting observations of a name or its hard links block review,
including conflicts with skipped rows and repeated Darwin lookups.
If a complete listing omits a previously resolved pipe, review blocks it.
When a nested root has been replaced or a lookup fails after returning
a FIFO identity, the earlier observation can still block surviving links.
It adds no paths or bytes. These checks use the snapshot alone.
[Alias resolution](accounting.md#hard-links-and-file-identity) groups
roots. It never permits deletion through an alternate spelling.

At binding and the final name check, both adapters compare the live FIFO
type as well as identity and ordinary leaf metadata. They check the type
again if a name remains after the call, including when verifying a denial.
A consumed step can unlink just that raw name in the verified parent,
without `REMOVEDIR`. See [Darwin unlinkat](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man2/unlink.2#L50-L91)
and [Linux unlinkat](https://man7.org/linux/man-pages/man2/unlink.2.html).
Other names of that pipe survive unless included in the review.

### Unix sockets

Local programs may use a Unix socket name to communicate. Sweep keeps the
name whether a listener is present or the process has exited. It never
connects, opens the endpoint, inspects traffic or infers ownership from
the path. A direct mark always fails preparation. Only a **new** review
of eligible siblings can proceed. The socket and its parents have no
positions in that operation order.

Require the same complete no-follow observation and consistent identities
as for [pipes](#named-pipes), with `VSOCK` in a successful Darwin bulk row,
`S_IFSOCK` from Darwin stat, or returned `STATX_TYPE` and `S_IFSOCK` on
Linux. A name, zero length, directory hint or public `other` kind cannot
justify splitting a mark. A missing comparison field or conflict between
observations, including FIFO versus socket, leaves the affected group
blocked. A live replacement detected at binding receives no call. Newly
arrived names cannot join the confirmed request.

**Evidence still missing for socket removal.** A directory entry says
nothing about which service expects the name, whether clients may reconnect
or how to restore communication. Even a failed connection or a quiet process
check could race a restart. Any separate proposal to remove socket names
would need evidence of ownership, coordination with the programs using or
recreating the name, a recovery procedure and a way to control replacement
between the last check and removal on each filesystem. The existing
[name race](#residual-risks) still applies to confirmed siblings.

## Epoch creation times

A zero in `st_birthtime` cannot distinguish a missing field from an
archive normalized to 1970. Sweep requires a successful record with
`ATTR_CMN_CRTIME` returned and the exact timespec `(0, 0)`. The same
record must supply the stored spelling, nonzero device and file ID, kind,
permissions, modification time and change time. Modification time can be
zero or nonzero. See the [Darwin attribute contract](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/man/man2/getattrlist.2).

| Observation | Additional evidence required |
|---|---|
| Regular file | Data length and link count. Conflicting birth observations, missing evidence on a peer, inconsistent metadata or impossible link counts block the exception. |
| Directory | Returned `ATTR_DIR_MOUNTSTATUS` with no mount point. Require agreement with the no-follow stat of the same name. Directory lengths and link counts cannot substitute for mount status. |
| Symbolic link, account home or ancestor above the scanned tree | A zero birth time remains insufficient. An outside ancestor has no reviewed entry carrying the returned attributes. |

Bulk can establish file evidence directly. Both readers stat directories
on the open parent. For a zero birth time from stat, including fallback
and directly scanned roots, Sweep compares a parent-relative
`getattrlistat` lookup using `FSOPT_NOFOLLOW`. It keeps the result on that
entry in the immutable scan. A missing or contradictory proof blocks
review. If Sweep cannot verify a marked entry's immediate parent, it
names the recorded directory or identifies a gap outside the scan. The
entire request stays blocked because Sweep cannot rule out overlap.

After confirmation the named lookup must supply fresh evidence. A missing
attribute stops verification. A different spelling, identity, mode or
timestamp stops the operation as a change. A mounted directory or missing
descriptor mount status stops it at the volume check. File checks still
account for earlier confirmed unlinks of other names.

For example, selecting a file inside an epoch directory requires proof
for its parent even if the directory stays unmarked. Sweep verifies the
parent's own stored name against the opened directory, including its
mode, times, volume and mount status. At every directory entry and before
each removal it also rechecks higher epoch ancestors. An intact subtree
can move under a replacement while its immediate parent keeps the same
path and timestamps. Before the first child, the timestamps must match
the scan. After each successful child removal, Sweep checks absence and
corroborates the parent again before saving its new timestamps for this
specific node. Later children and final directory removal use the updated
timestamps. No cached timestamp replaces the fresh creation attribute.
If a directory removal fails and the name still exists, reporting a
matching epoch directory also requires fresh evidence.

Sweep never sets times. `AllocId::weak()`, sharing, rescan reconciliation,
Cargo planning and live qualification retain their conservative zero rule.

### Linux

The rules above describe macOS. On Linux one `statx` record carries the
evidence: `STATX_BTIME` in the returned mask says that the filesystem
reported a creation time. A reported `(0, 0)` is the epoch. Images built
with zeroed inode times report it for `/`, `/home` and every other
directory the build created. A mask without the bit reports no creation
time. That zero identifies nothing and blocks preparation. For example,
ext4 formatted with 128-byte inodes records none.

Three conditions must hold together before a zero creation time
identifies an object:

| Condition | Where it is checked |
|---|---|
| The scan recorded the report | The provider sets the evidence only when the creation time, link count, modification time and change time are all in the returned mask. The scan keeps it on each file, symbolic link and directory, and for each directory above a scan root. The adapter reads that record from the scan for the exact object. It never takes it from preparation. |
| The examination reports it again | Every examination by the adapter requires the creation time in its own returned mask. A record without one is incomplete on every path. |
| The object is on ext4 | Each parent is already qualified as writable ext4. A directory above it may lie on any filesystem, so one identified by a reported epoch must be on ext4 as well, by `fstatfs` and by the mount table record of its own mount and device. Read-only ext4 is acceptable there because nothing is removed from it. |

The third condition makes the zero as strong as any other creation time.
ext4 stamps each inode it allocates with the current time and offers no
call that changes it. A replacement can share the reviewed device, inode
number and zero only if its inode was allocated while the clock read
exactly the epoch. That coincidence would defeat any other reported value
too. Another filesystem could report the bit with a constant zero, which
would say nothing about the object.

Unlike macOS, a symbolic link, the account home and the directories above
the scanned tree can be identified this way. The home is only ever
protected, by device, inode and path, so accepting its reported zero
narrows no protection. Identity, mount, path, membership and stamp checks
are the same as for any other object. The file rules in the table above
apply unchanged: conflicting observations of one zero key withdraw the
evidence.

An epoch directory above the parent on a filesystem other than ext4 stops
the request before its first effect. Preflight examines epoch ancestors for
every guarded root, including split marks. Binding repeats the checks.
The [confined epoch case](#linux-mount-fixtures)
covers removal and each refusal on a real image.

## Hard protections

Each system has its own path table, an `execute::Protection` value. The
tables compare whole components, with no textual case folding or alias
retry. Preparation and the live binding of every node use the table that
the request carries. A table never judges the other system's paths. On
Darwin, `/etc` is an alias container and its files live under the
protected `/private/etc`. Applied on Linux, that table would allow
`/etc/passwd`, which the Linux table protects.

**macOS arm64**

| Subject | Behavior |
|---|---|
| Account | Reject root, differing real and effective user or group IDs, and unverifiable home identity. Obtain the account home from the user database independently of environment overrides. Protect the home by identity and path, including a selection enclosing it. |
| Volume | Require a writable local APFS parent. Reject filesystem roots, mount points, device transitions, differing filesystem IDs, missing directory mount status and observed boundary changes. A separately selected entry inside a volume can use that volume as its own starting point. |
| Core system trees | Reject `/System`, `/bin`, `/sbin`, `/dev`, `/private/etc`, `/private/var` and their descendants, with the single exception below. Reject `/usr` and descendants except the `/usr/local` branch. |
| Temporary directory | Only strict descendants of [this account’s verified temporary directory](#verified-macos-temporary-directory) can qualify under `/private/var`. Protect the directory itself, its ancestors, other accounts, sibling `C` and `0` trees, lookalikes and `/private/var/tmp`. |
| Containers and system aliases | Reject `/`, `/Users`, `/Volumes`, `/Library`, `/Applications`, `/opt`, `/private`, `/private/tmp`, `/usr/local`, `/etc`, `/var` and `/tmp` themselves. Resolve scanned parents only by their verified spelling. |
| Objects | Regular files, directories, symbolic links themselves and [verified named pipes](#named-pipes) are supported. Keep [Unix sockets](#unix-sockets) and their enclosing directories. Devices, whiteouts and unknown objects block the affected group. |

**Linux**

| Subject | Behavior |
|---|---|
| Account | Reject root, differing real and effective user or group IDs, and any effective or permitted capability. Obtain the absolute home path from the user database (`getpwuid_r`), independently of `HOME`. Open the resolved directory without following links and verify its device, inode and creation time. Protect that identity and all three paths described under [Linux operation](#linux-operation). If the home cannot be verified or a mark encloses it, stop before the first effect. |
| Filesystem | Require every parent to be on writable local ext4. `fstatfs` must report `0xEF53`, and the mount table record for the parent's `statx` mount ID must have type `ext4` with neither its mount nor its superblock options containing `ro`. Reject a case-folded directory. An unreadable or missing mount table prevents path verification. ext2 and ext3 share the magic and are refused by the mount table. |
| Mounts | Reject a mount root: preparation refuses scanned boundaries, and the live checks refuse `STATX_ATTR_MOUNT_ROOT`, automount points and autofs. Reject an entry or listed child whose mount ID differs from its parent's. Require the scanned enclosing mount ID on every binding, including the first. Check all established visible paths and refuse unresolved mappings. An entry inside a separate ext4 volume or writable bind can qualify. |
| Core system trees | Reject `/bin`, `/boot`, `/dev`, `/efi`, `/etc`, `/gnu`, `/lib`, `/lib32`, `/lib64`, `/libx32`, `/lost+found`, `/nix`, `/proc`, `/root`, `/run`, `/sbin`, `/snap`, `/sys` and their descendants. Reject `/usr` and descendants except the `/usr/local` branch, and `/var` and descendants except the `/var/tmp` branch. |
| Containers | Reject `/`, `/home`, `/media`, `/mnt`, `/opt`, `/srv`, `/tmp`, `/usr/local` and `/var/tmp` themselves. Their contents are eligible. |
| Aliases | Both spellings of the merged-`/usr` links (`/bin`, `/sbin`, `/lib*` and their `/usr` targets) and `/var/run` and `/var/lock` are inside protected trees. Scanned parents carry their verified spelling, so selected content appears under the target's path. |
| Objects | As on macOS. |

The same checks cover recursive descendants. Ordinary items in Downloads,
Documents, Desktop and working directories remain eligible. Normal OS
permissions decide access. There is no additional per-file ownership
requirement, privilege elevation, permission repair or delegation.

A user can select an ordinary file in a project, an individual hard
link, a symlink or a complete build directory. A protected system
location or a tree containing unsupported entries blocks confirmation.
A reduced review can exclude a whole affected group. Selecting the home
or an enclosing directory stops the entire confirmed request before the
first effect, even if that directory sorts last.
A writable shared directory can contain files owned by someone
else. On Linux the kernel enforces sticky directories, immutable and
append-only flags and active swap files. These surface as a failed call
with its errno and are never retried. Local APFS and ext4 can also host
synced data, application state and private documents. Neither a successful check nor an absent label implies that
deletion is advisable. There is no process exclusion or synchronization
with another machine. Review the [residual risks](#residual-risks) before confirming.

An unsupported device can block a whole folder. Selecting an individual
supported sibling remains possible in an eligible location.
The snapshot cannot establish current identity, membership or effective
permissions. Mode bits alone cannot resolve ownership, group membership
or ACLs. An access failure during inspection always stops execution.

### Verified macOS temporary directory

A temporary file may still be in use. Check the selection and close any
applications using it. This exception only changes which marks can reach
manual confirmation. It grants no authority to discovery, classification,
Cargo Review or any other tool.

**Account evidence.** Sweep supports one [published Darwin layout](https://github.com/apple-oss-distributions/Libc/blob/Libc-997.1.1/darwin/_dirhelper.c#L148-L209).
It is an implementation convention and may change. With an ordinary UID
and matching real and effective IDs, Sweep obtains the account UUID via
[`mbr_uid_to_uuid`](https://github.com/apple-oss-distributions/Libinfo/blob/main/membership.subproj/membership.h#L106-L120).
That function can synthesize a UUID even for a missing user. Sweep rejects
the synthetic prefix, a null UUID, root and the invalid UID. It requires
[`getpwuuid_r`](https://github.com/apple-oss-distributions/Libinfo/blob/main/lookup.subproj/pwd.h#L101-L108)
to return a record for that UUID with the same UID. An error, truncated
record, missing result or disagreement leaves the subtree protected.

The [Darwin encoding](https://github.com/apple-oss-distributions/Libc/blob/Libc-997.1.1/darwin/_dirhelper.c#L49-L129)
takes the UUID and four big-endian UID bytes, five bits at a time. The
first two characters name the bucket, the remaining thirty the account
directory. Sweep supports only the [unsuffixed `T` layout](https://github.com/apple-oss-distributions/Libc/blob/Libc-997.1.1/darwin/dirhelper_priv.h#L28-L39)
and refuses a process with `DIRHELPER_USER_DIR_SUFFIX` set. It does not
invoke dirhelper or `confstr(_CS_DARWIN_USER_TEMP_DIR)`. The latter
[can create a missing directory](https://github.com/apple-oss-distributions/Libc/blob/main/gen/confstr.3#L87-L104)
and [permits environment and shared-directory fallbacks](https://github.com/apple-oss-distributions/Libc/blob/main/gen/confstr.c#L211-L233).
Neither `TMPDIR`, a path returned by a temporary directory API, an owner
nor a label establishes this binding.

**Existing directory.** Starting at a read-only descriptor for `/`, Sweep
checks the root-owned `var` symlink by stored name, identity and exact
target bytes `private/var`. It never traverses that link. The only path
it opens for this check is `/private/var/folders/<bucket>/<user>/T`, one
directory component at a time without following links. Each prefix must
match its descriptor path byte for byte and have a strong device, inode
and birth time. Root owns the prefixes through the bucket. The account
owns the next directory and `T`. No prefix may grant group or other write
bits. From `/private` through `T`, require one writable local APFS volume
and explicit absence of mount points. The sealed root may be read-only.
There is no search, repair, directory creation, write probe or listing of
temporary contents to obtain this evidence.

**One scan and one request.** The native explorer obtains this observation
off the UI thread before publishing a relevant scan. Review matches all
overlapping trees using materialized ancestors and the complete
`root_parents` chain above each explicit root. Compare shared ancestors
even on sibling routes, and compare a separately scanned tree with any
placeholder in a covering listing. Every resolved tree shares at least
`/` with the temporary directory. A gap in an ancestor chain, including
one from a covered or duplicate root, prevents comparing the shared
prefix. This disables the exception for that scan. A scan of `/` must
also show the same `var` link.

A disjoint descendant missing after refresh does not invalidate its
surviving sibling. Only for this absence check, ignore redundant separators and
`.` while keeping `..` unresolved. Relative roots keep the working
directory used for resolution. An explicit root may use the system
`/var` spelling only when its resolved path agrees with the verified
spelling. Another enclosing link cannot redirect a temp selection.
Sweep detects a route into the protected branch even after a `..` step.
This lexical check can refuse a path but can never authorize one.
Names match by native component without case folding. A protected outer
mark blocks its whole group, including nested marks. An independent
ordinary group can still qualify. A replacement scan must supply its
own evidence.

The confirmed request carries the observation only when a root or
retained split folder depends on it. Before any effect, even on an ordinary
mark that sorts first, Darwin checks the account, home, directory chain,
volume, system link and enclosing paths for every dependent root. It
repeats the account and directory comparison on every binding and after
each returned call. An intact parent stamp never replaces these checks.
A changed folder or denied call can continue only with the same evidence.
Loss stops the request, preserves earlier outcomes and leaves a returned
call uncertain if reconciliation failed. The [normal race limits](#residual-risks)
still apply.

## Operation and cost

The snapshot walk builds an iterative postorder list and records where
to enter each directory, outermost first, before the first operation in
its subtree. An empty directory is entered just before its own removal.
The live driver consumes this order once.

1. Resolve the account and home. Check the home against the precomputed
   set of selected directory identities and check whether any effective
   root encloses its canonical path. Check any dependent [temporary
   directory roots](#verified-macos-temporary-directory), including
   retained split folders. This requires no live selection walk.
2. On reaching a branch, open the parent read-only with
   `O_DIRECTORY | O_NOFOLLOW_ANY`. Verify identity, descriptor path
   and writable local APFS. At the first binding of an enclosing parent
   verify each recorded ancestor, including those above the scan root.
   An ancestor bound earlier must also still have its last accepted stamp.
   A change in it can therefore stop later marks in its subfolders.
   On subsequent bindings, repeat the live checks for every epoch ancestor
   even when the immediate parent has a cached stamp. Under the temporary
   directory, repeat strong ancestry and mount checks as well.
   Require the stored spelling via no-follow attributes. For a FIFO
   scanned with multiple links, the named lookup can report a sibling's
   name on APFS. In that case check the exact name bytes and inode in
   the held parent's directory entries before the no-follow stat. Stop
   on a missing match, read error or cancellation. Record parent stamps
   only after verification, including for a standalone first file.
3. Before changing a selected directory's contents, open it relative to
   the verified parent without following links. Compare the descriptor,
   timestamps, mode, volume and mount status. Enumerate its immediate raw
   names once, matching each to a scanned child. Reject additions,
   omissions, duplicates, failed reads and changes across enumeration.
   Descendants are verified as their turns arrive.
4. For each operation, reopen and verify the parent and check its stamp.
   Check the entry's identity, kind, mode and times. For nondirectories
   compare logical length and link count. A confirmed unlink can change
   another link's ctime. Track decrements by allocation and still check
   identity, mode, size, mtime and remaining count. Access times are
   irrelevant. Require a fresh empty listing for directory removal.
   Recheck the parent path and stamp and stat the name again immediately
   before dispatch. No regular file contents are opened.
5. Dispatch one `rustix::fs::unlinkat` at the verified parent with one
   raw component. Use `REMOVEDIR` only for directories. Reconcile the name
   and parent after return and advance the parent stamp and any link
   decrement only on verified success. A mount event during the call leaves
   its result known and stops the next binding on Linux. Apply the
   [denial checks](#verified-permission-denials) before continuing past a
   failure. No alternative spelling, rollback or automatic resume is available.

The worklist, stamps, link tracking and report are bounded by reviewed
entries. Membership uses binary search in the sorted arena and a temporary
set for one directory. Only a multiply linked FIFO on APFS needs a
per-name search of the parent. It streams entries up to the exact match.
At most three directory descriptors are held at once. The fixed-depth
temporary directory check uses at most two beside a held parent, after
any child and listing have closed. Reopening a path costs work
proportional to its depth and retains the scanner's path length limit.

### Linux operation

The Linux adapter follows the same order. Its differences are listed below.

- **Home.** Sweep protects the configured path, the path with only its
  parent resolved (how the scanner names a final symlink), and the fully
  resolved directory. It checks every effective root against these paths
  before the first removal and repeats the check for each entry. This
  protects the home link and enclosing folders while allowing ordinary
  entries inside the home.
- **Opening.** A parent opens like a provider directory: `openat2` with
  `O_PATH` and `RESOLVE_NO_SYMLINKS`, the automount and object checks
  (`admit`), then a reading descriptor on the admitted object. Before
  anything below a parent is examined, it is qualified as writable local
  ext4 without case folding. `fstatfs` and the inode-flags read run for
  every open. The descriptor's mount ID must match the scan's
  [enclosing mount](architecture.md#storage-model), including for a
  directly scanned file, link or directory. On entering and removing a
  directory, check its own listing mount as well. Missing evidence stops
  the request. A changed ID requires a rescan.
- **Mount table.** On first use, read and index one verified
  [mountinfo table](https://man7.org/linux/man-pages/man5/proc_pid_mountinfo.5.html)
  per request. The reader caps input at 8 MiB and retries a malformed
  read at most twice. Match the admitted mount ID and device. Keep the
  procfs descriptor and [poll for mount events](https://github.com/torvalds/linux/blob/master/fs/proc_namespace.c)
  before using the index and again before a binding succeeds. Even an
  unrelated namespace event stops the request. A failed poll or
  inconsistent table leaves the mapping unverified. A table that cannot
  be read or parsed is reported apart from an unverified mapping.
- **Aliases.** Translate the full reviewed name from the admitted mount
  point to its filesystem-relative root. Project that location through
  every matching view of the same device, including read-only views.
  Follow parent IDs in the table to distinguish visible layers from
  hidden mounts. Apply the system and home rules to each visible path,
  component by component, including the last name. Require at least one
  visible view of the entry through a mount of the whole filesystem.
  Several eligible views are fine. A view whose source was deleted
  (`//deleted` root) cannot contain a linked entry and adds no location.
  A lone subtree bind or a self-bind cannot establish the backing path.
  Before the first step, check every selected root this way through the
  mount its parent had at scan time, as preparation checks direct paths.
  A protected alias anywhere in the selection then stops the request with
  nothing attempted. A root that is itself a mount point is left to the
  live boundary checks. Each binding checks again. A separate volume mounted at `/mnt/work` may contain
  `etc/cache` without exposing it under `/etc`. Neither a mount source
  string nor a filesystem-relative root proves a system path. Projected
  paths are used only for protection. Sweep still acts on the reviewed
  name relative to its verified parent.
- **Paths.** Linux has no `F_GETPATH`. Sweep binds a held parent to its
  reviewed path by resolving that path again without symbolic links. It
  compares device, inode and mount ID at the first binding, immediately
  before the dispatch and after it.
- **Entries.** A parent-relative `statx` with `AT_SYMLINK_NOFOLLOW` and
  `AT_NO_AUTOMOUNT` must return the type, identity, link count, mode,
  times, creation time and mount ID. Sweep compares kind, device, inode,
  creation time, mode and mount ID. For nondirectories it also compares
  size, mtime, ctime and link count, with the same decrement tracking as
  Darwin. A parent's stamp is its mtime, ctime, mode and mount ID.
- **Membership.** Sweep checks the selected directory's own filesystem
  and case-folding flag before both listings, even for an empty directory
  in a case-sensitive parent. The names come from the provider's
  `getdents64` reader on a fresh descriptor. A listed mount point is a
  boundary. An unreviewed name, or one that vanishes during the listing,
  is unexpected. A reviewed child missing from the listing is a change.
  The directory's stamp must still match afterwards. Emptiness needs a
  fresh listing.
- **Dispatch.** `rustix::fs::unlinkat` at the verified parent with one
  raw component, with `REMOVEDIR` only for directories. The observation
  and reconciliation steps match Darwin's.

### Changed folders

When entering a reviewed directory, or just before removing it, Sweep
can skip it if its modification or change time differs from the expected
value. On entry the expected times come from the scan. At removal they
include updates from confirmed child removals. A timestamp difference
does not identify the writer or tell Sweep which names changed.

Both adapters require a strong, nonzero birth time, the same object,
kind, mode and spelling, and a stable live observation across the check.
They verify the opened directory, filesystem and mounts, recheck the
account, home and full ancestry, and finish the normal parent and name
checks. Linux also checks aliases and the mount watch. The adapter never
returns a dispatchable binding for this folder or adopts its changed
timestamps. A detected replacement of the folder, a failed parent check,
an unstable observation or an epoch directory with changed times stops
the request. An ordinary unselected parent gets its first live timestamps
when Sweep verifies it. Later checks compare against those timestamps
or the update from a confirmed removal. A mismatch first seen while
listing contents, checking a child or verifying a retained directory
also stops the request.

On entry the executor consumes the folder's reviewed slots as **skipped**
without opening descendants. At final removal only the folder's own slot
is skipped. Earlier effects stand. Selected ancestors stay in place and
still require verification. Siblings and separate roots retain all their
ordinary live checks. Cancellation still stops the walk. There is no
retry or expansion of the confirmed selection.

### Verified permission denials

Only an `EACCES` or `EPERM` **returned by the removal call** can qualify.
First observe the original name on the held parent. Verify the path,
identity and filesystem of the parent and require its **unchanged** stamp.
Recheck the ordinary account and protected home. Bind the same name
again read-only, including the recorded ancestry, known ancestor stamps,
stored spelling, no-follow identity, mode, size, times and link count.
Ignore access time. Require fresh APFS epoch evidence where applicable.
On Linux check the mount watch, mount IDs, aliases, ext4 and case folding.
The new observation must agree with the one immediately before the call,
even for a link whose ctime changed after an earlier confirmed unlink.
Neither the failure nor its verification advances any stamp or link count.

An errno or a matching inode alone is insufficient to continue. Absence,
replacement, unknown observation or a failed postcheck makes the failed call
**uncertain** and ends execution. Any other errno also ends it. That call
counts as **failed**, without uncertainty, if the parent still checks out and
the same object is at the name. A folder that gained a child after its last
emptiness check is the usual case. Its enclosing marks stay available.
An inspection error (including a permission denial), unverified drift, protection
failure, cancellation or lost return stops the request too. Reconcile an
in-flight return even if cancellation arrived meanwhile.

The traversal stack follows only reviewed directories. On a verified
denial, skip the remaining descendants of the immediate containing
directory, consuming their slots without opening them. For a denied
directory removal the directory's own frame has already ended, so the
same rule applies. A direct root has no containing frame. Other roots
remain independent even if they share an unselected parent.

Verify each retained directory again at its postorder slot using the
last accepted stamp. This check neither enumerates members again nor
issues a removal step. Propagate the need to keep it one level up, while
still verifying and visiting siblings there. The driver reads each enter
event and operation slot once. Temporary traversal state is proportional
to nesting depth. No denial triggers another tree walk.

For example, mark `build` and `other` and let `build/cache/locked` have
mode `0575`. The owner lacks write permission even though the group has it.
With all postchecks satisfied, the [receipt](../tests/golden/tui-sweep-continued.txt)
shows **Partially completed**.

| Step | Reviewed name | Outcome |
|---|---|---|
| 1 | `build/a` | Removed |
| 2 | `build/cache/locked/a` | One failed call, original verified present |
| 3 | `build/cache/locked/b` | Skipped in the denied branch |
| 4 | `build/cache/locked` | Kept |
| 5 | `build/cache/ok` | Removed |
| 6 | `build/cache` | Kept |
| 7 | `build/z` | Removed |
| 8 | `build` | Kept |
| 9, 10 | `other/log`, `other` | Both removed |

Six calls yield five removals and one failure. Four names are skipped
or kept, none uncertain or left by a stop. Only the original `build`
mark can survive a matching refresh. With `0555` instead, the scan can
offer **Review remaining** before any confirmation.

## Cancellation and observations

Snapshot progress samples visited entries. Live progress samples the
phase, current node and counts from the same ordered results as the
report. A reviewed slot counts once even if both failed and uncertain.
Cancellation is cooperative between checks, listing reads and dispatches.
A running syscall can finish. The driver records its return and reconciles
that attempt before it stops issuing work.

During preparation or execution, `x`, Esc, `n`, `q` or the first Ctrl+C
requests a stop. A Ctrl+C press while cancellation is pending ends the
session with status 130. Other stop keys cannot escalate. This uses the
ordinary session exit path. Keyboard input leaves the operating-system
signal handler's escalation state untouched. An outstanding preparation
blocks another preview until it replies and has no execution receipt.

The receipt keeps one slot per reviewed entry and the first hard stop
with its node when available. An attempted slot records its return,
subsequent observation and any uncertainty. Skipped descendants and
kept directories identify the reason they survived. Untouched slots
are unattempted, with no claim about presence. A failed global or
first entry check leaves every operation unattempted.

The report, exit summary, `V` replay, estimates and mark recovery use
these same results. Denials group by errno with a count and an example.
Each failed path has its own reason in operation order. A failed call
can also be uncertain. Only verified successes throughout give full
completion. Any confirmed removals alongside a changed folder, denial or
stop give a partial result. If every entry was skipped, the report says
**No entries removed**. If all calls were denied the batch failed.
A successful call followed by an inconclusive observation may have
deleted the entry even when the confirmed count is zero. A panic inside
a step preserves earlier results and marks that step uncertain. Loss of the
entire report is itself uncertain. No automatic retry follows.

The report scrolls one wrapped display row at a time. The position counts
logical items (summary, optional detail, heading and operations), so it
can stay the same for several rows of one path. Home and End show the first
and last page. Navigation formats only the required entries.

Dispatch consumes the active request and retires its preview. Every
dispatched outcome clears Cargo Review and starts one automatic scan of
the same scope while the session and scanner remain available. The old
arena and receipt support [provisional browsing](tui.md#manual-sweep)
and report replay. They confer no authority. A pre-dispatch rejection
still leaves the original marks available and starts no refresh.

Only the explicit marks bound to that confirmation can carry forward.
After `s` these are the reduced marks, including any offered siblings, with
the checks of [the folders they replaced](#read-only-blocker-collection).
Keep failed, skipped, retained and unattempted marks, including partially
completed folders. Omit confirmed removals even if the path reappears.
Withhold any mark on or above an uncertain effect.
A lost receipt recovers no marks. Pending
marks are editable immediately. A clear, unmark or addition wins through
retry, late replies and report replay.

The first rendered report enables navigation. A new `W` while browsing
provisional data explains the current state and keeps any new marks. It
cannot submit or queue work. Eligibility is checked again before
preparation, when a prepared request is accepted and before dispatch. Retry
requires a rendered control and starts only the same scan. On cancellation,
failure or scanner loss, sizes stay hidden. Browsing and replay continue.

Only a new, non-interrupted result of the active generation can end
provisional browsing. Reconciliation uses the latest selection and the
[ordinary identity checks](tui.md#selection-contract). A removed explicit root can
appear as missing, even if all roots have gone. An unrelated unreadable
location retains its warning and leaves other entries subject to the
ordinary checks. Only a new `W` can start review of the new snapshot,
including the current contents of any retained folder. A later review
pages through the new operation order after the totals, roots and warnings.
It starts on Cancel and requires fresh explicit confirmation.

On early exit the runtime requests cancellation. After terminal
restoration the session waits at most 5 seconds for an outstanding result
before printing its summary.
Cancellation stops further steps but cannot recall a native call already
in progress. Without a report in time, the summary states that the
outcome is unknown and that deletion may have occurred, and the process
exits without joining the worker. Any termination signal during that wait
forces the exit at once, after bounded terminal restoration, with the
same summary (or the real one if it has arrived).

A new scan supplies new [measurements](accounting.md). Surviving links,
open references, snapshots and shared extents can keep storage allocated.
No byte savings are inferred from removal. A crash can lose this in-memory
report.

## Residual risks

The [7a.D–7a.D.1 evidence](research/execution-safety/README.md) and
[7b.0–7b.0a proposal](https://github.com/ziflex/sweep/pull/14) are historical.
The manual engine supersedes their admission proposals. Existing native
counterexamples remain relevant.

- A closed replacement can arrive after the final metadata check and
  disappear instead of the reviewed entry. A held parent can move, taking
  an otherwise valid relative operation outside its original location.
  Postchecks may discover a discrepancy after the effect. See [E3](research/execution-safety/experiments.md#e3--binding-relocation-and-interruption).
- A late ordinary child can stop directory removal. Darwin has also
  implicitly removed a newly arrived `._` child during a directory call
  despite an earlier empty observation. This effect may be unobservable
  afterward. See [E2](research/execution-safety/experiments.md#e2--a-directory-can-remove-an-unreviewed-child).
- Normalized epoch times can match across extractions. If the filesystem
  reuses an inode and every compared field also matches, these observations
  cannot distinguish a replacement file or directory. Another change
  concurrent with a child removal can also be hidden in the updated
  parent timestamps. Sweep never checks file contents.
- Concurrent writers, alias changes, transient mounts and changes hidden
  by matching or refreshed metadata can evade detection. A successful
  result cannot establish continuous identity, byte equality, writer
  exclusion or absence of collateral effects. No recovery is promised.

On Linux, specifically:

- A rename between the path re-resolution and `unlinkat` can still move
  the held parent. The post-dispatch resolution detects it only after
  the effect.
- Path protection covers locations established in the process's mount
  namespace. The table cannot recover a historical path or reveal
  another namespace. A concurrent rename can change an alias without a
  mount event. A change after the final check can still affect the call.
- The mount table cannot tell a network block device, iSCSI disk or loop
  image over remote storage from a local disk. All of them report `ext4`.
- [Mount IDs](https://man7.org/linux/man-pages/man2/statx.2.html) can be
  reused. Sweep detects observed differences. Matching observations cannot
  establish uninterrupted identity between scan and removal.
- Open descriptors, running processes and memory mappings can keep a
  removed file's storage allocated. The executor does not enumerate
  processes.
- The home lookup uses the C library's account database (NSS). A static
  build or a home on another filesystem, for example `/var/home` on
  image-based systems, still gets home protection when it resolves. An
  unresolvable home stops every request.
- ext4 case folding is detected and refused. Other filesystems,
  including btrfs, XFS, tmpfs and overlayfs, are refused as unsupported.

## Reproduction

On macOS, run `cargo test --locked --lib execute::` on Apple silicon. For
Linux, see [Linux confined fixtures](#linux-confined-fixtures). The native
macOS tests launch their own deny-by-default macOS sandbox. The supervisor
creates a fresh temporary parent, a writable child and an outside sentinel.
The child must observe denial of a write probe outside its grant and
create its own fresh fixture inside it. It uses a synthetic account home.
The supervisor checks sentinel identity and contents independently.
Failure to launch or establish containment fails the test. Never rerun the
operation without confinement. The portable driver tests use a synthetic
arena and injected outcomes under [Miri](miri.md).

The [temporary directory fixtures](../tests/support/darwin_temp.rs) run
as `execute::fixtures::temporary::` under that same supervisor. Only test
builds can relocate the protected tree inside the write grant and supply
a synthetic account. With both readers, the same selection is refused
without evidence, cancelled without a call, then confirmed in exact
postorder. The tests verify identities and contents of surviving names,
including links, plus refresh and replay. Separate cases exercise owner,
spelling, missing paths, retained split guards, drift before and between
calls, changed folders with three descriptors, real permission denials
and failed postchecks. The [MemFs explorer cases](../src/tui/sweep/tests/remaining/temporary.rs)
also cover spoofed `TMPDIR`, conflicting covered and separate roots,
abandoning a blocked read, reduced review after evidence loss, surviving
explicit roots and failed refresh. Use only the disposable fixtures for effects.

`interactive_application_caches` runs the [same Explorer workflow](../tests/support/cache_removal.rs)
with each Darwin reader and in the [Linux sandbox](#linux-confined-fixtures).
A synthetic Toolbox declaration allows the fixture to visit a directory
without giving Applications any way to mark or remove it. Reviewing
a socket or its parent cannot reach Delete. The one-file case cancels
once and confirms only `downloads/archive`. A separate Godot case
confirms `tiles/`, checks the order `a`, `b`, then `tiles/`, and preserves
the adjacent index, namesake, shared cache, app and settings. The
[fixture snapshot](../tests/support/cache_snapshot.rs) compares device
and inode, mode, regular file contents and allocated blocks independently.
The replacement case requires zero attempts. The partial case verifies
one removal and one denied call against a name that remains.
[In-memory cases](../src/tui/sweep/tests/remaining/caches.rs) also check
the five proposed operations for one or 17 sockets, selection revisions,
hidden marks and cancellation. A [gated refresh failure](../src/tui/sweep/tests/refresh/applications.rs)
retains the receipt through retry for both confirmed and uncertain effects.

`execute::fixtures::interactive_native_sweep` runs the real explorer
runtime, both Darwin metadata backends and the interactive issuer inside
this same isolation. It verifies a default cancellation, a change after
preview, overlapping marks, an ordinary file, hidden content, a symlink,
a hard link and refresh. It checks the remaining names, identities,
contents and link count on disk independently of scanner output.
`execute::fixtures::named_pipes` runs the [shared no-peer cases](../tests/support/pipes.rs)
under a timeout with both readers. The explorer reviews seven names
under `out`, just `channel`, or the folder and its overlapping mark.
Check Cancel, exact call order, surviving names, one refresh and `V`.
For a pipe inside the synthetic macOS temporary directory, require both
the directory evidence and the exact name. Check both warnings, cancellation
and the surviving link outside the selected tree.
Case and Unicode aliases of hard-linked pipes must bind to the right name,
produce one warning and leave the other link intact. Interrupt the name
search between directory reads and change the parent during a separate
lookup. The failed root must retain its original identity as evidence
against a surviving link. In a searchable but non-listable `0311`
parent, public lookup and the scan must retain a known pipe's metadata.
Overview must block removal even if the parent becomes readable after
the scan. Direct roots, hard links, verified denial, case changes and a synchronous
gate before the second step exercise revalidation and cancellation.
The gate substitutes a FIFO, file, symlink, socket or ancestor. Only the
first operation has run when verification stops.

`execute::fixtures::interactive_review_remaining` uses both readers in the
same sandbox. The [mixed case](../tests/support/pipes.rs) keeps a socket
and both parents. The three revised roots cover five operations, including
a hidden file and two pipes. Check the sentinel, replay and refresh.
`interactive_socket_review` runs the [shared native cases](../tests/support/sockets.rs)
with both readers. They cover cancellation, exact order, narrower manual
marks, an unreadable subtree, replacement by a socket and a newly arrived
child. The supervisor leaves closed Unix socket names in the disposable
writable area before starting the sandbox. The child needs no socket
creation permission. The [Explorer tests](../src/tui/sweep/tests/remaining/sockets.rs)
also gate refresh cancellation, failure and retry.
`permission_and_unsupported_object` also uses both readers to keep a nested
`0555` folder, remove its sibling and refuse a split account home twice, before
and after the refresh.
`changed_folders_preserve_unrelated_work` exercises a changed folder
inside a selection, an independent mark, a late change before directory
removal, the all-skipped report, replay, refresh and hard stops for
identity, mode, parent and account changes with both readers.
`changed_folder_below_epoch_ancestor_fits_three_descriptors` checks that
the macOS adapter can skip a changed folder below an epoch grandparent
and remove a sibling with only three descriptors available.
`interactive_permission_denial` runs the [ten-entry example](#verified-permission-denials)
with both readers. The fixture checks the exact calls, on-disk identities
and contents, refreshed selection and the entire replayed receipt.
`permission_denial_boundaries` changes the entry, parent stamp or protected
home before the final checks of an injected denial. It injects a refused
directory removal with a late child or a replaced folder. It also exercises
real denied calls and hard links across branches.
Both fixtures use the same confinement and sentinel checks.
`verified_epoch_files_and_replaced_identity` exercises 48 normalized
files per reader plus hard links, a direct file root and a replacement
with matching creation and modification times.
`verified_epoch_directories_and_enclosing_chain` checks the returned masks
and timestamps for both readers, mixed subtrees, direct roots, unmarked
parents and higher ancestors. On the arm64 APFS fixture the common and
directory masks were `0x82021e0b` and `0x2d` for `getattrlistbulk`, and
`0x82020e0b` and `0x4` for `getattrlistat`. Both returned creation time
`(0, 0)` with modification times of zero and 42 seconds. The tests check
the required bits independently of optional attributes.
`epoch_directory_drift_stops_at_the_reviewed_prefix`
checks replacements, additions, cancellation and the unattempted suffix.
`cached_parent_rechecks_higher_epoch_ancestors` moves the original branch
under a replacement before the first child or between siblings. It also
changes an ancestor timestamp between siblings. Both readers must stop
at the affected child with the exact confirmed prefix, for ordinary and
epoch parents alike.
Only the disposable fixtures backdate timestamps.
`later_replacement_keeps_confirmed_prefix_and_unattempted_suffix`
checks the actual partial result after a later replacement.
`wide_tree_and_deterministic_order` checks 4,096 leaf bindings (2,048
under an epoch parent), eight membership listings and eight emptiness
checks. Run
`cargo test --locked --lib tui::sweep::` for deterministic controls
including pseudoterminal children with a gated simulated call. The keyboard
cases send two raw Ctrl+C bytes through the master, with the cancellation
frame between them. The same process listener as the binary handles
real SIGTERM after the simulated call starts and SIGHUP while the
session waits for the report, including a first signal after keyboard
exit. The parent checks restoration, exit 130 and a single summary.
A separate PTY case holds the owner in raw mode after TERM so only
HUP can trigger emergency restoration and exit. The interruption cases run
on macOS. On both systems, another PTY case holds the event loop with Delete
focused until Enter has been read. It then shrinks and restores the window,
raising real SIGWINCH on that thread, before the loop handles the key. The
choice must return to **Cancel** without a simulated call.
Without the resize, the same Enter confirms.

The portable regression
`execute::tests::epoch_directory_review_partitions_only_unverified_groups`
uses 127 independent marks and 56 synthetic directory records. Of those
records, 52 have zero modification time and four have a later time.
No backend or grant is involved.

| Missing creation attributes | Blocked groups | Findings per group | Reviewable roots |
|---|---:|---|---:|
| All 56 | 3 | 28, 14, 14 | 124 |
| None | 0 | None | 127 |
| One | 1 | 1 | 126 |

### Production release on a pseudoterminal

Run from the checkout on macOS arm64 under an ordinary account with a
writable local APFS temporary directory. Use the default Cargo target
directory. The first test is the short CI check. The next test command
runs all five functional cases. The third runs one mixed 10,000-file
trial for [UX.4](performance.md#ux4-snapshot-review-and-verified-deletion).
The last runs the larger disposable series.

```sh
cargo build --locked --release
cargo test --locked --lib tui::sweep::tests::pty::release::smoke -- --ignored --exact
cargo test --locked --lib tui::sweep::tests::pty::release:: -- --ignored --skip launch --skip measure --test-threads=1
cargo test --locked --lib tui::sweep::tests::pty::release::measure_mixed_10000 -- --ignored --exact --nocapture --test-threads=1
cargo test --locked --lib tui::sweep::tests::pty::release::measure -- --ignored --exact --nocapture
```

Before each session the supervisor refuses a release executable that is
older than any input in Cargo's dependency file for it, or that does not
embed the commit of the test binary. It checks this without running the
executable outside the sandbox. Rebuild rather than reuse a leftover build.

The supervisor builds fresh fixtures and a sibling sentinel in a private
temporary lab. It accepts no target paths. The sandbox starts a launcher
on a PTY. That process must observe denial of an outside create and an
outside write-open, then demonstrate an inside write. It then replaces
itself with the production release binary under the same sandbox. Regular
filesystem writes are confined to the writable child. Terminal data and
control use the named PTY. The profile permits user database lookup and
read access to the account directory itself for the production home check.
Environment-based discovery uses a synthetic home. The real account home
is never a scan root. No probes or fixture grants enter the executable.

The bulk smoke case includes an epoch folder containing a hard link, a
hidden file and a symlink. A second confined session exercises the
[ten-entry denial](#verified-permission-denials) with the production
account checks, Selection and `V`. A third holds a listening socket through
review, cancellation, confirmation and replay. A fourth session follows
the [application cache workflow](../tests/support/cache_pty.rs) below.
The `fstatat` case removes an explicitly requested epoch directory and
checks the surviving scope.

In the fourth session on each OS, the supervisor creates a disposable
editor declaration and holds 17 listening Unix sockets open. The release
binary chooses **Include caches**, visits the measured Godot directory
and marks only the archive. The supervisor compares every name before
and after cancelling, checks for one confirmed removal, replays **V** and
returns through **A** and **C** to check the new allocation. The plugin,
settings, editor declaration, all directories and socket identities
must survive. Neither the supervisor nor Sweep connects to a socket.

The [read-only PTY](../tests/support/application_pty.rs) also exercises
Help, cancellation, resizing between 40×10 and 140×30 and returning from a
cache visit. To exercise the **same release executable** on either OS,
compile the harness first. Building tests can change the executable at
the default Cargo path. In a clean committed checkout, run the following
with `jq` available.

```sh
pty=$(cargo test --locked --release --test tui_pty --no-run --message-format=json |
  jq -r 'select(.target.name == "tui_pty" and .executable != null) | .executable')
cargo build --locked --release
git rev-parse HEAD
target/release/sweep version
"$pty" applications::
```

Compare the displayed commit prefix with the checkout before invoking
the harness. A matching package version alone cannot identify the build.
Use the same executable for the confined smoke test.

The supervisor reads the current terminal screen, checks the filesystem
independently and verifies the sentinel and terminal restoration. A failed
sandbox, probe or account check fails qualification. Do not retry with a
broader write grant. See [UX.4 measurements](performance.md#ux4-snapshot-review-and-verified-deletion)
for the timing method and limits and [R3](performance.md#integrated-manual-sweep)
for the earlier behavior.

### Linux confined fixtures

Run the Linux cases as an ordinary account: not root, with equal real and
effective IDs and no capabilities. The temporary directory (`TMPDIR`,
else `/tmp`) must be on writable local ext4, and Landlock must report
ABI 3 or later. Where `/tmp` is a tmpfs, set `TMPDIR` to a directory on
ext4.

```sh
SWEEP_REMOVAL_FIXTURES=required cargo test --locked --lib execute::linux_fixtures
```

For each case the supervisor creates `sweep-execution-*` in the temporary
directory, with a `writable` child and an `outside` sentinel. It re-executes the test binary
for that one case, with a cleared environment and a synthetic `HOME`.
The child restricts its own thread with Landlock to the writable child
and sets `no_new_privs`. The restriction covers every write right the
kernel reports: creation, removal, truncation, renames across directories
and device ioctls, plus signal scoping from ABI 6. Before the case runs,
the child must be denied creating a file or directory outside the grant,
opening the sentinel for writing and removing it, and must succeed in
creating a file inside. Landlock leaves reads open. Afterwards the
supervisor checks the sentinel's identity and contents and the lab
listing independently. Where any condition is missing, a case prints
`skipping:` and passes. `SWEEP_REMOVAL_FIXTURES=required`, set in CI,
turns that into a failure. Never rerun the cases without confinement. The
cases use a synthetic account home with the real account checks.

| Case | Coverage |
|---|---|
| `native_removal` | Files, hard links, symlinks themselves, empty and nested directories, hidden and non-UTF-8 names, external and dangling links, and overlapping roots, with one and three workers. Survivor identity, link count and contents are checked. |
| `changes_protection_and_interruption` | A replaced or substituted entry, a moved directory, a symlink inserted or an ancestor swapped above the parent, a missing entry, edited contents, mode and time drift, a late child, a case-variant name, cancellation before and during the operation, and a new child or a concurrent edit after the first removal (a partial result). The home and a directory enclosing it are refused before the first effect. |
| `symlinked_home_protects_every_spelling` | The configured home has a symlinked parent and a final symlink. Marking either link, the destination or an enclosing folder stops the whole request. An ordinary file inside the home and an unrelated link remain eligible. |
| `mount_lab_preserves_collisions` | A pre-existing grant directory or sentinel survives partial setup. The supervisor cleans up only the entries it created. |
| `named_pipes` | The same bounded no-peer, explorer, hard-link, replacement, cancellation and denial checks as on APFS, with Landlock confinement. |
| `permission_and_unsupported_object` | Both listening and closed Unix sockets block preparation. A `0555` parent blocks a direct mark. The explorer keeps a nested `0555` folder and removes a sibling after reduced review. A `0575` parent still denies its owner with `EACCES` and the name remains without a retry. Splitting the account home is refused before the first effect, and so is a second review of the marks that survive the refresh. |
| `changed_folders_preserve_unrelated_work` | The same changed-folder and hard-stop cases as on macOS, under Landlock. |
| `interactive_permission_denial` | The ten reviewed entries, six calls, five confirmed removals, surviving identities and contents, one refreshed mark and an identical receipt on replay. |
| `permission_denial_boundaries` | Entry, parent stamp and home changes during postchecks. A refused folder with a late child counts as failed, a replaced one as uncertain. Cancellation, a new child, an edit or replacement after denial. Cross-branch hard links, multiple denied branches, a denied directory removal and independently denied roots sharing a parent. |
| `direct_roots_verify_parent_before_first_effect` | A direct root's parent is verified before any effect. |
| `wide_tree_and_deterministic_order` | 1,032 operations across 1,024 leaves in deterministic order. |
| `later_replacement_keeps_confirmed_prefix_and_unattempted_suffix` | A later replacement stops the explorer's operation with the exact confirmed prefix. |
| `interactive_changed_ancestor`, `interactive_review_remaining` | An ancestor change after preview, then a mixed review of three roots and five operations including a hidden file and two FIFOs. Check the retained socket and parents, sentinel and `V` replay. |
| `interactive_application_caches` | The [shared cache fixture](../tests/support/cache_removal.rs) with a redirected XDG cache home. Check the one-file receipt, three-operation folder, replacement and verified denial. |
| `interactive_socket_review` | The [same cases as Darwin](../tests/support/sockets.rs) under Landlock, including manual narrowing, stronger refusal, a new child and a file replaced by a socket after review. |
| `interactive_native_sweep` | Overlapping marks (folder, hidden child, file, symlink, hard link), a default Cancel and a change after preview rejected before mutation. All five marks survive refresh. A new confirmation removes the entries. Names, inodes, link counts and contents are checked on disk. |

### Linux mount fixtures

The mount case needs the privileged fixtures of
[`scripts/linux_mounts.sh`](../scripts/linux_mounts.sh). Setup creates the
following:

- a loop-mounted ext4 image;
- a tmpfs;
- directory, file and stacked bind mounts;
- a read-only bind mount;
- an ext4 image with 128-byte inodes, which has no creation times;
- an ext4 image on which every inode, the mount root included, reports an
  epoch creation time, holding eight identical kits;
- where the kernel supports it, a case-folding ext4 with a case-folded
  and a plain directory.

Use the [disposable setup with an exit trap](architecture.md#native-verification).
Keep teardown armed through partial setup and all failures. Run the
provider and stable mount tests before the
[serial controller](../scripts/linux_mount_change.py). It verifies the
private loop mount and one writable bind, stacks a second bind of the same
source, and checks both IDs. The confined child signals readiness over a
bounded local socket after one confirmed removal and one verified denial.
Only the controller tears down the predetermined top layer and
acknowledges the lower ID.
The test sends no path or command. Setup and teardown use noninteractive
sudo. A timeout, unexpected layer, busy mount or skipped test fails the run.

Mount supervisors lock the disposable lab directory through setup, testing
and cleanup. This keeps a scan of the whole bind from observing another
case's changing files. The supervisor exclusively creates each directory
and its sibling sentinel inside the fixture mounts. It grants only those
directories. If setup or the test fails, it cleans up its own entries in
reverse creation order.

| Selection | Outcome |
|---|---|
| An item inside the separate loop ext4 | Removed |
| Writable bind of a synthetic protected subtree | Zero attempts. The original and outside sentinels survive. A protected alias vetoes an eligible sibling even after a reduced review keeps the protected branch. The sibling alone succeeds through the same bind. |
| Confined target with the whole-volume view withheld from the table | Unverifiable mapping, zero attempts |
| Two binds of one directory, same device, inode, birth time and parent stamp across the switch | Both layers independently allow removal. A stale listed entry, direct file, direct tree and both listed and direct FIFO marks each stop before the first attempt. After one removal and one denial, the switch stops both later siblings before dispatch. A removal that completes during the switch counts as removed. The same adapter then stops on the event before its next step, even for an unchanged path. |
| Bind, file bind and tmpfs roots inside a scan; the read-only bind, small-inode and casefold roots inside a scan of `DIR` | Blocked in preparation (boundary) |
| A bind or file bind root that is itself a scan root | Refused live (boundary), nothing attempted |
| An item on the tmpfs or the read-only bind mount | Refused live (boundary), nothing attempted |
| An item in a case-folded directory or an empty case-folded directory in a plain parent | Refused live (boundary), nothing attempted. A plain file and empty sibling directory on the same filesystem are removed. |
| An item on the small-inode ext4 | Refused in preparation: the enclosing directory has no creation time |

`mounts_epoch_creation_times` runs on the epoch image. The kernel offers
no call that sets a creation time, so setup zeroes the stored times with
`debugfs` while the image is unmounted, as image builders do. The
supervisor claims one kit per run by renaming it into the lab, which keeps
every inode. Eight runs fit between a setup and a teardown. The case first
checks each fixture path with the standard library's own `statx`, then
compares the scan's record for every directory up to `/` with it.

| Selection on the epoch ext4 | Outcome |
|---|---|
| A file given as a root, then the emptied directory above it. Their parents and the directories above, the mount root among them, are known only by the scan's record. | Removed |
| A file, both names of a hard link, a symbolic link, nested directories and a child of an unmarked parent, from one scan | Removed. The unmarked sibling and the home's contents keep identity and contents. |
| The epoch home, or the directory that encloses it | Refused before the first effect (protected) |
| A file replaced by a new inode at its name | Stops as changed at the entry, nothing attempted. The replacement does not report the epoch. |
| Another epoch directory swapped in above the second root, with the reviewed parent back at its spelling | Stops as changed above the tree. Neither root is attempted, including the valid file that sorts first. |
| The same tree with the scan's record withheld, from the nodes or from the chain above the tree | Preparation refuses. Asked directly, the adapter refuses the entry as unverified or the chain as incomplete. |
| An item on the small-inode ext4 under a record the filesystem never gave | Preparation trusts the scan. The adapter's own examination is incomplete, nothing attempted. A home there gets no backend. |

Weakening the adapter's entry check, its ancestor check or its required
mask makes this case fail. The confined case also changes the reported
type of the epoch mount in a copy of the mount table. Preflight refuses
the ancestor above a non-epoch parent. A [portable test](miri.md) checks
both the mount record and the filesystem magic independently.

### Linux release on a pseudoterminal

```sh
cargo build --locked --release
SWEEP_REMOVAL_FIXTURES=required \
  cargo test --locked --test linux_sweep_pty -- --ignored --exact release_smoke --nocapture
```

The supervisor applies the same freshness rule to the release executable
as on macOS. It builds a fresh lab in the temporary directory, with a
sibling sentinel, and
starts a launcher on a PTY. The launcher restricts itself with Landlock to
the writable child and the PTY device. It must be denied writes outside,
then it replaces itself with the release binary. The Landlock domain and
`no_new_privs` survive that `exec`. Environment discovery uses a synthetic
`HOME`. The release binary makes the real account-database lookup, so the
account needs an existing home. That home lies outside the grant and is
never a scan root.

The keys mark a folder, a file and a hidden file inside the marked folder.
The first `W` is cancelled with Enter on the default choice. The second
`W` is confirmed with Right and Enter. The test then waits for the report
and the refresh, opens the overview, replays the report with `V` and quits.
The supervisor checks terminal restoration and exit status. It then checks
on disk that only the hard-link partner remains, with its inode, a link
count of 1 and its contents, and that the symlink target and the sentinel
are unchanged. A second confined session exercises the
[ten-entry denial](#verified-permission-denials) with the same production
checks as on macOS. It verifies the report and replay, the surviving
folder mark, the retained identities and the original controls on disk.
A third session checks the [listening socket case](../tests/support/socket_pty.rs)
with a fresh confirmation, three removals, refresh and replay.
The fourth exercises the [17-socket cache workflow](#production-release-on-a-pseudoterminal)
with a redirected cache home and a decoy at the default path.

### Tested Linux hosts

One implementation serves every Linux architecture. The confined native
tests above have run on these hosts:

| Host | Ran | Not run here |
|---|---|---|
| x86_64 virtual machine, Linux 6.18, ext4 root, Landlock ABI 7, a disposable unprivileged account | Original confined fixtures, mount boundaries, provider suite and release smoke | New alias and transition cases, case folding (unsupported kernel) and automount (no systemd) |
| x86_64 virtual machine, Linux 6.18.44, ext4 root on which `/` and `/home` report an epoch creation time, Landlock ABI 7, a disposable unprivileged account | Confined fixtures, where every removal passes two epoch ancestors, plus mount boundaries, writable aliases and the epoch image case | Serial mount transition, case folding (unsupported kernel), automount (no systemd) and release smoke |
| aarch64 virtual machine, Linux 7.0.0-44-generic, ext4 root, Landlock ABI 8 | Confined fixtures, release smoke, provider including automount and case folding, writable aliases and the serial mount transition | Other kernels and storage configurations |
| aarch64 virtual machine, Linux 7.0.0-48-generic, ext4 root, Landlock ABI 8 | Confined FIFO and socket cases, release smoke, provider including automount and case folding, writable aliases and serial mount changes with listed and direct pipes | Other kernels and storage configurations |

CI runs these steps on its x86-64 and arm64 Ubuntu runners as the
runner's ordinary account. Any skip fails the job. The
[package jobs](release-build.md#local-package-rehearsal) repeat the release
smoke on the packaged executable. Record new hosts here with their kernel,
filesystem and Landlock ABI.
